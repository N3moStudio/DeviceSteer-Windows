//! Settings layout shared by the native window and the offline renderer.
//! Hit targets follow the painted controls, including disabled session options.
pub mod finder;
use crate::{
    draw::*,
    layout::Box2,
    preferences::{Output, Preferences, Preset, Theme},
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
    Pairings,
    Workspace,
    Everyday,
    Search,
    Guide(usize),
    Quick,
    Updates,
    #[default]
    Performance,
    Sound,
    Audio,
    Hotspot,
    Connection,
    General,
}
fn tabs() -> impl Iterator<Item = (Page, &'static str, f32, f32)> {
    [
        (Page::Quick, "Quick", 58.),
        (Page::Performance, "Performance", 103.),
        (Page::Sound, "Recording", 86.),
        (Page::Audio, "Audio", 61.),
        (Page::Connection, "Connection", 99.),
        (Page::General, "General", 73.),
    ]
    .into_iter()
    .scan(28., |x, (page, name, width)| {
        let pos = *x;
        *x += width;
        Some((page, name, pos, width))
    })
}
// The same pointer and keyboard feedback is painted both on whole-window
// refreshes and on the small animated tab strip.
#[derive(Clone, Copy, Default)]
pub struct TabState {
    pub motion: Option<(Page, f32)>,
    pub hover: Option<Choice>,
    pub down: Option<Choice>,
    pub focus: Option<Choice>,
}
const NAV_INK: u32 = 0x82bcff;
impl Page {
    fn tab(self) -> Self {
        match self {
            Page::Workspace | Page::Everyday | Page::Guide(_) => Page::Quick,
            Page::Updates => Page::General,
            Page::Hotspot | Page::Pairings => Page::Connection,
            other => other,
        }
    }
    pub fn indicator(self) -> Option<(f32, f32)> {
        tabs()
            .find(|(id, ..)| *id == self.tab())
            .map(|(_, _, x, w)| (x, w))
    }
    pub fn draw_tabs(self, c: &mut Canvas, y: f32, state: TabState) {
        c.rect(Box2(24., y, 488., 42.), 12., SIDE);
        // Navigation always has a neutral selection, even with Rose enabled.
        // A short blue marker stays on the actual page while the pill moves.
        if let Some((x, w)) = self.indicator() {
            let (x, w) = match state
                .motion
                .and_then(|(old, t)| old.indicator().map(|old| (old, t)))
            {
                Some(((left, size), t)) => {
                    let weight = (1. - t.clamp(0., 1.)).powi(3);
                    (x + (left - x) * weight, w + (size - w) * weight)
                }
                _ => (x, w),
            };
            c.rect(
                Box2(x, y + 4., w, 34.),
                9.,
                if light() { 0xdce7f5 } else { 0x303949 },
            );
        }
        for (page, label, x, width) in tabs() {
            let choice = Some(Choice::Tab(page));
            let selected = page == self.tab();
            let over = state.hover == choice;
            let pressed = over && state.down == choice;
            let focused = state.focus == choice;
            if pressed || (over && !selected) {
                c.rect(
                    Box2(x, y + 4., width, 34.),
                    9.,
                    if pressed { LINE } else { SUBTLE },
                );
            }
            let cx = x + width / 2.;
            c.center(
                cx,
                y + 20.,
                label,
                12.,
                if selected || over || focused {
                    WHITE
                } else {
                    DIM
                },
                true,
            );
            if selected {
                c.rect(Box2(cx - 11., y + 32., 22., 2.5), 1.25, NAV_INK);
            }
            if focused {
                c.line(
                    &[(x + 9., y + 38.), (x + width - 9., y + 38.)],
                    NAV_INK,
                    1.5,
                );
            }
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    ForgetPhone,
    ResetWifi,
    NewWifi,
    CyclePhone,
    Accent(u8),
    Corners(u8),
    AdaptiveSize,
    Bindings,
    History,
    SaveHistory,
    ExportReport,
    Fullscreen,
    AudioOnly,
    ApplyAdvice,
    Launch,
    Cable,
    Snap,
    Profiles,
    Study,
    Share,
    Customize,
    ViewOnly,
    Benchmark,
    CheckAudio,
    Close,
    ClearSearch,
    MoreResults(bool),
    Match(usize),
    Privacy,
    Pin,
    Appearance(Theme),
    AutoUpdates,
    CheckUpdates,
    Download(u32),
    Tab(Page),
    Tools,
    Submenu(finder::Section),
    Apply(Preset),
    Fit,
    BatteryCap,
    Tray,
    StopMinimized,
    Failover,
    Keys,
    PhoneOnly(bool),
    Folder(bool),
    Edge(usize),
    Rate(Option<u32>),
    Tune,
    Stats,
    Soundtrack,
    Auto,
    Route(Output),
    ChoosePhone,
    RetryRoute,
    SpeakerTest,
    ReleaseReceiver,
    RestartCopy,
    ShowQuick,
    ShowAudio,
    ShowConnection,
    Mixer,
    BluetoothSettings,
    WifiSettings,
    HotspotAddress,
    Record(bool),
    RestartAndRecord,
    Screenshot,
    Wifi,
    Refresh,
    Address,
}
impl Choice {
    pub fn main_tab(self) -> bool {
        matches!(self, Self::Tab(page) if tabs().any(|(id, ..)| id == page))
    }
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
#[derive(Default)]
pub struct SpeakerState<'a> {
    pub pending: bool,
    pub no_saved: bool,
    pub connected: bool,
    pub message: &'a str,
    pub testing: bool,
    pub test_result: Option<bool>,
}
pub struct Panel<'a> {
    pub ui: &'a Ui,
    pub prefs: Preferences,
    pub speaker: SpeakerState<'a>,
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
        if u.audio_only
            && matches!(
                choice,
                Study
                    | Share
                    | ViewOnly
                    | Benchmark
                    | PhoneOnly(_)
                    | Screenshot
                    | Record(true)
                    | RestartAndRecord
                    | ApplyAdvice
            )
        {
            return false;
        }
        match choice {
            Accent(n) => n < 5 && u.tools_available(),
            Corners(n) => n < 3 && u.tools_available(),
            Bindings | SaveHistory | ExportReport => u.tools_available(),
            History => u.tools_available() && p.save_history,
            Fullscreen => u.can_activate(crate::ui::Action::Fullscreen),
            AudioOnly => u.can_activate(crate::ui::Action::AudioOnly),
            ApplyAdvice => access && !u.benchmarking && u.can_apply && u.recommendation.is_some(),
            AdaptiveSize => video,
            ForgetPhone => u.idle() && u.paired(),
            ResetWifi => u.idle() && (!u.wifi_saved.is_empty() || u.wifi_unreadable),
            NewWifi => u.idle(),
            CyclePhone => u.idle() && u.devices.len() > 1,
            Close | ClearSearch | MoreResults(_) | Match(_) => true,
            Launch | Snap | Profiles | Customize => u.tools_available(),
            Study | ViewOnly => u.live(),
            Share => access,
            Cable => u.idle(),
            Benchmark => u.benchmarking || (access && video),
            CheckAudio => u.tools_available() && !self.speaker.testing,
            Tab(_) | ShowQuick | ShowAudio | ShowConnection => true,
            Privacy | Pin | Appearance(_) | AutoUpdates => u.tools_available(),
            CheckUpdates => !u.checking_updates,
            Download(n) => !u.checking_updates && u.next_version == Some(n),
            PhoneOnly(on) => u.live() && u.floating != on,
            ReleaseReceiver => u.live() && self.speaker.connected,
            RestartCopy => access && p.audio,
            Tools | Submenu(_) | Stats | Auto => u.tools_available(),
            Wifi => u.tools_available() && !p.cable,
            Edge(_) | Rate(_) | Apply(_) | Fit => video,
            Failover => u.idle() && !p.cable,
            Keys | Folder(_) | BatteryCap | Tray | StopMinimized => u.tools_available(),
            Tune => u.idle() && u.backend == Playback::Auto && !p.processor && !p.direct,
            Soundtrack => u.tools_available() && !u.recording,
            Route(Output::Phone) => u.live() || (u.idle() && u.device().is_some()),
            Route(Output::Laptop) => access || (u.idle() && u.device().is_some()),
            Route(Output::Copy) => access && !self.speaker.pending,
            ChoosePhone => access && !self.speaker.pending && !self.speaker.connected,
            RetryRoute => {
                access
                    && !self.speaker.pending
                    && !self.speaker.connected
                    && !self.speaker.no_saved
                    && p.laptop
            }
            SpeakerTest => u.tools_available() && !self.speaker.testing,
            Mixer | BluetoothSettings | WifiSettings => u.tools_available(),
            HotspotAddress => u.idle() && !u.wifi_saved.is_empty(),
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
    pub fn paint(&self, c: &mut Canvas, search: &finder::Finder) -> Targets {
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
        let b = Box2(179., 17., 209., 34.);
        target(b, Tab(Page::Search));
        let looking = self.page == Page::Search;
        c.rect(b, 10., if looking { 0x203634 } else { SIDE });
        let ink = if looking { MINT } else { DIM };
        c.circle(196., 32., 5.5, ink, 1.6);
        c.line(&[(200., 36.), (204., 40.)], ink, 1.6);
        let title = if looking {
            if search.query.is_empty() {
                "Type to search…"
            } else {
                &search.query
            }
        } else {
            "Find a setting"
        };
        let mut visible = title;
        while !visible.is_empty() && c.width(visible, 12.5, false) > 159. {
            visible = &visible[visible.chars().next().unwrap().len_utf8()..];
        }
        c.text(
            213.,
            34.,
            visible,
            12.5,
            if looking && !search.query.is_empty() {
                WHITE
            } else {
                DIM
            },
            false,
        );
        if looking {
            let x = if search.query.is_empty() {
                210.
            } else {
                215. + c.width(visible, 12.5, false)
            };
            c.line(&[(x, 26.), (x, 42.)], MINT, 1.4);
        }
        self.page.draw_tabs(
            c,
            68.,
            TabState {
                focus: self.focus,
                ..Default::default()
            },
        );
        for (page, _, x, width) in tabs() {
            target(Box2(x, 68., width, 42.), Tab(page));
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
            Page::Everyday => {
                c.text(25., 139., "Customize", 17., WHITE, true);
                let b = Box2(348., 120., 164., 36.);
                button(
                    c,
                    b,
                    "First steps  ›",
                    false,
                    target(b, Tab(Page::Guide(0))),
                );
                c.rect(Box2(24., 166., 488., 232.), 14., SIDE);
                for (i, (name, hint, on, id)) in [
                    (
                        "Open last iPhone on startup",
                        "Wait for the last phone while the viewer is in front.",
                        p.launch,
                        Launch,
                    ),
                    (
                        "Prefer a connected USB cable",
                        if u.idle() {
                            "Use saved Wi-Fi if the cable disconnects."
                        } else {
                            "Stop viewing to change automatic switching."
                        },
                        p.cable,
                        Cable,
                    ),
                    (
                        "Snap to screen edges",
                        "Hold Shift while dragging to skip snapping.",
                        p.snap,
                        Snap,
                    ),
                    (
                        "Power profiles",
                        "Use Fit and up to 30 fps on battery or 15 in background.",
                        p.profiles,
                        Profiles,
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    let y = 166. + 58. * i as f32;
                    if i != 0 {
                        c.line(&[(40., y), (496., y)], LINE, 1.);
                    }
                    toggle(
                        c,
                        y + 29.,
                        name,
                        hint,
                        on,
                        target(Box2(24., y, 488., 58.), id),
                    );
                }
                for (i, (label, action, active, icon)) in [
                    ("Edit toolbar", Customize, false, "edit"),
                    (
                        if u.study { "Leave Study" } else { "Study mode" },
                        Study,
                        u.study,
                        "study",
                    ),
                    (
                        if u.view_only {
                            "Enable control"
                        } else {
                            "View only"
                        },
                        ViewOnly,
                        u.view_only,
                        "view",
                    ),
                    ("Quick share", Share, false, "share"),
                ]
                .into_iter()
                .enumerate()
                {
                    let b = Box2(
                        24. + 250. * (i % 2) as f32,
                        410. + 53. * (i / 2) as f32,
                        238.,
                        43.,
                    );
                    let ok = target(b, action);
                    button(c, b, label, active, ok);
                    c.icon(
                        b.0 + 27.,
                        b.1 + 21.,
                        icon,
                        if !ok {
                            MUTED
                        } else if active {
                            BASE
                        } else {
                            MINT
                        },
                    );
                }
                if u.study {
                    "Hover over the battery for a second, then choose Viewer or Full view."
                } else if u.live() {
                    "Study pins a small window. View only turns off phone input."
                } else {
                    "Open your iPhone to use Study mode, View only and Quick share."
                }
            }
            Page::Guide(step) => {
                let (headline, rows) = match step {
                    0 => (
                        "Meet your iPhone on Windows",
                        [
                            (
                                "usb",
                                "Start with a cable",
                                "Unlock your phone and use a USB data cable. Trust this PC on the iPhone if asked.",
                            ),
                            (
                                "wifi",
                                "Or connect over Wi-Fi",
                                "Join the same network and pair once. Next time, choose Reconnect on the saved phone.",
                            ),
                            (
                                "start",
                                "Choose View Screen",
                                "Keep the phone nearby and unlocked. Turn on Developer Mode only for a phone you trust.",
                            ),
                        ],
                    ),
                    1 => (
                        "Click, scroll and type",
                        [
                            (
                                "keyboard",
                                "Type on the phone",
                                "Green Windows keeps typing on the PC. Click a phone field to type there. Click Windows to return.",
                            ),
                            (
                                "view",
                                "Watch without accidental taps",
                                "Choose View only under More or Customize to stop phone input and clipboard sync.",
                            ),
                            (
                                "share",
                                "Move a photo or text",
                                "Choose Quick share to copy in either direction. Drag a saved screenshot into a Windows app.",
                            ),
                        ],
                    ),
                    _ => (
                        "Make the window yours",
                        [
                            (
                                "study",
                                "Try Study mode",
                                "Drag the dots above the phone to move it. Hover over the battery for a second to open the menu.",
                            ),
                            (
                                "vol+",
                                "Play through your laptop",
                                "Pair with Bluetooth and choose the iPhone in Audio. Select this PC in iPhone Control Center if needed.",
                            ),
                            (
                                "edit",
                                "Pick your controls",
                                "Open Customize to edit the toolbar or turn on automatic connection. Search settings any time.",
                            ),
                        ],
                    ),
                };
                c.text(26., 145., headline, 20., WHITE, true);
                for i in 0..3 {
                    c.rect(
                        Box2(430. + 28. * i as f32, 142., 22., 5.),
                        2.5,
                        if i <= step { MINT } else { SUBTLE },
                    );
                }
                for (i, (icon, title, detail)) in rows.iter().enumerate() {
                    let y = 174. + 93. * i as f32;
                    c.rect(Box2(24., y, 488., 84.), 13., SIDE);
                    c.circle(58., y + 42., 18., 0x203634, 0.);
                    c.icon(58., y + 42., icon, MINT);
                    c.text(91., y + 22., title, 14., WHITE, true);
                    let mut line = String::new();
                    let mut top = y + 44.;
                    for word in detail.split_whitespace() {
                        if c.width(&format!("{line}{word}"), 12.5, false) > 401. {
                            c.text(91., top, line.trim(), 12.5, DIM, false);
                            line.clear();
                            top += 18.;
                        }
                        line.push_str(word);
                        line.push(' ');
                    }
                    c.text(91., top, line.trim(), 12.5, DIM, false);
                }
                for (b, text, action) in [
                    (Box2(24., 466., 124., 42.), "Skip tour", Close),
                    (
                        Box2(158., 466., 125., 42.),
                        "Back",
                        Tab(Page::Guide(step.saturating_sub(1))),
                    ),
                    (
                        Box2(294., 466., 218., 42.),
                        if step < 2 { "Next  ›" } else { "Get started" },
                        if step < 2 {
                            Tab(Page::Guide(step + 1))
                        } else {
                            Close
                        },
                    ),
                ] {
                    if step == 0 && text == "Back" || step == 2 && text == "Skip tour" {
                        continue;
                    }
                    button(c, b, text, b.0 > 280., target(b, action));
                }
                "Reopen this tour in Quick → Customize → First steps."
            }
            Page::Search => {
                use finder::{Finder, ROWS};
                let hits = search.matches();
                let n = hits.len();
                let off = search.offset.min(n.saturating_sub(1) / ROWS * ROWS);
                c.text(
                    25.,
                    141.,
                    if search.query.is_empty() {
                        "Browse settings"
                    } else {
                        "Search results"
                    },
                    16.,
                    WHITE,
                    true,
                );
                let b = Box2(414., 124., 98., 32.);
                button(c, b, "Clear", false, target(b, ClearSearch));
                if n == 0 {
                    c.center(268., 270., "No settings found", 17., WHITE, true);
                    c.center(
                        268.,
                        302.,
                        "Try a shorter search, like audio, USB or toolbar.",
                        13.,
                        DIM,
                        false,
                    );
                }
                for (row, &index) in hits.iter().skip(off).take(ROWS).enumerate() {
                    let e = Finder::entry(index).unwrap();
                    let y = 168. + 49. * row as f32;
                    let b = Box2(24., y, 488., 44.);
                    target(b, Match(index));
                    c.rect(b, 10., SIDE);
                    c.fit(Box2(40., y + 22., 303., 0.), e.0, 13., WHITE, true);
                    let section = e.section();
                    c.text(
                        474. - c.width(section, 12., false),
                        y + 22.,
                        section,
                        12.,
                        DIM,
                        false,
                    );
                    c.icon(491., y + 22., "next", MINT);
                }
                if n > 0 {
                    c.center(
                        268.,
                        489.,
                        &format!("{}–{} of {n}", off + 1, (off + ROWS).min(n)),
                        13.,
                        DIM,
                        false,
                    );
                    if off > 0 {
                        let b = Box2(24., 470., 126., 38.);
                        button(c, b, "‹  Previous", false, target(b, MoreResults(false)));
                    }
                    if off + ROWS < n {
                        let b = Box2(386., 470., 126., 38.);
                        button(c, b, "Next  ›", false, target(b, MoreResults(true)));
                    }
                }
                "Type to search. Selecting a result opens its settings."
            }
            Page::Quick => {
                c.rect(Box2(24., 126., 488., 220.), 14., SIDE);
                let outputs = [
                    ("Laptop", Route(Output::Laptop)),
                    ("iPhone", Route(Output::Phone)),
                    ("Both", Route(Output::Copy)),
                ];
                let sizes = [
                    ("Full", Edge(0)),
                    ("Fit", Fit),
                    ("Auto", AdaptiveSize),
                    ("1440", Edge(1440)),
                    ("960", Edge(960)),
                    ("720", Edge(720)),
                ];
                let caps = [
                    ("Auto", Rate(None)),
                    ("15", Rate(Some(15))),
                    ("24", Rate(Some(24))),
                    ("30", Rate(Some(30))),
                    ("60", Rate(Some(60))),
                    ("Max", Rate(Some(0))),
                ];
                let themes = [
                    ("Windows", Appearance(Theme::System)),
                    ("Light", Appearance(Theme::Light)),
                    ("Dark", Appearance(Theme::Dark)),
                    ("OLED", Appearance(Theme::Black)),
                ];
                for (i, (name, items)) in [
                    ("Play audio on", &outputs[..]),
                    ("Preview size", &sizes[..]),
                    ("Frame limit", &caps[..]),
                    ("Appearance", &themes[..]),
                ]
                .into_iter()
                .enumerate()
                {
                    let y = 155. + i as f32 * 54.;
                    c.text(40., y, name, 13., WHITE, true);
                    c.rect(Box2(158., y - 18., 340., 36.), 9., BASE);
                    let step = 336. / items.len() as f32;
                    for (j, &(label, id)) in items.iter().enumerate() {
                        let x = 160. + step * j as f32;
                        let b = Box2(x, y - 16., step, 32.);
                        let ok = target(b, id);
                        let selected = match id {
                            Edge(n) => !p.adaptive_size && !p.fit && p.edge == n,
                            Fit => p.fit && !p.adaptive_size,
                            AdaptiveSize => p.adaptive_size,
                            Rate(n) => n == (!p.adaptive).then_some(p.fps),
                            Route(mode) => mode == p.output(),
                            Appearance(theme) => p.theme == theme,
                            _ => false,
                        };
                        if selected {
                            c.rect(b, 8., 0x203634);
                        }
                        c.center(
                            x + step / 2.,
                            y,
                            label,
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
                }
                c.rect(Box2(24., 358., 488., 108.), 14., SIDE);
                toggle(
                    c,
                    385.,
                    "Always on top",
                    "Keep the viewer in front of other windows.",
                    u.pinned,
                    target(Box2(24., 358., 488., 54.), Pin),
                );
                c.line(&[(40., 412.), (496., 412.)], LINE, 1.);
                toggle(
                    c,
                    439.,
                    "Privacy mode",
                    "Hide the mirror when you switch to another app.",
                    p.privacy,
                    target(Box2(24., 412., 488., 54.), Privacy),
                );
                for (x, label, id) in [
                    (24., "Audio setup  ›", ShowAudio),
                    (148., "Customize  ›", Tab(Page::Everyday)),
                    (272., "Workspace  ›", Tab(Page::Workspace)),
                    (
                        396.,
                        if u.next_version.is_some() {
                            "Get update  ›"
                        } else {
                            "Updates  ›"
                        },
                        Tab(Page::Updates),
                    ),
                ] {
                    let b = Box2(x, 476., 116., 35.);
                    button(c, b, label, false, target(b, id));
                }
                if p.privacy {
                    "Hiding the mirror keeps audio, recording and clipboard sync running."
                } else {
                    "Laptop uses Bluetooth. Open Audio setup to choose your iPhone."
                }
            }
            Page::Workspace => {
                c.text(25., 141., "Workspace", 18., WHITE, true);
                if let Some(battery) = u.battery {
                    let label = format!("iPhone  ·  {battery}");
                    c.text(
                        510. - c.width(&label, 12., true),
                        141.,
                        &label,
                        12.,
                        MINT,
                        true,
                    );
                }
                c.rect(Box2(24., 164., 488., 166.), 14., SIDE);
                c.text(40., 192., "Accent", 13., WHITE, true);
                for (i, label) in ["Mint", "Sky", "Lilac", "Rose", "Gold"]
                    .into_iter()
                    .enumerate()
                {
                    let x = 159. + i as f32 * 68.;
                    let b = Box2(x, 171., 65., 42.);
                    target(b, Accent(i as u8));
                    if i as u8 == p.accent {
                        c.rect(b, 9., 0x203634);
                    }
                    c.circle(x + 12., 192., 5., swatch(i as u8), 0.);
                    c.text(x + 22., 192., label, 12., WHITE, true);
                }
                for (y, title, items) in [
                    (
                        247.,
                        "Appearance",
                        vec![
                            ("System", Appearance(Theme::System)),
                            ("Light", Appearance(Theme::Light)),
                            ("Dark", Appearance(Theme::Dark)),
                            ("OLED", Appearance(Theme::Black)),
                        ],
                    ),
                    (
                        301.,
                        "Mini corners",
                        vec![
                            ("Square", Corners(0)),
                            ("Classic", Corners(1)),
                            ("Round", Corners(2)),
                        ],
                    ),
                ] {
                    c.text(40., y, title, 13., WHITE, true);
                    c.rect(Box2(158., y - 19., 340., 38.), 10., BASE);
                    let step = 336. / items.len() as f32;
                    for (j, (label, id)) in items.into_iter().enumerate() {
                        let b = Box2(160. + j as f32 * step, y - 16., step, 32.);
                        target(b, id);
                        let selected = id == Appearance(p.theme) || id == Corners(p.corners);
                        if selected {
                            c.rect(b, 8., 0x203634);
                        }
                        c.center(
                            b.0 + step / 2.,
                            y,
                            label,
                            12.,
                            if selected { MINT } else { DIM },
                            true,
                        );
                    }
                }
                for (i, (label, id)) in [
                    (
                        if u.fullscreen {
                            "Exit full screen"
                        } else {
                            "Full screen"
                        },
                        Fullscreen,
                    ),
                    (
                        if u.audio_only {
                            "Show screen"
                        } else {
                            "Audio only"
                        },
                        AudioOnly,
                    ),
                    ("Mouse & keys  ›", Bindings),
                    ("Edit toolbar  ›", Customize),
                    ("Connection history  ›", History),
                    ("Export diagnostics", ExportReport),
                ]
                .into_iter()
                .enumerate()
                {
                    let b = Box2(
                        24. + 248. * (i % 2) as f32,
                        338. + (i / 2) as f32 * 41.,
                        240.,
                        35.,
                    );
                    button(c, b, label, i == 0, target(b, id));
                }
                let b = Box2(24., 463., 488., 50.);
                c.rect(b, 12., SIDE);
                toggle(
                    c,
                    488.,
                    "Save connection history",
                    "Keep the last 24 events and their times on this PC.",
                    p.save_history,
                    target(b, SaveHistory),
                );
                if p.save_history {
                    "Diagnostic exports include saved connection history."
                } else {
                    "History is off. Existing entries stay on this PC and out of new reports."
                }
            }
            Page::Updates => {
                c.rect(Box2(24., 130., 488., 134.), 14., SIDE);
                c.text(42., 159., "DeviceSteer for Windows", 17., WHITE, true);
                c.text(
                    42.,
                    188.,
                    concat!("Version  ", env!("CARGO_PKG_VERSION")),
                    13.,
                    DIM,
                    false,
                );
                c.fit(
                    Box2(42., 231., 443., 0.),
                    u.update_text
                        .as_deref()
                        .unwrap_or("Check GitHub for newer public releases."),
                    14.,
                    MINT,
                    true,
                );
                c.rect(Box2(24., 278., 488., 70.), 14., SIDE);
                toggle(
                    c,
                    313.,
                    "Check for updates on startup",
                    "Ask before downloading the installer for this PC.",
                    p.updates,
                    target(Box2(24., 278., 488., 70.), AutoUpdates),
                );
                c.wrap(Box2(268.,380.,460.,55.),"After you confirm, the app checks the installer against GitHub’s SHA-256 and saves it in Downloads. Close DeviceSteer and run Setup yourself.",13.,DIM);
                let b = Box2(24., 454., 234., 44.);
                button(
                    c,
                    b,
                    if u.checking_updates {
                        "Checking…"
                    } else {
                        "Check for updates"
                    },
                    u.next_version.is_none(),
                    target(b, CheckUpdates),
                );
                let b = Box2(270., 454., 242., 44.);
                if let Some(n) = u.next_version {
                    button(c, b, "Get installer…", true, target(b, Download(n)));
                } else {
                    button(c, b, "Back to Quick", false, target(b, ShowQuick));
                }
                "Checks use GitHub Releases. Unpublished builds do not appear here."
            }
            Page::Performance => {
                self.chart.draw(c, 24., 0);
                self.chart.draw(c, 274., 1);
                let cap = match self.chart.cap {
                    Some(0) => "45 s   ·   Uncapped".into(),
                    Some(n) if self.chart.saving => format!("45 s   ·   Battery cap {n} fps"),
                    Some(n) => format!("45 s   ·   Limit {n} fps"),
                    None => "DeviceSteer   ·   Last 45 seconds".into(),
                };
                if let Some(advice) = u.recommendation {
                    c.fit(
                        Box2(25., 288., if u.can_apply { 372. } else { 485. }, 0.),
                        advice,
                        12.,
                        MINT,
                        true,
                    );
                    if u.can_apply {
                        let b = Box2(402., 274., 110., 29.);
                        button(c, b, "Apply now", true, target(b, ApplyAdvice));
                    }
                } else {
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
                }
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
                            ("Auto", AdaptiveSize),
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
                            Edge(n) => !p.adaptive_size && !p.fit && n == p.edge,
                            Fit => p.fit && !p.adaptive_size,
                            AdaptiveSize => p.adaptive_size,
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
                let ok = target(Box2(24., 461., 267., 47.), Stats);
                c.text(
                    40.,
                    483.,
                    "Show stats in viewer",
                    13.,
                    if ok { WHITE } else { DIM },
                    true,
                );
                c.rect(
                    Box2(225., 472., 42., 22.),
                    11.,
                    if p.stats { MINT } else { 0x44444e },
                );
                c.circle(
                    if p.stats { 256. } else { 236. },
                    483.,
                    8.,
                    if p.stats { BASE } else { WHITE },
                    0.,
                );
                let b = Box2(296., 466., 202., 34.);
                button(
                    c,
                    b,
                    if u.benchmarking {
                        "Cancel test"
                    } else {
                        "Run 30 s benchmark"
                    },
                    false,
                    target(b, Benchmark),
                );
                if !u.benchmark.is_empty() {
                    &u.benchmark
                } else if u.study && u.backend != Playback::Windows {
                    "Study mode fits the window at up to 960 px and 30 fps."
                } else if p.profiles && u.backend != Playback::Windows {
                    "Profiles limit battery use to 30 fps and background viewing to 15 fps."
                } else if u.backend == Playback::Windows {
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
                c.rect(Box2(24., 125., 488., 232.), 14., SIDE);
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
                    let y = 125. + 58. * i as f32;
                    if i != 0 {
                        c.line(&[(40., y), (496., y)], LINE, 1.);
                    }
                    toggle(
                        c,
                        y + 29.,
                        title,
                        detail,
                        on,
                        target(Box2(24., y, 488., 58.), id),
                    );
                }
                let b = Box2(24., 368., 238., 40.);
                button(c, b, "Customize  ›", false, target(b, Tab(Page::Everyday)));
                let b = Box2(274., 368., 238., 40.);
                button(
                    c,
                    b,
                    "First steps  ›",
                    false,
                    target(b, Tab(Page::Guide(0))),
                );
                let b = Box2(24., 419., 151., 40.);
                button(
                    c,
                    b,
                    if u.floating {
                        "Full viewer"
                    } else {
                        "Phone only"
                    },
                    u.floating,
                    target(b, PhoneOnly(!u.floating)),
                );
                let b = Box2(359., 419., 153., 40.);
                button(c, b, "Updates   ›", false, target(b, Tab(Page::Updates)));
                let b = Box2(184., 419., 166., 40.);
                button(c, b, "Keyboard shortcuts   ›", false, target(b, Keys));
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
                c.text(25., 327., "Listening while recording", 15., WHITE, true);
                c.rect(Box2(24., 347., 488., 68.), 14., SIDE);
                let mode = match p.output() {
                    Output::Phone => "iPhone output",
                    Output::Copy => "Also playing on PC",
                    Output::Laptop if self.speaker.connected => "Bluetooth receiver open",
                    Output::Laptop => "Laptop preferred",
                };
                c.text(40., 370., mode, 14., WHITE, true);
                c.fit(
                    Box2(40., 393., 322., 0.),
                    "Speaker choice is separate from MP4 audio.",
                    12.,
                    DIM,
                    false,
                );
                let b = Box2(387., 360., 110., 42.);
                button(c, b, "Audio   ›", false, target(b, ShowAudio));
                let b = Box2(24., 445., 238., 46.);
                button(
                    c,
                    b,
                    if u.recording {
                        "Stop recording"
                    } else {
                        "Start recording"
                    },
                    true,
                    target(b, Record(!u.recording)),
                );
                let b = Box2(274., 445., 238., 46.);
                if u.recording_timeout {
                    button(c, b, "Restart & record", false, target(b, RestartAndRecord));
                } else {
                    button(c, b, "Save screenshot", false, target(b, Screenshot));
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
                    "Open General to find your screenshots and recordings."
                }
            }
            Page::Audio => {
                c.text(25., 141., "Media output", 15., WHITE, true);
                let b = Box2(354., 122., 158., 34.);
                button(
                    c,
                    b,
                    if u.audio_only {
                        "Show screen"
                    } else {
                        "Audio only"
                    },
                    u.audio_only,
                    target(b, AudioOnly),
                );
                let mode = p.output();
                let speaker = &self.speaker;
                let live = u.live();
                let methods = [
                    (Output::Laptop, "Laptop"),
                    (Output::Phone, "iPhone"),
                    (Output::Copy, "Both"),
                ];
                for (i, (out, title)) in methods.into_iter().enumerate() {
                    let b = Box2(24. + 165. * i as f32, 163., 158., 40.);
                    let enabled = target(b, Route(out));
                    c.rect(b, 11., if out == mode { 0x203d39 } else { SUBTLE });
                    c.center(
                        b.0 + 79.,
                        183.,
                        title,
                        14.,
                        if out == mode {
                            MINT
                        } else if enabled {
                            WHITE
                        } else {
                            MUTED
                        },
                        true,
                    );
                }
                c.rect(Box2(24., 215., 488., 148.), 14., SIDE);
                let (title, help, extra) = match mode {
                    Output::Laptop => (
                        if !live {
                            "Laptop preferred when viewing"
                        } else if u.locked {
                            "Unlock your iPhone to connect audio"
                        } else if u.paused {
                            "Waiting for the video connection"
                        } else if speaker.message.is_empty() {
                            "Set up Bluetooth audio"
                        } else {
                            speaker.message
                        },
                        if speaker.connected {
                            "On iPhone, open Control Center and tap the audio output icon."
                        } else {
                            "Pair your iPhone in Windows Bluetooth settings, then choose it here."
                        },
                        if speaker.connected {
                            "Select this PC if you still hear the iPhone."
                        } else {
                            "DeviceSteer will try that receiver next time."
                        },
                    ),
                    Output::Phone => (
                        "iPhone manages playback",
                        "DeviceSteer will close its Bluetooth receiver and stop PC playback.",
                        "Choose iPhone in Control Center if another device is still selected.",
                    ),
                    Output::Copy => (
                        if !live {
                            "Start viewing to hear a copy"
                        } else if speaker.message.is_empty() {
                            "Waiting for iPhone audio"
                        } else {
                            speaker.message
                        },
                        "USB or Wi-Fi sends a second copy to your default Windows output.",
                        "Choose Laptop to use Bluetooth instead and avoid an echo.",
                    ),
                };
                let title = if speaker.pending {
                    speaker.message
                } else {
                    title
                };
                let dot = if speaker.connected {
                    MINT
                } else if speaker.pending {
                    0xffca89
                } else {
                    DIM
                };
                c.circle(43., 240., 4., dot, 0.);
                c.fit(Box2(56., 240., 444., 0.), title, 14., WHITE, true);
                c.fit(Box2(40., 266., 456., 0.), help, 12.5, DIM, false);
                c.fit(Box2(40., 286., 456., 0.), extra, 12.5, DIM, false);
                let actions = match mode {
                    Output::Laptop if !speaker.connected => [
                        ("Choose iPhone…", ChoosePhone),
                        ("Retry saved iPhone", RetryRoute),
                    ],
                    Output::Laptop => [
                        ("Disconnect receiver", ReleaseReceiver),
                        ("Connection", ShowConnection),
                    ],
                    Output::Phone => [
                        ("Choose iPhone…", ChoosePhone),
                        ("Connection", ShowConnection),
                    ],
                    Output::Copy => [
                        ("Restart PC sound", RestartCopy),
                        ("Connection", ShowConnection),
                    ],
                };
                for (i, (title, action)) in actions.into_iter().enumerate() {
                    let b = Box2(40. + 232. * i as f32, 309., 224., 40.);
                    button(c, b, title, i == 0 && !speaker.connected, target(b, action));
                }
                c.text(25., 387., "Windows sound", 15., WHITE, true);
                let b = Box2(285., 370., 227., 34.);
                button(
                    c,
                    b,
                    "Check audio  ·  plays tone",
                    false,
                    target(b, CheckAudio),
                );
                for (i, (title, id)) in [
                    ("Bluetooth settings", BluetoothSettings),
                    ("Test speakers", SpeakerTest),
                    ("Volume mixer", Mixer),
                ]
                .into_iter()
                .enumerate()
                {
                    let b = Box2(24. + 165. * i as f32, 411., 158., 42.);
                    button(c, b, title, false, target(b, id));
                }
                let msg = if speaker.testing {
                    "Sending test tone…"
                } else {
                    match speaker.test_result {
                        Some(true) => {
                            "Windows accepted the test tone. Check the mixer if you heard nothing."
                        }
                        Some(false) => {
                            "Test failed. Check the Windows audio output and volume mixer."
                        }
                        None if !live => {
                            "Start viewing to choose the paired iPhone or play a copy."
                        }
                        None => "Test speakers checks Windows output only. Start at a low volume.",
                    }
                };
                c.center(268., 481., msg, 12., DIM, false);
                "iOS chooses the playback destination. Calls and alerts may differ."
            }
            Page::Hotspot => {
                c.text(25., 143., "Nearby with Personal Hotspot", 16., WHITE, true);
                c.rect(Box2(24., 167., 488., 225.), 14., SIDE);
                for (i, (title, detail)) in [
                    (
                        "Pair over Wi-Fi first",
                        "Use a trusted network once to save this iPhone in DeviceSteer.",
                    ),
                    (
                        "Turn on Allow Others to Join",
                        "On iPhone, open Settings → Personal Hotspot. Carrier rates may apply.",
                    ),
                    (
                        "Join the iPhone hotspot on this PC",
                        "Open Wi-Fi settings below. Refresh devices on the Connection tab.",
                    ),
                    (
                        "If discovery fails, review the gateway",
                        "Only connect if the Wi-Fi gateway belongs to your own iPhone.",
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    let y = 190. + i as f32 * 55.;
                    c.circle(48., y + 5., 13., 0x203d39, 0.);
                    c.center(48., y + 5., &(i + 1).to_string(), 12., MINT, true);
                    c.text(73., y - 2., title, 13.5, WHITE, true);
                    c.fit(Box2(73., y + 18., 425., 0.), detail, 12., DIM, false);
                }
                for (b, title, id) in [
                    (Box2(24., 409., 238., 42.), "Wi-Fi settings", WifiSettings),
                    (
                        Box2(274., 409., 238., 42.),
                        "Review gateway…",
                        HotspotAddress,
                    ),
                ] {
                    button(c, b, title, id == HotspotAddress, target(b, id));
                }
                let note = if !u.idle() {
                    "Stop viewing before trying a hotspot."
                } else if u.wifi_saved.is_empty() {
                    "Save a Wi-Fi pairing first, then return here."
                } else {
                    "A hotspot can share internet even if iOS blocks mirroring."
                };
                c.center(268., 478., note, 12., DIM, false);
                "This needs a nearby phone. It does not provide remote cellular access."
            }
            Page::Pairings => {
                c.text(25., 141., "Wi-Fi pairings", 18., WHITE, true);
                let count = u.wifi_saved.len();
                let status = if u.wifi_unreadable {
                    format!("{count} saved  ·  Read error")
                } else {
                    format!("{count} saved on this PC")
                };
                c.text(
                    510. - c.width(&status, 12., true),
                    141.,
                    &status,
                    12.,
                    if u.wifi_unreadable { 0xffca89 } else { DIM },
                    true,
                );
                c.rect(Box2(24., 164., 488., 137.), 14., SIDE);
                let selected = u.device();
                let label = selected
                    .and_then(|d| d.name.as_deref().or(d.model_name.as_deref()))
                    .unwrap_or(if selected.is_some() {
                        "iPhone"
                    } else {
                        "No phone selected"
                    });
                c.fit(Box2(42., 194., 314., 0.), label, 16., WHITE, true);
                let hint = if u.paired() {
                    "Saved Wi-Fi pairing"
                } else if u.wifi_unreadable {
                    "Unreadable records can be reset"
                } else {
                    "No saved pairing for this phone"
                };
                c.text(
                    42.,
                    219.,
                    hint,
                    12.,
                    if u.paired() { MINT } else { DIM },
                    false,
                );
                if u.devices.len() > 1 {
                    let b = Box2(363., 181., 132., 39.);
                    button(c, b, "Next phone", false, target(b, CyclePhone));
                }
                for (x, label, id) in [
                    (40., "Forget this phone…", ForgetPhone),
                    (272., "Reset all pairings…", ResetWifi),
                ] {
                    let b = Box2(x, 243., 224., 42.);
                    let ok = target(b, id);
                    c.rect(b, 10., if ok { 0x352129 } else { SUBTLE });
                    c.center(
                        x + 112.,
                        264.,
                        label,
                        13.,
                        if ok { 0xff969e } else { MUTED },
                        true,
                    );
                }
                c.text(
                    25.,
                    326.,
                    "Pair again after forgetting this PC",
                    15.,
                    WHITE,
                    true,
                );
                for (n, step) in [
                    "Join the same trusted home Wi-Fi and unlock the iPhone.",
                    "Choose Pair over Wi-Fi here. On the phone, open Settings.",
                    "Privacy & Security → Developer Mode → Other Devices",
                    "Select DeviceSteer. Enter the code on the iPhone when asked.",
                ]
                .into_iter()
                .enumerate()
                {
                    let y = 356. + n as f32 * 25.;
                    c.circle(35., y, 10., 0x203634, 0.);
                    c.center(35., y, &(n + 1).to_string(), 11., MINT, true);
                    c.fit(
                        Box2(54., y, 457., 0.),
                        step,
                        13.,
                        if n == 2 { WHITE } else { DIM },
                        n == 2,
                    );
                }
                for (x, label, id) in [
                    (24., "Pair over Wi-Fi", NewWifi),
                    (272., "Windows Wi-Fi settings", WifiSettings),
                ] {
                    let b = Box2(x, 458., 240., 44.);
                    button(c, b, label, id == NewWifi, target(b, id));
                }
                if u.idle() {
                    "Only DeviceSteer Wi-Fi records on this PC are removed."
                } else {
                    "Stop viewing or finish the current task to change pairings."
                }
            }
            Page::Connection => {
                let reason = self.diagnostic();
                let ok = u.connected.is_some();
                let accent = if ok && !u.link_health().1 {
                    MINT
                } else {
                    0xffca89
                };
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
                        format!("{}  ·  {:.1} s", u.link_health().0, q.window_secs)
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
                        ("Video", q.map(|q| format!("{:.0} fps", q.fps))),
                        ("Lost packets", q.map(|q| q.lost.to_string())),
                        ("Reply", u.reply_ms.map(|ms| format!("{ms} ms"))),
                        (
                            "Jitter",
                            q.and_then(|q| q.jitter_ms).map(|v| format!("{v:.1} ms")),
                        ),
                        ("Local p95", u.local_delay.map(|d| format!("{d} ms"))),
                        (
                            "Skipped",
                            (u.live_codec != Some("HEVC · Windows") && u.live_codec.is_some())
                                .then(|| u.skipped.to_string()),
                        ),
                    ];
                    for (i, (title, value)) in vals.into_iter().enumerate() {
                        let x = 68. + 80. * i as f32;
                        c.center(x, 201., title, 11., DIM, false);
                        c.center(
                            x,
                            233.,
                            value.as_deref().unwrap_or("—"),
                            15.,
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
                let manage = Box2(321., 284., 175., 33.);
                button(
                    c,
                    manage,
                    "Manage pairings  ›",
                    false,
                    target(manage, Tab(Page::Pairings)),
                );
                let saved = if u.paired() {
                    "Saved"
                } else if u.wifi_unreadable {
                    "Unreadable"
                } else {
                    "None found"
                };
                c.text(
                    300. - c.width(saved, 13., true),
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
                    if p.cable {
                        "Customize is set to prefer USB."
                    } else {
                        "Try the saved wireless connection first."
                    },
                    p.wifi && !p.cable,
                    target(Box2(24., 322., 488., 55.), Wifi),
                );
                toggle(
                    c,
                    405.,
                    "Switch on disconnect",
                    if p.cable {
                        "Enabled by the USB preference in Customize."
                    } else if u.live() {
                        "Stop viewing to change USB and Wi-Fi recovery."
                    } else {
                        "Retry this iPhone on the other connection if available."
                    },
                    p.failover || p.cable,
                    target(Box2(24., 378., 488., 55.), Failover),
                );
                for (b, title, id) in [
                    (Box2(24., 445., 151., 46.), "Refresh devices", Refresh),
                    (Box2(184., 445., 166., 46.), "Connect by address", Address),
                    (
                        Box2(359., 445., 153., 46.),
                        "Hotspot help   ›",
                        Tab(Page::Hotspot),
                    ),
                ] {
                    button(c, b, title, id == Refresh, target(b, id));
                }
                if u.live() {
                    "Reply includes iPhone processing. Local p95 measures PC delay."
                } else {
                    "Refreshing leaves saved Wi-Fi pairings in place."
                }
            }
        };
        let size = if c.width(footer, 12., false) > 494. {
            11.
        } else {
            12.
        };
        c.center(268., 530., footer, size, DIM, false);
        if let Some((b, id)) = out.0.iter().find(|(_, v)| Some(*v) == self.focus)
            && !id.main_tab()
        {
            c.line(
                &[(b.0 + 9., b.1 + b.3 - 2.), (b.0 + b.2 - 9., b.1 + b.3 - 2.)],
                NAV_INK,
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
    fn automatic_usb_switching_is_an_opt_in_override() {
        let mut p = Preferences::read(&serde_json::Value::Null);
        assert!(!p.launch && !p.cable && !p.profiles && !p.snap && !p.tour_seen);
        p.launch = true;
        p.cable = true;
        p.snap = true;
        p.profiles = true;
        p.tour_seen = true;
        let prefs = Preferences::read(&p.write(serde_json::Value::Null));
        assert!(prefs.launch && prefs.cable && prefs.profiles && prefs.snap && prefs.tour_seen);
        let mut panel = Panel {
            prefs,
            ui: &Ui::default(),
            speaker: SpeakerState::default(),
            page: Page::Everyday,
            focus: None,
            chart: &Chart::default(),
        };
        assert!(panel.enabled(Cable) && !panel.enabled(Wifi) && !panel.enabled(Failover));
        assert!(!panel.enabled(Study) && !panel.enabled(Benchmark) && !panel.enabled(Share));
        panel.prefs.cable = false;
        assert!(panel.enabled(Wifi) && panel.enabled(Failover));
        assert!(allowed(
            &Ui {
                mode: Mode::Live,
                ..Ui::default()
            },
            Benchmark
        ));
        assert!(!allowed(
            &Ui {
                mode: Mode::Live,
                ..Ui::default()
            },
            Cable
        ));
    }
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
    fn wifi_removal_requires_an_idle_viewer_and_a_matching_record() {
        use Choice::*;
        let chart = Chart::default();
        let mut u = Ui::default();
        let allowed = |u: &Ui, id| {
            Panel {
                ui: u,
                prefs: Preferences::read(&serde_json::Value::Null),
                speaker: SpeakerState::default(),
                page: Page::Pairings,
                focus: None,
                chart: &chart,
            }
            .enabled(id)
        };
        assert!(allowed(&u, NewWifi));
        assert!(!allowed(&u, ForgetPhone) && !allowed(&u, ResetWifi));
        u.wifi_unreadable = true;
        assert!(allowed(&u, ResetWifi) && !allowed(&u, ForgetPhone));
        u.wifi_saved = vec!["phone".into()];
        u.wifi_unreadable = false;
        assert!(allowed(&u, ResetWifi) && !allowed(&u, ForgetPhone));
        for mode in [
            Mode::Pair,
            Mode::List,
            Mode::Live,
            Mode::Starting,
            Mode::Closing,
        ] {
            u.mode = mode;
            assert!(!allowed(&u, ResetWifi) && !allowed(&u, NewWifi) && !allowed(&u, ForgetPhone));
        }
    }
    #[test]
    fn tab_colors_are_steady_across_accents_and_distinguish_hover_and_press() {
        for light in [false, true] {
            set_light(light);
            let paint = |accent, hover, down| {
                set_accent(accent, false);
                let mut c = Canvas::new(536, 44, 1.);
                Page::Quick.draw_tabs(
                    &mut c,
                    1.,
                    TabState {
                        hover,
                        down,
                        ..Default::default()
                    },
                );
                c.p.take()
            };
            let hover = Some(Tab(Page::Audio));
            assert!(paint(0, None, None) == paint(3, None, None));
            assert!(paint(3, hover, None) != paint(3, None, None));
            assert!(paint(3, hover, hover) != paint(3, hover, None));
        }
        set_light(false);
        set_accent(0, false);
        for child in [Page::Workspace, Page::Everyday, Page::Guide(1)] {
            assert_eq!(child.indicator(), Page::Quick.indicator());
        }
    }

    #[test]
    fn painted_targets_are_reachable_by_keyboard_and_pointer_at_each_scale() {
        let u = Ui::default();
        let p = Preferences::read(&serde_json::Value::Null);
        let chart = Chart::default();
        for scale in [0.75, 1., 1.5, 2.] {
            let mut c = Canvas::new((W * scale) as u32, (H * scale) as u32, scale);
            for page in [
                Page::Guide(0),
                Page::Guide(1),
                Page::Guide(2),
                Page::Everyday,
                Page::Workspace,
                Page::Pairings,
                Page::Search,
                Page::Quick,
                Page::Updates,
                Page::Sound,
                Page::Audio,
                Page::Hotspot,
                Page::Connection,
                Page::General,
                Page::Performance,
            ] {
                let panel = Panel {
                    ui: &u,
                    prefs: p,
                    speaker: SpeakerState::default(),
                    page,
                    focus: None,
                    chart: &chart,
                };
                let targets = panel.paint(&mut c, &finder::Finder::default());
                assert_eq!(targets.0.iter().filter(|(_, id)| id.main_tab()).count(), 6);
                for (tab, label, x, w) in tabs() {
                    assert!(c.width(label, 12., true) <= w - 4.);
                    for y in [69., 89., 109.] {
                        assert_eq!(targets.hit(x + w / 2., y), Some(Tab(tab)));
                    }
                }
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
            speaker: SpeakerState::default(),
            page: Page::Sound,
            focus: None,
            chart: &Chart::default(),
        }
        .enabled(choice)
    }
    #[test]
    fn installer_choice_expires_immediately_when_checking_again() {
        let mut u = Ui {
            next_version: Some(17),
            ..Ui::default()
        };
        assert!(allowed(&u, Download(17)));
        assert!(!allowed(&u, Download(16)));
        u.checking_updates = true;
        assert!(!allowed(&u, Download(17)) && !allowed(&u, CheckUpdates));
    }
    #[test]
    fn the_viewer_button_never_reverses_a_newer_change() {
        let mut u = Ui::default();
        assert!(!allowed(&u, PhoneOnly(true)));
        u.mode = Mode::Live;
        assert!(allowed(&u, PhoneOnly(true)) && !allowed(&u, PhoneOnly(false)));
        u.floating = true;
        u.locked = true;
        assert!(!allowed(&u, PhoneOnly(true)) && allowed(&u, PhoneOnly(false)));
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
    fn only_start_or_restore_sound_for_an_unlocked_session() {
        let mut u = Ui {
            mode: Mode::Live,
            ..Ui::default()
        };
        assert!(allowed(&u, ChoosePhone) && allowed(&u, Route(Output::Copy)));
        assert!(!allowed(&u, HotspotAddress));
        u.locked = true;
        assert!(!allowed(&u, RetryRoute) && !allowed(&u, ChoosePhone));
        assert!(allowed(&u, Route(Output::Phone)) && !allowed(&u, Route(Output::Laptop)));
        u.locked = false;
        u.paused = true;
        assert!(!allowed(&u, Route(Output::Copy)) && !allowed(&u, ChoosePhone));
        u.mode = Mode::Idle;
        u.paused = false;
        assert!(!allowed(&u, HotspotAddress));
        u.wifi_saved.push("paired".into());
        assert!(allowed(&u, HotspotAddress));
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
        assert!(allowed(&u, Route(Output::Copy)));
        let mut panel = Panel {
            ui: &Ui::default(),
            prefs: Preferences::read(&serde_json::Value::Null),
            speaker: SpeakerState::default(),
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
