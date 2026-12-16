//! Read real system settings on connect and on power/display changes, with no polling.
use super::*;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

// Never wait on the phone in WM_POWERBROADCAST. Cancel local input before
// sleeping, even when the user has opted out of automatic recovery.
pub(super) fn suspend_view(a: &mut App) {
    if !a.exiting && a.ui.live() {
        a.cancel_benchmark();
        a.leave_viewer();
    }
}

fn should_probe(a: &App) -> bool {
    !a.exiting && a.ui.live() && !a.ui.paused && a.prefs.failover && a.worker.is_some()
}

pub(super) fn resume_view(a: &mut App) {
    if should_probe(a) {
        // The normal command queue ties this notification to the current
        // worker, playback epoch and input revision. It cannot start a job.
        a.send(Input::Resume);
    }
}

fn status() -> Option<SYSTEM_POWER_STATUS> {
    let mut state = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut state) }
        .ok()
        .map(|_| state)
}
pub(super) fn low_battery() -> bool {
    status().is_some_and(should_cap)
}
pub(super) fn on_battery() -> bool {
    status().is_some_and(|s| s.ACLineStatus == 0)
}
fn should_cap(s: SYSTEM_POWER_STATUS) -> bool {
    s.ACLineStatus == 0 && (s.SystemStatusFlag == 1 || s.BatteryLifePercent <= 20)
}
pub(super) fn refresh_rate(hwnd: HWND) -> u32 {
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if GetMonitorInfoW(
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            &mut info.monitorInfo,
        )
        .as_bool()
            && EnumDisplaySettingsW(
                windows::core::PCWSTR(info.szDevice.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut mode,
            )
            .as_bool()
            && (24..=500).contains(&mode.dmDisplayFrequency)
        {
            mode.dmDisplayFrequency
        } else {
            60
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn suspend_releases_typing_and_wake_targets_only_the_same_live_worker() {
        let mut a = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        let (worker, mut messages) = Worker::test_channel();
        a.worker = Some(worker);
        a.ui.mode = Mode::Live;
        a.epoch = 3;
        a.input_revision = 4;
        a.prefs.failover = false;
        let focus = Focus::new();
        a.focus = Some(focus.clone());
        a.ui.keyboard = true;
        a.finger = true;
        suspend_view(&mut a);
        assert!(!focus.active() && !a.ui.keyboard && !a.finger);
        assert!(matches!(messages.try_recv(), Ok((3, 4, Input::Release))));
        assert!(matches!(messages.try_recv(), Ok((3, 4, Input::Detach))));
        resume_view(&mut a);
        assert!(messages.try_recv().is_err());
        a.prefs.failover = true;
        resume_view(&mut a);
        assert!(matches!(messages.try_recv(), Ok((3, 4, Input::Resume))));
        a.ui.mode = Mode::Closing;
        resume_view(&mut a);
        assert!(messages.try_recv().is_err());
    }

    #[test]
    fn wake_only_checks_an_existing_view_with_recovery_enabled() {
        let mut a = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        a.ui.mode = Mode::Live;
        assert!(!should_probe(&a));
        a.worker = Some(Worker::inert());
        assert!(should_probe(&a));
        a.prefs.failover = false;
        assert!(!should_probe(&a));
        a.prefs.failover = true;
        a.ui.paused = true;
        assert!(!should_probe(&a));
        a.ui.paused = false;
        a.exiting = true;
        assert!(!should_probe(&a));
        a.exiting = false;
        for mode in [
            Mode::Idle,
            Mode::List,
            Mode::Starting,
            Mode::Setup,
            Mode::Pair,
            Mode::Closing,
            Mode::Error,
        ] {
            a.ui.mode = mode;
            assert!(!should_probe(&a));
        }
    }

    #[test]
    fn power_saver_only_applies_on_battery() {
        let status = |ac, pct, saver| SYSTEM_POWER_STATUS {
            ACLineStatus: ac,
            BatteryLifePercent: pct,
            SystemStatusFlag: saver,
            ..Default::default()
        };
        assert!(should_cap(status(0, 20, 0)) && should_cap(status(0, 62, 1)));
        assert!(
            !should_cap(status(1, 11, 1))
                && !should_cap(status(0, 255, 0))
                && !should_cap(status(255, 9, 0))
        );
    }
}
