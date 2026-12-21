//! Float controls use the same geometry for drawing and pointer input.
//! All measurements are logical. The host applies each rail's own zoom and DPI.
use crate::{
    draw::{Canvas, DIM, LINE, MINT, SIDE, WHITE, light},
    layout::Box2,
    ui::Action,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rail {
    Navigation,
    Tools,
}

const GRIP: f32 = 18.;
const ROW: f32 = 26.;
const GAP: f32 = 5.;
const FOOT: f32 = 5.;
pub(super) const RADIUS: f32 = 10.;
const GRIP_X: [f32; 3] = [-5.5, 0., 5.5];
const GRIP_Y: [f32; 2] = [7., 12.5];

impl Rail {
    pub fn width(self) -> f32 {
        34.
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
        // One physical pixel around the window, even at fractional DPI.
        // Match Workspace and reserve the accent for an actual enabled pin.
        let rim = 1. / c.s;
        let (w, h) = (self.width(), self.height());
        let mid = w / 2.;
        c.rect(
            Box2(0., 0., w, h),
            RADIUS,
            if light() { 0xbbc6d5 } else { 0x42454c },
        );
        c.rect(
            Box2(rim, rim, w - 2. * rim, h - 2. * rim),
            RADIUS - rim,
            SIDE,
        );
        for y in GRIP_Y {
            for dx in GRIP_X {
                c.circle(
                    mid + dx,
                    y,
                    1.25,
                    if light() { 0x8390a2 } else { 0x969aa8 },
                    0.,
                );
            }
        }
        for (action, icon, Box2(_, y, _, h)) in self.rows() {
            if divider(action) {
                let line = ((y - GAP / 2.) * c.s).round() / c.s;
                c.rect(Box2(mid - 8., line, 16., rim), 0., LINE);
            }
            let cy = y + h / 2.;
            let active = pinned && action == Action::Pin;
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
            if active || hover {
                let fill = match (active, hover) {
                    (true, true) => 0x265249,
                    (true, false) => 0x183438,
                    _ => 0x303037,
                };
                c.rect(Box2(mid - 12., cy - 11.5, 24., 23.), 6., fill);
            }
            let ink = if active {
                MINT
            } else if disabled {
                DIM
            } else {
                WHITE
            };
            // Rasterize each glyph at its final size, without shrinking the hit area.
            let dpi = c.s;
            let factor = if action == Action::Pin {
                0.67
            } else {
                (0.64 / dpi).clamp(0.72, 0.8)
            };
            c.s = dpi * factor;
            c.icon(mid / factor, cy / factor, icon, ink);
            c.s = dpi;
        }
    }
}

fn divider(action: Action) -> bool {
    matches!(action, Action::Back | Action::Controls)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::set_light;

    #[test]
    fn both_rails_fit_study_and_only_visible_buttons_activate() {
        use Action::*;
        assert_eq!(Rail::Navigation.height(), 215.);
        assert_eq!(Rail::Tools.height(), 101.);
        for (rail, expected) in [
            (
                Rail::Navigation,
                &[Float, Back, Home, Switcher, Controls, Alerts, More][..],
            ),
            (Rail::Tools, &[Pin, AudioPanel, Shot][..]),
        ] {
            let x = rail.width() / 2.;
            assert_eq!(rail.width(), 34.);
            assert_eq!(rail.rows().count(), expected.len());
            assert_eq!(rail.hit(x, GRIP / 2.), None);
            assert_eq!(rail.hit(x, rail.height() - 1.), None);
            for ((_, _, rect), action) in rail.rows().zip(expected) {
                assert!(rect.2 >= 24. && rect.3 >= 24.);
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
    fn six_grip_dots_stay_separate_and_outside_the_action_rows() {
        let original = light();
        set_light(false);
        for rail in [Rail::Navigation, Rail::Tools] {
            let mid = rail.width() / 2.;
            for scale in [0.75, 0.875, 1., 1.25, 1.375, 1.5, 2.] {
                let mut c = Canvas::new(
                    (rail.width() * scale).round() as u32,
                    (rail.height() * scale).round() as u32,
                    scale,
                );
                rail.paint(&mut c, false, false, None);
                let red = |x: f32, y: f32| {
                    let i = (y * scale) as usize * c.p.width() as usize + (x * scale) as usize;
                    c.p.pixels()[i].red()
                };
                for y in GRIP_Y {
                    for dx in GRIP_X {
                        assert_eq!(rail.hit(mid + dx, y), None);
                        assert!(red(mid + dx, y) > 82);
                        assert!(red(mid + dx, (GRIP_Y[0] + GRIP_Y[1]) / 2.) < 90);
                    }
                    for pair in GRIP_X.windows(2) {
                        assert!(red(mid + (pair[0] + pair[1]) / 2., y) < 90);
                    }
                }
            }
        }
        set_light(original);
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
                let mut baseline: Option<Vec<u8>> = None;
                for theme in [false, true] {
                    set_light(theme);
                    c.p.fill(tiny_skia::Color::TRANSPARENT);
                    rail.paint(&mut c, true, false, None);
                    assert_eq!(light(), theme);
                    assert_eq!(c.s, scale);
                    if let Some(previous) = baseline.replace(c.p.data().to_vec()) {
                        assert_ne!(previous.as_slice(), c.p.data());
                    }
                    for (action, _, rect) in rail.rows() {
                        let cy = rect.1 + rect.3 / 2.;
                        // Count only the glyph, never borders or hover backgrounds.
                        let y0 = ((cy - 5.) * scale) as usize;
                        let y1 = ((cy + 5.) * scale) as usize;
                        let width = c.p.width() as usize;
                        let lines = &c.p.pixels()[y0 * width..y1 * width];
                        assert!(
                            lines.chunks_exact(width).any(|row| {
                                let mid = width / 2;
                                let r = (7. * scale) as usize;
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
