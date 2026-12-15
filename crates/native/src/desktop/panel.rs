//! A modeless owned window keeps settings usable over every video backend.
//! No nested event loop, and no timer when the graphs are out of sight.
use super::{tools::Tool, *};
use crate::settings::{Chart, Choice, H, Page, Panel, Targets, W};
use std::cell::Cell;
const CLASS: windows::core::PCWSTR = w!("DeviceSteer.Settings");
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0);
const EX: WINDOW_EX_STYLE = WS_EX_TOOLWINDOW;
thread_local! {
    static HANDLE:Cell<Option<HWND>>=const {Cell::new(None)};
    static VISIBLE:Cell<bool>=const {Cell::new(false)};
    static DELAY: Cell<bool> = const {Cell::new(false)};
    static TRACK:Cell<bool>=const {Cell::new(false)};
    static SIGNAL:Cell<Option<&'static str>>=const {Cell::new(None)};
    static STATE:RefCell<State>=RefCell::new(State::default());
}
#[derive(Default)]
struct State {
    page: Page,
    focus: Option<Choice>,
    down: Option<Choice>,
    targets: Targets,
    chart: Chart,
    monitor: Monitor,
    frames: Option<(usize, usize, u64, Instant)>,
    session: Option<(usize, usize, Mode)>,
}
impl State {
    fn panel<'a>(&'a self, app: &'a App) -> Panel<'a> {
        Panel {
            ui: &app.ui,
            prefs: app.preferences(),
            speaker: crate::settings::SpeakerState {
                connected: app.bt.active(),
                no_saved: app.bt.needs_setup(),
                pending: app.bt.pending(),
                testing: app.testing_sound,
                test_result: app.tone_result,
                message: if app.prefs.audio {
                    app.meter
                        .as_ref()
                        .map_or("PC copy unavailable. Try Restart PC sound.", |m| {
                            app.lang.t(m.key(Instant::now()))
                        })
                } else {
                    app.bt.description()
                },
            },
            page: self.page,
            focus: self.focus,
            chart: &self.chart,
        }
    }
    fn sample(&mut self, a: &App) {
        let usage = self.monitor.sample();
        let now = Instant::now();
        let visible = a.ui.live() && !a.minimized && !a.ui.paused && a.mailbox.is_some();
        let presented = a.mailbox.as_ref().map_or(0, |m| m.presented());
        let next = visible.then_some((a.generation, a.epoch, presented, now));
        self.chart.cap = a
            .mailbox
            .as_ref()
            .filter(|_| visible)
            .map(|m| m.current_cap());
        self.chart.saving = a.low_battery && a.prefs.battery_cap && a.prefs.adaptive;
        let fps = self.frames.and_then(|(g, e, n, at)| {
            let secs = now.duration_since(at).as_secs_f32();
            (visible && (g, e) == (a.generation, a.epoch) && secs > 0.)
                .then(|| presented.wrapping_sub(n) as f32 / secs)
        });
        self.frames = next;
        self.chart
            .push(usage.cpu_percent, usage.working_set_mib, fps);
    }
}
pub(super) fn watching() -> bool {
    TRACK.get()
}
pub(super) fn refresh_page(page: Page) {
    if VISIBLE.get() && STATE.with_borrow(|s| s.page == page) {
        refresh();
    }
}
pub(super) fn refresh() {
    if let Some(hwnd) = HANDLE.get() {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}
fn read_app(f: impl FnOnce(&App)) {
    APP.with(|s| {
        if let Ok(guard) = s.try_borrow()
            && let Some(a) = guard.as_ref()
        {
            f(a);
        }
    });
}
fn sample() {
    read_app(|a| STATE.with_borrow_mut(|s| s.sample(a)));
}
fn watch_copy(hwnd: HWND, key: Option<&'static str>) {
    let old = SIGNAL.replace(key);
    if old.is_some() == key.is_some() {
        return;
    }
    unsafe {
        if key.is_some() {
            SetTimer(Some(hwnd), 2, 1000, None);
        } else {
            let _ = KillTimer(Some(hwnd), 2);
        }
    }
}
pub(super) fn measuring() -> bool {
    DELAY.get()
}
fn sync_timer(hwnd: HWND) {
    let measure = VISIBLE.get() && STATE.with_borrow(|s| s.page == Page::Connection);
    if DELAY.replace(measure) != measure {
        read_app(App::update_limit);
    }
    if !VISIBLE.get() || STATE.with_borrow(|s| s.page != Page::Audio) {
        watch_copy(hwnd, None);
    }
    let on = VISIBLE.get() && STATE.with_borrow(|s| s.page == Page::Performance);
    if TRACK.replace(on) == on {
        return;
    }
    unsafe {
        if on {
            sample();
            SetTimer(Some(hwnd), 1, 1000, None);
        } else {
            let _ = KillTimer(Some(hwnd), 1);
            STATE.with_borrow_mut(|s| {
                s.chart = Chart::default();
                s.monitor = Monitor::default();
                s.frames = None;
            });
        }
    }
    read_app(App::update_limit);
}

pub(super) fn register(instance: HINSTANCE) -> Result<()> {
    unsafe {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            lpszClassName: CLASS,
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(windows::core::Error::from_thread());
        }
    }
    Ok(())
}

// Reduce the client scale on small screens so every control remains reachable.
fn bounds(anchor: RECT, dpi: u32) -> Result<RECT> {
    unsafe {
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST), &mut mi).ok()?;
        let r = mi.rcWork;
        let mut frame = RECT::default();
        AdjustWindowRectExForDpi(&mut frame, STYLE, false, EX, dpi)?;
        let dx = frame.right - frame.left;
        let dy = frame.bottom - frame.top;
        let scale = (dpi as f32 / 96.)
            .min((r.right - r.left - dx - 12) as f32 / W)
            .min((r.bottom - r.top - dy - 12) as f32 / H)
            .max(0.25);
        let width = (W * scale).round() as i32 + dx;
        let height = (H * scale).round() as i32 + dy;
        let left = ((anchor.left + anchor.right - width) / 2)
            .min(r.right - width)
            .max(r.left);
        let top = ((anchor.top + anchor.bottom - height) / 2)
            .min(r.bottom - height)
            .max(r.top);
        Ok(RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        })
    }
}
pub(super) fn theme_changed() {
    if let Some(hwnd) = HANDLE.get() {
        super::title_theme(hwnd);
        refresh();
    }
}
pub(super) fn open(owner: HWND, page: Option<Page>) -> Result<()> {
    unsafe {
        if let Some(hwnd) = HANDLE.get() {
            if let Some(page) = page {
                execute(hwnd, Choice::Tab(page));
            }
            let _ = SetForegroundWindow(hwnd);
            return Ok(());
        }
        STATE.with_borrow_mut(|s| s.page = page.unwrap_or(Page::Quick));
        let mut anchor = RECT::default();
        GetWindowRect(owner, &mut anchor)?;
        let r = bounds(anchor, GetDpiForWindow(owner))?;
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let hwnd = CreateWindowExW(
            EX,
            CLASS,
            w!("DeviceSteer"),
            STYLE,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            Some(owner),
            None,
            Some(instance),
            None,
        )?;
        HANDLE.set(Some(hwnd));
        super::title_theme(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOW);
    }
    Ok(())
}
fn execute(hwnd: HWND, id: Choice) {
    let id = match id {
        Choice::ShowQuick => Choice::Tab(Page::Quick),
        Choice::ShowAudio => Choice::Tab(Page::Audio),
        Choice::ShowConnection => Choice::Tab(Page::Connection),
        other => other,
    };
    if let Choice::Tab(page) = id {
        STATE.with_borrow_mut(|s| {
            s.page = page;
            s.targets = Targets::default();
            s.down = None;
        });
        sync_timer(hwnd);
        refresh();
        return;
    }
    let mut close = false;
    APP.with(|slot| {
        let Ok(mut guard) = slot.try_borrow_mut() else {
            return;
        };
        let Some(a) = guard.as_mut() else { return };
        // A queued click must never act on the next phone or on a stale recording.
        if !STATE.with_borrow(|s| s.session == Some(a.session_key()) && s.panel(a).enabled(id))
            || a.exiting
        {
            return;
        }
        use Choice::*;
        let tool = match id {
            Tab(_) | ShowQuick | ShowAudio | ShowConnection => return,
            Pin => Tool::Pin,
            Privacy => Tool::Privacy,
            Appearance(t) => Tool::Appearance(t),
            AutoUpdates => Tool::AutoUpdates,
            CheckUpdates => Tool::CheckUpdates,
            Download(n) => {
                unsafe {
                    let _ = PostMessageW(Some(a.hwnd), OFFER_UPDATE, WPARAM(n as usize), LPARAM(1));
                }
                return;
            }
            Tools => {
                close = true;
                unsafe {
                    let _ = PostMessageW(Some(a.hwnd), POPUP, WPARAM(0), LPARAM(0));
                }
                return;
            }
            Apply(preset) => Tool::Apply(preset),
            Fit => Tool::Fit,
            BatteryCap => Tool::BatteryCap,
            Tray => Tool::Tray,
            StopMinimized => Tool::StopMinimized,
            Failover => Tool::Failover,
            PhoneOnly(_) => {
                close = true;
                Tool::Float
            }
            Keys => {
                close = true;
                Tool::Keys
            }
            Folder(video) => Tool::Folder(video),
            Edge(n) => Tool::Edge(n),
            Rate(Some(n)) => Tool::Rate(n),
            Rate(None) if a.prefs.adaptive => return,
            Rate(None) => Tool::Adaptive,
            Tune => Tool::Tune,
            Stats => Tool::Stats,
            Auto => Tool::Auto,
            Soundtrack => Tool::RecordAudio,
            Route(mode) => Tool::OutputMode(mode),
            RestartCopy => Tool::OutputMode(crate::preferences::Output::Copy),
            ReleaseReceiver => Tool::OutputMode(crate::preferences::Output::Phone),
            ChoosePhone => Tool::Bluetooth,
            RetryRoute => Tool::RetryRoute,
            SpeakerTest => Tool::TestSound,
            BluetoothSettings => Tool::BluetoothSettings,
            WifiSettings => Tool::WifiSettings,
            Mixer => Tool::Mixer,
            HotspotAddress => {
                close = true;
                Tool::HotspotAddress
            }
            RestartAndRecord => {
                a.send(Input::RestartAndRecord {
                    audio: a.prefs.record_audio,
                });
                return;
            }
            Record(start) => Tool::Capture(Command::Record(start)),
            Screenshot => Tool::Capture(Command::Screenshot),
            Wifi => Tool::Wifi,
            Refresh => {
                a.activate(Action::Refresh);
                return;
            }
            Address => {
                close = true;
                Tool::Address
            }
        };
        a.run_tool(tool);
    });
    if close {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    } else {
        refresh();
    }
}
fn dimensions(hwnd: HWND) -> (i32, i32, f32) {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut r) };
    let scale = (r.right as f32 / W).min(r.bottom as f32 / H).max(0.1);
    (r.right, r.bottom, scale)
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_SHOWWINDOW => {
                VISIBLE.set(wp.0 != 0);
                sync_timer(hwnd);
            }
            WM_DESTROY => {
                HANDLE.set(None);
                VISIBLE.set(false);
                sync_timer(hwnd);
                STATE.replace(State::default());
            }
            WM_DPICHANGED => {
                if let Ok(r) = bounds(*(lp.0 as *const RECT), wp.0 as u16 as u32) {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                refresh();
                return LRESULT(0);
            }
            WM_TIMER if wp.0 == 2 && SIGNAL.get().is_some() => {
                read_app(|a| {
                    if SIGNAL.get() != a.meter.as_ref().map(|m| m.key(Instant::now())) {
                        refresh();
                    }
                });
            }
            WM_TIMER if wp.0 == 1 && watching() => {
                sample();
                refresh();
            }
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                let (width, height, scale) = dimensions(hwnd);
                if width > 0 && height > 0 {
                    let mut c = Canvas::new(width as u32, height as u32, scale);
                    read_app(|a| {
                        STATE.with_borrow_mut(|s| {
                            if s.session != Some(a.session_key()) {
                                s.down = None;
                                s.focus = None;
                            }
                            let key = if s.page == Page::Audio && VISIBLE.get() && a.prefs.audio {
                                a.meter.as_ref().map(|m| m.key(Instant::now()))
                            } else {
                                None
                            };
                            watch_copy(hwnd, key);
                            s.targets = s.panel(a).paint(&mut c);
                            s.session = Some(a.session_key());
                        })
                    });
                    App::blit(dc, &mut c, 0, 0, width, height);
                }
                let _ = EndPaint(hwnd, &paint);
                return LRESULT(0);
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP => {
                let scale = dimensions(hwnd).2;
                let x = lp.0 as i16 as f32 / scale;
                let y = (lp.0 >> 16) as i16 as f32 / scale;
                let id = STATE.with_borrow_mut(|s| {
                    let hit = s.targets.hit(x, y);
                    s.focus = None;
                    if msg == WM_LBUTTONDOWN {
                        s.down = hit;
                        None
                    } else {
                        s.down.take().filter(|v| Some(*v) == hit)
                    }
                });
                if msg == WM_LBUTTONDOWN {
                    SetCapture(hwnd);
                } else {
                    let _ = ReleaseCapture();
                    if let Some(id) = id {
                        execute(hwnd, id);
                    }
                }
                refresh();
                return LRESULT(0);
            }
            WM_CAPTURECHANGED | WM_CANCELMODE | WM_KILLFOCUS => {
                STATE.with_borrow_mut(|s| s.down = None)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN
                if msg == WM_KEYDOWN || (wp.0 == VK_F10.0 as usize && lp.0 & (1 << 29) == 0) =>
            {
                let mut key = wp.0;
                read_app(|a| key = a.prefs.shortcuts.resolve(key));
                let first = lp.0 & (1 << 30) == 0;
                match key {
                    0x1b | 0x71 if first => {
                        let _ = DestroyWindow(hwnd);
                    }
                    0x09 | 0x25..=0x28 => {
                        let back = matches!(wp.0, 0x25 | 0x26)
                            || (wp.0 == 9 && GetKeyState(VK_SHIFT.0 as i32) < 0);
                        STATE.with_borrow_mut(|s| s.focus = s.targets.next(s.focus, back));
                        refresh();
                    }
                    0x0d | 0x20 if first => {
                        if let Some(id) = STATE.with_borrow(|s| s.focus) {
                            execute(hwnd, id);
                        }
                    }
                    0x72 if first => execute(hwnd, Choice::Screenshot),
                    0x73 if first => {
                        let mut id = None;
                        read_app(|a| id = Some(Choice::Record(!a.ui.recording)));
                        if let Some(id) = id {
                            execute(hwnd, id);
                        }
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panel_timers_follow_visibility_and_tab_and_close_cleanly() {
        // Use a message-only window so headless builders exercise our real WndProc.
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            register(instance).unwrap();
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                536,
                552,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )
            .unwrap();
            HANDLE.set(Some(hwnd));
            let app = App::new(hwnd, Preferences::read(&serde_json::Value::Null), 1.);
            APP.replace(Some(app));
            let send = |msg, w| SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(0)));
            send(WM_SHOWWINDOW, 1);
            assert!(watching());
            execute(hwnd, Choice::Tab(Page::Sound));
            assert!(!watching());
            execute(hwnd, Choice::Tab(Page::Audio));
            watch_copy(hwnd, Some("p5.wait"));
            assert!(SIGNAL.get().is_some() && !watching());
            execute(hwnd, Choice::Tab(Page::Performance));
            assert!(watching() && SIGNAL.get().is_none());
            send(WM_SHOWWINDOW, 0);
            assert!(!watching());
            send(WM_SHOWWINDOW, 1);
            send(WM_KEYDOWN, 0x1b);
            assert!(!watching() && HANDLE.get().is_none());
            APP.replace(None);
        }
    }
}
