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
        crate::draw::set_accent(
            self.prefs.accent,
            self.prefs.theme == crate::preferences::Theme::Black,
        );
        title_theme(self.hwnd);
        panel::theme_changed();
        self.resize_canvas = None;
        self.redraw();
    }
    pub(super) fn covered(&self) -> bool {
        self.prefs.privacy && self.inactive
    }
    pub(super) fn refresh_privacy(&mut self) {
        let hide = self.covered() || self.ui.audio_only;
        if hide {
            self.cancel_benchmark();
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
            && (self.ui.quality.is_some()
                || self.ui.reply_ms.is_some()
                || (self.prefs.audio && !self.ui.floating));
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
        let reply_stale = self.ui.reply_ms.is_some()
            && self
                .last_reply
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(6));
        if reply_stale {
            self.ui.reply_ms = None;
            panel::refresh_page(crate::settings::Page::Connection);
        }
        if stale {
            self.ui.quality = None;
            self.ui.local_delay = None;
            panel::refresh_page(crate::settings::Page::Connection);
        }
        if !self.ui.floating
            && (reply_stale
                || stale
                || (self.prefs.audio && self.ui.output_status != bluetooth::summary(self)))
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
                && !downloading()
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
            "Download {} ({:.1} MiB) from N3moStudio on GitHub?\n\nDeviceSteer checks the file against GitHub’s SHA-256 and saves it in Downloads\\DeviceSteer. This checks the transfer and does not certify the publisher. The installer may be unsigned. You decide when to run Setup.",
            release.name(),
            release.size as f64 / 1048576.
        );
        if MessageBoxW(
            Some(owner),
            &HSTRING::from(body),
            w!("DeviceSteer update"),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONINFORMATION,
        ) == IDYES
            && get() == Some(release)
        {
            start_download(hwnd, release);
        }
    }
}

pub(super) const DOWNLOAD_READY: u32 = WM_APP + 122;
type Download = std::result::Result<std::path::PathBuf, &'static str>;
thread_local! {
    static TRANSFER: RefCell<Option<mpsc::Receiver<Download>>> = const {RefCell::new(None)};
    static MESSAGE: RefCell<Option<String>> = const {RefCell::new(None)};
}
pub(super) fn downloading() -> bool {
    TRANSFER.with_borrow(Option::is_some)
}
pub(super) fn download_label() -> Option<String> {
    MESSAGE.with_borrow(Clone::clone)
}
pub(super) fn clear_download_label() {
    MESSAGE.replace(None);
}

fn start_download(hwnd: HWND, release: crate::updates::Release) {
    let handle = hwnd.0 as usize;
    let (tx, rx) = mpsc::channel();
    let running = std::thread::Builder::new()
        .name("DeviceSteer update".into())
        .spawn(move || {
            if tx.send(crate::updates::download(release)).is_ok() {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(handle as _)),
                        DOWNLOAD_READY,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        })
        .is_ok();
    let label = if running {
        TRANSFER.replace(Some(rx));
        format!("Downloading and verifying Preview {}…", release.version)
    } else {
        "Could not start the download. Try again.".to_string()
    };
    MESSAGE.replace(Some(label));
    APP.with_borrow_mut(|slot| {
        if let Some(a) = slot {
            a.offer_on_idle = false;
            a.sync_update();
        }
    });
}

pub(super) fn download_ready(hwnd: HWND) {
    let Some((result, label)) = APP.with(|slot| {
        let Ok(mut guard) = slot.try_borrow_mut() else {
            unsafe {
                let _ = PostMessageW(Some(hwnd), DOWNLOAD_READY, WPARAM(0), LPARAM(0));
            }
            return None;
        };
        let a = guard.as_mut()?;
        let result = TRANSFER.with_borrow(|rx| rx.as_ref()?.try_recv().ok())?;
        TRANSFER.replace(None);
        if a.exiting {
            return None;
        }
        let label = match &result {
            Ok(_) => {
                a.update = None;
                "Verified and saved in Downloads\\DeviceSteer."
            }
            Err(text) => *text,
        };
        MESSAGE.replace(Some(label.to_string()));
        a.sync_update();
        if a.inactive || a.minimized {
            return None;
        }
        Some((result, label))
    }) else {
        return;
    };

    unsafe {
        let owner = GetLastActivePopup(hwnd);
        if let Ok(path) = result {
            let answer = MessageBoxW(
                Some(owner),
                w!(
                    "The installer matches the SHA-256 published on GitHub. Open its folder?\n\nClose DeviceSteer and run Setup when ready. Windows may warn about an unsigned preview."
                ),
                w!("DeviceSteer update"),
                MB_YESNO | MB_ICONINFORMATION,
            );
            if answer == IDYES {
                use windows::Win32::{
                    System::Com::CoTaskMemFree,
                    UI::Shell::{ILCreateFromPathW, SHOpenFolderAndSelectItems},
                };
                // Select the saved file only. Never pass an .exe to ShellExecute.
                let pidl = ILCreateFromPathW(&HSTRING::from(path.as_os_str()));
                if !pidl.is_null() {
                    let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
                    CoTaskMemFree(Some(pidl.cast()));
                }
            }
        } else {
            let _ = MessageBoxW(
                Some(owner),
                &HSTRING::from(label),
                w!("DeviceSteer update"),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn download_status_survives_focus_changes_and_spurious_notifications() {
        let mut app = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        app.inactive = true;
        APP.replace(Some(app));
        let (tx, rx) = mpsc::channel();
        TRANSFER.replace(Some(rx));
        MESSAGE.replace(Some("Verifying…".into()));
        APP.with_borrow_mut(|s| s.as_mut().unwrap().sync_update());
        download_ready(HWND_MESSAGE);
        assert!(downloading());
        assert!(APP.with_borrow(|slot| slot.as_ref().unwrap().ui.checking_updates));
        tx.send(Err("Transfer failed")).unwrap();
        download_ready(HWND_MESSAGE);
        download_ready(HWND_MESSAGE);
        let app = APP.take().unwrap();
        assert!(!downloading() && !app.ui.checking_updates);
        assert_eq!(app.ui.update_text.as_deref(), Some("Transfer failed"));
        clear_download_label();
        assert_eq!(download_label(), None);
    }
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
