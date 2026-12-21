//! Borderless viewer on one monitor. Keep the ordinary placement outside
//! App so synchronous style/position messages can also see it.
use super::*;

#[derive(Clone, Copy)]
struct Previous {
    normal: WINDOWPLACEMENT,
    style: i32,
}

thread_local! {
    static PREVIOUS: Cell<Option<Previous>> = const { Cell::new(None) };
    static PLACING: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn original() -> Option<WINDOWPLACEMENT> {
    PREVIOUS.get().map(|p| p.normal)
}

fn popup_style(style: i32) -> i32 {
    ((style as u32 & !(WS_OVERLAPPEDWINDOW | WS_MAXIMIZE | WS_MINIMIZE).0)
        | (WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX).0) as i32
}

fn place_monitor(hwnd: HWND, r: RECT) -> bool {
    if PLACING.replace(true) {
        return true;
    }
    let ok = unsafe {
        SetWindowPos(
            hwnd,
            None,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .is_ok()
    };
    PLACING.set(false);
    ok
}

pub fn enter_fullscreen(hwnd: HWND) -> bool {
    if active() || PREVIOUS.get().is_some() || unsafe { IsIconic(hwnd) }.as_bool() {
        return false;
    }
    let Some(display) = bounds(hwnd).and_then(|r| monitor_info(&r)) else {
        return false;
    };
    let Some(normal) = placement(hwnd) else {
        return false;
    };
    history::remember(hwnd);
    unsafe {
        if IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE);
        PREVIOUS.set(Some(Previous { normal, style }));
        // App suspends the saved pin after the style transition succeeds.
        if SetWindowLongW(hwnd, GWL_STYLE, popup_style(style)) == 0
            || !place_monitor(hwnd, display.rcMonitor)
        {
            exit_fullscreen(hwnd);
            return false;
        }
    }
    true
}

pub fn exit_fullscreen(hwnd: HWND) {
    let Some(mut prev) = PREVIOUS.take() else {
        return;
    };
    unsafe {
        // A transport error or Stop may arrive while the user has minimized
        // the viewer to the tray. Do not bring it back over another window.
        let minimized = IsIconic(hwnd).as_bool();
        if minimized {
            if prev.normal.showCmd == SW_SHOWMAXIMIZED.0 as u32 {
                prev.normal.flags |= WPF_RESTORETOMAXIMIZED;
            }
            prev.normal.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
            prev.style |= WS_MINIMIZE.0 as i32;
        }
        if !IsWindowVisible(hwnd).as_bool() {
            prev.normal.showCmd = SW_HIDE.0 as u32;
            prev.style &= !(WS_VISIBLE.0 as i32);
        }
        if let Some(display) = monitor_info(&prev.normal.rcNormalPosition) {
            prev.normal.rcNormalPosition = normal_rect(prev.normal.rcNormalPosition, display);
        }
        SetWindowLongW(hwnd, GWL_STYLE, prev.style);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
        );
        let _ = SetWindowPlacement(hwnd, &prev.normal);
        if minimized {
            MAXIMIZED.set(prev.normal.flags.contains(WPF_RESTORETOMAXIMIZED));
        }
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_SYSCOMMAND if matches!(wp.0 as u32 & 0xfff0, SC_MOVE | SC_SIZE | SC_MAXIMIZE) => {
            Some(LRESULT(0))
        }
        WM_NCCALCSIZE => Some(LRESULT(0)),
        WM_GETMINMAXINFO => Some(LRESULT(0)),
        WM_DPICHANGED if lp.0 != 0 => {
            let suggested = unsafe { *(lp.0 as *const RECT) };
            if let Some(display) = monitor_info(&suggested) {
                place_monitor(hwnd, display.rcMonitor);
            }
            Some(LRESULT(0))
        }
        WM_SIZE | WM_DISPLAYCHANGE => {
            if !PLACING.get()
                && !unsafe { IsIconic(hwnd) }.as_bool()
                && let Some(r) = bounds(hwnd)
                && let Some(display) = monitor_info(&r)
                && r != display.rcMonitor
            {
                place_monitor(hwnd, display.rcMonitor);
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fullscreen_removes_borders_without_changing_visibility_or_child_clipping() {
        let flags = WS_VISIBLE | WS_CLIPCHILDREN;
        assert_eq!(
            popup_style((WS_OVERLAPPEDWINDOW | WS_MAXIMIZE | flags).0 as i32) as u32,
            (WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX | flags).0
        );
        assert_eq!(
            popup_style(WS_OVERLAPPEDWINDOW.0 as i32) as u32,
            (WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX).0
        );
    }

    #[test]
    fn saving_a_fullscreen_view_never_persists_the_monitor_rectangle() {
        let normal = WINDOWPLACEMENT {
            rcNormalPosition: RECT {
                left: -1300,
                top: 200,
                right: -900,
                bottom: 900,
            },
            showCmd: SW_SHOWMAXIMIZED.0 as u32,
            ..Default::default()
        };
        PREVIOUS.set(Some(Previous {
            normal,
            style: WS_OVERLAPPEDWINDOW.0 as i32,
        }));
        let value = save(HWND_MESSAGE);
        PREVIOUS.set(None);
        assert_eq!(value["normal"], json!([-1300, 200, -900, 900]));
        assert_eq!(value["maximized"], true);
    }
}
