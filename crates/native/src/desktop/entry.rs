use super::*;
use crate::passcode::{Permit, Stage};

impl App {
    fn entry_foreground(&self) -> bool {
        !self.inactive
            && !self.minimized
            && !self.exiting
            && self.worker.is_some()
            && !self.sync
            && self.ui.passcode_available()
            && unsafe { GetForegroundWindow() == self.hwnd && GetFocus() == self.hwnd }
    }

    pub(super) fn start_entry(&mut self, length: u8) {
        if !self.entry_foreground() || self.entry.is_some() {
            return;
        }
        self.reset_input();
        let permit = Permit::new();
        self.entry = Some(permit.clone());
        self.ui.passcode = Stage::Connecting;
        self.send(Input::BeginPasscode(permit, length));
    }

    pub(super) fn stop_entry(&mut self) {
        if let Some(permit) = self.entry.take() {
            permit.cancel();
            self.ui.passcode = Stage::Stopped;
            self.send(Input::Detach);
            self.redraw();
        }
    }

    pub(super) fn entry_event(&mut self, permit: Permit, stage: Stage) {
        if !self.entry.as_ref().is_some_and(|p| p.same(&permit)) {
            return;
        }
        if stage.active() {
            if !permit.active() || !self.entry_foreground() {
                self.stop_entry();
                return;
            }
        } else {
            self.entry.take();
        }
        self.ui.passcode = stage;
    }

    // Consume before configurable shortcuts and general text forwarding.
    // A second key before the first acknowledgement must not silently shift
    // the remaining digits or build up a queue.
    pub(super) fn entry_key(&mut self, vk: usize, down: bool, repeat: bool) {
        let Some(p) = self.entry.as_ref() else {
            return;
        };
        if !down || repeat {
            return;
        }
        let modified = [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
            .into_iter()
            .any(|key| unsafe { GetKeyState(key.0 as i32) < 0 });
        if modified || self.ui.passcode != Stage::Ready || !self.entry_foreground() || !p.put(vk) {
            self.stop_entry();
            return;
        }
        self.ui.passcode = Stage::Sending;
        self.send(Input::PasscodeKey(p.clone()));
        self.redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passcode_cancels_on_focus_loss_or_interruption_without_replaying() {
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
            for scenario in 0..11 {
                let mut app = App::new(hwnd, Preferences::read(&serde_json::Value::Null), 1.);
                let (worker, mut commands) = Worker::test_channel();
                app.worker = Some(worker);
                app.ui.mode = Mode::Live;
                app.ui.connected = Some(devicesteer_core::Transport::Usb);
                app.ui.locked = true;
                app.ui.confirmed_lock = true;
                let p = Permit::new();
                app.entry = Some(p.clone());
                app.ui.passcode = Stage::Sending;
                assert!(p.put(0x30));
                app.key(0x30, true, true);
                app.key(0x30, false, false);
                assert!(p.active() && commands.try_recv().is_err());
                match scenario {
                    0..=2 => {
                        APP.with(|a| a.replace(Some(app)));
                        proc(
                            hwnd,
                            [WM_KILLFOCUS, WM_ACTIVATEAPP, WM_CANCELMODE][scenario],
                            WPARAM(0),
                            LPARAM(0),
                        );
                        app = APP.with(|a| a.take().unwrap());
                    }
                    3 => app.key(27, true, false),
                    4 => app.key(0x31, true, false),
                    5 => app.size_changed(true),
                    _ => {
                        let event = match scenario {
                            6 => Event::Restart,
                            7 => Event::Lock(None, 1),
                            8 => Event::Lock(Some(false), 1),
                            9 => Event::Paused(true),
                            _ => Event::Capture(Update::Recording(true)),
                        };
                        app.tx.send((app.generation, None, event)).unwrap();
                        app.events();
                    }
                }
                assert!(!p.active() && p.take(Instant::now()).is_none());
                app.entry_event(p, Stage::Ready);
                assert!(app.entry.is_none() && !app.ui.passcode.active());
                while let Ok((_, _, cmd)) = commands.try_recv() {
                    assert!(!matches!(
                        cmd,
                        Input::Key(..) | Input::PasscodeKey(_) | Input::BeginPasscode(..)
                    ));
                }
            }
            DestroyWindow(hwnd).unwrap();
        }
    }
}
