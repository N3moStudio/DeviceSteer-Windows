//! Place each sidebar beside the phone once, then keep it on the desktop.
//! Physical screen coordinates belong to each sidebar's monitor. Moving
//! the viewer to another display must never change either sidebar's scale.
use super::{rail_style::Rail, *};
use serde_json::{Value, json};

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub(super) struct Choice {
    pub hidden: bool,
    pub step: i32,
    desktop: Option<(i32, i32)>,
    // Read Preview 27 offsets once, when this sidebar first becomes visible.
    anchor: Option<(bool, bool, i32, i32)>,
}

impl Choice {
    pub(super) fn read(v: &Value) -> Self {
        let mut out = Self {
            hidden: v["hidden"] == true,
            step: v["size"].as_i64().unwrap_or(0).clamp(-2, 3) as i32,
            ..Self::default()
        };
        if let Ok((x, y)) = serde_json::from_value::<(i32, i32)>(v["desktop"].clone())
            && x.unsigned_abs() <= 1_000_000
            && y.unsigned_abs() <= 1_000_000
        {
            out.desktop = Some((x, y));
        } else if let Ok((right, bottom, x, y)) =
            serde_json::from_value::<(bool, bool, i16, i16)>(v["anchor"].clone())
        {
            out.anchor = Some((right, bottom, x.into(), y.into()));
        }
        out
    }
    pub(super) fn save(self) -> Value {
        json!({"hidden":self.hidden,"size":self.step,"desktop":self.desktop,"anchor":self.anchor})
    }
    pub(super) fn move_to(&mut self, x: i32, y: i32) {
        self.desktop = Some((x, y));
        self.anchor = None;
    }
    pub(super) fn reset_position(&mut self) {
        self.desktop = None;
        self.anchor = None;
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Display {
    pub work: RECT,
    pub dpi: f32,
}

impl Display {
    fn size(self, i: usize, step: i32) -> (f32, i32, i32) {
        let rail = RAILS[i];
        let scale = (self.dpi * (1. + 0.125 * step as f32))
            .min((self.work.bottom - self.work.top) as f32 / rail.height())
            .min((self.work.right - self.work.left) as f32 / rail.width());
        (
            scale,
            (scale * rail.width()).round() as i32,
            (scale * rail.height()).round() as i32,
        )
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

// Only unplaced sidebars use the phone to choose their starting point.
fn initial(prefs: &[Choice; 2], phone: RECT, display: Display) -> [Place; 2] {
    let Display { work, dpi } = display;
    let gap = (10. * dpi).round() as i32;
    let sizes = std::array::from_fn::<_, 2, _>(|i| display.size(i, prefs[i].step));
    let max_width = sizes[0].1.max(sizes[1].1);
    let right = phone.right + gap + max_width <= work.right
        || phone.left - work.left < work.right - phone.right;
    let combined = sizes[0].2 + gap + sizes[1].2;
    let pair = prefs
        .iter()
        .all(|p| !p.hidden && p.anchor.is_none() && p.desktop.is_none())
        && combined <= work.bottom - work.top;
    let top = (phone.top + ((phone.bottom - phone.top - combined) / 2).min(0))
        .clamp(work.top, (work.bottom - combined).max(work.top));
    std::array::from_fn(|i| {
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
    })
}

// Never push the untouched sidebar when its neighbor is dragged, enlarged
// or restored. Try nearby free space on the edited sidebar's own monitor.
fn separate(a: RECT, b: RECT, display: Display, avoid: Option<RECT>) -> RECT {
    if !touches(a, b) {
        return a;
    }
    let gap = (10. * display.dpi).round() as i32;
    let w = a.right - a.left;
    let h = a.bottom - a.top;
    let mut choices = [
        (a.left, b.top - gap - h),
        (a.left, b.bottom + gap),
        (b.left - gap - w, a.top),
        (b.right + gap, a.top),
        (a.left, a.top),
        (a.left, a.top),
    ];
    if let Some(phone) = avoid {
        choices[4] = (phone.left - gap - w, a.top);
        choices[5] = (phone.right + gap, a.top);
    }
    choices
        .into_iter()
        .map(|(x, y)| placed(x, y, w, h, display.work))
        .filter(|&r| !touches(r, b))
        .min_by_key(|&r| {
            (
                avoid.is_some_and(|phone| touches(r, phone)),
                (a.left - r.left).abs() + (a.top - r.top).abs(),
            )
        })
        .unwrap_or(a)
}

pub(super) fn controls(
    prefs: &mut [Choice; 2],
    phone: RECT,
    home: Display,
    at: impl Fn(i32, i32) -> Option<Display>,
    edited: Option<usize>,
) -> [Option<Place>; 2] {
    let fresh = prefs.map(|p| !p.hidden && p.desktop.is_none());
    let defaults = fresh.contains(&true).then(|| initial(prefs, phone, home));
    let mut displays = [home; 2];
    let mut bars = std::array::from_fn(|i| {
        let p = prefs[i];
        if p.hidden {
            return None;
        }
        let Some((x, y)) = p.desktop else {
            return defaults.map(|pair| pair[i]);
        };
        let display = at(x, y).unwrap_or(home);
        displays[i] = display;
        let (scale, w, h) = display.size(i, p.step);
        Some(Place {
            rect: placed(x, y, w, h, display.work),
            scale,
        })
    });
    if let [Some(a), Some(b)] = bars
        && touches(a.rect, b.rect)
    {
        let i = edited.unwrap_or_else(|| match fresh {
            [true, false] => 0,
            [true, true] if prefs[1].anchor.is_some() && prefs[0].anchor.is_none() => 0,
            _ => 1,
        });
        let pair = [a, b];
        let rect = separate(
            pair[i].rect,
            pair[1 - i].rect,
            displays[i],
            fresh[i].then_some(phone),
        );
        bars[i] = Some(Place { rect, ..pair[i] });
    }
    for (i, bar) in bars.iter().enumerate() {
        // A disconnected monitor only clamps the live window temporarily.
        // Keep the saved origin so reconnecting the monitor restores it.
        if (fresh[i] || edited == Some(i))
            && let Some(bar) = bar
        {
            prefs[i].move_to(bar.rect.left, bar.rect.top);
        }
    }
    bars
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
    fn single(prefs: &mut [Choice; 2], phone: RECT, work: RECT, dpi: f32) -> [Option<Place>; 2] {
        let display = Display { work, dpi };
        controls(prefs, phone, display, |_, _| Some(display), None)
    }

    #[test]
    fn float_creates_only_the_selected_side_rails() {
        let work = rect(-1366, 25, 1366, 700);
        for phone in [
            rect(-720, 130, 188, 405),
            rect(-1366, 25, 350, 700),
            rect(-225, 320, 225, 405),
        ] {
            for dpi in [1., 1.25, 1.5, 2., 3.] {
                for hidden in [[true, true], [true, false], [false, true], [false, false]] {
                    let mut prefs = hidden.map(|hidden| Choice {
                        hidden,
                        ..Default::default()
                    });
                    let [nav, tools] = single(&mut prefs, phone, work, dpi);
                    assert_eq!([nav.is_none(), tools.is_none()], hidden);
                    for rail in [nav, tools].into_iter().flatten() {
                        assert!(!touches(rail.rect, phone));
                    }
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
                    let [a, b] = single(
                        &mut [Choice {
                            step,
                            ..Default::default()
                        }; 2],
                        phone,
                        work,
                        dpi,
                    )
                    .map(Option::unwrap);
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
    fn even_untouched_sidebars_ignore_phone_drag_resize_and_rotation() {
        let work = rect(0, 0, 1600, 900);
        let mut prefs = [Choice::default(); 2];
        let start = single(&mut prefs, rect(500, 80, 240, 540), work, 1.25);
        for phone in [
            rect(0, 0, 280, 610),
            rect(920, 65, 380, 825),
            rect(10, 600, 600, 280),
            rect(600, 40, 420, 800),
        ] {
            assert_eq!(single(&mut prefs, phone, work, 1.25), start);
        }
        let mut restored = prefs.map(|p| Choice::read(&p.save()));
        assert_eq!(
            single(&mut restored, rect(50, 320, 160, 350), work, 1.25),
            start
        );
    }
    #[test]
    fn legacy_offset_migrates_once_and_can_be_recalled_without_resizing() {
        let work = rect(-1920, 0, 1920, 1080);
        let phone = rect(-920, 200, 250, 620);
        let mut prefs = [
            Choice::read(&json!({"size":2,"anchor":[true,false,37,10]})),
            Choice::default(),
        ];
        let before = single(&mut prefs, phone, work, 1.);
        let nav = before[0].unwrap();
        assert_eq!((nav.rect.left, nav.rect.top), (-633, 210));
        assert_eq!(nav.scale, 1.25);
        assert!(prefs[0].anchor.is_none());
        let other = rect(-860, 260, 250, 620);
        assert_eq!(single(&mut prefs, other, work, 1.), before);
        prefs[0].reset_position();
        let after = single(&mut prefs, other, work, 1.);
        assert_ne!(after[0], before[0]);
        assert_eq!(after[0].unwrap().scale, nav.scale);
        assert_eq!(after[1], before[1]);
        assert_eq!(
            Choice::read(
                &json!({"size":998,"anchor":[true,false,34992,1],"desktop":[2147483647,1]})
            ),
            Choice {
                step: 3,
                ..Default::default()
            }
        );
    }
    #[test]
    fn resizing_dragging_and_toggling_one_sidebar_leaves_the_other_alone() {
        let display = Display {
            work: rect(0, 0, 1600, 900),
            dpi: 1.25,
        };
        let phone = rect(420, 240, 250, 550);
        for i in 0..2 {
            let mut prefs = [Choice::default(); 2];
            let layout =
                |p: &mut [Choice; 2]| controls(p, phone, display, |_, _| Some(display), Some(i));
            let before = layout(&mut prefs);
            let other = before[1 - i].unwrap();
            prefs[i].move_to(other.rect.left, other.rect.top);
            prefs[i].step = 3;
            let moved = layout(&mut prefs);
            assert!(!touches(other.rect, moved[i].unwrap().rect));
            assert_eq!(moved[1 - i], Some(other));
            prefs[i].hidden = true;
            let hidden = layout(&mut prefs);
            assert!(hidden[i].is_none());
            assert_eq!(hidden[1 - i], Some(other));
            prefs[i].hidden = false;
            assert_eq!(layout(&mut prefs), moved);
        }
    }
    #[test]
    fn each_bar_uses_its_own_monitor_and_recovers_after_unplugging() {
        let left = Display {
            work: rect(-1920, 0, 1920, 1040),
            dpi: 1.5,
        };
        let right = Display {
            work: rect(0, 0, 1280, 675),
            dpi: 1.,
        };
        let at = |x, _| Some(if x < 0 { left } else { right });
        let mut prefs = [Choice::default(); 2];
        prefs[0].move_to(-1260, 130);
        prefs[1].move_to(460, 545);
        let first = controls(&mut prefs, rect(-800, 180, 220, 480), left, at, None);
        assert_eq!(first[0].unwrap().scale, 1.5);
        assert_eq!(first[1].unwrap().scale, 1.);
        let phone = rect(20, 75, 155, 340);
        assert_eq!(controls(&mut prefs, phone, right, at, None), first);
        let unplugged = controls(&mut prefs, phone, right, |_, _| Some(right), None);
        assert_eq!(unplugged[0].unwrap().rect.left, 0);
        assert_eq!(unplugged[1], first[1]);
        assert_eq!(controls(&mut prefs, phone, right, at, None), first);
    }
}
