//! Process counters for the visible performance panel. The host drives sampling.
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::FILETIME,
    System::{ProcessStatus::*, Threading::*},
};

#[derive(Default, Clone, Copy)]
pub struct Usage {
    pub cpu_percent: Option<f32>,
    pub working_set_mib: Option<f32>,
}

#[derive(Default)]
pub struct Monitor {
    last: Option<(Instant, Option<u64>)>,
    usage: Usage,
}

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
