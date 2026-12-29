use super::*;
use crate::passcode::Stage;

impl Ui {
    pub(crate) fn passcode_available(&self) -> bool {
        self.live()
            && self.locked
            && self.confirmed_lock
            && !self.paused
            && !self.floating
            && !self.audio_only
            && !self.view_only
            && !self.recording
            && self.private.is_none()
            && matches!(self.connected, Some(Transport::Usb | Transport::Wifi))
    }

    pub(super) fn passcode_strip(&self, c: &mut Canvas, v: &mut View, area: Box2) {
        use Action::*;
        let Box2(x, y, w, _) = area;
        let width = w.min(380.);
        let left = x + (w - width) * 0.5;
        let hint = if self.recording {
            "Stop recording to type a passcode"
        } else if !self.passcode_available() {
            "Unlock directly on your iPhone"
        } else {
            match self.passcode {
                Stage::Idle => "Passcode · Start with empty dots on iPhone",
                Stage::Connecting => "Connecting keyboard… Wait to type",
                Stage::Ready => "Ready · Type one digit, then check the dot",
                Stage::Sending => "Sending… Wait to type",
                Stage::Sent => "Keys sent · Check your iPhone",
                Stage::Failed => "Keyboard unavailable · Use your iPhone",
                Stage::Stopped => "Stopped · Finish on your iPhone",
            }
        };
        c.rect(Box2(left, y, width, 68.), 12., SIDE);
        let tw = c.width(hint, 12., true).min(width - 14.);
        c.fit(
            Box2(x + (w - tw) * 0.5, y + 15., tw, 0.),
            hint,
            12.,
            WHITE,
            true,
        );
        let single = |v: &mut super::View, c: &mut Canvas, action, title| {
            let span = 154f32.min(width - 16.);
            v.button(
                c,
                Box2(x + (w - span) * 0.5, y + 29., span, 32.),
                action,
                title,
                "",
                false,
            );
        };
        if self.recording {
            single(v, c, Record(false), "Stop recording");
        } else if self.passcode.active() {
            single(v, c, CancelPasscode, "Cancel typing");
        } else if self.passcode != Stage::Idle {
            single(v, c, CancelPasscode, "Dismiss");
        } else if self.passcode_available() {
            let span = (width - 28.) / 3.;
            for (i, (action, title)) in [
                (PromptPasscode, "Show pad"),
                (Passcode(4), "4 digits"),
                (Passcode(6), "6 digits"),
            ]
            .into_iter()
            .enumerate()
            {
                v.button(
                    c,
                    Box2(left + 8. + i as f32 * (span + 6.), y + 29., span, 32.),
                    action,
                    title,
                    "",
                    i > 0,
                );
            }
        } else {
            c.center(
                x + w * 0.5,
                y + 44.,
                "PC typing unavailable",
                11.,
                DIM,
                false,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Action::*;
    #[test]
    fn requires_confirmed_live_local_control() {
        let mut ui = Ui {
            mode: Mode::Live,
            locked: true,
            confirmed_lock: true,
            connected: Some(Transport::Usb),
            ..Default::default()
        };
        for transport in [Transport::Usb, Transport::Wifi] {
            ui.connected = Some(transport);
            assert!(ui.can_activate(Passcode(4)) && ui.can_activate(Passcode(6)));
            for action in [Passcode(5), Keyboard, KeyTarget, Shot, Share, Record(true)] {
                assert!(!ui.can_activate(action));
            }
        }
        for field in 0..9 {
            let other = Ui {
                mode: if field == 0 { Mode::Idle } else { Mode::Live },
                locked: field != 1,
                confirmed_lock: field != 2,
                recording: field == 3,
                view_only: field == 4,
                paused: field == 5,
                audio_only: field == 6,
                floating: field == 7,
                private: (field == 8).then_some(std::net::Ipv4Addr::LOCALHOST),
                connected: Some(Transport::Wifi),
                ..Default::default()
            };
            assert!(!other.can_activate(Passcode(6)));
            assert!(!other.can_activate(PromptPasscode));
        }
    }

    #[test]
    fn controls_are_reachable_outside_mirror_and_never_in_float() {
        let lang = Catalog::load("en");
        let mut ui = Ui {
            mode: Mode::Live,
            locked: true,
            confirmed_lock: true,
            connected: Some(Transport::Wifi),
            aspect: 0.46,
            ..Default::default()
        };
        for (w, h) in [(365, 595), (450, 595), (1024, 768)] {
            let mut canvas = Canvas::new(w, h, 1.);
            for (stage, action) in [
                (Stage::Idle, Passcode(4)),
                (Stage::Idle, Passcode(6)),
                (Stage::Ready, CancelPasscode),
                (Stage::Stopped, CancelPasscode),
            ] {
                ui.passcode = stage;
                let view = ui.render(&mut canvas, &lang);
                let r = view.targets.iter().find(|(_, a)| *a == action).unwrap().0;
                assert_eq!(view.hit(r.0 + r.2 / 2., r.1 + r.3 / 2.), Some(action));
                assert!(r.1 + r.3 <= view.screen.unwrap().1);
                assert!(ui.can_activate(action));
                if stage.active() {
                    assert!(!ui.can_activate(Passcode(4)));
                }
            }
            ui.floating = true;
            assert!(ui.render(&mut canvas, &lang).targets.is_empty());
            ui.floating = false;
        }
    }
}
