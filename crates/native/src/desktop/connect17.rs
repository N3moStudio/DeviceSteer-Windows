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
    auto_handshake: bool,
    wait: Option<Instant>,
    // Do not confuse an explicit refresh with an in-progress startup check.
    retries: u8,
}

pub(super) const STARTUP_TIMER: usize = 1811;
const WINDOW: Duration = Duration::from_secs(10);

pub(super) fn digest(id: &str) -> String {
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

    pub(super) fn forget_wifi(&mut self, id: &str) {
        if self.last.as_deref() == Some(digest(id).as_str()) {
            self.last = None;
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
        self.connect17.auto_handshake = false;
        self.mark_session();
    }

    pub(super) fn prepare_connection(&mut self, job: &mut Job) {
        self.connect17.cold_list = self.generation == 0
            && matches!(job, Job::List)
            && self.prefs.launch
            && self.connect17.last.is_some();
        if let Job::Watch(_, options, address, _) = job {
            // These flags are scoped to the worker. Keep the user's manual
            // recording, transport and reconnect preferences intact.
            options.launch = self.connect17.launching;
            self.connect17.auto_handshake = options.launch;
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

    // The cold-start decision is one-shot, even if Windows queues a second
    // list completion or a DNS-SD answer arrives after a manual selection.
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
        self.ui.selected = selected;
        self.apply_phone_profile();
        self.ready_index()
    }

    fn ready_index(&self) -> Option<usize> {
        let index = self.previous_index()?;
        let d = &self.ui.devices[index];
        (!d.transports.is_empty()
            && d.setup.is_none()
            && d.unsupported.is_none()
            && d.error.is_none())
        .then_some(index)
    }

    fn previous_index(&self) -> Option<usize> {
        let last = self.connect17.last.as_ref()?;
        self.ui
            .devices
            .iter()
            .position(|d| !d.udid.is_empty() && digest(&d.udid) == *last)
    }

    fn may_wait(&self) -> bool {
        self.previous_index().is_none_or(|i| {
            let d = &self.ui.devices[i];
            d.transports.is_empty()
                && d.setup.is_none()
                && d.unsupported.is_none()
                && d.error.is_none()
        })
    }

    fn foreground(&self) -> bool {
        self.prefs.launch
            && !self.exiting
            && !self.inactive
            && !self.minimized
            && self.ui.private.is_none()
            && unsafe { GetForegroundWindow() == self.hwnd }
    }

    fn start_selected(
        &mut self,
        selected: usize,
        answer: Option<Box<devicesteer_core::WifiAnswer>>,
    ) {
        self.cancel_startup();
        self.ui.selected = selected;
        self.apply_phone_profile();
        let id = self.ui.devices[selected].udid.clone();
        self.connect17.launching = true;
        self.begin(Job::Watch(id, self.preferences(), None, answer));
        self.connect17.launching = false;
    }

    // The longer watch is scoped to a requested view, not every saved
    // device. An automatic attempt gets one try and can never re-arm itself.
    pub(super) fn after_offline(&self) -> Option<String> {
        use devicesteer_core::ConnectionDiagnostic as D;
        if !self.connect17.auto_handshake
            && !self.exiting
            && self.error.is_none()
            && matches!(self.ui.mode, Mode::Starting | Mode::Live)
            && matches!(
                self.ui.last_failure,
                Some(D::WifiUnanswered | D::WifiDiscoveryFailed)
            )
            && self.ui.can_wait()
        {
            return self.ui.device().map(|d| d.udid.clone());
        }
        None
    }

    fn return_ready(&self, id: &str, foreground: bool) -> bool {
        foreground
            && !self.exiting
            && !self.inactive
            && !self.minimized
            && self.worker.is_none()
            && self.ui.mode == Mode::Idle
            && self.ui.waiting_for_return()
            && self.ui.return_to.as_deref() == Some(id)
    }

    pub(super) fn resume_nearby(
        &mut self,
        id: &str,
        answer: Option<Box<devicesteer_core::WifiAnswer>>,
    ) -> bool {
        if !self.ui.waiting_for_return() || self.ui.return_to.as_deref() != Some(id) {
            return false;
        }
        self.wake_watch.take();
        // An arrival while hidden is only a hint. On focus, watch_saved
        // rechecks discovery before opening anything.
        if self.return_ready(id, unsafe { GetForegroundWindow() == self.hwnd }) {
            self.start_selected(self.ui.selected, answer);
        }
        true
    }

    pub(super) fn launch_previous(&mut self) -> bool {
        if self.generation == 1 && self.recover_previous() {
            self.connect17.cold_list = false;
            return false;
        }
        let eligible = self.connect17.cold_list
            && self.generation == 1
            && self.ui.mode == Mode::Idle
            && self.foreground();
        let selected = self.launch_index();
        if !eligible {
            return false;
        }
        if let Some(selected) = selected {
            self.start_selected(selected, None);
            return true;
        }
        if !self.may_wait() || unsafe { SetTimer(Some(self.hwnd), STARTUP_TIMER, 1000, None) == 0 }
        {
            return false;
        }
        self.connect17.wait = Some(Instant::now());
        self.connect17.retries = 0;
        self.wait_for_reply();
        true
    }

    pub(super) fn waiting_for_last(&self) -> bool {
        self.connect17.wait.is_some()
    }

    fn wait_for_reply(&mut self) {
        self.ui.mode = Mode::Starting;
        self.view = View::default();
        if self.previous_index() == Some(self.ui.selected)
            && self.ui.paired()
            && self.ui.offline()
            && let Some(phone) = self.ui.device()
        {
            self.wake_watch = crate::engine::listen(phone.udid.clone(), self.notify());
        }
        self.sync_animation();
        self.startup_tick();
    }

    pub(super) fn cancel_startup(&mut self) {
        // Deactivation during the initial list must invalidate its later answer.
        if self.worker.is_some() || self.inactive || self.exiting || self.minimized {
            self.connect17.cold_list = false;
        }
        // A late handshake after Alt-Tab must not display an unrequested
        // mirror in the background. A session already presented stays live.
        if std::mem::take(&mut self.connect17.auto_handshake)
            && !self.ui.live()
            && let Some(worker) = &mut self.worker
        {
            worker.stop();
            self.ui.mode = Mode::Closing;
            self.redraw();
        }
        if self.connect17.wait.take().is_none() {
            return;
        }
        let _ = unsafe { KillTimer(Some(self.hwnd), STARTUP_TIMER) };
        self.wake_watch.take();
        self.ui.detail.clear();
        self.view = View::default();
        self.end_animation();
        if let Some(worker) = &mut self.worker {
            worker.stop();
            self.ui.mode = Mode::Closing;
        } else {
            self.ui.mode = Mode::Idle;
        }
        self.redraw();
    }

    fn still_waiting(&self) -> bool {
        self.connect17.wait.is_some_and(|t| t.elapsed() < WINDOW)
            && self.foreground()
            && self.ui.mode == Mode::Starting
    }

    fn still_waiting_for_saved(&self) -> bool {
        self.connect17.wait.is_some_and(|at| at.elapsed() >= WINDOW)
            && self.foreground()
            && self.worker.is_none()
            && self.ui.can_wait()
            && self.previous_index() == Some(self.ui.selected)
    }

    fn finish_wait(&mut self) {
        // Only the explicitly enabled last phone may outlive the initial
        // startup scan. Cancel, Alt-Tab and a different selection disarm it.
        if self.still_waiting_for_saved() {
            self.ui.return_to = self.ui.device().map(|d| d.udid.clone());
        }
        self.cancel_startup();
        self.watch_saved();
        panel::refresh();
    }

    // Only wake for the ten-second startup window. Ordinary saved Wi-Fi uses
    // the existing DNS-SD listener. USB-only targets are rescanned at most twice.
    pub(super) fn startup_tick(&mut self) {
        let Some(since) = self.connect17.wait else {
            return;
        };
        if !self.still_waiting() {
            if since.elapsed() >= WINDOW {
                self.log_startup_timeout();
            }
            self.finish_wait();
            return;
        }
        let secs = since.elapsed().as_secs().min(WINDOW.as_secs());
        self.ui.detail = format!(
            "Waiting for your last iPhone · {} s left. Wake it nearby or choose Cancel.",
            WINDOW.as_secs() - secs
        );
        if self.wake_watch.as_ref().is_none_or(|w| w.is_closed())
            && (!self.ui.paired() || self.previous_index().is_none())
            && [2, 6]
                .get(self.connect17.retries as usize)
                .is_some_and(|d| secs >= *d)
        {
            self.retry_startup_list();
        }
        self.redraw();
    }

    pub(super) fn retry_startup_list(&mut self) {
        if self.worker.is_none() && self.still_waiting() && self.connect17.retries < 3 {
            self.connect17.retries += 1;
            let detail = self.ui.detail.clone();
            self.begin(Job::List);
            self.ui.mode = Mode::Starting;
            self.ui.detail = detail;
        }
    }

    pub(super) fn continue_startup(&mut self) -> bool {
        if !self.waiting_for_last() {
            return false;
        }
        if !self.still_waiting() {
            self.finish_wait();
            return true;
        }
        if let Some(i) = self.ready_index() {
            self.start_selected(i, None);
        } else if !self.may_wait() {
            self.finish_wait();
        } else {
            if let Some(i) = self.previous_index() {
                self.ui.selected = i;
                self.apply_phone_profile();
            }
            self.wait_for_reply();
        }
        true
    }

    pub(super) fn startup_reply(
        &mut self,
        udid: &str,
        answer: Option<Box<devicesteer_core::WifiAnswer>>,
    ) -> bool {
        if !self.waiting_for_last() {
            return false;
        }
        if !self.still_waiting() {
            self.finish_wait();
            return true;
        }
        if self.worker.is_none()
            && self.connect17.last.as_ref() == Some(&digest(udid))
            && self.ui.paired()
            && self.ui.offline()
            && self.ui.device().is_some_and(|d| d.udid == udid)
        {
            self.ui.mode = Mode::Idle;
            if self.ui.nearby(udid)
                && let Some(i) = self.ready_index()
            {
                self.start_selected(i, answer);
            } else {
                self.finish_wait();
            }
        }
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
    #[test]
    fn cancel_after_save_preserves_new_selection_even_if_save_message_was_queued() {
        for cancel_first in [false, true] {
            let mut app = startup();
            app.ui.mode = Mode::Pair;
            app.ui.pin = "123456".into();
            app.ui.pin_until = Some(Instant::now() + Duration::from_secs(180));
            app.minimized = true; // Keep this test offline.
            app.worker = Some(Worker::inert());
            let mut new = device("new");
            new.transports.clear();
            let cached = devicesteer_core::DeviceList {
                devices: vec![device("other"), new],
                wifi_saved: vec!["other".into(), "new".into()],
                wifi_unreadable: false,
                usbmuxd_missing: None,
                discovery: Default::default(),
            };
            app.tx
                .send((
                    app.generation,
                    None,
                    Event::Cached(Box::new(cached), Some("new".into())),
                ))
                .unwrap();
            if !cancel_first {
                app.events();
                assert_eq!(app.ui.mode, Mode::Starting);
                assert!(app.ui.pin.is_empty() && app.ui.pin_until.is_none());
            }
            app.activate(Action::Cancel);
            app.tx.send((app.generation, None, Event::Done)).unwrap();
            app.events();
            assert_eq!(app.ui.mode, Mode::Idle);
            assert_eq!(app.ui.device().unwrap().udid, "new");
            assert!(app.ui.offline() && app.ui.paired() && app.ui.pin.is_empty());
            assert!(app.ui.return_to.is_none() && app.worker.is_none());
        }
    }

    #[test]
    fn early_inventory_is_visible_before_discovery_and_after_cancellation() {
        let mut app = startup();
        app.worker = Some(Worker::inert());
        app.ui.devices.clear();
        app.ui.mode = Mode::List;
        app.minimized = true;
        let mut phone = device("wanted");
        phone.transports.clear();
        let list = devicesteer_core::DeviceList {
            devices: vec![phone],
            wifi_saved: vec!["wanted".into()],
            wifi_unreadable: false,
            usbmuxd_missing: None,
            discovery: Default::default(),
        };
        app.tx
            .send((app.generation, None, Event::Cached(Box::new(list), None)))
            .unwrap();
        app.events();
        assert_eq!(app.ui.mode, Mode::List);
        assert!(app.ui.paired() && app.ui.offline());
        app.activate(Action::Cancel);
        app.tx.send((app.generation, None, Event::Done)).unwrap();
        app.events();
        assert!(app.ui.paired() && app.ui.return_to.is_none());
    }

    #[test]
    fn return_needs_a_matching_armed_selection_in_the_foreground() {
        let mut app = startup();
        app.ui.selected = 1;
        app.ui.devices[1].transports.clear();
        app.ui.wifi_saved = vec!["wanted".into()];
        app.ui.return_to = Some("wanted".into());
        app.inactive = false;
        assert!(app.return_ready("wanted", true));
        assert!(!app.return_ready("wanted", false));
        assert!(!app.return_ready("other", true));
        app.ui.devices[1].setup = Some(SetupStep::Trust);
        assert!(!app.return_ready("wanted", true));
        app.ui.devices[1].setup = None;
        app.ui.wifi_saved.clear();
        assert!(!app.return_ready("wanted", true));
    }

    #[test]
    fn only_an_ended_offline_wait_can_arm_an_automatic_return() {
        use devicesteer_core::ConnectionDiagnostic as D;
        let mut app = startup();
        app.ui.selected = 1;
        app.ui.devices[1].transports.clear();
        app.ui.wifi_saved = vec!["wanted".into()];
        app.ui.mode = Mode::Starting;
        app.ui.last_failure = Some(D::WifiUnanswered);
        assert_eq!(app.after_offline().as_deref(), Some("wanted"));
        app.connect17.auto_handshake = true;
        assert_eq!(app.after_offline(), None);
        app.connect17.auto_handshake = false;
        app.ui.last_failure = Some(D::PairingRejected);
        assert_eq!(app.after_offline(), None);
        app.ui.last_failure = Some(D::WifiUnanswered);
        app.ui.mode = Mode::Closing;
        assert_eq!(app.after_offline(), None);
        app.ui.mode = Mode::Idle;
        app.inactive = true;
        app.ui.return_to = Some("wanted".into());
        assert!(!app.resume_nearby("other", None));
        assert!(app.resume_nearby("wanted", None));
        assert!(app.worker.is_none() && app.ui.offline());
        app.minimized = true;
        app.activate(Action::OnReturn);
        assert!(!app.resume_nearby("wanted", None));
        assert!(app.ui.return_to.is_none() && app.worker.is_none());
        app.activate(Action::OnReturn);
        assert!(app.ui.waiting_for_return());
        app.activate(Action::Next);
        assert!(app.ui.return_to.is_none());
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
            let mut job = Job::Watch("wanted".into(), app.preferences(), None, None);
            app.connect17.launching = launch;
            app.prepare_connection(&mut job);
            let Job::Watch(_, p, _, _) = job else {
                unreachable!()
            };
            assert_ne!(p.auto, launch);
            assert_eq!(p.launch, launch);
            assert!(!p.wifi && p.failover);
            assert!(app.prefs.auto && app.prefs.wifi && !app.prefs.failover);
        }
    }

    #[test]
    fn startup_wait_is_bounded_and_cancel_invalidates_even_a_late_target_reply() {
        let mut app = startup();
        app.ui.devices[1].transports.clear();
        assert!(app.may_wait());
        app.ui.devices[1].setup = Some(SetupStep::Trust);
        assert!(!app.may_wait());
        app.ui.devices[1].setup = None;
        app.ui.mode = Mode::Starting;
        app.connect17.wait = Some(Instant::now() - WINDOW);
        app.startup_tick();
        assert!(app.ui.idle() && !app.waiting_for_last());
        assert!(!app.startup_reply("wanted", None) && app.worker.is_none());
        app.ui.mode = Mode::Starting;
        app.connect17.wait = Some(Instant::now());
        app.cancel_startup();
        assert!(app.ui.idle() && !app.waiting_for_last());
        assert!(!app.startup_reply("wanted", None) && app.worker.is_none());
    }

    #[test]
    fn deactivation_during_initial_discovery_suppresses_cold_launch() {
        let mut app = startup();
        app.worker = Some(Worker::inert());
        app.inactive = true;
        app.cancel_startup();
        app.inactive = false;
        app.worker = None;
        assert_eq!(app.launch_index(), None);
    }

    #[test]
    fn losing_focus_only_cancels_pending_automatic_connections() {
        for (mode, automatic, cancelled) in [
            (Mode::Starting, true, true),
            (Mode::Starting, false, false),
            (Mode::Live, true, false),
        ] {
            let mut app = startup();
            app.ui.mode = mode;
            app.worker = Some(Worker::inert());
            app.connect17.auto_handshake = automatic;
            app.inactive = true;
            app.cancel_startup();
            assert_eq!(app.ui.mode == Mode::Closing, cancelled);
            assert!(!app.connect17.auto_handshake);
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
