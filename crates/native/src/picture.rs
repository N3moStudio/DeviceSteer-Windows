//! Only one unread picture is kept. Keep a spare texture-sized buffer for reuse.
use devicesteer_core::Rotation;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::broadcast::{Receiver, error::RecvError},
    time::{Instant, timeout_at},
};

#[derive(Debug, Default)]
pub struct Picture {
    pub pixels: Vec<u32>,
    pub w: usize,
    pub h: usize,
    pub gpu: bool,
    pub processor: bool,
    #[cfg(windows)]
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

#[derive(Default)]
struct Queue {
    latest: Option<Picture>,
    spare: Option<Picture>,
    replaced: u64,
}
#[derive(Clone, Default)]
pub struct Mailbox(Arc<Mutex<Queue>>, Arc<AtomicU32>, Arc<tokio::sync::Notify>);
impl Mailbox {
    const HIDDEN: u32 = u32::MAX;
    // Keep decoding references for seamless restore. Reduce conversion and UI
    // wakeups while the window is being repositioned or is off the desktop.
    pub fn set_window_state(&self, minimized: bool, moving: bool) {
        let limit = if minimized {
            Self::HIDDEN
        } else if moving {
            15
        } else {
            0
        };
        if self.1.swap(limit, Ordering::AcqRel) != limit {
            if minimized {
                self.0.lock().unwrap().spare = None;
            }
            self.2.notify_waiters();
        }
    }
    fn hidden(&self) -> bool {
        self.1.load(Ordering::Acquire) == Self::HIDDEN
    }
    pub fn fps(&self, requested: u32) -> u32 {
        match (self.1.load(Ordering::Relaxed), requested) {
            (0 | Self::HIDDEN, rate) | (rate, 0) => rate,
            (limit, rate) => rate.min(limit),
        }
    }
    pub fn publish(&self, mut p: Picture) -> bool {
        let mut q = self.0.lock().unwrap();
        let wake = q.latest.is_none();
        if !wake {
            q.replaced += 1;
            q.spare = q.latest.take().filter(|_| !self.hidden());
        }
        p.dropped += q.replaced;
        q.latest = Some(p);
        wake
    }
    pub fn take(&self, previous: Option<Picture>) -> Option<Picture> {
        let mut q = self.0.lock().unwrap();
        if let Some(p) = q.latest.take() {
            q.spare = previous.filter(|_| !self.hidden());
            drop(q);
            self.2.notify_waiters();
            Some(p)
        } else {
            previous
        }
    }
    // When Windows hasn't taken the last picture, avoid converting another
    // full-resolution image just to overwrite it. Keep decoding references.
    // Wake immediately when the UI returns its buffer. A deadline ensures a
    // final update arrives even if the UI stalls and the phone goes quiet.
    pub async fn next<T: Clone>(
        &self,
        frames: &mut Receiver<T>,
        last: Option<Instant>,
        requested: u32,
    ) -> Result<Option<T>, RecvError> {
        // Keep the newest decoded reference while hidden. Wake on restore
        // even if a static phone never sends another packet. The first frame
        // after startup or loss must pass through to acknowledge recovery.
        if last.is_some() {
            let changed = self.2.notified();
            if self.hidden() {
                return tokio::select! {
                    biased;
                    _ = changed => Ok(None),
                    next = frames.recv() => next.map(Some),
                };
            }
        }
        let fps = self.fps(requested);
        if fps == 0
            && let Some(t) = last
            && frames.is_empty()
        {
            let available = self.2.notified();
            if self.0.lock().unwrap().latest.is_some() {
                let deadline = t + Duration::from_millis(33);
                if Instant::now() < deadline {
                    tokio::select! {
                        biased;
                        next = frames.recv() => return match next {
                            Ok(f) => Ok(Some(f)),
                            Err(RecvError::Closed)=>Ok(None),
                            Err(e)=>Err(e)
                        },
                        _ = available => {},
                        _ = tokio::time::sleep_until(deadline) => {}
                    }
                }
            }
            return Ok(None);
        }
        next_before_present(frames, last, fps).await
    }
    pub fn buffer(&self) -> Picture {
        self.0.lock().unwrap().spare.take().unwrap_or_default()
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

// Called only with a decoded picture pending. Return the next compressed frame
// to decode, or None to present. An idle phone may send no further frames
// (PITFALLS #11), so the last update needs its own deadline, never a polling loop.
pub async fn next_before_present<T: Clone>(
    frames: &mut Receiver<T>,
    last: Option<Instant>,
    fps: u32,
) -> Result<Option<T>, RecvError> {
    let Some(last) = last else { return Ok(None) };
    let interval = match fps {
        0 if frames.is_empty() => return Ok(None),
        0 => Duration::from_millis(42),
        rate => Duration::from_secs_f64(1.0 / f64::from(rate)),
    };
    let deadline = last + interval;
    if Instant::now() >= deadline {
        return Ok(None);
    }
    match timeout_at(deadline, frames.recv()).await {
        Ok(Ok(frame)) => Ok(Some(frame)),
        Ok(Err(RecvError::Closed)) | Err(_) => Ok(None),
        Ok(Err(err)) => Err(err),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transient_limits_preserve_the_requested_frame_rate() {
        let decoder = Mailbox::default();
        let window = decoder.clone();
        assert_eq!(decoder.fps(0), 0);
        window.set_window_state(false, true);
        assert_eq!(decoder.fps(0), 15);
        assert_eq!(decoder.fps(10), 10);
        window.set_window_state(true, true);
        assert!(decoder.hidden());
        window.set_window_state(false, false);
        assert_eq!(decoder.fps(60), 60);
    }
    #[tokio::test]
    async fn minimized_keeps_references_and_wakes_on_restore_even_if_phone_is_quiet() {
        let q = Mailbox::default();
        let (tx, mut rx) = tokio::sync::broadcast::channel(4);
        let last = Some(Instant::now() - Duration::from_secs(1));
        q.publish(Picture::default());
        q.take(Some(Picture {
            w: 1320,
            ..Default::default()
        }));
        q.set_window_state(true, false);
        assert_eq!(q.buffer().w, 0);
        assert_eq!(q.next(&mut rx, None, 0).await, Ok(None));
        tx.send(8).unwrap();
        assert_eq!(q.next(&mut rx, last, 0).await, Ok(Some(8)));
        {
            let pending = q.next(&mut rx, last, 0);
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
        assert_eq!(q.next(&mut rx, last, 60).await, Err(RecvError::Closed));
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
            assert_eq!(q.publish(p), i == 1);
        }
        let last = q.take(None).unwrap();
        assert!(last.gpu && last.processor);
        assert!(last.arrived.is_some());
        assert_eq!(last.decoded, (1328, 2880));
        assert_eq!(last.dropped, 102);
        assert_eq!(last.w, 99);
        assert!(q.publish(Picture::default()));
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
            assert!(q.publish(next));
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
            mailbox.next(&mut frames, Some(Instant::now()), 0).await,
            Ok(None)
        );
        assert!(mailbox.publish(Picture::default()));
        for new_frame in [true, false] {
            let wait = mailbox.next(&mut frames, Some(Instant::now()), 0);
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
        assert!(mailbox.publish(Picture::default()));
        let last = Instant::now() - Duration::from_millis(100);
        assert_eq!(mailbox.next(&mut frames, Some(last), 0).await, Ok(None));
    }
    #[tokio::test]
    async fn fps_limit_decodes_dependencies_and_presents_last_update_at_rest() {
        let (tx, mut frames) = tokio::sync::broadcast::channel(8);
        tx.send(2).unwrap();
        tx.send(3).unwrap();
        assert_eq!(
            next_before_present(&mut frames, None, 30).await.unwrap(),
            None
        );
        let last = Some(Instant::now());
        for n in [2, 3] {
            assert_eq!(
                next_before_present(&mut frames, last, 1).await.unwrap(),
                Some(n)
            );
        }
        let t = Instant::now();
        assert_eq!(
            next_before_present(&mut frames, Some(t), 60).await.unwrap(),
            None
        );
        assert!(t.elapsed() >= Duration::from_secs_f64(1.0 / 60.0));
        tx.send(4).unwrap();
        let old = Instant::now() - Duration::from_millis(50);
        assert_eq!(
            next_before_present(&mut frames, Some(old), 0)
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            next_before_present(&mut frames, Some(Instant::now()), 0)
                .await
                .unwrap(),
            Some(4)
        );
        assert_eq!(
            next_before_present(&mut frames, Some(Instant::now()), 0)
                .await
                .unwrap(),
            None
        );
        drop(tx);
        assert_eq!(
            next_before_present(&mut frames, Some(Instant::now()), 1)
                .await
                .unwrap(),
            None
        );
    }
    #[tokio::test]
    async fn fps_limit_never_hides_lagged_decoder_input() {
        let (tx, mut frames) = tokio::sync::broadcast::channel(1);
        tx.send(1).unwrap();
        tx.send(2).unwrap();
        assert_eq!(
            next_before_present(&mut frames, Some(Instant::now()), 1).await,
            Err(RecvError::Lagged(1))
        );
    }
    #[tokio::test]
    async fn blocking_decoder_can_time_out_on_a_quiet_stream() {
        // Exercise the same current-thread runtime and blocking worker as the
        // viewer. Keep the sender open so only the deadline can wake it up.
        let (tx, mut frames) = tokio::sync::broadcast::channel(8);
        tx.send(1).unwrap();
        tx.send(2).unwrap();
        tx.send(3).unwrap();
        let latest = tokio::task::spawn_blocking(move || {
            let runtime = tokio::runtime::Handle::current();
            let mut frame = frames.blocking_recv().unwrap();
            let last = Some(Instant::now());
            while let Some(next) = runtime
                .block_on(next_before_present(&mut frames, last, 30))
                .unwrap()
            {
                frame = next;
            }
            frame
        });
        assert_eq!(latest.await.unwrap(), 3);
    }
}
