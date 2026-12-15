//! Settings layout shared by the native window and the offline renderer.
//! Hit targets follow the painted controls, including disabled session options.
use crate::{
    draw::*,
    layout::Box2,
    preferences::{Preferences, Preset},
    ui::{Mode, Playback, Ui},
};
use devicesteer_core::ConnectionDiagnostic as Reason;
use std::collections::VecDeque;

pub const W: f32 = 536.;
pub const H: f32 = 552.;
const ACCENT: u32 = 0xada9ff;
const SUBTLE: u32 = 0x27272e;
const MUTED: u32 = 0x8d8d99;
const SAMPLES: usize = 46;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Page {
    #[default]
    Performance,
    Sound,
    Connection,
    General,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Tab(Page),
    Tools,
    Apply(Preset),
    Fit,
    BatteryCap,
    Tray,
    StopMinimized,
    Failover,
    Keys,
    Folder(bool),
    Edge(usize),
    Rate(Option<u32>),
    Tune,
    Stats,
    Soundtrack,
    Auto,
    Speakers,
    Record(bool),
    RestartAndRecord,
    Screenshot,
    Wifi,
    Refresh,
    Address,
}
#[derive(Default)]
pub struct Chart {
    samples: VecDeque<[Option<f32>; 2]>,
    pub fps: Option<f32>,
    pub cap: Option<u32>,
    pub saving: bool,
}
impl Chart {
    pub fn push(&mut self, cpu: Option<f32>, mem: Option<f32>, fps: Option<f32>) {
        if self.samples.len() == SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back([cpu, mem]);
        self.fps = fps;
    }
    fn draw(&self, c: &mut Canvas, x: f32, i: usize) {
        let (label, unit, accent, step) = if i == 0 {
            ("CPU", "%", MINT, 5.)
        } else {
            ("Memory", " MiB", ACCENT, 64.)
        };
        c.rect(Box2(x, 130., 238., 139.), 15., SIDE);
        c.circle(x + 18., 152., 3.5, accent, 0.);
        c.text(x + 29., 152., label, 13., DIM, true);
        let current = self.samples.back().and_then(|v| v[i]);
        let number = match current {
            None => "—".into(),
            Some(n) if i == 0 => format!("{n:.1}{unit}"),
            Some(n) => format!("{n:.0}{unit}"),
        };
        c.text(x + 15., 182., &number, 23., WHITE, true);
        let max = self
            .samples
            .iter()
            .filter_map(|v| v[i])
            .fold(step, f32::max);
        let top = (max / step).ceil() * step;
        let axis = format!("{top:.0}{unit}");
        c.text(
            x + 221. - c.width(&axis, 11., false),
            201.,
            &axis,
            11.,
            DIM,
            false,
        );
        for y in [212., 234., 256.] {
            c.line(&[(x + 16., y), (x + 222., y)], LINE, 1.);
        }
        let mut last = None;
        for (n, v) in self.samples.iter().enumerate() {
            let point = v[i].map(|value| {
                (
                    x + 222. - 206. * (self.samples.len() - 1 - n) as f32 / (SAMPLES - 1) as f32,
                    256. - 44. * value / top,
                )
            });
            if let (Some(p), Some(q)) = (last, point) {
                c.line(&[p, q], accent, 1.8);
            }
            last = point;
        }
        if let Some((x, y)) = last {
            c.circle(x, y, 3., accent, 0.);
        }
    }
}
#[derive(Default)]
pub struct Targets(pub Vec<(Box2, Choice)>);
impl Targets {
    #[cfg(any(windows, test))]
    pub fn hit(&self, x: f32, y: f32) -> Option<Choice> {
        self.0
            .iter()
            .find(|(b, _)| b.contains(x, y))
            .map(|(_, v)| *v)
    }
    #[cfg(any(windows, test))]
    pub fn next(&self, focus: Option<Choice>, back: bool) -> Option<Choice> {
        let n = self.0.len();
        if n == 0 {
            return None;
        }
        let at = self.0.iter().position(|(_, v)| Some(*v) == focus);
        let i = if back {
            (at.unwrap_or(0) + n - 1) % n
        } else {
            at.map_or(0, |i| (i + 1) % n)
        };
        Some(self.0[i].1)
    }
}
pub struct Panel<'a> {
    pub ui: &'a Ui,
    pub prefs: Preferences,
    pub bluetooth: bool,
    pub page: Page,
    pub focus: Option<Choice>,
    pub chart: &'a Chart,
}
impl Panel<'_> {
    pub fn enabled(&self, choice: Choice) -> bool {
        use Choice::*;
        let u = self.ui;
        let p = self.prefs;
        let access = u.live() && !u.locked && !u.paused;
        let video = (u.idle() || u.live()) && u.backend != Playback::Windows;
        match choice {
            Tab(_) => true,
            Tools | Wifi | Stats | Auto => u.tools_available(),
            Edge(_) | Rate(_) | Apply(_) | Fit => video,
            Failover => u.idle(),
            Keys | Folder(_) | BatteryCap | Tray | StopMinimized => u.tools_available(),
            Tune => u.idle() && u.backend == Playback::Auto && !p.processor && !p.direct,
            Soundtrack => u.tools_available() && !u.recording,
            Speakers => u.live() && !self.bluetooth && (access || p.audio),
            Record(start) => u.live() && start != u.recording && (access || !start),
            RestartAndRecord => access && !u.recording && u.recording_timeout,
            Screenshot => access,
            Refresh | Address => u.idle(),
        }
    }
    fn diagnostic(&self) -> Reason {
        let u = self.ui;
        if let Some(t) = u.connected {
            return Reason::for_transport(t);
        }
        if let Some(reason) = u.last_failure {
            return reason;
        }
        u.discovery
            .diagnostic(u.device(), u.paired(), u.wifi_unreadable)
    }
    pub fn paint(&self, c: &mut Canvas) -> Targets {
        use Choice::*;
        let u = self.ui;
        let p = self.prefs;
        let mut out = Targets::default();
        let mut target = |b: Box2, id: Choice| {
            let ok = self.enabled(id);
            if ok {
                out.0.push((b, id));
            }
            ok
        };
        c.brand(22., 17., 34.);
        c.text(66., 34., "Settings", 21., WHITE, true);
        let b = Box2(400., 17., 112., 34.);
        c.rect(b, 10., SUBTLE);
        let ok = target(b, Tools);
        c.center(
            456.,
            34.,
            "All tools  ›",
            13.,
            if ok { WHITE } else { MUTED },
            true,
        );
        c.rect(Box2(24., 68., 488., 42.), 12., SIDE);
        for (i, (page, label)) in [
            (Page::Performance, "Performance"),
            (Page::Sound, "Recording"),
            (Page::Connection, "Connection"),
            (Page::General, "General"),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 28. + 120. * i as f32;
            let b = Box2(x, 72., 120., 34.);
            target(b, Tab(page));
            if self.page == page {
                c.rect(b, 9., 0x203634);
            }
            c.center(
                x + 60.,
                89.,
                label,
                13.,
                if self.page == page { MINT } else { DIM },
                true,
            );
        }
        let toggle =
            |c: &mut Canvas, y: f32, title: &str, detail: &str, on: bool, enabled: bool| {
                c.fit(
                    Box2(40., y - 10., 393., 0.),
                    title,
                    14.,
                    if enabled { WHITE } else { DIM },
                    true,
                );
                c.fit(Box2(40., y + 11., 393., 0.), detail, 12., DIM, false);
                let color = match (on, enabled) {
                    (true, true) => MINT,
                    (true, false) => 0x466d65,
                    _ => 0x44444e,
                };
                c.rect(Box2(454., y - 11., 42., 22.), 11., color);
                c.circle(
                    if on { 485. } else { 465. },
                    y,
                    8.,
                    if on { BASE } else { WHITE },
                    0.,
                );
            };
        let button = |c: &mut Canvas, b: Box2, title: &str, primary: bool, ok: bool| {
            c.rect(b, 11., if primary && ok { MINT } else { SUBTLE });
            c.center(
                b.0 + b.2 / 2.,
                b.1 + b.3 / 2.,
                title,
                13.,
                if !ok {
                    MUTED
                } else if primary {
                    BASE
                } else {
                    WHITE
                },
                true,
            );
        };
        let footer = match self.page {
            Page::Performance => {
                self.chart.draw(c, 24., 0);
                self.chart.draw(c, 274., 1);
                let cap = match self.chart.cap {
                    Some(0) => "45 s   ·   Uncapped".into(),
                    Some(n) if self.chart.saving => format!("45 s   ·   Battery cap {n} fps"),
                    Some(n) => format!("45 s   ·   Limit {n} fps"),
                    None => "DeviceSteer   ·   Last 45 seconds".into(),
                };
                c.text(25., 288., &cap, 12., DIM, false);
                let path = u.live_codec.unwrap_or(u.backend.label());
                let status = match self.chart.fps.filter(|_| u.live() && !u.paused) {
                    Some(fps) => format!("{path}   ·   {fps:.0} fps"),
                    None => path.into(),
                };
                c.text(
                    510. - c.width(&status, 12., true),
                    288.,
                    &status,
                    12.,
                    WHITE,
                    true,
                );
                c.rect(Box2(24., 309., 488., 199.), 14., SIDE);
                for (i, preset) in Preset::ALL.into_iter().enumerate() {
                    let b = Box2(34. + 117. * i as f32, 321., 113., 37.);
                    let selected = preset.selected(&p);
                    let ok = target(b, Apply(preset));
                    c.rect(b, 9., if ok && selected { 0x203d38 } else { SUBTLE });
                    c.center(
                        b.0 + 56.5,
                        339.,
                        preset.label(),
                        12.,
                        if !ok {
                            MUTED
                        } else if selected {
                            MINT
                        } else {
                            WHITE
                        },
                        true,
                    );
                }
                c.line(&[(40., 371.), (496., 371.)], LINE, 1.);
                for (y, title, items) in [
                    (
                        395.,
                        "Preview size",
                        vec![
                            ("Full", Edge(0)),
                            ("Fit", Fit),
                            ("1440", Edge(1440)),
                            ("960", Edge(960)),
                            ("720", Edge(720)),
                        ],
                    ),
                    (
                        437.,
                        "Frame rate",
                        vec![
                            ("Auto", Rate(None)),
                            ("15", Rate(Some(15))),
                            ("24", Rate(Some(24))),
                            ("30", Rate(Some(30))),
                            ("60", Rate(Some(60))),
                            ("Max", Rate(Some(0))),
                        ],
                    ),
                ] {
                    c.text(40., y, title, 13., WHITE, true);
                    let width = 328. / items.len() as f32;
                    c.rect(Box2(166., y - 16., 332., 32.), 9., BASE);
                    for (i, (label, id)) in items.into_iter().enumerate() {
                        let x = 168. + i as f32 * width;
                        let b = Box2(x, y - 14., width, 28.);
                        let ok = target(b, id);
                        let selected = match id {
                            Edge(n) => !p.fit && n == p.edge,
                            Fit => p.fit,
                            Rate(n) => n == (!p.adaptive).then_some(p.fps),
                            _ => false,
                        };
                        if selected {
                            c.rect(b, 7., if ok { 0x203634 } else { SUBTLE });
                        }
                        c.center(
                            x + width / 2.,
                            y,
                            label,
                            12.,
                            if selected {
                                if ok { MINT } else { WHITE }
                            } else {
                                DIM
                            },
                            selected,
                        );
                    }
                }
                let ok = target(Box2(24., 461., 488., 47.), Stats);
                c.text(
                    40.,
                    483.,
                    "Show stats in viewer",
                    13.,
                    if ok { WHITE } else { DIM },
                    true,
                );
                c.rect(
                    Box2(454., 472., 42., 22.),
                    11.,
                    if p.stats { MINT } else { 0x44444e },
                );
                c.circle(
                    if p.stats { 485. } else { 465. },
                    483.,
                    8.,
                    if p.stats { BASE } else { WHITE },
                    0.,
                );
                if u.backend == Playback::Windows {
                    "Select the native decoder in All tools to adjust video."
                } else if p.fit {
                    "Fit matches the window size. Recordings keep the source resolution."
                } else if p.adaptive && p.smooth {
                    "Smooth uses your display refresh rate when the phone keeps up."
                } else if p.adaptive {
                    "Auto saves power on quiet screens and speeds up during input."
                } else {
                    "Live preview changes leave recording quality unchanged."
                }
            }
            Page::General => {
                let fixed = p.direct || p.processor || u.backend != Playback::Auto;
                let gpu_hint = if fixed {
                    "Switch to automatic decoding and turn off fixed GPU modes."
                } else if u.live() {
                    "Stop viewing to change how the GPU is selected."
                } else {
                    "Measure conversion time when viewing starts."
                };
                c.rect(Box2(24., 131., 488., 274.), 14., SIDE);
                for (i, (title, detail, on, id)) in [
                    ("Automatic GPU tuning", gpu_hint, p.tune_gpu && !fixed, Tune),
                    (
                        "Low battery limit",
                        "Cap Auto at 30 fps on battery saver or at 20% charge.",
                        p.battery_cap,
                        BatteryCap,
                    ),
                    (
                        "Minimize to system tray",
                        "Click the DeviceSteer tray icon to restore the window.",
                        p.tray,
                        Tray,
                    ),
                    (
                        "Stop viewing when minimized",
                        "End the session, including audio and recording.",
                        p.stop_minimized,
                        StopMinimized,
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    let y = 131. + 68. * i as f32;
                    if i != 0 {
                        c.line(&[(40., y), (496., y)], LINE, 1.);
                    }
                    toggle(
                        c,
                        y + 34.,
                        title,
                        detail,
                        on,
                        target(Box2(24., y, 488., 68.), id),
                    );
                }
                let b = Box2(24., 419., 488., 40.);
                button(
                    c,
                    b,
                    "Customize keyboard shortcuts   ›",
                    false,
                    target(b, Keys),
                );
                for (x, label, video) in [
                    (24., "Open recordings", true),
                    (274., "Open screenshots", false),
                ] {
                    let b = Box2(x, 468., 238., 40.);
                    button(c, b, label, false, target(b, Folder(video)));
                }
                "Display, scrolling and connection preferences are saved per iPhone."
            }
            Page::Sound => {
                c.text(25., 144., "MP4 recording", 15., WHITE, true);
                if u.recording || u.recording_timeout {
                    let (msg, color) = if u.waiting_for_frame {
                        ("Waiting for video…".into(), 0xffca89)
                    } else if u.recording {
                        let t = u.recording_time.as_secs();
                        let sound = if !p.record_audio {
                            "Video only"
                        } else if u.recording_sound {
                            "Audio active"
                        } else {
                            "No signal"
                        };
                        (
                            format!(
                                "{:02}:{:02}   ·   {:.1} MiB   ·   {}",
                                t / 60,
                                t % 60,
                                u.recording_bytes as f64 / 1048576.,
                                sound
                            ),
                            0xff858b,
                        )
                    } else {
                        ("No keyframe received".into(), 0xffca89)
                    };
                    c.text(
                        510. - c.width(&msg, 13., true),
                        144.,
                        &msg,
                        13.,
                        color,
                        true,
                    );
                }
                c.rect(Box2(24., 164., 488., 134.), 14., SIDE);
                toggle(
                    c,
                    198.,
                    "Include iPhone audio",
                    if u.recording {
                        "Stop recording to change this setting."
                    } else {
                        "Save available app sound. Your PC microphone stays off."
                    },
                    p.record_audio,
                    target(Box2(24., 164., 488., 67.), Soundtrack),
                );
                c.line(&[(40., 231.), (496., 231.)], LINE, 1.);
                toggle(
                    c,
                    264.,
                    "Record on connection",
                    "Start a new file when you begin viewing.",
                    p.auto,
                    target(Box2(24., 231., 488., 67.), Auto),
                );
                c.text(25., 327., "Laptop speakers", 15., WHITE, true);
                c.rect(Box2(24., 347., 488., 68.), 14., SIDE);
                toggle(
                    c,
                    381.,
                    "Also play iPhone audio on PC",
                    if self.bluetooth {
                        "Disconnect Bluetooth audio in All tools to use this."
                    } else {
                        "The iPhone may keep playing sound too."
                    },
                    p.audio,
                    target(Box2(24., 347., 488., 68.), Speakers),
                );
                let b = Box2(24., 445., 238., 46.);
                button(
                    c,
                    b,
                    &format!(
                        "{}    {}",
                        if u.recording {
                            "Stop recording"
                        } else {
                            "Start recording"
                        },
                        p.shortcuts.label(0x73)
                    ),
                    true,
                    target(b, Record(!u.recording)),
                );
                let b = Box2(274., 445., 238., 46.);
                if u.recording_timeout {
                    button(c, b, "Restart & record", false, target(b, RestartAndRecord));
                } else {
                    button(
                        c,
                        b,
                        &format!("Save screenshot    {}", p.shortcuts.label(0x72)),
                        false,
                        target(b, Screenshot),
                    );
                }
                if let Some(alert) = u.storage_notice {
                    alert
                } else if u.recording_timeout {
                    "Restart & record reconnects once to get the first video frame."
                } else if !u.live() {
                    "Start viewing to record or play sound."
                } else if u.locked {
                    "Unlock the iPhone to start a capture."
                } else {
                    "Open All tools for Bluetooth audio and speaker tests."
                }
            }
            Page::Connection => {
                let reason = self.diagnostic();
                let ok = u.connected.is_some();
                let accent = if ok { MINT } else { 0xffca89 };
                c.rect(Box2(24., 130., 488., 134.), 14., SIDE);
                c.circle(49., 164., 6., accent, 0.);
                c.fit(
                    Box2(66., 164., 419., 0.),
                    if u.mode == Mode::List {
                        "Checking devices…"
                    } else {
                        reason.title()
                    },
                    17.,
                    WHITE,
                    true,
                );
                if u.live() {
                    let q = u.quality;
                    let window = q.map_or("Waiting for frames".to_owned(), |q| {
                        format!("{:.1} s sample", q.window_secs)
                    });
                    c.text(
                        496. - c.width(&window, 11., false),
                        164.,
                        &window,
                        11.,
                        DIM,
                        false,
                    );
                    let vals = [
                        ("Incoming video", q.map(|q| format!("{:.0} fps", q.fps))),
                        ("Missing packets", q.map(|q| q.lost.to_string())),
                        (
                            "Frame jitter",
                            q.and_then(|q| q.jitter_ms).map(|v| format!("{v:.1} ms")),
                        ),
                    ];
                    for (i, (title, value)) in vals.into_iter().enumerate() {
                        let x = 108. + 160. * i as f32;
                        c.center(x, 201., title, 12., DIM, false);
                        c.center(
                            x,
                            233.,
                            value.as_deref().unwrap_or("—"),
                            18.,
                            if i == 1 && q.is_some_and(|q| q.lost > 0) {
                                0xffca89
                            } else {
                                WHITE
                            },
                            true,
                        );
                    }
                } else {
                    c.wrap(
                        Box2(268., 202., 431., 48.),
                        if u.mode == Mode::List {
                            "Looking for nearby phones and saved pairings."
                        } else {
                            reason.advice()
                        },
                        14.,
                        DIM,
                    );
                }
                c.rect(Box2(24., 278., 488., 155.), 14., SIDE);
                c.text(40., 301., "Wi-Fi pairing", 14., WHITE, true);
                let saved = if u.paired() {
                    "Saved"
                } else if u.wifi_unreadable {
                    "Unreadable"
                } else {
                    "None found"
                };
                c.text(
                    496. - c.width(saved, 13., true),
                    301.,
                    saved,
                    13.,
                    if u.paired() { MINT } else { DIM },
                    true,
                );
                c.line(&[(40., 322.), (496., 322.)], LINE, 1.);
                toggle(
                    c,
                    349.,
                    "Prefer Wi-Fi",
                    "Try the saved wireless connection first.",
                    p.wifi,
                    target(Box2(24., 322., 488., 55.), Wifi),
                );
                toggle(
                    c,
                    405.,
                    "Switch on disconnect",
                    if u.live() {
                        "Stop viewing to change USB and Wi-Fi recovery."
                    } else {
                        "Retry this iPhone on the other connection if available."
                    },
                    p.failover,
                    target(Box2(24., 378., 488., 55.), Failover),
                );
                for (b, title, id) in [
                    (Box2(24., 445., 238., 46.), "Refresh devices", Refresh),
                    (Box2(274., 445., 238., 46.), "Connect by address", Address),
                ] {
                    button(c, b, title, id == Refresh, target(b, id));
                }
                if u.live() {
                    "Recent incoming frames shown here can exceed your preview rate."
                } else {
                    "Refreshing leaves saved Wi-Fi pairings in place."
                }
            }
        };
        c.center(268., 530., footer, 12., DIM, false);
        if let Some((b, _)) = out.0.iter().find(|(_, v)| Some(*v) == self.focus) {
            c.line(
                &[(b.0 + 9., b.1 + b.3 - 2.), (b.0 + b.2 - 9., b.1 + b.3 - 2.)],
                MINT,
                2.,
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Choice::*;

    #[test]
    fn graph_history_is_bounded_and_ignores_unavailable_counters() {
        let mut chart = Chart::default();
        for i in 0..500 {
            chart.push(Some(i as f32), None, Some(30.));
        }
        assert_eq!(chart.samples.len(), SAMPLES);
        assert_eq!(
            chart.samples.front().unwrap()[0],
            Some((500 - SAMPLES) as f32)
        );
        chart.push(None, None, None);
        assert_eq!(chart.samples.back(), Some(&[None, None]));
        assert!(chart.fps.is_none());
    }
    #[test]
    fn painted_targets_are_reachable_by_keyboard_and_pointer_at_each_scale() {
        let u = Ui::default();
        let p = Preferences::read(&serde_json::Value::Null);
        let chart = Chart::default();
        for scale in [0.75, 1., 1.5, 2.] {
            let mut c = Canvas::new((W * scale) as u32, (H * scale) as u32, scale);
            for page in [
                Page::Sound,
                Page::Connection,
                Page::General,
                Page::Performance,
            ] {
                let panel = Panel {
                    ui: &u,
                    prefs: p,
                    bluetooth: false,
                    page,
                    focus: None,
                    chart: &chart,
                };
                let targets = panel.paint(&mut c);
                let mut current = None;
                for &(b, id) in &targets.0 {
                    assert!(b.0 >= 0. && b.1 >= 0. && b.0 + b.2 <= W && b.1 + b.3 <= H);
                    assert_eq!(targets.hit(b.0 + b.2 / 2., b.1 + b.3 / 2.), Some(id));
                    assert_eq!(targets.next(current, false), Some(id));
                    current = Some(id);
                }
                assert_eq!(targets.next(None, true), current);
                assert_eq!(targets.next(current, false), Some(Tools));
            }
        }
    }
    fn allowed(u: &Ui, choice: Choice) -> bool {
        Panel {
            ui: u,
            prefs: Preferences::read(&serde_json::Value::Null),
            bluetooth: false,
            page: Page::Sound,
            focus: None,
            chart: &Chart::default(),
        }
        .enabled(choice)
    }
    #[test]
    fn reconnect_requires_a_timeout_and_an_explicit_unlocked_choice() {
        let mut u = Ui {
            mode: Mode::Live,
            ..Ui::default()
        };
        assert!(allowed(&u, Record(true)) && !allowed(&u, RestartAndRecord));
        u.recording_timeout = true;
        assert!(allowed(&u, RestartAndRecord));
        u.locked = true;
        assert!(!allowed(&u, RestartAndRecord));
        u.recording = true;
        assert!(!allowed(&u, Soundtrack));
        assert!(allowed(&u, Record(false)));
        u.locked = false;
        u.paused = true;
        assert!(!allowed(&u, Screenshot) && allowed(&u, Record(false)));
        assert!(!allowed(&u, RestartAndRecord) && !allowed(&u, Refresh));
    }
    #[test]
    fn live_rate_and_size_are_independent_of_decoder_settings() {
        let mut u = Ui::default();
        assert!(allowed(&u, Tune) && allowed(&u, Edge(720)));
        u.backend = Playback::Cpu;
        assert!(!allowed(&u, Tune) && allowed(&u, Rate(None)));
        u.backend = Playback::Windows;
        assert!(!allowed(&u, Rate(Some(60))));
        u.backend = Playback::Auto;
        u.mode = Mode::Live;
        assert!(!allowed(&u, Tune) && allowed(&u, Edge(0)));
        assert!(allowed(&u, Fit) && allowed(&u, Rate(None)) && allowed(&u, Apply(Preset::Smooth)));
        assert!(!allowed(&u, Failover));
        assert!(allowed(&u, Speakers));
        let mut panel = Panel {
            ui: &Ui::default(),
            prefs: Preferences::read(&serde_json::Value::Null),
            bluetooth: false,
            page: Page::Performance,
            focus: None,
            chart: &Chart::default(),
        };
        panel.prefs.direct = true;
        assert!(!panel.enabled(Tune));
        panel.prefs.direct = false;
        panel.prefs.processor = true;
        assert!(!panel.enabled(Tune));
    }
}
