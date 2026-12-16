//! Temporary Study layout and work-area snapping for the viewer window.
//! Position changes can reenter the window procedure. Keep a copy of the
//! user's previous pin and suspend layout writes until the transition ends.
use super::*;
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};

#[derive(Clone, Copy)]
struct Previous {
    phone_only: Option<RECT>,
    pin: bool,
    scale: f32,
}

thread_local! {
    static PREVIOUS: Cell<Option<Previous>> = const { Cell::new(None) };
    static FRAME: Cell<Option<RECT>> = const { Cell::new(None) };
}

pub(super) fn temporary() -> bool {
    PREVIOUS.get().is_some()
}

pub(super) fn saved_pin(hwnd: HWND) -> bool {
    PREVIOUS.get().map_or_else(|| pinned(hwnd), |p| p.pin)
}

// Keep the phone near the lower-right corner but clear of the taskbar.
// Size the longer edge in logical pixels, then fit even a rotated display.
pub(super) fn study_rect(work: RECT, ratio: f32, scale: f32) -> RECT {
    let height = (420. * scale / ratio.max(1.))
        .max(minimum_height(ratio, scale))
        .min(maximum_height(work, ratio));
    let (w, h) = dimensions(ratio, height);
    let inset = (14. * scale).round() as i32;
    let left = (work.right - inset - w).max(work.left);
    let top = (work.bottom - inset - h).max(work.top);
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

pub fn begin_study(hwnd: HWND, aspect: f32) -> bool {
    if temporary() || unsafe { IsIconic(hwnd) }.as_bool() {
        return false;
    }
    let Some(reference) = bounds(hwnd) else {
        return false;
    };
    history::remember(hwnd);
    let scale = dpi_scale(hwnd);
    PREVIOUS.set(Some(Previous {
        phone_only: active().then_some(reference),
        pin: pinned(hwnd),
        scale,
    }));
    let entered = if let Some(f) = FLOAT.get() {
        place(hwnd, f.ratio, reference, true, scale)
    } else {
        toggle(hwnd, aspect);
        active()
    };
    if entered {
        set_pinned(hwnd, true);
        if pinned(hwnd) {
            return true;
        }
    }
    end_study(hwnd, false);
    false
}

// Full viewer always goes back to the framed window, even if Study was
// entered from Phone only. Toggling Study itself returns to the exact view.
pub fn end_study(hwnd: HWND, full: bool) {
    let Some(previous) = PREVIOUS.get() else {
        return;
    };
    set_pinned(hwnd, previous.pin);
    let restored_phone = !full
        && !unsafe { IsIconic(hwnd) }.as_bool()
        && previous
            .phone_only
            .zip(FLOAT.get())
            .is_some_and(|(reference, f)| place(hwnd, f.ratio, reference, false, previous.scale));
    if !restored_phone {
        restore(hwnd);
    }
    PREVIOUS.set(None);
    if restored_phone && let Some(r) = bounds(hwnd) {
        COMPACT.set(Some(r));
    }
}

// DWM includes an invisible resize band in a regular window's bounds. Align
// the painted frame, not that band. Read DWM at most once per drag and DPI.
fn frame(hwnd: HWND) -> RECT {
    if active() {
        return RECT::default();
    }
    if let Some(frame) = FRAME.get() {
        return frame;
    }
    let mut visible = RECT::default();
    let mut frame = RECT::default();
    if let Some(outer) = bounds(hwnd)
        && unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&raw mut visible).cast(),
                size_of::<RECT>() as u32,
            )
            .is_ok()
        }
        && visible.right > visible.left
        && visible.bottom > visible.top
    {
        let band = (32. * dpi_scale(hwnd)).round() as i32;
        frame = RECT {
            left: (visible.left - outer.left).clamp(0, band),
            top: (visible.top - outer.top).clamp(0, band),
            right: (outer.right - visible.right).clamp(0, band),
            bottom: (outer.bottom - visible.bottom).clamp(0, band),
        };
    }
    FRAME.set(Some(frame));
    frame
}

pub(super) fn reset_frame() {
    FRAME.set(None);
}

fn magnet(r: &mut RECT, work: RECT, frame: RECT, scale: f32) -> bool {
    let threshold = (12. * scale).round() as i32;
    let shift = |first: i32, last: i32| {
        let closer = if first.abs() <= last.abs() {
            first
        } else {
            last
        };
        if closer.abs() <= threshold { closer } else { 0 }
    };
    let dx = shift(
        work.left - (r.left + frame.left),
        work.right - (r.right - frame.right),
    );
    let dy = shift(
        work.top - (r.top + frame.top),
        work.bottom - (r.bottom - frame.bottom),
    );
    r.left += dx;
    r.right += dx;
    r.top += dy;
    r.bottom += dy;
    dx != 0 || dy != 0
}

/// Called by the viewer only for WM_MOVING. Windows supplies a writable
/// rectangle in screen coordinates. Hold Shift to bypass a magnet.
pub fn snap(hwnd: HWND, lp: LPARAM) -> bool {
    if lp.0 == 0
        || unsafe {
            GetKeyState(VK_SHIFT.0 as i32) < 0
                || IsIconic(hwnd).as_bool()
                || IsZoomed(hwnd).as_bool()
        }
    {
        return false;
    }
    let r = unsafe { &mut *(lp.0 as *mut RECT) };
    let Some(info) = monitor_info(r) else {
        return false;
    };
    magnet(r, info.rcWork, frame(hwnd), dpi_scale(hwnd))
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
    fn magnets_follow_offset_work_areas_and_independent_dpi_scaled_axes() {
        let work = rect(-1920, 40, 0, 1040);
        let mut phone = rect(-1911, 23, -1511, 823);
        assert!(magnet(&mut phone, work, RECT::default(), 1.));
        assert_eq!(phone, rect(-1920, 23, -1520, 823));
        assert!(magnet(&mut phone, work, RECT::default(), 1.5));
        assert_eq!(phone, rect(-1920, 40, -1520, 840));
        let mut phone = rect(-391, 229, 9, 1029);
        assert!(magnet(&mut phone, work, RECT::default(), 1.));
        assert_eq!(phone, rect(-400, 240, 0, 1040));
        assert!(!magnet(&mut phone, work, RECT::default(), 1.));
        let mut center = rect(-1013, 53, -313, 709);
        assert!(!magnet(&mut center, work, RECT::default(), 1.));
        assert_eq!(center, rect(-1013, 53, -313, 709));
    }

    #[test]
    fn magnets_align_visible_windows_borders_and_choose_the_closer_edge() {
        let work = rect(48, 0, 1920, 1040);
        let invisible = rect(8, 0, 8, 8);
        let mut viewer = rect(46, 4, 1926, 720);
        assert!(magnet(&mut viewer, work, invisible, 1.));
        // Right edge is 2px from the work area and left is 6px away.
        assert_eq!(viewer, rect(48, 0, 1928, 716));
        let mut viewer = rect(47, 300, 747, 1057);
        assert!(magnet(&mut viewer, work, invisible, 1.));
        assert_eq!(viewer, rect(40, 291, 740, 1048));
    }

    #[test]
    fn study_keeps_the_entire_phone_visible_in_each_orientation() {
        let work = rect(-1920, -1080, 0, -40);
        assert_eq!(study_rect(work, 0.5, 1.), rect(-224, -474, -14, -54));
        assert_eq!(study_rect(work, 2., 1.), rect(-434, -264, -14, -54));
        for work in [work, rect(1600, 20, 2100, 430), rect(33, 70, 437, 642)] {
            for scale in [1., 1.25, 1.5, 2.5] {
                for ratio in [1320. / 2868., 1., 2868. / 1320.] {
                    let r = study_rect(work, ratio, scale);
                    assert!(r.left >= work.left && r.right <= work.right);
                    assert!(r.top >= work.top && r.bottom <= work.bottom);
                    assert!(r.right > r.left && r.bottom > r.top);
                    let error = (r.right - r.left) as f32 - ratio * (r.bottom - r.top) as f32;
                    assert!(error.abs() <= 0.51 * ratio.max(1.));
                }
            }
        }
    }

    #[test]
    fn saving_temporary_study_layout_preserves_prior_pin_and_both_placements() {
        let hwnd = HWND::default();
        let compact = rect(30, 60, 320, 640);
        let full = rect(150, 180, 700, 900);
        let previous_compact = COMPACT.replace(Some(compact));
        let previous_float = FLOAT.replace(Some(Floating {
            placement: WINDOWPLACEMENT {
                rcNormalPosition: full,
                showCmd: SW_SHOWMAXIMIZED.0 as u32,
                ..Default::default()
            },
            style: 0,
            ratio: 0.5,
            region_size: (150, 300),
        }));
        for pin in [false, true] {
            PREVIOUS.set(Some(Previous {
                phone_only: Some(compact),
                pin,
                scale: 1.,
            }));
            let _ = message(hwnd, WM_WINDOWPOSCHANGED, WPARAM(0), LPARAM(0));
            let settings = save(hwnd);
            assert_eq!(settings["alwaysOnTop"], pin);
            assert_eq!(settings["maximized"], true);
            assert_eq!(read_rect(&settings["normal"]), Some(full));
            assert_eq!(read_rect(&settings["compact"]), Some(compact));
        }
        FLOAT.set(previous_float);
        COMPACT.set(previous_compact);
        PREVIOUS.set(None);
    }
}
