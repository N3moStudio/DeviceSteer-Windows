//! Float controls use the same geometry for drawing and pointer input.
//! All measurements are logical. The host applies each rail's own zoom and DPI.
use crate::{
    draw::{Canvas, light, set_light},
    layout::Box2,
    ui::Action,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rail {
    Navigation,
    Tools,
}

const GRIP: f32 = 18.;
const ROW: f32 = 34.;
const GAP: f32 = 7.;
const FOOT: f32 = 5.;

impl Rail {
    pub fn width(self) -> f32 {
        46.
    }

    fn items(self) -> &'static [(Action, &'static str)] {
        use Action::*;
        match self {
            Self::Navigation => &[
                (Float, "expand"),
                (Back, "back"),
                (Home, "home"),
                (Switcher, "switcher"),
                (Controls, "control-center"),
                (Alerts, "alerts"),
                (More, "tools"),
            ],
            Self::Tools => &[(Pin, "pin"), (AudioPanel, "speaker"), (Shot, "camera")],
        }
    }

    fn rows(self) -> impl Iterator<Item = (Action, &'static str, Box2)> {
        let mut y = GRIP;
        self.items().iter().map(move |&(action, icon)| {
            if divider(action) {
                y += GAP;
            }
            let rect = Box2(3., y, self.width() - 6., ROW);
            y += ROW;
            (action, icon, rect)
        })
    }

    pub fn height(self) -> f32 {
        let (_, _, Box2(_, y, _, h)) = self.rows().last().unwrap();
        y + h + FOOT
    }

    #[cfg(any(windows, test))]
    pub fn hit(self, x: f32, y: f32) -> Option<Action> {
        self.rows()
            .find_map(|(action, _, rect)| rect.contains(x, y).then_some(action))
    }

    pub fn paint(self, c: &mut Canvas, pinned: bool, view_only: bool, over: Option<Action>) {
        // The dark rail contrasts with both the desktop and the live picture,
        // independent of the theme selected for the main window.
        let restore = light();
        set_light(false);
        let mid = self.width() / 2.;
        c.rect(Box2(0., 0., self.width(), self.height()), mid, 0x242538);
        for y in [8., 12.] {
            for dx in [-5., 0., 5.] {
                c.circle(mid + dx, y, 1.1, 0xa9a9bf, 0.);
            }
        }
        for (action, icon, Box2(_, y, _, h)) in self.rows() {
            if divider(action) {
                c.rect(Box2(mid - 10., y - GAP / 2. - 0.5, 20., 1.), 0., 0x4c4c62);
            }
            let cy = y + h / 2.;
            let active = action == Action::Float || (pinned && action == Action::Pin);
            let disabled = view_only
                && matches!(
                    action,
                    Action::Back
                        | Action::Home
                        | Action::Switcher
                        | Action::Controls
                        | Action::Alerts
                );
            let hover = !disabled && over == Some(action);
            let ink = if active {
                c.circle(mid, cy, 16.5, if hover { 0xe3dcff } else { 0xc9bcff }, 0.);
                0x211742
            } else if disabled {
                0x85869b
            } else {
                if hover {
                    c.circle(mid, cy, 16.5, 0x44465f, 0.);
                }
                0xf9f8ff
            };
            c.icon(mid, cy, icon, ink);
        }
        set_light(restore);
    }
}

fn divider(action: Action) -> bool {
    matches!(action, Action::Back | Action::Controls)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_rails_fit_study_and_only_visible_buttons_activate() {
        use Action::*;
        assert_eq!(Rail::Navigation.height() + Rail::Tools.height(), 400.);
        for (rail, expected) in [
            (
                Rail::Navigation,
                &[Float, Back, Home, Switcher, Controls, Alerts, More][..],
            ),
            (Rail::Tools, &[Pin, AudioPanel, Shot][..]),
        ] {
            let x = rail.width() / 2.;
            assert_eq!(rail.hit(x, GRIP / 2.), None);
            assert_eq!(rail.hit(x, rail.height() - 1.), None);
            for ((_, _, rect), action) in rail.rows().zip(expected) {
                let cy = rect.1 + rect.3 / 2.;
                assert_eq!(rail.hit(x, cy), Some(*action));
                assert_eq!(rail.hit(0., cy), None);
                assert_eq!(rail.hit(rail.width(), cy), None);
                if divider(*action) {
                    assert_eq!(rail.hit(x, rect.1 - GAP / 2.), None);
                }
            }
        }
    }

    #[test]
    fn every_action_has_a_visible_glyph_in_both_themes_at_fractional_scales() {
        let original = light();
        for rail in [Rail::Navigation, Rail::Tools] {
            for scale in [0.75, 1., 1.25, 1.5, 2.] {
                let mut c = Canvas::new(
                    (rail.width() * scale).round() as u32,
                    (rail.height() * scale).round() as u32,
                    scale,
                );
                let mut baseline = None;
                for theme in [false, true] {
                    set_light(theme);
                    c.p.fill(tiny_skia::Color::TRANSPARENT);
                    rail.paint(&mut c, true, false, None);
                    assert_eq!(light(), theme);
                    assert_eq!(
                        baseline
                            .get_or_insert_with(|| c.p.data().to_vec())
                            .as_slice(),
                        c.p.data()
                    );
                    for (action, _, rect) in rail.rows() {
                        let cy = rect.1 + rect.3 / 2.;
                        let y0 = ((cy - 7.) * scale) as usize;
                        let y1 = ((cy + 7.) * scale) as usize;
                        let width = c.p.width() as usize;
                        let lines = &c.p.pixels()[y0 * width..y1 * width];
                        assert!(
                            lines.chunks_exact(width).any(|row| {
                                let mid = width / 2;
                                let r = (10. * scale) as usize;
                                let band = &row[mid - r..mid + r];
                                let min = band.iter().map(|v| v.red()).min().unwrap();
                                let max = band.iter().map(|v| v.red()).max().unwrap();
                                max - min > 60
                            }),
                            "{action:?} at {scale}x has no visible glyph"
                        );
                    }
                }
            }
        }
        set_light(original);
    }
}
