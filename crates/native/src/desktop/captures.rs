//! Short-lived, nonactivating screenshot card. A separate owned window also
//! works over a composition surface. There is no thumbnail cache or idle timer.
use super::*;
use crate::draw::{DIM, LINE, MINT, SIDE, WHITE};
use std::path::PathBuf;
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

const CLASS: windows::core::PCWSTR = w!("DeviceSteer.Screenshot");
const W: f32 = 270.;
const H: f32 = 116.;
const LIFE: u32 = 9000;
const LEAVE: u32 = 0x02a3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Photo,
    Copy,
    Open,
    Close,
}
impl Hit {
    fn rect(self) -> Box2 {
        match self {
            Self::Photo => Box2(10., 10., 72., 96.),
            Self::Copy => Box2(94., 67., 83., 35.),
            Self::Open => Box2(184., 67., 72., 35.),
            Self::Close => Box2(235., 6., 30., 30.),
        }
    }
    fn at(x: f32, y: f32) -> Option<Self> {
        [Self::Photo, Self::Copy, Self::Open, Self::Close]
            .into_iter()
            .find(|i| i.rect().contains(x, y))
    }
}

struct Card {
    hwnd: HWND,
    session: (usize, usize),
    path: PathBuf,
    thumb: Pixmap,
    scale: f32,
    over: Option<Hit>,
    down: Option<Hit>,
}
thread_local! {
    static CARD: RefCell<Option<Card>> = const {RefCell::new(None)};
}

fn available(a: &App) -> bool {
    a.ui.live() && !a.exiting && !a.ui.locked && !a.ui.paused && !a.covered() && !a.minimized
}
fn close(hwnd: HWND) {
    if CARD.with_borrow(|v| v.as_ref().is_some_and(|c| c.hwnd == hwnd)) {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}
fn current() -> Option<HWND> {
    CARD.with_borrow(|v| v.as_ref().map(|c| c.hwnd))
}
pub(super) fn sync(a: &App) {
    if let Some(hwnd) = CARD.with_borrow(|v| {
        v.as_ref()
            .filter(|c| !available(a) || c.session != (a.generation, a.epoch))
            .map(|c| c.hwnd)
    }) {
        close(hwnd);
    }
}

pub(super) fn register(instance: HINSTANCE) -> Result<()> {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            lpszClassName: CLASS,
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
    }
    Ok(())
}

fn placement(owner: RECT, work: RECT, scale: f32) -> RECT {
    let width = (W * scale).round() as i32;
    let height = (H * scale).round() as i32;
    let x = (owner.right - width - (16. * scale) as i32)
        .min(work.right - width)
        .max(work.left);
    let y = (owner.bottom - height - (84. * scale) as i32)
        .min(work.bottom - height)
        .max(work.top);
    RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

impl App {
    pub(super) fn preview_screenshot(&mut self, path: PathBuf, thumb: Option<Pixmap>) {
        if let Some(hwnd) = current() {
            close(hwnd);
        }
        if !available(self) {
            return;
        }
        if !self.moving
            && let Some(pixels) = thumb
            && self.show_screenshot(&path, pixels).is_ok()
        {
            return;
        }
        self.note(format!(
            "{}  ·  {}",
            self.lang.t("p4.saved"),
            path.file_name().unwrap_or_default().to_string_lossy()
        ));
    }
    fn show_screenshot(&self, path: &std::path::Path, thumb: Pixmap) -> Result<()> {
        unsafe {
            let mut owner = RECT::default();
            GetWindowRect(self.hwnd, &mut owner)?;
            let monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info).ok()?;
            let scale = self.scale.max(1.);
            let pos = placement(owner, info.rcWork, scale);
            let (w, h) = (pos.right - pos.left, pos.bottom - pos.top);
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS,
                w!("Screenshot saved"),
                WS_POPUP,
                pos.left,
                pos.top,
                w,
                h,
                Some(self.hwnd),
                None,
                Some(HINSTANCE(GetModuleHandleW(None)?.0)),
                None,
            )?;
            CARD.replace(Some(Card {
                hwnd,
                session: (self.generation, self.epoch),
                path: path.to_owned(),
                thumb,
                scale,
                over: None,
                down: None,
            }));
            if SetTimer(Some(hwnd), 1, LIFE, None) == 0 {
                close(hwnd);
                return Err(windows::core::Error::from_hresult(E_FAIL));
            }
            let d = (28. * scale).round() as i32;
            let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, d, d);
            if !rgn.is_invalid() && SetWindowRgn(hwnd, Some(rgn), false) == 0 {
                let _ = DeleteObject(rgn.into());
            }
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }
}

fn paint(c: &mut Canvas, thumb: &Pixmap, over: Option<Hit>, down: Option<Hit>) {
    c.rect(Box2(0., 0., W, H), 14., 0x41424a);
    c.rect(Box2(1., 1., W - 2., H - 2.), 13., SIDE);
    c.text(94., 23., "Screenshot saved", 14., WHITE, true);
    c.text(94., 45., "Drag or click the image", 12., DIM, false);
    let Box2(x, y, w, h) = Hit::Photo.rect();
    c.rect(
        Box2(x - 1., y - 1., w + 2., h + 2.),
        9.,
        if over == Some(Hit::Photo) { MINT } else { LINE },
    );
    c.rect(Hit::Photo.rect(), 8., 0x030304);
    let scale = ((w - 4.) / thumb.width() as f32).min((h - 4.) / thumb.height() as f32);
    let left = x + (w - scale * thumb.width() as f32) / 2.;
    let top = y + (h - scale * thumb.height() as f32) / 2.;
    c.p.draw_pixmap(
        0,
        0,
        thumb.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        },
        Transform::from_row(scale * c.s, 0., 0., scale * c.s, left * c.s, top * c.s),
        None,
    );
    for (btn, label) in [(Hit::Copy, "Copy"), (Hit::Open, "Open"), (Hit::Close, "×")] {
        let b = btn.rect();
        let primary = btn == Hit::Copy;
        if primary || btn != Hit::Close || over == Some(btn) {
            let color = match (primary, over == Some(btn), down == Some(btn)) {
                (_, true, true) => 0x265249,
                (true, true, _) => 0x89f3df,
                (true, _, _) => MINT,
                (_, true, _) => 0x44444e,
                _ => 0x303037,
            };
            c.rect(b, 9., color);
        }
        c.center(
            b.0 + b.2 / 2.,
            b.1 + b.3 / 2.,
            label,
            if btn == Hit::Close { 19. } else { 13. },
            if primary && down != Some(btn) {
                0x101d1b
            } else {
                WHITE
            },
            true,
        );
    }
}

fn click(hwnd: HWND, hit: Hit) {
    if hit == Hit::Close {
        close(hwnd);
        return;
    }
    let Some((path, session)) = CARD.with_borrow(|v| {
        v.as_ref()
            .filter(|c| c.hwnd == hwnd)
            .map(|c| (c.path.clone(), c.session))
    }) else {
        return;
    };
    let owner = APP.with(|slot| {
        let mut g = slot.try_borrow_mut().ok()?;
        let a = g.as_mut()?;
        if !available(a) || (a.generation, a.epoch) != session || a.finger || a.right {
            return None;
        }
        a.disarm();
        a.cut_wheel();
        if hit == Hit::Copy {
            let before = unsafe { GetClipboardSequenceNumber() };
            a.send(Input::Capture(Command::CopyScreenshot(
                path.clone(),
                before,
            )));
            a.note("Copying screenshot…".into());
        }
        Some(a.hwnd)
    });
    // Shell operations can run nested message loops. No UI borrow survives.
    let Some(owner) = owner else { return };
    let failed = match hit {
        Hit::Photo => sharing::export(owner, &path).is_err(),
        Hit::Open => {
            let name = HSTRING::from(path.as_os_str());
            !sharing::shell(owner, windows::core::PCWSTR(name.as_ptr()))
        }
        _ => false,
    };
    close(hwnd);
    if failed {
        sharing::fail();
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => return LRESULT(1),
            WM_DESTROY => {
                if current() == Some(hwnd) {
                    CARD.take();
                }
            }
            WM_TIMER => {
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_err() || WindowFromPoint(pt) != hwnd {
                    close(hwnd);
                } else {
                    let _ = SetTimer(Some(hwnd), 1, 2000, None);
                }
                return LRESULT(0);
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let canvas = CARD.with_borrow(|slot| {
                    let card = slot.as_ref().filter(|c| c.hwnd == hwnd)?;
                    let mut c = Canvas::new(
                        (W * card.scale).round() as u32,
                        (H * card.scale).round() as u32,
                        card.scale,
                    );
                    paint(&mut c, &card.thumb, card.over, card.down);
                    Some(c)
                });
                if let Some(mut c) = canvas {
                    let (w, h) = (c.p.width() as i32, c.p.height() as i32);
                    App::blit(dc, &mut c, 0, 0, w, h);
                }
                let _ = EndPaint(hwnd, &ps);
                return LRESULT(0);
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE | LEAVE | WM_CANCELMODE
            | WM_CAPTURECHANGED => {
                let mut action = None;
                let mut capture = false;
                let mut hover = false;
                let changed = CARD.with_borrow_mut(|slot| {
                    let Some(c) = slot.as_mut().filter(|c| c.hwnd == hwnd) else {
                        return false;
                    };
                    let old = (c.over, c.down);
                    let hit = Hit::at(
                        lp.0 as i16 as f32 / c.scale,
                        (lp.0 >> 16) as i16 as f32 / c.scale,
                    );
                    match msg {
                        LEAVE => c.over = None,
                        WM_CANCELMODE | WM_CAPTURECHANGED => c.down = None,
                        WM_LBUTTONDOWN if hit == Some(Hit::Photo) => action = hit,
                        WM_LBUTTONDOWN => {
                            c.down = hit;
                            capture = hit.is_some();
                        }
                        WM_LBUTTONUP => {
                            if c.down.take() == hit {
                                action = hit;
                            }
                        }
                        _ => {
                            c.over = hit;
                            hover = hit.is_some();
                        }
                    }
                    old != (c.over, c.down)
                });
                if changed {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                if msg == WM_MOUSEMOVE {
                    let mut tm = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        ..Default::default()
                    };
                    let _ = TrackMouseEvent(&mut tm);
                    if hover && let Ok(hand) = LoadCursorW(None, IDC_HAND) {
                        let _ = SetCursor(Some(hand));
                    }
                }
                if capture {
                    SetCapture(hwnd);
                }
                if matches!(msg, WM_LBUTTONUP | WM_CANCELMODE) && GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
                if let Some(hit) = action {
                    click(hwnd, hit);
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
    if msg == sharing::QUICK_SHARE {
        sharing::quick_menu(hwnd, wp.0, lp.0 as usize);
        return Some(LRESULT(0));
    }
    if let Some(card) = current() {
        match msg {
            WM_MOVE | WM_SIZE | WM_ENTERSIZEMOVE | WM_DPICHANGED | WM_CANCELMODE => close(card),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let pt = POINT {
                    x: lp.0 as i16 as i32,
                    y: (lp.0 >> 16) as i16 as i32,
                };
                if unsafe { WindowFromPoint(pt) } == card {
                    return Some(LRESULT(0));
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn popup_is_clamped_to_the_work_area_and_target_sizes_are_dpi_independent() {
        let work = RECT {
            left: -1920,
            top: 46,
            right: 0,
            bottom: 1050,
        };
        for scale in [1., 1.25, 1.5, 2., 3.] {
            for x in [-2160, -1470, 140] {
                let pos = placement(
                    RECT {
                        left: x - 180,
                        top: -20,
                        right: x,
                        bottom: x + 1950,
                    },
                    work,
                    scale,
                );
                assert!(
                    pos.left >= work.left
                        && pos.top >= work.top
                        && pos.right <= work.right
                        && pos.bottom <= work.bottom
                );
                for hit in [Hit::Close, Hit::Copy, Hit::Open, Hit::Photo] {
                    let Box2(x, y, w, h) = hit.rect();
                    assert!(w >= 30. && h >= 30. && x + w <= W && y + h <= H);
                    assert_eq!(Hit::at(x + w / 2., y + h / 2.), Some(hit));
                }
                assert_eq!(Hit::at(90., 70.), None);
            }
        }
    }
    #[test]
    fn thumbnail_never_steals_focus_and_a_session_change_discards_it() {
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
                W as i32,
                H as i32,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )
            .unwrap();
            let mut a = App::new(
                HWND_MESSAGE,
                Preferences::read(&serde_json::Value::Null),
                1.,
            );
            a.ui.mode = Mode::Live;
            CARD.replace(Some(Card {
                hwnd,
                session: (a.generation, a.epoch),
                path: PathBuf::from("dummy.png"),
                thumb: Pixmap::new(10, 20).unwrap(),
                scale: 1.,
                over: None,
                down: None,
            }));
            sync(&a);
            assert_eq!(current(), Some(hwnd));
            assert_eq!(
                SendMessageW(hwnd, WM_MOUSEACTIVATE, None, None),
                LRESULT(MA_NOACTIVATE as isize)
            );
            a.epoch += 1;
            sync(&a);
            assert_eq!(current(), None);
        }
    }

    #[test]
    fn popup_is_never_eligible_when_the_phone_is_hidden() {
        let mut a = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        assert!(!available(&a));
        a.ui.mode = Mode::Live;
        assert!(available(&a));
        a.inactive = true;
        a.prefs.privacy = true;
        assert!(!available(&a));
        a.prefs.privacy = false;
        a.ui.locked = true;
        assert!(!available(&a));
        a.ui.locked = false;
        a.minimized = true;
        assert!(!available(&a));
    }
}
