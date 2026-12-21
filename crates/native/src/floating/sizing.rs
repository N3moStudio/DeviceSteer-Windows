//! Native Float hit testing and constrained resizing. Cache one starting
//! rectangle per size loop so each step is independent of prior rounding.
use super::*;

#[derive(Clone, Copy)]
struct Drag {
    start: RECT,
    work: RECT,
    scale: f32,
}

thread_local! {
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };
}

pub(super) fn clear() {
    DRAG.set(None);
}

pub(super) fn resize(hwnd: HWND, r: &mut RECT, side: u32, ratio: f32) {
    // WM_SIZING supplies the suggested rectangle before the window moves.
    // Capture the actual bounds only on the first tick, never for a move.
    let drag = DRAG.get().unwrap_or_else(|| {
        let start = bounds(hwnd).unwrap_or(*r);
        let drag = Drag {
            start,
            work: work_area(&start),
            scale: dpi_scale(hwnd),
        };
        DRAG.set(Some(drag));
        drag
    });
    *r = drag.constrain(*r, side, ratio);
}

impl Drag {
    fn constrain(self, proposed: RECT, side: u32, ratio: f32) -> RECT {
        let Self { start, work, scale } = self;
        let left = matches!(side, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT);
        let right = matches!(side, WMSZ_RIGHT | WMSZ_TOPRIGHT | WMSZ_BOTTOMRIGHT);
        let top = matches!(side, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT);
        let bottom = matches!(side, WMSZ_BOTTOM | WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT);
        let width = if left {
            start.right - proposed.left
        } else {
            proposed.right - start.left
        } as f32;
        let height = if top {
            start.bottom - proposed.top
        } else {
            proposed.bottom - start.top
        } as f32;
        let requested = match side {
            WMSZ_LEFT | WMSZ_RIGHT => width / ratio,
            WMSZ_TOP | WMSZ_BOTTOM => height,
            // Use both coordinates of the dragged corner. Project onto the
            // aspect line through the diagonally opposite, fixed corner.
            _ => (width * ratio + height) / (1. + ratio * ratio),
        };

        // Cap growth at the work edge instead of pushing the opposite side.
        // A partially off-screen starting position may still need correcting.
        let available = RECT {
            left: if right { start.left } else { work.left },
            right: if left { start.right } else { work.right },
            top: if bottom { start.top } else { work.top },
            bottom: if top { start.bottom } else { work.bottom },
        };
        let height = requested
            .min(maximum_height(available, ratio))
            .max(minimum_height(ratio, scale))
            .min(maximum_height(work, ratio));
        let (w, h) = dimensions(ratio, height);
        let mut r = centered_rect(start, work, w, h);
        if left || right {
            let x = if left { start.right - w } else { start.left };
            r.left = x.max(work.left).min(work.right - w);
            r.right = r.left + w;
        }
        if top || bottom {
            let y = if top { start.bottom - h } else { start.top };
            r.top = y.max(work.top).min(work.bottom - h);
            r.bottom = r.top + h;
        }
        r
    }
}

pub(super) fn hit_area(x: i32, y: i32, w: i32, h: i32, style: u8, scale: f32) -> u32 {
    if !(0..w).contains(&x) || !(0..h).contains(&y) {
        return HTNOWHERE;
    }
    let dx = x.min(w - 1 - x);
    let dy = y.min(h - 1 - y);
    let edge = (2. * scale).round() as i32;
    let radius = diameter(style, w, h) / 2;
    // Follow the clipped outline instead of consuming a rectangular patch
    // of iOS's status bar. Square corners use only the two thin edge bands.
    let corner = if radius > edge {
        dx < radius
            && dy < radius
            && (radius - dx).pow(2) + (radius - dy).pow(2) >= (radius - edge).pow(2)
    } else {
        dx.min(dy) < edge && dx.max(dy) < 4 * edge
    };
    if corner {
        match (x < w / 2, y < h / 2) {
            (true, true) => HTTOPLEFT,
            (false, true) => HTTOPRIGHT,
            (true, false) => HTBOTTOMLEFT,
            (false, false) => HTBOTTOMRIGHT,
        }
    } else if dx < edge {
        if x < w / 2 { HTLEFT } else { HTRIGHT }
    } else if dy < edge {
        if y < h / 2 { HTTOP } else { HTBOTTOM }
    } else {
        HTCLIENT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn compact_defaults_respect_dpi_saved_sizes_and_reset_about_current_center() {
        let work = rect(-1920, 40, 0, 1080);
        for (scale, long) in [(1., 440), (1.25, 550), (1.5, 624), (2., 624)] {
            let portrait = compact_rect(0.5, None, work, scale);
            assert_eq!(portrait.bottom - portrait.top, long);
            let landscape = compact_rect(2., None, work, scale);
            assert_eq!(landscape.right - landscape.left, long);
            assert_eq!(compact_rect(2., Some(portrait), work, scale), landscape);
        }
        let saved = rect(-500, 110, -100, 910);
        assert_eq!(compact_rect(0.5, Some(saved), work, 1.), saved);
        let reset = compact_at(saved, work, 0.5, 1., None);
        assert_eq!(reset, rect(-410, 290, -190, 730));
        assert_eq!(compact_rect(0.5, Some(reset), work, 1.), reset);
    }

    #[test]
    fn long_edge_drags_cannot_walk_the_center_or_opposite_edge() {
        let start = rect(-900, 300, -660, 780);
        let drag = Drag {
            start,
            work: rect(-1920, 40, 0, 1080),
            scale: 1.,
        };
        for side in [WMSZ_LEFT, WMSZ_RIGHT, WMSZ_TOP, WMSZ_BOTTOM] {
            let mut r = start;
            for delta in (0..110).chain((0..110).rev()) {
                match side {
                    WMSZ_TOP => r.top = start.top - delta,
                    WMSZ_BOTTOM => r.bottom = start.bottom + delta,
                    WMSZ_LEFT => r.left = start.left - delta,
                    WMSZ_RIGHT => r.right = start.right + delta,
                    _ => unreachable!(),
                }
                r = drag.constrain(r, side, 0.5);
                if matches!(side, WMSZ_TOP | WMSZ_BOTTOM) {
                    assert!((r.left + r.right - start.left - start.right).abs() <= 1);
                    assert_eq!(r.top, start.top - if side == WMSZ_TOP { delta } else { 0 });
                    assert_eq!(
                        r.bottom,
                        start.bottom + if side == WMSZ_BOTTOM { delta } else { 0 }
                    );
                } else {
                    assert!((r.top + r.bottom - start.top - start.bottom).abs() <= 1);
                    assert_eq!(
                        r.left,
                        start.left - if side == WMSZ_LEFT { delta } else { 0 }
                    );
                    assert_eq!(
                        r.right,
                        start.right + if side == WMSZ_RIGHT { delta } else { 0 }
                    );
                }
            }
            assert_eq!(r, start);
            assert_eq!(compact_rect(0.5, Some(r), drag.work, 1.), r);
        }
    }

    #[test]
    fn corners_hold_the_opposite_point_even_beyond_work_bounds() {
        let work = rect(-1920, 40, 0, 1080);
        for ratio in [1320. / 2868., 1., 2868. / 1320.] {
            for scale in [1., 1.25, 1.5, 2.] {
                let start = compact_rect(ratio, None, work, scale);
                let drag = Drag { start, work, scale };
                for (side, left, top) in [
                    (WMSZ_TOPLEFT, true, true),
                    (WMSZ_TOPRIGHT, false, true),
                    (WMSZ_BOTTOMLEFT, true, false),
                    (WMSZ_BOTTOMRIGHT, false, false),
                ] {
                    for delta in [-900, -20, 0, 5, 41, 9_000] {
                        let requested = rect(
                            start.left - delta,
                            start.top - delta,
                            start.right + delta,
                            start.bottom + delta,
                        );
                        let r = drag.constrain(requested, side, ratio);
                        assert!(r.left >= work.left && r.top >= work.top);
                        assert!(r.right <= work.right && r.bottom <= work.bottom);
                        assert_eq!(
                            if left { r.right } else { r.left },
                            if left { start.right } else { start.left }
                        );
                        assert_eq!(
                            if top { r.bottom } else { r.top },
                            if top { start.bottom } else { start.top }
                        );
                        let error = (r.right - r.left) as f32 - ratio * (r.bottom - r.top) as f32;
                        assert!(error.abs() <= 0.51 * ratio.max(1.));
                        assert_eq!(compact_rect(ratio, Some(r), work, scale), r);
                    }
                }
            }
        }
    }

    #[test]
    fn phone_receives_status_bar_swipes_except_on_the_thin_resize_outline() {
        for style in [0, 1, 2] {
            for scale in [1., 1.25, 1.5, 2.] {
                let w = (200_f32 * scale).round() as i32;
                let h = (440_f32 * scale).round() as i32;
                let hit = |x, y| hit_area(x, y, w, h, style, scale);
                for x in [w / 10, w / 5, w / 2, 4 * w / 5, 9 * w / 10] {
                    assert_eq!(hit(x, h / 50), HTCLIENT);
                }
                assert_eq!(hit(w / 2, 0), HTTOP);
                assert_eq!(hit(w / 2, h - 1), HTBOTTOM);
                assert_eq!(hit(0, h / 2), HTLEFT);
                assert_eq!(hit(w - 1, h / 2), HTRIGHT);
                let corner = (diameter(style, w, h) as f32 * 0.147).ceil() as i32;
                assert_eq!(hit(corner, corner), HTTOPLEFT);
                assert_eq!(hit(w - 1 - corner, corner), HTTOPRIGHT);
                assert_eq!(hit(corner, h - 1 - corner), HTBOTTOMLEFT);
                assert_eq!(hit(w - 1 - corner, h - 1 - corner), HTBOTTOMRIGHT);
                assert_eq!(hit(-100_000, 0), HTNOWHERE);
            }
        }
    }
}
