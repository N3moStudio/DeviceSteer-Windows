//! Owned, non-activating controls for the borderless phone. Show them briefly
//! on entry, then on demand above both GDI and composition video.
use super::*;
mod rail_layout;
mod rail_style;
mod rails;
mod strip;
pub(super) use rails::{load, save};
use std::cell::Cell;
use strip::*;
const CLASS: windows::core::PCWSTR = w!("DeviceSteer.Hover");
const UPDATE: u32 = WM_APP + 63;
const INTRODUCE: u32 = WM_APP + 64;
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

impl Layout {
    fn new(bounds: RECT, scale: f32) -> Self {
        Self::at(bounds.left, bounds.top, bounds.right - bounds.left, scale)
    }
    fn trigger(self, pt: POINT) -> bool {
        // The owner is already hit-tested. Accept its whole top strip,
        // including the clock and battery, but never pop a button under a
        // resting pointer. Allow for the gap above the drag grip.
        let y = (pt.y - self.y) as f32 / self.scale;
        (-2.5..GRIP).contains(&y)
    }
    fn under_button(self, pt: POINT) -> bool {
        self.hit(
            (pt.x - self.x) as f32 / self.scale,
            (pt.y - self.y) as f32 / self.scale,
        )
        .is_some()
    }
}

// Compact layout changes happen while App is borrowed. Let the move, DPI
// and focus messages finish before creating the non-activating toolbar.
pub(super) fn introduce(a: &App) {
    unsafe {
        let _ = PostMessageW(
            Some(a.hwnd),
            INTRODUCE,
            WPARAM(a.generation),
            LPARAM(a.epoch as isize),
        );
    }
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
        dwHoverTime: 180,
    };
    unsafe { TrackMouseEvent(&mut request).is_ok() }
}

fn eligible(owner: HWND, intro: bool) -> Option<Layout> {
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
        let layout = Layout::new(bounds, (GetDpiForWindow(owner) as f32 / 96.).max(1.));
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).ok()?;
        if intro {
            (!layout.under_button(pt)).then_some(layout)
        } else {
            (layout.trigger(pt) && WindowFromPoint(pt) == owner).then_some(layout)
        }
    }
}

fn show(owner: HWND, session: Option<(usize, usize)>) -> Result<()> {
    let Some(status) = APP.with(|slot| Status::of(slot.try_borrow().ok()?.as_ref()?)) else {
        return Ok(());
    };
    if session.is_some_and(|s| s != status.session) {
        return Ok(());
    }
    let Some(layout) = eligible(owner, session.is_some()) else {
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
        // On entry and side hovers the pointer can be outside the toolbar.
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
                        let cursor = if hit.is_some() {
                            IDC_HAND
                        } else if y < GRIP {
                            IDC_SIZEALL
                        } else {
                            IDC_ARROW
                        };
                        if let Ok(c) = LoadCursorW(None, cursor) {
                            let _ = SetCursor(Some(c));
                        }
                    }
                    WM_LBUTTONDOWN if y < GRIP => {
                        let owner = GetWindow(hwnd, GW_OWNER);
                        let pt = GetMessagePos();
                        let _ = DestroyWindow(hwnd);
                        if let Ok(owner) = owner {
                            let _ = SendMessageW(
                                owner,
                                WM_NCLBUTTONDOWN,
                                Some(WPARAM(HTCAPTION as usize)),
                                Some(LPARAM(pt as isize)),
                            );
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
    } else if matches!(
        msg,
        WM_MOUSEMOVE | WM_NCMOUSEMOVE | HOVER | WM_NCMOUSEHOVER | INTRODUCE
    ) && floating::active()
    {
        // Don't query the monitor and actual cursor position on every move.
        // Cheap client coordinates rule out motion below the top strip.
        if msg == WM_MOUSEMOVE && wp.0 & 0x73 == 0 && (lp.0 >> 16) as u16 <= 128 {
            let dpi = unsafe { GetDpiForWindow(hwnd) };
            if u32::from((lp.0 >> 16) as u16) * 96 <= 26 * dpi {
                track(hwnd, TME_HOVER);
            }
        } else if msg == WM_NCMOUSEMOVE && wp.0 == HTCAPTION as usize {
            // The clock area doubles as the top-left window drag handle.
            track(hwnd, TME_HOVER | TME_NONCLIENT);
        } else if msg == INTRODUCE {
            let _ = show(hwnd, Some((wp.0, lp.0 as usize)));
            return Some(LRESULT(0));
        } else if (msg == HOVER && wp.0 & 0x73 == 0)
            || (msg == WM_NCMOUSEHOVER && wp.0 == HTCAPTION as usize)
        {
            let _ = show(hwnd, None);
            return Some(LRESULT(0));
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
    fn hover_begins_on_grip_and_buttons_fit_small_windows() {
        for scale in [1., 1.25, 1.5, 2., 3.] {
            for width in [140., 340., 668.] {
                let b = RECT {
                    left: -1800,
                    top: 80,
                    right: -1800 + (width * scale) as i32,
                    bottom: 80 + (90. * scale) as i32,
                };
                let layout = Layout::new(b, scale);
                assert!(
                    layout.x >= b.left
                        && layout.x + (layout.width * scale).round() as i32 <= b.right
                );
                assert!(layout.y + (HEIGHT * scale).round() as i32 <= b.bottom);
                let center = POINT {
                    x: (b.left + b.right) / 2,
                    y: b.top + (12. * scale).round() as i32,
                };
                assert!(layout.trigger(center));
                for x in [b.left + 28, center.x, b.right - 28] {
                    let top = POINT { x, ..center };
                    assert!(layout.trigger(top));
                    assert!(!layout.under_button(top));
                }
                let first = POINT {
                    x: layout.x + (20. * scale).round() as i32,
                    y: layout.y + ((GRIP + 10.) * scale).round() as i32,
                };
                assert!(layout.under_button(first));
                assert!(!layout.trigger(first));
                assert!(!layout.trigger(POINT {
                    y: b.top + (40. * scale).round() as i32,
                    ..center
                }));
                assert_eq!(
                    layout.hit(
                        (center.x - layout.x) as f32 / scale,
                        (center.y - layout.y) as f32 / scale
                    ),
                    None
                );
                assert_eq!(BUTTONS[0].0, Action::Float);
                assert_eq!(BUTTONS[1].0, Action::ViewOnly);
                assert_eq!(layout.hit(layout.width - 15., GRIP + 15.), Some(1));
                assert!(BUTTONS.iter().any(|(a, _, _)| *a == Action::Study));
                for x in [8., layout.width / 2., layout.width - 40.] {
                    assert_eq!(layout.hit(x, GRIP + 15.), Some(0));
                }
                for i in 0..BUTTONS.len() {
                    let Box2(x, y, w, h) = layout.button(i);
                    assert!(w >= 30. && h >= 30.);
                    assert_eq!(layout.hit(x + w / 2., y + h / 2.), Some(i));
                }
                assert_eq!(layout.hit(-1., 32.), None);
                assert_eq!(layout.hit(layout.width + 1., 32.), None);
            }
        }
    }
}
