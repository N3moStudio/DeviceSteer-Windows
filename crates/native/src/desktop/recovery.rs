//! Crash recovery is scoped to one Windows user and one active viewer. Only
//! known event labels and local timestamps can cross into a diagnostic report.
use super::*;
use devicesteer_core::{ConnectionDiagnostic as Diagnostic, Transport};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use windows::Win32::{
    System::{Com::CoTaskMemFree, SystemInformation::GetLocalTime},
    UI::Shell::{FOLDERID_Downloads, KF_FLAG_CREATE, SHGetKnownFolderPath},
};

pub(super) const HISTORY: u32 = WM_APP + 102;
pub(super) const EXPORT: u32 = WM_APP + 103;
const LIMIT: usize = 24;
const FILE: &str = "viewer-history.json";
const STOPPED: &str = "Viewing stopped";
const INTERRUPTED: &str = "Previous viewer closed unexpectedly";
const FAILED: &str = "Session error · check the phone and video decoder";
const WAITING: &str = "Stream paused · waiting for a fresh frame";
const RESUMED: &str = "Stream resumed";
const RETRY: &str = "Reopening stream · retry or connection switch";
const WIFI_TIMEOUT: &str = "No reply · wake your iPhone and check Wi-Fi";
const EXPIRED: &str = "Startup timed out · check the cable or Wi-Fi";
const UNSPECIFIED: &str = "Viewing started";
const PRIVATE: &str = "Connected by private address";

// Never persist or export raw errors. The on-disk labels must also pass this
// allowlist when reloaded. A modified local journal cannot inject free text.
fn label(value: &str) -> Option<&'static str> {
    use Diagnostic::*;
    [
        STOPPED,
        INTERRUPTED,
        FAILED,
        WAITING,
        RESUMED,
        RETRY,
        WIFI_TIMEOUT,
        EXPIRED,
        UNSPECIFIED,
        PRIVATE,
    ]
    .into_iter()
    .chain(
        [
            NoDevice,
            UsbUnavailable,
            UsbFound,
            UsbLive,
            UsbConnectionFailed,
            SetupRequired,
            UnsupportedOs,
            WifiSaved,
            WifiFound,
            WifiLive,
            WifiDiscoveryFailed,
            WifiUnanswered,
            NoPairing,
            PairingUnreadable,
            PairingWriteFailed,
            PairingUnavailable,
            PairingNoReply,
            PairingIncomplete,
            PairingFailed,
            PairingApprovalTimeout,
            PairingCodeUnverified,
            PairingCodeInterrupted,
            PairingCodeExpired,
            PairingRejected,
            IdentityMismatch,
            AddressFailed,
            WifiUnreachable,
            WifiReachTimeout,
            WifiHandshakeTimeout,
            WifiInterrupted,
            WifiTunnelFailed,
            WifiTunnelTimeout,
            ConnectionTimedOut,
        ]
        .into_iter()
        .map(|d| d.title()),
    )
    .find(|item| *item == value)
}

fn timestamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

fn valid_timestamp(s: &str) -> bool {
    s.len() == 19
        && s.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            10 => b == b' ',
            13 | 16 => b == b':',
            _ => b.is_ascii_digit(),
        })
}

#[derive(Clone, Debug, Default)]
struct Marker {
    id: Option<String>,
    compact: bool,
    view_only: bool,
}
impl Marker {
    fn read(value: &Value) -> Option<Self> {
        value.is_object().then(|| Self {
            id: value["id"]
                .as_str()
                .filter(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_owned),
            compact: value["compact"] == true,
            view_only: value["view_only"] == true,
        })
    }
    fn write(&self) -> Value {
        json!({"id":self.id,"compact":self.compact,"view_only":self.view_only})
    }
}

#[derive(Default)]
pub(super) struct State {
    // A second instance cannot consume an active viewer's recovery marker.
    owner: Option<(File, PathBuf)>,
    history: VecDeque<(String, &'static str)>,
    pending: Option<Marker>,
    active: Option<Marker>,
    restoring: Option<Marker>,
    failed: bool,
}

impl State {
    fn open(dir: &Path, save_history: bool) -> io::Result<Self> {
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("viewer-history.lock"))?;
        file.try_lock().map_err(io::Error::other)?;
        let mut s = Self {
            owner: Some((file, dir.to_owned())),
            ..Self::default()
        };
        let mut bytes = Vec::new();
        let file = match File::open(dir.join(FILE)) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(s),
            Err(e) => return Err(e),
        };
        file.take(16384).read_to_end(&mut bytes)?;
        if let Ok(doc) = serde_json::from_slice::<Value>(&bytes)
            && doc
                .get("active")
                .is_some_and(|v| v.is_object() || v.is_null())
        {
            if let Some(rows) = doc["events"].as_array() {
                for row in rows.iter().take(LIMIT) {
                    if let Some(at) = row[0].as_str().filter(|s| valid_timestamp(s))
                        && let Some(text) = row[1].as_str().and_then(label)
                    {
                        s.history.push_back((at.to_owned(), text));
                    }
                }
            }
            s.pending = Marker::read(&doc["active"]);
            if s.pending.is_some() {
                // One-shot offer. Keep the recovered marker only in memory.
                if save_history {
                    s.push(INTERRUPTED);
                } else {
                    s.persist();
                }
            }
        } else {
            // Don't start unattended sessions if the journal was damaged.
            s.pending = Some(Marker::default());
        }
        Ok(s)
    }

    fn persist(&self) {
        let Some((_, dir)) = &self.owner else {
            return;
        };
        let path = dir.join(FILE);
        let bytes = json!({"active":self.active.as_ref().map(Marker::write),"events":self.history})
            .to_string();
        // PID reuse after a crash can leave an occupied temporary name.
        // Skip collisions without opening or removing a pre-existing file.
        for n in 0..8 {
            let tmp = path.with_extension(format!("{}.{n}.tmp", std::process::id()));
            let mut file = match File::create_new(&tmp) {
                Ok(file) => file,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(_) => return,
            };
            let ok = file.write_all(bytes.as_bytes()).is_ok();
            drop(file);
            if !ok || fs::rename(&tmp, &path).is_err() {
                let _ = fs::remove_file(tmp);
            }
            return;
        }
    }

    fn push(&mut self, event: &'static str) {
        let Some(event) = label(event) else {
            return;
        };
        self.history.push_front((timestamp(), event));
        self.history.truncate(LIMIT);
        self.persist();
    }

    fn rows(&self, max: usize) -> String {
        if self.history.is_empty() {
            return "No connection events yet.".to_string();
        }
        self.history
            .iter()
            .take(max)
            .map(|(at, text)| format!("{at}   {text}"))
            .collect::<Vec<_>>()
            .join("\r\n")
    }
}

impl App {
    pub(super) fn open_recovery(&mut self) {
        self.recovery = State::open(
            &devicesteer_core::paths::state_dir(),
            self.prefs.save_history,
        )
        .unwrap_or_else(|_| State {
            // Do not race a running viewer or auto-start with an unreadable journal.
            pending: Some(Marker::default()),
            ..State::default()
        });
    }

    pub(super) fn checkpoint_layout(&mut self) {
        if let Some(mark) = &mut self.recovery.active {
            mark.compact = self.ui.floating && !self.ui.study;
            mark.view_only = self.ui.view_only;
            self.recovery.persist();
            self.save();
        }
    }

    pub(super) fn mark_session(&mut self) {
        if self.recovery.owner.is_none() {
            return;
        }
        let id = self
            .ui
            .device()
            .filter(|d| !d.udid.is_empty() && self.ui.private.is_none())
            .map(|d| connect17::digest(&d.udid));
        let restoring = self
            .recovery
            .restoring
            .take()
            .filter(|m| m.id.is_some() && m.id == id);
        if let Some(mark) = restoring {
            self.ui.view_only = mark.view_only;
            if mark.compact && !self.ui.floating {
                self.toggle_floating();
            }
        }
        self.recovery.active = Some(Marker {
            id,
            compact: self.ui.floating && !self.ui.study,
            view_only: self.ui.view_only,
        });
        self.recovery.failed = false;
        // The active marker is required for crash recovery. Time-stamped
        // history is separate and opt-in, even on an upgrade.
        if self.prefs.save_history {
            let event = if self.ui.private.is_some() {
                PRIVATE
            } else {
                self.ui
                    .connected
                    .map_or(UNSPECIFIED, |t| Diagnostic::for_transport(t).title())
            };
            self.recovery.push(event);
        } else {
            self.recovery.persist();
        }
        self.save();
    }

    pub(super) fn session_closed(&mut self) {
        self.recovery.restoring = None;
        if self.recovery.active.take().is_some() {
            if self.recovery.failed || !self.prefs.save_history {
                self.recovery.persist();
            } else {
                self.recovery.push(STOPPED);
            }
        }
        self.recovery.failed = false;
    }

    pub(super) fn log_connection(&mut self, event: &Event) {
        if !self.prefs.save_history {
            return;
        }
        let text = match event {
            Event::ConnectionFailed(d) | Event::Offline(_, d) => {
                self.recovery.failed = true;
                d.title()
            }
            Event::Restart => RETRY,
            Event::Error(_) => {
                self.recovery.failed = true;
                FAILED
            }
            Event::WaitingWifi => WIFI_TIMEOUT,
            Event::Paused(true) if !self.ui.paused => WAITING,
            Event::Paused(false) if self.ui.paused => RESUMED,
            _ => return,
        };
        self.recovery.push(text);
    }

    pub(super) fn log_startup_timeout(&mut self) {
        if self.prefs.save_history {
            self.recovery.push(EXPIRED);
        }
    }

    fn history_rows(&self, max: usize) -> String {
        if self.prefs.save_history {
            self.recovery.rows(max)
        } else {
            "Connection history is off.".into()
        }
    }

    fn recovery_target(&self) -> Option<usize> {
        let id = self.recovery.pending.as_ref()?.id.as_ref()?;
        self.ui.devices.iter().position(|d| {
            !d.udid.is_empty()
                && connect17::digest(&d.udid) == *id
                && d.setup.is_none()
                && d.error.is_none()
                && d.unsupported.is_none()
                && (!d.transports.is_empty() || self.ui.wifi_saved.contains(&d.udid))
        })
    }

    pub(super) fn recover_previous(&mut self) -> bool {
        if self.recovery.pending.is_none() {
            return false;
        }
        if self.recovery.owner.is_none() {
            self.note("Automatic launch unavailable in this window.".into());
            return true;
        }
        if let Some(i) = self.recovery_target()
            && self.ui.private.is_none()
            && !self.exiting
            && self.ui.mode == Mode::Idle
        {
            self.ui.selected = i;
            self.apply_phone_profile();
            // No window activation or nested modal loop. If discovery finished
            // behind another window the offer waits here for the user.
            self.ui.recovery_offer = Some(RecoveryOffer::default());
        } else {
            self.note("Choose an iPhone to reconnect.".into());
        }
        true
    }

    pub(super) fn dismiss_previous(&mut self) {
        // The very first list request runs before an offer can be shown.
        // Never consume its pending journal entry.
        if self.ui.recovery_offer.take().is_some() {
            self.recovery.pending = None;
            self.view = View::default();
        }
    }

    pub(super) fn clear_recovery_focus(&mut self) {
        if let Some(offer) = &mut self.ui.recovery_offer
            && offer.focus.take().is_some()
        {
            self.redraw();
        }
    }

    pub(super) fn recovery_key(&mut self, vk: usize) -> bool {
        let Some(offer) = &mut self.ui.recovery_offer else {
            return false;
        };
        match vk {
            9 => {
                offer.focus = Some(if offer.focus == Some(Action::DismissRecovery) {
                    Action::Recover
                } else {
                    Action::DismissRecovery
                });
                self.redraw();
            }
            27 => self.activate(Action::DismissRecovery),
            13 | 32 => {
                if let Some(action) = offer.focus {
                    self.activate(action);
                }
            }
            _ => return false,
        }
        true
    }

    // Selection or connectivity can change between drawing the card and
    // accepting it. Recheck the exact target at dispatch, never by name.
    fn recovery_job(&mut self, foreground: bool) -> Option<Job> {
        if !foreground
            || self.ui.recovery_offer.is_none()
            || self.recovery.owner.is_none()
            || self.generation != 1
            || self.worker.is_some()
            || self.exiting
            || self.minimized
            || self.inactive
            || self.ui.mode != Mode::Idle
            || self.ui.private.is_some()
            || self.recovery_target() != Some(self.ui.selected)
        {
            return None;
        }
        let id = self.ui.device()?.udid.clone();
        let mut prefs = self.preferences();
        prefs.auto = false;
        self.recovery.restoring = self.recovery.pending.take();
        self.dismiss_previous();
        Some(Job::Watch(id, prefs, None, None))
    }

    pub(super) fn resume_previous(&mut self) {
        if let Some(job) = self.recovery_job(unsafe { GetForegroundWindow() == self.hwnd }) {
            self.begin(job);
        }
    }

    fn report_text(&self) -> String {
        use crate::preferences::Output;
        let sound = match self.prefs.output() {
            Output::Copy => "Both",
            Output::Laptop => "Laptop",
            Output::Phone => "iPhone",
        };
        let route = if self.ui.private.is_some() {
            "Private network"
        } else {
            match self.ui.connected {
                Some(Transport::Wifi) => "Wi-Fi",
                Some(Transport::Usb) => "USB",
                None => "Disconnected",
            }
        };
        let quality = self
            .ui
            .quality
            .map(|q| {
                let jitter = q
                    .jitter_ms
                    .filter(|d| d.is_finite())
                    .map_or_else(|| "unavailable".to_string(), |d| format!("{d:.1} ms"));
                format!(
                    "Incoming {:.1} fps · Lost {} · Jitter {jitter}",
                    q.fps, q.lost
                )
            })
            .unwrap_or_else(|| "No stream sample".into());
        let status = self.ui.last_failure.unwrap_or_else(|| {
            self.ui.connected.map_or_else(
                || {
                    self.ui.discovery.diagnostic(
                        self.ui.device(),
                        self.ui.paired(),
                        self.ui.wifi_unreadable,
                    )
                },
                Diagnostic::for_transport,
            )
        });
        let codec = match self.ui.live_codec {
            Some(
                code @ ("HEVC · D3D11 Direct"
                | "HEVC · D3D11 VP"
                | "HEVC · D3D11"
                | "HEVC · CPU"
                | "HEVC · Windows"),
            ) => code,
            _ => self.ui.backend.label(),
        };
        let delay = self
            .ui
            .local_delay
            .map(|d| format!("{d} ms"))
            .unwrap_or_else(|| "unavailable".into());
        format!(
            "DeviceSteer {} for Windows {}\r\n{} (local time)\r\nConnection  {route}\r\n{}\r\n{}\r\nPreview  {codec} · Local p95 {delay} · Skipped {}\r\n{quality}\r\nAudio preference  {sound}\r\n\r\nRecent events, newest first (local time)\r\n{}\r\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::ARCH,
            timestamp(),
            status.title(),
            status.advice(),
            self.ui.skipped,
            self.history_rows(LIMIT)
        )
    }
}

fn save_diagnostics(text: &str) -> anyhow::Result<String> {
    let base = unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_CREATE, None)?;
        let dir = PathBuf::from(path.to_hstring().to_os_string());
        CoTaskMemFree(Some(path.0.cast()));
        dir
    };
    let name = format!("DeviceSteer diagnostics {}", timestamp().replace(':', "-"));
    for n in 0..100 {
        let suffix = if n == 0 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let filename = format!("{name}{suffix}.txt");
        match File::create_new(base.join(&filename)) {
            Ok(mut f) => {
                f.write_all(text.as_bytes())?;
                return Ok(filename);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    anyhow::bail!("No free file name")
}

pub(super) fn report(hwnd: HWND, export: bool) {
    let Some((history, text)) = APP.with(|s| {
        let guard = s.try_borrow().ok()?;
        let a = guard.as_ref().filter(|a| !a.exiting && a.hwnd == hwnd)?;
        Some((a.history_rows(8), a.report_text()))
    }) else {
        return;
    };
    let owner = unsafe { GetLastActivePopup(hwnd) };
    if !export {
        let details = format!(
            "{history}\n\nNewest first in local time. Export up to {LIMIT} events and technical settings to a text file in Downloads?\nNo phone IDs, addresses, pairing data, screenshots or clipboard contents."
        );
        if unsafe {
            MessageBoxW(
                Some(owner),
                &HSTRING::from(details),
                w!("DeviceSteer · Connection history"),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONINFORMATION,
            )
        } != IDYES
        {
            return;
        }
    }
    let msg = match save_diagnostics(&text) {
        Ok(name) => format!(
            "Saved to Downloads\n{name}\n\nReview local event times and performance details before sharing."
        ),
        Err(_) => {
            "Couldn't save the report. Check access to Downloads and available disk space.".into()
        }
    };
    unsafe {
        MessageBoxW(
            Some(owner),
            &HSTRING::from(msg),
            w!("DeviceSteer · Diagnostics"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use devicesteer_core::{DeviceInfo, SetupStep};

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path =
                std::env::temp_dir().join(format!("device-recovery-{}-{now}", std::process::id()));
            fs::create_dir(&path).unwrap();
            Temp(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            // The fixture contains only its own synthetic journal and lock.
            for name in [FILE, "viewer-history.lock"] {
                let _ = fs::remove_file(self.0.join(name));
            }
            let _ = fs::remove_dir(&self.0);
        }
    }
    fn app() -> App {
        let mut a = App::new(HWND_MESSAGE, Preferences::read(&Value::Null), 1.);
        for id in ["other", "wanted"] {
            a.ui.devices.push(DeviceInfo {
                udid: id.into(),
                transports: vec![Transport::Wifi],
                name: Some("private phone".into()),
                product_type: None,
                model_name: None,
                device_class: None,
                os_version: None,
                build_version: None,
                setup: None,
                unsupported: None,
                error: None,
            });
        }
        a
    }
    fn mark() -> Marker {
        Marker {
            id: Some(connect17::digest("wanted")),
            compact: true,
            view_only: true,
        }
    }
    #[test]
    fn disabled_history_preserves_existing_entries_without_logging_or_exporting_them() {
        let dir = Temp::new();
        let at = "2026-09-30 09:21:14";
        let doc = json!({"active": mark().write(), "events": [[at, RETRY]]});
        fs::write(dir.0.join(FILE), doc.to_string()).unwrap();
        let mut a = app();
        assert!(!a.prefs.save_history);
        a.recovery = State::open(&dir.0, false).unwrap();
        assert_eq!(a.recovery_target(), Some(1));
        a.log_connection(&Event::Restart);
        a.log_connection(&Event::Error("ignored".into()));
        a.log_startup_timeout();
        assert_eq!(a.recovery.history.len(), 1);
        assert!(!a.recovery.failed);
        assert!(!a.report_text().contains(at));
        assert!(a.history_rows(8).contains("off"));
        a.recovery.active = Some(mark());
        a.recovery.persist();
        a.session_closed();
        drop(a);
        let mut a = app();
        a.recovery = State::open(&dir.0, false).unwrap();
        assert!(a.recovery.pending.is_none());
        assert_eq!(a.recovery.history.len(), 1);
        a.prefs.save_history = true;
        a.log_startup_timeout();
        assert_eq!(a.recovery.history.len(), 2);
        assert!(a.report_text().contains(at));
        a.prefs.save_history = false;
        a.log_connection(&Event::Restart);
        assert_eq!(a.recovery.history.len(), 2);
        assert!(!a.report_text().contains(at));
    }

    #[test]
    fn disabled_history_does_not_write_idle_events_or_repeat_a_crash_offer() {
        let dir = Temp::new();
        let mut a = app();
        a.recovery = State::open(&dir.0, false).unwrap();
        a.log_connection(&Event::Restart);
        a.log_startup_timeout();
        assert!(!dir.0.join(FILE).exists());
        a.recovery.active = Some(mark());
        a.recovery.persist();
        drop(a);
        let reopened = State::open(&dir.0, false).unwrap();
        assert!(reopened.pending.is_some() && reopened.history.is_empty());
        drop(reopened);
        let reopened = State::open(&dir.0, false).unwrap();
        assert!(reopened.pending.is_none() && reopened.history.is_empty());
    }

    #[test]
    fn active_viewer_owns_the_journal_and_clean_stop_never_offers_recovery() {
        let dir = Temp::new();
        let mut a = app();
        a.prefs.save_history = true;
        a.recovery = State::open(&dir.0, true).unwrap();
        a.recovery.active = Some(mark());
        a.recovery.persist();
        assert!(State::open(&dir.0, true).is_err());
        a.session_closed();
        a.session_closed();
        drop(a);
        let reopened = State::open(&dir.0, true).unwrap();
        assert!(reopened.pending.is_none());
        assert_eq!(reopened.history.len(), 1);
        assert_eq!(reopened.history[0].1, STOPPED);
    }

    #[test]
    fn a_stale_temp_file_cannot_keep_a_cleanly_closed_session_active() {
        let dir = Temp::new();
        let mut a = app();
        a.prefs.save_history = true;
        a.recovery = State::open(&dir.0, true).unwrap();
        a.recovery.active = Some(mark());
        a.recovery.persist();
        let occupied = dir
            .0
            .join(FILE)
            .with_extension(format!("{}.0.tmp", std::process::id()));
        fs::write(&occupied, b"untouched").unwrap();
        a.session_closed();
        drop(a);
        assert_eq!(fs::read(&occupied).unwrap(), b"untouched");
        fs::remove_file(occupied).unwrap();
        let reopened = State::open(&dir.0, true).unwrap();
        assert!(reopened.pending.is_none());
        assert_eq!(reopened.history.front().unwrap().1, STOPPED);
    }

    #[test]
    fn reentrant_close_leaves_the_window_alive_for_clean_shutdown() {
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                1,
                1,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .unwrap();
            APP.with_borrow_mut(|_| {
                proc(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            });
            assert!(IsWindow(Some(hwnd)).as_bool());
            let mut m = MSG::default();
            assert!(PeekMessageW(&mut m, Some(hwnd), WM_CLOSE, WM_CLOSE, PM_REMOVE).as_bool());
            assert_eq!(m.message, WM_CLOSE);
            DestroyWindow(hwnd).unwrap();
        }
    }

    #[test]
    fn interrupted_view_is_offered_once_and_only_to_the_exact_device() {
        let dir = Temp::new();
        let mut s = State::open(&dir.0, true).unwrap();
        s.active = Some(mark());
        s.persist();
        drop(s); // The process is lost without session_closed().
        let mut a = app();
        a.recovery = State::open(&dir.0, true).unwrap();
        assert_eq!(a.recovery.history[0].1, INTERRUPTED);
        let marker = a.recovery.pending.as_ref().unwrap();
        assert!(marker.compact && marker.view_only);
        assert_eq!(a.recovery_target(), Some(1));
        a.ui.devices[1].setup = Some(SetupStep::Trust);
        assert_eq!(a.recovery_target(), None);
        a.ui.devices.remove(1);
        assert_eq!(a.recovery_target(), None);
        drop(a);
        assert!(State::open(&dir.0, true).unwrap().pending.is_none());
    }

    fn offered(dir: &Temp) -> App {
        let mut a = app();
        a.generation = 1;
        a.recovery = State::open(&dir.0, false).unwrap();
        a.recovery.pending = Some(mark());
        a.prefs.launch = true;
        a.prefs.auto = true;
        assert!(!a.launch_previous());
        assert!(a.ui.recovery_offer.is_some() && a.worker.is_none());
        assert_eq!(a.ui.selected, 1);
        a
    }

    #[test]
    fn recovery_is_explicit_one_shot_and_never_restarts_recording() {
        let dir = Temp::new();
        let mut a = offered(&dir);
        assert!(!a.ui.can_activate(Action::View));
        assert!(!a.ui.can_activate(Action::OnReturn));
        assert!(a.recovery_key(13) && a.worker.is_none());
        assert!(a.recovery_job(false).is_none());
        a.minimized = true;
        assert!(a.recovery_job(true).is_none());
        a.minimized = false;
        a.ui.selected = 0;
        assert!(a.recovery_job(true).is_none());
        a.ui.selected = 1;
        a.ui.devices[1].setup = Some(SetupStep::Trust);
        assert!(a.recovery_job(true).is_none());
        a.ui.devices[1].setup = None;
        let Some(Job::Watch(id, prefs, None, None)) = a.recovery_job(true) else {
            panic!("expected a user-approved recovery");
        };
        assert_eq!(id, "wanted");
        assert!(!prefs.auto && a.prefs.auto && !a.sync);
        assert!(
            a.recovery
                .restoring
                .as_ref()
                .is_some_and(|m| m.view_only && m.compact)
        );
        assert!(a.ui.recovery_offer.is_none() && a.recovery_job(true).is_none());
    }

    #[test]
    fn tab_focus_is_local_and_escape_dismisses_without_starting_a_worker() {
        let dir = Temp::new();
        let mut a = offered(&dir);
        for action in [Action::DismissRecovery, Action::Recover] {
            assert!(a.recovery_key(9));
            assert_eq!(a.ui.recovery_offer.as_ref().unwrap().focus, Some(action));
        }
        a.clear_recovery_focus();
        assert!(a.recovery_key(32) && a.worker.is_none());
        assert!(a.recovery_key(27));
        assert!(a.ui.recovery_offer.is_none() && a.recovery.pending.is_none());
        assert!(a.recovery.restoring.is_none() && a.worker.is_none());
        assert!(a.ui.can_activate(Action::View));
        assert!(!a.ui.can_activate(Action::Recover));
    }

    #[test]
    fn switching_phones_cancels_the_offer_and_invalidates_old_buttons() {
        let dir = Temp::new();
        let mut a = offered(&dir);
        a.activate(Action::Next);
        assert_eq!(a.ui.selected, 0);
        assert!(!a.ui.can_activate(Action::Recover));
        assert!(a.recovery.pending.is_none() && a.recovery_job(true).is_none());
    }

    #[test]
    fn report_excludes_untrusted_strings_and_identifiers_even_after_reloading() {
        let dir = Temp::new();
        let forged = json!({"active":null,"events":[
            ["2026-09-30 09:21:14","secret"],
            ["192.168.200.200\nID",RETRY],
            ["2026-09-30 09:21:14",WAITING]]});
        fs::write(dir.0.join(FILE), forged.to_string()).unwrap();
        let mut a = app();
        a.prefs.save_history = true;
        a.recovery = State::open(&dir.0, true).unwrap();
        assert_eq!(a.recovery.history.len(), 1);
        a.ui.detail = "private phone".into();
        a.ui.stats = "secret".into();
        a.ui.live_codec = Some("secret");
        a.ui.private = Some("192.168.200.200".parse().unwrap());
        a.recovery.active = Some(mark());
        a.log_connection(&Event::Error("secret".into()));
        a.log_connection(&Event::ConnectionFailed(Diagnostic::WifiTunnelTimeout));
        let text = a.report_text();
        assert!(text.contains(Diagnostic::WifiTunnelTimeout.title()));
        for forbidden in [
            "private phone",
            "192.168.200.200",
            "secret",
            "wanted",
            &connect17::digest("wanted"),
        ] {
            assert!(!text.contains(forbidden));
        }
        for _ in 0..LIMIT {
            a.log_connection(&Event::Restart);
        }
        assert_eq!(a.recovery.history.len(), LIMIT);
        assert_eq!(a.recovery.rows(8).lines().count(), 8);
        drop(a);
        assert!(
            !fs::read_to_string(dir.0.join(FILE))
                .unwrap()
                .contains("secret")
        );
        assert_eq!(State::open(&dir.0, true).unwrap().history.len(), LIMIT);
    }
}
