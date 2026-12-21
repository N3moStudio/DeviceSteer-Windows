//! A single HWND switches between the normal viewer and a borderless phone.
//! Win32 sends nested messages synchronously during style, region and placement
//! changes. Copy state out of the Cell before calling Win32, independently of App.
use serde_json::{Value, json};
use std::cell::Cell;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
mod fullscreen;
mod history;
mod sizing;
mod study;
mod workspace;
pub use fullscreen::{enter_fullscreen, exit_fullscreen};
pub use history::select_phone;
pub use study::{begin_study, end_study, snap};
pub use workspace::fit_workspace;

#[derive(Clone, Copy)]
struct Floating {
    placement: WINDOWPLACEMENT,
    style: i32,
    ratio: f32,
    region_size: (i32, i32),
}

thread_local! {
    static CORNERS: Cell<u8> = const { Cell::new(1) };
    static FLOAT: Cell<Option<Floating>> = const { Cell::new(None) };
    static COMPACT: Cell<Option<RECT>> = const { Cell::new(None) };
    // Keep the requested pin separate from the actual z-order while
    // pairing, covering a display, or returning from a background window.
    static SUSPENDED_PIN: Cell<Option<bool>> = const { Cell::new(None) };
    static MAXIMIZED: Cell<bool> = const { Cell::new(false) };
}

pub fn active() -> bool {
    FLOAT.get().is_some()
}

fn bounds(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    Some(r)
}

fn placement(hwnd: HWND) -> Option<WINDOWPLACEMENT> {
    let mut p = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe { GetWindowPlacement(hwnd, &mut p) }.ok()?;
    Some(p)
}

fn monitor_info(r: &RECT) -> Option<MONITORINFO> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromRect(r, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info)
            .as_bool()
            .then_some(info)
    }
}

fn work_area(r: &RECT) -> RECT {
    monitor_info(r).map_or(*r, |info| info.rcWork)
}

fn read_rect(value: &Value) -> Option<RECT> {
    // Win32's virtual screen coordinates fit signed 16-bit values. Reject
    // malformed settings before doing arithmetic or passing them to USER32.
    let [left, top, right, bottom] = serde_json::from_value::<[i16; 4]>(value.clone()).ok()?;
    (right > left && bottom > top).then_some(RECT {
        left: left.into(),
        top: top.into(),
        right: right.into(),
        bottom: bottom.into(),
    })
}

fn normal_rect(r: RECT, monitor: MONITORINFO) -> RECT {
    // WINDOWPLACEMENT uses workspace coordinates for our overlapped window.
    // A taskbar on the top or left changes the origin of screen coordinates.
    let area = monitor.rcWork;
    let origin = monitor.rcMonitor;
    let max_w = area.right - area.left;
    let max_h = area.bottom - area.top;
    let w = (r.right - r.left).min(max_w);
    let h = (r.bottom - r.top).min(max_h);
    let left = r.left.clamp(origin.left, origin.left + max_w - w);
    let top = r.top.clamp(origin.top, origin.top + max_h - h);
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

// The same HWND owns both views. Never repin just because the user changed
// layouts. Earlier releases saved two implicit default-on flags, so only an
// explicit choice in this version opts the window into staying on top.
fn saved_pin(settings: &Value) -> bool {
    settings["alwaysOnTop"] == true
}

pub fn load(hwnd: HWND, settings: &Value) {
    history::load(&settings["layouts"]);
    COMPACT.set(read_rect(&settings["compact"]));
    set_pinned(hwnd, saved_pin(settings));
    if let Some(r) = read_rect(&settings["normal"])
        && let Some(monitor) = monitor_info(&r)
        && let Some(mut p) = placement(hwnd)
    {
        p.rcNormalPosition = normal_rect(r, monitor);
        p.showCmd = if settings["maximized"] == true {
            SW_SHOWMAXIMIZED
        } else {
            SW_SHOWNORMAL
        }
        .0 as u32;
        unsafe {
            let _ = SetWindowPlacement(hwnd, &p);
        }
    }
}

fn maximized(p: WINDOWPLACEMENT) -> bool {
    p.showCmd == SW_SHOWMAXIMIZED.0 as u32
        || (p.showCmd == SW_SHOWMINIMIZED.0 as u32 && MAXIMIZED.get())
}

pub fn save(hwnd: HWND) -> Value {
    history::remember(hwnd);
    let normal = fullscreen::original()
        .or_else(|| FLOAT.get().map(|f| f.placement))
        .or_else(|| placement(hwnd));
    let coords = |r: RECT| [r.left, r.top, r.right, r.bottom];
    json!({
        "normal": normal.map(|p| coords(p.rcNormalPosition)),
        "maximized": normal.is_some_and(maximized),
        "compact": COMPACT.get().map(coords),
        "alwaysOnTop": study::saved_pin(hwnd),
        "layouts": history::save(),
    })
}

fn dpi_scale(hwnd: HWND) -> f32 {
    (unsafe { GetDpiForWindow(hwnd) } as f32 / 96.).max(1.)
}

pub fn pinned(hwnd: HWND) -> bool {
    SUSPENDED_PIN.get().unwrap_or_else(|| topmost(hwnd))
}

fn topmost(hwnd: HWND) -> bool {
    unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
}

pub fn set_pinned(hwnd: HWND, on: bool) {
    if SUSPENDED_PIN.get().is_some() {
        SUSPENDED_PIN.set(Some(on));
        return;
    }
    apply_topmost(hwnd, on);
}

// A pairing completion or disconnect must never raise the window over
// another app. Restore an explicit pin only on a foreground normal view.
pub fn sync_pin(hwnd: HWND, restricted: bool, foreground: bool) {
    if restricted {
        if SUSPENDED_PIN.get().is_none() {
            SUSPENDED_PIN.set(Some(topmost(hwnd)));
        }
        apply_topmost(hwnd, false);
    } else if foreground && let Some(on) = SUSPENDED_PIN.take() {
        apply_topmost(hwnd, on);
    }
}

fn apply_topmost(hwnd: HWND, on: bool) {
    if on == topmost(hwnd) {
        return;
    }
    unsafe {
        let order = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = SetWindowPos(
            hwnd,
            Some(order),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
    }
}

// Round the short side last, keeping both orientations within the monitor.
fn dimensions(ratio: f32, height: f32) -> (i32, i32) {
    if ratio > 1. {
        let w = (height * ratio).round() as i32;
        (w, (w as f32 / ratio).round() as i32)
    } else {
        let h = height.round() as i32;
        ((h as f32 * ratio).round() as i32, h)
    }
}

fn minimum_height(ratio: f32, scale: f32) -> f32 {
    scale * 90_f32.max(140. / ratio)
}

fn maximum_height(work: RECT, ratio: f32) -> f32 {
    ((work.right - work.left) as f32 / ratio).min((work.bottom - work.top) as f32)
}

// Retain the user's long side and center across rotation and view changes. Center on
// first use or when the original monitor has been disconnected.
fn compact_rect(ratio: f32, reference: Option<RECT>, work: RECT, scale: f32) -> RECT {
    let preferred = reference.map(|r| (r.right - r.left).max(r.bottom - r.top) as f32);
    let anchor = reference
        .filter(|r| {
            r.left < work.right && r.right > work.left && r.top < work.bottom && r.bottom > work.top
        })
        .unwrap_or(work);
    compact_at(anchor, work, ratio, scale, preferred)
}

fn compact_at(anchor: RECT, work: RECT, ratio: f32, scale: f32, preferred: Option<f32>) -> RECT {
    let long_side =
        preferred.unwrap_or_else(|| (440. * scale).min(0.60 * (work.bottom - work.top) as f32));
    let height = (long_side / ratio.max(1.))
        .max(minimum_height(ratio, scale))
        .min(maximum_height(work, ratio));
    let (w, h) = dimensions(ratio, height);
    centered_rect(anchor, work, w, h)
}

fn centered_rect(anchor: RECT, work: RECT, w: i32, h: i32) -> RECT {
    let left = (anchor.left + (anchor.right - anchor.left - w) / 2)
        .max(work.left)
        .min(work.right - w);
    let top = (anchor.top + (anchor.bottom - anchor.top - h) / 2)
        .max(work.top)
        .min(work.bottom - h);
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn place(hwnd: HWND, ratio: f32, reference: RECT, entering: bool, scale: f32) -> bool {
    let r = if entering && study::temporary() {
        study::study_rect(work_area(&reference), ratio, scale)
    } else {
        let saved = if entering {
            history::compact(hwnd, reference)
        } else {
            Some(reference)
        };
        let work = work_area(saved.as_ref().unwrap_or(&reference));
        compact_rect(ratio, saved, work, scale)
    };
    set_rect(hwnd, r, entering)
}

fn set_rect(hwnd: HWND, r: RECT, entering: bool) -> bool {
    let mut flags = SWP_NOACTIVATE | SWP_NOZORDER;
    if entering {
        flags |= SWP_FRAMECHANGED;
    }
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            flags,
        )
        .is_ok()
    }
}

/// Reset only this phone on its current display. Leave its center, the rails,
/// and any other saved layouts alone.
pub fn reset_float_size(hwnd: HWND) -> bool {
    let Some(f) = FLOAT.get() else { return false };
    if study::temporary() || unsafe { IsIconic(hwnd) }.as_bool() {
        return false;
    }
    let Some(anchor) = bounds(hwnd) else {
        return false;
    };
    let work = work_area(&anchor);
    let r = compact_at(anchor, work, f.ratio, dpi_scale(hwnd), None);
    if !set_rect(hwnd, r, false) {
        return false;
    }
    history::remember(hwnd);
    true
}

pub fn toggle(hwnd: HWND, aspect: f32) {
    if fullscreen::original().is_some() {
        return;
    }
    if active() {
        restore(hwnd);
        return;
    }
    let Some(original) = bounds(hwnd) else { return };
    let Some(placement) = placement(hwnd) else {
        return;
    };
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return;
        }
        history::remember(hwnd);
        let scale = dpi_scale(hwnd);
        if IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE);
        let ratio = if aspect.is_finite() && aspect > 0. {
            aspect
        } else {
            0.46
        };
        FLOAT.set(Some(Floating {
            placement,
            style,
            ratio,
            region_size: (0, 0),
        }));
        // Keep the native size loop and system menu, remove caption and maximize.
        let popup = (style as u32 & !(WS_CAPTION | WS_MAXIMIZEBOX).0) | WS_POPUP.0;
        SetWindowLongW(hwnd, GWL_STYLE, popup as i32);
        if !place(hwnd, ratio, original, true, scale) {
            restore(hwnd);
        }
    }
}

pub fn restore(hwnd: HWND) {
    if active() {
        history::remember(hwnd);
    }
    let Some(mut f) = FLOAT.take() else { return };
    sizing::clear();
    unsafe {
        // A stream can end while minimized. Preserve the minimized state,
        // previous bounds and restore-to-maximized flag.
        let minimized = IsIconic(hwnd).as_bool();
        if minimized {
            if f.placement.showCmd == SW_SHOWMAXIMIZED.0 as u32 {
                f.placement.flags |= WPF_RESTORETOMAXIMIZED;
            }
            f.placement.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
            f.style |= WS_MINIMIZE.0 as i32;
        }
        SetWindowRgn(hwnd, None, false);
        SetWindowLongW(hwnd, GWL_STYLE, f.style);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
        );
        // The full viewer's monitor can disappear while the phone is floating.
        if let Some(monitor) = monitor_info(&f.placement.rcNormalPosition) {
            f.placement.rcNormalPosition = normal_rect(f.placement.rcNormalPosition, monitor);
        }
        let _ = SetWindowPlacement(hwnd, &f.placement);
        if minimized {
            MAXIMIZED.set(f.placement.flags.contains(WPF_RESTORETOMAXIMIZED));
        }
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

pub fn aspect(hwnd: HWND, ratio: f32) {
    let Some(mut f) = FLOAT.get() else { return };
    if unsafe { IsIconic(hwnd) }.as_bool()
        || !ratio.is_finite()
        || ratio <= 0.
        || (f.ratio - ratio).abs() < 0.0001
    {
        return;
    }
    if let Some(rect) = bounds(hwnd) {
        sizing::clear();
        f.ratio = ratio;
        FLOAT.set(Some(f));
        place(hwnd, ratio, rect, false, dpi_scale(hwnd));
    }
}

/// Corner shape belongs to the display window only. Never crop the encoder
/// or rescale touch coordinates to compensate for its outline.
pub fn set_corners(hwnd: HWND, style: u8) {
    if CORNERS.replace(style) == style {
        return;
    }
    let Some(mut f) = FLOAT.get() else {
        return;
    };
    f.region_size = (0, 0);
    FLOAT.set(Some(f));
    let mut r = RECT::default();
    if unsafe { !IsIconic(hwnd).as_bool() && GetClientRect(hwnd, &mut r).is_ok() } {
        corners(hwnd, f, r.right, r.bottom);
    }
}

fn diameter(style: u8, w: i32, h: i32) -> i32 {
    match style {
        0 => 0,
        2 => (w.min(h) / 3).max(2),
        _ => (w.min(h) / 5).max(2),
    }
}

fn corners(hwnd: HWND, mut f: Floating, w: i32, h: i32) {
    if w <= 0 || h <= 0 || f.region_size == (w, h) {
        return;
    }
    let diameter = diameter(CORNERS.get(), w, h);
    unsafe {
        let region = if diameter == 0 {
            CreateRectRgn(0, 0, w, h)
        } else {
            CreateRoundRectRgn(0, 0, w + 1, h + 1, diameter, diameter)
        };
        if region.is_invalid() {
            return;
        }
        // Updating the region may send another WM_SIZE. Cache before entering.
        f.region_size = (w, h);
        FLOAT.set(Some(f));
        if SetWindowRgn(hwnd, Some(region), true) == 0 {
            f.region_size = (0, 0);
            FLOAT.set(Some(f));
            // Windows owns the region only after a successful call.
            let _ = DeleteObject(region.into());
        }
    }
}

fn hit(hwnd: HWND, lp: LPARAM) -> Option<LRESULT> {
    let r = bounds(hwnd)?;
    let x = (lp.0 as i16) as i32 - r.left;
    let y = ((lp.0 >> 16) as i16) as i32 - r.top;
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let area = if unsafe { GetKeyState(VK_MENU.0 as i32) } < 0 {
        HTCAPTION
    } else {
        sizing::hit_area(x, y, w, h, CORNERS.get(), dpi_scale(hwnd))
    };
    Some(LRESULT(area as isize))
}

/// Called before the main procedure borrows App. The lParam pointers are
/// provided by Windows for the matching message only.
pub fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    // Float retains the Win32 resize loop and system menu. Their default
    // non-client handlers can still paint a classic caption over the phone
    // on activation, especially inside a custom window region. The entire
    // window is client area, so own its frame even during nested messages.
    if active() || fullscreen::original().is_some() {
        match msg {
            WM_NCPAINT => return Some(LRESULT(0)),
            WM_NCACTIVATE => {
                // TRUE lets Windows transfer focus away. Invalidate on the
                // return edge only. WM_PAINT also applies the privacy cover.
                if wp.0 != 0 && !unsafe { IsIconic(hwnd) }.as_bool() {
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
                return Some(LRESULT(1));
            }
            _ => {}
        }
    }
    if fullscreen::original().is_some() {
        return fullscreen::message(hwnd, msg, wp, lp);
    }
    if matches!(msg, WM_ENTERSIZEMOVE | WM_DPICHANGED | WM_EXITSIZEMOVE) {
        study::reset_frame();
    }
    // A cross-monitor drag needs both endpoints. Avoid querying the display
    // driver or serializing a profile for each intermediate mouse movement.
    if matches!(msg, WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE) {
        history::remember(hwnd);
    }
    let Some(f) = FLOAT.get() else {
        // GetWindowPlacement returns zero flags. Keep the last visible state
        // for a quit from the taskbar while the viewer is minimized.
        if msg == WM_SIZE && matches!(wp.0 as u32, SIZE_MAXIMIZED | SIZE_RESTORED) {
            MAXIMIZED.set(wp.0 as u32 == SIZE_MAXIMIZED);
        }
        // Windows normally relocates a detached display's windows itself.
        // Recover a stranded viewer without disturbing a visible placement,
        // activating the window, or reopening one hidden in the tray.
        if msg == WM_DISPLAYCHANGE
            && unsafe {
                IsWindowVisible(hwnd).as_bool()
                    && !IsIconic(hwnd).as_bool()
                    && !IsZoomed(hwnd).as_bool()
                    && MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL).is_invalid()
            }
            && let Some(mut p) = placement(hwnd)
            && let Some(monitor) = monitor_info(&p.rcNormalPosition)
        {
            p.rcNormalPosition = normal_rect(p.rcNormalPosition, monitor);
            p.showCmd = SW_SHOWNOACTIVATE.0 as u32;
            unsafe {
                let _ = SetWindowPlacement(hwnd, &p);
            }
        }
        return None;
    };
    if matches!(
        msg,
        WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE | WM_DPICHANGED | WM_DISPLAYCHANGE | WM_CANCELMODE
    ) {
        sizing::clear();
    }
    match msg {
        WM_NCCALCSIZE => Some(LRESULT(0)),
        WM_NCHITTEST => hit(hwnd, lp),
        WM_SYSCOMMAND if wp.0 as u32 & 0xfff0 == SC_MAXIMIZE => Some(LRESULT(0)),
        WM_GETMINMAXINFO => {
            let (x, y) = dimensions(f.ratio, minimum_height(f.ratio, dpi_scale(hwnd)));
            unsafe {
                (*(lp.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x, y };
            }
            Some(LRESULT(0))
        }
        WM_SIZING if lp.0 != 0 => {
            let r = unsafe { &mut *(lp.0 as *mut RECT) };
            sizing::resize(hwnd, r, wp.0 as u32, f.ratio);
            Some(LRESULT(1))
        }
        WM_DPICHANGED => {
            let suggested = unsafe { *(lp.0 as *const RECT) };
            place(hwnd, f.ratio, suggested, false, (wp.0 as u16) as f32 / 96.);
            Some(LRESULT(0))
        }
        WM_DISPLAYCHANGE => {
            if !unsafe { IsIconic(hwnd) }.as_bool()
                && let Some(r) = bounds(hwnd)
            {
                place(hwnd, f.ratio, r, false, dpi_scale(hwnd));
            }
            None
        }
        WM_SIZE if wp.0 != SIZE_MINIMIZED as usize => {
            corners(hwnd, f, lp.0 as u16 as i32, (lp.0 >> 16) as u16 as i32);
            None
        }
        WM_WINDOWPOSCHANGED => {
            // Keep the last non-Study phone-only placement, never the
            // coordinates of a minimized icon or temporary Study layout.
            if !study::temporary()
                && !unsafe { IsIconic(hwnd) }.as_bool()
                && let Some(r) = bounds(hwnd)
            {
                COMPACT.set(Some(r));
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise a real ownerless top-level HWND without driving the user's
    // keyboard or showing a window on the desktop. Wine's headless driver
    // doesn't implement normal monitor placement for top-level windows.
    #[test]
    #[cfg_attr(not(target_env = "msvc"), ignore = "requires native Windows")]
    fn native_float_keeps_the_entire_client_area_across_activation() {
        use windows::{Win32::System::LibraryLoader::GetModuleHandleW, core::w};

        unsafe extern "system" fn frame(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            message(hwnd, msg, wp, lp)
                .unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
        }

        unsafe {
            let class = w!("DeviceSteer.TestFloatFrame");
            let instance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            assert_ne!(
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(frame),
                    hInstance: instance,
                    lpszClassName: class,
                    ..Default::default()
                }),
                0
            );
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                w!("Float test"),
                WS_OVERLAPPEDWINDOW,
                40,
                40,
                460,
                680,
                None,
                None,
                Some(instance),
                None,
            )
            .unwrap();
            toggle(hwnd, 1320. / 2868.);
            assert!(active());
            let initial = bounds(hwnd).unwrap();
            for on in [0, 1, 0, 1] {
                let send =
                    |msg, value| SendMessageW(hwnd, msg, Some(WPARAM(value)), Some(LPARAM(0)));
                assert_eq!(send(WM_NCACTIVATE, on), LRESULT(1));
                assert_eq!(send(WM_NCPAINT, 1), LRESULT(0));
                let mut client = RECT::default();
                GetClientRect(hwnd, &mut client).unwrap();
                assert_eq!(bounds(hwnd), Some(initial));
                assert_eq!(client.right, initial.right - initial.left);
                assert_eq!(client.bottom, initial.bottom - initial.top);
                let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                assert_eq!(style & WS_CAPTION.0, 0);
                assert_ne!(style & WS_MINIMIZEBOX.0, 0);
                let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                assert_eq!(ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0, 0);
            }
            restore(hwnd);
            assert!(!active());
            assert_eq!(
                GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CAPTION.0,
                WS_CAPTION.0
            );
            DestroyWindow(hwnd).unwrap();
            UnregisterClassW(class, Some(instance)).unwrap();
        }
    }

    #[test]
    fn float_owns_its_caption_without_blocking_alt_tab_or_minimize() {
        for msg in [WM_NCACTIVATE, WM_NCPAINT] {
            assert_eq!(message(HWND_MESSAGE, msg, WPARAM(0), LPARAM(0)), None);
        }
        let previous = FLOAT.replace(Some(Floating {
            placement: WINDOWPLACEMENT::default(),
            style: WS_OVERLAPPEDWINDOW.0 as i32,
            ratio: 0.46,
            region_size: (200, 435),
        }));
        for flag in [0, 1, 0, 1] {
            let event = |msg| message(HWND_MESSAGE, msg, WPARAM(flag), LPARAM(0));
            assert_eq!(event(WM_NCACTIVATE), Some(LRESULT(1)));
            assert_eq!(event(WM_NCPAINT), Some(LRESULT(0)));
            assert_eq!(event(WM_ACTIVATEAPP), None);
            assert_eq!(event(WM_SYSKEYDOWN), None);
        }
        assert_eq!(
            message(
                HWND_MESSAGE,
                WM_SYSCOMMAND,
                WPARAM(SC_MINIMIZE as usize),
                LPARAM(0)
            ),
            None
        );
        FLOAT.set(previous);
        assert_eq!(
            message(HWND_MESSAGE, WM_NCPAINT, WPARAM(1), LPARAM(0)),
            None
        );
    }

    #[test]
    fn floating_corners_follow_the_short_edge_across_rotation() {
        for (style, want) in [(0, 0), (1, 60), (2, 100), (255, 60)] {
            assert_eq!(diameter(style, 300, 660), want);
            assert_eq!(diameter(style, 660, 300), want);
        }
    }

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn only_explicit_pin_survives_layout_changes() {
        assert!(!saved_pin(&Value::Null));
        assert!(!saved_pin(&json!({"pinned":true, "compactPinned":true})));
        assert!(!saved_pin(&json!({"alwaysOnTop":false})));
        assert!(saved_pin(&json!({"alwaysOnTop":true})));
    }

    #[test]
    fn invalid_saved_geometry_is_ignored() {
        for invalid in [
            json!(null),
            json!([0, 0, 5]),
            json!([1, 2, 1, 3]),
            json!([0, 0, 10, i32::MAX]),
        ] {
            assert_eq!(read_rect(&invalid), None);
        }
        assert_eq!(
            read_rect(&json!([-1200, 60, -900, 660])),
            Some(rect(-1200, 60, -900, 660))
        );
    }

    #[test]
    fn normal_bounds_follow_taskbar_and_monitor_changes() {
        let monitor = MONITORINFO {
            rcMonitor: rect(-1920, 0, 0, 1080),
            rcWork: rect(-1920, 40, 0, 1080),
            ..Default::default()
        };
        let saved = rect(-1600, 0, -650, 900);
        assert_eq!(normal_rect(saved, monitor), saved);
        assert_eq!(
            normal_rect(rect(2400, 120, 4500, 1400), monitor),
            rect(-1920, 0, 0, 1040)
        );
    }

    #[test]
    fn compact_keeps_size_when_rotating_and_recenters_on_monitor_loss() {
        let work = rect(-1920, 0, 0, 1040);
        let saved = rect(-1200, 60, -900, 660);
        assert_eq!(compact_rect(0.5, Some(saved), work, 1.), saved);
        assert_eq!(
            compact_rect(2., Some(saved), work, 1.),
            rect(-1350, 210, -750, 510)
        );
        assert_eq!(
            compact_rect(0.5, Some(saved), rect(0, 0, 1600, 1000), 1.),
            rect(650, 200, 950, 800)
        );
    }
}
