//! Read real system settings on connect and on power/display changes, with no polling.
use super::*;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

pub(super) fn low_battery() -> bool {
    let mut state = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut state) }.is_ok() && should_cap(state)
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
