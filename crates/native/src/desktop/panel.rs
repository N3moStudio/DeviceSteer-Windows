//! A modeless owned window keeps settings usable over every video backend.
//! No nested event loop, and no timer when the graphs are out of sight.
use super::{tools::Tool, *};
use crate::settings::finder::{Finder, ROWS};
use crate::settings::{Chart, Choice, H, Page, Panel, TabState, Targets, W};
use std::cell::Cell;
const CLASS: windows::core::PCWSTR = w!("DeviceSteer.Settings");
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0);
const EX: WINDOW_EX_STYLE = WS_EX_TOOLWINDOW;
thread_local! {
    static HANDLE:Cell<Option<HWND>>=const {Cell::new(None)};
    static VISIBLE:Cell<bool>=const {Cell::new(false)};
    static PROBES: Cell<Probes> = const {Cell::new(Probes::Off)};
    static TRACK:Cell<bool>=const {Cell::new(false)};
    static SIGNAL:Cell<Option<&'static str>>=const {Cell::new(None)};
    static STATE:RefCell<State>=RefCell::new(State::default());
}
#[derive(Default)]
struct State {
    page: Page,
    finder: Finder,
    slide: Option<(Page, Instant)>,
    hover: Option<Choice>,
    focus: Option<Choice>,
    down: Option<Choice>,
    targets: Targets,
    chart: Chart,
    monitor: Monitor,
    frames: Option<(usize, usize, u64, Instant)>,
    session: Option<(usize, usize, Mode)>,
}
impl State {
    fn tab_state(&self) -> TabState {
        TabState {
            motion: self
                .slide
                .map(|(page, start)| (page, start.elapsed().as_secs_f32() / DURATION)),
            hover: self.hover,
            focus: self.focus,
            down: self.down,
        }
    }

    fn clear_pointer(&mut self) {
        self.down = None;
        self.hover = None;
    }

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
pub(super) fn probe_mode() -> Probes {
    PROBES.get()
}
pub(super) fn measuring() -> bool {
    probe_mode() == Probes::Connection
}
fn sync_timer(hwnd: HWND) {
    let mode = if VISIBLE.get() {
        STATE.with_borrow(|s| match s.page {
            Page::Connection => Probes::Connection,
            Page::Workspace => Probes::Battery,
            _ => Probes::Off,
        })
    } else {
        Probes::Off
    };
    if PROBES.replace(mode) != mode {
        APP.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut()
                && let Some(a) = guard.as_mut()
            {
                a.ui.battery = None;
                a.ui.quality = None;
                a.ui.reply_ms = None;
                a.last_quality = None;
                a.last_reply = None;
                if !a.prefs.stats || a.ui.floating {
                    a.ui.local_delay = None;
                }
                a.sync_status();
                a.update_limit();
            }
        });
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

// A Settings click can otherwise open the red Windows close target right
// under the cursor, so a second click closes the panel immediately. Keep
// the original centering whenever the pointer is clear of that corner.
fn avoid_close_target(r: RECT, work: RECT, dpi: u32, pointer: POINT) -> RECT {
    let px = |dip: i32| (dip * dpi as i32 + 95) / 96;
    let pad = px(6);
    let left = r.right - px(60);
    let bottom = r.top + px(40);
    if !(left..r.right + pad).contains(&pointer.x) || !(r.top - pad..bottom).contains(&pointer.y) {
        return r;
    }
    // Prefer moving down or sideways so the pointer also stays off the
    // client controls. Never place a caption outside the monitor work area.
    for (dx, dy) in [
        (0, pointer.y + pad + 1 - r.top),
        (pointer.x - r.right - pad, 0),
        (pointer.x - left + 1, 0),
        (0, pointer.y - bottom),
    ] {
        let moved = RECT {
            left: r.left + dx,
            right: r.right + dx,
            top: r.top + dy,
            bottom: r.bottom + dy,
        };
        if moved.left >= work.left
            && moved.top >= work.top
            && moved.right <= work.right
            && moved.bottom <= work.bottom
        {
            return moved;
        }
    }
    r
}

// Reduce the client scale on small screens so every control remains reachable.
fn bounds(anchor: RECT, dpi: u32, opening: bool) -> Result<RECT> {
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
        let bounds = RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        let mut cursor = POINT::default();
        if opening && GetCursorPos(&mut cursor).is_ok() {
            Ok(avoid_close_target(bounds, r, dpi, cursor))
        } else {
            Ok(bounds)
        }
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
        let r = bounds(anchor, GetDpiForWindow(owner), true)?;
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let hwnd = CreateWindowExW(
            EX,
            CLASS,
            w!("DeviceSteer · Settings"),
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
// A five-tick transition on the 42-point tab strip. Video and the larger
// settings canvas stay untouched. Follow Windows' reduced-motion preference.
const SLIDE: usize = 3;
const DURATION: f32 = 0.144;
fn transition(hwnd: HWND, from: Page, to: Page) -> Option<(Page, Instant)> {
    unsafe {
        let _ = KillTimer(Some(hwnd), SLIDE);
        if !VISIBLE.get() || from.indicator()? == to.indicator()? {
            return None;
        }
        let mut enabled = 0i32;
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut i32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
        if enabled == 0 || SetTimer(Some(hwnd), SLIDE, 28, None) == 0 {
            return None;
        }
    }
    Some((from, Instant::now()))
}
fn execute(hwnd: HWND, id: Choice) {
    let mut highlight = None;
    let id = match id {
        Choice::Close => {
            let _ = unsafe { DestroyWindow(hwnd) };
            return;
        }
        Choice::ClearSearch | Choice::MoreResults(_) => {
            STATE.with_borrow_mut(|s| {
                if s.page != Page::Search {
                    return;
                }
                match id {
                    Choice::ClearSearch => s.finder = Finder::default(),
                    Choice::MoreResults(true)
                        if s.finder.offset + ROWS < s.finder.matches().len() =>
                    {
                        s.finder.offset += ROWS
                    }
                    Choice::MoreResults(false) => {
                        s.finder.offset = s.finder.offset.saturating_sub(ROWS)
                    }
                    _ => {}
                }
                s.focus = None;
                s.down = None;
                s.hover = None;
                s.targets = Targets::default();
            });
            refresh();
            return;
        }
        Choice::Match(i) => {
            let Some(e) = Finder::entry(i) else {
                return;
            };
            if !STATE.with_borrow(|s| {
                s.page == Page::Search
                    && s.finder
                        .matches()
                        .into_iter()
                        .skip(s.finder.offset)
                        .take(ROWS)
                        .any(|v| v == i)
            }) {
                return;
            }
            if matches!(e.3, Choice::Submenu(_)) {
                e.3
            } else {
                highlight = Some(e.3);
                Choice::Tab(e.2)
            }
        }

        Choice::ShowQuick => Choice::Tab(Page::Quick),
        Choice::ShowAudio => Choice::Tab(Page::Audio),
        Choice::ShowConnection => Choice::Tab(Page::Connection),
        other => other,
    };
    if let Choice::Tab(page) = id {
        STATE.with_borrow_mut(|s| {
            s.slide = transition(hwnd, s.page, page);
            s.page = page;
            s.hover = None;
            s.focus = highlight;
            s.targets = Targets::default();
            s.down = None;
        });
        sync_timer(hwnd);
        refresh();
        return;
    }
    let mut close = false;
    let mut removal = None;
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
            Close | ClearSearch | Match(_) | MoreResults(_) | Tab(_) | ShowQuick | ShowAudio
            | ShowConnection => return,
            AudioOnly | Fullscreen | Bindings | History | ExportReport => {
                match id {
                    AudioOnly => a.activate(Action::AudioOnly),
                    Fullscreen => a.activate(Action::Fullscreen),
                    Bindings => a.edit_bindings(),
                    History | ExportReport => unsafe {
                        let _ = PostMessageW(
                            Some(a.hwnd),
                            if id == History {
                                recovery::HISTORY
                            } else {
                                recovery::EXPORT
                            },
                            WPARAM(0),
                            LPARAM(0),
                        );
                    },
                    _ => unreachable!(),
                }
                close = true;
                return;
            }
            ApplyAdvice => {
                a.apply_calibration();
                return;
            }
            NewWifi => {
                a.activate(Action::Pair);
                close = true;
                return;
            }
            CyclePhone => {
                a.activate(Action::Next);
                return;
            }
            ForgetPhone | ResetWifi => {
                removal = pairings::Request::new(a, id == ResetWifi);
                return;
            }
            AdaptiveSize => Tool::AutoSize,
            Accent(_) | Corners(_) | Launch | Cable | Snap | Profiles | SaveHistory => {
                match id {
                    Accent(n) => {
                        a.prefs.accent = n;
                        a.follow_theme();
                    }
                    Corners(n) => {
                        a.prefs.corners = n;
                        floating::set_corners(a.hwnd, n);
                    }
                    Launch => a.prefs.launch = !a.prefs.launch,
                    Cable => a.prefs.cable = !a.prefs.cable,
                    Snap => a.prefs.snap = !a.prefs.snap,
                    SaveHistory => a.prefs.save_history = !a.prefs.save_history,
                    Profiles => {
                        a.prefs.profiles = !a.prefs.profiles;
                        a.update_pacing();
                    }
                    _ => unreachable!(),
                }
                a.save();
                a.redraw();
                return;
            }
            Benchmark => {
                a.toggle_benchmark();
                return;
            }
            CheckAudio => {
                a.sound_check();
                return;
            }
            ViewOnly => {
                a.activate(Action::ViewOnly);
                return;
            }
            Customize | Study | Share => {
                if id == Customize {
                    a.customize();
                } else {
                    a.activate(if id == Study {
                        Action::Study
                    } else {
                        Action::Share
                    });
                }
                close = true;
                // Close outside the App borrow so focus can return to the viewer.
                return;
            }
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
            Tools | Submenu(_) => {
                let section = if let Submenu(kind) = id {
                    kind as usize
                } else {
                    0
                };
                close = true;
                unsafe {
                    let _ = PostMessageW(Some(a.hwnd), POPUP, WPARAM(section), LPARAM(0));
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
    if let Some(request) = removal {
        request.confirm(hwnd);
    }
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
                if wp.0 == 0 {
                    STATE.with_borrow_mut(State::clear_pointer);
                }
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
                STATE.with_borrow_mut(|s| {
                    s.clear_pointer();
                    s.targets = Targets::default();
                });
                if let Ok(r) = bounds(*(lp.0 as *const RECT), wp.0 as u16 as u32, false) {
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
            WM_TIMER if wp.0 == SLIDE => {
                let (width, _, scale) = dimensions(hwnd);
                let mut finished = true;
                STATE.with_borrow_mut(|s| {
                    let tabs = s.tab_state();
                    let Some((_, t)) = tabs.motion else {
                        return;
                    };
                    finished = t >= 1. || !VISIBLE.get() || width <= 0;
                    if finished {
                        s.slide = None;
                    }
                    if !VISIBLE.get() || width <= 0 {
                        return;
                    }
                    let h = (44. * scale).ceil() as i32;
                    let dc = GetDC(Some(hwnd));
                    if !dc.0.is_null() {
                        let mut c = Canvas::new(width as u32, h as u32, scale);
                        s.page.draw_tabs(&mut c, 1., tabs);
                        App::blit(dc, &mut c, 0, (67. * scale).round() as i32, width, h);
                        let _ = ReleaseDC(Some(hwnd), dc);
                    }
                });
                if finished {
                    let _ = KillTimer(Some(hwnd), SLIDE);
                }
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
                                s.clear_pointer();
                                s.focus = None;
                            }
                            let key = if s.page == Page::Audio && VISIBLE.get() && a.prefs.audio {
                                a.meter.as_ref().map(|m| m.key(Instant::now()))
                            } else {
                                None
                            };
                            watch_copy(hwnd, key);
                            s.targets = s.panel(a).paint(&mut c, &s.finder);
                            if s.slide.is_some() || s.hover.is_some_and(Choice::main_tab) {
                                s.page.draw_tabs(&mut c, 68., s.tab_state());
                            }
                            if let Some((b, id)) =
                                s.targets.0.iter().find(|(_, v)| Some(*v) == s.hover)
                                && !id.main_tab()
                            {
                                let y = b.1 + b.3 - 3.;
                                let ink = if s.down == s.hover {
                                    crate::draw::WHITE
                                } else {
                                    crate::draw::DIM
                                };
                                c.line(
                                    &[(b.0 + 10., y), (b.0 + b.2 - 10., y)],
                                    ink,
                                    if s.down.is_some() { 2.5 } else { 1. },
                                );
                            }
                            s.session = Some(a.session_key());
                        })
                    });
                    App::blit(dc, &mut c, 0, 0, width, height);
                }
                let _ = EndPaint(hwnd, &paint);
                return LRESULT(0);
            }
            WM_CHAR if STATE.with_borrow(|s| s.page == Page::Search) => {
                if let Some(ch) = char::from_u32(wp.0 as u32) {
                    STATE.with_borrow_mut(|s| {
                        if s.finder.type_char(ch) {
                            s.focus = s.finder.matches().first().map(|&i| Choice::Match(i));
                            s.hover = None;
                            s.down = None;
                            s.targets = Targets::default();
                            refresh();
                        }
                    });
                }
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let scale = dimensions(hwnd).2;
                STATE.with_borrow_mut(|s| {
                    let hit = s.targets.hit(
                        lp.0 as i16 as f32 / scale,
                        (lp.0 >> 16) as i16 as f32 / scale,
                    );
                    if hit != s.hover {
                        if s.hover.is_none() {
                            track_leave(hwnd);
                        }
                        s.hover = hit;
                        refresh();
                    }
                });
                return LRESULT(0);
            }
            MOUSE_LEAVE => {
                STATE.with_borrow_mut(|s| s.hover = None);
                refresh();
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
                        s.hover = hit;
                        s.down = hit;
                        None
                    } else {
                        s.down.take().filter(|v| Some(*v) == hit)
                    }
                });
                if msg == WM_LBUTTONDOWN {
                    track_leave(hwnd);
                    SetCapture(hwnd);
                    if GetCapture() != hwnd {
                        STATE.with_borrow_mut(State::clear_pointer);
                    }
                } else if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                    if let Some(id) = id {
                        execute(hwnd, id);
                    }
                }
                refresh();
                return LRESULT(0);
            }
            WM_CAPTURECHANGED | WM_CANCELMODE | WM_KILLFOCUS => {
                STATE.with_borrow_mut(|s| {
                    s.down = None;
                    if msg != WM_CAPTURECHANGED {
                        s.hover = None;
                        s.focus = None;
                    }
                });
                refresh();
            }
            WM_KEYDOWN | WM_SYSKEYDOWN
                if msg == WM_KEYDOWN || (wp.0 == VK_F10.0 as usize && lp.0 & (1 << 29) == 0) =>
            {
                let mut key = wp.0;
                read_app(|a| key = a.prefs.shortcuts.resolve(key));
                let first = lp.0 & (1 << 30) == 0;
                let searching = STATE.with_borrow(|s| s.page == Page::Search);
                if searching && wp.0 == 0x20 {
                    return LRESULT(0); // TranslateMessage will deliver the space as WM_CHAR
                }
                if wp.0 == 0x46 && GetKeyState(VK_CONTROL.0 as i32) < 0 {
                    execute(hwnd, Choice::Tab(Page::Search));
                    return LRESULT(0);
                }
                match key {
                    0x1b if first && searching => execute(hwnd, Choice::Tab(Page::Quick)),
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
    fn opening_settings_keeps_the_pointer_outside_the_close_button() {
        let work = RECT {
            left: -1920,
            top: -240,
            right: 0,
            bottom: 840,
        };
        for dpi in [96, 120, 144, 192] {
            for (right, top) in [(-350, -105), (0, -240), (-4, -50)] {
                let r = RECT {
                    left: right - 800,
                    right,
                    top,
                    bottom: top + 890,
                };
                let cursor = POINT {
                    x: right - 18,
                    y: top + 12,
                };
                let next = avoid_close_target(r, work, dpi, cursor);
                assert!(next.left >= work.left && next.right <= work.right);
                assert!(next.top >= work.top && next.bottom <= work.bottom);
                assert_eq!(next.right - next.left, 800);
                assert_eq!(next.bottom - next.top, 890);
                assert!(
                    cursor.y < next.top
                        || cursor.x >= next.right
                        || cursor.x < next.right - 60 * dpi as i32 / 96
                );
                let center = POINT {
                    x: right - 400,
                    y: top + 445,
                };
                let same = avoid_close_target(r, work, dpi, center);
                assert_eq!((same.left, same.top), (r.left, r.top));
            }
        }
        // Even a tightly fitted display can use horizontal clearance.
        let r = RECT {
            left: -1500,
            top: -240,
            right: 0,
            bottom: 840,
        };
        let cursor = POINT { x: -22, y: -224 };
        assert!(avoid_close_target(r, work, 144, cursor).right < cursor.x);
    }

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
            for msg in [WM_CANCELMODE, WM_KILLFOCUS] {
                STATE.with_borrow_mut(|s| {
                    s.hover = Some(Choice::Tools);
                    s.focus = Some(Choice::Tools);
                    s.down = Some(Choice::Tools);
                });
                send(msg, 0);
                send(WM_LBUTTONUP, 0);
                assert!(
                    STATE.with_borrow(|s| s.down.is_none()
                        && s.focus.is_none()
                        && s.hover.is_none())
                );
                assert_eq!(HANDLE.get(), Some(hwnd));
            }
            for page in [
                Page::Quick,
                Page::Performance,
                Page::Sound,
                Page::Audio,
                Page::Connection,
                Page::General,
            ] {
                execute(hwnd, Choice::Tab(page));
                assert_eq!(STATE.with_borrow(|s| s.page), page);
                assert_eq!(HANDLE.get(), Some(hwnd));
            }
            execute(hwnd, Choice::Tab(Page::Search));
            assert!(!watching());
            for ch in "battery limit".chars() {
                send(WM_CHAR, ch as usize);
            }
            assert!(STATE.with_borrow(|s| s.finder.query == "battery limit"));
            send(WM_KEYDOWN, 13);
            assert!(STATE.with_borrow(|s|s.page==Page::General && s.focus==Some(Choice::BatteryCap)));
            assert!(APP.with_borrow(|s| s.as_ref().unwrap().prefs.battery_cap));
            execute(hwnd, Choice::Tab(Page::Search));
            execute(hwnd, Choice::ClearSearch);
            assert!(STATE.with_borrow(|s| s.finder.query.is_empty()));
            execute(hwnd, Choice::Tab(Page::Sound));
            assert!(!watching());
            execute(hwnd, Choice::Tab(Page::Audio));
            watch_copy(hwnd, Some("p5.wait"));
            assert!(SIGNAL.get().is_some() && !watching());
            execute(hwnd, Choice::Tab(Page::Performance));
            assert!(watching() && SIGNAL.get().is_none());
            assert_eq!(probe_mode(), Probes::Off);
            execute(hwnd, Choice::Tab(Page::Workspace));
            assert_eq!(probe_mode(), Probes::Battery);
            assert!(!watching());
            execute(hwnd, Choice::Tab(Page::Connection));
            assert!(measuring() && !watching());
            send(WM_SHOWWINDOW, 0);
            assert!(!watching());
            assert_eq!(probe_mode(), Probes::Off);
            send(WM_SHOWWINDOW, 1);
            send(WM_KEYDOWN, 0x1b);
            assert!(!watching() && HANDLE.get().is_none());
            APP.replace(None);
        }
    }
}
