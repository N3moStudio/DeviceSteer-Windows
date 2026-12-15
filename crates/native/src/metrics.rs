//! Process counters for the visible performance panel. The host drives sampling.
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
        let cpu_percent = self.last.and_then(|(at, prev)| {
            let delta = ticks?.checked_sub(prev?)?;
            let processors = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
            cpu_percent(delta, now.duration_since(at), processors)
        });
        self.last = Some((now, ticks));
        let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let mut memory = PROCESS_MEMORY_COUNTERS {
            cb: size,
            ..Default::default()
        };
        let working_set_mib =
            unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut memory, size) }
                .as_bool()
                .then_some(memory.WorkingSetSize as f32 / (1024. * 1024.));
        self.usage = Usage {
            cpu_percent,
            working_set_mib,
        };
        self.usage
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
