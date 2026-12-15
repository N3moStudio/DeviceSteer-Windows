//! Optional Windows A2DP receiver. Only enumerate after a user action. Device
//! names and IDs stay in memory. Only a successful selection's fingerprint
//! persists, for ordering the next picker. Windows and iOS own media routing.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use windows::{
    Devices::Enumeration::DeviceInformation,
    Media::Audio::{
        AudioPlaybackConnection as Connection, AudioPlaybackConnectionOpenResultStatus as Status,
        AudioPlaybackConnectionState,
    },
};

pub(super) struct Link(Connection);
impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}

pub(super) enum State {
    Off,
    Pending(mpsc::Receiver<Outcome>),
    Active(Link),
}
pub(super) enum Outcome {
    Sources(Vec<(HSTRING, String)>),
    Connected(Link, Fingerprint),
    Failed,
}
impl State {
    pub(super) fn enabled(&self) -> bool {
        match self {
            Self::Off => false,
            Self::Pending(_) => true,
            Self::Active(link) => link
                .0
                .State()
                .is_ok_and(|s| s == AudioPlaybackConnectionState::Opened),
        }
    }
    pub(super) fn pending(&self) -> bool {
        matches!(self, Self::Pending(_))
    }
}

type Fingerprint = [u8; 32];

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

fn preferred(path: &Path) -> Option<Fingerprint> {
    let mut file = fs::File::open(path).ok()?;
    let mut value = Fingerprint::default();
    if file.metadata().ok()?.len() != value.len() as u64 {
        return None;
    }
    file.read_exact(&mut value).ok()?;
    Some(value)
}

fn remember(path: &Path, value: &Fingerprint) -> io::Result<()> {
    if preferred(path).as_ref() == Some(value) {
        return Ok(());
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = file.write_all(value);
    drop(file);
    let result = result.and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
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

fn sources() -> Result<Outcome> {
    let selector = Connection::GetDeviceSelector()?;
    let list = DeviceInformation::FindAllAsyncAqsFilter(&selector)?.join()?;
    let mut phones = Vec::new();
    for n in 0..list.Size()?.min(64) {
        let item = list.GetAt(n)?;
        let name = safe_label(&item.Name()?.to_string_lossy());
        let id = item.Id()?;
        if !name.is_empty() && !id.is_empty() {
            phones.push((id, name));
        }
    }
    Ok(Outcome::Sources(phones))
}

fn safe_label(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect::<String>()
        .trim()
        .replace('&', "&&")
}
fn connect(id: HSTRING) -> Result<Outcome> {
    let link = Link(Connection::TryCreateFromId(&id)?);
    link.0.StartAsync()?.join()?;
    if link.0.OpenAsync()?.join()?.Status()? != Status::Success {
        return Ok(Outcome::Failed);
    }
    Ok(Outcome::Connected(link, fingerprint(&id)))
}

// No posted pointers. Replacing the receiver on stop or restart makes a late
// result close itself. Never wait on a Bluetooth device on the window thread.
fn start(a: &mut App, id: Option<HSTRING>) {
    let (tx, rx) = mpsc::channel();
    let hwnd = a.hwnd.0 as usize;
    let worker = std::thread::Builder::new().spawn(move || unsafe {
        let initialized = RoInitialize(RO_INIT_MULTITHREADED).is_ok();
        let out = match id {
            Some(id) if initialized => connect(id).unwrap_or(Outcome::Failed),
            Some(_) => Outcome::Failed,
            // The user can still forget the preference when Bluetooth is off.
            None if initialized => sources().unwrap_or_else(|_| Outcome::Sources(Vec::new())),
            None => Outcome::Sources(Vec::new()),
        };
        if tx.send(out).is_ok() {
            let _ = PostMessageW(Some(HWND(hwnd as _)), BT_READY, WPARAM(0), LPARAM(0));
        }
        if initialized {
            RoUninitialize();
        }
    });
    if worker.is_ok() {
        a.bt = State::Pending(rx);
    } else {
        a.note(a.lang.t("p6.btFail").into());
    }
}

pub(super) fn toggle(a: &mut App) {
    let was_on = a.bt.enabled();
    a.bt = State::Off;
    if !was_on {
        start(a, None);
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
    let Some((mut phones, lang, key)) = APP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            unsafe {
                let _ = PostMessageW(Some(hwnd), BT_READY, WPARAM(0), LPARAM(0));
            }
            return None;
        };
        let a = guard.as_mut()?;
        let State::Pending(rx) = &a.bt else {
            return None;
        };
        let result = rx.try_recv().ok()?;
        a.bt = State::Off;
        if !a.ui.live() {
            return None;
        }
        match result {
            Outcome::Sources(phones) => {
                if unsafe { GetForegroundWindow() } != hwnd || a.ui.locked || a.ui.paused {
                    return None;
                }
                return Some((phones, a.lang.clone(), (a.generation, a.epoch)));
            }
            Outcome::Connected(link, id_hash) => {
                // Preserve the user's working audio and saved preference if
                // opening Bluetooth fails. Commit the switch only on success.
                if a.ui.locked || a.ui.paused {
                    return None;
                }
                a.send(Input::Audio(false));
                if !a.ui.live() {
                    return None;
                }
                a.prefs.audio = false;
                a.save();
                a.bt = State::Active(link);
                // Local preference persistence is optional. A read-only profile
                // must still be able to use the working audio connection.
                let _ = remember(&preference_path(), &id_hash);
                a.note(a.lang.t("p6.btReady").into());
            }
            Outcome::Failed => a.note(a.lang.t("p6.btFail").into()),
        }
        None
    }) else {
        return;
    };
    // TrackPopupMenu pumps messages. Never hold App's borrow across it.
    let path = preference_path();
    let saved = preferred(&path);
    if let Some(value) = saved {
        show_preferred(&mut phones, value, lang.t("p10.btPreferred"));
    }
    let choice = pick(hwnd, &lang, &phones, saved.is_some()).unwrap_or(0);
    if choice == SETTINGS {
        sharing::shell(hwnd, w!("ms-settings:bluetooth"));
        return;
    }
    APP.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut()
            && let Some(a) = guard.as_mut()
            && a.ui.live()
            && !a.ui.locked
            && !a.ui.paused
            && key == (a.generation, a.epoch)
            && matches!(a.bt, State::Off)
        {
            if choice == FORGET && saved.is_some() {
                let message = if forget(&path).is_ok() {
                    "p10.btForgotten"
                } else {
                    "p4.failed"
                };
                a.note(a.lang.t(message).into());
            } else if let Some((id, _)) =
                choice.checked_sub(FIRST_DEVICE).and_then(|i| phones.get(i))
            {
                start(a, Some(id.clone()));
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
    }

    #[test]
    fn only_a_full_fingerprint_is_saved_and_it_can_be_forgotten() {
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
        for n in [0, 31, 33, 512] {
            fs::write(&path, vec![9u8; n]).unwrap();
            assert_eq!(preferred(&path), None);
        }
        for id in ["test-one", "test-two", "test-two"] {
            let hash = fingerprint(&HSTRING::from(id));
            remember(&path, &hash).unwrap();
            assert_eq!(fs::read(&path).unwrap(), hash);
            assert_eq!(preferred(&path), Some(hash));
        }
        forget(&path).unwrap();
        assert_eq!(preferred(&path), None);
        forget(&path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
