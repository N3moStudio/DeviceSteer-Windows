//! The Float menu requires a deliberate hover over the battery corner.
//! Keep it below the gesture area and out of the way during a pointer drag.
use super::*;
mod phone_grip;
mod rail_layout;
mod rail_style;
mod rails;
mod strip;
pub(super) use rails::{load, save};
use std::cell::Cell;
use strip::*;
const CLASS: windows::core::PCWSTR = w!("DeviceSteer.Hover");
const UPDATE: u32 = WM_APP + 63;
const DWELL_MS: u32 = 1000;
const HIDE: usize = 1;
const HINT_MS: u32 = 3000;
// TrackMouseEvent notifications are declared under Common Controls in Win32.
const HOVER: u32 = 0x02A1;
const LEAVE: u32 = 0x02A3;
impl Status {
    fn of(a: &App) -> Option<Self> {
        Self::rail(a).filter(|_| !a.moving && !a.finger && !a.right)
    }
    fn rail(a: &App) -> Option<Self> {
        (a.ui.live()
            && a.ui.floating
            && !a.exiting
            && !a.covered()
            && !a.minimized
            && !a.ui.audio_only)
            .then_some(Self {
                session: (a.generation, a.epoch),
                pin: a.ui.pinned,
                study: a.ui.study,
                view_only: a.ui.view_only,
                recording: a.ui.recording,
                waiting: a.ui.waiting_for_frame,
            })
    }
}

thread_local! {
    static BAR:Cell<Option<HWND>>=const{Cell::new(None)};
    static STATE:Cell<Option<Status>>=const{Cell::new(None)};
    static OVER:Cell<Option<usize>>=const{Cell::new(None)};
    static DOWN:Cell<Option<usize>>=const{Cell::new(None)};
    static WAITING:Cell<bool>=const{Cell::new(false)};
}

fn battery_corner(width: i32, height: i32, x: i32, y: i32, scale: f32) -> bool {
    let edge = crate::layout::status_height(height as f32 / scale) * scale;
    let span = (width as f32 * 0.26)
        .min((height as f32 * 0.12).max(50. * scale))
        .round() as i32;
    (width - span..width).contains(&x) && (0..edge.ceil() as i32).contains(&y)
}

pub(super) fn register(instance: HINSTANCE) -> Result<()> {
    rails::register(instance)?;
    unsafe {
        let cls = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            lpszClassName: CLASS,
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&cls) == 0 {
            return Err(windows::core::Error::from_thread());
        }
    }
    Ok(())
}

pub(super) fn sync(a: &App) {
    rails::sync(a);
    if let Some(hwnd) = BAR.get() {
        let next = Status::of(a);
        let old = STATE.get();
        if next != old {
            let same_session = old.zip(next).is_some_and(|(p, q)| p.session == q.session);
            STATE.set(if same_session { next } else { None });
            // App can be mutably borrowed here. Perform teardown and repaint
            // later, after leaving the main window procedure.
            unsafe {
                let _ = PostMessageW(Some(hwnd), UPDATE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

fn track(hwnd: HWND, flags: TRACKMOUSEEVENT_FLAGS) -> bool {
    let mut request = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: flags,
        hwndTrack: hwnd,
        dwHoverTime: DWELL_MS,
    };
    unsafe { TrackMouseEvent(&mut request).is_ok() }
}

fn eligible(owner: HWND) -> Option<Layout> {
    unsafe {
        // Check actual cursor ownership as well as the queued message. A
        // delayed hover from a previous drag cannot take over a new contact.
        if !GetCapture().0.is_null()
            || IsIconic(owner).as_bool()
            || !IsWindowVisible(owner).as_bool()
        {
            return None;
        }
        let mut bounds = RECT::default();
        GetWindowRect(owner, &mut bounds).ok()?;
        let scale = (GetDpiForWindow(owner) as f32 / 96.).max(1.);
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).ok()?;
        let span = bounds.right - bounds.left;
        if WindowFromPoint(pt) != owner
            || !battery_corner(
                span,
                bounds.bottom - bounds.top,
                pt.x - bounds.left,
                pt.y - bounds.top,
                scale,
            )
        {
            return None;
        }
        let mut layout = Layout::at(
            bounds.left,
            bounds.top,
            span,
            bounds.bottom - bounds.top,
            scale,
        );
        // Even a short landscape phone can sit against the taskbar.
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(
            MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST),
            &mut info,
        )
        .as_bool()
            && layout.y + (HEIGHT * scale).round() as i32 > info.rcWork.bottom
        {
            layout.y = bounds.top - ((HEIGHT + 5.) * scale).round() as i32;
            if layout.y < info.rcWork.top {
                return None;
            }
        }
        Some(layout)
    }
}

fn show(owner: HWND) -> Result<()> {
    let Some(status) = APP.with(|slot| Status::of(slot.try_borrow().ok()?.as_ref()?)) else {
        return Ok(());
    };
    let Some(layout) = eligible(owner) else {
        return Ok(());
    };
    unsafe {
        let w = (layout.width * layout.scale).round() as i32;
        let h = (HEIGHT * layout.scale).round() as i32;
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            CLASS,
            w!("DeviceSteer controls"),
            WS_POPUP,
            layout.x,
            layout.y,
            w,
            h,
            Some(owner),
            None,
            Some(HINSTANCE(GetModuleHandleW(None)?.0)),
            None,
        )?;
        BAR.set(Some(hwnd));
        STATE.set(Some(status));
        let d = (22. * layout.scale).round() as i32;
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, d, d);
        if !rgn.is_invalid() && SetWindowRgn(hwnd, Some(rgn), false) == 0 {
            let _ = DeleteObject(rgn.into());
        }
        // The pointer starts above the menu, outside all buttons.
        // TME_LEAVE would immediately close it. Arm that only upon entry.
        WAITING.set(true);
        if SetTimer(Some(hwnd), HIDE, HINT_MS, None) == 0 {
            let _ = DestroyWindow(hwnd);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
    Ok(())
}

fn local(hwnd: HWND) -> Layout {
    let mut b = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut b);
        let scale = (GetDpiForWindow(hwnd) as f32 / 96.).max(1.);
        Layout {
            scale,
            width: b.right as f32 / scale,
            x: 0,
            y: 0,
        }
    }
}

fn click(id: usize, status: Status) {
    if BUTTONS[id].0 == Action::More {
        if let Some(owner) = APP.with(|slot| slot.try_borrow().ok()?.as_ref().map(|a| a.hwnd)) {
            rails::menu(owner, None, status);
        }
        return;
    }
    APP.with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut()
            && let Some(app) = guard.as_mut()
            && Status::of(app).is_some_and(|s| s.session == status.session)
        {
            app.leave_viewer();
            app.activate(BUTTONS[id].0);
        }
    });
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => return LRESULT(1),
            WM_DESTROY => {
                WAITING.set(false);
                BAR.set(None);
                STATE.set(None);
                OVER.set(None);
                DOWN.set(None);
            }
            WM_TIMER if wp.0 == HIDE => {
                let _ = KillTimer(Some(hwnd), HIDE);
                if WAITING.replace(false) {
                    let mut pt = POINT::default();
                    if GetCursorPos(&mut pt).is_err()
                        || WindowFromPoint(pt) != hwnd
                        || !track(hwnd, TME_LEAVE)
                    {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                return LRESULT(0);
            }
            UPDATE => {
                if STATE.get().is_none() {
                    let _ = DestroyWindow(hwnd);
                } else {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                return LRESULT(0);
            }
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                if let Some(status) = STATE.get() {
                    let b = local(hwnd);
                    let w = (b.width * b.scale).round() as i32;
                    let h = (HEIGHT * b.scale).round() as i32;
                    if w > 0 && h > 0 {
                        let mut c = Canvas::new(w as u32, h as u32, b.scale);
                        b.paint(&mut c, status, OVER.get());
                        App::blit(dc, &mut c, 0, 0, w, h);
                    }
                }
                let _ = EndPaint(hwnd, &paint);
                return LRESULT(0);
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                if WAITING.replace(false) {
                    let _ = KillTimer(Some(hwnd), HIDE);
                    if !track(hwnd, TME_LEAVE) {
                        let _ = DestroyWindow(hwnd);
                        return LRESULT(0);
                    }
                }
                let b = local(hwnd);
                let x = lp.0 as i16 as f32 / b.scale;
                let y = (lp.0 >> 16) as i16 as f32 / b.scale;
                let hit = b.hit(x, y);
                if OVER.replace(hit) != hit {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                match msg {
                    WM_MOUSEMOVE => {
                        let cursor = if hit.is_some() { IDC_HAND } else { IDC_ARROW };
                        if let Ok(c) = LoadCursorW(None, cursor) {
                            let _ = SetCursor(Some(c));
                        }
                    }
                    WM_LBUTTONDOWN if hit.is_some() => {
                        DOWN.set(hit);
                        SetCapture(hwnd);
                    }
                    WM_LBUTTONUP => {
                        let pressed = DOWN.take();
                        if GetCapture() == hwnd {
                            let _ = ReleaseCapture();
                        }
                        if let Some(id) = hit
                            && pressed == hit
                            && let Some(status) = STATE.get()
                        {
                            let _ = DestroyWindow(hwnd);
                            click(id, status);
                        } else if !track(hwnd, TME_LEAVE) {
                            let _ = DestroyWindow(hwnd);
                        }
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            LEAVE if DOWN.get().is_none() => {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                if DOWN.take().is_some() {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_XBUTTONDOWN | WM_XBUTTONUP => return LRESULT(0),
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if let Some(r) = rails::message(hwnd, msg, wp, lp) {
        return Some(r);
    }
    if let Some(bar) = BAR.get() {
        match msg {
            WM_MOVE | WM_SIZE | WM_ENTERSIZEMOVE | WM_KILLFOCUS | WM_DPICHANGED | WM_CANCELMODE
            | WM_LBUTTONDOWN | WM_RBUTTONDOWN => unsafe {
                let _ = PostMessageW(Some(bar), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            // Wheel messages may go to the focused owner despite the pointer
            // being above a WS_EX_NOACTIVATE window.
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let pt = POINT {
                    x: lp.0 as i16 as i32,
                    y: (lp.0 >> 16) as i16 as i32,
                };
                if unsafe { WindowFromPoint(pt) } == bar {
                    return Some(LRESULT(0));
                }
            }
            _ => {}
        }
    } else if matches!(msg, WM_MOUSEMOVE | HOVER) && floating::active() && wp.0 & 0x73 == 0 {
        if msg == HOVER {
            let _ = show(hwnd);
            return Some(LRESULT(0));
        }
        let (x, y) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
        if (0..=512).contains(&y) {
            let mut client = RECT::default();
            unsafe {
                if GetClientRect(hwnd, &mut client).is_ok()
                    && battery_corner(
                        client.right,
                        client.bottom,
                        x,
                        y,
                        GetDpiForWindow(hwnd) as f32 / 96.,
                    )
                {
                    track(hwnd, TME_HOVER);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toolbar_refuses_activation_and_clears_pressed_state_when_closed() {
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            register(instance).unwrap();
            let create = || {
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    CLASS,
                    None,
                    WINDOW_STYLE::default(),
                    0,
                    0,
                    188,
                    HEIGHT as i32,
                    Some(HWND_MESSAGE),
                    None,
                    Some(instance),
                    None,
                )
                .unwrap()
            };
            let hwnd = create();
            BAR.set(Some(hwnd));
            let result = SendMessageW(hwnd, WM_MOUSEACTIVATE, None, None);
            assert_eq!(result, LRESULT(MA_NOACTIVATE as isize));
            DOWN.set(Some(3));
            let _ = SendMessageW(hwnd, WM_CANCELMODE, None, None);
            assert!(BAR.get().is_none() && DOWN.get().is_none() && STATE.get().is_none());

            let hwnd = create();
            BAR.set(Some(hwnd));
            // A queued timer after the user's pointer arrived is harmless.
            let _ = SendMessageW(hwnd, WM_TIMER, Some(WPARAM(HIDE)), None);
            assert_eq!(BAR.get(), Some(hwnd));
            // With no pointer and no interaction the hint closes itself.
            WAITING.set(true);
            let _ = SendMessageW(hwnd, WM_TIMER, Some(WPARAM(HIDE)), None);
            assert!(BAR.get().is_none() && !WAITING.get());
        }
    }
    #[test]
    fn only_the_battery_corner_reveals_the_menu_and_it_never_covers_the_swipe_origin() {
        assert_eq!(DWELL_MS, 1000);
        for scale in [1., 1.25, 1.5, 2., 3.] {
            for width in [140., 200., 340., 668.] {
                let span = (width * scale) as i32;
                let height = (width * 2.17 * scale) as i32;
                let b = Layout::at(-1800, 80, span, height, scale);
                assert!(b.x >= -1800 && b.x + (b.width * scale).round() as i32 <= -1800 + span);
                let y = (height as f32 * 0.042).round() as i32;
                assert!(!battery_corner(span, height, 12, y, scale));
                assert!(!battery_corner(span, height, span / 2, y, scale));
                assert!(battery_corner(span, height, span * 85 / 100, y, scale));
                assert!(!battery_corner(span, height, span - 6, height / 13, scale));
                assert!(b.y - 80 > y);
                assert!(!battery_corner(span, height, span - 6, b.y - 80, scale));
                for i in 0..BUTTONS.len() {
                    let Box2(x, y, w, h) = b.button(i);
                    assert!(w >= 40. && h >= 40. && x + w <= b.width && y + h <= HEIGHT);
                    assert_eq!(b.hit(x + w / 2., y + h / 2.), Some(i));
                }
                assert_eq!(b.hit(-1., 20.), None);
            }
        }
    }
}
