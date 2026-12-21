//! Fullscreen is a temporary layout of the normal viewer. Occlusion only
//! suppresses preview work. The connection, recorder and audio keep running.
use super::*;
use std::cell::Cell;

const OCCLUSION_TIMER: usize = 1811;
const INTERVAL_MS: u32 = 500;

#[derive(Default)]
pub(super) struct State {
    timer: Cell<bool>,
    hidden: Cell<bool>,
    previous: Option<Click>,
}

#[derive(Clone, Copy)]
struct Click {
    x: i32,
    y: i32,
    time: u32,
}

impl Click {
    fn follows(self, other: Self, interval: u32, dx: i32, dy: i32) -> bool {
        // GetMessageTime wraps about every 49 days.
        self.time.wrapping_sub(other.time) <= interval
            && (self.x - other.x).abs() <= dx / 2
            && (self.y - other.y).abs() <= dy / 2
    }
}

// The OS may draw a transparent resize border outside the real frame.
// Only use visibly opaque, ordinary rectangular top-level windows. Unknown
// effects or an inaccessible desktop leave the native preview running.
fn opaque_style(flags: u32) -> bool {
    flags & (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP).0 == 0
}

fn visible_frame(hwnd: HWND) -> Option<RECT> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || !opaque_style(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32)
        {
            return None;
        }
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
        .ok()?;
        let mut frame = RECT::default();
        if cloaked != 0 {
            return None;
        }
        // An explicitly rectangular region is common on older Win32 apps.
        // Complex regions may have holes. Do not count those as opaque.
        let mut region = RECT::default();
        let shaped = match GetWindowRgnBox(hwnd, &mut region) {
            RGN_ERROR => false,
            SIMPLEREGION => true,
            _ => return None,
        };
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut frame as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
        .ok()?;
        if shaped {
            let mut window = RECT::default();
            GetWindowRect(hwnd, &mut window).ok()?;
            frame.left = frame.left.max(window.left.saturating_add(region.left));
            frame.right = frame.right.min(window.left.saturating_add(region.right));
            frame.top = frame.top.max(window.top.saturating_add(region.top));
            frame.bottom = frame.bottom.min(window.top.saturating_add(region.bottom));
        }
        // Leave an inset for rounded frame corners on unmaximized windows.
        if !IsZoomed(hwnd).as_bool() {
            let pad = (GetDpiForWindow(hwnd).max(96) / 8) as i32;
            frame.top = frame.top.saturating_add(pad);
            frame.bottom = frame.bottom.saturating_sub(pad);
        }
        (frame.right > frame.left && frame.bottom > frame.top).then_some(frame)
    }
}

// Subtract ordinary windows above the viewer in z order. Two tiled
// windows can hide the client together. Bound the number of fragments
// and avoid allocating GDI handles or keeping foreign window identities.
#[derive(Default)]
struct Visible {
    rects: [RECT; 16],
    count: usize,
}

impl Visible {
    fn add(&mut self, r: RECT) -> Option<()> {
        if r.left < r.right && r.top < r.bottom {
            *self.rects.get_mut(self.count)? = r;
            self.count += 1;
        }
        Some(())
    }

    fn subtract(&mut self, cover: RECT) -> Option<()> {
        let mut next = Self::default();
        for &r in &self.rects[..self.count] {
            let left = r.left.max(cover.left);
            let top = r.top.max(cover.top);
            let right = r.right.min(cover.right);
            let bottom = r.bottom.min(cover.bottom);
            if left >= right || top >= bottom {
                next.add(r)?;
                continue;
            }
            next.add(RECT { bottom: top, ..r })?;
            next.add(RECT { top: bottom, ..r })?;
            next.add(RECT {
                top,
                bottom,
                right: left,
                ..r
            })?;
            next.add(RECT {
                top,
                bottom,
                left: right,
                ..r
            })?;
        }
        *self = next;
        Some(())
    }
}

fn covered_by_windows(hwnd: HWND) -> bool {
    unsafe {
        let mut client = RECT::default();
        let mut origin = POINT::default();
        if GetClientRect(hwnd, &mut client).is_err()
            || client.right <= 0
            || client.bottom <= 0
            || !ClientToScreen(hwnd, &mut origin).as_bool()
        {
            return false;
        }
        // In a side-by-side or pinned viewer, a single visible point can
        // rule out occlusion without walking the desktop or querying DWM.
        let center = POINT {
            x: origin.x.saturating_add(client.right / 2),
            y: origin.y.saturating_add(client.bottom / 2),
        };
        if WindowFromPoint(center) == hwnd {
            return false;
        }
        let mut visible = Visible::default();
        let _ = visible.add(RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x.saturating_add(client.right),
            bottom: origin.y.saturating_add(client.bottom),
        });
        let mut current = hwnd;
        // Do not allow a changing or malformed z order to spin the UI thread.
        for _ in 0..48 {
            let Ok(next) = GetWindow(current, GW_HWNDPREV) else {
                break;
            };
            if next == hwnd || next == current {
                break;
            }
            current = next;
            let Some(frame) = visible_frame(next) else {
                continue;
            };
            if visible.subtract(frame).is_none() {
                return false;
            }
            if visible.count == 0 {
                return true;
            }
        }
    }
    false
}

impl App {
    pub(super) fn fullscreen(&self) -> bool {
        self.ui.fullscreen
    }

    pub(super) fn sync_window_pin(&self) {
        let foreground = !self.inactive && !self.minimized && !self.exiting;
        let restricted = self.ui.mode == Mode::Pair
            || self.fullscreen()
            || (!foreground && unsafe { IsZoomed(self.hwnd).as_bool() });
        floating::sync_pin(self.hwnd, restricted, foreground);
    }

    fn refresh_fullscreen(&mut self, on: bool) {
        self.ui.fullscreen = on;
        self.sync_window_pin();
        self.window18.previous = None;
        self.view = View::default();
        self.ui.hover = None;
        self.resize_canvas = None;
        self.update_limit();
        panel::refresh();
        self.redraw();
    }

    pub(super) fn exit_fullscreen(&mut self) {
        if self.fullscreen() {
            // Restore the window before releasing input. An input failure can
            // synchronously call App::stop(), which also exits fullscreen.
            floating::exit_fullscreen(self.hwnd);
            self.refresh_fullscreen(false);
            if self.focus.is_some() || self.finger || self.right {
                self.leave_viewer();
            } else {
                self.cut_wheel();
            }
        }
    }

    pub(super) fn toggle_fullscreen(&mut self) {
        if self.fullscreen() {
            self.exit_fullscreen();
        } else if self.ui.live()
            && !self.ui.floating
            && !self.minimized
            && !self.moving
            && !self.finger
            && !self.right
            && !self.covered()
        {
            self.disarm();
            self.cut_wheel();
            if self.ui.live() && floating::enter_fullscreen(self.hwnd) {
                self.refresh_fullscreen(true);
            }
        }
    }

    pub(super) fn occluded(&self) -> bool {
        self.window18.hidden.get()
    }

    pub(super) fn sync_occlusion(&self) {
        let needed = self.inactive
            && !self.minimized
            && !self.exiting
            && !self.covered()
            && !self.ui.audio_only
            && self.mailbox.is_some()
            && self.ui.live();
        if needed && !self.window18.timer.get() {
            let active =
                unsafe { SetTimer(Some(self.hwnd), OCCLUSION_TIMER, INTERVAL_MS, None) != 0 };
            self.window18.timer.set(active);
        } else if !needed {
            if self.window18.timer.replace(false) {
                let _ = unsafe { KillTimer(Some(self.hwnd), OCCLUSION_TIMER) };
            }
            if self.window18.hidden.replace(false) && !self.minimized && !self.exiting {
                self.redraw();
            }
        }
    }

    fn occlusion_tick(&mut self) {
        self.sync_occlusion();
        if !self.window18.timer.get() {
            return;
        }
        let hidden = covered_by_windows(self.hwnd);
        if hidden == self.window18.hidden.replace(hidden) {
            return;
        }
        if hidden {
            self.cancel_benchmark();
            self.end_trim();
            self.turned = Rotated::default();
            if let Some(mail) = &self.mailbox {
                mail.trim_spare();
            }
        } else {
            self.redraw();
        }
        self.update_limit();
    }

    fn header(&self, x: i32, y: i32) -> bool {
        if !self.ui.live()
            || self.ui.floating
            || self.minimized
            || self.moving
            || self.finger
            || self.right
            || self.covered()
            || self.scale <= 0.
        {
            return false;
        }
        let (x, y) = (x as f32 / self.scale, y as f32 / self.scale);
        x >= 0.
            && (0.0..61.).contains(&y)
            && self.view.hit(x, y).is_none()
            && self.view.screen.is_none_or(|screen| !screen.contains(x, y))
    }

    pub(super) fn window_message(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
        match msg {
            WM_TIMER if wp.0 == OCCLUSION_TIMER => {
                self.occlusion_tick();
                return true;
            }
            WM_NCLBUTTONDBLCLK
                if wp.0 as u32 == HTCAPTION
                    && self.ui.live()
                    && !self.ui.floating
                    && !self.covered() =>
            {
                self.toggle_fullscreen();
                return true;
            }
            WM_LBUTTONDOWN => {
                // Keep the normal pair of down/up messages for phone taps.
                // CS_DBLCLKS would replace the second tap with a different event.
                let old = self.window18.previous.take();
                let x = lp.0 as i16 as i32;
                let y = (lp.0 >> 16) as i16 as i32;
                if self.header(x, y) {
                    let click = Click {
                        x,
                        y,
                        time: unsafe { GetMessageTime() } as u32,
                    };
                    if old.is_some_and(|first| unsafe {
                        let dpi = GetDpiForWindow(self.hwnd).max(96);
                        click.follows(
                            first,
                            GetDoubleClickTime(),
                            GetSystemMetricsForDpi(SM_CXDOUBLECLK, dpi),
                            GetSystemMetricsForDpi(SM_CYDOUBLECLK, dpi),
                        )
                    }) {
                        self.toggle_fullscreen();
                        return true;
                    }
                    self.window18.previous = Some(click);
                }
            }
            WM_RBUTTONDOWN | WM_NCLBUTTONDOWN | WM_XBUTTONDOWN | WM_MBUTTONDOWN | WM_CANCELMODE
            | WM_KILLFOCUS | WM_SIZE => {
                self.window18.previous = None;
            }
            _ => {}
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn covered_only_after_the_last_visible_pixel_is_hidden() {
        let mut visible = Visible::default();
        visible.add(rect(-240, 30, 130, 410)).unwrap();
        visible.subtract(rect(-500, 0, 0, 500)).unwrap();
        visible.subtract(rect(1, -40, 400, 500)).unwrap();
        assert_eq!(&visible.rects[..visible.count], &[rect(0, 30, 1, 410)]);
        visible.subtract(rect(0, 30, 1, 410)).unwrap();
        assert_eq!(visible.count, 0);
    }

    #[test]
    fn partial_cover_or_uncertain_shape_stays_visible() {
        let mut visible = Visible::default();
        visible.add(rect(0, 0, 100, 100)).unwrap();
        visible.subtract(rect(10, 10, 90, 90)).unwrap();
        assert_eq!(visible.count, 4);
        let area: i32 = visible.rects[..visible.count]
            .iter()
            .map(|r| (r.right - r.left) * (r.bottom - r.top))
            .sum();
        assert_eq!(area, 3600);
        assert!(opaque_style(0));
        assert!(!opaque_style(WS_EX_LAYERED.0 | WS_EX_TOPMOST.0));
        assert!(!opaque_style(WS_EX_TRANSPARENT.0));
        assert!(!opaque_style(WS_EX_NOREDIRECTIONBITMAP.0));
    }

    #[test]
    fn many_overlapping_windows_fall_back_to_rendering() {
        let mut visible = Visible::default();
        visible.add(rect(0, 0, 100, 100)).unwrap();
        for x in 1..16 {
            visible.subtract(rect(x * 2, 0, x * 2 + 1, 100)).unwrap();
        }
        assert!(visible.subtract(rect(32, 0, 33, 100)).is_none());
        assert_eq!(visible.count, 16);
    }

    #[test]
    fn click_pair_obeys_system_time_position_and_message_wrap() {
        let first = Click {
            x: 100,
            y: 35,
            time: u32::MAX - 10,
        };
        let second = Click {
            x: 101,
            y: 33,
            time: 114,
        };
        assert!(second.follows(first, 500, 4, 4));
        assert!(!second.follows(first, 120, 4, 4));
        assert!(!second.follows(first, 500, 4, 2));
    }

    #[test]
    fn occlusion_checks_stop_when_revealed_minimized_or_not_streaming() {
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                1,
                1,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .unwrap();
            let mut app = App::new(hwnd, Preferences::read(&serde_json::Value::Null), 1.);
            app.ui.mode = Mode::Live;
            app.mailbox = Some(crate::picture::Mailbox::default());
            app.sync_occlusion();
            assert!(!app.window18.timer.get());
            app.inactive = true;
            app.sync_occlusion();
            assert!(app.window18.timer.get());
            app.window18.hidden.set(true);
            app.inactive = false;
            app.sync_occlusion();
            assert!(!app.occluded() && !app.window18.timer.get());
            app.inactive = true;
            app.minimized = true;
            app.sync_occlusion();
            assert!(!app.window18.timer.get());
            app.minimized = false;
            app.ui.audio_only = true;
            app.sync_occlusion();
            assert!(!app.window18.timer.get());
            app.ui.audio_only = false;
            app.mailbox = None;
            app.sync_occlusion();
            assert!(!app.window18.timer.get());
            DestroyWindow(hwnd).unwrap();
        }
    }

    #[test]
    fn pairing_survives_minimize_and_cannot_retry_after_the_phone_connects() {
        let mut a = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        a.ui.mode = Mode::Pair;
        a.prefs.stop_minimized = true;
        a.worker = Some(Worker::inert());
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        a.windows_discovery = Some(tx);
        a.size_changed(true);
        assert!(a.ui.mode == Mode::Pair && a.worker.is_some());
        a.size_changed(false);
        a.activate(Action::WindowsDiscovery);
        assert!(rx.try_recv().is_ok());
        assert!(!a.ui.can_activate(Action::WindowsDiscovery));
        a.ui.windows_discovery = false;
        a.tx.send((
            a.generation,
            None,
            Event::PairDeadline(Instant::now() + Duration::from_secs(180)),
        ))
        .unwrap();
        a.events();
        assert!(!a.ui.can_activate(Action::WindowsDiscovery));
        a.key(27, true, false);
        assert!(a.ui.mode == Mode::Closing);
        a.tx.send((a.generation, None, Event::Done)).unwrap();
        a.events();
        assert!(a.ui.idle());
    }

    // Exercise real Win32 z-order without showing the test window or
    // taking foreground focus. Wine's headless driver lacks top-level windows.
    #[cfg(target_env = "msvc")]
    #[test]
    fn pairing_and_fullscreen_suspend_a_saved_pin_until_foreground() {
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                420,
                660,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let mut a = App::new(hwnd, Preferences::read(&serde_json::Value::Null), 1.);
            let topmost = || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
            floating::set_pinned(hwnd, true);
            assert!(topmost());
            a.ui.mode = Mode::Pair;
            a.sync_window_pin();
            assert!(!topmost());
            assert_eq!(floating::save(hwnd)["alwaysOnTop"], true);
            a.inactive = true;
            a.ui.mode = Mode::Idle;
            a.sync_window_pin();
            assert!(!topmost());
            a.inactive = false;
            a.sync_window_pin();
            assert!(topmost());
            a.ui.mode = Mode::Live;
            a.ui.fullscreen = true;
            a.sync_window_pin();
            assert!(!topmost());
            a.ui.fullscreen = false;
            a.sync_window_pin();
            assert!(topmost());
            DestroyWindow(hwnd).unwrap();
        }
    }

    #[test]
    fn header_double_click_never_replaces_a_phone_tap_or_command() {
        let mut a = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.5,
        );
        a.ui.mode = Mode::Live;
        a.ui.aspect = 0.46;
        a.view = a.ui.render(&mut Canvas::new(600, 992, 1.5), &a.lang);
        assert!(a.header(108, 40));
        let Box2(l, t, w, h) = a.view.screen.unwrap();
        assert!(!a.header(
            ((l + w * 0.5) * a.scale) as i32,
            ((t + h * 0.5) * a.scale) as i32
        ));
        for (r, _) in &a.view.targets {
            assert!(!a.header(
                ((r.0 + r.2 * 0.5) * a.scale) as i32,
                ((r.1 + r.3 * 0.5) * a.scale) as i32
            ));
        }
        a.ui.floating = true;
        assert!(!a.header(108, 40));
    }
}
