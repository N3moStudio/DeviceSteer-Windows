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
