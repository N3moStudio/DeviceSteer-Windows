//! Read-only, on-demand audio diagnostics. A tone exercises the same local
//! speaker path as Both. Its success cannot tell us the iPhone's media route.
use super::*;
use crate::preferences::Output;
use windows::{
    Devices::{
        Enumeration::DeviceInformation,
        Radios::{Radio, RadioKind, RadioState},
    },
    Media::Devices::{AudioDeviceRole, MediaDevice},
};
const DONE: u32 = WM_APP + 81;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Bluetooth {
    On,
    Off,
    Disabled,
    #[default]
    Unknown,
}

impl Bluetooth {
    fn from_states(states: impl Iterator<Item = RadioState>) -> Self {
        let mut status = Self::Unknown;
        for state in states {
            match state {
                RadioState::On => return Self::On,
                RadioState::Off => status = Self::Off,
                RadioState::Disabled if status == Self::Unknown => status = Self::Disabled,
                _ => {}
            }
        }
        status
    }

    fn label(self) -> &'static str {
        match self {
            Self::On => "On",
            Self::Off => "Off",
            Self::Disabled => "Disabled by Windows",
            Self::Unknown => "Could not read the radio",
        }
    }
}

// Leave slow WinRT enumeration off the UI thread and bound each lookup.
// A late callback only owns its private sender and cannot change the next test.
fn resolve<T: Send + 'static>(
    start: impl FnOnce(Box<dyn FnOnce(Result<T>) + Send>) -> Result<()>,
    cancel: impl FnOnce() -> Result<()>,
) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    let result = start(Box::new(move |value| {
        let _ = tx.send(value);
    }));
    if result.is_ok()
        && let Ok(answer) = rx.recv_timeout(Duration::from_secs(2))
    {
        return answer.ok();
    }
    let _ = cancel();
    None
}

fn clean_name(raw: &str) -> Option<String> {
    let name: String = raw
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(90)
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn endpoint() -> Option<String> {
    let id = MediaDevice::GetDefaultAudioRenderId(AudioDeviceRole::Default).ok()?;
    if id.is_empty() {
        return None;
    }
    let op = DeviceInformation::CreateFromIdAsync(&id).ok()?;
    let device = resolve(|done| op.when(done), || op.Cancel())?;
    clean_name(&device.Name().ok()?.to_string_lossy())
}

fn radio() -> Option<Bluetooth> {
    let op = Radio::GetRadiosAsync().ok()?;

    resolve(
        |done| {
            op.when(move |result| {
                // The radio collection is apartment-bound. Only send back a summary.
                done(result.and_then(|radios| {
                    let states = (0..radios.Size()?.min(64)).filter_map(|n| {
                        let radio = radios.GetAt(n).ok()?;
                        if radio.Kind().ok()? == RadioKind::Bluetooth {
                            radio.State().ok()
                        } else {
                            None
                        }
                    });
                    Ok(Bluetooth::from_states(states))
                }));
            })
        },
        || op.Cancel(),
    )
}

#[derive(Default)]
struct Report {
    endpoint: Option<String>,
    radio: Bluetooth,
    played: bool,
}

impl Report {
    fn check() -> Self {
        let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
        let played = crate::audio::test_output().is_ok();
        let mut report = Self {
            played,
            ..Default::default()
        };
        if initialized {
            report.endpoint = endpoint();
            report.radio = radio().unwrap_or_default();
            unsafe {
                RoUninitialize();
            }
        }
        report
    }

    fn describe(&self, app: &App) -> (String, bool) {
        let output = app.prefs.output();
        let receiver = if app.bt.active() {
            "Open"
        } else if app.bt.pending() {
            "Connecting"
        } else {
            "Closed"
        };
        let advice = match output {
            Output::Phone => "iPhone playback is selected. Choose Laptop to hear media here.",
            Output::Copy => {
                "Both copies audio over USB or Wi-Fi and can produce an echo. Choose Laptop for Bluetooth playback."
            }
            Output::Laptop if app.bt.active() => {
                "Only iOS can confirm the destination. In iPhone Control Center, open media output and select this PC."
            }
            Output::Laptop if matches!(self.radio, Bluetooth::Off | Bluetooth::Disabled) => {
                "Turn on Bluetooth and pair your iPhone in Windows. Then select Choose iPhone in DeviceSteer."
            }
            Output::Laptop if !app.ui.live() => {
                "Start viewing the unlocked iPhone, then select Choose iPhone in Audio."
            }
            Output::Laptop if app.ui.locked => "Unlock your iPhone and retry the receiver.",
            Output::Laptop if app.bt.pending() || app.ui.paused => {
                "Wait for the connection to finish, then check again."
            }
            Output::Laptop => {
                "Pair in Windows Bluetooth settings, then use Choose iPhone or Retry saved iPhone in Audio."
            }
        };
        let open_bluetooth = self.played
            && output == Output::Laptop
            && !app.bt.enabled()
            && matches!(self.radio, Bluetooth::Off | Bluetooth::Disabled);
        let details = format!(
            "Windows default output\n{}\n\n{}\n\nBluetooth  ·  {}\nReceiver  ·  {}\nDeviceSteer  ·  {}\n\n{}\n\n{}",
            self.endpoint.as_deref().unwrap_or("Name unavailable"),
            if self.played {
                "Windows accepted the test tone. If you heard nothing, check the volume mixer and app output."
            } else {
                "Test tone failed. Check Sound settings and the installed DeviceSteer decoder."
            },
            self.radio.label(),
            receiver,
            bluetooth::summary(app),
            advice,
            if open_bluetooth {
                "Open Windows Bluetooth settings?"
            } else {
                "Open Windows Sound settings?"
            }
        );
        (details, open_bluetooth)
    }
}

thread_local! {
    static PENDING: RefCell<Option<mpsc::Receiver<Report>>> = const { RefCell::new(None) };
}

impl App {
    pub(super) fn sound_check(&mut self) {
        if self.exiting || self.testing_sound {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let hwnd = self.hwnd.0 as usize;
        self.tone_result = None;
        self.testing_sound = std::thread::Builder::new()
            .name("Check audio".into())
            .spawn(move || {
                if tx.send(Report::check()).is_ok() {
                    unsafe {
                        let _ = PostMessageW(Some(HWND(hwnd as _)), DONE, WPARAM(0), LPARAM(0));
                    }
                }
            })
            .is_ok();
        if self.testing_sound {
            PENDING.replace(Some(rx));
        } else {
            self.tone_result = Some(false);
            self.note(self.lang.t("p5.output").into());
        }
        panel::refresh_page(crate::settings::Page::Audio);
    }
}

fn finish(hwnd: HWND) {
    let Some((details, open_bluetooth)) = APP.with(|slot| {
        let Ok(mut guard) = slot.try_borrow_mut() else {
            unsafe {
                let _ = PostMessageW(Some(hwnd), DONE, WPARAM(0), LPARAM(0));
            }
            return None;
        };
        let a = guard
            .as_mut()
            .filter(|a| !a.exiting && !a.inactive && !a.minimized)?;
        let report = PENDING.with_borrow(|pending| pending.as_ref()?.try_recv().ok())?;
        PENDING.replace(None);
        a.testing_sound = false;
        a.tone_result = Some(report.played);
        panel::refresh_page(crate::settings::Page::Audio);
        Some(report.describe(a))
    }) else {
        return;
    };
    // The modeless settings panel may already have closed. Do not hold a
    // viewer borrow through the nested native dialog or the Settings launch.
    unsafe {
        let owner = GetLastActivePopup(hwnd);
        if MessageBoxW(
            Some(owner),
            &HSTRING::from(details),
            w!("DeviceSteer · Audio check"),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONINFORMATION,
        ) == IDYES
        {
            let page = if open_bluetooth {
                w!("ms-settings:bluetooth")
            } else {
                w!("ms-settings:sound")
            };
            let _ = sharing::shell(hwnd, page);
        }
    }
}

pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM) -> bool {
    match msg {
        DONE => {
            finish(hwnd);
            return true;
        }
        WM_DESTROY => {
            PENDING.replace(None);
        }
        // Never steal focus to show a result while another app is active.
        WM_ACTIVATEAPP | APP_FOCUS | WM_SIZE
            if (msg == WM_SIZE && wp.0 != SIZE_MINIMIZED as usize
                || msg != WM_SIZE && wp.0 != 0)
                && PENDING.with_borrow(Option::is_some) =>
        unsafe {
            let _ = PostMessageW(Some(hwnd), DONE, WPARAM(0), LPARAM(0));
        },
        _ => {}
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_changes_do_not_imply_audible_audio() {
        let mut a = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        let mut r = Report {
            endpoint: Some("Headphones".into()),
            radio: Bluetooth::Off,
            played: true,
        };
        let (text, bluetooth) = r.describe(&a);
        assert!(bluetooth && text.contains("Headphones") && text.contains("Turn on Bluetooth"));
        a.prefs.set_output(Output::Copy);
        let (text, bluetooth) = r.describe(&a);
        assert!(!bluetooth && text.contains("echo"));
        a.prefs.set_output(Output::Phone);
        assert!(r.describe(&a).0.contains("iPhone playback is selected"));
        a.prefs.set_output(Output::Laptop);
        r.played = false;
        let (text, bluetooth) = r.describe(&a);
        assert!(!bluetooth && text.contains("Test tone failed"));
    }

    #[test]
    fn radio_probe_respects_unknown_and_multiple_adapters() {
        use RadioState as R;
        let status = |s: &[R]| Bluetooth::from_states(s.iter().copied());
        assert_eq!(status(&[]), Bluetooth::Unknown);
        assert_eq!(status(&[R::Unknown]), Bluetooth::Unknown);
        assert_eq!(status(&[R::Disabled]), Bluetooth::Disabled);
        assert_eq!(status(&[R::Off, R::Disabled]), Bluetooth::Off);
        assert_eq!(status(&[R::Disabled, R::On, R::Off]), Bluetooth::On);
    }

    #[test]
    fn endpoint_names_cannot_inject_status_lines() {
        assert_eq!(clean_name(" \r\u{202e}\n\0"), None);
        assert_eq!(clean_name("USB\n🎵 & Monitor").unwrap(), "USB🎵 & Monitor");
        assert_eq!(clean_name(&"a".repeat(150)).unwrap().len(), 90);
    }

    #[test]
    fn callback_reports_once_and_cancels_failed_requests() {
        assert_eq!(
            resolve(
                |done| {
                    done(Ok(19));
                    Ok(())
                },
                || panic!()
            ),
            Some(19)
        );
        let mut cancelled = false;
        assert_eq!(
            resolve::<i32>(
                |_| Err(windows::core::Error::from_hresult(E_FAIL)),
                || {
                    cancelled = true;
                    Ok(())
                }
            ),
            None
        );
        assert!(cancelled);
    }
}
