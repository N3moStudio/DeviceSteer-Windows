//! Shared drawing and hit boxes for the Phone only hover controls.
use crate::{
    draw::{Canvas, DIM, MINT, WHITE},
    layout::Box2,
    ui::Action,
};

pub(super) const HEIGHT: f32 = 83.;
pub(super) const GRIP: f32 = 18.;
pub(super) const BUTTONS: [(Action, &str, &str); 6] = [
    (Action::Float, "pane", "Full viewer"),
    (Action::ViewOnly, "view", "View only"),
    (Action::Pin, "pin", "Pin on top"),
    (Action::Study, "study", "Study mode"),
    (Action::More, "tools", "Side rails & settings"),
    (Action::Stop, "stop", "Stop viewing"),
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
    pub(super) fn at(left: i32, top: i32, span: i32, scale: f32) -> Self {
        let width = (span as f32 / scale - 12.).clamp(112., 188.);
        Self {
            scale,
            width,
            x: left + (span - (width * scale).round() as i32) / 2,
            y: top + (6. * scale).round() as i32,
        }
    }
    pub(super) fn button(self, index: usize) -> Box2 {
        if index == 0 {
            return Box2(4., GRIP, self.width - 40., 30.);
        }
        if index == 1 {
            return Box2(self.width - 34., GRIP, 30., 30.);
        }
        let width = (self.width - 8.) / (BUTTONS.len() - 2) as f32;
        Box2(
            4. + width * (index - 2) as f32,
            GRIP + 32.,
            width,
            HEIGHT - GRIP - 35.,
        )
    }
    #[cfg(windows)]
    pub(super) fn hit(self, x: f32, y: f32) -> Option<usize> {
        (0..BUTTONS.len()).find(|&i| self.button(i).contains(x, y))
    }
    pub(super) fn paint(self, c: &mut Canvas, status: Status, over: Option<usize>) {
        c.rect(Box2(0., 0., self.width, HEIGHT), 11., 0x41424a);
        c.rect(Box2(1., 1., self.width - 2., HEIGHT - 2.), 10., 0x1c1c22);
        if let Some(i) = over.filter(|i| *i != 0) {
            let name = match BUTTONS[i].0 {
                Action::Pin if status.pin => "Unpin",
                Action::ViewOnly if status.view_only => "Allow control",
                Action::Study if status.study => "End study",
                _ => BUTTONS[i].2,
            };
            c.center(self.width / 2., 11., name, 11., DIM, true);
        } else {
            c.rect(Box2(self.width / 2. - 16., 9., 32., 3.), 1.5, 0x93939c);
        }
        if status.recording {
            c.circle(
                13.,
                11.,
                3.5,
                if status.waiting { 0xffca89 } else { 0xff676f },
                0.,
            );
        }
        for (i, (action, icon, _)) in BUTTONS.iter().enumerate() {
            let Box2(x, y, w, h) = self.button(i);
            let over = over == Some(i);
            if i == 0 {
                c.rect(
                    Box2(x + 1., y, w - 2., h),
                    8.,
                    if over { 0x89f3df } else { MINT },
                );
                let label = BUTTONS[i].2;
                let text_w = c.width(label, 12.5, true);
                let cy = y + h / 2.;
                let cx = x + w / 2.;
                if w >= text_w + 48. {
                    // Keep the escape hatch visible without shrinking the
                    // click target or crowding the narrowest phone windows.
                    c.center(cx - 17., cy, label, 12.5, 0x101d1b, true);
                    let key_x = cx + text_w / 2. + 4.;
                    c.rect(Box2(key_x - 13., cy - 8., 26., 16.), 4., 0x233f3c);
                    c.center(key_x, cy, "Esc", 10., MINT, true);
                } else {
                    c.center(cx, cy, label, 12.5, 0x101d1b, true);
                }
                continue;
            }
            let selected = (*action == Action::Pin && status.pin)
                || (*action == Action::Study && status.study)
                || (*action == Action::ViewOnly && status.view_only);
            let stop = *action == Action::Stop;
            if over || selected {
                c.rect(
                    Box2(x + 1., y + 1., w - 2., h - 2.),
                    7.,
                    if stop {
                        0x542733
                    } else if selected {
                        0x233f3c
                    } else {
                        0x35353e
                    },
                );
            }
            if *action == Action::More {
                c.center(x + w / 2., y + h / 2., "Rails", 10.5, WHITE, true);
                continue;
            }
            c.icon(
                x + w / 2.,
                y + h / 2.,
                icon,
                if stop {
                    0xff868d
                } else if selected {
                    MINT
                } else {
                    WHITE
                },
            );
        }
    }
}
