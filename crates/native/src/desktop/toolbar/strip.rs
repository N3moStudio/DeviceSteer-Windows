//! Compact Float menu. The first row starts below the iPhone status bar.
use crate::{
    draw::{Canvas, WHITE, light, set_light},
    layout::Box2,
    ui::Action,
};
pub(super) const HEIGHT: f32 = 104.;
pub(super) const BUTTONS: [(Action, &str, &str); 6] = [
    (Action::Float, "pane", "Viewer"),
    (Action::ViewOnly, "view", "View only"),
    (Action::Pin, "pin", "Pin"),
    (Action::Study, "study", "Study"),
    (Action::More, "tools", "Rails"),
    (Action::Stop, "stop", "Stop"),
];
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Status {
    #[cfg(windows)]
    pub(super) session: (usize, usize),
    pub(super) pin: bool,
    pub(super) study: bool,
    pub(super) view_only: bool,
    pub(super) recording: bool,
    pub(super) waiting: bool,
}
#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub(super) scale: f32,
    pub(super) width: f32,
    pub(super) x: i32,
    pub(super) y: i32,
}
impl Layout {
    pub(super) fn at(left: i32, top: i32, span: i32, height: i32, scale: f32) -> Self {
        let width = (span as f32 / scale - 8.).clamp(132., 206.);
        Self {
            scale,
            width,
            x: left + span - ((width + 4.) * scale).round() as i32,
            y: top
                + ((crate::layout::status_height(height as f32 / scale) + 5.) * scale).round()
                    as i32,
        }
    }
    pub(super) fn button(self, index: usize) -> Box2 {
        let cell = (self.width - 8.) / 3.;
        Box2(
            4. + cell * (index % 3) as f32,
            4. + (index / 3) as f32 * 48.,
            cell,
            48.,
        )
    }
    #[cfg(windows)]
    pub(super) fn hit(self, x: f32, y: f32) -> Option<usize> {
        (0..BUTTONS.len()).find(|&i| self.button(i).contains(x, y))
    }
    pub(super) fn paint(self, c: &mut Canvas, status: Status, over: Option<usize>) {
        let restore = light();
        set_light(false);
        c.rect(Box2(0., 0., self.width, HEIGHT), 12., 0x4a4c62);
        c.rect(Box2(1., 1., self.width - 2., HEIGHT - 2.), 11., 0x202133);
        for (i, (action, icon, title)) in BUTTONS.into_iter().enumerate() {
            let Box2(x, y, w, h) = self.button(i);
            let active = match action {
                Action::ViewOnly => status.view_only,
                Action::Pin => status.pin,
                Action::Study => status.study,
                _ => false,
            };
            let label = match action {
                Action::ViewOnly if active => "Control",
                Action::Pin if active => "Unpin",
                Action::Study if active => "End study",
                Action::Float if w > 61. => "Full view",
                _ => title,
            };
            let (bg, ink) = if over == Some(i) {
                (0x42445a, WHITE)
            } else if action == Action::Float {
                (0xc8bcff, 0x201a35)
            } else if active {
                (0x41395f, 0xded5ff)
            } else {
                (0x282b40, WHITE)
            };
            c.rect(Box2(x + 1.5, y + 1.5, w - 3., h - 3.), 8., bg);
            c.icon(x + w * 0.5, y + 16.5, icon, ink);
            let size = (10.5 * (w - 6.) / c.width(label, 10.5, true)).min(10.5);
            c.center(x + w * 0.5, y + 35., label, size, ink, true);
            if action == Action::Stop && status.recording {
                c.circle(
                    x + w - 9.,
                    y + 9.,
                    3.,
                    if status.waiting { 0xffcc84 } else { 0xff7d85 },
                    0.,
                );
            }
        }
        set_light(restore);
    }
}
