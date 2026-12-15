use crate::{draw::*, layout::Box2};
use devicesteer_core::{DeviceInfo, SetupStep, Transport};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Quick,
    AudioPanel,
    LinkPanel,
    Pin,
    Record(bool),
    Controls,
    Alerts,
    More,
    Export,
    Tools,
    Shot,
    Decoder,
    Refresh,
    Pair,
    Next,
    Sidebar,
    Details,
    Float,
    Back,
    Switcher,
    View,
    Cancel,
    Stop,
    Home,
    Down,
    Up,
    Lock,
    Keyboard,
    Dock,
}
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Idle,
    List,
    Pair,
    Setup,
    Starting,
    Live,
    Closing,
    Error,
}
#[derive(Default, Debug, Copy, Clone, PartialEq, Eq)]
pub enum Playback {
    #[default]
    Auto,
    Cpu,
    Windows,
}
impl Playback {
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Cpu,
            Self::Cpu => Self::Windows,
            Self::Windows => Self::Auto,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "D3D11 / CPU",
            Self::Cpu => "CPU",
            Self::Windows => "Windows",
        }
    }
}
#[derive(Default)]
pub struct Ui {
    pub output_status: &'static str,
    pub local_delay: Option<u16>,
    pub skipped: u64,
    pub update_text: Option<String>,
    pub next_version: Option<u32>,
    pub checking_updates: bool,
    pub phase: f32,
    pub pinned: bool,
    pub stop_minimized: bool,
    pub exported: Option<std::path::PathBuf>,
    pub recording: bool,
    pub recording_time: std::time::Duration,
    pub recording_bytes: u64,
    pub recording_sound: bool,
    pub storage_notice: Option<&'static str>,
    pub quality: Option<devicesteer_core::StreamQuality>,
    pub expanded: bool,
    pub waiting_for_frame: bool,
    pub recording_timeout: bool,
    pub paused: bool,
    pub locked: bool,
    pub private: Option<std::net::Ipv4Addr>,
    pub connected: Option<Transport>,
    pub stats: String,
    pub toast: String,
    pub backend: Playback,
    pub live_codec: Option<&'static str>,
    pub devices: Vec<DeviceInfo>,
    pub selected: usize,
    pub no_usb: bool,
    pub wifi_saved: Vec<String>,
    pub wifi_unreadable: bool,
    pub discovery: devicesteer_core::Discovery,
    pub last_failure: Option<devicesteer_core::ConnectionDiagnostic>,
    pub waiting_wifi: bool,
    pub mode: Mode,
    pub keyboard: bool,
    pub hidden: bool,
    pub details: bool,
    pub reversed: bool,
    pub floating: bool,
    pub side: bool,
    pub detail: String,
    pub pin: String,
    pub aspect: f32,
    pub pixels: Option<(u32, u32)>,
    pub hover: Option<Action>,
}
#[derive(Default)]
pub struct View {
    pub spinner: Option<(f32, f32)>,
    pub badge: Option<Box2>,
    pub targets: Vec<(Box2, Action)>,
    pub screen: Option<Box2>,
    hover: Option<Action>,
}
impl View {
    pub fn hit(&self, x: f32, y: f32) -> Option<Action> {
        self.targets
            .iter()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, a)| *a)
    }
    fn button(
        &mut self,
        c: &mut Canvas,
        r: Box2,
        a: Action,
        text: &str,
        icon: &str,
        primary: bool,
    ) {
        self.targets.push((r, a));
        let active = self.hover == Some(a);
        let (bg, fg) = if primary {
            (if active { 0x9ff5de } else { MINT }, 0x06221e)
        } else if a == Action::Stop {
            (if active { 0x572633 } else { 0x352129 }, 0xff969e)
        } else {
            (if active { 0x283646 } else { 0x26262c }, WHITE)
        };
        c.rect(r, 11., bg);
        if text.is_empty() {
            c.icon(r.0 + r.2 * 0.5, r.1 + r.3 * 0.5, icon, fg);
            return;
        }
        let size = 14f32.min(
            14. * (r.2 - if icon.is_empty() { 20. } else { 48. })
                / c.width(text, 14., true).max(1.),
        );
        let off = if icon.is_empty() { 0. } else { 28. };
        let x = r.0 + 0.5 * (r.2 - c.width(text, size, true) - off);
        let y = r.1 + r.3 * 0.5;
        if off > 0. {
            c.icon(x + 10., y, icon, fg);
        }
        c.text(x + off, y, text, size, fg, true);
    }
}
#[derive(Clone)]
pub struct Catalog(Value);
impl Catalog {
    pub fn load(locale: &str) -> Self {
        macro_rules! lang {
            ($s:literal) => {
                include_str!(concat!("../../../app/src/locales/", $s, ".json"))
            };
        }
        let data = match locale {
            "de" => lang!("de"),
            "fr" => lang!("fr"),
            "it" => lang!("it"),
            "es" => lang!("es"),
            "pt-BR" => lang!("pt-BR"),
            "ja" => lang!("ja"),
            "ko" => lang!("ko"),
            "zh-Hans" => lang!("zh-Hans"),
            "zh-Hant" => lang!("zh-Hant"),
            _ => lang!("en"),
        };
        Self(serde_json::from_str(data).unwrap())
    }
    pub fn t(&self, key: &str) -> &str {
        self.0[key].as_str().unwrap_or("—")
    }
}
impl Ui {
    pub fn device(&self) -> Option<&DeviceInfo> {
        self.devices.get(self.selected)
    }
    pub fn can_activate(&self, action: Action) -> bool {
        use Action::*;
        let access = self.live() && !self.paused && !self.locked;
        match action {
            Shot | Home | Back | Switcher | Controls | Alerts | Up | Down | Keyboard => access,
            Record(start) => self.live() && self.recording != start && (!start || access),
            Lock => self.live() && !self.paused,
            Float | Dock | More | Quick | LinkPanel | AudioPanel => self.live(),
            _ => true,
        }
    }
    // A quiet screen can send very few frames. Do not use FPS as a sign
    // of packet loss or guess network latency from receiver frame spacing.
    pub fn link_health(&self) -> (&'static str, bool) {
        if self.paused {
            return ("Recovering", true);
        }
        match self.quality {
            Some(q) if q.lost > 0 => ("Packet loss", true),
            Some(q) if q.jitter_ms.is_some_and(|j| j >= 20.) => ("Uneven", true),
            Some(q) if q.jitter_ms.is_some() => ("Stable", false),
            _ => ("Waiting", false),
        }
    }
    pub fn live(&self) -> bool {
        self.mode == Mode::Live
    }
    pub fn idle(&self) -> bool {
        matches!(self.mode, Mode::Idle | Mode::Error)
    }
    pub fn tools_available(&self) -> bool {
        self.live() || self.idle() || self.mode == Mode::List
    }
    pub fn paired(&self) -> bool {
        self.device()
            .is_some_and(|d| self.wifi_saved.contains(&d.udid))
    }
    #[cfg(any(windows, test))]
    pub fn found(&mut self, list: devicesteer_core::DeviceList, paired: Option<String>) {
        let target = paired
            .as_deref()
            .or_else(|| self.device().map(|d| d.udid.as_str()));
        self.selected = target
            .and_then(|id| list.devices.iter().position(|d| d.udid == id))
            .unwrap_or_default();
        self.private = None;
        self.devices = list.devices;
        self.no_usb = list.usbmuxd_missing.is_some();
        self.wifi_saved = list.wifi_saved;
        self.wifi_unreadable = list.wifi_unreadable;
        self.discovery = list.discovery;
        self.last_failure = None;
    }
    pub fn offline(&self) -> bool {
        self.device().is_some_and(|d| d.transports.is_empty())
    }
    pub fn nearby(&mut self, udid: &str) -> bool {
        if self.mode != Mode::Idle || self.private.is_some() || !self.offline() || !self.paired() {
            return false;
        }
        let Some(d) = self
            .devices
            .get_mut(self.selected)
            .filter(|d| d.udid == udid)
        else {
            return false;
        };
        d.transports.push(Transport::Wifi);
        true
    }
    pub fn render(&self, c: &mut Canvas, lang: &Catalog) -> View {
        let t = |key: &str| lang.t(key);
        let mut view = View {
            hover: self.hover,
            ..Default::default()
        };
        let w = c.p.width() as f32 / c.s;
        let h = c.p.height() as f32 / c.s;
        if self.floating && self.live() {
            view.screen = Some(Box2(0., 0., w, h).fit(self.aspect.max(0.15)));
            return view;
        }
        let sw = if !self.hidden && w >= 760. { 272. } else { 0. };
        let width = w - sw;
        let cx = sw + width / 2.;
        let cy = h / 2. + 32.;
        let d = self.device();
        let model = d
            .and_then(|d| d.model_name.as_deref().or(d.name.as_deref()))
            .unwrap_or("iPhone");
        let name = d.and_then(|d| d.name.as_deref()).unwrap_or(model);
        let usb = self
            .connected
            .map(|t| t == Transport::Usb)
            .unwrap_or_else(|| d.is_some_and(|d| d.transports.contains(&Transport::Usb)));
        let saved = self.offline() && !self.live();
        let new_pair = if saved || self.paired() {
            t("p7.add")
        } else {
            t("sidebar.pairWifi")
        };
        let link = if saved {
            t("p7.saved")
        } else if self.private.is_some() {
            t("p4.private")
        } else if usb {
            "USB"
        } else {
            "Wi-Fi"
        };
        let setup = d.and_then(|d| d.setup);
        let unsupported = d.and_then(|d| d.unsupported.as_deref().or(d.error.as_deref()));
        let status = match self.mode {
            Mode::Idle if unsupported.is_some() => t("device.unavailable"),
            Mode::Idle if setup.is_some() => t("info.streamNeedsSetup"),
            Mode::Idle if saved => t("p7.offline"),
            Mode::Idle if d.is_some() => t("native.ready"),
            Mode::Idle => t("device.disconnected"),
            Mode::Live => t("local.live"),
            Mode::Pair => t("device.pairingWifi"),
            Mode::List => t("p7.search"),
            Mode::Error => t("info.streamError"),
            Mode::Closing => t("session.stop"),
            _ => t("common.connecting"),
        };
        let tint = if self.live()
            || self.mode == Mode::Idle
                && !saved
                && d.is_some()
                && setup.is_none()
                && unsupported.is_none()
        {
            MINT
        } else if self.mode == Mode::List {
            0x82bcff
        } else {
            DIM
        };
        if sw > 0. {
            c.rect(Box2(0., 0., sw, h), 0., SIDE);
            c.rect(Box2(sw - 1., 0., 1., h), 0., LINE);
            c.brand(19., 13., 40.);
            c.text(66., 33., t("local.brand"), 19., WHITE, true);
            c.text(
                22.,
                98.,
                &t("sidebar.devices").to_uppercase(),
                11.,
                DIM,
                true,
            );
            let iconc = |a| if self.hover == Some(a) { MINT } else { DIM };
            c.icon(235., 97., "refresh", iconc(Action::Refresh));
            if self.idle() {
                view.targets
                    .push((Box2(214., 78., 44., 39.), Action::Refresh));
            }
            if let Some(d) = d {
                let box2 = Box2(16., 122., sw - 32., 74.);
                c.rect(box2, 13., 0x2d615e);
                c.rect(
                    Box2(17., 123., sw - 34., 72.),
                    12.,
                    if self.hover == Some(Action::Next) {
                        0x20403f
                    } else {
                        0x172f32
                    },
                );
                c.phone(Box2(34., 137., 21., 44.));
                c.fit(Box2(72., 147., 148., 0.), name, 14., WHITE, true);
                c.circle(76., 172., 3., tint, 0.);
                c.fit(Box2(87., 172., 100., 0.), link, 12., 0xb1cecc, false);
                if self.devices.len() > 1 {
                    c.text(
                        191.,
                        172.,
                        &format!("{}/{}", self.selected + 1, self.devices.len()),
                        11.,
                        DIM,
                        false,
                    );
                    c.icon(237., 158., "next", MINT);
                    if self.idle() {
                        view.targets.push((box2, Action::Next));
                    }
                }
                c.text(22., 302., &t("info.device").to_uppercase(), 11., DIM, true);
                let os = format!("iOS {}", d.os_version.as_deref().unwrap_or("—"));
                let px = self
                    .pixels
                    .map(|(w, h)| format!("{w} × {h}"))
                    .unwrap_or_default();
                for (idx, (key, text)) in [
                    ("info.model", model),
                    ("info.os", &os),
                    ("info.connection", link),
                    ("info.screen", &px),
                    (
                        "info.video",
                        if self.live() {
                            self.live_codec.unwrap_or("HEVC")
                        } else {
                            ""
                        },
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    if text.is_empty() {
                        continue;
                    }
                    let y = 342. + idx as f32 * 36.;
                    c.fit(Box2(22., y, 87., 0.), t(key), 13., DIM, false);
                    let tw = c.width(text, 13., false).min(143.);
                    c.fit(Box2(sw - 23. - tw, y, 144., 0.), text, 13., WHITE, false);
                }
            } else {
                c.rect(Box2(16., 122., sw - 32., 74.), 13., 0x1b232e);
                c.center(
                    sw / 2.,
                    159.,
                    if self.mode == Mode::List {
                        t("p7.search")
                    } else {
                        t("list.empty")
                    },
                    14.,
                    DIM,
                    false,
                );
            }
            if self.idle() {
                view.button(
                    c,
                    Box2(16., 208., sw - 32., 43.),
                    Action::Pair,
                    new_pair,
                    "wifi",
                    false,
                );
            } else if self.live() {
                view.button(
                    c,
                    Box2(16., 208., sw - 32., 43.),
                    Action::Stop,
                    t("more.stopViewing"),
                    "stop",
                    false,
                );
            }
            c.rect(Box2(22., 274., sw - 44., 1.), 0., LINE);
            c.rect(Box2(22., h - 91., sw - 44., 1.), 0., LINE);
            c.icon(32., h - 62., "leaf", MINT);
            c.fit(
                Box2(54., h - 62., 204., 0.),
                t(if self.stop_minimized {
                    "native.eco"
                } else {
                    "p6.background"
                }),
                13.,
                WHITE,
                false,
            );
            c.text(
                54.,
                h - 36.,
                if cfg!(target_arch = "x86_64") && cfg!(windows) {
                    "Rust   /   Windows x64"
                } else {
                    "Rust   /   Windows ARM64"
                },
                12.,
                DIM,
                false,
            );
        }
        c.rect(Box2(sw, 61., width, 1.), 0., LINE);
        let show = w >= 760. || self.live();
        let tight = self.live() && width < 465.;
        let pane_x = if tight { 21. } else { 33. };
        let toggle = if w >= 760. {
            Action::Sidebar
        } else {
            Action::Details
        };
        if show {
            c.icon(
                sw + pane_x,
                33.,
                "pane",
                if self.hover == Some(toggle) || (toggle == Action::Details && self.details) {
                    MINT
                } else {
                    DIM
                },
            );
            view.targets
                .push((Box2(sw + pane_x - 20., 12., 40., 42.), toggle));
        }
        let branded = !show && self.tools_available();
        if branded {
            c.brand(14., 14., 34.);
        }
        let start = sw
            + if tight {
                45.
            } else if show {
                62.
            } else if branded {
                56.
            } else {
                22.
            };
        let title = if self.live() {
            model
        } else if branded {
            t("local.brand")
        } else {
            t("native.screen")
        };
        let badge = if self.live() {
            if self.paused {
                t("p4.reconnect").into()
            } else if self.locked {
                t("p4.locked").into()
            } else if self.recording {
                t(if self.waiting_for_frame {
                    "bar.waiting"
                } else {
                    "bar.recording"
                })
                .into()
            } else if self.keyboard {
                t("keyboard.label").into()
            } else if self.reversed {
                format!("{link}  ·  ↕")
            } else if tight {
                format!("{link} · {status}")
            } else {
                format!("{link}  ·  {status}")
            }
        } else if self.idle() {
            self.backend.label().to_owned()
        } else {
            String::new()
        };
        let hint = {
            use Action::*;
            match self.hover {
                Some(Tools) => Some("p12.settings"),
                Some(Pin) => Some("p4.pin"),
                Some(Shot) => Some("p4.shot"),
                Some(Record(true)) => Some("p4.record"),
                Some(Record(false)) => Some("p4.end"),
                Some(Controls) => Some("p4.cc"),
                Some(Alerts) => Some("p4.notifications"),
                Some(Stop) => Some("session.stop"),
                Some(Home) => Some("deviceBar.home"),
                Some(Back) => Some("native.back"),
                Some(Switcher) => Some("native.switcher"),
                Some(Down) => Some("deviceBar.volumeDown"),
                Some(Up) => Some("deviceBar.volumeUp"),
                Some(Lock) => Some("native.power"),
                Some(Keyboard) => Some("keyboard.label"),
                Some(Float) => Some("native.phoneOnly"),
                Some(Dock) => Some(if self.side {
                    "local.bottom"
                } else {
                    "local.side"
                }),
                Some(Details) => Some("info.device"),
                Some(Sidebar) => Some("sidebar.toggleHelp"),
                _ => None,
            }
        };
        let badge = hint.map(|key| t(key).to_owned()).unwrap_or(badge);
        let badge = if self.idle()
            && self.wifi_unreadable
            && !self.paired()
            && d.is_some()
            && hint.is_none()
        {
            t("p10.unreadable").to_owned()
        } else {
            badge
        };
        let badge = if !self.toast.is_empty() {
            self.toast.clone()
        } else {
            badge
        };
        let settings_width = if width >= 420. { 110. } else { 88. };
        let pill_end = w - if self.tools_available() {
            settings_width + 37.
        } else {
            18.
        };
        let pill_width = if self.live() {
            0.
        } else {
            (c.width(status, 12., true) + 32.).min(123.)
        };
        let roomy = width >= 620.;
        let slot = if width >= 420. { 42. } else { 36. };
        let stop_width = if sw > 0. {
            0.
        } else if roomy {
            81.
        } else {
            slot + 4.
        };
        let settings_end = w - 10. - stop_width;
        let before_settings = settings_end - settings_width;
        let left_edge = before_settings - 6. - slot * 3.;
        let text_width = (if self.live() {
            left_edge - 5.
        } else {
            pill_end - pill_width - 8.
        }) - start;
        // The full device name remains available through device details.
        let title =
            if self.live() && text_width < c.width(title, 15., true) && title.starts_with("iPhone")
            {
                "iPhone"
            } else {
                title
            };
        let title_y = if badge.is_empty() { 33. } else { 23. };
        let explain = self.live()
            && (hint.is_some() || !self.toast.is_empty())
            && c.width(&badge, 11., false) > text_width;
        if explain {
            c.wrap(
                Box2(start + text_width * 0.5, 22., text_width, 18.),
                &badge,
                11.,
                MINT,
            );
        } else if !badge.is_empty() {
            c.fit(
                Box2(start, 42., text_width, 0.),
                &badge,
                11.,
                if self.keyboard
                    || self.locked
                    || !self.toast.is_empty()
                    || hint.is_some()
                    || self.hover == Some(Action::Decoder)
                {
                    MINT
                } else {
                    DIM
                },
                false,
            );
            if self.idle() && self.toast.is_empty() && hint.is_none() && !self.wifi_unreadable {
                view.targets.push((
                    Box2(start - 3., 33., text_width.clamp(1., 135.), 27.),
                    Action::Decoder,
                ));
            }
        }
        if !explain {
            c.fit(
                Box2(start, title_y, text_width, 0.),
                title,
                15.,
                WHITE,
                true,
            );
        }
        if self.tools_available() {
            let right = if self.live() { settings_end } else { w - 12. };
            let b = Box2(right - settings_width, 12., settings_width, 38.);
            if !self.live() {
                c.rect(Box2(b.0 - 10., 18., 1., 26.), 0., LINE);
            }
            let over = self.hover == Some(Action::Tools);
            c.rect(b, 11., if over { 0x24433e } else { 0x29292f });
            c.icon(b.0 + 18., 31., "settings", if over { MINT } else { WHITE });
            let label = t("bar.settings");
            let font = (12.5 * (b.2 - 36.) / c.width(label, 12.5, true).max(1.)).min(12.5);
            c.center(
                b.0 + 31. + (b.2 - 36.) * 0.5,
                31.,
                label,
                font,
                if over { MINT } else { WHITE },
                true,
            );
            view.targets.push((b, Action::Tools));
        }
        if self.live() {
            let dot = if self.paused || self.waiting_for_frame {
                0xffca89
            } else if self.recording {
                0xff676f
            } else {
                MINT
            };
            c.circle(
                sw + pane_x + 13.,
                20.,
                if self.recording { 5. } else { 3.5 },
                dot,
                0.,
            );
            if sw == 0. {
                view.button(
                    c,
                    Box2(settings_end + 4., 12., stop_width - 4., 38.),
                    Action::Stop,
                    if roomy { t("session.stop") } else { "" },
                    "stop",
                    false,
                );
            }
            for (i, (id, icon)) in [
                (Action::Pin, "pin"),
                (Action::Shot, "camera"),
                (
                    Action::Record(!self.recording),
                    if self.recording { "finish" } else { "record" },
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let r = Box2(left_edge + slot * i as f32, 12., slot - 1., 38.);
                let over = self.hover == Some(id);
                let pinned = id == Action::Pin && self.pinned;
                let record = matches!(id, Action::Record(_));
                let enabled = self.can_activate(id);
                if pinned || over && enabled || record && self.recording {
                    c.rect(
                        r,
                        10.,
                        if pinned {
                            0x193c37
                        } else if record {
                            0x3b232c
                        } else {
                            0x303037
                        },
                    );
                }
                let fg = if !enabled {
                    0x686871
                } else if record {
                    if self.waiting_for_frame {
                        0xffca89
                    } else {
                        0xff858c
                    }
                } else if pinned || over {
                    MINT
                } else {
                    WHITE
                };
                c.icon(r.0 + r.2 * 0.5, 31., icon, fg);
                if enabled {
                    view.targets.push((r, id));
                }
            }
        } else {
            let bw = pill_width;
            let sx = pill_end - bw;
            let pill = Box2(sx, 16., bw, 30.);
            view.badge = Some(pill);
            c.rect(pill, 15., mix(BASE, tint, 0.09));
            c.circle(sx + 13., 31., 3., tint, 0.);
            c.fit(Box2(sx + 23., 31., bw - 28., 0.), status, 12., tint, true);
        }
        if self.live() {
            let side = self.side;
            let (health, warning) = self.link_health();
            let bar = 32.;
            c.rect(Box2(sw, 62., width, bar), 0., SIDE);
            let end = w - 108.;
            let split = sw + (width - 108.) * 0.46;
            let sound = if self.output_status.is_empty() {
                "Audio"
            } else {
                self.output_status
            };
            for (x, right, action, label, tint) in [
                (
                    sw,
                    split,
                    Action::LinkPanel,
                    health,
                    if warning { 0xffca89 } else { DIM },
                ),
                (split, end, Action::AudioPanel, sound, DIM),
                (end, w, Action::Quick, "Quick settings  ›", MINT),
            ] {
                let b = Box2(x, 62., right - x, bar);
                let over = self.hover == Some(action);
                if over {
                    c.rect(Box2(x + 2., 64., b.2 - 4., bar - 4.), 8., 0x203634);
                }
                if action != Action::LinkPanel {
                    c.rect(Box2(x, 70., 1., 16.), 0., LINE);
                }
                let left = if action == Action::LinkPanel {
                    for i in 0..3 {
                        let h = 5. + 3. * i as f32;
                        c.rect(
                            Box2(x + 14. + 4. * i as f32, 84. - h, 2.6, h),
                            1.,
                            if (warning || self.quality.is_none()) && i > 0 {
                                LINE
                            } else {
                                tint
                            },
                        );
                    }
                    32.
                } else if action == Action::AudioPanel {
                    let a = x + 10.;
                    let color = if over { MINT } else { tint };
                    c.line(
                        &[
                            (a, 76.),
                            (a + 3., 76.),
                            (a + 7., 73.),
                            (a + 7., 83.),
                            (a + 3., 80.),
                            (a, 80.),
                            (a, 76.),
                        ],
                        color,
                        1.4,
                    );
                    c.line(
                        &[(a + 10., 75.), (a + 11.4, 78.), (a + 10., 81.)],
                        color,
                        1.4,
                    );
                    28.
                } else {
                    9.
                };
                c.fit(
                    Box2(x + left, 78., b.2 - left - 5., 0.),
                    label,
                    11.,
                    if over { MINT } else { tint },
                    true,
                );
                view.targets.push((b, action));
            }
            c.rect(Box2(sw, 93., width, 1.), 0., LINE);
            let mut extra = bar
                + if self.details && w < 760. {
                    let os = d.and_then(|d| d.os_version.as_deref()).unwrap_or("—");
                    let pixels = self
                        .pixels
                        .map(|(w, h)| format!("  ·  {w} × {h}"))
                        .unwrap_or_default();
                    let codec = self.live_codec.unwrap_or("HEVC");
                    c.rect(Box2(0., 66. + bar, w, 37.), 0., SIDE);
                    c.center(
                        w * 0.5,
                        84. + bar,
                        &format!("{link}  ·  iOS {os}{pixels}  ·  {codec}"),
                        12.,
                        WHITE,
                        false,
                    );
                    37.
                } else {
                    0.
                };
            if !self.stats.is_empty() {
                c.rect(Box2(sw, 62. + extra, width, 26.), 0., SIDE);
                c.fit(
                    Box2(sw + 14., 75. + extra, width - 28., 0.),
                    &self.stats,
                    11.,
                    DIM,
                    false,
                );
                extra += 26.;
            }
            if let Some(file) = &self.exported
                && !self.locked
                && !self.paused
            {
                let r = Box2(sw + 10., 66. + extra, width - 20., 32.);
                c.rect(
                    r,
                    9.,
                    if self.hover == Some(Action::Export) {
                        0x265249
                    } else {
                        0x193c37
                    },
                );
                for x in [r.0 + 13., r.0 + 17.] {
                    for y in [-4., 0., 4.] {
                        c.circle(x, r.1 + 16. + y, 1.1, MINT, 0.);
                    }
                }
                let extension = file
                    .extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_uppercase();
                c.fit(
                    Box2(r.0 + 28., r.1 + 16., r.2 - 38., 0.),
                    &format!("{}   ·   {extension}", t("p5.drag")),
                    12.,
                    MINT,
                    true,
                );
                view.targets.push((r, Action::Export));
                extra += 40.;
            }
            // Both rows have the same anchor when More opens. Render the
            // phone in the space left over, including on Direct GPU displays.
            let rows = if self.expanded { 2. } else { 1. };
            let depth = if side { 68. } else { 59. };
            let bar = depth * rows;
            let area = if side {
                Box2(sw + 12., 74. + extra, width - bar - 32., h - 94. - extra)
            } else {
                Box2(sw + 12., 74. + extra, width - 24., h - 92. - extra - bar)
            };
            let screen = area.fit(self.aspect.max(0.15));
            let Box2(x, y, a, b) = screen;
            let radius = a.min(b) * 0.077;
            c.rect(Box2(x - 2., y - 2., a + 4., b + 4.), radius + 2., 0x424248);
            c.rect(Box2(x - 1., y - 1., a + 2., b + 2.), radius + 1., 0x030304);
            view.screen = Some(screen);
            let span = if side { h - 86. - extra } else { width - 10. };
            let step = (span / 6.).min(if side { 63. } else { 80. });
            let length = step * 6.;
            let (dx, dy) = if side {
                (w - bar - 8., cy + extra * 0.5 - length * 0.5)
            } else {
                (cx - length * 0.5, h - bar)
            };
            if side {
                c.rect(Box2(dx, dy - 4., bar, length + 8.), 17., 0x1b1b20);
                if self.expanded {
                    c.rect(Box2(dx + depth, dy + 10., 1., length - 20.), 0., LINE);
                }
            } else {
                c.rect(Box2(sw, dy, width, bar), 0., 0x17171b);
                c.rect(Box2(sw, dy, width, 1.), 0., LINE);
                if self.expanded {
                    c.rect(Box2(dx + 5., dy + depth, length - 10., 1.), 0., LINE);
                }
            }
            let actions = [
                (Action::Back, "back", "native.back"),
                (Action::Home, "home", "deviceBar.home"),
                (Action::Switcher, "switcher", "bar.apps"),
                (Action::Controls, "control-center", "bar.controls"),
                (Action::Alerts, "alerts", "bar.alerts"),
                (
                    Action::More,
                    "tools",
                    if self.expanded {
                        "bar.less"
                    } else {
                        "bar.more"
                    },
                ),
                (Action::Down, "vol-", "bar.down"),
                (Action::Up, "vol+", "bar.up"),
                (
                    Action::Lock,
                    "power",
                    if self.locked { "bar.wake" } else { "bar.sleep" },
                ),
                (Action::Keyboard, "keyboard", "keyboard.label"),
                (Action::Float, "float", "native.phoneOnly"),
                (
                    Action::Dock,
                    "dock",
                    if side { "bar.bottom" } else { "bar.side" },
                ),
            ];
            for (i, (a, icon, key)) in actions
                .into_iter()
                .take(if self.expanded { 12 } else { 6 })
                .enumerate()
            {
                let along = step * ((i % 6) as f32 + 0.5);
                let across = depth * ((i / 6) as f32 + 0.5);
                let (x, y, bw, bh) = if side {
                    (w - 8. - across, dy + along, depth, step)
                } else {
                    (dx + along, h - across, step, depth)
                };
                let r = Box2(x - bw / 2. + 1., y - bh / 2. + 2., bw - 2., bh - 4.);
                let active = matches!(a, Action::Keyboard) && self.keyboard
                    || a == Action::More && self.expanded;
                let enabled = self.can_activate(a);
                let over = enabled && self.hover == Some(a);
                if active || over {
                    c.rect(r, 10., if active { 0x1a3c36 } else { 0x2b2b33 });
                }
                let fg = if !enabled {
                    0x74747d
                } else if active || over {
                    MINT
                } else {
                    WHITE
                };
                let label = t(key);
                let size = (10.5 * (bw - 5.) / c.width(label, 10.5, true).max(1.)).min(10.5);
                c.icon(x, y - 8., icon, fg);
                c.center(
                    x,
                    y + 12.,
                    label,
                    size,
                    if enabled && !active && !over {
                        0xc8c8d0
                    } else {
                        fg
                    },
                    true,
                );
                if enabled {
                    view.targets.push((r, a));
                }
            }
            return view;
        }
        let max = width.min(540.) - 56.;
        if self.mode == Mode::Pair {
            let y = cy - 180.;
            c.circle(cx, y, 32., 0x163b39, 0.);
            c.icon(cx, y, "wifi", MINT);
            c.center(cx, y + 66., t("pair.heading"), 23., WHITE, true);
            c.wrap(Box2(cx, y + 108., max, 74.), t("pair.step1.text"), 14., DIM);
            c.center(cx, y + 196., t("pair.code"), 13., MINT, true);
            let pin = if self.pin.is_empty() {
                "------"
            } else {
                &self.pin
            };
            for (i, digit) in pin.chars().take(6).enumerate() {
                let x = cx + (i as f32 - 2.5) * 49.;
                c.rect(Box2(x - 21., y + 221., 42., 54.), 10., 0x24313c);
                c.center(x, y + 248., &digit.to_string(), 24., WHITE, true);
            }
            c.wrap(Box2(cx, y + 298., max, 44.), t("pair.typeCode"), 13., DIM);
            view.button(
                c,
                Box2(cx - 80., y + 356., 160., 42.),
                Action::Cancel,
                t("common.cancel"),
                "",
                false,
            );
        } else if self.mode == Mode::Idle && saved && unsupported.is_none() {
            let y = cy - 135.;
            c.discovery(cx, y, 0.1);
            c.center(
                cx,
                cy - 35.,
                model,
                25_f32.min(25. * max / c.width(model, 25., true).max(1.)),
                WHITE,
                true,
            );
            let saved_label = t("p7.paired");
            let swidth = c.width(saved_label, 13., true);
            c.icon(cx - swidth / 2. - 4., cy + 1., "wifi", MINT);
            c.text(
                cx - swidth / 2. + 13.,
                cy + 1.,
                saved_label,
                13.,
                MINT,
                true,
            );
            c.wrap(
                Box2(cx, cy + 41., max.min(338.), 69.),
                t("p10.wake"),
                14.,
                DIM,
            );
            view.button(
                c,
                Box2(cx - 110., cy + 123., 220., 48.),
                Action::View,
                t("p7.reconnect"),
                "start",
                true,
            );
        } else if self.mode == Mode::Idle && d.is_some() && setup.is_none() && unsupported.is_none()
        {
            // Leave a gap between View Screen and the footer, including at 365 × 595.
            let height = (h - if sw == 0. { 392. } else { 320. }).clamp(156., 314.);
            let y = cy - 78.;
            let pw = height * 0.463;
            c.phone(Box2(cx - pw / 2., y - height / 2., pw, height));
            let ty = y + height / 2. + 55.;
            let title_size = 26f32.min(26. * max / c.width(model, 26., true).max(1.));
            c.center(cx, ty, model, title_size, WHITE, true);
            let desc = if let Some(version) = d.and_then(|d| d.os_version.as_deref()) {
                format!("{link}    ·    iOS {version}")
            } else {
                link.to_owned()
            };
            c.center(cx, ty + 32., &desc, 14., DIM, false);
            if self.paired() {
                let label = t("p7.paired");
                c.center(
                    cx,
                    ty + 53.,
                    label,
                    13f32.min(13. * max / c.width(label, 13., true).max(1.)),
                    MINT,
                    true,
                );
            }
            view.button(
                c,
                Box2(cx - 106., ty + 72., 212., 49.),
                Action::View,
                t("stage.viewScreen"),
                "start",
                true,
            );
        } else {
            let busy = !self.idle();
            let (head, body, label, action) = if self.mode == Mode::Error {
                (
                    self.last_failure
                        .map_or(t("info.streamError"), |r| r.title()),
                    self.last_failure
                        .map_or(self.detail.as_str(), |r| r.advice()),
                    t("common.tryAgain"),
                    if saved && unsupported.is_none() {
                        Action::View
                    } else {
                        Action::Refresh
                    },
                )
            } else if busy {
                (
                    match self.mode {
                        Mode::Setup => t("setup.heading"),
                        Mode::List => t("p7.looking"),
                        _ => status,
                    },
                    if self.mode == Mode::List {
                        t("p7.scanHint")
                    } else if self.waiting_wifi {
                        t("p10.wait")
                    } else {
                        self.detail.as_str()
                    },
                    t("common.cancel"),
                    Action::Cancel,
                )
            } else if let Some(reason) = unsupported {
                (
                    t("device.unavailable"),
                    reason,
                    t("sidebar.refresh"),
                    Action::Refresh,
                )
            } else if let Some(step) = setup {
                let kind = match step {
                    SetupStep::Trust => "trust",
                    SetupStep::DeveloperMode => "developerMode",
                    SetupStep::DiskImage => "diskImage",
                };
                (
                    t(&format!("setup.{kind}.title")),
                    t(&format!("setup.{kind}.text")),
                    t(&format!("setup.{kind}.button")),
                    Action::View,
                )
            } else if self.wifi_unreadable {
                (
                    t("p10.unreadable"),
                    t("p10.recover"),
                    t("p7.refresh"),
                    Action::Refresh,
                )
            } else if self.no_usb {
                (
                    t("list.noUsbmuxd.title"),
                    t("list.noUsbmuxd.detail"),
                    t("sidebar.refresh"),
                    Action::Refresh,
                )
            } else {
                (
                    t("local.connect"),
                    t("list.emptyDetail"),
                    t("sidebar.refresh"),
                    Action::Refresh,
                )
            };
            if matches!(self.mode, Mode::List | Mode::Starting) {
                view.spinner = Some((cx, cy - 139.));
                c.discovery(cx, cy - 139., self.phase);
            } else {
                c.circle(cx, cy - 139., 40., 0x183438, 0.);
                c.icon(cx, cy - 139., if saved { "wifi" } else { "usb" }, MINT);
            }
            c.center(
                cx,
                cy - 49.,
                head,
                24f32.min(24. * max / c.width(head, 24., true).max(1.)),
                WHITE,
                true,
            );
            c.wrap(Box2(cx, cy - 6., max, 118.), body, 14., DIM);
            if self.mode != Mode::Closing {
                view.button(
                    c,
                    Box2(cx - 110., cy + 130., 220., 46.),
                    action,
                    label,
                    "",
                    true,
                );
            }
        }
        if sw == 0. && self.idle() {
            let many = self.devices.len() > 1;
            let primary_refresh = !many && view.targets.iter().any(|(_, a)| *a == Action::Refresh);
            let button_w = if many {
                149.
            } else if primary_refresh {
                220.
            } else {
                170.
            };
            view.button(
                c,
                Box2(
                    if primary_refresh {
                        cx - button_w / 2.
                    } else {
                        12.
                    },
                    h - 50.,
                    button_w,
                    38.,
                ),
                Action::Pair,
                new_pair,
                "wifi",
                false,
            );
            if many {
                view.button(
                    c,
                    Box2(w - 193., h - 50., 130., 38.),
                    Action::Next,
                    t("device.choose"),
                    "",
                    false,
                );
            }
            if primary_refresh {
                return view;
            }
            let rw = if many { 40. } else { 137. };
            view.button(
                c,
                Box2(w - 12. - rw, h - 50., rw, 38.),
                Action::Refresh,
                if many { "" } else { t("p7.refresh") },
                "refresh",
                false,
            );
        }
        view
    }
}

pub fn privacy_card(c: &mut Canvas, recording: bool) {
    let x = c.p.width() as f32 / c.s * 0.5;
    let y = c.p.height() as f32 / c.s * 0.5;
    c.circle(x, y - 38., 22., 0x193c37, 0.);
    c.icon(x, y - 38., "lock", MINT);
    c.center(x, y + 7., "Mirror hidden", 20., WHITE, true);
    c.center(
        x,
        y + 35.,
        "Return to DeviceSteer to see your iPhone.",
        13.,
        DIM,
        false,
    );
    if recording {
        c.center(x, y + 60., "Recording continues", 12., 0xff858c, true);
    }
}
