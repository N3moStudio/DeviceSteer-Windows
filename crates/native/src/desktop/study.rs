//! Keep Study temporary, including when a live session is stopped in the tray.
use super::*;

impl App {
    fn sync_layout(&mut self) {
        self.ui.floating = floating::active();
        self.ui.pinned = floating::pinned(self.hwnd);
        self.view = View::default();
        self.ui.hover = None;
        // The new bounds and Study flag must take effect before measuring
        // or choosing a preview size. reset_stats calls update_limit.
        self.reset_stats();
        if self.ui.floating {
            toolbar::introduce(self);
        }
    }

    pub(super) fn toggle_study(&mut self) {
        if !self.ui.live() || self.finger || self.right || self.moving || self.minimized {
            return;
        }
        self.disarm();
        self.cut_wheel();
        if self.ui.study {
            floating::end_study(self.hwnd, false);
            self.ui.study = false;
        } else {
            self.ui.study = floating::begin_study(self.hwnd, self.ui.aspect);
        }
        self.sync_layout();
    }

    pub(super) fn end_study(&mut self) {
        if self.ui.study {
            floating::end_study(self.hwnd, true);
            self.ui.study = false;
            self.ui.floating = floating::active();
            self.ui.pinned = floating::pinned(self.hwnd);
        }
    }

    pub(super) fn toggle_floating(&mut self) {
        self.disarm();
        self.cut_wheel();
        if self.ui.study {
            self.end_study();
        } else {
            floating::toggle(self.hwnd, self.ui.aspect);
        }
        self.sync_layout();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_escape_returns_from_study_even_after_tapping_the_phone() {
        let mut a = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        a.ui.mode = Mode::Live;
        a.ui.floating = true;
        a.ui.study = true;
        a.arm();
        let focus = a.focus.clone().unwrap();
        a.finger = true;
        a.key(27, true, false);
        assert!(!a.ui.study && !a.ui.floating);
        assert!(!a.ui.keyboard && !focus.active() && !a.finger);
        // Holding Esc during the layout change shouldn't stop the session.
        a.key(27, true, true);
        a.key(27, false, false);
        assert!(a.ui.live());

        // The full viewer still permits releasing typing without closing.
        a.arm();
        a.key(27, true, false);
        assert!(!a.ui.keyboard && a.ui.live());
    }
}
