//! Route local gestures before sending any HID input to the phone.
use crate::layout::Box2;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

pub type Point = (f64, f64);

// A key waiting for the iOS keyboard to attach must not appear after an Alt-Tab.
#[derive(Clone)]
pub struct Focus(Arc<AtomicBool>);
impl Focus {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(true)))
    }
    pub fn active(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    pub fn cancel(self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Clone, Copy)]
pub struct Edge {
    pub start: (f32, f32),
    pub phone: Option<Point>,
    distance: f32,
    moving_in: bool,
    gesture: Choice,
}
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Choice {
    Wait,
    Home,
    Controls,
    Alerts,
    Pass,
    Cancel,
}

impl Edge {
    // iOS handles the forwarded gesture as an in-app scroll (PITFALLS #22).
    // Catch the center of the bottom edge, including the small bar on the bezel.
    pub fn begin(r: Box2, x: f32, y: f32, p: Point) -> Option<Self> {
        let half = (r.2 * 0.235).min(98.);
        let above = r.1 + r.3 - y;
        if (x - r.0 - r.2 * 0.5).abs() > half
            || !(-10.0..=(r.3 * 0.04).clamp(12., 24.)).contains(&above)
        {
            return None;
        }
        Some(Self {
            start: (x, y),
            phone: r.contains(x, y).then_some(p),
            distance: (r.3 * 0.065).clamp(24., 42.),
            moving_in: false,
            gesture: Choice::Home,
        })
    }
    // Only pointer drags can start a top gesture. A mouse wheel in the
    // status bar should still scroll, never invoke the app switcher.
    pub fn touch(r: Box2, x: f32, y: f32, p: Point) -> Option<Self> {
        if r.contains(x, y) && y - r.1 < crate::layout::status_height(r.3) {
            let zone = (x - r.0) / r.2;
            let gesture = if zone >= 0.71 {
                Choice::Controls
            } else if zone < 0.38 {
                Choice::Alerts
            } else {
                return None;
            };
            return Some(Self {
                start: (x, y),
                phone: Some(p),
                distance: (r.3 * 0.06).clamp(18., 38.),
                moving_in: false,
                gesture,
            });
        }
        Self::begin(r, x, y, p)
    }
    pub fn hold(&self) -> bool {
        !self.moving_in && self.phone.is_some()
    }
    pub fn check(&mut self, x: f32, y: f32, released: bool) -> Choice {
        let dx = (x - self.start.0).abs();
        let travel = if self.gesture == Choice::Home {
            self.start.1 - y
        } else {
            y - self.start.1
        };
        if !self.moving_in && (travel < -6. || (dx > 8. && dx > travel)) {
            return if self.phone.is_some() {
                Choice::Pass
            } else {
                Choice::Cancel
            };
        }
        if travel > 8. && travel > dx {
            self.moving_in = true;
        }
        if !released {
            return Choice::Wait;
        }
        if travel >= self.distance && travel > dx * 1.2 {
            self.gesture
        } else if !self.moving_in && self.phone.is_some() {
            Choice::Pass
        } else {
            Choice::Cancel
        }
    }
}

/// One pending drag position per uninterrupted run of mouse moves. A command
/// boundary seals the old position so a queued move cannot become a later one.
#[derive(Clone, Default)]
pub struct DragBatch(Arc<Mutex<Option<Point>>>);
impl DragBatch {
    pub fn add(&self, p: Point) -> bool {
        self.0.lock().unwrap().replace(p).is_none()
    }
    pub fn take(&self) -> Option<Point> {
        self.0.lock().unwrap().take()
    }
    pub fn seal(&mut self) {
        if Arc::strong_count(&self.0) > 1 {
            *self = Self::default();
        }
    }
    pub fn cancel(&mut self) {
        self.take();
        self.seal();
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Wheel {
    pub at: Point,
    pub horizontal: bool,
    pub delta: f64,
    fine: bool,
    reset_tail: bool,
}
impl Wheel {
    fn new(at: Point, horizontal: bool, delta: f64) -> Self {
        // A full wheel notch still measures at least 60 units at 0.5×.
        // Keep this hint across batching. Windows can present a precision
        // touchpad and a high-resolution wheel through the same messages.
        Self {
            at,
            horizontal,
            delta,
            fine: delta.abs() < 60.,
            reset_tail: false,
        }
    }
    pub fn inside(
        rect: Box2,
        x: f32,
        y: f32,
        screen: Point,
        horizontal: bool,
        delta: f64,
    ) -> Option<Self> {
        (delta != 0. && rect.contains(x, y))
            .then(|| Self::new(rect.point(x, y, screen), horizontal, delta))
    }
}
/// One zoom in flight and at most one waiting behind it. The first event
/// arms the timer. Further deltas update the pending pinch without postponing it.
#[derive(Clone, Default)]
pub struct ZoomBatch(Arc<Mutex<Option<(Point, f64)>>>);
impl ZoomBatch {
    pub fn add(&self, anchor: Point, delta: i16) -> bool {
        let mut batch = self.0.lock().unwrap();
        let first = batch.is_none();
        let amount = batch.map_or(0., |(_, amount)| amount);
        *batch = Some((anchor, (amount + f64::from(delta) / 120.).clamp(-4., 4.)));
        first
    }

    pub fn take(&self) -> Option<(Point, f64)> {
        let (anchor, amount) = self.0.lock().unwrap().take()?;
        (amount.abs() >= 0.05).then(|| (anchor, 1.33f64.powf(amount).clamp(0.45, 2.2)))
    }

    pub fn cancel(&mut self) -> bool {
        let had_input = self.0.lock().unwrap().take().is_some();
        // A delayed worker message must never pick up another gesture.
        if Arc::strong_count(&self.0) > 1 {
            *self = Self::default();
        }
        had_input
    }
}

/// Coalesce precision-wheel deltas while the device is busy. One queued wake per burst.
#[derive(Default, Clone)]
pub struct WheelBatch(Arc<Mutex<Option<Wheel>>>);
impl WheelBatch {
    pub fn add(&self, mut event: Wheel) -> bool {
        let mut q = self.0.lock().unwrap();
        let notify = q.is_none();
        // Shift can change axes while a wake is still in flight. Discard stale
        // momentum instead of applying it to the other axis.
        if let Some(old) = *q {
            if old.horizontal == event.horizontal && old.delta.signum() == event.delta.signum() {
                event.delta += old.delta;
                event.fine &= old.fine;
                event.reset_tail |= old.reset_tail;
            } else {
                // The direction might change twice between worker reads.
                // A final delta matching the old direction must still cancel
                // the unconsumed distance from the earlier gesture.
                event.reset_tail = true;
            }
        }
        event.delta = event.delta.clamp(-720., 720.);
        *q = Some(event);
        notify
    }
    pub fn take(&self) -> Option<Wheel> {
        self.0.lock().unwrap().take()
    }
}

#[derive(Default)]
pub struct Scroll {
    horizontal: bool,
    lift: bool,
    pos: Option<Point>,
    anchor: Point,
    pending: f64,
    extent: f64,
    last_step: Option<Instant>,
    last_report: Option<Instant>,
    previous_distance: f64,
    fine: bool,
}
#[derive(Debug, PartialEq)]
pub enum Step {
    Begin(Point, Point),
    Move(Point),
    Lift,
    Idle,
}
impl Scroll {
    const MIN_DRAG: f64 = 14.;
    // Keep sub-threshold precision motion long enough to combine without a tap.
    const ACCUMULATE: Duration = Duration::from_millis(65);
    const SAMPLE_GAP: Duration = devicesteer_core::Input::SCROLL_SAMPLE_GAP;
    // Do all easing and edge handling in (across, along) coordinates.
    fn orient(&self, (x, y): Point) -> Point {
        if self.horizontal { (y, x) } else { (x, y) }
    }
    pub fn add(&mut self, w: Wheel, size: Point) {
        if self.horizontal != w.horizontal {
            // Finish the live contact before starting a perpendicular drag.
            self.lift |= self.pos.take().is_some();
            self.pending = 0.;
            self.horizontal = w.horizontal;
        }
        // Never make the user unwind the old tail to reverse direction.
        if w.reset_tail || self.pending * w.delta < 0. {
            self.pending = 0.;
            self.previous_distance = 0.;
        }
        self.fine = w.fine;
        let (width, extent) = self.orient(size);
        let (x, y) = self.orient(w.at);
        self.extent = extent;
        self.anchor = (x.clamp(width * 0.02, width * 0.98), y);
        let distance = (extent * 0.13).clamp(56., 125.);
        self.pending =
            (self.pending + w.delta * distance / 120.).clamp(-extent * 0.85, extent * 0.85);
    }
    pub fn reset(&mut self) -> bool {
        self.pending = 0.;
        self.last_step = None;
        self.last_report = None;
        self.previous_distance = 0.;
        let contact = self.pos.take().is_some();
        std::mem::take(&mut self.lift) || contact
    }
    pub fn moving(&self) -> bool {
        self.lift
            || self.pending.abs()
                >= if self.pos.is_some() {
                    0.5
                } else {
                    Self::MIN_DRAG
                }
    }
    // Start-to-start pacing counts time spent sending HID. If a send overruns
    // the slot, yield before continuing instead of replaying a burst of ticks.
    pub const TICK: Duration = Duration::from_millis(12);
    pub fn next_tick(start: Instant, finished: Instant) -> Instant {
        (start + Self::TICK).max(finished + Duration::from_millis(2))
    }
    fn at_edge(&self) -> bool {
        self.pos.is_some_and(|(_, y)| {
            let h = self.extent;
            let limit = if self.pending > 0. {
                h * 0.945
            } else {
                h * 0.055
            };
            (limit - y).abs() < 0.25
        })
    }
    pub fn settling(&self) -> bool {
        self.lift || self.at_edge() || (self.pos.is_some() && !self.moving())
    }
    pub fn after_sample(&mut self, done: Instant) -> Instant {
        self.last_report = Some(done);
        done + Self::SAMPLE_GAP
    }
    // Rest before an edge/axis change as well as at the end of a gesture.
    // Additional input towards a blocked edge must not postpone lift forever.
    // Reversing away from that edge resumes the current contact immediately.
    pub fn ready_at(&self, now: Instant) -> Instant {
        if self.settling() {
            return now.max(self.last_report.unwrap_or(now) + Self::SAMPLE_GAP);
        }
        if !self.moving() {
            return now + Self::ACCUMULATE;
        }
        self.last_step.map_or(now, |started| {
            now.max(Self::next_tick(
                started,
                self.last_report.unwrap_or(started),
            ))
        })
    }
    pub fn after_step(&mut self, started: Instant, done: Instant) -> Option<Instant> {
        self.last_report = self.pos.map(|_| done);
        if self.pos.is_some() {
            Some(self.ready_at(done))
        } else {
            self.moving().then(|| Self::next_tick(started, done))
        }
    }
    pub fn step(&mut self, now: Instant) -> Step {
        if std::mem::take(&mut self.lift) || self.at_edge() {
            self.pos = None;
            self.last_step = None;
            self.previous_distance = 0.;
            // An incomplete second drag can neither move nor tap. Discard
            // it now, even if there will be no further timer or input.
            if !self.moving() {
                self.pending = 0.;
            }
            return Step::Lift;
        }
        if !self.moving() {
            return if self.reset() { Step::Lift } else { Step::Idle };
        }
        let h = self.extent;
        // Under constant deceleration, the square root of the remaining
        // distance decreases linearly with time. This reaches the target in
        // finite steps even over a slow link. Fine input already contains OS
        // momentum, so follow it with a shorter tail. Bound catch-up on stalls.
        let elapsed = self
            .last_step
            .replace(now)
            .map_or(Self::TICK, |t| now.saturating_duration_since(t));
        let dt = elapsed.as_secs_f64().clamp(0.008, 0.048);
        let remaining = self.pending.abs();
        // Rates in sqrt(points) per second. With no acceleration limit,
        // 100 points take about 114 ms by wheel or 53 ms by precision pan.
        // Windows supplies inertia for touchpad deltas. Spend less time
        // replaying them without speeding up a notch or sending more reports.
        let rate = if self.fine { 190. } else { 88. };
        let rest = (remaining.sqrt() - dt * rate).max(0.).powi(2);
        // Merge the last sub-point correction into this move where possible.
        let desired = if rest < 1. {
            remaining
        } else {
            remaining - rest
        };
        let cap = (self.previous_distance.max(Self::MIN_DRAG) * 1.45)
            .min(h * 0.035)
            .max(3.);
        let amount = desired.min(cap) * self.pending.signum();
        if let Some((x, y)) = self.pos {
            let next = (y + amount).clamp(h * 0.055, h * 0.945);
            self.previous_distance = (next - y).abs();
            self.pending -= next - y;
            self.pos = Some((x, next));
            return Step::Move(self.orient((x, next)));
        }
        // The first pair of reports always moves far enough to distinguish a scroll
        // from a tap, including on a high-resolution touchpad.
        let (x, y) = self.anchor;
        let y = if amount > 0. {
            y.clamp(h * 0.08, h * 0.63)
        } else {
            y.clamp(h * 0.37, h * 0.92)
        };
        // If this burst would leave less than one safe drag at the edge,
        // shift the starting point by just that shortfall. Keep the cursor
        // over the same content for longer movements that require a restart.
        let dir = amount.signum();
        let room = if dir > 0. {
            h * 0.945 - y
        } else {
            y - h * 0.055
        };
        let shortfall = remaining - room;
        let y = if (0.0..Self::MIN_DRAG).contains(&shortfall) {
            y - dir * shortfall
        } else {
            y
        };
        let dy = (remaining * 0.12).clamp(Self::MIN_DRAG, 24.).min(remaining) * dir;
        self.previous_distance = dy.abs();
        self.pending -= dy;
        self.pos = Some((x, y + dy));
        Step::Begin(self.orient((x, y)), self.orient((x, y + dy)))
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct WheelOptions {
    pub speed: u8,
    pub reversed: bool,
    pub back: bool,
    pub switcher: bool,
}
impl Default for WheelOptions {
    fn default() -> Self {
        Self {
            speed: 3,
            reversed: false,
            back: false,
            switcher: false,
        }
    }
}

// Precision touchpads are normally translated by Windows into wheel messages.
// Lock each burst to one axis and at most one navigation command, including inertia.
#[derive(Debug, Copy, Clone, PartialEq)]
pub enum Route {
    Scroll { horizontal: bool, delta: f64 },
    Back,
    Switcher,
    Ignore,
}
#[derive(Default)]
pub struct Pan {
    last: Option<Instant>,
    shift: bool,
    on_bar: bool,
    horizontal: Option<bool>,
    net: [i32; 2],
    fired: bool,
}
impl Pan {
    pub fn feed(
        &mut self,
        now: Instant,
        hwheel: bool,
        on_bar: bool,
        delta: i16,
        shift: bool,
        options: WheelOptions,
    ) -> Route {
        if delta == 0 {
            return Route::Ignore;
        }
        if self.shift != shift
            || self
                .last
                .is_none_or(|t| now.duration_since(t) > Duration::from_millis(240))
        {
            *self = Self {
                shift,
                on_bar,
                ..Self::default()
            };
        }
        self.last = Some(now);
        let horizontal = hwheel || shift;
        if self.fired || self.horizontal.is_some_and(|axis| axis != horizontal) {
            return Route::Ignore;
        }
        // Positive WM_MOUSEHWHEEL scrolls right (finger moves left). Shift+wheel
        // down should do the same. Convert to finger motion before routing.
        let mut delta = i32::from(delta);
        if hwheel != options.reversed {
            delta = -delta;
        }
        if self.horizontal.is_none() {
            // Windows reports each axis separately. Keep both until the intended
            // motion clears startup noise, then replay all of the winning delta.
            let axis = usize::from(horizontal);
            let direction = self.net[axis] * delta.signum();
            // An unfinished navigation motion can leave almost a full notch
            // banked. A deliberate turn back should start a fresh scroll.
            // Small corrections and opposing-axis evidence still count when
            // deciding whether a gesture is safe to navigate.
            let can_navigate = !shift
                && ((horizontal && options.back && delta > 0)
                    || (!horizontal && options.switcher && self.on_bar && delta < 0));
            if direction < 0 && delta.abs() >= 18 && !can_navigate {
                self.net[axis] = 0;
            }
            self.net[axis] = (self.net[axis] + delta).clamp(-720, 720);
            delta = self.net[axis];
            let other = self.net[1 - axis].abs();
            // A near-diagonal pan can stay ambiguous. After a full notch, let
            // the larger component scroll, but never navigate on a close call.
            let dominant = delta.abs() * 2 >= other * 3;
            // A lone sideways sample often arrives just before a vertical
            // pan. Require a stronger first horizontal reading and ignore a
            // few units of jitter when recognizing steady vertical motion.
            let threshold = match (horizontal, direction > 0) {
                (false, true) if other <= 6 => 18,
                (true, false) if !shift => 48,
                _ => 32,
            };
            if delta.abs() < threshold || (!dominant && delta.abs() < 120.max(other)) {
                return Route::Ignore;
            }
            // Shift always requests sideways scrolling. Speed affects distance
            // only, never the threshold for issuing a navigation command.
            let back = horizontal && options.back && delta > 0;
            let switcher = !horizontal && options.switcher && self.on_bar && delta < 0;
            if !shift && dominant && (back || switcher) {
                if delta.abs() < 120 {
                    return Route::Ignore;
                }
                self.fired = true;
                return if back { Route::Back } else { Route::Switcher };
            }
            self.horizontal = Some(horizontal);
        }
        let gain = [0.5, 0.75, 1., 1.5, 2.][usize::from(options.speed.clamp(1, 5) - 1)];
        Route::Scroll {
            horizontal,
            delta: f64::from(delta) * gain,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const R: Box2 = Box2(5., 10., 200., 400.);
    const SIZE: Point = (440., 956.);
    fn edge(x: f32, y: f32) -> Option<Edge> {
        Edge::begin(R, x, y, R.point(x, y, SIZE))
    }
    #[test]
    fn cancel_pending_keys_on_focus_loss() {
        let f = Focus::new();
        let queued = f.clone();
        assert!(queued.active());
        f.cancel();
        assert!(!queued.active());
        assert!(Focus::new().active());
    }
    #[test]
    fn continuous_zoom_has_one_wake_and_uses_the_latest_anchor() {
        let zoom = ZoomBatch::default();
        assert!(zoom.add((80., 70.), 12));
        let queued = zoom.clone();
        for n in 1..10 {
            assert!(!zoom.add((80. + f64::from(n), 70.), 12));
        }
        let (at, factor) = queued.take().unwrap();
        assert_eq!(at, (89., 70.));
        assert!((factor - 1.33).abs() < 1e-6);
        assert!(zoom.add(at, 120));
        for _ in 0..500 {
            assert!(!zoom.add(at, 120));
        }
        assert_eq!(zoom.take().unwrap().1, 2.2);
        assert!(zoom.take().is_none());
    }

    #[test]
    fn zoom_cancels_on_reversal_and_does_not_cross_focus_changes() {
        let mut zoom = ZoomBatch::default();
        let p = (15., 220.);
        assert!(zoom.add(p, 120));
        assert!(!zoom.add(p, -120));
        assert!(zoom.take().is_none());
        assert!(zoom.add(p, 2));
        assert!(zoom.take().is_none());
        assert!(zoom.add(p, -120));
        let old = zoom.clone();
        assert!(zoom.cancel());
        assert!(zoom.add(p, -120));
        assert!(old.take().is_none());
        assert!((zoom.take().unwrap().1 - 1. / 1.33).abs() < 1e-6);
        assert!(!zoom.cancel());
    }

    #[test]
    fn consecutive_drag_motion_has_one_wake_and_preserves_command_order() {
        let mut batch = DragBatch::default();
        let first = batch.clone();
        for n in 0..1_000 {
            assert_eq!(batch.add((n as f64, 80.)), n == 0);
        }
        batch.seal(); // A key, button-up or other ordered command.
        assert!(batch.add((5., 6.)));
        let second = batch.clone();
        assert_eq!(first.take(), Some((999., 80.)));
        assert_eq!(second.take(), Some((5., 6.)));
        assert!(batch.add((12., 34.)));
        batch.cancel(); // Alt-Tab, lost capture, rotation or disconnect.
        assert!(batch.add((56., 78.)));
        assert_eq!(second.take(), None);
        assert_eq!(batch.take(), Some((56., 78.)));
    }
    #[test]
    fn swiping_from_the_clock_or_battery_opens_only_the_intended_panel() {
        for r in [
            Box2(0., 0., 202., 440.),
            Box2(20., 62., 310., 674.),
            Box2(30., 97., 700., 320.),
            Box2(13., 68., 556., 1208.),
        ] {
            let start = r.1 + r.3 * 0.042;
            for (part, panel) in [(0.12, Choice::Alerts), (0.86, Choice::Controls)] {
                let x = r.0 + part * r.2;
                let edge = || Edge::touch(r, x, start, r.point(x, start, SIZE)).unwrap();
                let mut e = edge();
                assert!(e.hold());
                assert_eq!(e.check(x, start + 16., false), Choice::Wait);
                assert!(!e.hold());
                assert_eq!(e.check(x + 4., start + 48., true), panel);
                assert_eq!(edge().check(x, start, true), Choice::Pass);
                assert_eq!(edge().check(x - 16., start + 1., false), Choice::Pass);
                assert!(Edge::touch(r, x, start + 28., r.point(x, start + 28., SIZE)).is_none());
            }
            let x = r.0 + r.2 / 2.;
            assert!(Edge::touch(r, x, start, r.point(x, start, SIZE)).is_none());
        }
    }
    #[test]
    fn bottom_center_home_without_tapping() {
        for y in [406., 414.] {
            let mut e = edge(105., y).unwrap();
            assert_eq!(e.hold(), y < 410.);
            assert_eq!(e.check(107., 377., false), Choice::Wait);
            assert!(!e.hold());
            assert_eq!(e.check(108., 372., true), Choice::Home);
        }
        assert!(edge(6., 405.).is_none());
        assert!(edge(105., 366.).is_none());
    }
    #[test]
    fn ordinary_taps_and_horizontal_pans_pass_through() {
        let mut e = edge(105., 408.).unwrap();
        assert!(e.phone.is_some());
        assert_eq!(e.check(106., 408., true), Choice::Pass);
        assert_eq!(e.check(135., 405., false), Choice::Pass);
        assert_eq!(
            edge(104., 412.).unwrap().check(104., 412., true),
            Choice::Cancel
        );
        assert_eq!(e.check(104., 395., true), Choice::Cancel);
    }
    #[test]
    fn bottom_wheel_notch_scrolls_by_default() {
        let r = Box2(0., 0., 320., 695.);
        for y in [350., 689.] {
            let bar = Edge::begin(r, 160., y, r.point(160., y, SIZE)).is_some();
            assert_eq!(bar, y == 689.);
            let route = Pan::default().feed(
                Instant::now(),
                false,
                bar,
                -120,
                false,
                WheelOptions::default(),
            );
            assert_eq!(
                route,
                Route::Scroll {
                    horizontal: false,
                    delta: -120.
                }
            );
        }
    }
    #[test]
    fn tiny_sideways_start_does_not_swallow_vertical_scroll() {
        let mut p = Pan::default();
        let t = Instant::now();
        let opts = WheelOptions::default();
        assert_eq!(p.feed(t, true, false, -1, false, opts), Route::Ignore);
        for ms in [10, 270] {
            assert_eq!(
                p.feed(
                    t + Duration::from_millis(ms),
                    false,
                    false,
                    -120,
                    false,
                    opts
                ),
                Route::Scroll {
                    horizontal: false,
                    delta: -120.
                }
            );
        }
    }
    #[test]
    fn initial_sideways_drift_does_not_lock_a_vertical_scroll() {
        let opts = WheelOptions::default();
        let t = Instant::now();
        let mut pan = Pan::default();
        assert_eq!(pan.feed(t, true, false, 35, false, opts), Route::Ignore);
        assert_eq!(
            pan.feed(t, false, false, -60, false, opts),
            Route::Scroll {
                horizontal: false,
                delta: -60.
            }
        );
        let mut pan = Pan::default();
        assert_eq!(pan.feed(t, true, false, 3, false, opts), Route::Ignore);
        assert_eq!(pan.feed(t, false, false, -9, false, opts), Route::Ignore);
        assert_eq!(
            pan.feed(t, false, false, -9, false, opts),
            Route::Scroll {
                horizontal: false,
                delta: -18.
            }
        );
    }

    #[test]
    fn aborting_a_navigation_swipe_does_not_bank_motion_in_the_old_direction() {
        let opts = WheelOptions {
            back: true,
            switcher: true,
            ..Default::default()
        };
        let t = Instant::now();
        for horizontal in [true, false] {
            let mut pan = Pan::default();
            assert_eq!(
                pan.feed(t, horizontal, true, -108, false, opts),
                Route::Ignore
            );
            assert_eq!(
                pan.feed(t, horizontal, true, 64, false, opts),
                Route::Scroll {
                    horizontal,
                    delta: if horizontal { -64. } else { 64. }
                }
            );
            let mut jitter = Pan::default();
            assert_eq!(
                jitter.feed(t, horizontal, true, -108, false, opts),
                Route::Ignore
            );
            assert_eq!(
                jitter.feed(t, horizontal, true, 1, false, opts),
                Route::Ignore
            );
            assert_eq!(
                jitter.feed(t, horizontal, true, -12, false, opts),
                Route::Ignore
            );
            let intended = if horizontal {
                Route::Back
            } else {
                Route::Switcher
            };
            assert_eq!(jitter.feed(t, horizontal, true, -1, false, opts), intended);
        }
    }
    #[test]
    fn precision_pans_keep_the_winning_delta_and_lock_until_idle() {
        let mut p = Pan::default();
        let t = Instant::now();
        let opts = WheelOptions::default();
        assert_eq!(p.feed(t, false, false, -26, false, opts), Route::Ignore);
        assert_eq!(p.feed(t, true, false, -34, false, opts), Route::Ignore);
        assert_eq!(
            p.feed(t, true, false, -20, false, opts),
            Route::Scroll {
                horizontal: true,
                delta: 54.
            }
        );
        assert_eq!(p.feed(t, false, false, -120, false, opts), Route::Ignore);
        assert_eq!(
            p.feed(t, true, false, -1, false, opts),
            Route::Scroll {
                horizontal: true,
                delta: 1.
            }
        );
    }
    #[test]
    fn ambiguous_diagonal_motion_scrolls_even_with_navigation_enabled() {
        let mut p = Pan::default();
        let t = Instant::now();
        let opts = WheelOptions {
            back: true,
            switcher: true,
            ..Default::default()
        };
        assert_eq!(p.feed(t, true, true, -90, false, opts), Route::Ignore);
        assert_eq!(
            p.feed(t, false, true, -120, false, opts),
            Route::Scroll {
                horizontal: false,
                delta: -120.
            }
        );
        assert_eq!(p.feed(t, true, true, -120, false, opts), Route::Ignore);
    }
    #[test]
    fn optional_navigation_threshold_direction_and_inertia() {
        use Route::*;
        let mut p = Pan::default();
        let mut t = Instant::now();
        let mut opts = WheelOptions {
            back: true,
            switcher: true,
            speed: 5,
            ..Default::default()
        };
        assert_eq!(p.feed(t, true, false, -90, false, opts), Ignore);
        assert_eq!(p.feed(t, true, false, -30, false, opts), Back);
        assert_eq!(p.feed(t, true, false, -400, false, opts), Ignore);
        assert_eq!(p.feed(t, false, true, -200, false, opts), Ignore);
        t += Duration::from_millis(300);
        assert_eq!(p.feed(t, false, true, -120, false, opts), Switcher);
        assert_eq!(p.feed(t, false, true, -120, false, opts), Ignore);
        t += Duration::from_millis(300);
        let vertical = Scroll {
            horizontal: false,
            delta: -240.,
        };
        assert_eq!(p.feed(t, false, false, -120, false, opts), vertical);
        assert_eq!(p.feed(t, true, false, -300, false, opts), Ignore);
        assert_eq!(p.feed(t, false, true, -120, false, opts), vertical);
        t += Duration::from_millis(300);
        opts.reversed = true;
        assert_eq!(p.feed(t, true, false, 120, false, opts), Back);
        t += Duration::from_millis(300);
        assert_eq!(p.feed(t, false, true, 120, false, opts), Switcher);
    }
    #[test]
    fn shift_wheel_bypasses_navigation_and_changes_axis_immediately() {
        let mut p = Pan::default();
        let t = Instant::now();
        let opts = WheelOptions {
            back: true,
            switcher: true,
            ..Default::default()
        };
        let vertical = Route::Scroll {
            horizontal: false,
            delta: -120.,
        };
        assert_eq!(p.feed(t, false, false, -120, false, opts), vertical);
        for delta in [-120, 120] {
            let sideways = Route::Scroll {
                horizontal: true,
                delta: f64::from(delta),
            };
            assert_eq!(p.feed(t, false, true, delta, true, opts), sideways);
            assert_eq!(p.feed(t, true, false, -delta, true, opts), sideways);
        }
        assert_eq!(p.feed(t, false, false, -120, false, opts), vertical);
    }
    #[test]
    fn both_axes_support_five_speeds_and_reversal() {
        let t = Instant::now();
        for (speed, units) in [(1, 60.), (2, 90.), (3, 120.), (4, 180.), (5, 240.)] {
            for reversed in [false, true] {
                let opts = WheelOptions {
                    speed,
                    reversed,
                    ..Default::default()
                };
                for horizontal in [true, false] {
                    let delta = if reversed != horizontal {
                        units
                    } else {
                        -units
                    };
                    assert_eq!(
                        Pan::default().feed(t, horizontal, true, -120, false, opts),
                        Route::Scroll { horizontal, delta }
                    );
                }
            }
        }
    }
    #[test]
    fn tiny_trackpad_motions_never_tap() {
        let batch = WheelBatch::default();
        assert!(Wheel::inside(R, 0., 30., SIZE, false, 120.).is_none());
        assert!(Wheel::inside(R, 30., 30., SIZE, false, 0.).is_none());
        let w = Wheel::inside(R, 100., 120., SIZE, false, 2.).unwrap();
        assert!(batch.add(w));
        assert!(!batch.add(w));
        let mut s = Scroll::default();
        s.add(batch.take().unwrap(), SIZE);
        assert_eq!(s.step(Instant::now()), Step::Idle);
        assert!(batch.take().is_none());
        for i in 0..1000 {
            assert_eq!(batch.add(w), i == 0);
        }
        assert_eq!(batch.take().unwrap().delta, 720.);
    }
    #[test]
    fn axis_change_drops_stale_momentum_and_lifts_before_the_next_drag() {
        let v = Wheel::new((180., 210.), false, -120.);
        let h = Wheel::new(v.at, true, 120.);
        let batch = WheelBatch::default();
        assert!(batch.add(v));
        assert!(!batch.add(h));
        let mut s = Scroll::default();
        s.add(v, SIZE);
        assert!(matches!(s.step(Instant::now()), Step::Begin(..)));
        s.add(batch.take().unwrap(), SIZE);
        assert_eq!(s.step(Instant::now()), Step::Lift);
        assert!(s.moving());
        assert!(
            matches!(s.step(Instant::now()), Step::Begin((x, y), (xx, yy)) if y == yy && xx - x >= 14.)
        );
        s.add(v, SIZE);
        assert!(s.reset());
        assert_eq!(s.step(Instant::now()), Step::Idle);
    }
    #[test]
    fn precision_start_keeps_small_vertical_deltas_without_tapping() {
        let t = Instant::now();
        let mut p = Pan::default();
        let mut s = Scroll::default();
        for i in 1..=6 {
            let route = p.feed(t, false, false, -3, false, WheelOptions::default());
            if i < 6 {
                assert_eq!(route, Route::Ignore);
            } else {
                assert_eq!(
                    route,
                    Route::Scroll {
                        horizontal: false,
                        delta: -18.
                    }
                );
                s.add(Wheel::new((120., 420.), false, -18.), SIZE);
                assert!(matches!(s.step(t),Step::Begin((_,y),(_,z)) if y-z>=14.));
            }
        }
    }
    #[test]
    fn reversal_discards_both_queued_and_in_flight_momentum() {
        let batch = WheelBatch::default();
        let mut s = Scroll::default();
        let t = Instant::now();
        let down = Wheel::new((190., 480.), false, -480.);
        s.add(down, SIZE);
        let Step::Begin(_, (_, y)) = s.step(t) else {
            panic!()
        };
        assert!(batch.add(down));
        assert!(!batch.add(Wheel::new(down.at, down.horizontal, 30.)));
        let up = batch.take().unwrap();
        assert_eq!(up.delta, 30.);
        s.add(up, SIZE);
        assert!(matches!(s.step(t+Scroll::TICK), Step::Move((_,z)) if z>y));
    }
    #[test]
    fn queued_return_to_the_original_direction_does_not_revive_its_old_tail() {
        let mut s = Scroll::default();
        let batch = WheelBatch::default();
        let anchor = (190., 480.);
        s.add(Wheel::new(anchor, false, -480.), SIZE);
        let now = Instant::now();
        let Step::Begin(_, (_, y)) = s.step(now) else {
            panic!()
        };
        assert!(batch.add(Wheel::new(anchor, false, 120.)));
        for _ in 0..2 {
            assert!(!batch.add(Wheel::new(anchor, false, -5.)));
        }
        s.add(batch.take().unwrap(), SIZE);
        let Step::Move((_, z)) = s.step(now + Scroll::TICK) else {
            panic!()
        };
        assert!(z < y);
        let travel = SIZE.1 * 0.13 * 10. / 120.;
        assert!((y - z + s.pending.abs() - travel).abs() < 1e-6);
        assert!(s.reset());
    }

    #[test]
    fn elapsed_time_preserves_wheel_distance_and_shortens_a_coalesced_fine_pan() {
        // Feed the same 120 units as a single notch and as a burst of
        // 15 touchpad deltas received before the worker can send a report.
        let motion = |pulses: usize, work: u64| {
            let batch = WheelBatch::default();
            for i in 0..pulses {
                assert_eq!(
                    batch.add(Wheel::new((220., 478.), false, -120. / pulses as f64)),
                    i == 0
                );
            }
            let mut s = Scroll::default();
            s.add(batch.take().unwrap(), SIZE);
            let t = Instant::now();
            let Step::Begin((_, origin), (_, mut y)) = s.step(t) else {
                panic!()
            };
            let mut now = t;
            for _ in 0..30 {
                let done = now + Duration::from_millis(work);
                let next = s.after_step(now, done).unwrap();
                assert!(next > done);
                match s.step(next) {
                    Step::Move((_, z)) => {
                        assert!(z < y && y - z <= SIZE.1 * 0.035 + 1e-6);
                        y = z;
                        now = next;
                    }
                    Step::Lift => {
                        assert_eq!(next - done, Scroll::SAMPLE_GAP);
                        assert!((origin - y - SIZE.1 * 0.13).abs() < 0.5);
                        return (now - t).as_millis();
                    }
                    _ => panic!("extra contact"),
                }
            }
            panic!("scroll never ended");
        };
        let notch = motion(1, 6);
        assert!((90..=120).contains(&notch));
        // A coalesced 15-pulse pan finishes in five 12-ms intervals
        // over a fast link or four 22-ms intervals over a slower one.
        assert_eq!(motion(15, 6), 60);
        assert_eq!(motion(15, 20), 88);
        assert!(motion(1, 20) <= 154);
        assert!(motion(1, 95) <= 485);
    }
    #[test]
    fn high_rate_trackpad_resumes_without_spamming_or_lifting() {
        let mut s = Scroll::default();
        let start = Instant::now();
        let w = Wheel::new((120., 480.), false, 14.);
        s.add(w, SIZE);
        assert!(matches!(s.step(start), Step::Begin(..)));
        assert!(!s.moving());
        for ms in 1..=10 {
            let at = start + Duration::from_millis(ms);
            s.add(Wheel::new(w.at, w.horizontal, 1.), SIZE);
            assert_eq!(s.ready_at(at), start + Scroll::TICK);
        }
        assert!(matches!(s.step(start + Scroll::TICK), Step::Move(..)));
        let after_idle = start + Duration::from_millis(50);
        assert_eq!(s.ready_at(after_idle), after_idle);
        assert!(s.reset());
        assert_eq!(s.step(after_idle), Step::Idle);
    }
    #[test]
    fn paced_notch_preserves_distance_and_lifts_once_despite_jitter() {
        for send_ms in [0, 6, 17, 95] {
            let mut t = Instant::now();
            let mut s = Scroll::default();
            s.add(Wheel::new((190., 480.), false, -120.), SIZE);
            let Step::Begin((_, start), (_, mut y)) = s.step(t) else {
                panic!()
            };
            assert!((14.0..=16.).contains(&(start - y)));
            let mut moves = 0;
            while s.moving() {
                let end = t + Duration::from_millis(send_ms);
                let next = Scroll::next_tick(t, end);
                assert!(next > end);
                if send_ms <= 6 {
                    assert_eq!(next - t, Scroll::TICK);
                }
                t = next;
                let Step::Move((_, z)) = s.step(t) else {
                    panic!()
                };
                assert!(z < y && y - z <= SIZE.1 * 0.035 + 0.001);
                y = z;
                moves += 1;
                assert!(moves < 30);
            }
            assert!((start - y - SIZE.1 * 0.13).abs() < 0.5);
            assert_eq!(s.step(t), Step::Lift);
            assert_eq!(s.step(t), Step::Idle);
        }
    }
    #[test]
    fn scroll_bounds_both_directions_and_lifts() {
        for horizontal in [false, true] {
            for delta in [-720., -120., 120., 720.] {
                for at in [(0., 0.), (220., 478.), SIZE] {
                    let mut s = Scroll::default();
                    s.add(Wheel::new(at, horizontal, delta), SIZE);
                    let mut down = false;
                    let mut lifts = 0;
                    for _ in 0..100 {
                        match s.step(Instant::now()) {
                            Step::Begin((x, y), (xx, yy)) => {
                                assert!(!down && x > 0. && x < SIZE.0 && y > 0. && y < SIZE.1);
                                if horizontal {
                                    assert!(y == yy && (xx - x) * delta.signum() >= 13.99);
                                } else {
                                    assert!(x == xx && (yy - y) * delta.signum() >= 13.99);
                                }
                                down = true;
                            }
                            Step::Move((x, y)) => {
                                assert!(down && x > 0. && x < SIZE.0 && y > 0. && y < SIZE.1)
                            }
                            Step::Lift => {
                                assert!(down);
                                down = false;
                                lifts += 1;
                            }
                            Step::Idle => break,
                        }
                    }
                    assert!(lifts > 0 && !down && !s.moving());
                    assert!(!s.reset());
                }
            }
        }
    }

    #[test]
    fn short_edge_overrun_delivers_exact_travel_without_leaking_to_next_notch() {
        for horizontal in [false, true] {
            for dir in [-1., 1.] {
                let mut scroll = Scroll::default();
                let size = if horizontal { (956., 440.) } else { SIZE };
                let mut cursor = 415.;
                if dir > 0. {
                    cursor = 956. - cursor;
                }
                let at = if horizontal {
                    (cursor, 200.)
                } else {
                    (200., cursor)
                };
                let mut t = Instant::now();
                for notches in [3., 1.] {
                    scroll.add(Wheel::new(at, horizontal, dir * 120. * notches), size);
                    let along = |p: Point| if horizontal { p.0 } else { p.1 };
                    let Step::Begin(start, mut end) = scroll.step(t) else {
                        panic!()
                    };
                    assert!((along(start) - cursor).abs() < 14.);
                    for _ in 0..50 {
                        let done = t + Duration::from_millis(6);
                        t = scroll.after_step(t, done).unwrap();
                        match scroll.step(t) {
                            Step::Move(p) => end = p,
                            Step::Lift => {
                                assert_eq!(t - done, Scroll::SAMPLE_GAP);
                                assert_eq!(scroll.after_step(t, t), None);
                                break;
                            }
                            _ => panic!("unexpected second contact"),
                        }
                    }
                    assert!((along(end) - along(start) - dir * 124.28 * notches).abs() < 0.5);
                    assert_eq!(scroll.pending, 0.);
                    t += Duration::from_secs(1);
                }
            }
        }
    }

    #[test]
    fn still_reports_share_the_existing_rest_and_a_reversal_can_resume_the_contact() {
        let t = Instant::now();
        let mut s = Scroll::default();
        let w = Wheel::new((200., 478.), false, -14.);
        s.add(w, SIZE);
        let Step::Begin(_, (_, y)) = s.step(t) else {
            panic!()
        };
        let mut deadline = s.after_step(t, t).unwrap();
        for i in 1..=4 {
            assert!(s.settling());
            assert_eq!(deadline - t, Scroll::SAMPLE_GAP * i);
            let done = deadline;
            deadline = s.after_sample(done);
            assert_eq!(s.ready_at(done + Duration::from_millis(5)), deadline);
        }
        assert_eq!(deadline - t, Duration::from_millis(80));
        let before_lift = deadline - Duration::from_millis(10);
        s.add(Wheel::new(w.at, false, 16.), SIZE);
        assert!(!s.settling());
        assert_eq!(s.ready_at(before_lift), before_lift);
        assert!(matches!(s.step(before_lift), Step::Move((_, z)) if z > y));
        assert!(s.reset());
        assert!(!s.settling());
    }

    #[test]
    fn sustained_edge_movement_settles_without_starving_the_next_contact() {
        let mut s = Scroll::default();
        let mut t = Instant::now();
        let w = Wheel::new((200., 478.), false, -720.);
        s.add(w, SIZE);
        let mut lifts = 0;
        for _ in 0..100 {
            let action = s.step(t);
            let done = t + Duration::from_millis(5);
            if action == Step::Lift {
                lifts += 1;
            }
            let Some(next) = s.after_step(t, done) else {
                break;
            };
            if s.at_edge() {
                assert_eq!(next - done, Scroll::SAMPLE_GAP);
                for ms in 1..=15 {
                    s.add(Wheel::new(w.at, w.horizontal, -1.), SIZE);
                    assert_eq!(s.ready_at(done + Duration::from_millis(ms)), next);
                }
            }
            t = next;
        }
        assert_eq!(lifts, 2);
        assert!(!s.reset());
    }

    #[test]
    fn rapid_reversals_share_one_tick_and_axis_changes_allow_a_rest() {
        let mut s = Scroll::default();
        let start = Instant::now();
        let w = Wheel::new((190., 480.), false, -480.);
        s.add(w, SIZE);
        let Step::Begin(_, (_, y)) = s.step(start) else {
            panic!()
        };
        s.after_step(start, start + Duration::from_millis(2));
        for ms in 3..=11 {
            let delta = if ms % 2 == 0 { -120. } else { 120. };
            s.add(Wheel::new(w.at, w.horizontal, delta), SIZE);
            assert_eq!(
                s.ready_at(start + Duration::from_millis(ms)),
                start + Scroll::TICK
            );
        }
        let tick = start + Scroll::TICK;
        assert!(matches!(s.step(tick), Step::Move((_, z)) if z > y));
        let done = tick + Duration::from_millis(9);
        s.after_step(tick, done);
        s.add(Wheel::new(w.at, true, -120.), SIZE);
        let lift = s.ready_at(done + Duration::from_millis(4));
        assert_eq!(lift - done, Scroll::SAMPLE_GAP);
        assert_eq!(s.step(lift), Step::Lift);
        let next = s.after_step(lift, lift).unwrap();
        assert!(matches!(s.step(next), Step::Begin((x, y), (xx, yy)) if xx < x && yy == y));
    }

    #[test]
    fn reverse_away_from_edge_without_lifting_and_forget_late_tiny_remainders() {
        let mut s = Scroll::default();
        let mut t = Instant::now();
        let w = Wheel::new((200., 478.), false, -720.);
        s.add(w, SIZE);
        for _ in 0..50 {
            s.step(t);
            let next = s.after_step(t, t).unwrap();
            if s.at_edge() {
                break;
            }
            t = next;
        }
        assert!(s.at_edge());
        s.add(Wheel::new(w.at, w.horizontal, 30.), SIZE);
        let reverse = s.ready_at(t);
        assert_eq!(reverse - t, Scroll::TICK);
        assert!(matches!(s.step(reverse),Step::Move((_,y)) if y>SIZE.1*0.055));
        s.after_step(reverse, reverse);
        // A small additional wheel pulse arrives after the original down.
        s.add(Wheel::new(w.at, w.horizontal, -10.), SIZE);
        t = reverse;
        for _ in 0..20 {
            t = s.ready_at(t);
            s.step(t);
            if s.after_step(t, t).is_none() {
                break;
            }
        }
        assert_eq!(s.pending, 0.);
        assert!(!s.reset());
        s.add(Wheel::new(w.at, w.horizontal, -120.), SIZE);
        assert!((s.pending + 124.28).abs() < 1e-6);
    }
}
