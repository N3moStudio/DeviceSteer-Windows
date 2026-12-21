//! Only one unread picture is kept. Keep a spare texture-sized buffer for reuse.
use crate::metrics::{FrameRun, FrameTimes};
use devicesteer_core::Rotation;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::broadcast::{Receiver, error::RecvError},
    time::{Instant, sleep_until},
};

// Reuse storage across ordinary updates. A lower live resolution must not retain
// full-screen backing allocations in the viewer, spare and rotation cache.
fn resize_pixels(pixels: &mut Vec<u32>, size: usize) {
    if pixels.capacity() > size + size / 4 || pixels.capacity() < size {
        // Drop the old block first and allocate exactly the requested size.
        *pixels = Vec::new();
        *pixels = vec![0; size];
    } else {
        pixels.resize(size, 0);
    }
}

#[derive(Debug, Default)]
pub struct Picture {
    pub pixels: Vec<u32>,
    pub w: usize,
    pub h: usize,
    /// The viewer can reuse the last blit and any cached rotation.
    pub unchanged: bool,
    pub gpu: bool,
    pub processor: bool,
    pub direct: bool,
    pub decoded: (usize, usize),
    pub arrived: Option<std::time::Instant>,
    pub dropped: u64,
}
impl Picture {
    fn same_image(&self, other: &Self) -> bool {
        if self.direct
            || other.direct
            || self.w != other.w
            || self.h != other.h
            || self.decoded != other.decoded
            || self.processor != other.processor
            || self.gpu != other.gpu
        {
            return false;
        }
        // Never suppress a repaint based solely on compressed size or a
        // sampled hash. Ignore only the SIMD padding after the final pixel.
        let Some(len) = self.w.checked_mul(self.h) else {
            return false;
        };
        len > 0
            && self
                .pixels
                .get(..len)
                .zip(other.pixels.get(..len))
                .is_some_and(|(a, b)| a == b)
    }

    // The decoder's SIMD stores require 64 bytes of tail padding.
    pub fn prepare_pixels(&mut self) {
        resize_pixels(&mut self.pixels, self.w * self.h + 16);
    }

    pub fn orient(&self, r: Rotation, dst: &mut Vec<u32>) -> (usize, usize) {
        let (w, h) = (self.w, self.h);
        resize_pixels(dst, w * h);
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
    edge: usize,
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
    /// Fit-to-window may resolve to a smaller bucket just after startup.
    /// Start over on that deliberate size change, and tell the caller to
    /// switch the processor off if we had already begun testing it.
    pub fn change_edge(&mut self, edge: usize) -> bool {
        if self.edge == edge {
            return false;
        }
        let testing_processor = self.cpu.is_some();
        *self = Self {
            edge,
            ..Self::default()
        };
        testing_processor
    }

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

/// Settings are copied under one lock. Frame pacing can change without
/// restarting the HEVC decoder, input session or recording subscription.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pacing {
    pub fps: u32,
    pub adaptive: bool,
    /// Base edge reflects the measured window size. The decoder may use a
    /// smaller bucket only while this independent option is enabled.
    pub adaptive_size: bool,
    pub smooth: bool,
    /// True only when the user opted in and Windows reports low battery.
    pub low_power: bool,
    /// Temporary profile ceiling. Zero preserves even the uncapped setting.
    pub ceiling: u32,
    pub refresh: u32,
    pub edge: usize,
}

/// Scale only the preview, never the decoder input or recorder. Demand is
/// sampled on presentation, so a hidden or static phone needs no extra timer.
#[derive(Default)]
pub struct Resolution {
    previous: Option<(Instant, Option<crate::metrics::CpuTimes>)>,
    busy: u8,
    free: u8,
    steps: u8,
}

impl Resolution {
    fn edge(&self, base: usize) -> usize {
        let mut edge = base;
        for _ in 0..self.steps {
            edge = match edge {
                0 => 1440,
                1440 => 960,
                960 => 720,
                n => n.min(720),
            };
        }
        edge
    }

    fn observe(&mut self, cpu: Option<u64>, overloaded: bool) {
        if overloaded || cpu.is_some_and(|p| p >= 82) {
            self.busy += 1;
            self.free = 0;
            if self.busy == 2 {
                self.steps = (self.steps + 1).min(3);
                self.busy = 0;
            }
        } else if cpu.is_none_or(|p| p <= 58) {
            // If Windows counters go away, eventually restore Fit. We can
            // still detect pressure from sustained conversion costs.
            self.busy = 0;
            self.free += 1;
            if self.free == 6 {
                self.steps = self.steps.saturating_sub(1);
                self.free = 0;
            }
        } else {
            self.busy = 0;
            self.free = 0;
        }
    }

    fn choose(
        &mut self,
        base: usize,
        enabled: bool,
        hold: bool,
        now: Instant,
        overloaded: bool,
        read: impl FnOnce() -> Option<crate::metrics::CpuTimes>,
    ) -> usize {
        if !enabled {
            *self = Self::default();
            return base;
        }
        if hold {
            return self.edge(base);
        }
        let previous = self.previous;
        if previous.is_some_and(|(at, _)| now.duration_since(at) < Duration::from_secs(1)) {
            return self.edge(base);
        }
        let ticks = read();
        if let Some((at, before)) = previous {
            if now.duration_since(at) > Duration::from_secs(4) {
                // Never carry a stale overload across a pause or sleep.
                *self = Self::default();
            } else {
                let load = ticks.zip(before).and_then(|(new, old)| new.busy_since(old));
                self.observe(load, overloaded);
            }
        }
        self.previous = Some((now, ticks));
        self.edge(base)
    }
}

// A small encoded change is only a hint. A keyframe or a larger change
// immediately clears the corresponding run, without reading back GPU pixels.
#[derive(Clone, Copy, Default)]
pub struct Adaptive {
    light: u8,
    tiny: u8,
    quiet: u8,
    pressure: u8,
    overloaded: bool,
}
impl Adaptive {
    pub fn decoded(&mut self, bytes: usize, keyframe: bool) {
        let run = |n: u8, threshold| {
            if !keyframe && bytes <= threshold {
                n.saturating_add(1)
            } else {
                0
            }
        };
        self.light = run(self.light, 1536);
        self.tiny = run(self.tiny, 768);
        self.quiet = run(self.quiet, 256);
    }

    pub fn converted(&mut self, cost: Duration) {
        // One expensive transfer should not cut the rate in half. Recover
        // only after several faster samples, even during continuous input.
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

    fn limit(self, p: Pacing, interacting: bool) -> u32 {
        if !p.adaptive || p.fps != 0 {
            return p.fps;
        }
        // Windows can report 0 or 1 for "use the default refresh rate".
        let hz = match p.refresh {
            24..=480 => p.refresh,
            _ => 60,
        };
        let mut cap = if p.smooth { hz } else { hz.min(60) };
        if p.low_power || self.overloaded {
            cap = cap.min(30);
        }
        if interacting {
            return cap;
        }
        let content = if self.quiet >= 48 {
            if p.smooth { 10 } else { 5 }
        } else if self.quiet >= 24 {
            if p.smooth { 15 } else { 10 }
        } else if self.tiny >= 8 {
            if p.smooth { 30 } else { 15 }
        } else if self.light >= 6 {
            if p.smooth { 60 } else { 30 }
        } else {
            cap
        };
        cap.min(content)
    }
}

#[derive(Default)]
struct Queue {
    latest: Option<Picture>,
    spare: Option<Picture>,
    replaced: u64,
    presented: u64,
    skipped: u64,
    hidden: bool,
    moving: bool,
    stats: Option<(u32, FrameTimes)>,
    benchmark: Option<FrameRun>,
    boost_until: Option<Instant>,
    pacing: Pacing,
    adaptive: Adaptive,
    force_repaint: bool,
    compare_after: Option<Instant>,
    target: Option<(u32, Instant)>,
    // Budget starts when we encounter a real backlog, even after a stall.
    catch_up: Option<(Instant, Instant)>,
}
impl Queue {
    fn interacting(&self, now: Instant) -> bool {
        self.boost_until.is_some_and(|until| until > now)
    }

    fn compare_quiet(&self, now: Instant) -> bool {
        self.pacing.adaptive
            && self.pacing.fps == 0
            && self.adaptive.quiet >= 48
            && !self.hidden
            && !self.moving
            && !self.interacting(now)
            && self.compare_after.is_none_or(|after| now >= after)
    }

    fn fps(&self, now: Instant) -> u32 {
        let rate = self.adaptive.limit(self.pacing, self.interacting(now));
        let ceiling = if self.moving { 15 } else { self.pacing.ceiling };
        if ceiling > 0 && (rate == 0 || rate > ceiling) {
            ceiling
        } else {
            rate
        }
    }

    fn deadline(&mut self, now: Instant, last: Instant, buffered: bool) -> Instant {
        let fps = self.fps(now);
        if self.latest.as_ref().is_some_and(|p| !p.direct) {
            // Wait for the previous GDI image to be read. Taking the image
            // wakes us immediately, with a safety bound for a stalled UI.
            self.target = None;
            let busy = Duration::from_millis(96);
            return last
                + if fps == 0 {
                    busy
                } else {
                    busy.max(Duration::from_secs_f64(1. / f64::from(fps)))
                };
        }
        if fps == 0 {
            return if buffered {
                last + Duration::from_millis(42)
            } else {
                last
            };
        }
        let interval = Duration::from_secs_f64(1. / f64::from(fps));
        // A timer can resume a millisecond late. Accumulating that delay at
        // every tick loses frames even with perfect 60 Hz input. Carry only
        // small errors into the next interval, never a burst after a stall.
        let origin = match self.target {
            Some((rate, due))
                if rate == fps
                    && last
                        .checked_duration_since(due)
                        .is_some_and(|late| late <= interval / 3) =>
            {
                due
            }
            _ => last,
        };
        let deadline = origin + interval;
        if now >= deadline {
            // Process ready HEVC references before paying to transfer and
            // display a stale picture. Starting the budget at the nominal
            // deadline used to disable catch-up completely after a stall.
            // A buffered frame is immediately receivable by this sole reader.
            // Never delay a final frame or keep extending the same budget.
            if buffered && self.pacing.adaptive && self.pacing.fps == 0 && !self.moving {
                let until = match self.catch_up {
                    Some((origin, until)) if origin == last => until,
                    _ => {
                        let until = now + (interval / 2).min(Duration::from_millis(8));
                        self.catch_up = Some((last, until));
                        until
                    }
                };
                if now < until {
                    return until;
                }
            }
            self.catch_up = None;
            self.target = Some((fps, deadline));
        }
        deadline
    }

    /// Direct frames are already displayed at publish. For GDI, count only
    /// frames actually taken by the UI, never superseded preview images.
    fn displayed(&mut self, p: &Picture) {
        self.presented = self.presented.wrapping_add(1);
        if self.stats.is_none() && self.benchmark.is_none() {
            return;
        }
        let delay = p.arrived.map(|at| at.elapsed());
        if let Some((count, times)) = &mut self.stats {
            *count = count.saturating_add(1);
            if let Some(delay) = delay {
                times.record(delay);
            }
        }
        if let Some(run) = &mut self.benchmark {
            run.frame(delay);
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
            if q.hidden && !minimized {
                // A privacy cover or a different application could have
                // replaced the client pixels while this stream was hidden.
                q.force_repaint = true;
            }
            q.hidden = minimized;
            q.moving = moving;
            q.target = None;
            let discard = if minimized { q.spare.take() } else { None };
            drop(q);
            self.0.changed.notify_waiters();
            drop(discard);
        }
    }

    pub fn set_pacing(&self, pacing: Pacing) {
        let mut q = self.0.queue.lock().unwrap();
        if q.pacing != pacing {
            q.pacing = pacing;
            q.target = None;
            drop(q);
            // Re-evaluate an outstanding deadline, including the final frame
            // of a now-quiet stream. Never wake an idle decoder just to poll.
            self.0.changed.notify_waiters();
        }
    }

    pub fn edge(&self) -> usize {
        self.0.queue.lock().unwrap().pacing.edge
    }

    #[cfg(windows)]
    pub fn render_edge(
        &self,
        resolution: &mut Resolution,
        now: Instant,
        adaptive: Adaptive,
    ) -> usize {
        let (policy, hold) = {
            let q = self.0.queue.lock().unwrap();
            (q.pacing, q.moving || q.hidden)
        };
        resolution.choose(
            policy.edge,
            policy.adaptive_size,
            hold,
            now,
            adaptive.overloaded,
            crate::metrics::CpuTimes::read,
        )
    }

    pub fn current_cap(&self) -> u32 {
        self.0.queue.lock().unwrap().fps(Instant::now())
    }

    pub fn presented(&self) -> u64 {
        self.0.queue.lock().unwrap().presented
    }

    pub fn skipped(&self) -> u64 {
        self.0.queue.lock().unwrap().skipped
    }

    pub fn start_benchmark(&self) {
        self.0.queue.lock().unwrap().benchmark = Some(FrameRun::default());
    }

    pub fn finish_benchmark(&self) -> Option<FrameRun> {
        self.0.queue.lock().unwrap().benchmark.take()
    }

    pub fn set_statistics(&self, enabled: bool) {
        let mut q = self.0.queue.lock().unwrap();
        if enabled != q.stats.is_some() {
            q.stats = enabled.then(Default::default);
        }
    }

    pub fn take_stats(&self) -> (u32, Option<u16>) {
        let sample = self
            .0
            .queue
            .lock()
            .unwrap()
            .stats
            .as_mut()
            .map(std::mem::take);
        sample.map_or((0, None), |(count, mut times)| (count, times.take_p95()))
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
        if p.direct {
            q.displayed(&p);
            // Direct presentation needs a UI event only for the initial bind,
            // a new swap chain or recovery. Stats are sampled at the source.
            if wake && !force && !q.force_repaint {
                q.skipped = p.dropped + q.replaced;
                return false;
            }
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
        q.skipped = p.dropped;
        // The spare can come from an earlier, repeated image.
        p.unchanged = false;
        q.force_repaint |= force;
        q.latest = Some(p);
        wake
    }
    pub fn take(&self, previous: Option<Picture>) -> Option<Picture> {
        let mut q = self.0.queue.lock().unwrap();
        if let Some(mut p) = q.latest.take() {
            // Consume the flag before dropping the lock for comparison.
            // A newer keyframe or restore can set its own repaint meanwhile.
            let force = std::mem::take(&mut q.force_repaint);
            if !p.direct
                && !force
                && let Some(old) = &previous
                && q.compare_quiet(Instant::now())
            {
                // Both buffers are owned here. Let the decoder and input
                // progress while checking the (occasionally large) pixels.
                drop(q);
                p.unchanged = p.same_image(old);
                q = self.0.queue.lock().unwrap();
                if !p.unchanged {
                    // Small animated regions can also encode very cheaply.
                    // Avoid scanning each update while something is moving.
                    q.compare_after = Some(Instant::now() + Duration::from_secs(1));
                }
            }
            if !p.direct && !p.unchanged {
                q.displayed(&p);
            }
            // A stalled viewer may already have returned a buffer when a
            // pending picture was replaced. Preserve it on the first take.
            // After a live downscale, release the obsolete allocation on
            // this frame. A still phone may never send another update.
            let usable = |old: &Picture| {
                !p.direct
                    && !old.direct
                    && (p.w == 0
                        || p.h == 0
                        || old.pixels.capacity() <= p.pixels.len() + p.pixels.len() / 4)
            };
            let discard = if !q.hidden && previous.as_ref().is_some_and(usable) {
                std::mem::replace(&mut q.spare, previous)
            } else if q.spare.as_ref().is_some_and(|s| !usable(s)) {
                q.spare.take()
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
        adaptive: Adaptive,
    ) -> Result<Option<T>, RecvError> {
        // Startup and a clean chain after loss always need acknowledgement,
        // even while the window is minimized.
        let Some(last) = last else { return Ok(None) };
        loop {
            // Register before reading state to close the restore/wait race.
            let changed = self.0.changed.notified();
            let now = Instant::now();
            let buffered = !frames.is_empty();
            let deadline = {
                let mut q = self.0.queue.lock().unwrap();
                q.adaptive = adaptive;
                (!q.hidden).then(|| q.deadline(now, last, buffered))
            };
            let Some(deadline) = deadline else {
                tokio::select! {
                    biased;
                    _ = changed => continue,
                    next = frames.recv() => return next.map(Some),
                }
            };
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
    fn changing_preview_edge_during_tuning_never_compares_unlike_sizes() {
        let mut trial = ConversionTrial::default();
        assert!(!trial.change_edge(0));
        assert_eq!(
            trial_batch(&mut trial, false, [5000; 6]),
            TrialStep::TryProcessor
        );
        assert!(trial.change_edge(720));
        for n in 0..12 {
            assert!(!trial.change_edge(720));
            let vp = n >= 6;
            let elapsed = Duration::from_micros(if vp { 900 } else { 1000 });
            let expected = match n {
                5 => TrialStep::TryProcessor,
                11 => TrialStep::UseCpu,
                _ => TrialStep::Collect,
            };
            assert_eq!(trial.sample((336, 720), true, vp, elapsed), expected);
        }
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

    const AUTO: Pacing = Pacing {
        adaptive: true,
        adaptive_size: false,
        fps: 0,
        edge: 0,
        refresh: 120,
        smooth: false,
        low_power: false,
        ceiling: 0,
    };

    #[test]
    fn system_load_downscales_only_after_consecutive_samples_and_restores_slowly() {
        let mut size = Resolution::default();
        let start = Instant::now();
        let mut idle = 0;
        let mut total = 0;
        let mut t = 0;
        let mut sample = |load: u64| {
            let at = start + Duration::from_secs(t);
            t += 1;
            total += 100;
            idle += 100 - load;
            let edge = size.choose(0, true, false, at, false, || {
                Some(crate::metrics::CpuTimes::sample(idle, total))
            });
            for n in 1..60 {
                assert_eq!(
                    size.choose(
                        0,
                        true,
                        false,
                        at + Duration::from_millis(n * 16),
                        false,
                        || unreachable!()
                    ),
                    edge
                );
            }
            edge
        };
        assert_eq!(sample(100), 0); // initial baseline
        assert_eq!(sample(82), 0);
        assert_eq!(sample(78), 0); // brief spikes never lower resolution
        assert_eq!(sample(90), 0);
        assert_eq!(sample(82), 1440);
        assert_eq!(sample(90), 1440);
        assert_eq!(sample(90), 960);
        for _ in 0..5 {
            assert_eq!(sample(58), 960);
        }
        assert_eq!(sample(65), 960); // recovery also needs consecutive samples
        for _ in 0..5 {
            assert_eq!(sample(33), 960);
        }
        assert_eq!(sample(35), 1440);
        for _ in 0..6 {
            sample(30);
        }
        assert_eq!(size.edge(0), 0);
    }

    #[test]
    fn adaptive_size_freezes_while_dragging_and_resets_on_resume_or_opt_out() {
        let start = Instant::now();
        let mut size = Resolution::default();
        for t in 0..=6 {
            let edge = size.choose(0, true, false, start + Duration::from_secs(t), true, || {
                None
            });
            assert_eq!(edge, [0, 0, 1440, 1440, 960, 960, 720][t as usize]);
        }
        let now = start + Duration::from_secs(50);
        assert_eq!(
            size.choose(960, true, true, now, false, || unreachable!()),
            720
        );
        assert_eq!(size.choose(960, true, false, now, false, || None), 960);
        size.observe(Some(99), false);
        size.observe(Some(99), false);
        assert_eq!(size.edge(0), 1440);
        assert_eq!(size.edge(720), 720);
        assert_eq!(
            size.choose(0, false, false, now, false, || unreachable!()),
            0
        );
        assert_eq!(size.edge(0), 0);
    }

    #[test]
    fn restored_viewer_forces_one_repaint_of_a_quiet_screen() {
        let m = Mailbox::default();
        m.set_pacing(AUTO);
        m.0.queue.lock().unwrap().adaptive.quiet = 48;
        m.set_window_state(true, false);
        m.set_window_state(false, false);
        assert!(m.publish(quiet_image(), false));
        assert!(!m.take(Some(quiet_image())).unwrap().unchanged);
        assert!(m.publish(quiet_image(), false));
        assert!(m.take(Some(quiet_image())).unwrap().unchanged);

        let direct = || Picture {
            direct: true,
            ..Default::default()
        };
        m.set_window_state(true, false);
        m.set_window_state(false, false);
        assert!(m.publish(direct(), false));
        assert!(m.take(None).unwrap().direct);
        assert!(!m.publish(direct(), false));
    }

    #[test]
    fn adaptive_keeps_full_speed_for_video_and_backs_off_for_small_changes() {
        let mut pacing = Adaptive::default();
        for _ in 0..120 {
            pacing.decoded(16_384, false);
            pacing.converted(Duration::from_millis(5));
            assert_eq!(pacing.limit(AUTO, false), 60);
        }
        let smooth = Pacing {
            smooth: true,
            ..AUTO
        };
        for n in 1..=60 {
            pacing.decoded(256, false);
            let (balanced, fast) = match n {
                1..=5 => (60, 120),
                6..=7 => (30, 60),
                8..=23 => (15, 30),
                24..=47 => (10, 15),
                _ => (5, 10),
            };
            assert_eq!(pacing.limit(AUTO, false), balanced);
            assert_eq!(pacing.limit(smooth, false), fast);
            assert_eq!(pacing.limit(AUTO, true), 60);
            assert_eq!(pacing.limit(smooth, true), 120);
        }
        pacing.decoded(500, false);
        assert_eq!(pacing.limit(AUTO, false), 15);
        pacing.decoded(769, false);
        assert_eq!(pacing.limit(AUTO, false), 30);
        pacing.decoded(1537, false);
        assert_eq!(pacing.limit(AUTO, false), 60);
        for _ in 0..8 {
            pacing.decoded(64, false);
        }
        assert_eq!(pacing.limit(AUTO, false), 15);
        pacing.decoded(64, true);
        assert_eq!(pacing.limit(AUTO, false), 60);
    }

    #[test]
    fn pressure_requires_sustained_expense_and_recovers_without_oscillating() {
        let mut pacing = Adaptive::default();
        for _ in 0..5 {
            pacing.converted(Duration::from_millis(12));
            assert_eq!(pacing.limit(AUTO, false), 60);
        }
        pacing.converted(Duration::from_millis(15));
        assert_eq!(pacing.limit(AUTO, true), 30);
        for _ in 0..5 {
            pacing.converted(Duration::from_millis(10));
            pacing.converted(Duration::from_millis(9));
            assert_eq!(pacing.limit(AUTO, false), 30);
        }
        pacing.converted(Duration::from_millis(9));
        assert_eq!(pacing.limit(AUTO, false), 60);
    }

    #[tokio::test]
    async fn input_interrupts_an_adaptive_wait_but_respects_explicit_limits() {
        let (_tx, mut rx) = tokio::sync::broadcast::channel::<usize>(2);
        let q = Mailbox::default();
        q.set_pacing(AUTO);
        let quiet = Adaptive {
            tiny: 8,
            quiet: 48,
            ..Default::default()
        };
        let pending = q.next(
            &mut rx,
            Some(Instant::now() - Duration::from_millis(30)),
            quiet,
        );
        tokio::pin!(pending);
        tokio::select! {
            biased;
            _ = &mut pending => panic!("expected a pending conversion"),
            _ = std::future::ready(()) => {}
        }
        assert_eq!(q.current_cap(), 5);
        q.interact();
        tokio::select! {
            biased;
            result = &mut pending => assert_eq!(result, Ok(None)),
            _ = std::future::ready(()) => panic!("the boost must wake the pending conversion"),
        }
        let mut state = q.0.queue.lock().unwrap();
        let end = state.boost_until.unwrap();
        assert_eq!(state.fps(end - Duration::from_millis(1)), 60);
        assert_eq!(state.fps(end), 5);
        state.pacing.fps = 24;
        assert_eq!(state.fps(end - Duration::from_millis(1)), 24);
        assert_eq!(state.fps(end), 24);
    }

    #[test]
    fn auto_follows_monitor_and_power_but_fixed_and_max_ignore_them() {
        let m = Mailbox::default();
        let smooth = Pacing {
            smooth: true,
            ..AUTO
        };
        for (refresh, expected) in [
            (24, 24),
            (50, 50),
            (120, 120),
            (144, 144),
            (0, 60),
            (1, 60),
            (u32::MAX, 60),
        ] {
            m.set_pacing(Pacing { refresh, ..smooth });
            assert_eq!(m.current_cap(), expected);
        }
        let saver = Pacing {
            low_power: true,
            ..smooth
        };
        m.set_pacing(saver);
        m.interact();
        assert_eq!(m.current_cap(), 30);
        for fps in [0, 15, 24, 30, 60] {
            m.set_pacing(Pacing {
                adaptive: false,
                fps,
                ..saver
            });
            assert_eq!(m.current_cap(), fps);
        }
    }

    #[test]
    fn four_hours_of_simulated_auto_pacing_recover_from_quiet_and_stalls() {
        let mut q = Queue {
            pacing: AUTO,
            ..Default::default()
        };
        let start = Instant::now();
        let mut last = start;
        let mut count = 0;
        // Synthetic 60 Hz arrivals with periodic 5 s stalls, low-power,
        // quiet-screen and scroll intervals. This is not a wall-clock soak.
        for i in 1..=864_000u64 {
            if i % 36_000 < 300 {
                continue;
            }
            let now = start + Duration::from_nanos(i * 1_000_000_000 / 60);
            q.adaptive.quiet = if i % 3600 < 1800 { 60 } else { 0 };
            q.pacing.low_power = i % 7200 < 1200;
            if i % 600 == 0 {
                q.boost_until = Some(now + Duration::from_millis(250));
            }
            let due = q.deadline(now, last, false);
            assert!(due > last && due <= last + Duration::from_millis(201));
            if due <= now {
                last = now;
                count += 1;
            }
        }
        assert!(count > 250_000 && count < 800_000);
    }
    #[test]
    fn conversion_deadlines_recover_small_timer_delays_without_post_stall_bursts() {
        let mut q = Queue {
            pacing: AUTO,
            ..Default::default()
        };
        let period = Duration::from_secs_f64(1. / 60.);
        let origin = Instant::now();
        let mut last = origin;
        for n in 1..=120 {
            let expected = origin + period * n;
            let now = expected + Duration::from_millis(1);
            assert_eq!(q.deadline(now, last, false), expected);
            last = now;
        }
        let late = last + Duration::from_secs(2);
        assert_eq!(q.deadline(late, late, false), late + period);
        q.pacing.fps = 30;
        assert_eq!(
            q.deadline(last, last, false),
            last + Duration::from_secs_f64(1. / 30.)
        );
    }

    #[test]
    fn auto_drains_only_ready_references_with_a_fixed_budget_after_stalls() {
        let last = Instant::now();
        let period = Duration::from_secs_f64(1. / 60.);
        let due = last + period;
        for interacting in [false, true] {
            for lag in [0, 5, 85] {
                let mut q = Queue {
                    pacing: AUTO,
                    boost_until: interacting.then_some(last + Duration::from_secs(1)),
                    ..Default::default()
                };
                let now = due + Duration::from_millis(lag);
                let bound = now + Duration::from_millis(8);
                assert_eq!(q.deadline(now, last, true), bound);
                assert_eq!(
                    q.deadline(now + Duration::from_millis(3), last, true),
                    bound
                );
                assert_eq!(q.target, None);
                assert_eq!(q.deadline(bound, last, true), due);
                assert_eq!(q.deadline(now, last, false), due);
                q.pacing.fps = 60;
                assert_eq!(q.deadline(now, last, true), due);
            }
        }
        let mut q = Queue {
            pacing: Pacing {
                refresh: 240,
                smooth: true,
                ..AUTO
            },
            ..Default::default()
        };
        let period = Duration::from_secs_f64(1. / 240.);
        let due = last + period;
        assert_eq!(q.deadline(due, last, true), due + period / 2);
        assert_eq!(q.deadline(due, last, false), due);
    }

    #[tokio::test]
    async fn a_late_auto_preview_skips_stale_conversions_and_paints_the_final_frame() {
        let (tx, mut rx) = tokio::sync::broadcast::channel(8);
        let mailbox = Mailbox::default();
        mailbox.set_pacing(AUTO);
        for frame in 1..=4 {
            tx.send(frame).unwrap();
        }
        let last = Some(Instant::now() - Duration::from_millis(120));
        for frame in 1..=4 {
            assert_eq!(
                mailbox.next(&mut rx, last, Adaptive::default()).await,
                Ok(Some(frame))
            );
        }
        assert_eq!(
            mailbox.next(&mut rx, last, Adaptive::default()).await,
            Ok(None)
        );
    }

    fn quiet_image() -> Picture {
        Picture {
            w: 8,
            h: 4,
            decoded: (8, 4),
            pixels: vec![9; 32 + 16],
            ..Default::default()
        }
    }

    #[test]
    fn quiet_repaints_require_an_exact_visible_match_and_never_hide_a_changed_pixel() {
        let m = Mailbox::default();
        m.set_statistics(true);
        m.set_pacing(AUTO);
        m.0.queue.lock().unwrap().adaptive.quiet = 48;
        let mut padding = quiet_image();
        padding.pixels[32] = 42;
        assert!(m.publish(padding, false));
        let visible = m.take(Some(quiet_image())).unwrap();
        assert!(visible.unchanged);
        assert_eq!(m.presented(), 0);
        assert_eq!(m.take_stats(), (0, None));
        let mut different = m.buffer();
        different.pixels[31] = 12;
        assert!(m.publish(different, false));
        let visible = m.take(Some(visible)).unwrap();
        assert!(!visible.unchanged);
        assert_eq!(visible.pixels[31], 12);
        assert_eq!(m.presented(), 1);
        assert_eq!(m.take_stats(), (1, None));
        let q = m.0.queue.lock().unwrap();
        let after = q.compare_after.unwrap();
        assert!(!q.compare_quiet(after - Duration::from_millis(1)));
        assert!(q.compare_quiet(after));
    }

    #[test]
    fn quiet_optimization_excludes_input_recovery_explicit_rates_and_path_changes() {
        let m = Mailbox::default();
        m.set_pacing(AUTO);
        let check = |force| {
            assert!(m.publish(
                Picture {
                    unchanged: true,
                    ..quiet_image()
                },
                force
            ));
            assert!(!m.take(Some(quiet_image())).unwrap().unchanged);
        };
        check(false);
        m.0.queue.lock().unwrap().adaptive.quiet = 48;
        check(true);
        assert!(m.publish(quiet_image(), true));
        assert!(!m.publish(quiet_image(), false));
        assert!(!m.take(Some(quiet_image())).unwrap().unchanged);
        m.set_window_state(false, true);
        check(false);
        m.set_window_state(true, false);
        check(false);
        m.set_window_state(false, false);
        m.set_pacing(Pacing { fps: 24, ..AUTO });
        check(false);
        m.set_pacing(AUTO);
        m.interact();
        check(false);
        for changed in [
            Picture {
                direct: true,
                ..quiet_image()
            },
            Picture {
                gpu: true,
                ..quiet_image()
            },
            Picture {
                processor: true,
                ..quiet_image()
            },
            Picture {
                w: 4,
                h: 8,
                ..quiet_image()
            },
            Picture {
                decoded: (16, 8),
                ..quiet_image()
            },
            Picture {
                pixels: vec![9; 31],
                ..quiet_image()
            },
        ] {
            assert!(!quiet_image().same_image(&changed));
        }
    }

    #[test]
    fn the_first_smaller_frame_releases_the_full_size_spare_even_if_stream_goes_quiet() {
        let m = Mailbox::default();
        let mut old = Picture {
            w: 1320,
            h: 2868,
            ..Default::default()
        };
        old.prepare_pixels();
        let mut small = Picture {
            w: 336,
            h: 720,
            ..Default::default()
        };
        small.prepare_pixels();
        assert!(m.publish(small, false));
        let visible = m.take(Some(old)).unwrap();
        assert_eq!(m.buffer().pixels.capacity(), 0);
        assert_eq!(visible.pixels.len(), 336 * 720 + 16);
    }

    #[tokio::test]
    async fn changing_live_rate_wakes_pending_frame_and_updates_edge() {
        let (_tx, mut rx) = tokio::sync::broadcast::channel::<usize>(2);
        let q = Mailbox::default();
        q.set_pacing(Pacing {
            fps: 1,
            edge: 1440,
            ..Default::default()
        });
        let pending = q.next(
            &mut rx,
            Some(Instant::now() - Duration::from_millis(25)),
            Adaptive::default(),
        );
        tokio::pin!(pending);
        tokio::select! {
            biased;
            _ = &mut pending => panic!("the initial frame cap is active"),
            _ = std::future::ready(()) => {}
        }
        assert_eq!(q.edge(), 1440);
        q.set_pacing(Pacing { edge: 720, ..AUTO });
        tokio::select! {
            biased;
            result = &mut pending => assert_eq!(result, Ok(None)),
            _ = std::future::ready(()) => panic!("a live mode change must wake the waiting frame"),
        }
        assert_eq!(q.current_cap(), 60);
        assert_eq!(q.edge(), 720);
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
    fn benchmark_ignores_replaced_frames_and_survives_panel_resets() {
        let q = Mailbox::default();
        assert!(q.finish_benchmark().is_none());
        q.start_benchmark();
        q.set_statistics(true);
        assert!(!q.publish(direct(), false));
        assert_eq!(q.take_stats(), (1, None));
        q.set_statistics(false);
        assert!(q.publish(Picture::default(), false));
        assert!(!q.publish(Picture::default(), false));
        q.take(None).unwrap();
        let run = q.finish_benchmark().unwrap();
        assert!(
            run.summary(Duration::from_secs(1), None, None)
                .contains("2.0 fps")
        );
        assert!(q.finish_benchmark().is_none());
        q.start_benchmark();
        assert!(
            q.finish_benchmark()
                .unwrap()
                .summary(Duration::from_secs(1), None, None)
                .contains("0.0 fps")
        );
    }

    #[test]
    fn profile_ceiling_can_only_reduce_the_rate_and_keeps_adaptive_idle_savings() {
        let mut q = Queue::default();
        let now = Instant::now();
        for (rate, expected) in [(0, 30), (15, 15), (24, 24), (60, 30)] {
            q.pacing = Pacing {
                adaptive: false,
                fps: rate,
                ceiling: 30,
                ..AUTO
            };
            assert_eq!(q.fps(now), expected);
        }
        q.pacing = Pacing {
            ceiling: 15,
            ..AUTO
        };
        assert_eq!(q.fps(now), 15);
        for _ in 0..48 {
            q.adaptive.decoded(80, false);
        }
        assert_eq!(q.fps(now), 5);
        q.boost_until = Some(now + Duration::from_secs(1));
        assert_eq!(q.fps(now), 15);
        q.pacing = AUTO;
        assert_eq!(q.fps(now), 60);
    }

    #[test]
    fn direct_display_collects_statistics_without_waking_the_ui() {
        let q = Mailbox::default();
        assert!(q.publish(direct(), true));
        assert!(!q.publish(direct(), false));
        assert_eq!(q.take(None).unwrap().dropped, 0);
        for _ in 0..120 {
            assert!(!q.publish(direct(), false));
        }
        assert!(q.take(None).is_none());
        assert_eq!(q.presented(), 122);
        assert_eq!(q.take_stats(), (0, None));
        q.set_statistics(true);
        for dropped in 1..=60 {
            let frame = Picture {
                dropped,
                arrived: Some(std::time::Instant::now()),
                ..direct()
            };
            assert!(!q.publish(frame, false));
        }
        q.set_statistics(true);
        let (count, p95) = q.take_stats();
        assert_eq!(count, 60);
        assert_eq!(q.skipped(), 60);
        assert!(p95.is_some());
        assert_eq!(q.take_stats(), (0, None));
        let last = q.take(None);
        assert!(last.is_none());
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
            let wait = q.next(&mut rx, last, Adaptive::default());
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
        q.set_pacing(Pacing {
            fps: 24,
            ..Default::default()
        });
        assert_eq!(q.next(&mut rx, None, Adaptive::default()).await, Ok(None));
        assert!(q.publish(direct(), true));
        q.take(None);
        {
            let wait = q.next(&mut rx, last, Adaptive::default());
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
        q.set_pacing(Pacing {
            fps: 30,
            ..Default::default()
        });
        let last = Some(Instant::now() - Duration::from_millis(50));
        assert!(q.publish(Picture::default(), false));
        {
            let wait = q.next(&mut rx, last, Adaptive::default());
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
        assert_eq!(q.next(&mut rx, last, Adaptive::default()).await, Ok(None));
    }

    #[test]
    fn transient_limits_preserve_the_requested_frame_rate() {
        let decoder = Mailbox::default();
        let window = decoder.clone();
        let rate = |fps| {
            decoder.set_pacing(Pacing {
                fps,
                ..Default::default()
            });
            decoder.current_cap()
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
        assert_eq!(q.next(&mut rx, None, Adaptive::default()).await, Ok(None));
        tx.send(8).unwrap();
        assert_eq!(
            q.next(&mut rx, last, Adaptive::default()).await,
            Ok(Some(8))
        );
        {
            let pending = q.next(&mut rx, last, Adaptive::default());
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
        assert_eq!(
            q.next(&mut rx, last, Adaptive::default()).await,
            Err(RecvError::Closed)
        );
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
    fn gdi_statistics_skip_superseded_images() {
        let q = Mailbox::default();
        q.set_statistics(true);
        assert!(q.publish(Picture::default(), false));
        assert!(!q.publish(Picture::default(), false));
        assert_eq!(q.presented(), 0);
        let shown = q.take(None);
        assert!(q.take(shown).is_some());
        assert_eq!(q.presented(), 1);
        assert_eq!(q.skipped(), 1);
        assert_eq!(q.take_stats(), (1, None));
    }

    #[test]
    fn live_downscale_releases_large_viewer_and_rotation_buffers() {
        let q = Mailbox::default();
        let mut rotation = Rotated::default();
        let mut visible = None;
        let mut allocated = Vec::new();
        for edge in [0, 1440, 960, 720, 0] {
            let (w, h) = output_size(1320, 2868, edge);
            for _ in 0..2 {
                let mut p = q.buffer();
                p.w = w;
                p.h = h;
                p.prepare_pixels();
                assert_eq!(p.pixels.len(), w * h + 16);
                assert!(q.publish(p, false));
                visible = q.take(visible);
            }
            rotation.invalidate();
            rotation.get(visible.as_ref().unwrap(), Rotation::R180);
            let viewer = visible.as_ref().unwrap().pixels.capacity();
            let spare =
                q.0.queue
                    .lock()
                    .unwrap()
                    .spare
                    .as_ref()
                    .unwrap()
                    .pixels
                    .capacity();
            let rotated = rotation.pixels.capacity();
            assert_eq!((viewer, spare, rotated), (w * h + 16, w * h + 16, w * h));
            allocated.push((edge, (viewer + spare) * 4, rotated * 4));
        }
        println!(
            "(preview long edge, two BGRA buffers in bytes, rotation scratch in bytes) = {allocated:?}"
        );
        assert!(allocated[3].1 * 15 < allocated[0].1);
        assert_eq!(allocated[0], allocated[4]);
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
            mailbox
                .next(&mut frames, Some(Instant::now()), Adaptive::default())
                .await,
            Ok(None)
        );
        assert!(mailbox.publish(Picture::default(), false));
        for new_frame in [true, false] {
            let wait = mailbox.next(&mut frames, Some(Instant::now()), Adaptive::default());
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
        assert_eq!(
            mailbox
                .next(&mut frames, Some(last), Adaptive::default())
                .await,
            Ok(None)
        );
    }
    #[tokio::test]
    async fn fps_limit_decodes_dependencies_and_presents_last_update_at_rest() {
        let mailbox = Mailbox::default();
        let (tx, mut frames) = tokio::sync::broadcast::channel(8);
        tx.send(2).unwrap();
        tx.send(3).unwrap();
        mailbox.set_pacing(Pacing {
            fps: 30,
            ..Default::default()
        });
        assert_eq!(
            mailbox
                .next(&mut frames, None, Adaptive::default())
                .await
                .unwrap(),
            None
        );
        mailbox.set_pacing(Pacing {
            fps: 1,
            ..Default::default()
        });
        let last = Some(Instant::now());
        for n in [2, 3] {
            assert_eq!(
                mailbox
                    .next(&mut frames, last, Adaptive::default())
                    .await
                    .unwrap(),
                Some(n)
            );
        }
        mailbox.set_pacing(Pacing {
            fps: 60,
            ..Default::default()
        });
        let t = Instant::now();
        assert_eq!(
            mailbox
                .next(&mut frames, Some(t), Adaptive::default())
                .await
                .unwrap(),
            None
        );
        assert!(t.elapsed() >= Duration::from_secs_f64(1.0 / 60.0));
        mailbox.set_pacing(Pacing::default());
        tx.send(4).unwrap();
        let old = Instant::now() - Duration::from_millis(50);
        assert_eq!(
            mailbox
                .next(&mut frames, Some(old), Adaptive::default())
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            mailbox
                .next(&mut frames, Some(Instant::now()), Adaptive::default())
                .await
                .unwrap(),
            Some(4)
        );
        assert_eq!(
            mailbox
                .next(&mut frames, Some(Instant::now()), Adaptive::default())
                .await
                .unwrap(),
            None
        );
        drop(tx);
        mailbox.set_pacing(Pacing {
            fps: 1,
            ..Default::default()
        });
        assert_eq!(
            mailbox
                .next(&mut frames, Some(Instant::now()), Adaptive::default())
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
        mailbox.set_pacing(Pacing {
            fps: 1,
            ..Default::default()
        });
        assert_eq!(
            mailbox
                .next(&mut frames, Some(Instant::now()), Adaptive::default())
                .await,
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
        mailbox.set_pacing(Pacing {
            fps: 30,
            ..Default::default()
        });
        let latest = tokio::task::spawn_blocking(move || {
            let runtime = tokio::runtime::Handle::current();
            let mut frame = frames.blocking_recv().unwrap();
            let last = Some(Instant::now());
            while let Some(next) = runtime
                .block_on(mailbox.next(&mut frames, last, Adaptive::default()))
                .unwrap()
            {
                frame = next;
            }
            frame
        });
        assert_eq!(latest.await.unwrap(), 3);
    }
}
