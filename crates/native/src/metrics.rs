//! Viewer statistics and bounded, on-demand benchmark counters.
use std::time::Duration;
#[cfg(windows)]
use std::time::Instant;
#[cfg(windows)]
use windows::Win32::{
    Foundation::FILETIME,
    System::{ProcessStatus::*, Threading::*},
};

/// GetSystemTimes reports kernel ticks including idle time for all processors.
#[derive(Clone, Copy)]
pub struct CpuTimes {
    idle: u64,
    total: u64,
}
impl CpuTimes {
    #[cfg(windows)]
    pub fn read() -> Option<Self> {
        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe {
            GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()?;
        }
        Some(Self {
            idle: ticks(idle),
            total: ticks(kernel).checked_add(ticks(user))?,
        })
    }
    pub fn busy_since(self, old: Self) -> Option<u64> {
        let total = self.total.checked_sub(old.total)?;
        let idle = self.idle.checked_sub(old.idle)?;
        total
            .checked_sub(idle)?
            .checked_mul(100)?
            .checked_div(total)
    }

    #[cfg(test)]
    pub fn sample(idle: u64, total: u64) -> Self {
        Self { idle, total }
    }
}

#[cfg(windows)]
fn ticks(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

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

    // A static phone or a missing metric cannot calibrate a live workload.
    fn recommendation(&self, elapsed: Duration, cpu: Option<f32>, peak: Option<f32>) -> Advice {
        if self.timed < 120 || (self.timed as f64) < elapsed.as_secs_f64() * 5. {
            return Advice::Retry;
        }
        let Some(cpu) = cpu else { return Advice::Retry };
        let delay_ms = self.sum.as_secs_f64() * 1000. / self.timed as f64;
        // A high average delay can also come from the network. Never reduce
        // quality based on delay alone when viewer resource use is light.
        if cpu >= 8. || (cpu >= 5. && delay_ms >= 33.) {
            Advice::Economy
        } else if cpu >= 3.5 || peak.is_some_and(|n| n >= 290.) {
            Advice::Adaptive
        } else {
            Advice::Keep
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Advice {
    Retry,
    Keep,
    Adaptive,
    Economy,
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

    pub fn finish(self, frames: FrameRun) -> (String, Advice) {
        let elapsed = self.start.elapsed();
        let cpu = cpu_since(self.cpu, process_ticks(), elapsed);
        (
            frames.summary(elapsed, cpu, self.peak),
            frames.recommendation(elapsed, cpu, self.peak),
        )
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
    fn cpu_samples_reject_counter_rollbacks_and_missing_time() {
        let start = CpuTimes::sample(200, 1000);
        assert_eq!(CpuTimes::sample(218, 1100).busy_since(start), Some(82));
        assert_eq!(CpuTimes::sample(200, 1100).busy_since(start), Some(100));
        assert_eq!(CpuTimes::sample(300, 1100).busy_since(start), Some(0));
        for sample in [
            start,
            CpuTimes::sample(199, 1000),
            CpuTimes::sample(201, 104),
            CpuTimes::sample(302, 1100),
        ] {
            assert_eq!(sample.busy_since(start), None);
        }
    }

    #[test]
    fn recommendations_use_the_test_workload_and_avoid_unmeasured_load() {
        let elapsed = Duration::from_secs(30);
        let mut frames = FrameRun::default();
        for _ in 0..150 {
            frames.frame(None);
        }
        assert_eq!(
            frames.recommendation(elapsed, Some(9.), Some(154.)),
            Advice::Retry
        );
        for _ in 0..300 {
            frames.frame(Some(Duration::from_millis(4)));
        }
        assert_eq!(frames.recommendation(elapsed, None, None), Advice::Retry);
        assert_eq!(
            frames.recommendation(elapsed, Some(2.5), Some(182.)),
            Advice::Keep
        );
        assert_eq!(
            frames.recommendation(elapsed, Some(4.), Some(175.)),
            Advice::Adaptive
        );
        assert_eq!(
            frames.recommendation(elapsed, Some(2.), Some(300.)),
            Advice::Adaptive
        );
        assert_eq!(
            frames.recommendation(elapsed, Some(8.), Some(160.)),
            Advice::Economy
        );
        for _ in 0..300 {
            frames.frame(Some(Duration::from_millis(70)));
        }
        assert_eq!(
            frames.recommendation(elapsed, Some(5.), Some(166.)),
            Advice::Economy
        );
        assert_eq!(
            frames.recommendation(elapsed, Some(1.), Some(166.)),
            Advice::Keep
        );
    }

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
