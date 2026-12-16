//! Opt-in launch and USB handoff. A phone must have reached the live
//! viewer before it can be remembered. Discovery never creates a target.
use super::*;
use devicesteer_core::Transport;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Default)]
pub(super) struct State {
    last: Option<String>,
    cold_list: bool,
    launching: bool,
}

fn digest(id: &str) -> String {
    format!("{:x}", Sha256::digest(id.as_bytes()))
}

impl State {
    pub(super) fn load(settings: &Value, enabled: bool) -> Self {
        let last = settings["last_viewed"]
            .as_str()
            .filter(|s| enabled && s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_owned);
        Self {
            last,
            ..Self::default()
        }
    }

    pub(super) fn store(&self, settings: &mut Value, enabled: bool) {
        if let Some(fields) = settings.as_object_mut() {
            if let Some(digest) = self.last.as_ref().filter(|_| enabled) {
                fields.insert("last_viewed".into(), Value::String(digest.clone()));
            } else {
                fields.remove("last_viewed");
            }
        }
    }
}

impl App {
    pub(super) fn remember_phone(&mut self) {
        // A manually entered address is never reused, nor replaced by a
        // different connection to the same device on the next launch.
        self.connect17.last = self
            .ui
            .device()
            .filter(|d| self.ui.private.is_none() && !d.udid.is_empty())
            .map(|d| digest(&d.udid));
    }

    pub(super) fn prepare_connection(&mut self, job: &mut Job) {
        self.connect17.cold_list = self.generation == 0
            && matches!(job, Job::List)
            && self.prefs.launch
            && self.connect17.last.is_some();
        if let Job::Watch(_, options, address) = job {
            // These flags are scoped to the worker. Keep the user's manual
            // recording, transport and reconnect preferences intact.
            options.launch = self.connect17.launching;
            if options.launch {
                options.auto = false;
            }
            if address.is_some() {
                options.cable = false;
            } else if options.cable {
                options.wifi = false;
                options.failover = true;
            }
        }
    }

    fn launch_index(&mut self) -> Option<usize> {
        if !std::mem::take(&mut self.connect17.cold_list)
            || self.generation != 1
            || self.exiting
            || self.minimized
            || self.inactive
            || !self.prefs.launch
            || self.ui.mode != Mode::Idle
            || self.ui.private.is_some()
        {
            return None;
        }
        let last = self.connect17.last.as_ref()?;
        let selected = self
            .ui
            .devices
            .iter()
            .position(|d| !d.udid.is_empty() && digest(&d.udid) == *last)?;
        // Keep an offline or untrusted target highlighted for the explicit
        // Reconnect / setup action. Don't show a different phone by default.
        self.ui.selected = selected;
        self.apply_phone_profile();
        let d = &self.ui.devices[selected];
        (!d.transports.is_empty()
            && d.setup.is_none()
            && d.unsupported.is_none()
            && d.error.is_none())
        .then_some(selected)
    }

    pub(super) fn launch_previous(&mut self) -> bool {
        let Some(selected) = self.launch_index() else {
            return false;
        };
        let id = self.ui.devices[selected].udid.clone();
        self.connect17.launching = true;
        self.begin(Job::Watch(id, self.preferences(), None));
        self.connect17.launching = false;
        true
    }

    pub(super) fn check_cable(&self) -> bool {
        self.prefs.cable
            && self.ui.live()
            && self.ui.private.is_none()
            && self.ui.connected == Some(Transport::Wifi)
            && !self.exiting
            && !self.minimized
            && !self.ui.locked
            && !self.ui.paused
            && !self.ui.recording
            && !self.sync
            && !self.dim
    }

    pub(super) fn probe_cable(&self) {
        // A USB notification is a hint. Never turn a full command queue into
        // a failed viewer session or boost the adaptive frame rate for it.
        if let Some(worker) = &self.worker {
            let _ = worker
                .input
                .try_send((self.epoch, self.input_revision, Input::CheckCable));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use devicesteer_core::{DeviceInfo, SetupStep};
    use serde_json::json;

    fn device(id: &str) -> DeviceInfo {
        DeviceInfo {
            udid: id.into(),
            transports: vec![Transport::Wifi],
            name: Some("same name".into()),
            product_type: None,
            model_name: None,
            device_class: None,
            os_version: None,
            build_version: None,
            setup: None,
            unsupported: None,
            error: None,
        }
    }
    fn startup() -> App {
        let mut app = App::new(HWND_MESSAGE, Preferences::read(&Value::Null), 1.);
        app.prefs.launch = true;
        app.ui.devices = vec![device("other"), device("wanted")];
        app.ui.mode = Mode::Idle;
        app.connect17 = State::load(&json!({"last_viewed": digest("wanted")}), true);
        app.prepare_connection(&mut Job::List);
        app.generation = 1;
        app
    }

    #[test]
    fn startup_targets_only_the_previous_live_phone_once() {
        let mut app = startup();
        let mut saved = json!({});
        app.connect17.store(&mut saved, true);
        assert!(!saved.to_string().contains("wanted"));
        assert!(State::load(&saved, false).last.is_none());
        assert!(
            State::load(&json!({"last_viewed":"wanted"}), true)
                .last
                .is_none()
        );
        assert_eq!(app.launch_index(), Some(1));
        assert_eq!(app.launch_index(), None);
        app.prepare_connection(&mut Job::List);
        assert_eq!(app.launch_index(), None);
        app.ui.selected = 0;
        app.remember_phone();
        app.connect17.store(&mut saved, true);
        assert_eq!(saved["last_viewed"], digest("other"));
        app.ui.private = Some(std::net::Ipv4Addr::LOCALHOST);
        app.remember_phone();
        app.connect17.store(&mut saved, true);
        assert!(saved.get("last_viewed").is_none());
    }

    #[test]
    fn startup_skips_absent_untrusted_or_hidden_targets_without_deferral() {
        let mut app = startup();
        let original = device("wanted");
        for mut bad in [
            device("missing"),
            DeviceInfo {
                setup: Some(SetupStep::Trust),
                ..original.clone()
            },
            DeviceInfo {
                transports: vec![],
                ..original.clone()
            },
            DeviceInfo {
                error: Some("failed".into()),
                ..original.clone()
            },
            DeviceInfo {
                unsupported: Some("old".into()),
                ..original.clone()
            },
        ] {
            std::mem::swap(&mut bad, &mut app.ui.devices[1]);
            app.connect17.cold_list = true;
            assert_eq!(app.launch_index(), None);
        }
        assert_eq!(app.ui.selected, 1);
        app.ui.devices[1] = original;
        app.minimized = true;
        app.connect17.cold_list = true;
        assert_eq!(app.launch_index(), None);
        app.minimized = false;
        assert_eq!(app.launch_index(), None);
    }

    #[test]
    fn automatic_launch_does_not_record_or_change_saved_preferences() {
        let mut app = startup();
        app.prefs.auto = true;
        app.prefs.cable = true;
        app.prefs.failover = false;
        for launch in [true, false] {
            let mut job = Job::Watch("wanted".into(), app.preferences(), None);
            app.connect17.launching = launch;
            app.prepare_connection(&mut job);
            let Job::Watch(_, p, _) = job else {
                unreachable!()
            };
            assert_ne!(p.auto, launch);
            assert_eq!(p.launch, launch);
            assert!(!p.wifi && p.failover);
            assert!(app.prefs.auto && app.prefs.wifi && !app.prefs.failover);
        }
    }

    #[test]
    fn usb_notifications_are_scoped_to_idle_local_wifi_streams() {
        let mut app = startup();
        app.ui.mode = Mode::Live;
        app.ui.connected = Some(Transport::Wifi);
        assert!(!app.check_cable());
        app.prefs.cable = true;
        assert!(app.check_cable());
        let (worker, mut queue) = Worker::test_channel();
        app.worker = Some(worker);
        app.epoch = 2;
        app.input_revision = 7;
        app.probe_cable();
        assert!(matches!(queue.try_recv(), Ok((2, 7, Input::CheckCable))));
        app.ui.recording = true;
        assert!(!app.check_cable());
        app.ui.recording = false;
        app.sync = true;
        assert!(!app.check_cable());
        app.sync = false;
        app.ui.private = Some(std::net::Ipv4Addr::LOCALHOST);
        assert!(!app.check_cable());
        app.ui.private = None;
        app.ui.connected = Some(Transport::Usb);
        assert!(!app.check_cable());
    }
}
