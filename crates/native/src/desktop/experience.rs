//! Window-local privacy, appearance, quality and release prompts. No worker
//! holds a UI borrow during a modal confirmation or shell launch.
use super::*;

fn system_light() -> bool {
    let mut kind = 0u32;
    let mut value = 0u32;
    let mut len = 4u32;
    let status = unsafe {
        windows::Win32::UI::Shell::SHRegGetUSValueW(
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            Some(&mut kind),
            Some((&mut value as *mut u32).cast()),
            Some(&mut len),
            false,
            None,
            0,
        )
    };
    status == ERROR_SUCCESS && kind == 4 && len == 4 && value == 1
}
pub(super) fn title_theme(hwnd: HWND) {
    let dark = i32::from(!crate::draw::light());
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast(),
            4,
        );
    }
}
impl App {
    pub(super) fn follow_theme(&mut self) {
        crate::draw::set_light(self.prefs.theme.light(system_light()));
        title_theme(self.hwnd);
        panel::theme_changed();
        self.resize_canvas = None;
        self.redraw();
    }
    pub(super) fn covered(&self) -> bool {
        self.prefs.privacy && self.inactive
    }
    pub(super) fn refresh_privacy(&mut self) {
        let hide = self.covered();
        if hide {
            self.leave_viewer();
            self.end_trim();
            self.turned = Rotated::default();
            self.resize_canvas = None;
        }
        let changing = matches!(self.ui.mode, Mode::Starting | Mode::Live);
        if changing {
            // The Windows player and direct D3D path both sit above the GDI window.
            // An opaque background on its own would not conceal those surfaces.
            let failed = self
                .direct
                .as_ref()
                .is_some_and(|v| v.visible(!hide).is_err())
                || self
                    .video
                    .as_ref()
                    .is_some_and(|v| v.visible(!hide).is_err());
            if failed {
                self.fail("Could not change video visibility. Reconnect to view again.".into());
                return;
            }
            self.view = View::default();
            self.update_limit();
            if hide && !self.minimized {
                // Paint once immediately so a queued video message cannot leave an old frame on top.
                unsafe {
                    let dc = GetDC(Some(self.hwnd));
                    if !dc.0.is_null() {
                        self.paint(dc);
                        let _ = ReleaseDC(Some(self.hwnd), dc);
                    }
                }
            }
        }
        self.sync_status();
        self.redraw();
    }
    pub(super) fn sync_status(&mut self) {
        let need = self.ui.live()
            && !self.minimized
            && !self.covered()
            && (self.ui.quality.is_some() || (self.prefs.audio && !self.ui.floating));
        if self.status_timer == need {
            return;
        }
        unsafe {
            if need {
                self.status_timer = SetTimer(Some(self.hwnd), STATUS_TIMER, 1000, None) != 0;
            } else {
                let _ = KillTimer(Some(self.hwnd), STATUS_TIMER);
                self.status_timer = false;
            }
        }
    }
    pub(super) fn status_tick(&mut self) {
        let stale = self.ui.quality.is_some()
            && self
                .last_quality
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(6));
        if stale {
            self.ui.quality = None;
            self.ui.local_delay = None;
            panel::refresh_page(crate::settings::Page::Connection);
        }
        if !self.ui.floating
            && (stale || (self.prefs.audio && self.ui.output_status != bluetooth::summary(self)))
        {
            self.redraw();
        }
        self.sync_status();
    }
}

pub(super) fn offer_update(hwnd: HWND, number: u32, manual: bool) {
    let get = || {
        APP.with(|s| {
            let g = s.try_borrow().ok()?;
            let a = g.as_ref()?;
            let r = a.update?.ok()??;
            (!a.exiting
                && a.checking.is_none()
                && r.version == number
                && (manual || (a.ui.idle() && a.prefs.updates && !a.inactive && !a.minimized)))
                .then_some(r)
        })
    };
    let Some(release) = get() else {
        return;
    };
    unsafe {
        let foreground = GetForegroundWindow();
        if !manual && foreground != hwnd {
            return;
        }
        let owner = if GetWindow(foreground, GW_OWNER).ok() == Some(hwnd) {
            foreground
        } else {
            hwnd
        };
        let body = format!(
            "Preview {number} is available for this PC. Open the installer download from N3moStudio on GitHub?\n\nClose DeviceSteer before running Setup. Windows may warn you about unsigned previews."
        );
        if MessageBoxW(
            Some(owner),
            &HSTRING::from(body),
            w!("DeviceSteer update"),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONINFORMATION,
        ) == IDYES
            && get() == Some(release)
        {
            let uri = HSTRING::from(release.installer());
            if !sharing::shell(hwnd, windows::core::PCWSTR(uri.as_ptr())) {
                let _ = MessageBoxW(
                    Some(hwnd),
                    w!("Could not open the download. Visit the project’s GitHub Releases page."),
                    w!("DeviceSteer update"),
                    MB_OK | MB_ICONWARNING,
                );
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cover_only_when_opted_in_and_away() {
        let mut a = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        for inactive in [false, true] {
            a.inactive = inactive;
            for enabled in [false, true] {
                a.prefs.privacy = enabled;
                assert_eq!(a.covered(), enabled && inactive);
            }
        }
    }
}
