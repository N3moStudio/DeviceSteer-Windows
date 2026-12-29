//! HWND host. The UI thread sleeps in GetMessage between user or connection events.
mod address;
mod bindings;
mod bluetooth;
mod captures;
mod connect17;
mod customize;
mod entry;
mod experience;
mod hotspot;
pub(crate) use hotspot::wifi_index;
mod profiles;
mod recovery;
mod soundcheck;
mod study;
mod taskbar;
mod window18;
use experience::{offer_update, title_theme};
mod pairings;
mod panel;
mod power;
mod sharing;
mod toolbar;
mod tools;
mod tray;
use crate::{
    capture::{Command, Update},
    controls::{Choice, DragBatch, Edge, Focus, Pan, Route, Wheel, WheelBatch, ZoomBatch},
    draw::Canvas,
    engine::{Event, Input, Job, Notify, Probes, Worker},
    floating,
    layout::{Box2, key_usage},
    metrics::Monitor,
    picture::{Picture, Rotated},
    preferences::Preferences,
    ui::*,
    video::{Layer, Video},
};
use devicesteer_core::{Button, Display, TouchPhase};
use std::{
    cell::RefCell,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{LibraryLoader::GetModuleHandleW, WinRT::*},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, Result, w},
};
const MOUSE_LEAVE: u32 = 0x02A3;
fn track_leave(hwnd: HWND) {
    let mut request = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    let _ = unsafe { TrackMouseEvent(&mut request) };
}
// Run ShowWindow outside the App borrow so WM_SIZE can update the
// viewer and release capture synchronously.
const MINIMIZE_VIEWER: u32 = WM_APP + 92;
const EDGE_TIMER: usize = 1;
const WAKE: u32 = WM_APP + 28;
const KEYS_MENU: u32 = WM_APP + 36;
const SETTINGS: u32 = WM_APP + 34;
const POPUP: u32 = WM_APP + 29;
const ADDRESS: u32 = WM_APP + 30;
const SPEAKERS: u32 = WM_APP + 31;
const UPDATE_READY: u32 = WM_APP + 33;
const OFFER_UPDATE: u32 = WM_APP + 38;
const APP_FOCUS: u32 = WM_APP + 39;
const STATUS_TIMER: usize = 8;
const PAIR_TIMER: usize = 9;
type ReleaseCheck = std::result::Result<Option<crate::updates::Release>, ()>;
const BT_READY: u32 = WM_APP + 32;
const STATS_TIMER: usize = 2;
const PINCH_TIMER: usize = 3;
const TOAST_TIMER: usize = 4;
const USB_TIMER: usize = 5;
const ANIM_TIMER: usize = 6;
const TRIM_TIMER: usize = 7;
const TRIM_DELAY: Duration = Duration::from_secs(3);
fn settings_path() -> std::path::PathBuf {
    devicesteer_core::paths::state_dir().join("preview-settings.json")
}

struct Rounded {
    region: HRGN,
    geometry: [i32; 5],
}
impl Drop for Rounded {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.region.into());
        }
    }
}

thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
struct App {
    recovery: recovery::State,
    window18: window18::State,
    binding_keys: bindings::Held,
    hwnd: HWND,
    connect17: connect17::State,
    profile17: profiles::State,
    ui: Ui,
    lang: Catalog,
    view: View,
    worker: Option<Worker>,
    exiting: bool,
    video: Option<Video>,
    direct: Option<crate::video::Direct>,
    picture: Option<Picture>,
    mailbox: Option<crate::picture::Mailbox>,
    checking: Option<mpsc::Receiver<ReleaseCheck>>,
    update: Option<ReleaseCheck>,
    offer_on_idle: bool,
    resize_canvas: Option<Canvas>,
    last_cpu_frame: Option<Instant>,
    moving: bool,
    minimized: bool,
    inactive: bool,
    status_timer: bool,
    last_quality: Option<Instant>,
    last_reply: Option<Instant>,
    turned: Rotated,
    reduction: crate::reduction::Reduction,
    layer: Option<Layer>,
    display: Option<Display>,
    generation: usize,
    wake_watch: Option<tokio::sync::oneshot::Sender<()>>,
    windows_discovery: Option<tokio::sync::oneshot::Sender<()>>,
    animation: Option<Instant>,
    sprite: Option<Canvas>,
    tx: mpsc::Sender<(usize, Option<usize>, Event)>,
    rx: mpsc::Receiver<(usize, Option<usize>, Event)>,
    pressed: Option<Action>,
    finger: bool,
    focus: Option<Focus>,
    entry: Option<crate::passcode::Permit>,
    edge: Option<Edge>,
    pan: Pan,
    wheel: WheelBatch,
    drag: DragBatch,
    moved: Instant,
    scale: f32,
    error: Option<String>,
    epoch: usize,
    input_revision: usize,
    prefs: Preferences,
    monitor: Monitor,
    profiles: crate::preferences::Profiles,
    refresh_hz: u32,
    low_battery: bool,
    since: Instant,

    sync: bool,
    dim: bool,
    right: bool,
    pinch: ZoomBatch,
    corners: Option<Rounded>,
    share: Option<sharing::Share>,
    meter: Option<Arc<crate::audio::Meter>>,
    testing_sound: bool,
    tone_result: Option<bool>,
    audio_tried: bool,
    setup_hint: bool,
    fit_initial: bool,
    layout_size: (f32, f32),
    bt: bluetooth::State,
}
impl App {
    fn new(hwnd: HWND, prefs: Preferences, scale: f32) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            hwnd,
            recovery: Default::default(),
            window18: Default::default(),
            binding_keys: Default::default(),
            connect17: Default::default(),
            profile17: Default::default(),
            ui: Ui {
                toolbar: prefs.toolbar,
                side: prefs.side,
                pinned: floating::pinned(hwnd),
                stop_minimized: prefs.stop_minimized,
                hidden: prefs.hidden,
                backend: prefs.backend,
                reversed: prefs.wheel.reversed,
                ..Default::default()
            },
            lang: Catalog::load("en"),
            view: View::default(),
            worker: None,
            exiting: false,
            video: None,
            direct: None,
            picture: None,
            mailbox: None,
            checking: None,
            update: None,
            offer_on_idle: false,
            resize_canvas: None,
            last_cpu_frame: None,
            moving: false,
            minimized: false,
            inactive: false,
            status_timer: false,
            last_quality: None,
            last_reply: None,
            turned: Rotated::default(),
            reduction: Default::default(),
            layer: None,
            display: None,
            generation: 0,
            wake_watch: None,
            windows_discovery: None,
            animation: None,
            sprite: None,
            tx,
            rx,
            pressed: None,
            finger: false,
            focus: None,
            entry: None,
            edge: None,
            pan: Pan::default(),
            wheel: WheelBatch::default(),
            drag: DragBatch::default(),
            moved: Instant::now(),
            scale,
            error: None,
            epoch: 0,
            input_revision: 0,
            prefs,
            monitor: Monitor::default(),
            profiles: Default::default(),
            refresh_hz: power::refresh_rate(hwnd),
            low_battery: power::low_battery(),
            since: Instant::now(),

            sync: false,
            dim: false,
            right: false,
            pinch: ZoomBatch::default(),
            corners: None,
            share: None,
            meter: None,
            testing_sound: false,
            tone_result: None,
            audio_tried: false,
            setup_hint: false,
            fit_initial: false,
            layout_size: (0., 0.),
            bt: bluetooth::State::Off,
        }
    }
    fn preferences(&self) -> Preferences {
        let mut p = self.prefs;
        p.toolbar = self.ui.toolbar;
        p.side = self.ui.side;
        p.hidden = self.ui.hidden;
        p.backend = self.ui.backend;
        p.wheel.reversed = self.ui.reversed;
        p
    }
    fn restore_output(&mut self) {
        // Try a saved receiver once per live, unlocked session. Repainting,
        // unlocking again and switching apps must never reclaim audio.
        if self.audio_tried
            || self.minimized
            || !self.ui.live()
            || self.ui.locked
            || self.ui.paused
            || self.exiting
        {
            return;
        }
        self.audio_tried = true;
        if self.prefs.laptop && !self.prefs.audio {
            bluetooth::reconnect(self);
            if !self.setup_hint
                && self.bt.needs_setup()
                && !self.ui.floating
                && self.ui.toast.is_empty()
            {
                self.setup_hint = true;
                self.note("Settings → Audio".into());
            }
        }
    }
    fn apply_phone_profile(&mut self) {
        let old = self.preferences();
        let id = self.ui.device().map(|d| d.udid.as_str());
        self.prefs = self.profiles.select(id, old);
        self.ui.backend = self.prefs.backend;
        self.ui.reversed = self.prefs.wheel.reversed;
        self.pan = Pan::default();
    }
    fn save(&self) {
        let mut window = floating::save(self.hwnd);
        window["rails"] = toolbar::save();
        window["workspace"] = (!self.fit_initial).into();
        let mut v = self.profiles.write(self.preferences(), window);
        self.connect17.store(&mut v, self.prefs.launch);
        let path = settings_path();
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        if std::fs::write(&tmp, v.to_string()).is_ok() {
            let _ = std::fs::rename(tmp, path);
        }
    }
    fn toggle_pin(&mut self) {
        if self.ui.mode == Mode::Pair || self.fullscreen() {
            return;
        }
        floating::set_pinned(self.hwnd, !floating::pinned(self.hwnd));
        self.ui.pinned = floating::pinned(self.hwnd);
        if !self.ui.floating {
            self.note(
                self.lang
                    .t(if self.ui.pinned { "p6.on" } else { "p6.off" })
                    .into(),
            );
        }
        self.save();
        toolbar::sync(self);
    }
    // One low-frequency timer per burst, never one timer reset per frame.
    // Keep the displayed picture for expose/restore on a stationary phone.
    fn track_cpu_frame(&mut self) {
        if self.last_cpu_frame.is_none()
            && unsafe {
                SetTimer(
                    Some(self.hwnd),
                    TRIM_TIMER,
                    TRIM_DELAY.as_millis() as u32,
                    None,
                )
            } == 0
        {
            return;
        }
        self.last_cpu_frame = Some(Instant::now());
    }
    fn end_trim(&mut self) {
        // Also release the optional screen-size cache on idle, stop,
        // occlusion, minimization or privacy cover.
        self.reduction = Default::default();
        if self.last_cpu_frame.take().is_some() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TRIM_TIMER);
            }
        }
    }
    fn trim_idle(&mut self) {
        if self
            .last_cpu_frame
            .is_some_and(|at| at.elapsed() >= TRIM_DELAY)
        {
            self.end_trim();
            if let Some(m) = &self.mailbox {
                m.trim_spare();
            }
        }
    }
    fn update_pacing(&self) {
        if let Some(m) = self.mailbox.as_ref() {
            m.set_pacing(self.profile_pacing(m));
        }
    }
    fn probe_mode(&self) -> Probes {
        if self.ui.live() && !self.minimized && !self.exiting && !self.covered() {
            panel::probe_mode()
        } else {
            Probes::Off
        }
    }
    fn update_limit(&self) {
        self.sync_occlusion();
        if let Some(worker) = &self.worker {
            worker.set_probes(self.probe_mode());
        }
        if let Some(mailbox) = &self.mailbox {
            mailbox.set_statistics(
                (self.prefs.stats && !self.ui.floating || panel::measuring())
                    && !self.minimized
                    && !self.covered()
                    && !self.occluded()
                    && !self.ui.audio_only,
            );
            mailbox.set_window_state(
                self.minimized || self.covered() || self.occluded() || self.ui.audio_only,
                self.moving,
            );
            self.update_pacing();
        }
    }
    fn size_changed(&mut self, minimized: bool) {
        if self.minimized != minimized {
            self.minimized = minimized;
            self.sync_window_pin();
            self.sync_status();
            if minimized {
                self.cancel_startup();
                self.cancel_benchmark();
                self.end_trim();
                self.wake_watch.take();
                self.turned = Rotated::default();
            } else {
                self.watch_saved();
                self.restore_output();
            }
            self.sync_pair_timer();
            self.sync_usb_change();
            self.moving = false;
            self.resize_canvas = None;
            self.sync_animation();
            self.update_limit();
            if minimized {
                if self.ui.waiting_wifi
                    || (self.prefs.stop_minimized
                        && matches!(self.ui.mode, Mode::Live | Mode::Starting))
                {
                    self.stop();
                    return;
                }
                self.leave_viewer();
            } else if self.ui.floating {
                floating::aspect(self.hwnd, self.ui.aspect);
                toolbar::sync(self);
            }
            self.reset_stats();
        }
        if !minimized {
            self.redraw();
        }
    }
    fn update_label(&self) -> Option<String> {
        if let Some(text) = experience::download_label() {
            return Some(text);
        }
        if self.checking.is_some() {
            return Some(self.lang.t("p10.checking").into());
        }
        Some(match self.update? {
            Ok(Some(release)) => format!(
                "{} · Preview {}",
                self.lang.t("p10.available"),
                release.version
            ),
            Ok(None) => self.lang.t("p10.none").into(),
            Err(()) => self.lang.t("p10.failed").into(),
        })
    }
    fn check_updates(&mut self, manual: bool) {
        if self.checking.is_some() || experience::downloading() {
            return;
        }
        experience::clear_download_label();
        let (sender, receiver) = mpsc::channel();
        let hwnd = self.hwnd.0 as usize;
        if std::thread::Builder::new()
            .spawn(move || {
                if sender.send(crate::updates::check()).is_ok() {
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd as _)),
                            UPDATE_READY,
                            WPARAM(usize::from(manual)),
                            LPARAM(0),
                        );
                    }
                }
            })
            .is_ok()
        {
            self.checking = Some(receiver);
        } else {
            self.update = Some(Err(()));
            if manual {
                self.note(self.lang.t("p10.failed").into());
            }
        }
        self.sync_update();
    }
    // An automatic response often races the initial device scan. Wait for
    // the idle, foreground viewer without interrupting a live session.
    fn offer_when_idle(&mut self) {
        if self.offer_on_idle
            && self.ui.recovery_offer.is_none()
            && !self.exiting
            && self.ui.idle()
            && !self.inactive
            && !self.minimized
            && self.prefs.updates
            && let Some(version) = self.ui.next_version
            && unsafe { GetForegroundWindow() == self.hwnd }
        {
            self.offer_on_idle = false;
            unsafe {
                let _ = PostMessageW(
                    Some(self.hwnd),
                    OFFER_UPDATE,
                    WPARAM(version as usize),
                    LPARAM(0),
                );
            }
        }
    }
    fn sync_update(&mut self) {
        self.ui.checking_updates = self.checking.is_some() || experience::downloading();
        self.ui.next_version = if self.ui.checking_updates {
            None
        } else {
            self.update
                .and_then(|r| r.ok().flatten())
                .map(|r| r.version)
        };
        self.ui.update_text = self.update_label();
        panel::refresh();
        self.redraw();
    }
    fn note(&mut self, text: String) {
        self.ui.toast = text;
        unsafe {
            let _ = SetTimer(Some(self.hwnd), TOAST_TIMER, 3200, None);
        }
        self.redraw();
    }
    fn reset_stats(&mut self) {
        self.update_limit();
        self.ui.stats.clear();
        self.ui.local_delay = None;
        self.ui.skipped = 0;
        self.sync_status();
        if let Some(m) = &self.mailbox {
            m.take_stats();
        }
        self.monitor = Monitor::default();
        self.since = Instant::now();
        unsafe {
            let _ = KillTimer(Some(self.hwnd), STATS_TIMER);
            if self.ui.live()
                && !self.minimized
                && !self.ui.audio_only
                && self.prefs.stats
                && !self.ui.floating
            {
                self.monitor.sample();
                let _ = SetTimer(Some(self.hwnd), STATS_TIMER, 1010, None);
            }
        }
    }
    fn stats(&mut self) {
        if !self.ui.live() || self.minimized || !self.prefs.stats || self.ui.floating {
            return;
        }
        let usage = self.monitor.sample();
        let cpu = usage
            .cpu_percent
            .map(|f| format!("{f:.1}%"))
            .unwrap_or("—".into());
        let mem = usage
            .working_set_mib
            .map(|n| format!("{n:.0} MiB"))
            .unwrap_or("—".into());
        let (count, p95) = self.mailbox.as_ref().map_or((0, None), |m| m.take_stats());
        self.ui.local_delay = p95;
        let fps = count as f32 / self.since.elapsed().as_secs_f32().max(0.01);
        self.since = Instant::now();
        self.ui.stats = format!("CPU {cpu}   ·   {mem}");
        if let Some(p) = &self.picture {
            let latency = p95.map_or_else(|| "—".into(), |ms| format!("p95 {ms} ms"));
            self.ui.stats.push_str(&format!(
                "   ·   {fps:.0} FPS   ·   {latency}   ·   ↓{}",
                self.mailbox.as_ref().map_or(0, |m| m.skipped())
            ));
            if self.ui.details || !self.ui.hidden {
                self.ui.stats.push_str(&format!(
                    "   ·   {}×{} → {}×{}",
                    p.decoded.0, p.decoded.1, p.w, p.h
                ));
            }
        }
        self.redraw();
    }
    fn reset_input(&mut self) {
        self.stop_entry();
        self.binding_keys = Default::default();
        self.take_edge();
        self.cut_wheel();
        self.drag.cancel();
        self.pan = Pan::default();
        self.finger = false;
        self.pressed = None;
        self.right = false;
        if let Some(f) = self.focus.take() {
            f.cancel();
        }
        self.ui.keyboard = false;
        unsafe {
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
        }
    }
    fn leave_viewer(&mut self) {
        self.clear_recovery_focus();
        let typing = self.focus.is_some();
        // A switch in the middle of a drag can consume the matching button-up.
        // Return capture to Windows before sending any cleanup to the phone.
        self.reset_input();
        self.send(Input::Release);
        if typing {
            self.send(Input::Detach);
            self.redraw();
        }
    }
    fn acknowledge(&mut self) {
        if let Some(p) = &self.picture {
            self.send(Input::Presented(p.arrived.unwrap_or_else(Instant::now)));
        }
    }
    fn notify(&self) -> Notify {
        let tx = self.tx.clone();
        let hwnd = self.hwnd.0 as usize;
        let generation = self.generation;
        Arc::new(move |event| {
            if tx.send((generation, None, event)).is_ok() {
                // Only a wake-up flag crosses the window boundary. No posted addresses.
                let _ = unsafe { PostMessageW(Some(HWND(hwnd as _)), WAKE, WPARAM(0), LPARAM(0)) };
            }
        })
    }
    fn redraw(&self) {
        tray::sync(self);
        captures::sync(self);
        toolbar::sync(self);
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }
    fn watch_saved(&mut self) {
        // The opt-in, bounded startup check owns the same cancellation handle.
        if self.waiting_for_last() {
            return;
        }
        if self.exiting
            || self.minimized
            || self.inactive
            || self.worker.is_some()
            || self.ui.mode != Mode::Idle
            || !self.ui.waiting_for_return()
        {
            self.wake_watch.take();
            return;
        }
        if self.wake_watch.as_ref().is_none_or(|s| s.is_closed())
            && let Some(d) = self.ui.device()
        {
            self.wake_watch = crate::engine::listen(d.udid.clone(), self.notify());
        }
    }
    fn end_animation(&mut self) {
        if self.animation.take().is_some() {
            let _ = unsafe { KillTimer(Some(self.hwnd), ANIM_TIMER) };
        }
        self.sprite = None;
        self.ui.phase = 0.;
    }
    fn sync_animation(&mut self) {
        if self.minimized
            || self.inactive
            || self.moving
            || self.ui.waiting_wifi
            || !matches!(self.ui.mode, Mode::List | Mode::Starting)
        {
            if self.animation.is_some() {
                self.end_animation();
            }
            return;
        }
        if self.animation.is_none() {
            let mut enabled = 1i32;
            unsafe {
                let _ = SystemParametersInfoW(
                    SPI_GETCLIENTAREAANIMATION,
                    0,
                    Some((&mut enabled as *mut i32).cast()),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                );
                if enabled != 0 && SetTimer(Some(self.hwnd), ANIM_TIMER, 33, None) != 0 {
                    self.animation = Some(Instant::now());
                }
            }
        }
    }
    // Reuse one small opaque patch. Never rasterize the entire window on a tick.
    fn animate(&mut self) {
        let (Some(start), Some((x, y))) = (self.animation, self.view.spinner) else {
            return;
        };
        self.ui.phase = (start.elapsed().as_secs_f32() / 1.35).fract();
        let side = (148. * self.scale).round().max(1.) as i32;
        let size = side.min(592) as u32;
        if self.sprite.as_ref().is_none_or(|c| c.p.width() != size) {
            self.sprite = Some(Canvas::new(size, size, size as f32 / 148.));
        }
        let Some(c) = self.sprite.as_mut() else {
            return;
        };
        c.clear();
        c.discovery(74., 74., self.ui.phase);
        unsafe {
            let dc = GetDC(Some(self.hwnd));
            if !dc.0.is_null() {
                Self::blit(
                    dc,
                    c,
                    ((x - 74.) * self.scale).round() as i32,
                    ((y - 74.) * self.scale).round() as i32,
                    side,
                    side,
                );
                let _ = ReleaseDC(Some(self.hwnd), dc);
            }
        }
    }
    fn clear_code(&mut self) {
        self.ui.pin.clear();
        self.ui.pin_until = None;
        self.sync_pair_timer();
    }
    fn sync_pair_timer(&self) {
        // The worker owns the actual deadline. Only tick for a visible countdown.
        if !self.minimized
            && self.ui.mode == Mode::Pair
            && !self.ui.pin.is_empty()
            && self.ui.pin_until.is_some_and(|end| end > Instant::now())
        {
            unsafe { SetTimer(Some(self.hwnd), PAIR_TIMER, 1000, None) };
        } else {
            let _ = unsafe { KillTimer(Some(self.hwnd), PAIR_TIMER) };
        }
    }
    fn begin(&mut self, mut job: Job) {
        if self.worker.is_some() || self.exiting {
            return;
        }
        self.clear_usb_change();
        self.dismiss_previous();
        self.ui.return_to = None;
        self.prepare_connection(&mut job);
        if let Job::Watch(id, ..) = &job {
            floating::select_phone(self.hwnd, id);
            if self.fit_initial && !self.minimized && !floating::active() && !self.fullscreen() {
                self.fit_initial = !floating::fit_workspace(self.hwnd, 1320. / 2868.);
            }
        }
        self.error = None;
        self.ui.last_failure = None;
        self.epoch = 0;
        self.input_revision = 0;
        self.ui.toast.clear();
        self.wake_watch.take();
        self.view = View::default();
        self.generation += 1;
        self.ui.detail.clear();
        self.clear_code();
        self.ui.hover = None;
        self.ui.mode = match job {
            Job::List | Job::Direct(_) => Mode::List,
            Job::Watch(..) => Mode::Starting,
            Job::Pair(_) => {
                self.ui.windows_discovery = false;
                Mode::Pair
            }
            Job::Setup(..) => Mode::Setup,
        };
        self.sync_window_pin();
        self.worker = Some(Worker::start(job, self.notify()));
        panel::refresh();
        self.sync_animation();
        self.redraw();
    }
    fn stop(&mut self) {
        self.windows_discovery.take();
        self.cancel_startup();
        self.session_closed();
        self.exit_fullscreen();
        self.ui.audio_only = false;
        self.ui.battery = None;
        self.clear_calibration();
        self.cancel_benchmark();
        self.end_study();
        self.ui.view_only = false;
        self.wake_watch.take();
        self.last_quality = None;
        self.last_reply = None;
        self.ui.reply_ms = None;
        self.ui.waiting_wifi = false;
        self.end_trim();
        self.end_animation();
        self.reset_input();
        self.ui.floating = false;
        self.ui.expanded = false;
        floating::restore(self.hwnd);
        self.ui.toast.clear();
        self.ui.recording = false;
        self.ui.waiting_for_frame = false;
        self.ui.recording_timeout = false;
        self.sync = false;
        self.dim = false;
        self.ui.paused = false;
        self.ui.locked = false;
        self.ui.confirmed_lock = false;
        self.ui.passcode = crate::passcode::Stage::Idle;
        self.ui.connected = None;
        self.meter = None;
        self.bt = bluetooth::State::Off;
        self.audio_tried = false;
        self.ui.exported = None;
        self.ui.stats.clear();
        self.corners = None;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), STATS_TIMER);
        }
        self.ui.pixels = None;
        self.finger = false;
        self.pressed = None;
        self.clear_code();
        self.ui.return_to = None;
        self.ui.detail.clear();
        if let Some(job) = self.worker.as_mut() {
            self.ui.mode = Mode::Closing;
            job.stop();
        }
        self.video.take();
        self.direct.take();
        self.mailbox = None;
        self.update_limit();
        self.picture = None;
        self.turned = Rotated::default();
        self.ui.live_codec = None;
        self.ui.quality = None;
        self.sync_status();
        self.display.take();
        self.redraw();
    }
    // The recording writer and phone may still be finalizing a session.
    // Keep pumping Windows messages until the worker posts Done.
    fn request_exit(&mut self) {
        if self.exiting {
            return;
        }
        self.exiting = true;
        self.cancel_startup();
        self.session_closed();
        self.save();
        self.share = None;
        self.stop();
        if self.worker.is_none() {
            self.finish_exit();
        }
    }
    fn finish_exit(&mut self) {
        self.layer.take();
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
    fn fail(&mut self, reason: String) {
        self.error = Some(reason);
        self.stop()
    }
    fn events(&mut self) {
        while let Ok((id, only_epoch, e)) = self.rx.try_recv() {
            if only_epoch.is_some_and(|n| n != self.epoch) {
                continue;
            }
            if id != self.generation || (self.worker.is_none() && !matches!(e, Event::Nearby(..))) {
                continue;
            }
            // An accepted pairing is already durable. Even Cancel between the
            // save and this message must leave it visible in the device list.
            if self.ui.mode == Mode::Closing
                && !matches!(e, Event::Done | Event::Cached(_, Some(_)))
            {
                continue;
            }
            self.log_connection(&e);
            match e {
                Event::Battery(value) => {
                    if self.probe_mode() == Probes::Battery && !self.ui.locked && !self.ui.paused {
                        self.ui.battery = value;
                        panel::refresh_page(crate::settings::Page::Workspace);
                    }
                    continue;
                }
                Event::Restart => {
                    self.last_reply = None;
                    self.ui.reply_ms = None;
                    self.ui.battery = None;
                    // Keep the screen concealed across same-phone reconnects.
                    self.clear_calibration();
                    self.cancel_benchmark();
                    self.end_trim();
                    self.epoch += 1;
                    self.reset_input();
                    self.mailbox = None;
                    self.update_limit();
                    self.picture = None;
                    self.video = None;
                    self.direct = None;
                    self.turned = Rotated::default();
                    self.ui.live_codec = None;
                    self.ui.quality = None;
                    self.ui.paused = false;
                    self.ui.locked = false;
                    self.ui.confirmed_lock = false;
                    self.ui.passcode = crate::passcode::Stage::Idle;
                    self.ui.recording = false;
                    self.ui.waiting_for_frame = false;
                    self.ui.recording_timeout = false;
                    self.ui.toast.clear();
                    self.sync = false;
                    self.dim = false;
                    self.ui.connected = None;
                    self.meter = None;
                    self.bt = bluetooth::State::Off;
                    self.audio_tried = false;
                    self.ui.exported = None;
                    self.ui.mode = Mode::Starting;
                    self.ui.detail = self.lang.t("p4.reconnect").into();
                    self.reset_stats();
                }
                Event::ReplyTime(ms) => {
                    if self.probe_mode() == Probes::Connection && !self.ui.paused {
                        self.last_reply = Some(Instant::now());
                        let changed = self.ui.reply_ms.replace(ms) != Some(ms);
                        self.sync_status();
                        if changed {
                            panel::refresh_page(crate::settings::Page::Connection);
                        }
                    }
                    continue;
                }
                Event::Quality(q) => {
                    if self.probe_mode() != Probes::Connection || self.ui.paused {
                        continue;
                    }
                    self.ui.quality = Some(q);
                    self.last_quality = Some(Instant::now());
                    if let Some(m) = &self.mailbox {
                        self.ui.skipped = m.skipped();
                        if !self.prefs.stats || self.ui.floating {
                            self.ui.local_delay = m.take_stats().1;
                        }
                    }
                    self.sync_status();
                    panel::refresh_page(crate::settings::Page::Connection);
                    continue;
                }
                Event::Paused(paused) => {
                    self.ui.reply_ms = None;
                    self.last_reply = None;
                    self.ui.quality = None;
                    self.ui.local_delay = None;
                    self.ui.paused = paused;
                    if paused {
                        self.ui.battery = None;
                        self.cancel_benchmark();
                        bluetooth::interrupt(self);
                        self.epoch += 1;
                        self.reset_input();
                        self.acknowledge();
                    } else {
                        self.restore_output();
                    }
                }
                Event::Offline(udid, reason) => {
                    self.ui.last_failure = Some(reason);
                    if let Some(d) = self
                        .ui
                        .devices
                        .get_mut(self.ui.selected)
                        .filter(|d| d.udid == udid)
                    {
                        d.transports.clear();
                    }
                }
                Event::Nearby(udid, answer) => {
                    if self.waiting_for_last() {
                        self.startup_reply(&udid, answer);
                        continue;
                    }
                    if self.resume_nearby(&udid, answer) {
                        continue;
                    }
                    if !self.minimized && !self.inactive && self.ui.nearby(&udid) {
                        self.wake_watch.take();
                        self.ui.last_failure = None;
                        self.ui.hover = None;
                        self.view = View::default();
                    }
                }
                Event::Transport(link) => {
                    self.refresh_hz = power::refresh_rate(self.hwnd);
                    self.low_battery = power::low_battery();
                    self.profile17.refresh_power();
                    self.update_pacing();
                    if let Some(d) = self.ui.devices.get_mut(self.ui.selected)
                        && !d.transports.contains(&link)
                    {
                        d.transports.push(link);
                    }
                    self.ui.waiting_wifi = false;
                    self.ui.connected = Some(link);
                }
                Event::Passcode(permit, stage) => self.entry_event(permit, stage),
                Event::Lock(state, revision) => {
                    self.stop_entry();
                    self.ui.confirmed_lock = state == Some(true);
                    self.ui.passcode = crate::passcode::Stage::Idle;
                    self.input_revision = revision;
                    self.ui.locked = state.unwrap_or(self.ui.locked);
                    if self.ui.locked {
                        self.ui.battery = None;
                        self.cancel_benchmark();
                        bluetooth::interrupt(self);
                        self.ui.exported = None;
                        self.reset_input();
                    } else {
                        self.restore_output();
                    }
                }
                Event::Audio(meter) => {
                    // A decoder callback reflects availability. It cannot
                    // override a more recent user choice or route preference.
                    self.meter = meter;
                }
                Event::Dim(on) => self.dim = on,
                Event::Failed(key) => self.note(self.lang.t(key).into()),
                Event::Capture(update) => match update {
                    Update::Screenshot(path, thumb) => self.preview_screenshot(path, thumb),
                    Update::Exported(path) => {
                        if !self.ui.live() || self.ui.locked || self.ui.paused {
                            continue;
                        }
                        self.ui.exported = Some(path);
                        if self.ui.floating {
                            self.activate(Action::Float);
                        }
                        self.note(self.lang.t("p4.saved").into());
                    }
                    Update::Sent => self.note(self.lang.t("p4.sent").into()),
                    Update::Received => self.note(self.lang.t("p4.received").into()),
                    Update::Progress {
                        bytes,
                        elapsed,
                        sound,
                    } => {
                        self.ui.recording_bytes = bytes;
                        self.ui.recording_time = elapsed;
                        self.ui.recording_sound = sound;
                        panel::refresh_page(crate::settings::Page::Sound);
                        continue;
                    }
                    Update::Recording(on) => {
                        if on {
                            self.stop_entry();
                        }
                        self.ui.recording_bytes = 0;
                        self.ui.recording_time = Duration::ZERO;
                        self.ui.recording_sound = false;
                        self.ui.recording = on;
                        if on {
                            self.ui.storage_notice = None;
                        }
                        self.ui.waiting_for_frame = on;
                        self.ui.recording_timeout = false;
                    }
                    Update::RecordingReady => self.ui.waiting_for_frame = false,
                    Update::Sync(on) => {
                        if on {
                            self.stop_entry();
                        }
                        self.sync = on;
                        if on && (self.ui.view_only || self.ui.audio_only) {
                            self.send(Input::Capture(Command::Sync(false)));
                        }
                    }
                    Update::Saved(path) => self.note(format!(
                        "{}  ·  {}",
                        self.lang.t("p4.saved"),
                        path.file_name().unwrap_or_default().to_string_lossy()
                    )),
                    Update::Failed(key) => {
                        // Keep storage warnings readable even when the floating
                        // window hides the viewer toast. Reset at the next attempt.
                        match key {
                            "capture.diskLow" => {
                                self.ui.storage_notice =
                                    Some("Storage is low. Free space soon to keep recording.")
                            }
                            "capture.diskFull" => {
                                self.ui.storage_notice =
                                    Some("Too little free space to start recording.")
                            }
                            "capture.diskSaved" => {
                                self.ui.storage_notice =
                                    Some("Low storage. Recording stopped and saved.")
                            }
                            _ => {}
                        }
                        if key == "capture.recordTimeout" {
                            self.ui.recording_timeout = true;
                            self.note("Settings → Recording".into());
                        } else {
                            self.note(self.lang.t(key).into());
                        }
                    }
                },
                Event::Located(ip, d) => {
                    self.ui.private = Some(ip);
                    self.ui.selected = 0;
                    self.ui.devices = vec![*d];
                    self.apply_phone_profile();
                }
                Event::DiscoveryStatus(status) => {
                    self.ui.windows_discovery = true;
                    self.ui.detail = status.into();
                }
                Event::PairDeadline(end) => {
                    self.windows_discovery.take();
                    self.ui.pin_until = Some(end);
                }
                Event::Cached(mut list, selected) => {
                    if selected.is_some() {
                        self.clear_code();
                        if self.ui.mode != Mode::Closing {
                            self.ui.mode = Mode::Starting;
                            self.ui.detail = self.lang.t("p7.paired").into();
                        }
                    } else if !self.ui.devices.is_empty() {
                        // A manual refresh keeps its current selection and USB
                        // information until the complete inventory arrives.
                        continue;
                    }
                    // Do not forget a connected cable if the setup check is cancelled.
                    if self.ui.private.is_none() {
                        for phone in &self.ui.devices {
                            if phone.transports.contains(&devicesteer_core::Transport::Usb) {
                                list.devices.retain(|d| d.udid != phone.udid);
                                list.devices.push(phone.clone());
                            }
                        }
                    }
                    self.ui.found(*list, selected);
                    self.apply_phone_profile();
                }
                Event::Found(list, selected) => {
                    self.ui.found(list, selected);
                    self.apply_phone_profile();
                }
                Event::WaitingWifi => {
                    self.ui.waiting_wifi = true;
                    if self.minimized {
                        self.stop();
                    }
                }
                Event::Progress(s, pin) => {
                    if let Some(code) = pin {
                        self.ui.pin = code;
                        self.sync_pair_timer();
                    }
                    self.ui.detail = s;
                }
                Event::Display(d, revision) => {
                    self.input_revision = revision;
                    // Never route a tap through a viewport from the old orientation.
                    self.view = View::default();
                    let (w, h) = d.size();
                    self.ui.aspect = (w / h) as f32;
                    let (pw, ph) = d.panel_px();
                    self.ui.pixels = Some((pw as u32, ph as u32));
                    if self.display.is_some() {
                        self.disarm();
                    }
                    self.reset_input();
                    self.turned = Rotated::default();
                    self.reduction = Default::default();
                    floating::aspect(self.hwnd, self.ui.aspect);
                    self.display = Some(d);
                }
                Event::Attach(request) => {
                    // Clear the old root before attaching its replacement.
                    self.direct = None;
                    let bound = (|| -> Result<crate::video::Direct> {
                        if self.layer.is_none() {
                            self.layer = Some(Layer::new(self.hwnd)?);
                        }
                        self.layer
                            .as_ref()
                            .unwrap()
                            .attach(&request.chain, !self.covered() && !self.ui.audio_only)
                    })();
                    if request.result.send(bound.is_ok()).is_ok() {
                        self.direct = bound.ok();
                    }
                }
                Event::Start(stream) => {
                    let result = (|| -> Result<Video> {
                        if self.layer.is_none() {
                            self.layer = Some(Layer::new(self.hwnd)?);
                        }
                        let tx = self.tx.clone();
                        let hwnd = self.hwnd.0 as usize;
                        let epoch = self.epoch;
                        let generation = self.generation;
                        let cb: Notify = Arc::new(move |event| {
                            if tx.send((generation, Some(epoch), event)).is_ok() {
                                let _ = unsafe {
                                    PostMessageW(Some(HWND(hwnd as _)), WAKE, WPARAM(0), LPARAM(0))
                                };
                            }
                        });
                        self.layer.as_ref().unwrap().play(
                            stream,
                            cb,
                            !self.covered() && !self.ui.audio_only,
                        )
                    })();
                    match result {
                        Ok(v) => self.video = Some(v),
                        Err(e) => self.fail(format!("{e}  {}", self.lang.t("native.decoder"))),
                    }
                }
                Event::Playing => {
                    self.ui.live_codec = Some("HEVC · Windows");
                    self.ui.mode = Mode::Live;
                    self.remember_phone();
                    self.restore_output();
                    self.send(Input::Presented(Instant::now()));
                    self.reset_stats();
                }
                Event::Picture(mailbox) => {
                    let was_live = self.ui.live();
                    if self.mailbox.is_none() {
                        self.mailbox = Some(mailbox.clone());
                        self.update_limit();
                    }
                    self.picture = mailbox.take(self.picture.take());
                    if self.ui.audio_only && was_live && !self.ui.paused {
                        continue;
                    }
                    if !self.minimized
                        && !self.covered()
                        && !self.ui.audio_only
                        && !self.occluded()
                        && let (Some(m), Some(at)) =
                            (&self.meter, self.picture.as_ref().and_then(|p| p.arrived))
                    {
                        m.video_frame(at);
                    }
                    let unchanged = self.picture.as_ref().is_some_and(|p| p.unchanged);
                    if !unchanged {
                        self.turned.invalidate();
                        self.reduction.invalidate();
                    }
                    if !self.minimized
                        && !self.covered()
                        && self.picture.as_ref().is_some_and(|p| !p.direct)
                    {
                        self.track_cpu_frame();
                    }
                    if let Some(p) = self.picture.as_ref() {
                        let codec = if p.direct {
                            "HEVC · D3D11 Direct"
                        } else if p.processor {
                            "HEVC · D3D11 VP"
                        } else if p.gpu {
                            "HEVC · D3D11"
                        } else {
                            "HEVC · CPU"
                        };
                        if !p.direct {
                            self.direct = None;
                        }
                        self.ui.mode = Mode::Live;
                        if !was_live {
                            self.remember_phone();
                            self.restore_output();
                            self.end_animation();
                        }
                        let changed = self.ui.live_codec != Some(codec);
                        self.ui.live_codec = Some(codec);
                        if !was_live || self.ui.paused {
                            self.acknowledge();
                        }
                        if !was_live {
                            self.reset_stats();
                        }
                        if self.minimized || self.covered() || self.ui.audio_only || self.occluded()
                        {
                            continue;
                        }
                        if was_live && !changed && self.view.screen.is_some() {
                            if unchanged {
                                return;
                            }
                            // The swap chain has already presented. Only a layout
                            // change needs to reposition the composition visual.
                            if self.direct.is_some() {
                                return;
                            }
                            // Bypass full-window rendering for video-only updates.
                            unsafe {
                                let dc = GetDC(Some(self.hwnd));
                                if !dc.0.is_null() {
                                    self.present(dc);
                                    let _ = ReleaseDC(Some(self.hwnd), dc);
                                    // Each queued event posts its own WAKE. Yield to window
                                    // and input messages before blitting another frame.
                                    return;
                                }
                            }
                        }
                    }
                }
                Event::ConnectionFailed(reason) => {
                    self.ui.last_failure = Some(reason);
                    self.fail(format!("{}. {}", reason.title(), reason.advice()));
                }
                Event::Error(e) => {
                    let e = if e.starts_with("Windows HEVC") {
                        format!("{e}  {}", self.lang.t("native.decoder"))
                    } else {
                        e
                    };
                    self.fail(e);
                }
                Event::Done => {
                    self.worker.take();
                    if self.exiting {
                        self.finish_exit();
                        return;
                    }
                    if self.continue_startup() {
                        continue;
                    }
                    // A failed or cancelled request must not arm a new Wi-Fi watch.
                    self.stop();
                    self.ui.mode = if let Some(e) = self.error.take() {
                        self.ui.detail = e;
                        Mode::Error
                    } else {
                        Mode::Idle
                    };
                    self.ui.hover = None;
                    self.sync_window_pin();
                    if self.launch_previous() {
                        continue;
                    }
                    self.watch_saved();
                    self.offer_when_idle();
                }
            }
            self.sync_animation();
            panel::refresh();
            self.redraw();
        }
    }
    // Filter at dispatch as well as at pointer acquisition. Menu commands,
    // forwarded hotkeys and delayed gesture timers all enter here.
    fn safe_to_view(input: &Input) -> bool {
        matches!(
            input,
            Input::Presented(_)
                | Input::Resume
                | Input::CheckCable
                | Input::Release
                | Input::Detach
                | Input::Audio(_)
                | Input::StartRecording { .. }
                | Input::RestartAndRecord { .. }
                | Input::Dim(false)
                | Input::Capture(
                    Command::Sync(false)
                        | Command::Record(_)
                        | Command::Screenshot
                        | Command::CopyScreenshot(..)
                        | Command::Export
                        | Command::Receive
                )
        )
    }
    fn send(&mut self, input: Input) {
        if self.ui.audio_only
            && matches!(
                &input,
                Input::StartRecording { .. }
                    | Input::RestartAndRecord { .. }
                    | Input::Capture(
                        Command::Screenshot
                            | Command::CopyScreenshot(..)
                            | Command::Record(true)
                            | Command::Export
                            | Command::Receive
                    )
            )
        {
            return;
        }
        if (self.ui.view_only || self.ui.audio_only) && !Self::safe_to_view(&input) {
            return;
        }
        if !self.ui.live() {
            return;
        }
        if self.ui.paused && !input.allowed_during_recovery() {
            return;
        }
        if self.prefs.adaptive
            && !matches!(
                &input,
                Input::Presented(_)
                    | Input::Resume
                    | Input::BeginPasscode(..)
                    | Input::PasscodeKey(_)
                    | Input::Release
                    | Input::Detach
                    | Input::Audio(_)
                    | Input::Capture(_)
                    | Input::Dim(_)
            )
            && let Some(m) = &self.mailbox
        {
            m.interact();
        }
        if let Some(job) = self.worker.as_ref() {
            // A slow Wi-Fi link needs only the newest drag point. Never
            // coalesce across a key, button, release, or another command.
            let input = match input {
                Input::Capture(Command::Record(true)) => Input::StartRecording {
                    audio: self.prefs.record_audio,
                },
                Input::Touch(TouchPhase::Move, None) => return,
                Input::Touch(TouchPhase::Move, Some(point)) => {
                    if !self.drag.add(point) {
                        return;
                    }
                    if job.input.capacity() < 112 {
                        self.drag.cancel();
                        return;
                    }
                    Input::Drag(self.drag.clone())
                }
                input => {
                    self.drag.seal();
                    input
                }
            };
            if job
                .input
                .try_send((self.epoch, self.input_revision, input))
                .is_err()
            {
                self.fail(self.lang.t("native.overload").into());
            }
        }
    }
    fn arm(&mut self) {
        if !self.ui.view_only
            && !self.ui.audio_only
            && self.focus.is_none()
            && self.ui.live()
            && !self.ui.locked
            && !self.ui.paused
        {
            self.focus = Some(Focus::new());
            self.ui.keyboard = true;
            self.refresh_typing();
        }
    }
    fn disarm(&mut self) {
        if let Some(f) = self.focus.take() {
            f.cancel();
            self.ui.keyboard = false;
            self.send(Input::Detach);
            self.refresh_typing();
        }
    }
    fn refresh_typing(&mut self) {
        if !self.ui.floating && self.ui.live() && !self.ui.audio_only {
            self.repaint_buttons(Some(Action::KeyTarget), Some(Action::Keyboard));
        }
    }
    fn take_edge(&mut self) -> Option<Edge> {
        let e = self.edge.take()?;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), EDGE_TIMER);
        }
        Some(e)
    }
    fn toggle_audio_only(&mut self) {
        if !self.ui.can_activate(Action::AudioOnly) {
            return;
        }
        // refresh_privacy releases input when entering audio only.
        self.ui.audio_only = !self.ui.audio_only;
        if self.ui.audio_only {
            self.ui.expanded = false;
            self.ui.details = false;
            self.cancel_benchmark();
            if self.sync {
                self.send(Input::Capture(Command::Sync(false)));
            }
            if let Some(m) = &self.mailbox {
                m.trim_spare();
            }
        }
        self.refresh_privacy();
        self.reset_stats();
        self.redraw();
    }
    fn activate(&mut self, a: Action) {
        use Action::*;
        if !self.ui.can_activate(a) {
            return;
        }
        if a != CancelPasscode {
            self.stop_entry();
        }
        if matches!(a, Home | Lock | Back | Switcher | Controls | Alerts) {
            self.cut_wheel();
            self.disarm();
        }
        match a {
            PromptPasscode => self.send(Input::Button(Button::Home)),
            Passcode(length) => self.start_entry(length),
            CancelPasscode => {
                if self.entry.is_some() {
                    self.stop_entry();
                } else {
                    self.ui.passcode = crate::passcode::Stage::Idle;
                }
            }
            Recover => self.resume_previous(),
            DismissRecovery => self.dismiss_previous(),
            Quick | AudioPanel | LinkPanel if !self.finger && !self.right => {
                self.disarm();
                self.cut_wheel();
                let page = match a {
                    Quick => 1,
                    AudioPanel => 2,
                    _ => 3,
                };
                unsafe {
                    let _ = PostMessageW(Some(self.hwnd), SETTINGS, WPARAM(page), LPARAM(0));
                }
            }
            Quick | AudioPanel | LinkPanel => {}
            Tools if !self.finger && !self.right && self.ui.tools_available() => {
                self.disarm();
                self.cut_wheel();
                unsafe {
                    let _ = PostMessageW(Some(self.hwnd), SETTINGS, WPARAM(0), LPARAM(0));
                }
            }
            KeyTarget => self.activate(if self.ui.view_only {
                ViewOnly
            } else {
                Keyboard
            }),
            AudioOnly => self.toggle_audio_only(),
            FitWindow if !self.finger && !self.right && !self.moving => {
                self.exit_fullscreen();
                if floating::fit_workspace(self.hwnd, self.ui.aspect) {
                    self.fit_initial = false;
                    self.view = Default::default();
                    self.save();
                }
            }
            Fullscreen => self.toggle_fullscreen(),
            Study => {
                self.exit_fullscreen();
                self.toggle_study();
            }
            Customize => self.customize(),
            Share => self.quick_share(),
            ViewOnly => {
                self.leave_viewer();
                self.ui.view_only = !self.ui.view_only;
                if self.ui.view_only {
                    if self.sync {
                        self.send(Input::Capture(Command::Sync(false)));
                    }
                    self.note("View only · Phone input off".into());
                } else {
                    self.note("Phone controls on".into());
                }
            }
            Pin => self.toggle_pin(),
            Shot => self.send(Input::Capture(Command::Screenshot)),
            Decoder => {
                if self.ui.idle() {
                    self.ui.backend = self.ui.backend.next();
                    self.ui.mode = Mode::Idle;
                }
            }
            Controls => self.send(Input::ControlCenter),
            Alerts => self.send(Input::Notifications),
            Record(start) => self.send(Input::Capture(Command::Record(start))),
            More => self.ui.expanded = !self.ui.expanded,
            Back => self.send(Input::Back),
            Switcher => self.send(Input::Switcher),
            Details => self.ui.details = !self.ui.details,
            Float if self.ui.live() && !self.finger => {
                self.exit_fullscreen();
                self.toggle_floating();
            }
            Sidebars => toolbar::set_both(self, !toolbar::visible()),
            Sidebar => self.ui.hidden = !self.ui.hidden,
            Dock => self.ui.side = !self.ui.side,
            Stop | Cancel => self.stop(),
            Keyboard if self.ui.live() => {
                if self.ui.keyboard {
                    self.disarm()
                } else {
                    self.arm()
                }
            }
            OnReturn => {
                self.ui.return_to = if self.ui.waiting_for_return() {
                    None
                } else {
                    self.ui.device().map(|d| d.udid.clone())
                };
                self.watch_saved();
            }
            Next if self.ui.idle() && !self.ui.devices.is_empty() => {
                self.dismiss_previous();
                self.ui.return_to = None;
                self.wake_watch.take();
                self.ui.last_failure = None;
                self.ui.selected = (self.ui.selected + 1) % self.ui.devices.len();
                self.apply_phone_profile();
                self.ui.mode = Mode::Idle;
                self.watch_saved();
            }
            WifiSettings => self.run_tool(tools::Tool::WifiSettings),
            ManagePairings => unsafe {
                let _ = PostMessageW(Some(self.hwnd), SETTINGS, WPARAM(5), LPARAM(0));
            },
            Pair if self.worker.is_none() && !self.exiting => {
                let (tx, rx) = tokio::sync::oneshot::channel();
                self.windows_discovery = Some(tx);
                self.begin(Job::Pair(rx));
            }
            WindowsDiscovery => {
                if let Some(request) = self.windows_discovery.take()
                    && request.send(()).is_ok()
                {
                    self.ui.windows_discovery = true;
                    self.ui.detail = "Starting Windows discovery…".into();
                }
            }
            Minimize => unsafe {
                let _ = PostMessageW(Some(self.hwnd), MINIMIZE_VIEWER, WPARAM(0), LPARAM(0));
            },
            Refresh => self.begin(Job::List),
            View if self.ui.idle() => {
                if let Some(d) = self.ui.device() {
                    let id = d.udid.clone();
                    self.begin(match d.setup {
                        Some(s) => Job::Setup(id, s),
                        None => Job::Watch(id, self.preferences(), self.ui.private, None),
                    });
                }
            }
            Home => self.send(Input::Button(Button::Home)),
            Down => self.send(Input::Button(Button::VolumeDown)),
            Up => self.send(Input::Button(Button::VolumeUp)),
            Lock => self.send(Input::Button(Button::Lock)),
            _ => {}
        }
        if matches!(a, Action::Float | Action::Study | Action::ViewOnly) {
            self.checkpoint_layout();
        }
        panel::refresh();
        self.redraw()
    }
    // An older queued wake must never consume a new scroll after a tap or focus change.
    fn cut_pinch(&mut self) {
        if self.pinch.cancel() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), PINCH_TIMER);
            }
        }
    }
    fn cut_wheel(&mut self) {
        self.cut_pinch();
        if self.wheel.take().is_some() {
            self.wheel = WheelBatch::default();
        }
    }
    fn scroll(&mut self, msg: u32, wp: WPARAM, p: LPARAM) {
        if !self.ui.live()
            || self.ui.view_only
            || self.finger
            || self.right
            || self.pressed.is_some()
            || self.ui.paused
            || self.ui.locked
        {
            return;
        }
        let (Some(r), Some(d)) = (self.view.screen, self.display.as_ref()) else {
            return;
        };
        let mut pt = POINT {
            x: (p.0 as i16) as i32,
            y: ((p.0 >> 16) as i16) as i32,
        };
        if !unsafe { ScreenToClient(self.hwnd, &mut pt) }.as_bool() {
            return;
        }
        let (x, y) = (pt.x as f32 / self.scale, pt.y as f32 / self.scale);
        let size = d.size();
        let delta = (wp.0 >> 16) as i16;
        let bar = Edge::begin(r, x, y, r.point(x, y, size)).is_some();
        if delta == 0 || (!r.contains(x, y) && !(bar && self.prefs.wheel.switcher)) {
            return;
        }
        if wp.0 & 8 != 0 && r.contains(x, y) {
            if msg == WM_MOUSEHWHEEL {
                return;
            }
            if self.pinch.add(r.point(x, y, size), delta) {
                self.pan = Pan::default();
                if self.wheel.take().is_some() {
                    self.wheel = WheelBatch::default();
                }
                // A fixed first deadline keeps a long trackpad gesture responsive.
                if unsafe { SetTimer(Some(self.hwnd), PINCH_TIMER, 60, None) } == 0 {
                    self.send(Input::Zoom(self.pinch.clone()));
                }
            }
            return;
        }
        self.cut_pinch();
        match self.pan.feed(
            Instant::now(),
            msg == WM_MOUSEHWHEEL,
            bar,
            delta,
            wp.0 & 4 != 0,
            self.preferences().wheel,
        ) {
            Route::Scroll { horizontal, delta } => {
                if let Some(w) = Wheel::inside(r, x, y, size, horizontal, delta)
                    && self.wheel.add(w)
                {
                    self.send(Input::Wheel(self.wheel.clone()));
                }
            }
            Route::Back => self.activate(Action::Back),
            Route::Switcher => self.activate(Action::Switcher),
            Route::Ignore => {}
        }
    }
    fn repaint_buttons(&mut self, old: Option<Action>, new: Option<Action>) {
        self.ui.pressed = self.pressed;
        // Never borrow the DC while Windows has a layout paint pending.
        // In particular, do not sync the taskbar, tray or video on hover.
        unsafe {
            if self.minimized || GetUpdateRect(self.hwnd, None, false).as_bool() {
                return;
            }
            if self.ui.live() && !self.moving && !self.covered() && self.view.screen.is_some() {
                let dc = GetDC(Some(self.hwnd));
                if !dc.0.is_null() {
                    let ok = self.ui.repaint_controls(
                        &self.view,
                        &self.lang,
                        self.layout_size,
                        self.scale,
                        [old, new],
                        |c, x, y| {
                            let (w, h) = (c.p.width() as i32, c.p.height() as i32);
                            Self::blit(dc, c, x, y, w, h);
                        },
                    );
                    let _ = ReleaseDC(Some(self.hwnd), dc);
                    if ok {
                        return;
                    }
                }
            }
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }
    fn pointer(&mut self, msg: u32, p: LPARAM) {
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
            self.clear_recovery_focus();
            self.pan = Pan::default();
        }
        let x = (p.0 as i16) as f32 / self.scale;
        let y = ((p.0 >> 16) as i16) as f32 / self.scale;
        let action = self.view.hit(x, y);
        let screen = self.view.screen;
        let point = screen
            .zip(self.display.as_ref())
            .map(|(r, d)| r.point(x, y, d.size()));
        match msg {
            WM_RBUTTONUP if self.right => {
                self.right = false;
                self.send(Input::RightUp(point));
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            WM_MOUSEMOVE if self.right => {
                if self.moved.elapsed() >= Duration::from_millis(10) {
                    self.moved = Instant::now();
                    self.send(Input::Touch(TouchPhase::Move, point));
                }
            }
            WM_RBUTTONDOWN
                if !self.ui.view_only
                    && !self.finger
                    && self.ui.live()
                    && !self.ui.paused
                    && !self.ui.locked =>
            {
                if let Some(p) = point
                    && screen.is_some_and(|r| r.contains(x, y))
                {
                    self.cut_wheel();
                    self.disarm();
                    self.right = true;
                    self.moved = Instant::now();
                    unsafe {
                        let _ = SetCapture(self.hwnd);
                    }
                    self.send(Input::LongPress(p));
                }
            }
            WM_LBUTTONDOWN if !self.finger && !self.right => {
                if action != Some(Action::CancelPasscode) {
                    self.stop_entry();
                }
                self.pressed = action;
                if action.is_some() {
                    self.repaint_buttons(action, None);
                }
                self.cut_wheel();
                if let (Some(r), Some(p)) = (screen, point)
                    && self.ui.live()
                    && action.is_none()
                    && !self.ui.view_only
                    && !self.ui.paused
                    && !self.ui.locked
                {
                    self.edge = Edge::touch(r, x, y, p);
                    if self.edge.is_some() || r.contains(x, y) {
                        self.finger = true;
                        self.moved = Instant::now();
                        if r.contains(x, y) {
                            self.arm();
                        }
                        if self.edge.is_some() {
                            unsafe {
                                let _ = SetTimer(Some(self.hwnd), EDGE_TIMER, 320, None);
                            }
                        } else {
                            self.send(Input::Touch(TouchPhase::Down, point));
                        }
                    }
                }
                // Opening More to reach Keyboard must preserve its current state.
                // Otherwise an attempt to stop typing would re-arm the phone.
                if !self.finger
                    && !matches!(
                        action,
                        Some(Action::Keyboard | Action::KeyTarget | Action::More)
                    )
                {
                    self.disarm();
                }
                if action.is_some() || self.finger {
                    unsafe {
                        let _ = SetCapture(self.hwnd);
                    }
                }
            }
            WM_MOUSEMOVE if self.finger => {
                if let Some(e) = self.edge.as_mut() {
                    match e.check(x, y, false) {
                        Choice::Wait => return,
                        Choice::Pass => {
                            let e = self.take_edge().unwrap();
                            self.send(Input::Touch(TouchPhase::Down, e.phone));
                        }
                        Choice::Cancel | Choice::Home | Choice::Alerts | Choice::Controls => {
                            self.take_edge();
                            self.finger = false;
                            unsafe {
                                let _ = ReleaseCapture();
                            }
                            return;
                        }
                    }
                }
                if self.moved.elapsed() >= Duration::from_millis(8) {
                    self.moved = Instant::now();
                    self.send(Input::Touch(TouchPhase::Move, point));
                }
            }
            WM_MOUSEMOVE => {
                if self.ui.hover != action {
                    if self.ui.hover.is_none() {
                        track_leave(self.hwnd);
                    }
                    let previous = std::mem::replace(&mut self.ui.hover, action);
                    self.repaint_buttons(previous, action);
                }
            }
            WM_LBUTTONUP if !self.right => {
                let was = self.pressed.take();
                if was.is_some() {
                    self.repaint_buttons(was, None);
                }
                let finger = std::mem::take(&mut self.finger);
                unsafe {
                    let _ = ReleaseCapture();
                }
                if finger {
                    if let Some(mut e) = self.take_edge() {
                        match e.check(x, y, true) {
                            Choice::Home => self.activate(Action::Home),
                            Choice::Alerts => self.activate(Action::Alerts),
                            Choice::Controls => self.activate(Action::Controls),
                            Choice::Pass => {
                                self.send(Input::Touch(TouchPhase::Down, e.phone));
                                self.send(Input::Touch(TouchPhase::Up, point));
                            }
                            _ => {}
                        }
                    } else {
                        self.send(Input::Touch(TouchPhase::Up, point));
                    }
                } else if let Some(a) = action
                    && was == Some(a)
                {
                    self.activate(a);
                }
            }
            _ => {}
        }
    }

    fn key(&mut self, vk: usize, down: bool, repeat: bool) {
        if self.entry.is_some() {
            self.entry_key(vk, down, repeat);
            return;
        }
        if self.handle_binding(vk, down, repeat) {
            return;
        }
        let vk = self.prefs.shortcuts.resolve(vk);
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
        if !ctrl && down && !repeat && self.recovery_key(vk) {
            return;
        }
        if !ctrl && vk == 0x79 {
            if down && !repeat {
                self.toggle_pin();
            }
        } else if !ctrl && matches!(vk, 0x71..=0x73) {
            if down && !repeat && !self.finger && !self.right {
                match vk {
                    0x71 => self.activate(Action::Tools),
                    0x72 => self.activate(Action::Shot),
                    _ => self.activate(Action::Record(!self.ui.recording)),
                }
            }
        } else if self.ui.live()
            && !ctrl
            && matches!(vk, 0x24 | 0x75 | 0x76 | 0x78 | 0x7a | 0x7b | 0xa6)
        {
            if down && !repeat && !self.finger {
                match vk {
                    0x24 => self.activate(Action::Home),
                    0x75 => self.activate(Action::Switcher),
                    0x76 => {
                        self.ui.reversed = !self.ui.reversed;
                        self.save();
                        self.pan = Pan::default();
                        self.redraw();
                    }
                    0x78 => self.activate(Action::Lock),
                    0x7a => self.activate(Action::Float),
                    0x7b => {
                        if !self.ui.locked && !self.ui.paused && !self.right {
                            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
                            self.activate(if shift {
                                Action::Alerts
                            } else {
                                Action::Controls
                            });
                        }
                    }
                    _ => self.activate(Action::Back),
                }
            }
        } else if vk == 0x4b && ctrl {
            if down && !repeat {
                self.activate(Action::Keyboard);
            }
        } else if vk == 27 && down && !repeat {
            if self.fullscreen() {
                self.exit_fullscreen();
            } else if self.ui.audio_only {
                self.toggle_audio_only();
            } else if self.ui.floating {
                // A phone tap arms typing automatically. Leave compact mode
                // on the first Esc even after typing or starting a drag.
                self.leave_viewer();
                self.activate(Action::Float)
            } else if self.ui.keyboard {
                self.activate(Action::Keyboard)
            } else if !self.ui.idle() {
                self.stop()
            }
        } else if self.ui.keyboard && self.ui.live() {
            if let Some(usage) = key_usage(vk)
                && !repeat
                && let Some(focus) = self.focus.clone()
            {
                self.send(Input::Key(usage, down, focus));
            }
        } else if !ctrl && down && !repeat && self.ui.idle() {
            if vk == 0x77 {
                self.activate(Action::Decoder)
            }
            if vk == 0x74 {
                self.activate(Action::Refresh)
            }
            if vk == 13 && self.view.targets.iter().any(|(_, a)| *a == Action::View) {
                self.activate(Action::View)
            }
        }
    }
    fn present(&mut self, dc: HDC) {
        if self.covered() || self.ui.audio_only {
            return;
        }
        let (Some(p), Some(screen), Some(d)) = (&self.picture, self.view.screen, &self.display)
        else {
            return;
        };
        if p.direct {
            if let Some(surface) = &self.direct
                && let Err(e) = surface.place(screen, d, self.scale, self.ui.floating)
            {
                self.fail(e.to_string());
            }
            return;
        }
        let (w, h, pixels) = if d.rotation == devicesteer_core::Rotation::R0 {
            (p.w, p.h, p.pixels.as_slice())
        } else {
            self.turned.get(p, d.rotation)
        };
        let px = |n: f32| (n * self.scale).round() as i32;
        let [width, height] = [screen.2, screen.3].map(|n| px(n).max(0) as usize);
        // Reuse the filter while dragging the phone. Never reallocate
        // its buffers on every mouse move during a live resize.
        let (w, h, ptr) = if (!self.moving || self.reduction.matches([w, h, width, height]))
            && let Some(small) = self.reduction.get(pixels, [w, h], [width, height])
        {
            (width, height, small.as_ptr())
        } else {
            (w, h, pixels.as_ptr())
        };
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // Cache the rounded clip until the viewport changes. Preserve the paint
        // region and avoid allocating a texture-sized mask on every frame.
        unsafe {
            // Full resolution still has to fit inside a maximized window. The
            // default GDI BLACKONWHITE mode combines pixels with bitwise AND
            // during a reduction. Even 127 and 128 can turn into black.
            let scaled = (px(screen.2), px(screen.3)) != (w as i32, h as i32);
            let saved = if scaled || !self.ui.floating {
                SaveDC(dc)
            } else {
                0
            };
            if !self.ui.floating && saved != 0 {
                let [x, y, w, h] = [screen.0, screen.1, screen.2, screen.3].map(px);
                let radius = ((w.min(h) as f32) * 0.154).round() as i32;
                let geometry = [x, y, w, h, radius];
                if self.corners.as_ref().is_none_or(|r| r.geometry != geometry) {
                    let region = CreateRoundRectRgn(x, y, x + w + 1, y + h + 1, radius, radius);
                    self.corners = (!region.is_invalid()).then_some(Rounded { region, geometry });
                }
                if let Some(c) = &self.corners {
                    let _ = ExtSelectClipRgn(dc, Some(c.region), RGN_AND);
                }
            }
            // HALFTONE filters continuous-tone content. Reset the brush
            // origin as required by GDI, scoped to this one blit. A device
            // rejecting the filter can still copy individual color pixels.
            let mut previous = 0;
            if scaled
                && (saved == 0
                    || SetStretchBltMode(dc, HALFTONE) == 0
                    || !SetBrushOrgEx(dc, 0, 0, None).as_bool())
            {
                previous = SetStretchBltMode(dc, COLORONCOLOR);
            }
            StretchDIBits(
                dc,
                px(screen.0),
                px(screen.1),
                px(screen.2),
                px(screen.3),
                0,
                0,
                w as i32,
                h as i32,
                Some(ptr.cast()),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            if saved != 0 {
                let _ = RestoreDC(dc, saved);
            } else if previous != 0 {
                SetStretchBltMode(dc, STRETCH_BLT_MODE(previous));
            }
        }
    }
    fn paint(&mut self, dc: HDC) {
        let mut rect = RECT::default();
        if unsafe { GetClientRect(self.hwnd, &mut rect) }.is_err() {
            return;
        }
        let (w, h) = (rect.right, rect.bottom);
        if w < 1 || h < 1 {
            return;
        }
        let dpi = unsafe { GetDpiForWindow(self.hwnd) } as f32 / 96.;
        if self.covered() && matches!(self.ui.mode, Mode::Live | Mode::Starting) {
            self.view = View::default();
            let scale = (w as f32 / 365.).min(h as f32 / 150.).min(dpi).max(0.1);
            // Keep the cover cheap even for a maximized 4K window.
            let raster = (900_000. / (w as f32 * h as f32)).sqrt().min(1.);
            let mut c = Canvas::new(
                (w as f32 * raster).ceil() as u32,
                (h as f32 * raster).ceil() as u32,
                scale * raster,
            );
            privacy_card(&mut c, self.ui.recording);
            Self::blit(dc, &mut c, 0, 0, w, h);
            return;
        }
        if self.ui.quality.is_some()
            && self
                .last_quality
                .is_some_and(|t| t.elapsed() >= Duration::from_secs(6))
        {
            self.ui.quality = None;
            self.ui.local_delay = None;
        }
        if self
            .last_reply
            .is_some_and(|at| at.elapsed() >= Duration::from_secs(6))
        {
            self.ui.reply_ms = None;
        }
        self.ui.output_status = bluetooth::summary(self);
        self.sync_status();
        self.scale = if self.ui.floating {
            dpi
        } else {
            dpi.min(w as f32 / 365.).min(h as f32 / 595.)
        };
        if self.ui.floating && self.ui.live() && self.picture.is_some() {
            // The borderless window is already sized to the display aspect. Skip
            // allocating, painting and color-swapping a hidden UI behind the phone.
            self.view = View::default();
            self.view.screen = Some(Box2(0., 0., w as f32 / dpi, h as f32 / dpi));
            if self.prefs.fit || self.ui.study || self.prefs.profiles || self.prefs.adaptive_size {
                self.update_pacing();
            }
            self.present(dc);
            return;
        }
        // A very large external monitor shouldn't require a full-resolution UI scratch buffer.
        // Shrink only the surrounding controls during an interactive resize.
        // The phone always has its own full-quality presentation and hit box.
        let budget = if self.moving { 1_100_000. } else { 3_200_000. };
        let raster = (budget / (w as f32 * h as f32)).sqrt().min(1.);
        let (rw, rh) = (
            (w as f32 * raster).ceil() as i32,
            (h as f32 * raster).ceil() as i32,
        );
        let mut c = match self.resize_canvas.take() {
            Some(c) => c.resized(rw as u32, rh as u32, self.scale * raster),
            None => Canvas::new(rw as u32, rh as u32, self.scale * raster),
        };
        self.ui.pressed = self.pressed;
        self.layout_size = (rw as f32 / c.s, rh as f32 / c.s);
        self.view = self.ui.render(&mut c, &self.lang);
        if self.prefs.fit || self.ui.study || self.prefs.profiles || self.prefs.adaptive_size {
            self.update_pacing();
        }
        if let (Some(video), Some(rect), Some(display)) =
            (&self.video, self.view.screen, &self.display)
            && let Err(e) = video.place(rect, display, self.scale)
        {
            self.fail(e.to_string());
        }
        Self::blit(dc, &mut c, 0, 0, w, h);
        if self.moving {
            self.resize_canvas = Some(c);
        }
        self.present(dc);
    }
    fn blit(dc: HDC, c: &mut Canvas, x: i32, y: i32, w: i32, h: i32) {
        let rw = c.p.width() as i32;
        let rh = c.p.height() as i32;
        for pixel in c.p.data_mut().as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: rw,
                biHeight: -rh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // Top-down opaque BGRA. GDI consumes the pixels synchronously.
        unsafe {
            StretchDIBits(
                dc,
                x,
                y,
                w,
                h,
                0,
                0,
                rw,
                rh,
                Some(c.p.data().as_ptr().cast()),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }
}
fn is_switch_key(key: usize, context: isize, alt: i16) -> bool {
    key == VK_TAB.0 as usize && (context & (1 << 29) != 0 || alt < 0)
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Only Windows supplies these pointers, for the duration of the matching message.
    unsafe {
        if let Some(result) = tray::message(hwnd, msg, wp, lp)
            .or_else(|| toolbar::message(hwnd, msg, wp, lp))
            .or_else(|| captures::message(hwnd, msg, wp, lp))
        {
            return result;
        }
        if msg == WM_MOVING
            && APP.with(|slot| {
                slot.try_borrow()
                    .is_ok_and(|s| s.as_ref().is_some_and(|a| a.prefs.snap))
            })
            && floating::snap(hwnd, lp)
        {
            return LRESULT(1);
        }
        if let Some(result) = floating::message(hwnd, msg, wp, lp) {
            return result;
        }
        match msg {
            recovery::HISTORY | recovery::EXPORT => {
                recovery::report(hwnd, msg == recovery::EXPORT);
                return LRESULT(0);
            }
            experience::DOWNLOAD_READY => {
                experience::download_ready(hwnd);
                return LRESULT(0);
            }
            bindings::OPEN => {
                bindings::open(hwnd);
                return LRESULT(0);
            }
            customize::OPEN => {
                customize::open(hwnd);
                return LRESULT(0);
            }
            WM_DROPFILES => {
                sharing::receive(hwnd, windows::Win32::UI::Shell::HDROP(wp.0 as _));
                return LRESULT(0);
            }
            WM_LBUTTONDOWN if sharing::try_export(hwnd, lp) => return LRESULT(0),
            ADDRESS => {
                let hotspot = wp.0 == 1;
                let start = APP.with(|slot| {
                    slot.try_borrow()
                        .ok()?
                        .as_ref()
                        .filter(|app| app.ui.idle() && (!hotspot || !app.ui.wifi_saved.is_empty()))
                        .map(|app| (app.lang.clone(), app.session_key()))
                });
                if let Some((lang, session)) = start
                    && let Some(ip) = address::ask(hwnd, &lang, hotspot)
                {
                    APP.with(|slot| {
                        if let Ok(mut guard) = slot.try_borrow_mut()
                            && let Some(app) = guard.as_mut()
                            && app.ui.idle()
                            && session == app.session_key()
                        {
                            app.begin(Job::Direct(ip))
                        }
                    });
                }
                return LRESULT(0);
            }
            BT_READY => {
                bluetooth::ready(hwnd);
                return LRESULT(0);
            }
            SETTINGS => {
                use crate::settings::Page;
                let page = match wp.0 {
                    1 => Some(Page::Quick),
                    2 => Some(Page::Audio),
                    3 => Some(Page::Connection),
                    4 => Some(Page::Guide(0)),
                    5 => Some(Page::Pairings),
                    _ => None,
                };
                if panel::open(hwnd, page).is_err() {
                    tools::show(hwnd);
                }
                return LRESULT(0);
            }
            OFFER_UPDATE => {
                offer_update(hwnd, wp.0 as u32, lp.0 == 1);
                return LRESULT(0);
            }
            WM_MOUSEACTIVATE
                if APP.with(|s| {
                    s.try_borrow()
                        .is_ok_and(|g| g.as_ref().is_some_and(|a| a.covered() && a.ui.live()))
                }) =>
            {
                // The first click returns to the viewer without tapping the phone.
                return LRESULT(MA_ACTIVATEANDEAT as isize);
            }
            KEYS_MENU => {
                tools::menu(hwnd, true);
                return LRESULT(0);
            }
            POPUP => {
                tools::show_section(hwnd, wp.0);
                return LRESULT(0);
            }
            MINIMIZE_VIEWER => {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
                return LRESULT(0);
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_GETMINMAXINFO => {
                let info = &mut *(lp.0 as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT { x: 390, y: 586 };
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                return LRESULT(0);
            }
            _ => {}
        }
        // COM and capture changes may re-enter the window procedure. Never borrow the
        // app twice. Re-post queued worker notifications if the outer call is busy.
        let handled = APP.with(|slot| {
            let Ok(mut guard) = slot.try_borrow_mut() else {
                if msg == WM_ACTIVATEAPP {
                    let _ = PostMessageW(Some(hwnd), APP_FOCUS, wp, LPARAM(0));
                }
                if matches!(msg, WAKE | SPEAKERS | UPDATE_READY | WM_CLOSE) {
                    // DefWindowProc would destroy the window on WM_CLOSE
                    // before the deferred clean shutdown could run.
                    let _ = PostMessageW(Some(hwnd), msg, wp, lp);
                    return true;
                }
                return false;
            };
            let Some(a) = guard.as_mut() else {
                return false;
            };
            if a.window_message(msg, wp, lp) {
                return true;
            }
            match msg {
                WM_ENDSESSION if wp.0 != 0 => {
                    a.checkpoint_layout();
                    a.session_closed();
                    return false;
                }
                WAKE => a.events(),
                UPDATE_READY => {
                    if let Some(result) = a.checking.as_ref().and_then(|rx| rx.try_recv().ok()) {
                        a.checking = None;
                        a.update = Some(result);
                        a.sync_update();
                        a.offer_on_idle =
                            wp.0 == 0 && a.prefs.updates && matches!(result, Ok(Some(_)));
                        a.offer_when_idle();
                        if let Ok(Some(r)) = result
                            && wp.0 == 1
                        {
                            let _ = PostMessageW(
                                Some(hwnd),
                                OFFER_UPDATE,
                                WPARAM(r.version as usize),
                                LPARAM(wp.0 as isize),
                            );
                        }
                        if (wp.0 == 1 || matches!(result, Ok(Some(_))))
                            && let Some(text) = a.update_label()
                        {
                            a.note(text);
                        }
                    }
                }
                SPEAKERS => {
                    a.testing_sound = false;
                    a.tone_result = Some(wp.0 == 1);
                    panel::refresh_page(crate::settings::Page::Audio);
                    a.note(
                        a.lang
                            .t(if wp.0 == 1 { "p5.played" } else { "p5.output" })
                            .into(),
                    );
                }
                WM_SIZE => a.size_changed(wp.0 == SIZE_MINIMIZED as usize),
                WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE => {
                    a.moving = msg == WM_ENTERSIZEMOVE;
                    a.sync_animation();
                    a.update_limit();
                    if !a.moving {
                        a.checkpoint_layout();
                        a.refresh_hz = power::refresh_rate(hwnd);
                        a.update_pacing();
                        a.resize_canvas = None;
                        a.redraw();
                    }
                    return false;
                }
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(hwnd, &mut ps);
                    if !a.minimized {
                        a.paint(dc);
                    }
                    let _ = EndPaint(hwnd, &ps);
                }
                WM_SETFOCUS => {
                    a.offer_when_idle();
                    return false;
                }
                WM_KILLFOCUS | WM_CANCELMODE => {
                    a.leave_viewer();
                    // In particular DefWindowProc must cancel its own menu/scroll modes.
                    return false;
                }
                WM_ACTIVATEAPP | APP_FOCUS if wp.0 != 0 => {
                    a.inactive = false;
                    a.sync_window_pin();
                    a.sync_animation();
                    a.sync_usb_change();
                    a.update_limit();
                    a.offer_when_idle();
                    if a.prefs.privacy {
                        a.refresh_privacy();
                    }
                    a.watch_saved();
                    return false;
                }
                WM_DISPLAYCHANGE => {
                    a.refresh_hz = power::refresh_rate(hwnd);
                    a.update_pacing();
                    return false;
                }
                WM_POWERBROADCAST => {
                    a.low_battery = power::low_battery();
                    a.profile17.refresh_power();
                    a.update_pacing();
                    panel::refresh_page(crate::settings::Page::Performance);
                    if wp.0 == PBT_APMSUSPEND as usize {
                        a.cancel_startup();
                        a.wake_watch.take();
                        power::suspend_view(a);
                        bluetooth::suspend(a);
                    }
                    if wp.0 != PBT_APMRESUMEAUTOMATIC as usize {
                        return false;
                    }
                    power::resume_view(a);
                    bluetooth::resume(a);
                    // The old discovery handle may refer to a previous network.
                    // Resume detection only if the user opted in.
                    a.wake_watch.take();
                    a.watch_saved();
                    return false;
                }
                WM_SETTINGCHANGE | WM_THEMECHANGED => {
                    a.follow_theme();
                    a.end_animation();
                    a.sync_animation();
                    return false;
                }
                WM_ACTIVATEAPP | APP_FOCUS if wp.0 == 0 => {
                    a.inactive = true;
                    a.sync_window_pin();
                    a.cancel_startup();
                    a.wake_watch.take();
                    a.sync_animation();
                    a.sync_usb_change();
                    a.update_limit();
                    if a.prefs.privacy {
                        a.cancel_benchmark();
                    }
                    if a.prefs.privacy {
                        a.refresh_privacy();
                    }
                    if a.finger
                        || a.right
                        || a.pressed.is_some()
                        || a.entry.is_some()
                        || a.focus.is_some()
                        || GetCapture() == hwnd
                    {
                        a.leave_viewer();
                    } else {
                        // Cancel a queued Controls ↔ Alerts transition on Alt-Tab
                        // even when the mouse and keyboard have been released.
                        a.send(Input::Release);
                    }
                    return false;
                }
                WM_CAPTURECHANGED => {
                    a.take_edge();
                    if a.finger || a.right {
                        a.cut_wheel();
                        a.drag.cancel();
                        a.pan = Pan::default();
                        a.send(Input::Release);
                    }
                    if a.pressed.take().is_some() {
                        a.redraw();
                    }
                    a.right = false;
                    a.finger = false;
                }
                WM_DEVICECHANGE if wp.0 == 7 => a.device_change(),
                WM_TIMER if wp.0 == USB_TIMER => a.usb_tick(),
                WM_TIMER if wp.0 == connect17::STARTUP_TIMER => a.startup_tick(),
                WM_TIMER if wp.0 == profiles::TIMER => a.benchmark_tick(),
                WM_TIMER if wp.0 == STATUS_TIMER => a.status_tick(),
                WM_TIMER if wp.0 == PAIR_TIMER => {
                    if a.ui.mode == Mode::Pair && !a.ui.pin.is_empty() && !a.minimized {
                        a.redraw();
                    }
                    if a.ui.pin_until.is_none_or(|end| end <= Instant::now()) {
                        let _ = KillTimer(Some(hwnd), PAIR_TIMER);
                    }
                }
                WM_TIMER if wp.0 == TRIM_TIMER => a.trim_idle(),
                WM_TIMER if wp.0 == ANIM_TIMER => a.animate(),
                WM_TIMER if wp.0 == STATS_TIMER => a.stats(),
                WM_TIMER if wp.0 == TOAST_TIMER => {
                    let _ = KillTimer(Some(hwnd), TOAST_TIMER);
                    a.ui.toast.clear();
                    a.redraw();
                }
                WM_TIMER if wp.0 == PINCH_TIMER => {
                    let _ = KillTimer(Some(hwnd), PINCH_TIMER);
                    a.send(Input::Zoom(a.pinch.clone()));
                }
                WM_TIMER if wp.0 == EDGE_TIMER => {
                    let _ = KillTimer(Some(hwnd), EDGE_TIMER);
                    if a.edge.is_some_and(|e| e.hold())
                        && let Some(e) = a.take_edge()
                    {
                        a.send(Input::Touch(TouchPhase::Down, e.phone));
                    }
                }
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_LBUTTONDOWN | WM_RBUTTONDOWN
                | WM_XBUTTONDOWN | WM_MBUTTONUP
                    if a.covered() && a.ui.live() => {}
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => a.scroll(msg, wp, lp),
                WM_XBUTTONDOWN => a.side_button((wp.0 >> 16) as u16),
                WM_XBUTTONUP => {}
                MOUSE_LEAVE => {
                    if let Some(was) = a.ui.hover.take() {
                        a.repaint_buttons(Some(was), None);
                    }
                }
                WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP => {
                    a.pointer(msg, lp)
                }
                WM_MBUTTONUP if !a.finger && !a.right && a.ui.tools_available() => {
                    a.disarm();
                    a.cut_wheel();
                    let _ = PostMessageW(Some(hwnd), POPUP, WPARAM(0), LPARAM(0));
                }
                // Keep Windows app switching local, including translated key messages.
                WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP
                    if is_switch_key(wp.0, lp.0, GetKeyState(VK_MENU.0 as i32)) =>
                {
                    if matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN) {
                        a.leave_viewer();
                    }
                    return false;
                }
                WM_SYSKEYDOWN | WM_SYSKEYUP
                    if wp.0 == VK_F10.0 as usize && lp.0 & (1 << 29) == 0 =>
                {
                    a.key(wp.0, msg == WM_SYSKEYDOWN, lp.0 & (1 << 30) != 0);
                }
                WM_KEYDOWN | WM_KEYUP => a.key(
                    wp.0,
                    msg == WM_KEYDOWN,
                    msg == WM_KEYDOWN && lp.0 & (1 << 30) != 0,
                ),
                WM_CLOSE => a.request_exit(),
                _ => return false,
            }
            true
        });
        if handled {
            LRESULT(if matches!(msg, WM_XBUTTONDOWN | WM_XBUTTONUP) {
                1
            } else {
                0
            })
        } else {
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }
}
pub fn run() -> Result<()> {
    // One dispatcher queue, window and COM apartment on the message-loop thread.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        RoInitialize(RO_INIT_SINGLETHREADED)?;
        windows::Win32::System::Ole::OleInitialize(None)?;
        let _queue = CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_NONE,
        })?;
        let class = w!("DeviceSteer.Native");
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            lpszClassName: class,
            hInstance: instance,
            hIcon: LoadIconW(
                Some(instance),
                windows::core::PCWSTR(std::ptr::without_provenance(101)),
            )?,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        panel::register(instance)?;
        toolbar::register(instance)?;
        captures::register(instance)?;
        let scale = GetDpiForSystem() as f32 / 96.;
        let height =
            ((832. * scale) as i32).min(GetSystemMetrics(SM_CYSCREEN) - (84. * scale) as i32);
        let width = ((height as f32 * 0.46 + 241. * scale).round() as i32)
            .min(GetSystemMetrics(SM_CXSCREEN) - 56);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            w!("DeviceSteer · Preview 29"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )?;
        let settings: serde_json::Value = std::fs::read(settings_path())
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        let prefs = Preferences::read(&settings);
        floating::load(hwnd, &settings["window"]);
        toolbar::load(&settings["window"]["rails"]);
        floating::set_corners(hwnd, prefs.corners);
        let mut app = App::new(hwnd, prefs, scale);
        app.fit_initial = settings["window"]["workspace"] != true;
        app.follow_theme();
        app.profiles = crate::preferences::Profiles::load(&settings);
        app.connect17 = connect17::State::load(&settings, prefs.launch);
        app.open_recovery();
        app.begin(Job::List);
        if prefs.updates {
            app.check_updates(false);
        }
        APP.with(|s| s.replace(Some(app)));
        tray::install(hwnd);
        windows::Win32::UI::Shell::DragAcceptFiles(hwnd, true);
        let _ = ShowWindow(hwnd, SW_SHOW);
        if !prefs.tour_seen && panel::open(hwnd, Some(crate::settings::Page::Guide(0))).is_ok() {
            APP.with_borrow_mut(|s| {
                if let Some(a) = s.as_mut() {
                    a.prefs.tour_seen = true;
                    a.save();
                }
            });
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        // The system can end the message loop without a WM_CLOSE.
        // A clean quit must not look like a crash at the next launch.
        if let Some(mut app) = APP.with(|s| s.take())
            && m.message == WM_QUIT
        {
            app.session_closed();
        }
        drop(_queue);
        windows::Win32::System::Ole::OleUninitialize();
        RoUninitialize();
        Ok(())
    }
}
pub fn report(e: windows::core::Error) {
    unsafe {
        let _ = MessageBoxW(
            None,
            &HSTRING::from(e.to_string()),
            w!("DeviceSteer"),
            MB_ICONERROR,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_mirror_preserves_midtones_and_restores_the_host_dc() {
        use devicesteer_core::Rotation;
        let mut app = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        app.ui.mode = Mode::Live;
        app.display = Some(Display {
            unique_id: String::new(),
            display_id: None,
            panel: (440., 956.),
            scale: 3.,
            rotation: Rotation::R0,
            touch_rotation: Rotation::R0,
            foldable: false,
        });
        // Every patch straddles two binary boundaries. A monochrome
        // reduction would leave dark outlines or shift the hue.
        let mut pixels = Vec::with_capacity(1320 * 2868);
        for y in 0..2868 {
            for x in 0..1320 {
                pixels.push(if (x + y) % 2 == 0 {
                    0xff7f3fbf
                } else {
                    0xff8040c0
                });
            }
        }
        app.picture = Some(Picture {
            w: 1320,
            h: 2868,
            pixels,
            ..Default::default()
        });
        unsafe {
            let dc = CreateCompatibleDC(None);
            assert!(!dc.is_invalid());
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 1320,
                    biHeight: -2868,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bmp =
                CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old = SelectObject(dc, bmp.into());
            assert_ne!(SetStretchBltMode(dc, BLACKONWHITE), 0);
            assert!(SetBrushOrgEx(dc, 4, 6, None).as_bool());
            for (width, height, floating, moving) in [
                // Both the resize fallback and the settled area filter.
                (436, 945, false, true),
                (436, 945, false, false),
                (312, 678, true, true),
                (312, 678, true, false),
                (210, 456, true, false),
                (1320, 2868, false, false),
            ] {
                app.moving = moving;
                app.ui.floating = floating;
                app.view.screen = Some(Box2(0., 0., width as f32, height as f32));
                let _ = PatBlt(dc, 0, 0, width, height, BLACKNESS);
                app.present(dc);
                for (x, y) in [
                    (width / 2, height / 2),
                    (width / 5, height / 3),
                    (width - 15, height / 4),
                ] {
                    let color = GetPixel(dc, x, y).0;
                    for (channel, target) in [(0, 128u32), (8, 64), (16, 192)] {
                        assert!(
                            ((color >> channel) & 255).abs_diff(target) <= 2,
                            "{width}×{height} at {x},{y}: {color:08x}"
                        );
                    }
                }
                assert_eq!(GetStretchBltMode(dc), BLACKONWHITE.0);
                let mut point = POINT::default();
                assert!(GetBrushOrgEx(dc, &mut point).as_bool());
                assert_eq!((point.x, point.y), (4, 6));
            }
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
        }
    }

    #[test]
    fn automatic_audio_never_interrupts_a_hidden_locked_or_manually_changed_session() {
        let mut app = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        app.ui.mode = Mode::Live;
        app.ui.locked = true;
        app.restore_output();
        assert!(!app.audio_tried && !app.bt.enabled());
        app.ui.locked = false;
        app.minimized = true;
        app.restore_output();
        assert!(!app.audio_tried);
        app.minimized = false;
        app.prefs.set_output(crate::preferences::Output::Phone);
        app.restore_output();
        assert!(app.audio_tried && !app.bt.enabled());
        app.prefs.set_output(crate::preferences::Output::Laptop);
        app.restore_output();
        assert!(matches!(app.bt, bluetooth::State::Off));
    }

    #[test]
    fn live_window_applies_size_and_power_choices_to_the_same_decoder() {
        let mut app = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        let mailbox = crate::picture::Mailbox::default();
        app.mailbox = Some(mailbox.clone());
        app.refresh_hz = 120;
        app.low_battery = false;
        app.view.screen = Some(Box2(0., 0., 320., 690.));
        app.prefs.fit = true;
        app.update_limit();
        assert_eq!((mailbox.edge(), mailbox.current_cap()), (720, 60));
        app.scale = 1.5;
        app.moving = true;
        app.update_limit();
        assert_eq!((mailbox.edge(), mailbox.current_cap()), (720, 15));
        app.moving = false;
        app.low_battery = true;
        app.update_limit();
        assert_eq!((mailbox.edge(), mailbox.current_cap()), (1440, 30));
        app.prefs.battery_cap = false;
        crate::preferences::Preset::Smooth.apply(&mut app.prefs);
        app.update_limit();
        assert_eq!((mailbox.edge(), mailbox.current_cap()), (0, 120));
        crate::preferences::Preset::Saver.apply(&mut app.prefs);
        app.update_limit();
        assert_eq!((mailbox.edge(), mailbox.current_cap()), (720, 24));
    }

    #[test]
    fn alt_tab_stays_local_and_plain_tab_remains_available() {
        let tab = VK_TAB.0 as usize;
        assert!(!is_switch_key(tab, 0, 0));
        assert!(is_switch_key(tab, 1 << 29, 0));
        assert!(is_switch_key(tab, 0, i16::MIN));
        assert!(!is_switch_key(VK_F11.0 as usize, 1 << 29, i16::MIN));
    }

    #[test]
    fn idle_saved_discovery_discards_stale_wakes_and_never_starts_viewing() {
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                1,
                1,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .unwrap();
            let mut app = App::new(hwnd, Preferences::read(&serde_json::Value::Null), 1.);
            app.ui.devices.push(devicesteer_core::DeviceInfo {
                udid: "selected".into(),
                transports: vec![],
                name: None,
                model_name: None,
                product_type: None,
                device_class: None,
                os_version: None,
                build_version: None,
                unsupported: None,
                setup: None,
                error: None,
            });
            app.generation = 2;
            // An old notification for a deleted pairing is ignored even when
            // the same device is still selected.
            app.tx
                .send((2, None, Event::Nearby("selected".into(), None)))
                .unwrap();
            app.events();
            assert!(app.ui.offline() && app.worker.is_none());
            app.ui.wifi_saved.push("selected".into());
            for (generation, id) in [(1, "selected"), (2, "old")] {
                app.tx
                    .send((generation, None, Event::Nearby(id.into(), None)))
                    .unwrap();
            }
            app.events();
            assert!(app.ui.offline());
            app.tx
                .send((2, None, Event::Nearby("selected".into(), None)))
                .unwrap();
            app.events();
            assert!(!app.ui.offline() && app.worker.is_none());
            assert_eq!(app.ui.mode, Mode::Idle);
            app.ui.mode = Mode::List;
            let key = app.session_key();
            app.sync_animation();
            app.size_changed(true);
            assert!(app.animation.is_none() && app.sprite.is_none());
            app.ui.mode = Mode::Idle;
            assert_eq!(app.session_key(), key);
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn active_frames_keep_the_spare_and_idle_or_minimized_windows_stop_the_timer() {
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                1,
                1,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .unwrap();
            let mut app = App::new(hwnd, Preferences::read(&serde_json::Value::Null), 1.);
            let q = crate::picture::Mailbox::default();
            app.mailbox = Some(q.clone());
            let frame = || Picture {
                pixels: vec![1; 16],
                ..Default::default()
            };
            q.publish(frame(), false);
            app.picture = q.take(Some(frame()));
            app.track_cpu_frame();
            app.trim_idle();
            assert!(app.last_cpu_frame.is_some());
            assert_eq!(q.buffer().pixels.len(), 16);
            q.publish(frame(), false);
            app.picture = q.take(app.picture.take());
            app.last_cpu_frame = Some(Instant::now() - TRIM_DELAY);
            app.trim_idle();
            assert!(app.last_cpu_frame.is_none());
            assert_eq!(q.buffer().pixels.len(), 0);
            assert_eq!(app.picture.as_ref().unwrap().pixels.len(), 16);
            app.track_cpu_frame();
            app.size_changed(true);
            assert!(app.last_cpu_frame.is_none());
            DestroyWindow(hwnd).unwrap();
        }
    }

    #[test]
    fn audio_only_survives_reconnect_and_resets_when_stopped() {
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                1,
                1,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .unwrap();
            let mut app = App::new(hwnd, Preferences::read(&serde_json::Value::Null), 1.);
            app.ui.mode = Mode::Live;
            let (worker, mut commands) = Worker::test_channel();
            app.worker = Some(worker);
            app.activate(Action::AudioOnly);
            assert!(matches!(commands.try_recv().unwrap().2, Input::Release));
            app.send(Input::Capture(Command::Screenshot));
            assert!(commands.try_recv().is_err());
            assert!(app.ui.audio_only);
            app.tx.send((app.generation, None, Event::Restart)).unwrap();
            app.events();
            assert!(app.ui.audio_only && app.ui.mode == Mode::Starting);
            app.stop();
            assert!(!app.ui.audio_only);
            app.tx.send((app.generation, None, Event::Done)).unwrap();
            app.events();
            DestroyWindow(hwnd).unwrap();
        }
    }
    #[test]
    fn minimizing_cancels_an_explicit_wifi_wait_without_starting_a_session() {
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                1,
                1,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .unwrap();
            let mut app = App::new(hwnd, Preferences::read(&serde_json::Value::Null), 1.);
            app.ui.mode = Mode::Starting;
            app.worker = Some(Worker::inert());
            app.tx
                .send((app.generation, None, Event::WaitingWifi))
                .unwrap();
            app.events();
            assert!(app.ui.waiting_wifi && app.animation.is_none());
            app.size_changed(true);
            assert_eq!(app.ui.mode, Mode::Closing);
            assert!(!app.ui.waiting_wifi);
            app.tx.send((app.generation, None, Event::Done)).unwrap();
            app.events();
            assert!(app.worker.is_none() && app.ui.idle());
            DestroyWindow(hwnd).unwrap();
        }
    }
    #[test]
    fn closing_pumps_messages_until_worker_cleanup_finishes() {
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                1,
                1,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .unwrap();
            let mut app = App::new(hwnd, Preferences::read(&serde_json::Value::Null), 1.);
            app.worker = Some(Worker::inert());
            app.ui.mode = Mode::Live;
            // Use the close path after settings persistence. Never write user settings in a test.
            app.exiting = true;
            app.stop();
            assert_eq!(app.ui.mode, Mode::Closing);
            assert!(IsWindow(Some(hwnd)).as_bool());
            app.tx.send((app.generation, None, Event::Done)).unwrap();
            app.events();
            assert!(app.worker.is_none());
            assert!(!IsWindow(Some(hwnd)).as_bool());
        }
    }
    #[test]
    fn privacy_drops_phone_actions_and_consumes_the_return_click() {
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                365,
                595,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .unwrap();
            let mut a = App::new(hwnd, Preferences::read(&serde_json::Value::Null), 1.);
            a.ui.mode = Mode::Live;
            a.prefs.privacy = true;
            a.ui.recording = true;
            a.arm();
            let focus = a.focus.clone().unwrap();
            a.view.screen = Some(Box2(0., 0., 100., 200.));
            APP.replace(Some(a));
            proc(hwnd, WM_ACTIVATEAPP, WPARAM(0), LPARAM(0));
            assert!(!focus.active());
            assert_eq!(
                proc(hwnd, WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0)),
                LRESULT(MA_ACTIVATEANDEAT as isize)
            );
            APP.with_borrow(|s| {
                let a = s.as_ref().unwrap();
                assert!(
                    a.covered()
                        && a.ui.live()
                        && a.ui.recording
                        && a.view.screen.is_none()
                        && a.view.targets.is_empty()
                );
            });
            proc(hwnd, WM_ACTIVATEAPP, WPARAM(1), LPARAM(0));
            let a = APP.take().unwrap();
            assert!(!a.covered() && !a.ui.keyboard && a.ui.recording);
            DestroyWindow(hwnd).unwrap();
        }
    }
    #[test]
    fn view_only_blocks_phone_writes_but_allows_cleanup_and_local_actions() {
        for cmd in [
            Input::Back,
            Input::Dim(true),
            Input::Switcher,
            Input::ControlCenter,
            Input::Notifications,
            Input::Siri,
            Input::Spotlight,
            Input::Button(Button::Lock),
            Input::LongPress((0., 0.)),
            Input::Pinch((0., 0.), 1.2),
            Input::Key(4, true, Focus::new()),
            Input::BeginPasscode(crate::passcode::Permit::new(), 6),
            Input::PasscodeKey(crate::passcode::Permit::new()),
            Input::Touch(TouchPhase::Down, None),
            Input::Capture(Command::Send),
            Input::Capture(Command::Sync(true)),
            Input::Capture(Command::DropFile("image.png".into())),
        ] {
            assert!(!App::safe_to_view(&cmd));
        }
        for cmd in [
            Input::Release,
            Input::Detach,
            Input::Dim(false),
            Input::Presented(Instant::now()),
            Input::Capture(Command::Sync(false)),
            Input::Capture(Command::Record(false)),
            Input::Capture(Command::Screenshot),
            Input::Capture(Command::Receive),
        ] {
            assert!(App::safe_to_view(&cmd));
        }
    }
    #[test]
    fn opening_more_then_clicking_keyboard_releases_the_current_focus() {
        // Exercise the real hit targets and both mouse messages without a phone.
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                1,
                1,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .unwrap();
            let mut app = App::new(hwnd, Preferences::read(&serde_json::Value::Null), 1.);
            app.ui.mode = Mode::Live;
            app.ui.aspect = 0.46;
            app.arm();
            let original = app.focus.clone().unwrap();
            let click = |app: &mut App, action| {
                app.view = app.ui.render(&mut Canvas::new(365, 595, 1.), &app.lang);
                let &(Box2(x, y, w, h), _) =
                    app.view.targets.iter().find(|(_, a)| *a == action).unwrap();
                let pt = LPARAM((x + w / 2.) as isize | (((y + h / 2.) as isize) << 16));
                app.pointer(WM_LBUTTONDOWN, pt);
                app.pointer(WM_LBUTTONUP, pt);
                assert!(app.pressed.is_none() && !app.finger);
            };
            click(&mut app, Action::More);
            assert!(app.ui.expanded && app.ui.keyboard && original.active());
            click(&mut app, Action::Keyboard);
            assert!(!app.ui.keyboard && !original.active() && app.focus.is_none());
            click(&mut app, Action::More);
            assert!(!app.ui.expanded && !app.ui.keyboard);
            click(&mut app, Action::More);
            click(&mut app, Action::Keyboard);
            assert!(app.ui.keyboard);
            click(&mut app, Action::Controls);
            assert!(!app.ui.keyboard);
            click(&mut app, Action::KeyTarget);
            assert!(app.ui.keyboard);
            click(&mut app, Action::KeyTarget);
            assert!(!app.ui.keyboard);
            click(&mut app, Action::ViewOnly);
            assert!(app.ui.view_only);
            app.arm();
            assert!(!app.ui.keyboard && app.focus.is_none());
            click(&mut app, Action::KeyTarget);
            assert!(!app.ui.view_only && !app.ui.keyboard);
            DestroyWindow(hwnd).unwrap();
        }
    }

    #[test]
    fn switching_during_a_drag_returns_capture_and_disarms_typing() {
        // A message-only test window exercises USER32 capture without a phone or UI.
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                1,
                1,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .unwrap();
            for msg in [WM_KILLFOCUS, WM_ACTIVATEAPP, WM_CANCELMODE] {
                let mut app = App::new(hwnd, Preferences::read(&serde_json::Value::Null), 1.);
                app.ui.mode = Mode::Live;
                app.arm();
                let pending = app.focus.clone().unwrap();
                app.finger = msg != WM_CANCELMODE;
                app.right = !app.finger;
                APP.with(|a| a.replace(Some(app)));
                let _ = SetCapture(hwnd);
                assert_eq!(GetCapture(), hwnd);
                proc(hwnd, msg, WPARAM(0), LPARAM(0));
                let app = APP.with(|a| a.take().unwrap());
                assert_ne!(GetCapture(), hwnd);
                assert!(!pending.active() && !app.ui.keyboard);
                assert!(!app.finger && !app.right && app.pressed.is_none());
                assert!(app.ui.live());
                let mut app = app;
                app.size_changed(true);
                assert!(app.ui.live() && app.minimized);
                app.size_changed(false);
                assert!(app.ui.live() && !app.minimized);
            }
            DestroyWindow(hwnd).unwrap();
        }
    }
}
