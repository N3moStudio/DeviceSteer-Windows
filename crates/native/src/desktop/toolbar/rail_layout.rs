//! Positions are relative to the phone in logical pixels, never absolute
//! desktop coordinates. Clamping is temporary when the phone reaches an edge.
use super::{rail_style::Rail, *};
use serde_json::{Value, json};

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub(super) struct Choice {
    pub hidden: bool,
    pub step: i32,
    // Signed distance from the phone's nearest horizontal and vertical
    // edges. Keep the chosen gap when resizing or rotating the phone.
    anchor: Option<(bool, bool, i32, i32)>,
}

impl Choice {
    pub(super) fn read(v: &Value) -> Self {
        let mut out = Self {
            hidden: v["hidden"] == true,
            step: v["size"].as_i64().unwrap_or(0).clamp(-2, 3) as i32,
            ..Self::default()
        };
        if let Ok((right, bottom, x, y)) =
            serde_json::from_value::<(bool, bool, i16, i16)>(v["anchor"].clone())
        {
            out.anchor = Some((right, bottom, x.into(), y.into()));
        }
        out
    }
    pub(super) fn save(self) -> Value {
        json!({"hidden":self.hidden,"size":self.step,"anchor":self.anchor})
    }
    pub(super) fn move_to(&mut self, rect: RECT, phone: RECT, dpi: f32) {
        let right = rect.left + rect.right >= phone.left + phone.right;
        let bottom = rect.top + rect.bottom >= phone.top + phone.bottom;
        let x = if right {
            rect.left - phone.right
        } else {
            rect.right - phone.left
        };
        let y = if bottom {
            rect.bottom - phone.bottom
        } else {
            rect.top - phone.top
        };
        self.anchor = Some((
            right,
            bottom,
            (x as f32 / dpi).round() as i32,
            (y as f32 / dpi).round() as i32,
        ));
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Place {
    pub rect: RECT,
    pub scale: f32,
}

pub(super) const RAILS: [Rail; 2] = [Rail::Navigation, Rail::Tools];

fn placed(x: i32, y: i32, w: i32, h: i32, work: RECT) -> RECT {
    let left = x.clamp(work.left, (work.right - w).max(work.left));
    let top = y.clamp(work.top, (work.bottom - h).max(work.top));
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn touches(a: RECT, b: RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

pub(super) fn layout(prefs: [Choice; 2], phone: RECT, work: RECT, dpi: f32) -> [Place; 2] {
    let gap = (10. * dpi).round() as i32;
    let sizes = std::array::from_fn::<_, 2, _>(|i| {
        let r = RAILS[i];
        let scale = (dpi * (1. + 0.125 * prefs[i].step as f32))
            .min((work.bottom - work.top) as f32 / r.height())
            .min((work.right - work.left) as f32 / r.width());
        (
            scale,
            (scale * r.width()).round() as i32,
            (scale * r.height()).round() as i32,
        )
    });
    let max_width = sizes[0].1.max(sizes[1].1);
    let right = phone.right + gap + max_width <= work.right
        || phone.left - work.left < work.right - phone.right;
    let combined = sizes[0].2 + gap + sizes[1].2;
    let pair =
        prefs.iter().all(|p| !p.hidden && p.anchor.is_none()) && combined <= work.bottom - work.top;
    let top = (phone.top + ((phone.bottom - phone.top - combined) / 2).min(0))
        .clamp(work.top, (work.bottom - combined).max(work.top));
    let mut bars = std::array::from_fn(|i| {
        let (scale, w, h) = sizes[i];
        let (x, y) = if let Some((r, b, dx, dy)) = prefs[i].anchor {
            let mut x =
                (if r { phone.right } else { phone.left - w }) + (dx as f32 * dpi).round() as i32;
            // If the user put the rail beside the phone, don't clamp it
            // across the picture when that edge runs out of room. Leave
            // intentionally overlaid rails where the user dragged them.
            if r && dx >= 0 && phone.right + w > work.right && phone.left - w >= work.left {
                x = phone.left - w - gap;
            } else if !r && dx <= 0 && phone.left - w < work.left && phone.right + w <= work.right {
                x = phone.right + gap;
            }
            let y =
                (if b { phone.bottom - h } else { phone.top }) + (dy as f32 * dpi).round() as i32;
            (x, y)
        } else {
            let x = if right {
                phone.right + gap
            } else {
                phone.left - gap - w
            };
            let y = if i == 0 {
                if pair { top } else { phone.top }
            } else if pair {
                (phone.bottom - h).max(top + sizes[0].2 + gap)
            } else {
                phone.bottom - h
            };
            (x, y)
        };
        Place {
            rect: placed(x, y, w, h, work),
            scale,
        }
    });
    // Keep both accessible if a custom offset or a short display puts
    // one on top of the other. Prefer a free spot outside the phone.
    if !prefs[0].hidden && !prefs[1].hidden && touches(bars[0].rect, bars[1].rect) {
        let i = usize::from(prefs[0].anchor.is_some() || prefs[1].anchor.is_none());
        let a = bars[i].rect;
        let b = bars[1 - i].rect;
        let (_, w, h) = sizes[i];
        let choices = [
            (a.left, b.top - gap - h),
            (a.left, b.bottom + gap),
            (b.left - gap - w, a.top),
            (b.right + gap, a.top),
            (phone.left - gap - w, a.top),
            (phone.right + gap, a.top),
        ];
        if let Some(pos) = choices
            .into_iter()
            .map(|(x, y)| placed(x, y, w, h, work))
            .filter(|&r| !touches(r, b))
            .min_by_key(|&r| {
                (
                    touches(r, phone),
                    (a.left - r.left).abs() + (a.top - r.top).abs(),
                )
            })
        {
            bars[i].rect = pos;
        }
    }
    bars
}

// The grip is a separate popup. Keep the iOS status bar entirely usable,
// including on a tall phone pushed against the edge of the desktop.
pub(super) fn controls(
    prefs: [Choice; 2],
    phone: RECT,
    work: RECT,
    dpi: f32,
) -> [Option<Place>; 3] {
    let bars = layout(prefs, phone, work, dpi);
    let nav = (!prefs[0].hidden).then_some(bars[0]);
    let tools = (!prefs[1].hidden).then_some(bars[1]);
    let grip = grip_at(phone, work, dpi, [nav, tools]);
    [nav, tools, grip]
}

fn grip_at(phone: RECT, work: RECT, dpi: f32, bars: [Option<Place>; 2]) -> Option<Place> {
    let width = (phone_grip::WIDTH * dpi).round() as i32;
    let height = (phone_grip::HEIGHT * dpi).round() as i32;
    if width > work.right - work.left || height > work.bottom - work.top {
        return None;
    }
    let gap = (5. * dpi).round() as i32;
    let mid = (phone.left + phone.right - width) / 2;
    let test = |x, y| {
        let rect = placed(x, y, width, height, work);
        (!touches(rect, phone) && !bars.iter().flatten().any(|b| touches(rect, b.rect)))
            .then_some(Place { rect, scale: dpi })
    };
    // Keep the grip immediately beside the screen. A custom rail parked
    // above the phone can displace it left or right, never over the phone.
    for y in [phone.top - gap - height, phone.bottom + gap] {
        for x in [mid, phone.left, phone.right - width] {
            if let Some(grip) = test(x, y) {
                return Some(grip);
            }
        }
    }
    // A phone using the full desktop height needs a free side. Try the
    // gap between the rails as well as space beyond their outer edges.
    for y in [
        phone.top,
        (phone.top + phone.bottom - height) / 2,
        phone.bottom - height,
    ] {
        for x in [phone.left - width - gap, phone.right + gap] {
            if let Some(grip) = test(x, y) {
                return Some(grip);
            }
        }
        for bar in bars.iter().flatten() {
            for x in [bar.rect.left - width - gap, bar.rect.right + gap] {
                if let Some(grip) = test(x, y) {
                    return Some(grip);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
        RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        }
    }
    #[test]
    fn grip_sits_above_the_phone_and_remains_available_after_hiding_the_rails() {
        let work = rect(0, 0, 1366, 718);
        let phone = rect(590, 130, 188, 405);
        for rails in [[true, true], [true, false], [false, true], [false, false]] {
            let prefs = rails.map(|hidden| Choice {
                hidden,
                ..Default::default()
            });
            let [nav, tools, grip] = controls(prefs, phone, work, 1.);
            assert_eq!([nav.is_none(), tools.is_none()], rails);
            let r = grip.unwrap().rect;
            assert_eq!(r.bottom, phone.top - 5);
            assert!((r.left + r.right - phone.left - phone.right).abs() <= 1);
        }
    }
    #[test]
    fn the_handle_avoids_taskbar_rails_and_phone_at_screen_boundaries() {
        let work = rect(-1366, 25, 1366, 700);
        for phone in [
            rect(-240, 25, 210, 405),
            rect(-1366, 25, 350, 700),
            rect(-860, 25, 336, 700),
            rect(-229, 290, 224, 430),
        ] {
            for dpi in [1., 1.25, 1.5, 2., 3.] {
                for hidden in [true, false] {
                    let [nav, tools, grip] = controls(
                        [Choice {
                            hidden,
                            ..Default::default()
                        }; 2],
                        phone,
                        work,
                        dpi,
                    );
                    let r = grip.unwrap().rect;
                    assert!(
                        r.left >= work.left
                            && r.top >= work.top
                            && r.right <= work.right
                            && r.bottom <= work.bottom
                    );
                    assert!(!touches(r, phone));
                    assert!(
                        [nav, tools]
                            .into_iter()
                            .flatten()
                            .all(|bar| !touches(bar.rect, r))
                    );
                }
            }
        }
    }
    #[test]
    fn two_rails_fit_at_edges_on_a_small_or_negative_origin_display() {
        for (work, phone) in [
            (rect(-1366, 0, 1366, 718), rect(-214, 286, 200, 420)),
            (rect(0, 0, 1280, 672), rect(0, 0, 170, 320)),
            (rect(0, 0, 1280, 672), rect(320, 488, 330, 152)),
        ] {
            for dpi in [1., 1.25, 1.5, 2., 3.] {
                for step in [-2, 0, 3] {
                    let [a, b] = layout(
                        [Choice {
                            step,
                            ..Default::default()
                        }; 2],
                        phone,
                        work,
                        dpi,
                    );
                    assert!(!touches(a.rect, b.rect));
                    for r in [a.rect, b.rect] {
                        assert!(
                            r.left >= work.left
                                && r.top >= work.top
                                && r.right <= work.right
                                && r.bottom <= work.bottom
                        );
                        assert!(!touches(r, phone), "{r:?} vs {phone:?}");
                    }
                }
            }
        }
    }
    #[test]
    fn a_custom_rail_avoids_the_phone_at_the_desktop_boundary() {
        let work = rect(0, 0, 1366, 718);
        let phone = rect(500, 100, 200, 420);
        let mut prefs = [Choice::default(); 2];
        let custom = rect(
            747,
            115,
            Rail::Navigation.width() as i32,
            Rail::Navigation.height() as i32,
        );
        prefs[0].move_to(custom, phone, 1.);
        let edge = rect(1152, 100, 200, 420);
        let [a, b] = layout(prefs, edge, work, 1.);
        assert!(a.rect.right <= edge.left && !touches(a.rect, b.rect));
        assert_eq!(layout(prefs, phone, work, 1.)[0].rect, custom);
    }
    #[test]
    fn drag_resize_and_hide_are_independent_and_round_trip() {
        let work = rect(-1920, 0, 1920, 1080);
        let phone = rect(-920, 200, 250, 620);
        let mut prefs = [Choice::default(); 2];
        let [nav, tools] = layout(prefs, phone, work, 1.);
        prefs[0].move_to(
            rect(
                -1040,
                210,
                Rail::Navigation.width() as i32,
                Rail::Navigation.height() as i32,
            ),
            phone,
            1.,
        );
        let moved = layout(prefs, phone, work, 1.);
        assert_ne!(nav, moved[0]);
        assert_eq!(tools, moved[1]);
        let phone = rect(-860, 260, 250, 620);
        let moved = layout(prefs, phone, work, 1.);
        assert_eq!((moved[0].rect.left, moved[0].rect.top), (-980, 270));
        prefs[1].step = 3;
        prefs[1].hidden = true;
        assert_eq!(layout(prefs, phone, work, 1.)[0], moved[0]);
        for p in prefs {
            assert_eq!(Choice::read(&p.save()), p);
        }
        assert_eq!(
            Choice::read(&json!({"size":998,"anchor":[true,false,34992,1]})),
            Choice {
                step: 3,
                ..Default::default()
            }
        );
    }
}
