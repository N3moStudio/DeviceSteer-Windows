//! Forget only user-selected DeviceSteer Wi-Fi credentials. A native
//! confirmation can pump messages, so recheck the session and the store.
use super::*;
use devicesteer_core::setup::WifiRemoval;

pub(super) struct Request {
    session: (usize, usize, Mode),
    selected: Option<String>,
    name: String,
}

impl Request {
    pub(super) fn new(a: &App, all: bool) -> Option<Self> {
        if a.exiting || !a.ui.idle() || a.worker.is_some() {
            return None;
        }
        let (selected, name) = if all {
            (None, String::new())
        } else {
            let phone = a.ui.device().filter(|_| a.ui.paired())?;
            let label = phone
                .name
                .as_deref()
                .or(phone.model_name.as_deref())
                .unwrap_or("this iPhone");
            let label = label
                .chars()
                .filter(|c| {
                    !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
                .take(64)
                .collect();
            (Some(phone.udid.clone()), label)
        };
        Some(Self {
            session: a.session_key(),
            selected,
            name,
        })
    }

    fn current(&self, a: &App) -> bool {
        a.session_key() == self.session
            && !a.exiting
            && a.ui.idle()
            && a.worker.is_none()
            && self
                .selected
                .as_ref()
                .is_none_or(|id| a.ui.paired() && a.ui.device().is_some_and(|d| &d.udid == id))
    }

    pub(super) fn confirm(self, owner: HWND) {
        let target = self.selected.as_deref();
        let plan = match target {
            Some(id) => WifiRemoval::one(id),
            None => WifiRemoval::all(),
        };
        let title = w!("DeviceSteer · Wi-Fi pairings");
        let plan = match plan {
            Ok(p) => p,
            Err(_) => {
                unsafe {
                    MessageBoxW(
                        Some(owner),
                        w!(
                            "Could not read the pairing folder safely. Check your Windows account and folder access. No records were removed."
                        ),
                        title,
                        MB_OK | MB_ICONWARNING,
                    );
                }
                return;
            }
        };
        let count = plan.count();
        if count > 0 {
            let action = if target.is_some() {
                format!("Forget the saved Wi-Fi pairing for “{}”?", self.name)
            } else {
                format!(
                    "Reset all DeviceSteer Wi-Fi pairings on this PC?\n\nThis will remove {count} saved record(s), including any unreadable ones."
                )
            };
            let question = format!(
                "{action}\n\nYou will need a new code to pair again. This removes local Wi-Fi records only. The iPhone, USB trust, Bluetooth and your settings stay unchanged."
            );
            let approved = unsafe {
                MessageBoxW(
                    Some(owner),
                    &HSTRING::from(question),
                    title,
                    MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
                ) == IDYES
            };
            if !approved {
                return;
            }
        }
        let outcome = APP.with(|slot| {
            let mut app = slot.try_borrow_mut().ok()?;
            let a = app.as_mut()?;
            if !self.current(a) || !unsafe { IsWindow(Some(owner)).as_bool() } {
                return None;
            }
            a.cancel_startup();
            a.wake_watch.take();
            let result = plan.remove();
            if result.is_ok() {
                if let Some(id) = target {
                    a.connect17.forget_wifi(id);
                } else {
                    for id in &a.ui.wifi_saved {
                        a.connect17.forget_wifi(id);
                    }
                }
                a.save();
            }
            // Drop the old list immediately. Even on a partial error a new
            // scan must determine which phones can still reconnect.
            a.ui.devices.clear();
            a.ui.wifi_saved.clear();
            a.ui.wifi_unreadable = false;
            a.ui.selected = 0;
            a.ui.private = None;
            a.begin(Job::List);
            Some(result)
        });
        let msg = match outcome {
            Some(Ok(0)) => "No matching Wi-Fi pairing was found. Refreshing devices.",
            Some(Ok(_)) => return,
            Some(Err(_)) => {
                "Pairings changed or some files could not be removed. Check the refreshed list and try again."
            }
            None => "The viewer changed while this dialog was open. No pairing was removed.",
        };
        unsafe {
            MessageBoxW(
                Some(owner),
                &HSTRING::from(msg),
                title,
                MB_OK | MB_ICONINFORMATION,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_queued_reset_cannot_clear_a_new_session() {
        let mut a = App::new(
            HWND::default(),
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        a.ui.mode = Mode::Idle;
        assert!(Request::new(&a, false).is_none());
        let req = Request::new(&a, true).unwrap();
        assert!(req.current(&a));
        a.generation += 1;
        assert!(!req.current(&a));
        a.ui.mode = Mode::Live;
        assert!(Request::new(&a, true).is_none());
    }
    #[test]
    fn forgetting_one_phone_leaves_another_startup_target_intact() {
        let mut saved = serde_json::json!({"last_viewed":connect17::digest("one")});
        let mut state = connect17::State::load(&saved, true);
        state.forget_wifi("two");
        state.store(&mut saved, true);
        assert!(saved.get("last_viewed").is_some());
        state.forget_wifi("one");
        state.store(&mut saved, true);
        assert!(saved.get("last_viewed").is_none());
    }
}
