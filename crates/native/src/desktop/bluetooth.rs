//! Windows A2DP receiver. An automatic attempt must match both ends of a
//! previously chosen, working route. Windows and iOS still own media routing.
use super::*;
use crate::preferences::Output;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use windows::{
    Devices::Enumeration::DeviceInformation,
    Foundation::TypedEventHandler,
    Media::Audio::{
        AudioPlaybackConnection as Connection, AudioPlaybackConnectionOpenResultStatus as Status,
        AudioPlaybackConnectionState,
    },
};

const CHOOSE: &str = "Choose your paired iPhone for Bluetooth audio.";
const RETRY: &str = "Retrying the saved Bluetooth device…";

pub(super) enum State {
    Off,
    Pending(Session),
    Active(Session, &'static str),
    Closed(&'static str),
}

impl State {
    pub(super) fn needs_setup(&self) -> bool {
        matches!(self, Self::Closed(CHOOSE))
    }
    pub(super) fn enabled(&self) -> bool {
        self.pending() || self.active()
    }
    pub(super) fn pending(&self) -> bool {
        matches!(self, Self::Pending(_))
    }
    pub(super) fn active(&self) -> bool {
        matches!(self, Self::Active(..))
    }
    pub(super) fn description(&self) -> &'static str {
        match self {
            Self::Off => CHOOSE,
            Self::Pending(session) => session.progress,
            Self::Active(_, text) | Self::Closed(text) => text,
        }
    }
}

// The worker alone owns WinRT objects, including during shutdown. Replacing
// this session invalidates all queued results and wakes its worker immediately.
pub(super) struct Session {
    phone: Option<Fingerprint>,
    progress: &'static str,
    results: mpsc::Receiver<Outcome>,
    cancel: mpsc::Sender<Signal>,
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.cancel.send(Signal::Cancel);
    }
}

type Fingerprint = [u8; 32];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Saved {
    target: Fingerprint,
    phone: Option<Fingerprint>,
}

fn phone_id(a: &App) -> Option<Fingerprint> {
    let id = &a.ui.device()?.udid;
    (!id.is_empty()).then(|| Sha256::digest(id.as_bytes()).into())
}

fn preference_path() -> PathBuf {
    settings_path().with_file_name("preferred-audio.sha256")
}

fn fingerprint(id: &HSTRING) -> Fingerprint {
    // Hash the exact Windows ID, never the editable or non-unique display name.
    let mut hash = Sha256::new();
    hash.update(b"DeviceSteer Bluetooth audio\0");
    for unit in id.iter() {
        hash.update(unit.to_le_bytes());
    }
    hash.finalize().into()
}

fn preferred(path: &Path) -> Option<Saved> {
    let mut file = fs::File::open(path).ok()?;
    let mut target = Fingerprint::default();
    // The old 32-byte value sorts the manual picker only. It was not bound
    // to a specific mirrored phone and never authorizes a connection.
    let mut phone = match file.metadata().ok()?.len() {
        32 => None,
        64 => Some(Fingerprint::default()),
        _ => return None,
    };
    file.read_exact(&mut target).ok()?;
    if let Some(id) = &mut phone {
        file.read_exact(id).ok()?;
    }
    Some(Saved { target, phone })
}

fn remember(path: &Path, target: Fingerprint, phone: Fingerprint) -> io::Result<()> {
    if preferred(path)
        == Some(Saved {
            target,
            phone: Some(phone),
        })
    {
        return Ok(());
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = file
        .write_all(&target)
        .and_then(|()| file.write_all(&phone));
    drop(file);
    let result = result.and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn saved_target(saved: Option<Saved>, phone: Option<Fingerprint>) -> Option<Fingerprint> {
    saved
        .filter(|s| phone.is_some() && s.phone == phone)
        .map(|s| s.target)
}

fn forget(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn show_preferred(phones: &mut [(HSTRING, String)], saved: Fingerprint, label: &str) {
    if let Some(index) = phones.iter().position(|(id, _)| fingerprint(id) == saved) {
        phones[..=index].rotate_right(1);
        // safe_label strips tabs so only this marker occupies the menu's right column.
        phones[0].1.push('\t');
        phones[0].1.push_str(label);
    }
}

fn safe_label(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect::<String>()
        .trim()
        .replace('&', "&&")
}

type Sources = Vec<(HSTRING, String)>;
type Attempt<T> = std::result::Result<T, Fault>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    Missing,
    Timeout,
    Denied,
    Unavailable,
    Open,
    Closed,
    Cancelled,
}
impl Fault {
    fn description(self) -> &'static str {
        match self {
            Self::Missing => "Saved phone missing. Check Bluetooth and retry.",
            Self::Timeout => "Bluetooth timed out. Move closer and retry.",
            Self::Denied => "Windows denied audio. Check Bluetooth settings.",
            Self::Unavailable => "Bluetooth unavailable. Check Windows settings.",
            Self::Open => "Could not connect. Check pairing and retry.",
            Self::Closed => "Bluetooth disconnected. Retry to reconnect.",
            Self::Cancelled => "Bluetooth cancelled.",
        }
    }
    fn with_error(self, e: windows::core::Error) -> Self {
        if e.code() == E_ACCESSDENIED {
            Self::Denied
        } else {
            self
        }
    }
}

enum Request {
    Pick,
    Connect(HSTRING),
    Restore(Fingerprint),
}
enum Outcome {
    Sources(Attempt<Sources>),
    Retrying,
    Connected(Option<Fingerprint>),
    Failed(Fault),
}
enum Signal {
    Complete,
    Changed,
    Cancel,
}

struct Link {
    connection: Connection,
    token: Option<i64>,
}
impl Drop for Link {
    fn drop(&mut self) {
        if let Some(token) = self.token {
            let _ = self.connection.RemoveStateChanged(token);
        }
        let _ = self.connection.Close();
    }
}

struct Receiver {
    hwnd: usize,
    results: mpsc::Sender<Outcome>,
    signal: mpsc::Sender<Signal>,
    wake: mpsc::Receiver<Signal>,
}

fn selected(phones: Sources, target: Fingerprint) -> Attempt<HSTRING> {
    phones
        .into_iter()
        .find(|(id, _)| fingerprint(id) == target)
        .map(|(id, _)| id)
        .ok_or(Fault::Missing)
}

fn status(value: Status) -> Attempt<()> {
    match value {
        Status::Success => Ok(()),
        Status::RequestTimedOut => Err(Fault::Timeout),
        Status::DeniedBySystem => Err(Fault::Denied),
        _ => Err(Fault::Open),
    }
}

fn retry_once<T>(
    mut attempt: impl FnMut() -> Attempt<T>,
    delay: impl FnOnce() -> Attempt<()>,
) -> Attempt<T> {
    match attempt() {
        Err(Fault::Missing | Fault::Timeout) => {
            delay()?;
            attempt()
        }
        result => result,
    }
}

impl Receiver {
    // Cancellation also interrupts the backoff between attempts. Ignore a
    // completion queued just after the previous operation timed out.
    fn delay(&self, duration: Duration) -> Attempt<()> {
        let deadline = Instant::now() + duration;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.wake.recv_timeout(remaining) {
                Ok(Signal::Complete | Signal::Changed) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(()),
                _ => return Err(Fault::Cancelled),
            }
        }
    }

    fn post(&self, result: Outcome) -> Attempt<()> {
        self.results.send(result).map_err(|_| Fault::Cancelled)?;
        unsafe {
            PostMessageW(Some(HWND(self.hwnd as _)), BT_READY, WPARAM(0), LPARAM(0))
                .map_err(|_| Fault::Cancelled)
        }
    }

    // Completion may race timeout or drop. Give every operation a separate
    // result channel so even a late callback cannot satisfy a newer wait.
    fn wait<T: Send + 'static>(
        &self,
        limit: Duration,
        start: impl FnOnce(Box<dyn FnOnce(Result<T>) + Send>) -> Result<()>,
        cancel: impl FnOnce() -> Result<()>,
        failure: Fault,
    ) -> Attempt<T> {
        let (send, receive) = mpsc::channel();
        let signal = self.signal.clone();
        let deadline = Instant::now() + limit;
        let result = start(Box::new(move |value| {
            if send.send(value).is_ok() {
                let _ = signal.send(Signal::Complete);
            }
        }));
        if let Err(error) = result {
            let _ = cancel();
            return Err(failure.with_error(error));
        }
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.wake.recv_timeout(remaining) {
                Ok(Signal::Complete) => {
                    if let Ok(value) = receive.try_recv() {
                        return value.map_err(|e| failure.with_error(e));
                    }
                }
                Ok(Signal::Changed) => {}
                reason => {
                    let _ = cancel();
                    return Err(if matches!(reason, Err(mpsc::RecvTimeoutError::Timeout)) {
                        Fault::Timeout
                    } else {
                        Fault::Cancelled
                    });
                }
            }
        }
    }

    fn sources(&self) -> Attempt<Sources> {
        self.delay(Duration::ZERO)?;
        let selector =
            Connection::GetDeviceSelector().map_err(|e| Fault::Unavailable.with_error(e))?;
        let op = DeviceInformation::FindAllAsyncAqsFilter(&selector)
            .map_err(|e| Fault::Unavailable.with_error(e))?;
        let list = self.wait(
            Duration::from_secs(4),
            |done| op.when(done),
            || op.Cancel(),
            Fault::Unavailable,
        )?;
        let mut phones = Vec::new();
        for n in 0..list
            .Size()
            .map_err(|e| Fault::Unavailable.with_error(e))?
            .min(64)
        {
            let Ok(item) = list.GetAt(n) else { continue };
            let (Ok(id), Ok(name)) = (item.Id(), item.Name()) else {
                continue;
            };
            let name = safe_label(&name.to_string_lossy());
            if !name.is_empty() && !id.is_empty() {
                phones.push((id, name));
            }
        }
        Ok(phones)
    }

    fn open(&self, id: &HSTRING) -> Attempt<Link> {
        self.delay(Duration::ZERO)?;
        let mut link = Link {
            connection: Connection::TryCreateFromId(id).map_err(|e| Fault::Open.with_error(e))?,
            token: None,
        };
        let start = link
            .connection
            .StartAsync()
            .map_err(|e| Fault::Open.with_error(e))?;
        self.wait(
            Duration::from_secs(4),
            |done| start.when(done),
            || start.Cancel(),
            Fault::Open,
        )?;
        self.delay(Duration::ZERO)?;
        let open = link
            .connection
            .OpenAsync()
            .map_err(|e| Fault::Open.with_error(e))?;
        let answer = self.wait(
            Duration::from_secs(8),
            |done| open.when(done),
            || open.Cancel(),
            Fault::Open,
        )?;
        status(answer.Status().map_err(|e| Fault::Open.with_error(e))?)?;
        let signal = self.signal.clone();
        let handler = TypedEventHandler::new(move |_, _| {
            let _ = signal.send(Signal::Changed);
            Ok(())
        });
        link.token = Some(
            link.connection
                .StateChanged(&handler)
                .map_err(|e| Fault::Open.with_error(e))?,
        );
        // Subscribe first to close the race with a remote route change.
        if link.connection.State().ok() != Some(AudioPlaybackConnectionState::Opened) {
            return Err(Fault::Closed);
        }
        Ok(link)
    }

    fn restore(&self, target: Fingerprint) -> Attempt<Link> {
        retry_once(
            || self.open(&selected(self.sources()?, target)?),
            || {
                self.post(Outcome::Retrying)?;
                self.delay(Duration::from_secs(1))
            },
        )
    }

    fn run(&self, request: Request) -> Attempt<()> {
        let (link, remember) = match request {
            Request::Pick => return self.post(Outcome::Sources(self.sources())),
            Request::Connect(id) => (self.open(&id)?, Some(fingerprint(&id))),
            Request::Restore(target) => (self.restore(target)?, None),
        };
        self.post(Outcome::Connected(remember))?;
        // No polling on the UI thread. Normally StateChanged wakes this
        // worker. A slow fallback covers a lost driver notification.
        loop {
            match self.wake.recv_timeout(Duration::from_secs(30)) {
                Ok(Signal::Cancel) | Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                _ if link.connection.State().ok() != Some(AudioPlaybackConnectionState::Opened) => {
                    return Err(Fault::Closed);
                }
                _ => {}
            }
        }
    }
}

fn start(a: &mut App, request: Request) {
    let progress = match request {
        Request::Pick => "Looking for paired Bluetooth devices…",
        Request::Connect(_) => "Connecting to the selected Bluetooth device…",
        Request::Restore(_) => "Connecting to the saved Bluetooth device…",
    };
    let (tx, results) = mpsc::channel();
    let (cancel, wake) = mpsc::channel();
    let receiver = Receiver {
        hwnd: a.hwnd.0 as usize,
        results: tx,
        signal: cancel.clone(),
        wake,
    };
    let worker = std::thread::Builder::new()
        .name("Bluetooth audio".into())
        .spawn(move || unsafe {
            let initialized = RoInitialize(RO_INIT_MULTITHREADED).is_ok();
            let result = if initialized {
                receiver.run(request)
            } else if matches!(request, Request::Pick) {
                // Keep the Windows Settings and Forget commands accessible.
                receiver.post(Outcome::Sources(Err(Fault::Unavailable)))
            } else {
                Err(Fault::Unavailable)
            };
            if let Err(reason) = result
                && reason != Fault::Cancelled
            {
                let _ = receiver.post(Outcome::Failed(reason));
            }
            if initialized {
                RoUninitialize();
            }
        });
    a.bt = if worker.is_ok() {
        State::Pending(Session {
            phone: phone_id(a),
            progress,
            results,
            cancel,
        })
    } else {
        State::Closed(Fault::Unavailable.description())
    };
    panel::refresh();
}

fn accessible(a: &App) -> bool {
    a.ui.live() && !a.ui.locked && !a.ui.paused && !a.exiting
}

pub(super) fn reconnect(a: &mut App) {
    if !accessible(a) || a.prefs.output() != Output::Laptop || a.bt.enabled() {
        return;
    }
    if let Some(id) = saved_target(preferred(&preference_path()), phone_id(a)) {
        start(a, Request::Restore(id));
    } else {
        a.bt = State::Closed(CHOOSE);
        panel::refresh();
    }
}

pub(super) fn disconnect(a: &mut App) {
    a.bt = State::Off;
    panel::refresh();
}

pub(super) fn toggle(a: &mut App) {
    if a.bt.enabled() {
        disconnect(a);
    } else if accessible(a) {
        start(a, Request::Pick);
    }
}

const SETTINGS: usize = 1;
const FORGET: usize = 2;
const FIRST_DEVICE: usize = 3;

fn pick(hwnd: HWND, lang: &Catalog, phones: &[(HSTRING, String)], saved: bool) -> Result<usize> {
    unsafe {
        let mut pos = POINT::default();
        GetCursorPos(&mut pos)?;
        let menu = CreatePopupMenu()?;
        let result = (|| {
            AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED,
                0,
                &HSTRING::from(lang.t(if phones.is_empty() {
                    "p6.btFail"
                } else {
                    "p6.choose"
                })),
            )?;
            for (index, (_, name)) in phones.iter().enumerate() {
                AppendMenuW(menu, MF_STRING, index + FIRST_DEVICE, &HSTRING::from(name))?;
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
            if saved {
                AppendMenuW(
                    menu,
                    MF_STRING,
                    FORGET,
                    &HSTRING::from(lang.t("p10.btForget")),
                )?;
            }
            AppendMenuW(menu, MF_STRING, SETTINGS, &HSTRING::from(lang.t("p6.pair")))?;
            AppendMenuW(
                menu,
                MF_STRING,
                phones.len() + FIRST_DEVICE,
                &HSTRING::from(lang.t("common.cancel")),
            )?;
            Ok(TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY,
                pos.x,
                pos.y,
                None,
                hwnd,
                None,
            )
            .0 as usize)
        })();
        let _ = DestroyMenu(menu);
        result
    }
}

pub(super) fn ready(hwnd: HWND) {
    let Some((mut phones, lang, key, phone, owner)) = APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            unsafe {
                let _ = PostMessageW(Some(hwnd), BT_READY, WPARAM(0), LPARAM(0));
            }
            return None;
        };
        let a = guard.as_mut()?;
        let session = match &a.bt {
            State::Pending(session) | State::Active(session, _) => session,
            _ => return None,
        };
        // A close notification may already have overtaken a successful
        // open. Do not switch off working audio for a stale connection.
        let result = session.results.try_iter().last()?;
        let phone = session.phone;
        if !a.ui.live() || a.exiting || phone_id(a) != phone || (a.bt.pending() && !accessible(a)) {
            disconnect(a);
            return None;
        }
        match result {
            Outcome::Sources(result) => {
                a.bt = match &result {
                    Err(reason) => State::Closed(reason.description()),
                    Ok(phones) if phones.is_empty() => {
                        State::Closed("No Bluetooth phones. Pair one in Windows.")
                    }
                    _ => State::Off,
                };
                panel::refresh();
                let phones = result.unwrap_or_default();
                let owner = unsafe { GetForegroundWindow() };
                // The modeless settings window is owned by the viewer.
                if owner != hwnd && unsafe { GetAncestor(owner, GA_ROOTOWNER) } != hwnd {
                    return None;
                }
                return Some((
                    phones,
                    a.lang.clone(),
                    (a.generation, a.epoch),
                    phone,
                    owner,
                ));
            }
            Outcome::Retrying => {
                if let State::Pending(session) = &mut a.bt {
                    session.progress = RETRY;
                }
            }
            Outcome::Connected(target) => {
                let State::Pending(session) = std::mem::replace(&mut a.bt, State::Off) else {
                    return None;
                };
                // Commit the switch only on success. Setup, cancellation or
                // failure must leave an existing audio copy unchanged.
                a.send(Input::Audio(false));
                if !a.ui.live() {
                    return None;
                }
                a.prefs.set_output(Output::Laptop);
                a.save();
                let persisted = match target {
                    Some(hash) => {
                        phone.is_some_and(|id| remember(&preference_path(), hash, id).is_ok())
                    }
                    None => true,
                };
                let detail = if persisted {
                    "Connected. Check the output in Control Center."
                } else {
                    "Connected. Could not save this Bluetooth choice."
                };
                a.bt = State::Active(session, detail);
                a.note(
                    if persisted {
                        a.lang.t("p6.btReady")
                    } else {
                        detail
                    }
                    .into(),
                );
            }
            Outcome::Failed(reason) => {
                a.bt = State::Closed(reason.description());
                a.note(reason.description().into());
            }
        }
        panel::refresh();
        None
    }) else {
        return;
    };
    // TrackPopupMenu pumps messages. Never hold App's borrow across it.
    let path = preference_path();
    let saved = preferred(&path);
    if let Some(value) = saved.filter(|s| s.phone.is_none() || s.phone == phone) {
        show_preferred(&mut phones, value.target, lang.t("p10.btPreferred"));
    }
    let choice = pick(owner, &lang, &phones, saved.is_some()).unwrap_or(0);
    if choice == SETTINGS {
        sharing::shell(hwnd, w!("ms-settings:bluetooth"));
        return;
    }
    APP.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut()
            && let Some(a) = guard.as_mut()
            && accessible(a)
            && key == (a.generation, a.epoch)
            && phone == phone_id(a)
            && !a.bt.enabled()
        {
            if choice == FORGET && saved.is_some() {
                let message = if forget(&path).is_ok() {
                    a.bt = State::Off;
                    "p10.btForgotten"
                } else {
                    "p4.failed"
                };
                a.note(a.lang.t(message).into());
                panel::refresh();
            } else if let Some((id, _)) =
                choice.checked_sub(FIRST_DEVICE).and_then(|i| phones.get(i))
            {
                start(a, Request::Connect(id.clone()));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn device_names_do_not_create_menu_accelerators_or_shortcuts() {
        assert_eq!(safe_label("  A & B\t\n"), "A && B");
        assert_eq!(safe_label(&"Z".repeat(500)).len(), 64);
    }

    #[test]
    fn preference_follows_the_exact_id_even_for_duplicate_names() {
        let mut phones = [
            (HSTRING::from("test-one"), String::from("iPhone")),
            (HSTRING::from("test-two"), String::from("iPhone")),
            (HSTRING::from("test-three"), String::from("iPhone")),
        ];
        let saved = fingerprint(&phones[2].0);
        show_preferred(
            &mut phones,
            fingerprint(&HSTRING::from("missing")),
            "Preferred",
        );
        assert!(phones.iter().all(|(_, name)| name == "iPhone"));
        show_preferred(&mut phones, saved, "Preferred");
        assert_eq!(phones[0].0, HSTRING::from("test-three"));
        assert_eq!(phones[0].1, "iPhone\tPreferred");
        assert_eq!(phones[1].0, HSTRING::from("test-one"));
        assert_eq!(phones[2].0, HSTRING::from("test-two"));
        assert_eq!(selected(phones[1..].to_vec(), saved), Err(Fault::Missing));
        assert_eq!(selected(phones.to_vec(), saved).unwrap(), phones[0].0);
    }

    #[test]
    fn automatic_connections_need_both_fingerprints_and_can_be_forgotten() {
        let dir = std::env::temp_dir().join(format!(
            "DeviceSteer-audio-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("fake.sha256");
        assert_eq!(preferred(&path), None);
        for n in [0, 31, 33, 63, 65, 512] {
            fs::write(&path, vec![9u8; n]).unwrap();
            assert_eq!(preferred(&path), None);
        }
        fs::write(&path, [5; 32]).unwrap();
        assert_eq!(preferred(&path).unwrap().target, [5; 32]);
        assert_eq!(saved_target(preferred(&path), None), None);
        assert_eq!(saved_target(preferred(&path), Some([7; 32])), None);
        for id in ["test-one", "test-two", "test-two"] {
            let hash = fingerprint(&HSTRING::from(id));
            remember(&path, hash, [7; 32]).unwrap();
            assert_eq!(fs::read(&path).unwrap(), [hash, [7; 32]].concat());
            assert_eq!(saved_target(preferred(&path), Some([7; 32])), Some(hash));
            assert_eq!(saved_target(preferred(&path), Some([6; 32])), None);
            assert_eq!(saved_target(preferred(&path), None), None);
        }
        forget(&path).unwrap();
        assert_eq!(preferred(&path), None);
        forget(&path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn only_transient_failures_get_one_retry() {
        assert_eq!(status(Status::Success), Ok(()));
        assert_eq!(status(Status::RequestTimedOut), Err(Fault::Timeout));
        assert_eq!(status(Status::DeniedBySystem), Err(Fault::Denied));
        assert_eq!(status(Status::UnknownFailure), Err(Fault::Open));
        for (error, expected) in [
            (Fault::Timeout, 2),
            (Fault::Missing, 2),
            (Fault::Denied, 1),
            (Fault::Cancelled, 1),
            (Fault::Closed, 1),
            (Fault::Open, 1),
        ] {
            let mut count = 0;
            let result: Attempt<()> = retry_once(
                || {
                    count += 1;
                    Err(error)
                },
                || Ok(()),
            );
            assert_eq!(count, expected);
            assert_eq!(result, Err(error));
        }
        let mut outcomes = [Err(Fault::Missing), Ok(42)].into_iter();
        assert_eq!(retry_once(|| outcomes.next().unwrap(), || Ok(())), Ok(42));
    }

    fn session() -> (Receiver, Session) {
        let (tx, results) = mpsc::channel();
        let (signal, wake) = mpsc::channel();
        let session = Session {
            phone: None,
            progress: RETRY,
            results,
            cancel: signal.clone(),
        };
        (
            Receiver {
                hwnd: 0,
                results: tx,
                signal,
                wake,
            },
            session,
        )
    }

    #[test]
    fn expired_work_cannot_supply_the_next_result() {
        let (worker, _session) = session();
        let mut late = None;
        let mut cancelled = false;
        let timed = worker.wait::<i32>(
            Duration::ZERO,
            |done| {
                late = Some(done);
                Ok(())
            },
            || {
                cancelled = true;
                Ok(())
            },
            Fault::Open,
        );
        assert_eq!(timed, Err(Fault::Timeout));
        assert!(cancelled);
        let next = worker.wait(
            Duration::from_secs(1),
            |done| {
                late.take().unwrap()(Ok(41));
                done(Ok(42));
                Ok(())
            },
            || panic!("completed operation shouldn't be cancelled"),
            Fault::Open,
        );
        assert_eq!(next, Ok(42));
    }

    #[test]
    fn replacing_a_session_cancels_in_flight_and_sleeping_workers() {
        let (worker, pending) = session();
        let mut state = State::Pending(pending);
        assert!(state.enabled() && state.pending() && !state.active());
        let result = worker.wait::<()>(
            Duration::from_secs(1),
            |_| {
                state = State::Off;
                Ok(())
            },
            || Ok(()),
            Fault::Open,
        );
        assert_eq!(result, Err(Fault::Cancelled));
        assert!(!state.enabled());

        let (worker, live) = session();
        let state = State::Active(live, "Ready");
        assert!(state.enabled() && !state.pending() && state.active());
        drop(state);
        assert_eq!(worker.delay(Duration::from_secs(1)), Err(Fault::Cancelled));
        assert!(worker.results.send(Outcome::Connected(None)).is_err());
    }
}
