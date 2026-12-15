//! Optional Windows A2DP receiver. Only enumerate after a user action. Device
//! names and IDs live for one popup. Windows and iOS own media route changes.
use super::*;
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
    Connected(Link),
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

fn sources() -> Result<Outcome> {
    let selector = Connection::GetDeviceSelector()?;
    let list = DeviceInformation::FindAllAsyncAqsFilter(&selector)?.join()?;
    let mut phones = Vec::new();
    for n in 0..list.Size()?.min(64) {
        let item = list.GetAt(n)?;
        let name = safe_label(&item.Name()?.to_string_lossy());
        if !name.is_empty() {
            phones.push((item.Id()?, name));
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
    Ok(Outcome::Connected(link))
}

// No posted pointers. Replacing the receiver on stop or restart makes a late
// result close itself. Never wait on a Bluetooth device on the window thread.
fn start(a: &mut App, id: Option<HSTRING>) {
    let (tx, rx) = mpsc::channel();
    let hwnd = a.hwnd.0 as usize;
    let worker = std::thread::Builder::new().spawn(move || unsafe {
        let initialized = RoInitialize(RO_INIT_MULTITHREADED).is_ok();
        let out = if initialized {
            id.map_or_else(sources, connect).unwrap_or(Outcome::Failed)
        } else {
            Outcome::Failed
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

fn pick(hwnd: HWND, lang: &Catalog, phones: &[(HSTRING, String)]) -> Result<usize> {
    unsafe {
        let mut pos = POINT::default();
        GetCursorPos(&mut pos)?;
        let menu = CreatePopupMenu()?;
        let result = (|| {
            AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED,
                0,
                &HSTRING::from(lang.t("p6.choose")),
            )?;
            for (index, (_, name)) in phones.iter().enumerate() {
                AppendMenuW(menu, MF_STRING, index + 2, &HSTRING::from(name))?;
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
            AppendMenuW(menu, MF_STRING, 1, &HSTRING::from(lang.t("p6.pair")))?;
            AppendMenuW(
                menu,
                MF_STRING,
                phones.len() + 2,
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
    let Some((phones, lang, key)) = APP.with(|cell| {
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
            Outcome::Connected(link) => {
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
                a.note(a.lang.t("p6.btReady").into());
            }
            Outcome::Failed => a.note(a.lang.t("p6.btFail").into()),
        }
        None
    }) else {
        return;
    };
    // TrackPopupMenu pumps messages. Never hold App's borrow across it.
    let choice = pick(hwnd, &lang, &phones).unwrap_or(0);
    if choice == 1 {
        sharing::shell(hwnd, w!("ms-settings:bluetooth"));
    } else if let Some((id, _)) = choice.checked_sub(2).and_then(|i| phones.get(i)) {
        APP.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut()
                && let Some(a) = guard.as_mut()
                && a.ui.live()
                && !a.ui.locked
                && !a.ui.paused
                && key == (a.generation, a.epoch)
                && matches!(a.bt, State::Off)
            {
                start(a, Some(id.clone()));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn device_names_do_not_create_menu_accelerators_or_shortcuts() {
        assert_eq!(safe_label("  A & B\t\n"), "A && B");
        assert_eq!(safe_label(&"Z".repeat(500)).len(), 64);
    }
}
