//! Only one unread picture is kept. Keep a spare texture-sized buffer for reuse.
use devicesteer_core::Rotation;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::broadcast::{Receiver, error::RecvError},
    time::{Instant, sleep_until},
};

#[derive(Debug, Default)]
pub struct Picture {
    pub pixels: Vec<u32>,
    pub w: usize,
    pub h: usize,
    pub gpu: bool,
    pub processor: bool,
    pub direct: bool,
    pub decoded: (usize, usize),
    pub arrived: Option<std::time::Instant>,
    pub dropped: u64,
}
impl Picture {
    pub fn orient(&self, r: Rotation, dst: &mut Vec<u32>) -> (usize, usize) {
        let (w, h) = (self.w, self.h);
        dst.resize(w * h, 0);
        let image = &self.pixels[..w * h];
        match r {
            Rotation::R0 => dst.copy_from_slice(image),
            Rotation::R180 => {
                for (out, source) in dst.iter_mut().zip(image.iter().rev()) {
                    *out = *source;
                }
            }
            Rotation::R90 | Rotation::R270 => {
                // Stage entire tiles before writing consecutive pixels. Reading
                // and writing whole spans reduces cache misses for tall frames.
                const TILE: usize = 8;
                for y0 in (0..h).step_by(TILE) {
                    let rows = TILE.min(h - y0);
                    for x0 in (0..w).step_by(TILE) {
                        let cols = TILE.min(w - x0);
                        if rows == TILE && cols == TILE {
                            let mut tile = [[0u32; TILE]; TILE];
                            for (y, line) in tile.iter_mut().enumerate() {
                                let i = (y0 + y) * w + x0;
                                line.copy_from_slice(&image[i..i + TILE]);
                            }
                            for x in 0..TILE {
                                if r == Rotation::R90 {
                                    let i = (x + x0) * h + h - y0 - TILE;
                                    for (y, pixel) in dst[i..i + TILE].iter_mut().rev().enumerate()
                                    {
                                        *pixel = tile[y][x];
                                    }
                                } else {
                                    let i = (w - 1 - x - x0) * h + y0;
                                    for (y, pixel) in dst[i..i + TILE].iter_mut().enumerate() {
                                        *pixel = tile[y][x];
                                    }
                                }
                            }
                        } else {
                            for y in y0..y0 + rows {
                                for x in x0..x0 + cols {
                                    let i = if r == Rotation::R90 {
                                        x * h + h - 1 - y
                                    } else {
                                        (w - 1 - x) * h + y
                                    };
                                    dst[i] = image[y * w + x];
                                }
                            }
                        }
                    }
                }
                return (h, w);
            }
        }
        (w, h)
    }
}
/// Rotations never change between frame arrival and a repaint. Retain the
/// current frame's rotated pixels only while visible in landscape/upside down.
#[derive(Default)]
pub struct Rotated {
    pixels: Vec<u32>,
    ready: Option<(Rotation, usize, usize)>,
}
impl Rotated {
    pub fn invalidate(&mut self) {
        self.ready = None;
    }
    pub fn get(&mut self, picture: &Picture, turn: Rotation) -> (usize, usize, &[u32]) {
        if self.ready.is_none_or(|(r, _, _)| r != turn) {
            let (w, h) = picture.orient(turn, &mut self.pixels);
            self.ready = Some((turn, w, h));
        }
        let (_, w, h) = self.ready.unwrap();
        (w, h, &self.pixels)
    }
}

/// Compare normal output frames from one D3D11 decoder. A single warm-up
/// frame per path excludes initialization, then each path gets five samples.
/// No second conversion, retained frame or timer is needed for the trial.
#[derive(Default)]
pub struct ConversionTrial {
    size: Option<(usize, usize)>,
    cpu: Option<Duration>,
    frames: usize,
    costs: [Duration; 5],
}

#[derive(Debug, PartialEq)]
pub enum TrialStep {
    Collect,
    TryProcessor,
    KeepProcessor,
    UseCpu,
}

impl ConversionTrial {
    pub fn sample(
        &mut self,
        size: (usize, usize),
        hardware: bool,
        processor: bool,
        cost: Duration,
    ) -> TrialStep {
        // The adapter already retries this frame on the CPU if the driver
        // rejects the blit. Never re-enable a failed path or compare sizes.
        if !hardware || processor != self.cpu.is_some() || *self.size.get_or_insert(size) != size {
            return TrialStep::UseCpu;
        }
        if self.frames > 0 {
            self.costs[self.frames - 1] = cost;
        }
        if self.frames < self.costs.len() {
            self.frames += 1;
            return TrialStep::Collect;
        }
        self.costs.sort_unstable();
        let median = self.costs[self.costs.len() / 2];
        const MIN_SAVING: Duration = Duration::from_micros(250);
        let Some(cpu) = self.cpu else {
            if median < MIN_SAVING {
                return TrialStep::UseCpu;
            }
            self.cpu = Some(median);
            self.frames = 0;
            return TrialStep::TryProcessor;
        };
        // A marginal win doesn't justify retaining two extra GPU textures.
        let margin = (cpu / 10).max(MIN_SAVING);
        if cpu.saturating_sub(median) >= margin {
            TrialStep::KeepProcessor
        } else {
            TrialStep::UseCpu
        }
    }
}

// The phone only transmits changed frames. Track the cost of the host output
// path and a short run of tiny inter frames, without reading back GPU pixels.
// A small encoded frame is a hint, not proof that the picture is static.
#[derive(Default)]
pub struct Adaptive {
    tiny: u8,
    pressure: u8,
    overloaded: bool,
}
impl Adaptive {
    pub fn decoded(&mut self, bytes: usize, keyframe: bool) {
        self.tiny = if !keyframe && bytes <= 768 {
            self.tiny.saturating_add(1)
        } else {
            0
        };
    }

    pub fn converted(&mut self, cost: Duration) {
        // Avoid switching modes on a single expensive frame or jitter close
        // to a threshold. Only time spent producing output is measured here.
        if cost >= Duration::from_millis(12) {
            self.pressure = (self.pressure + 1).min(6);
        } else if cost <= Duration::from_millis(9) {
            self.pressure = self.pressure.saturating_sub(1);
        }
        if self.pressure == 6 {
            self.overloaded = true;
        } else if self.pressure == 0 {
            self.overloaded = false;
        }
    }

    pub fn limit(&self) -> u32 {
        if self.tiny >= 8 {
            15
        } else if self.overloaded {
            30
        } else {
            0
        }
    }
}

#[derive(Default)]
struct Queue {
    latest: Option<Picture>,
    spare: Option<Picture>,
    replaced: u64,
    hidden: bool,
    moving: bool,
    stats: bool,
    boost_until: Option<Instant>,
}
impl Queue {
    fn fps(&self, now: Instant, requested: u32, adaptive: u32) -> u32 {
        let rate = if requested != 0 || self.boost_until.is_some_and(|until| until > now) {
            requested
        } else {
            adaptive
        };
        if self.moving && (rate == 0 || rate > 15) {
            15
        } else {
            rate
        }
    }
}

// Keep the window state and the picture it controls under the same lock.
// A frame notification now clones just one Arc. No conversion, I/O or wait
// is performed under this lock.
#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    changed: tokio::sync::Notify,
}
#[derive(Clone, Default)]
pub struct Mailbox(Arc<Shared>);
impl Mailbox {
    pub fn set_window_state(&self, minimized: bool, moving: bool) {
        let mut q = self.0.queue.lock().unwrap();
        if (q.hidden, q.moving) != (minimized, moving) {
            q.hidden = minimized;
            q.moving = moving;
            let discard = if minimized { q.spare.take() } else { None };
            drop(q);
            self.0.changed.notify_waiters();
            drop(discard);
        }
    }

    pub fn set_statistics(&self, enabled: bool) {
        self.0.queue.lock().unwrap().stats = enabled;
    }

    pub fn interact(&self) {
        let mut q = self.0.queue.lock().unwrap();
        let now = Instant::now();
        let wake = q.boost_until.is_none_or(|until| until <= now);
        q.boost_until = Some(now + Duration::from_secs(1));
        drop(q);
        if wake {
            self.0.changed.notify_waiters();
        }
    }

    pub fn publish(&self, mut p: Picture, force: bool) -> bool {
        let mut q = self.0.queue.lock().unwrap();
        let wake = q.latest.is_none();
        // DXGI already displayed the frame. The UI needs metadata for the
        // first frame, rebinds, recovery and statistics, not every Present.
        if wake && p.direct && !force && !q.stats {
            return false;
        }
        if let Some(old) = q.latest.take() {
            // Replacing just the metadata does not drop a displayed frame.
            if !old.direct {
                q.replaced += 1;
            }
            if !q.hidden && !old.direct && q.spare.is_none() {
                q.spare = Some(old);
            }
        }
        p.dropped += q.replaced;
        q.latest = Some(p);
        wake
    }
    pub fn take(&self, previous: Option<Picture>) -> Option<Picture> {
        let mut q = self.0.queue.lock().unwrap();
        if let Some(p) = q.latest.take() {
            // A stalled viewer may already have returned a buffer when a
            // pending picture was replaced. Preserve it on the first take.
            let discard = if !q.hidden
                && let Some(cpu) = previous.filter(|p| !p.direct)
            {
                q.spare.replace(cpu)
            } else {
                None
            };
            drop(q);
            self.0.changed.notify_waiters();
            drop(discard);
            Some(p)
        } else {
            previous
        }
    }

    // Called only when a decoded picture is pending. A timer only runs if a
    // conversion is due. Each received frame still goes through the decoder,
    // so dropping a preview never loses HEVC references or recording samples.
    pub async fn next<T: Clone>(
        &self,
        frames: &mut Receiver<T>,
        last: Option<Instant>,
        requested: u32,
        adaptive: u32,
    ) -> Result<Option<T>, RecvError> {
        // Startup and a clean chain after loss always need acknowledgement,
        // even while the window is minimized.
        let Some(last) = last else { return Ok(None) };
        loop {
            // Register before reading state to close the restore/wait race.
            let changed = self.0.changed.notified();
            let now = Instant::now();
            let (hidden, busy, fps) = {
                let q = self.0.queue.lock().unwrap();
                (
                    q.hidden,
                    q.latest.as_ref().is_some_and(|p| !p.direct),
                    q.fps(now, requested, adaptive),
                )
            };
            if hidden {
                tokio::select! {
                    biased;
                    _ = changed => continue,
                    next = frames.recv() => return next.map(Some),
                }
            }
            let mut interval = match fps {
                0 if frames.is_empty() => Duration::ZERO,
                0 => Duration::from_millis(42),
                rate => Duration::from_secs_f64(1.0 / f64::from(rate)),
            };
            // Avoid a second full-resolution conversion while the previous
            // GDI image is still unread. A bounded wait keeps progress even
            // if UI delivery stalls. Taking the picture wakes us immediately.
            if busy {
                interval = interval.max(Duration::from_millis(96));
            }
            let deadline = last + interval;
            if now >= deadline {
                return Ok(None);
            }
            tokio::select! {
                biased;
                _ = changed => continue,
                next = frames.recv() => return match next {
                    Ok(frame) => Ok(Some(frame)),
                    Err(RecvError::Closed) => Ok(None),
                    Err(err) => Err(err),
                },
                // Recheck window state before rendering if a minimize and
                // the deadline arrive together.
                _ = sleep_until(deadline) => continue,
            }
        }
    }
    /// Return only the unused CPU allocation to the allocator. The UI keeps
    /// its visible picture and any as-yet unread frame is still delivered.
    pub fn trim_spare(&self) {
        let spare = self.0.queue.lock().unwrap().spare.take();
        drop(spare);
    }

    pub fn buffer(&self) -> Picture {
        self.0
            .queue
            .lock()
            .unwrap()
            .spare
            .take()
            .unwrap_or_default()
    }
}

// Align scaled rows for SIMD. Native keeps every visible pixel, including odd
// dimensions, without turning the encoder's padding into part of the picture.
pub fn output_size(w: usize, h: usize, edge: usize) -> (usize, usize) {
    if edge == 0 || w.max(h) <= edge {
        return (w, h);
    }
    let k = edge as f64 / (w.max(h) as f64);
    let width = (((w as f64 * k).round() as usize + 8) / 16 * 16).max(16);
    let height = (((h as f64 * k).round() as usize).div_ceil(2) * 2).max(2);
    (width, height)
}

// The frame reporting a new RTP gap may itself be damaged, even if it is
// marked as a keyframe. Resume only on a subsequent random access point.
#[derive(Default)]
pub struct Continuity {
    lost: u64,
    waiting: bool,
}
#[derive(Debug, PartialEq)]
pub enum Decode {
    Skip,
    Resume,
    Continue,
}
impl Continuity {
    pub fn check(&mut self, lost: u64, keyframe: bool) -> Decode {
        if lost != self.lost {
            self.waiting = true;
            self.lost = lost;
            Decode::Skip
        } else if !self.waiting {
            Decode::Continue
        } else if keyframe {
            self.waiting = false;
            Decode::Resume
        } else {
            Decode::Skip
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trial_batch(trial: &mut ConversionTrial, processor: bool, micros: [u64; 6]) -> TrialStep {
        let mut step = TrialStep::Collect;
        for cost in micros {
            assert_eq!(step, TrialStep::Collect);
            step = trial.sample((1320, 2868), true, processor, Duration::from_micros(cost));
        }
        step
    }

    #[test]
    fn conversion_trial_ignores_setup_and_outliers_and_finishes_in_twelve_frames() {
        let mut trial = ConversionTrial::default();
        assert_eq!(
            trial_batch(&mut trial, false, [0, 5000, 200, 5000, 5000, 100]),
            TrialStep::TryProcessor
        );
        assert_eq!(
            trial_batch(&mut trial, true, [90000, 4000, 4000, 80000, 4000, 99000]),
            TrialStep::KeepProcessor
        );
    }

    #[test]
    fn conversion_trial_requires_both_relative_and_absolute_savings() {
        // Don't allocate processor surfaces if no result could win.
        assert_eq!(
            trial_batch(&mut ConversionTrial::default(), false, [249; 6]),
            TrialStep::UseCpu
        );
        for (cpu, vp, expected) in [
            (5000, 4500, TrialStep::KeepProcessor),
            (5000, 4501, TrialStep::UseCpu),
            (1000, 751, TrialStep::UseCpu),
            (1000, 750, TrialStep::KeepProcessor),
            (1000, 1000, TrialStep::UseCpu),
            (1000, 5000, TrialStep::UseCpu),
        ] {
            let mut trial = ConversionTrial::default();
            assert_eq!(
                trial_batch(&mut trial, false, [cpu; 6]),
                TrialStep::TryProcessor
            );
            assert_eq!(trial_batch(&mut trial, true, [vp; 6]), expected);
        }
    }

    #[test]
    fn conversion_trial_stops_on_software_decode_failed_blit_or_changed_size() {
        let mut cpu = ConversionTrial::default();
        assert_eq!(
            cpu.sample((1320, 2868), false, false, Duration::ZERO),
            TrialStep::UseCpu
        );
        for (size, hardware, vp) in [
            ((1320, 2868), false, false),
            ((1320, 2868), true, false),
            ((2868, 1320), true, true),
        ] {
            let mut trial = ConversionTrial::default();
            assert_eq!(
                trial_batch(&mut trial, false, [5000; 6]),
                TrialStep::TryProcessor
            );
            assert_eq!(
                trial.sample(size, hardware, vp, Duration::from_millis(1)),
                TrialStep::UseCpu
            );
        }
    }

    #[test]
    fn adaptive_keeps_full_speed_for_video_and_backs_off_for_small_changes() {
        let mut pacing = Adaptive::default();
        for _ in 0..120 {
            pacing.decoded(16_384, false);
            pacing.converted(Duration::from_millis(5));
            assert_eq!(pacing.limit(), 0);
        }
        for _ in 0..7 {
            pacing.decoded(768, false);
            assert_eq!(pacing.limit(), 0);
        }
        pacing.decoded(256, false);
        assert_eq!(pacing.limit(), 15);
        pacing.decoded(769, false);
        assert_eq!(pacing.limit(), 0);
        for _ in 0..8 {
            pacing.decoded(64, false);
        }
        assert_eq!(pacing.limit(), 15);
        pacing.decoded(64, true);
        assert_eq!(pacing.limit(), 0);
    }

    #[test]
    fn pressure_requires_sustained_expense_and_recovers_without_oscillating() {
        let mut pacing = Adaptive::default();
        for _ in 0..5 {
            pacing.converted(Duration::from_millis(12));
            assert_eq!(pacing.limit(), 0);
        }
        pacing.converted(Duration::from_millis(15));
        assert_eq!(pacing.limit(), 30);
        for _ in 0..5 {
            pacing.converted(Duration::from_millis(10));
            pacing.converted(Duration::from_millis(9));
            assert_eq!(pacing.limit(), 30);
        }
        pacing.converted(Duration::from_millis(9));
        assert_eq!(pacing.limit(), 0);
    }

    #[tokio::test]
    async fn input_interrupts_an_adaptive_wait_but_respects_explicit_limits() {
        let (_tx, mut rx) = tokio::sync::broadcast::channel::<usize>(2);
        let q = Mailbox::default();
        let pending = q.next(&mut rx, Some(Instant::now()), 0, 15);
        tokio::pin!(pending);
        tokio::select! {
            biased;
            _ = &mut pending => panic!("expected a pending conversion"),
            _ = std::future::ready(()) => {}
        }
        q.interact();
        tokio::select! {
            biased;
            result = &mut pending => assert_eq!(result, Ok(None)),
            _ = std::future::ready(()) => panic!("the boost must wake the pending conversion"),
        }
        let state = q.0.queue.lock().unwrap();
        let end = state.boost_until.unwrap();
        assert_eq!(state.fps(end - Duration::from_millis(1), 0, 15), 0);
        assert_eq!(state.fps(end - Duration::from_millis(1), 24, 15), 24);
        assert_eq!(state.fps(end, 0, 15), 15);
        assert_eq!(state.fps(end, 60, 30), 60);
    }

    fn direct() -> Picture {
        Picture {
            direct: true,
            gpu: true,
            processor: true,
            ..Default::default()
        }
    }

    #[test]
    fn idle_trim_releases_only_the_spare_preserving_display_and_unread_frame() {
        let q = Mailbox::default();
        let make = |pixel| Picture {
            pixels: vec![pixel; 1320 * 2868 + 16],
            w: 1320,
            h: 2868,
            ..Default::default()
        };
        assert!(q.publish(make(2), false));
        let visible = q.take(Some(make(1))).unwrap();
        assert!(q.publish(
            Picture {
                pixels: vec![3; 16],
                ..Default::default()
            },
            false
        ));
        assert!(
            q.0.queue
                .lock()
                .unwrap()
                .spare
                .as_ref()
                .unwrap()
                .pixels
                .capacity()
                >= 1320 * 2868
        );
        q.trim_spare();
        assert_eq!(q.buffer().pixels.capacity(), 0);
        assert_eq!(visible.pixels[0], 2);
        assert_eq!(q.take(None).unwrap().pixels[0], 3);
        q.trim_spare();
    }

    #[test]
    fn direct_display_only_wakes_for_binding_recovery_statistics_or_fallback() {
        let q = Mailbox::default();
        assert!(q.publish(direct(), true));
        assert!(!q.publish(direct(), false));
        assert_eq!(q.take(None).unwrap().dropped, 0);
        for _ in 0..120 {
            assert!(!q.publish(direct(), false));
        }
        assert!(q.take(None).is_none());
        q.set_statistics(true);
        assert!(q.publish(direct(), false));
        let last = q.take(None);
        q.set_statistics(false);
        q.set_window_state(true, false);
        assert!(q.publish(direct(), true));
        let recovered = q.take(last);
        assert!(recovered.as_ref().unwrap().direct);
        q.set_window_state(false, false);
        assert!(q.publish(Picture::default(), false));
        assert!(!q.take(recovered).unwrap().direct);
        assert!(!q.buffer().direct);
    }

    #[tokio::test]
    async fn minimizing_interrupts_a_frame_timer_and_only_restore_or_recovery_resumes() {
        let (tx, mut rx) = tokio::sync::broadcast::channel::<usize>(4);
        let q = Mailbox::default();
        let last = Some(Instant::now());
        q.set_window_state(false, true);
        assert!(q.publish(Picture::default(), false));
        {
            let wait = q.next(&mut rx, last, 0, 0);
            tokio::pin!(wait);
            tokio::select! {
                biased;
                _ = &mut wait => panic!("expected to wait for the UI"),
                _ = std::future::ready(()) => {}
            }
            q.set_window_state(true, false);
            q.take(None);
            q.interact();
            tokio::select! {
                biased;
                _ = &mut wait => panic!("a stale UI wake should not render a hidden frame"),
                _ = std::future::ready(()) => {}
            }
            tx.send(9).unwrap();
            assert_eq!(wait.await, Ok(Some(9)));
        }
        assert_eq!(q.next(&mut rx, None, 24, 0).await, Ok(None));
        assert!(q.publish(direct(), true));
        q.take(None);
        {
            let wait = q.next(&mut rx, last, 0, 0);
            tokio::pin!(wait);
            tokio::select! {
                biased;
                _ = &mut wait => panic!("still hidden"),
                _ = std::future::ready(()) => {}
            }
            q.set_window_state(false, false);
            assert_eq!(wait.await, Ok(None));
        }
    }

    #[tokio::test]
    async fn a_slow_window_backpressures_cpu_conversion_but_not_dxgi() {
        let (_tx, mut rx) = tokio::sync::broadcast::channel::<usize>(4);
        let q = Mailbox::default();
        let last = Some(Instant::now() - Duration::from_millis(50));
        assert!(q.publish(Picture::default(), false));
        {
            let wait = q.next(&mut rx, last, 30, 0);
            tokio::pin!(wait);
            tokio::select! {
                biased;
                _ = &mut wait => panic!("should wait for the previous CPU picture to be taken"),
                _ = std::future::ready(()) => {}
            }
            q.take(None);
            assert_eq!(wait.await, Ok(None));
        }
        assert!(q.publish(direct(), true));
        assert_eq!(q.next(&mut rx, last, 30, 0).await, Ok(None));
    }

    #[test]
    fn transient_limits_preserve_the_requested_frame_rate() {
        let decoder = Mailbox::default();
        let window = decoder.clone();
        let rate = |requested| {
            decoder
                .0
                .queue
                .lock()
                .unwrap()
                .fps(Instant::now(), requested, 0)
        };
        assert_eq!(rate(0), 0);
        window.set_window_state(false, true);
        assert_eq!(rate(0), 15);
        assert_eq!(rate(10), 10);
        window.set_window_state(true, true);
        assert!(decoder.0.queue.lock().unwrap().hidden);
        window.set_window_state(false, false);
        assert_eq!(rate(60), 60);
    }
    #[tokio::test]
    async fn minimized_keeps_references_and_wakes_on_restore_even_if_phone_is_quiet() {
        let q = Mailbox::default();
        let (tx, mut rx) = tokio::sync::broadcast::channel(4);
        let last = Some(Instant::now() - Duration::from_secs(1));
        q.publish(Picture::default(), false);
        q.take(Some(Picture {
            w: 1320,
            ..Default::default()
        }));
        q.set_window_state(true, false);
        assert_eq!(q.buffer().w, 0);
        assert_eq!(q.next(&mut rx, None, 0, 0).await, Ok(None));
        tx.send(8).unwrap();
        assert_eq!(q.next(&mut rx, last, 0, 0).await, Ok(Some(8)));
        {
            let pending = q.next(&mut rx, last, 0, 0);
            tokio::pin!(pending);
            tokio::select! {
                biased;
                _ = &mut pending => panic!("unnecessary conversion while hidden"),
                _ = tokio::task::yield_now() => {}
            }
            q.set_window_state(false, false);
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(1), pending)
                    .await
                    .unwrap(),
                Ok(None)
            );
        }
        q.set_window_state(true, false);
        drop(tx);
        assert_eq!(q.next(&mut rx, last, 60, 0).await, Err(RecvError::Closed));
    }
    #[test]
    fn rotation_matches_hid() {
        let p = Picture {
            pixels: vec![1, 2, 3, 4, 5, 6, 99],
            w: 2,
            h: 3,
            ..Default::default()
        };
        let mut b = Vec::new();
        assert_eq!(p.orient(Rotation::R90, &mut b), (3, 2));
        assert_eq!(b, [5, 3, 1, 6, 4, 2]);
        p.orient(Rotation::R270, &mut b);
        assert_eq!(b, [2, 4, 6, 1, 3, 5]);
        p.orient(Rotation::R180, &mut b);
        assert_eq!(b, [6, 5, 4, 3, 2, 1]);
        p.orient(Rotation::R0, &mut b);
        assert_eq!(b, [1, 2, 3, 4, 5, 6]);
    }
    #[test]
    fn partial_rotation_tiles_match_the_pixel_mapping_and_ignore_simd_padding() {
        for w in [1, 7, 8, 9, 16, 31, 32, 65] {
            for h in [1, 6, 8, 11, 16, 33] {
                let p = Picture {
                    w,
                    h,
                    pixels: (0..(w * h + 16) as u32).collect(),
                    ..Default::default()
                };
                let mut output = Vec::new();
                for turn in [Rotation::R0, Rotation::R90, Rotation::R180, Rotation::R270] {
                    let dims = p.orient(turn, &mut output);
                    assert_eq!(output.len(), w * h);
                    let swapped = matches!(turn, Rotation::R90 | Rotation::R270);
                    assert_eq!(dims, if swapped { (h, w) } else { (w, h) });
                    for y in 0..h {
                        for x in 0..w {
                            let dest = match turn {
                                Rotation::R0 => y * w + x,
                                Rotation::R90 => x * h + h - 1 - y,
                                Rotation::R180 => (h - 1 - y) * w + w - 1 - x,
                                Rotation::R270 => (w - 1 - x) * h + y,
                            };
                            assert_eq!(output[dest], (y * w + x) as u32);
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn repaint_reuses_only_current_rotated_pixels() {
        let mut cache = Rotated::default();
        let mut p = Picture {
            w: 2,
            h: 2,
            pixels: vec![1, 2, 3, 4],
            ..Default::default()
        };
        assert_eq!(cache.get(&p, Rotation::R90).2, [3, 1, 4, 2]);
        let ptr = cache.get(&p, Rotation::R90).2.as_ptr();
        assert_eq!(cache.get(&p, Rotation::R270).2, [2, 4, 1, 3]);
        cache.invalidate();
        p.pixels[0] = 5;
        assert_eq!(cache.get(&p, Rotation::R270).2, [2, 4, 5, 3]);
        assert_eq!(cache.get(&p, Rotation::R270).2.as_ptr(), ptr);
    }
    #[test]
    fn mailbox_bounds_lag_and_coalesces_wakes() {
        let q = Mailbox::default();
        for i in 1..100 {
            let mut p = q.buffer();
            p.w = i;
            p.dropped = 4;
            p.decoded = (1328, 2880);
            p.arrived = Some(std::time::Instant::now());
            p.gpu = true;
            p.processor = true;
            assert_eq!(q.publish(p, false), i == 1);
        }
        let last = q.take(None).unwrap();
        assert!(last.gpu && last.processor);
        assert!(last.arrived.is_some());
        assert_eq!(last.decoded, (1328, 2880));
        assert_eq!(last.dropped, 102);
        assert_eq!(last.w, 99);
        assert!(q.publish(Picture::default(), false));
        assert_eq!(q.take(Some(last)).unwrap().dropped, 98);
        assert_eq!(q.buffer().w, 99);
    }
    #[test]
    fn lost_packets_require_a_subsequent_clean_keyframe() {
        let mut state = Continuity::default();
        assert_eq!(state.check(0, true), Decode::Continue);
        assert_eq!(state.check(0, false), Decode::Continue);
        assert_eq!(state.check(2, false), Decode::Skip);
        assert_eq!(state.check(2, false), Decode::Skip);
        assert_eq!(state.check(3, true), Decode::Skip);
        assert_eq!(state.check(3, true), Decode::Resume);
        assert_eq!(state.check(3, false), Decode::Continue);
    }
    #[test]
    fn first_take_reuses_a_frame_superseded_during_a_ui_stall() {
        let q = Mailbox::default();
        let mut initial = q.buffer();
        initial.pixels.resize(1024, 0);
        assert!(q.publish(initial, false));
        assert!(!q.publish(q.buffer(), false));
        assert_eq!(q.take(None).unwrap().dropped, 1);
        assert_eq!(q.buffer().pixels.len(), 1024);
    }
    #[test]
    fn steady_presentation_reuses_two_pixel_buffers() {
        let q = Mailbox::default();
        let mut current = None;
        let mut fresh = 0;
        for _ in 0..120 {
            let mut next = q.buffer();
            if next.pixels.capacity() == 0 {
                fresh += 1;
                next.pixels.resize(256, 0);
            }
            assert!(q.publish(next, false));
            current = q.take(current);
        }
        assert_eq!(fresh, 2);
    }
    #[test]
    fn scales_large_phones_and_aligns_rows() {
        for (w, h) in [(1320, 2868), (1284, 2778), (2007, 2853), (2880, 1320)] {
            for edge in [720, 960, 1440] {
                let (a, b) = output_size(w, h, edge);
                assert!(a.max(b) == edge && a % 16 == 0 && b % 2 == 0);
                assert!((a as f64 / b as f64 - w as f64 / h as f64).abs() < 0.02);
            }
            assert_eq!(output_size(w, h, 0), (w, h));
        }
        assert_eq!(output_size(471, 789, 960), (471, 789));
    }
    #[tokio::test]
    async fn full_resolution_waits_only_for_a_busy_viewer_and_keeps_the_final_frame() {
        let (tx, mut frames) = tokio::sync::broadcast::channel(8);
        let mailbox = Mailbox::default();
        assert_eq!(
            mailbox.next(&mut frames, Some(Instant::now()), 0, 0).await,
            Ok(None)
        );
        assert!(mailbox.publish(Picture::default(), false));
        for new_frame in [true, false] {
            let wait = mailbox.next(&mut frames, Some(Instant::now()), 0, 0);
            tokio::pin!(wait);
            tokio::select! {
                biased;
                _ = &mut wait => panic!("should still be waiting on the unconsumed picture"),
                _ = std::future::ready(()) => {}
            }
            if new_frame {
                tx.send(17).unwrap();
                assert_eq!(wait.await, Ok(Some(17)));
            } else {
                assert!(mailbox.take(None).is_some());
                assert_eq!(wait.await, Ok(None));
            }
        }
        assert!(mailbox.publish(Picture::default(), false));
        let last = Instant::now() - Duration::from_millis(100);
        assert_eq!(mailbox.next(&mut frames, Some(last), 0, 0).await, Ok(None));
    }
    #[tokio::test]
    async fn fps_limit_decodes_dependencies_and_presents_last_update_at_rest() {
        let mailbox = Mailbox::default();
        let (tx, mut frames) = tokio::sync::broadcast::channel(8);
        tx.send(2).unwrap();
        tx.send(3).unwrap();
        assert_eq!(mailbox.next(&mut frames, None, 30, 0).await.unwrap(), None);
        let last = Some(Instant::now());
        for n in [2, 3] {
            assert_eq!(
                mailbox.next(&mut frames, last, 1, 0).await.unwrap(),
                Some(n)
            );
        }
        let t = Instant::now();
        assert_eq!(
            mailbox.next(&mut frames, Some(t), 60, 0).await.unwrap(),
            None
        );
        assert!(t.elapsed() >= Duration::from_secs_f64(1.0 / 60.0));
        tx.send(4).unwrap();
        let old = Instant::now() - Duration::from_millis(50);
        assert_eq!(
            mailbox.next(&mut frames, Some(old), 0, 0).await.unwrap(),
            None
        );
        assert_eq!(
            mailbox
                .next(&mut frames, Some(Instant::now()), 0, 0)
                .await
                .unwrap(),
            Some(4)
        );
        assert_eq!(
            mailbox
                .next(&mut frames, Some(Instant::now()), 0, 0)
                .await
                .unwrap(),
            None
        );
        drop(tx);
        assert_eq!(
            mailbox
                .next(&mut frames, Some(Instant::now()), 1, 0)
                .await
                .unwrap(),
            None
        );
    }
    #[tokio::test]
    async fn fps_limit_never_hides_lagged_decoder_input() {
        let mailbox = Mailbox::default();
        let (tx, mut frames) = tokio::sync::broadcast::channel(1);
        tx.send(1).unwrap();
        tx.send(2).unwrap();
        assert_eq!(
            mailbox.next(&mut frames, Some(Instant::now()), 1, 0).await,
            Err(RecvError::Lagged(1))
        );
    }
    #[tokio::test]
    async fn blocking_decoder_can_time_out_on_a_quiet_stream() {
        // Exercise the same current-thread runtime and blocking worker as the
        // viewer. Keep the sender open so only the deadline can wake it up.
        let mailbox = Mailbox::default();
        let (tx, mut frames) = tokio::sync::broadcast::channel(8);
        tx.send(1).unwrap();
        tx.send(2).unwrap();
        tx.send(3).unwrap();
        let latest = tokio::task::spawn_blocking(move || {
            let runtime = tokio::runtime::Handle::current();
            let mut frame = frames.blocking_recv().unwrap();
            let last = Some(Instant::now());
            while let Some(next) = runtime
                .block_on(mailbox.next(&mut frames, last, 30, 0))
                .unwrap()
            {
                frame = next;
            }
            frame
        });
        assert_eq!(latest.await.unwrap(), 3);
    }
}
