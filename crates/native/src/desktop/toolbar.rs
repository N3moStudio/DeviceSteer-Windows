//! Owned, non-activating controls for the borderless phone. The window exists
//! only during a hover, so it can sit above both GDI and composition video.
use super::*;
use crate::draw::{DIM, MINT, WHITE};
use std::cell::Cell;
const CLASS: windows::core::PCWSTR = w!("DeviceSteer.Hover");
const UPDATE: u32 = WM_APP + 63;
// TrackMouseEvent notifications are declared under Common Controls in Win32.
const HOVER: u32 = 0x02A1;
const LEAVE: u32 = 0x02A3;
const HEIGHT: f32 = 83.;
const GRIP: f32 = 18.;
const BUTTONS: [(Action, &str, &str); 4] = [
    (Action::Float, "pane", "Full viewer"),
    (Action::Pin, "pin", "Pin on top"),
    (Action::Tools, "settings", "Settings"),
    (Action::Stop, "stop", "Stop viewing"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Status {
    session: (usize, usize),
    pin: bool,
    recording: bool,
    waiting: bool,
}
impl Status {
    fn of(a: &App) -> Option<Self> {
        (a.ui.live()
            && a.ui.floating
            && !a.exiting
            && !a.covered()
            && !a.minimized
            && !a.moving
            && !a.finger
            && !a.right)
            .then_some(Self {
                session: (a.generation, a.epoch),
                pin: a.ui.pinned,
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
}

#[derive(Clone, Copy)]
struct Layout {
    scale: f32,
    width: f32,
    x: i32,
    y: i32,
}
impl Layout {
    fn new(bounds: RECT, scale: f32) -> Self {
        let span = bounds.right - bounds.left;
        let width = (span as f32 / scale - 12.).clamp(112., 188.);
        Self {
            scale,
            width,
            x: bounds.left + (span - (width * scale).round() as i32) / 2,
            y: bounds.top + (6. * scale).round() as i32,
        }
    }
    fn trigger(self, pt: POINT) -> bool {
        // A hover appears beneath the pointer on a drag grip, never on a
        // button. The original top-left drag strip stays usable.
        let x = (pt.x - self.x) as f32 / self.scale;
        let y = (pt.y - self.y) as f32 / self.scale;
        (0.12 * self.width..0.88 * self.width).contains(&x) && (1.0..GRIP - 1.).contains(&y)
    }
    fn button(self, index: usize) -> Box2 {
        if index == 0 {
            return Box2(4., GRIP, self.width - 8., 30.);
        }
        let width = (self.width - 8.) / 3.;
        Box2(
            4. + width * (index - 1) as f32,
            GRIP + 32.,
            width,
            HEIGHT - GRIP - 35.,
        )
    }
    fn hit(self, x: f32, y: f32) -> Option<usize> {
        (0..BUTTONS.len()).find(|&i| self.button(i).contains(x, y))
    }
    fn paint(self, c: &mut Canvas, status: Status, over: Option<usize>) {
        c.rect(Box2(0., 0., self.width, HEIGHT), 11., 0x41424a);
        c.rect(Box2(1., 1., self.width - 2., HEIGHT - 2.), 10., 0x1c1c22);
        if let Some(i) = over.filter(|i| *i != 0) {
            let name = if i == 1 && status.pin {
                "Unpin"
            } else {
                BUTTONS[i].2
            };
            c.center(self.width / 2., 11., name, 11., DIM, true);
        } else {
            c.rect(Box2(self.width / 2. - 16., 9., 32., 3.), 1.5, 0x93939c);
        }
        if status.recording {
            c.circle(
                13.,
                11.,
                3.5,
                if status.waiting { 0xffca89 } else { 0xff676f },
                0.,
            );
        }
        for (i, (action, icon, _)) in BUTTONS.iter().enumerate() {
            let Box2(x, y, w, h) = self.button(i);
            let over = over == Some(i);
            if i == 0 {
                c.rect(
                    Box2(x + 1., y, w - 2., h),
                    8.,
                    if over { 0x89f3df } else { MINT },
                );
                c.center(x + w / 2., y + h / 2., BUTTONS[i].2, 12.5, 0x101d1b, true);
                continue;
            }
            let pinned = *action == Action::Pin && status.pin;
            let stop = *action == Action::Stop;
            if over || pinned {
                c.rect(
                    Box2(x + 1., y + 1., w - 2., h - 2.),
                    7.,
                    if stop {
                        0x542733
                    } else if pinned {
                        0x233f3c
                    } else {
                        0x35353e
                    },
                );
            }
            c.icon(
                x + w / 2.,
                y + h / 2.,
                icon,
                if stop {
                    0xff868d
                } else if pinned {
                    MINT
                } else {
                    WHITE
                },
            );
        }
    }
}

pub(super) fn register(instance: HINSTANCE) -> Result<()> {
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
        dwHoverTime: 220,
    };
    unsafe { TrackMouseEvent(&mut request).is_ok() }
}

fn eligible(owner: HWND, wp: WPARAM) -> Option<Layout> {
    unsafe {
        // Check actual cursor ownership as well as the queued message. A
        // delayed hover from a previous drag cannot take over a new contact.
        if wp.0 & 0x73 != 0 || !GetCapture().0.is_null() || IsIconic(owner).as_bool() {
            return None;
        }
        let mut bounds = RECT::default();
        GetWindowRect(owner, &mut bounds).ok()?;
        let layout = Layout::new(bounds, (GetDpiForWindow(owner) as f32 / 96.).max(1.));
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).ok()?;
        (layout.trigger(pt) && WindowFromPoint(pt) == owner).then_some(layout)
    }
}

fn show(owner: HWND, layout: Layout) -> Result<()> {
    let Some(status) = APP.with(|slot| Status::of(slot.try_borrow().ok()?.as_ref()?)) else {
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
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if !track(hwnd, TME_LEAVE) {
            let _ = DestroyWindow(hwnd);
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
                BAR.set(None);
                STATE.set(None);
                OVER.set(None);
                DOWN.set(None);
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
    if let Some(bar) = BAR.get() {
        match msg {
            WM_MOVE | WM_SIZE | WM_ENTERSIZEMOVE | WM_KILLFOCUS | WM_DPICHANGED | WM_CANCELMODE => unsafe {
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
    } else if matches!(msg, WM_MOUSEMOVE | HOVER) && floating::active() {
        // Don't query the monitor and actual cursor position on every move.
        // Cheap client coordinates rule out motion below the top strip.
        if msg == WM_MOUSEMOVE && wp.0 & 0x73 == 0 && (lp.0 >> 16) as u16 <= 128 {
            let dpi = unsafe { GetDpiForWindow(hwnd) };
            if u32::from((lp.0 >> 16) as u16) * 96 <= 26 * dpi {
                track(hwnd, TME_HOVER);
            }
        } else if msg == HOVER {
            if let Some(layout) = eligible(hwnd, wp) {
                let _ = show(hwnd, layout);
            }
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
            let hwnd = CreateWindowExW(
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
            .unwrap();
            BAR.set(Some(hwnd));
            let result = SendMessageW(hwnd, WM_MOUSEACTIVATE, None, None);
            assert_eq!(result, LRESULT(MA_NOACTIVATE as isize));
            DOWN.set(Some(3));
            let _ = SendMessageW(hwnd, WM_CANCELMODE, None, None);
            assert!(BAR.get().is_none() && DOWN.get().is_none() && STATE.get().is_none());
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
                for x in [8., layout.width / 2., layout.width - 8.] {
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
