//! First-use sizing and the explicit Fit command respect the taskbar, window
//! frame, and monitor DPI. Dragging an edge remains completely unconstrained.
use super::*;
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;

fn fitted(bounds: RECT, work: RECT, scale: f32, chrome: (i32, i32), ratio: f32) -> RECT {
    let aw = work.right - work.left;
    let ah = work.bottom - work.top;
    let height = (bounds.bottom - bounds.top)
        .max((595. * scale) as i32 + chrome.1)
        .min(ah);
    let picture = (height - chrome.1) as f32 - 86. * scale;
    let width = ((picture * ratio.clamp(0.32, 3.) + 271. * scale).round() as i32 + chrome.0)
        .max((456. * scale) as i32 + chrome.0)
        .min(aw);
    let left = (bounds.left + (bounds.right - bounds.left - width) / 2)
        .clamp(work.left, work.right - width);
    let top = bounds.top.clamp(work.top, work.bottom - height);
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

pub fn fit_workspace(hwnd: HWND, ratio: f32) -> bool {
    let Some(r) = bounds(hwnd) else {
        return false;
    };
    let Some(info) = monitor_info(&r) else {
        return false;
    };
    unsafe {
        if IsIconic(hwnd).as_bool() || active() {
            return false;
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        let mut frame = RECT::default();
        if AdjustWindowRectExForDpi(
            &mut frame,
            WS_OVERLAPPEDWINDOW,
            false,
            WINDOW_EX_STYLE::default(),
            dpi,
        )
        .is_err()
        {
            return false;
        }
        let dest = fitted(
            r,
            info.rcWork,
            dpi as f32 / 96.,
            (frame.right - frame.left, frame.bottom - frame.top),
            ratio,
        );
        if IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        SetWindowPos(
            hwnd,
            None,
            dest.left,
            dest.top,
            dest.right - dest.left,
            dest.bottom - dest.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fit_keeps_phone_and_panel_inside_the_work_area() {
        for scale in [1., 1.25, 1.5, 2.] {
            let work = RECT {
                left: -1920,
                top: 42,
                right: 0,
                bottom: 1070,
            };
            for ratio in [0.46, 2.17] {
                let r = fitted(
                    RECT {
                        left: -690,
                        top: 180,
                        right: -80,
                        bottom: 1020,
                    },
                    work,
                    scale,
                    (18, 50),
                    ratio,
                );
                assert!(
                    r.left >= work.left
                        && r.right <= work.right
                        && r.top >= work.top
                        && r.bottom <= work.bottom
                );
                let width = (r.right - r.left - 18) as f32;
                assert!(width >= 448. * scale);
                if ratio < 1. {
                    assert!(width <= 950.);
                }
            }
        }
    }
}
