//! Viewer statistics and bounded, on-demand benchmark counters.
use std::time::Duration;
#[cfg(windows)]
use std::time::Instant;
#[cfg(windows)]
use windows::Win32::{
    Foundation::FILETIME,
    System::{ProcessStatus::*, Threading::*},
};

#[cfg(windows)]
#[derive(Default, Clone, Copy)]
pub struct Usage {
    pub cpu_percent: Option<f32>,
    pub working_set_mib: Option<f32>,
}

#[cfg(windows)]
#[derive(Default)]
pub struct Monitor {
    last: Option<(Instant, Option<u64>)>,
    usage: Usage,
}

// One bounded sample window per statistics refresh. A percentile highlights
// local stalls that the single most recent frame could hide.
pub struct FrameTimes {
    ms: [u16; 256],
    count: usize,
}
impl Default for FrameTimes {
    fn default() -> Self {
        Self {
            ms: [0; 256],
            count: 0,
        }
    }
}
impl FrameTimes {
    pub fn record(&mut self, elapsed: Duration) {
        self.ms[self.count % self.ms.len()] = elapsed.as_millis().min(u16::MAX as u128) as u16;
        self.count += 1;
    }
    pub fn take_p95(&mut self) -> Option<u16> {
        let n = std::mem::take(&mut self.count).min(self.ms.len());
        if n == 0 {
            return None;
        }
        let rank = (n * 95).div_ceil(100) - 1;
        Some(*self.ms[..n].select_nth_unstable(rank).1)
    }
}

#[cfg(windows)]
impl Monitor {
    pub fn sample(&mut self) -> Usage {
        let now = Instant::now();
        if self
            .last
            .is_some_and(|(at, _)| now.duration_since(at) < Duration::from_secs(1))
        {
            return self.usage;
        }
        let ticks = process_ticks();
        let cpu_percent = self
            .last
            .and_then(|(at, prev)| cpu_since(prev, ticks, now.duration_since(at)));
        self.last = Some((now, ticks));
        let working_set_mib = working_set_mib();
        self.usage = Usage {
            cpu_percent,
            working_set_mib,
        };
        self.usage
    }
}

#[cfg(windows)]
fn working_set_mib() -> Option<f32> {
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut memory = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut memory, size) }
        .as_bool()
        .then_some(memory.WorkingSetSize as f32 / (1024. * 1024.))
}

#[cfg(windows)]
fn cpu_since(start: Option<u64>, end: Option<u64>, elapsed: Duration) -> Option<f32> {
    let delta = end?.checked_sub(start?)?;
    let processors = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
    cpu_percent(delta, elapsed, processors)
}

/// Independent of the periodic statistics panel, which can open, close or
/// discard its own samples in the middle of a run. No frame buffers retained.
#[derive(Default)]
pub struct FrameRun {
    frames: u64,
    timed: u64,
    sum: Duration,
}
impl FrameRun {
    pub fn frame(&mut self, delay: Option<Duration>) {
        self.frames += 1;
        if let Some(delay) = delay {
            self.timed += 1;
            self.sum = self.sum.saturating_add(delay);
        }
    }

    pub fn summary(&self, elapsed: Duration, cpu: Option<f32>, peak: Option<f32>) -> String {
        let cpu = cpu.map_or_else(|| "—".into(), |n| format!("{n:.1}%"));
        let memory = peak.map_or_else(|| "—".into(), |n| format!("{n:.0} MiB"));
        let seconds = elapsed.as_secs_f64();
        let rate = self.frames as f64 / seconds.max(0.001);
        let delay = if self.timed == 0 {
            "—".into()
        } else {
            let ms = self.sum.as_secs_f64() * 1000. / self.timed as f64;
            format!("{ms:.1} ms")
        };
        format!("{seconds:.0}s · CPU {cpu} · Peak {memory} · {rate:.1} fps · Local {delay}")
    }
}

/// Use the whole interval for CPU load. Timer delays on a busy machine must
/// not change the denominator or give short intervals disproportionate weight.
#[cfg(windows)]
pub struct Benchmark {
    pub start: Instant,
    cpu: Option<u64>,
    peak: Option<f32>,
}
#[cfg(windows)]
impl Benchmark {
    pub fn begin() -> Self {
        Self {
            start: Instant::now(),
            cpu: process_ticks(),
            peak: working_set_mib(),
        }
    }

    pub fn sample_memory(&mut self) {
        if let Some(n) = working_set_mib() {
            self.peak = Some(self.peak.unwrap_or(0.).max(n));
        }
    }

    pub fn finish(self, frames: FrameRun) -> String {
        let elapsed = self.start.elapsed();
        let cpu = cpu_since(self.cpu, process_ticks(), elapsed);
        frames.summary(elapsed, cpu, self.peak)
    }
}

#[cfg(windows)]
fn process_ticks() -> Option<u64> {
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut kernel,
            &mut user,
        )
        .ok()?;
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Some(ticks(kernel) + ticks(user))
}

// FILETIME counts 100 ns units across all threads. Use actual elapsed time
// because WM_TIMER delivery may be delayed while the UI thread is busy.
fn cpu_percent(ticks: u64, elapsed: Duration, processors: u32) -> Option<f32> {
    let capacity = elapsed.as_secs_f64() * 10_000_000. * f64::from(processors);
    (capacity > 0.).then(|| (100. * ticks as f64 / capacity).min(100.) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latency_uses_a_bounded_recent_window_and_resets_when_idle() {
        let mut t = FrameTimes::default();
        for i in (1..=100).rev() {
            t.record(Duration::from_millis(i));
        }
        assert_eq!(t.take_p95(), Some(95));
        assert_eq!(t.take_p95(), None);
        for _ in 0..300 {
            t.record(Duration::from_secs(2));
        }
        for _ in 0..256 {
            t.record(Duration::from_millis(4));
        }
        assert_eq!(t.take_p95(), Some(4));
        t.record(Duration::MAX);
        assert_eq!(t.take_p95(), Some(u16::MAX));
    }

    #[test]
    fn benchmark_uses_actual_elapsed_time_and_only_timed_frames_for_delay() {
        let mut run = FrameRun::default();
        assert_eq!(
            run.summary(Duration::from_secs(30), None, None),
            "30s · CPU — · Peak — · 0.0 fps · Local —"
        );
        for _ in 0..310 {
            run.frame(None);
            run.frame(Some(Duration::from_micros(850)));
            run.frame(Some(Duration::from_micros(1550)));
        }
        assert_eq!(
            run.summary(Duration::from_secs(31), Some(1.75), Some(142.4)),
            "31s · CPU 1.8% · Peak 142 MiB · 30.0 fps · Local 1.2 ms"
        );
    }

    #[test]
    fn cpu_is_a_share_of_the_whole_machine() {
        assert_eq!(
            cpu_percent(15_000_000, Duration::from_millis(1500), 8),
            Some(12.5)
        );
        assert_eq!(cpu_percent(0, Duration::from_secs(1), 8), Some(0.));
        assert_eq!(
            cpu_percent(10_000_001, Duration::from_secs(1), 1),
            Some(100.)
        );
        assert_eq!(cpu_percent(0, Duration::from_secs(1), 0), None);
    }
}
