#[cfg(any(windows, test))]
mod damage;
mod passcode;
mod workspace;
use crate::{draw::*, layout::Box2};
use devicesteer_core::{DeviceInfo, SetupStep, Transport};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    PromptPasscode,
    Passcode(u8),
    CancelPasscode,
    Recover,
    DismissRecovery,
    ManagePairings,
    OnReturn,
    WifiSettings,
    WindowsDiscovery,
    Minimize,
    AudioOnly,
    Fullscreen,
    FitWindow,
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
    #[cfg(windows)]
    Sidebars,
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
    KeyTarget,
    Dock,
    Share,
    Study,
    ViewOnly,
    Customize,
}

// User choices only affect these five slots. The remaining tools are always
// reachable under More, even if an old or manually edited file is invalid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Toolbar([Action; 5]);
impl Default for Toolbar {
    fn default() -> Self {
        use Action::*;
        Self([Back, Home, Switcher, Controls, Alerts])
    }
}
impl Toolbar {
    // Persist stable names, independent of enum order and the selected language.
    pub const CHOICES: [(Action, &'static str); 14] = {
        use Action::*;
        [
            (Back, "back"),
            (Home, "home"),
            (Switcher, "apps"),
            (Controls, "controls"),
            (Alerts, "alerts"),
            (Down, "down"),
            (Up, "up"),
            (Lock, "lock"),
            (Keyboard, "keyboard"),
            (Float, "float"),
            (Dock, "dock"),
            (Share, "share"),
            (Study, "study"),
            (ViewOnly, "view"),
        ]
    };
    pub fn read(value: &Value) -> Self {
        let mut bar = Self::default();
        let Some(items) = value.as_array().filter(|items| items.len() == bar.0.len()) else {
            return bar;
        };
        for (i, item) in items.iter().enumerate() {
            let Some(&(action, _)) = Self::CHOICES.iter().find(|&&(_, name)| item == name) else {
                return Self::default();
            };
            if bar.0[..i].contains(&action) {
                return Self::default();
            }
            bar.0[i] = action;
        }
        bar
    }
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    pub fn write(self) -> [&'static str; 5] {
        self.0.map(|a| {
            Self::CHOICES
                .iter()
                .find(|&&(action, _)| action == a)
                .unwrap()
                .1
        })
    }
    pub fn favorites(&self) -> &[Action; 5] {
        &self.0
    }
    #[cfg(any(windows, test))]
    pub fn choose(&mut self, slot: usize, action: Action) {
        if slot >= self.0.len() || !Self::CHOICES.iter().any(|&(a, _)| a == action) {
            return;
        }
        if let Some(other) = self.0.iter().position(|&a| a == action) {
            self.0.swap(slot, other);
        } else {
            self.0[slot] = action;
        }
    }
    fn buttons(self) -> impl Iterator<Item = Action> {
        self.0
            .into_iter()
            .chain([Action::More])
            .chain(
                Self::CHOICES
                    .into_iter()
                    .map(|(a, _)| a)
                    .filter(move |a| !self.0.contains(a)),
            )
            .chain([Action::Customize])
    }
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
// The recovery prompt sits in the idle viewer. Keyboard focus starts on
// neither action so a stray Enter cannot start a mirror.
#[derive(Default)]
pub struct RecoveryOffer {
    pub focus: Option<Action>,
}
#[derive(Default)]
pub struct Ui {
    pub recovery_offer: Option<RecoveryOffer>,
    pub fullscreen: bool,
    pub audio_only: bool,
    pub recommendation: Option<&'static str>,
    pub can_apply: bool,
    pub battery: Option<devicesteer_core::PhoneBattery>,
    pub toolbar: Toolbar,
    pub pressed: Option<Action>,
    pub view_only: bool,
    pub study: bool,
    pub benchmark: String,
    pub benchmarking: bool,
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
    pub confirmed_lock: bool,
    pub passcode: crate::passcode::Stage,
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
    pub pin_until: Option<std::time::Instant>,
    pub windows_discovery: bool,
    pub return_to: Option<String>,
    pub reply_ms: Option<u16>,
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
    pressed: Option<Action>,
}
// This is an input destination, independent of the chosen theme accent.
fn windows_ink() -> u32 {
    if crate::draw::light() {
        0x056249
    } else {
        0x77edc1
    }
}
fn windows_fill(over: bool) -> u32 {
    match (crate::draw::light(), over) {
        (true, true) => 0xbcedda,
        (true, false) => 0xdaf6eb,
        (false, true) => 0x205040,
        (false, false) => 0x173b32,
    }
}
fn inset(Box2(x, y, w, h): Box2) -> Box2 {
    Box2(x + 1., y + 2., w - 2., h - 3.)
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
        let pressing = active && self.pressed == Some(a);
        let r = if pressing { inset(r) } else { r };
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
impl View {
    fn recovery_card(
        &mut self,
        c: &mut Canvas,
        Box2(x, y, width, height): Box2,
        phone: &str,
        link: &str,
        offer: &RecoveryOffer,
    ) {
        let w = (width - 40.).min(380.);
        let cx = x + width / 2.;
        let left = cx - w / 2.;
        let top = y + (height - 350.) / 2.;
        c.rect(Box2(left, top, w, 350.), 22., LINE);
        c.rect(Box2(left + 1., top + 1., w - 2., 348.), 21., SIDE);

        // Echo the phone artwork from the regular connection screen.
        let mid = top + 85.;
        c.circle(cx, mid, 61., 0x172f32, 0.);
        c.phone(Box2(cx - 23., mid - 50., 46., 100.));
        c.circle(cx + 23., mid + 34., 21., SIDE, 0.);
        c.circle(cx + 23., mid + 34., 18., MINT, 0.);
        c.icon(cx + 23., mid + 34., "refresh", 0x06221e);

        c.center(cx, top + 179., "Resume mirroring?", 23., WHITE, true);
        let suffix = format!("  ·  {link}");
        let suffix_w = c.width(&suffix, 14., false);
        let name_w = c.width(phone, 14., true).min(w - 44. - suffix_w);
        let start = cx - (name_w + suffix_w) / 2.;
        c.fit(Box2(start, top + 211., name_w, 0.), phone, 14., WHITE, true);
        c.text(start + name_w, top + 211., &suffix, 14., DIM, false);
        c.center(
            cx,
            top + 242.,
            "Your last session was interrupted.",
            13.,
            DIM,
            false,
        );
        c.center(
            cx,
            top + 262.,
            "Recording and clipboard sync stay off.",
            13.,
            DIM,
            false,
        );

        let secondary = (w - 54.) * 0.41;
        for (action, label, x, bw) in [
            (Action::DismissRecovery, "Dismiss", left + 22., secondary),
            (
                Action::Recover,
                "Reconnect",
                left + 32. + secondary,
                w - 54. - secondary,
            ),
        ] {
            let r = Box2(x, top + 285., bw, 43.);
            if offer.focus == Some(action) {
                c.rect(Box2(x - 4., r.1 - 4., bw + 8., r.3 + 8.), 15., MINT);
                c.rect(Box2(x - 2., r.1 - 2., bw + 4., r.3 + 4.), 13., SIDE);
            }
            self.button(c, r, action, label, "", action == Action::Recover);
        }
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
        if self.audio_only
            && matches!(
                action,
                Float
                    | Study
                    | Share
                    | KeyTarget
                    | Keyboard
                    | Home
                    | Back
                    | Switcher
                    | Controls
                    | Alerts
                    | Lock
                    | Shot
                    | ViewOnly
                    | Record(true)
            )
        {
            return false;
        }
        let access = self.live() && !self.paused && !self.locked;
        match action {
            PromptPasscode | Passcode(4 | 6) => {
                self.passcode_available() && self.passcode == crate::passcode::Stage::Idle
            }
            Passcode(_) => false,
            CancelPasscode => self.passcode != crate::passcode::Stage::Idle,
            AudioOnly => {
                self.live() && (self.audio_only || (access && !self.recording && !self.floating))
            }
            Recover | DismissRecovery => self.recovery_offer.is_some() && self.mode == Mode::Idle,
            View | OnReturn if self.recovery_offer.is_some() => false,
            ManagePairings | Pair => self.idle(),
            OnReturn => self.mode == Mode::Idle && self.can_wait(),
            WifiSettings | WindowsDiscovery => {
                self.mode == Mode::Pair
                    && self.pin.is_empty()
                    && self.pin_until.is_none()
                    && (action == WifiSettings || !self.windows_discovery)
            }
            Minimize => self.mode == Mode::Pair || self.fullscreen,
            #[cfg(windows)]
            Sidebars => self.live() && self.floating && !self.audio_only,
            Pin => self.mode != Mode::Pair && !self.fullscreen,
            Fullscreen | FitWindow => self.live() && !self.floating,
            Shot | Share | KeyTarget => access,
            Home | Back | Switcher | Controls | Alerts | Up | Down | Keyboard => {
                access && !self.view_only
            }
            Record(start) => self.live() && self.recording != start && (!start || access),
            Lock => self.live() && !self.paused && !self.view_only,
            Study | ViewOnly | Customize => self.live(),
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
    pub fn can_wait(&self) -> bool {
        self.private.is_none()
            && self.paired()
            && self.offline()
            && self.device().is_some_and(|d| {
                !d.udid.is_empty()
                    && d.setup.is_none()
                    && d.error.is_none()
                    && d.unsupported.is_none()
            })
    }
    pub fn waiting_for_return(&self) -> bool {
        self.can_wait()
            && self
                .device()
                .is_some_and(|d| self.return_to.as_ref() == Some(&d.udid))
    }
    pub fn code_remaining(&self, now: std::time::Instant) -> Option<u64> {
        let ms = self.pin_until?.saturating_duration_since(now).as_millis();
        Some(ms.div_ceil(1000) as u64)
    }
    fn retry_action(&self) -> Action {
        use devicesteer_core::ConnectionDiagnostic::*;
        let usable = self
            .device()
            .is_some_and(|d| d.setup.is_none() && d.unsupported.is_none() && d.error.is_none());
        match self.last_failure {
            Some(
                PairingUnavailable
                | PairingNoReply
                | PairingFailed
                | PairingApprovalTimeout
                | PairingCodeUnverified
                | PairingCodeInterrupted
                | PairingCodeExpired
                | PairingIncomplete
                | PairingWriteFailed,
            ) => Action::Pair,
            Some(
                PairingRejected | WifiInterrupted | WifiHandshakeTimeout | WifiReachTimeout
                | WifiUnreachable | WifiTunnelFailed | WifiTunnelTimeout | WifiDiscoveryFailed
                | ConnectionTimedOut | WifiUnanswered,
            ) if usable && (self.paired() || self.private.is_some()) => Action::View,
            Some(IdentityMismatch | PairingUnreadable | NoPairing) => Action::Refresh,
            _ if usable && self.offline() && self.paired() => Action::View,
            _ => Action::Refresh,
        }
    }
    // Each value has its own lifetime. A quiet display can still answer
    // queries even when there is no current video packet window.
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
        self.render_at(
            c,
            lang,
            (c.p.width() as f32 / c.s, c.p.height() as f32 / c.s),
        )
    }
    fn render_at(&self, c: &mut Canvas, lang: &Catalog, (w, h): (f32, f32)) -> View {
        let t = |key: &str| lang.t(key);
        let mut view = View {
            hover: self.hover,
            pressed: self.pressed,
            ..Default::default()
        };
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
        if self.live() && !self.audio_only && workspace::fits(w, self.aspect) {
            return self.workspace(c, lang, model, link, (w, h));
        }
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
                "Locked".into()
            } else if self.recording {
                t(if self.waiting_for_frame {
                    "bar.waiting"
                } else {
                    "bar.recording"
                })
                .into()
            } else if self.reversed {
                format!("{link}  ·  ↕")
            } else if tight {
                status.to_owned()
            } else {
                format!("{link}  ·  {status}")
            }
        } else if self.idle() {
            match self.backend {
                Playback::Auto => "Video · Auto",
                Playback::Cpu => "Video · CPU",
                Playback::Windows => "Video · Windows",
            }
            .to_owned()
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
        let hint = match self.hover {
            Some(Action::Share) => Some("Share files or clipboard"),
            Some(Action::Study) => Some(if self.study {
                "Leave Study mode"
            } else {
                "Study mode"
            }),
            Some(Action::Customize) => Some("Customize toolbar"),
            Some(Action::ViewOnly) => Some(if self.view_only {
                "Enable control"
            } else {
                "Pause input"
            }),
            Some(Action::FitWindow) => Some("Fit window"),
            Some(Action::Minimize) => Some("Minimize"),
            Some(Action::Fullscreen) => Some(if self.fullscreen {
                "Exit full screen"
            } else {
                "Full screen"
            }),
            Some(Action::KeyTarget) => Some("Keyboard routing"),
            Some(Action::Quick) => Some("Quick settings"),
            Some(Action::AudioPanel) => Some("Audio settings"),
            Some(Action::LinkPanel) => Some("Connection details"),
            Some(Action::More) => Some(if self.expanded {
                "Hide extra tools"
            } else {
                "Show extra tools"
            }),
            _ => hint.map(t),
        };
        let badge = hint.map(str::to_owned).unwrap_or(badge);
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
        let sizes = self.live() && !self.audio_only;
        let settings_width = if sizes && width < 524. {
            36.
        } else if width >= 420. {
            110.
        } else {
            88.
        };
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
        let left_edge = before_settings - 6. - slot * if sizes { 5. } else { 3. };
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
                Box2(start + text_width * 0.5, 15., text_width, 34.),
                &badge,
                11.,
                MINT,
            );
        } else if !badge.is_empty() {
            c.fit(
                Box2(start, 42., text_width, 0.),
                &badge,
                11.,
                if self.locked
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
                if branded {
                    (15. * (text_width - 2.) / c.width(title, 15., true)).clamp(11., 15.)
                } else {
                    15.
                },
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
            c.rect(
                if over && self.pressed == Some(Action::Tools) {
                    inset(b)
                } else {
                    b
                },
                11.,
                if over { 0x24433e } else { 0x29292f },
            );
            c.icon(b.0 + 18., 31., "settings", if over { MINT } else { WHITE });
            if settings_width > 36. {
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
            }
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
                (Action::FitWindow, "fit"),
                (Action::Fullscreen, "expand"),
                if self.fullscreen {
                    (Action::Minimize, "minimize")
                } else {
                    (Action::Pin, "pin")
                },
                (Action::Shot, "camera"),
                (
                    Action::Record(!self.recording),
                    if self.recording { "finish" } else { "record" },
                ),
            ]
            .into_iter()
            .skip(if sizes { 0 } else { 2 })
            .enumerate()
            {
                let r = Box2(left_edge + slot * i as f32, 12., slot - 1., 38.);
                let over = self.hover == Some(id);
                let pinned =
                    id == Action::Pin && self.pinned || id == Action::Fullscreen && self.fullscreen;
                let record = self.recording && matches!(id, Action::Record(_));
                let enabled = self.can_activate(id);
                if pinned || over && enabled || record {
                    c.rect(
                        if over && self.pressed == Some(id) {
                            inset(r)
                        } else {
                            r
                        },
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
            let warning = self.paused;
            let health = if warning { "Restoring" } else { link };
            let bar = 32.;
            c.rect(Box2(sw, 62., width, bar), 0., SIDE);
            let small = width < 440.;
            let end = w - if small { 59. } else { 108. };
            let keys = end - if small { 96. } else { 106. };
            let split = sw + (keys - sw) * if small { 0.54 } else { 0.5 };
            let (indicator, ink) = if self.view_only {
                ("View only", DIM)
            } else if self.passcode.active() {
                ("Passcode", MINT)
            } else {
                ("Windows", if self.keyboard { DIM } else { windows_ink() })
            };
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
                (split, keys, Action::AudioPanel, sound, DIM),
                (keys, end, Action::KeyTarget, indicator, ink),
                (
                    end,
                    w,
                    Action::Quick,
                    if small {
                        "Quick ›"
                    } else {
                        "Quick settings  ›"
                    },
                    MINT,
                ),
            ] {
                let b = Box2(x, 62., right - x, bar);
                let enabled = self.can_activate(action);
                let over = enabled && self.hover == Some(action);
                let local = action == Action::KeyTarget
                    && !self.passcode.active()
                    && !self.keyboard
                    && !self.view_only;
                if over || local {
                    let bg = Box2(x + 2., 64., b.2 - 4., bar - 4.);
                    c.rect(
                        if over && self.pressed == Some(action) {
                            inset(bg)
                        } else {
                            bg
                        },
                        8.,
                        if local { windows_fill(over) } else { 0x303037 },
                    );
                }
                if action != Action::LinkPanel {
                    c.rect(Box2(x, 70., 1., 16.), 0., LINE);
                }
                let left = if action == Action::LinkPanel && small {
                    7.
                } else if action == Action::LinkPanel {
                    for i in 0..3 {
                        let h = 5. + 3. * i as f32;
                        c.rect(
                            Box2(x + 14. + 4. * i as f32, 84. - h, 2.6, h),
                            1.,
                            if warning && i > 0 { LINE } else { tint },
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
                } else if action == Action::KeyTarget {
                    let offset = if small { 16. } else { 20. };
                    c.icon(
                        x + offset,
                        78.,
                        if self.view_only {
                            "view"
                        } else if self.passcode.active() {
                            "lock"
                        } else if self.keyboard {
                            "phone-keys"
                        } else {
                            "keyboard"
                        },
                        tint,
                    );
                    offset + 14.
                } else {
                    10.
                };
                let available = b.2 - left - 4.;
                let size = (11. * available / c.width(label, 11., true).max(1.)).clamp(9., 11.);
                c.fit(
                    Box2(x + left, 78., available, 0.),
                    label,
                    size,
                    if over && action != Action::KeyTarget {
                        MINT
                    } else {
                        tint
                    },
                    true,
                );
                if enabled {
                    view.targets.push((b, action));
                }
            }
            c.rect(Box2(sw, 93., width, 1.), 0., LINE);
            if self.audio_only {
                let cx = sw + width * 0.5;
                let cy = 94. + (h - 94.) * 0.5;
                c.circle(cx, cy - 76., 40., 0x203634, 0.);
                for (n, length) in [9., 24., 14., 41., 26., 16., 7.].into_iter().enumerate() {
                    c.rect(
                        Box2(
                            cx - 23. + 7. * n as f32,
                            cy - 76. - length * 0.5,
                            4.,
                            length,
                        ),
                        2.,
                        MINT,
                    );
                }
                c.center(cx, cy - 6., "Audio only", 23., WHITE, true);
                c.center(
                    cx,
                    cy + 24.,
                    "Video hidden · Connection active",
                    13.,
                    DIM,
                    false,
                );
                view.button(
                    c,
                    Box2(cx - 88., cy + 55., 176., 42.),
                    Action::AudioOnly,
                    "Show screen",
                    "pane",
                    true,
                );
                view.button(
                    c,
                    Box2(cx - 88., cy + 107., 176., 36.),
                    Action::AudioPanel,
                    "Audio settings",
                    "",
                    false,
                );
                if self.fullscreen {
                    view.button(
                        c,
                        Box2(cx - 88., 104., 176., 32.),
                        Action::Fullscreen,
                        "Exit full screen",
                        "",
                        false,
                    );
                }
                return view;
            }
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
            if self.locked && !self.paused {
                self.passcode_strip(c, &mut view, Box2(sw + 10., 66. + extra, width - 20., 68.));
                extra += 76.;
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
            // Keep all five favorites and More anchored as extra rows appear.
            // Reserve their space even when the phone is a Direct GPU surface.
            let rows = if self.expanded { 3. } else { 1. };
            let depth = if side {
                if width < 440. { 56. } else { 68. }
            } else if h < 660. {
                49.
            } else {
                59.
            };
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
                    c.rect(Box2(dx + depth * 2., dy + 10., 1., length - 20.), 0., LINE);
                }
            } else {
                c.rect(Box2(sw, dy, width, bar), 0., 0x17171b);
                c.rect(Box2(sw, dy, width, 1.), 0., LINE);
                if self.expanded {
                    c.rect(Box2(dx + 5., dy + depth * 2., length - 10., 1.), 0., LINE);
                }
            }
            // The main strip is six buttons. More adds two equal strips of
            // five. Every displaced favorite remains accessible exactly once.
            for (i, a) in self
                .toolbar
                .buttons()
                .take(if self.expanded { 16 } else { 6 })
                .enumerate()
            {
                let (icon, label) = match a {
                    Action::Back => ("back", t("native.back")),
                    Action::Home => ("home", t("deviceBar.home")),
                    Action::Switcher => ("switcher", t("bar.apps")),
                    Action::Controls => ("control-center", t("bar.controls")),
                    Action::Alerts => ("alerts", t("bar.alerts")),
                    Action::More => (
                        "tools",
                        t(if self.expanded {
                            "bar.less"
                        } else {
                            "bar.more"
                        }),
                    ),
                    Action::Down => ("vol-", t("bar.down")),
                    Action::Up => ("vol+", t("bar.up")),
                    Action::Lock => (
                        "power",
                        t(if self.locked { "bar.wake" } else { "bar.sleep" }),
                    ),
                    Action::Keyboard => ("keyboard", t("keyboard.label")),
                    Action::Float => ("float", t("native.phoneOnly")),
                    Action::Dock => ("dock", t(if side { "bar.bottom" } else { "bar.side" })),
                    Action::Study => ("study", "Study"),
                    Action::Share => ("share", "Share"),
                    Action::ViewOnly => ("view", "View only"),
                    Action::Customize => ("edit", "Customize"),
                    _ => continue,
                };
                let (row, index, len) = if i < 6 {
                    (0, i, 6)
                } else {
                    (1 + (i - 6) / 5, (i - 6) % 5, 5)
                };
                let span = length / len as f32;
                let along = span * (index as f32 + 0.5);
                let across = depth * (row as f32 + 0.5);
                let (x, y, bw, bh) = if side {
                    (w - 8. - across, dy + along, depth, span)
                } else {
                    (dx + along, h - across, span, depth)
                };
                let r = Box2(x - bw / 2. + 1., y - bh / 2. + 2., bw - 2., bh - 4.);
                let active = matches!(a, Action::Keyboard) && self.keyboard
                    || a == Action::More && self.expanded
                    || a == Action::Study && self.study
                    || a == Action::ViewOnly && self.view_only;
                let enabled = self.can_activate(a);
                let over = enabled && self.hover == Some(a);
                let pressed = over && self.pressed == Some(a);
                if active || over {
                    c.rect(
                        if pressed { inset(r) } else { r },
                        10.,
                        if active || pressed {
                            0x1a3c36
                        } else {
                            0x2b2b33
                        },
                    );
                }
                let y = if pressed { y + 1. } else { y };
                let fg = if !enabled {
                    0x74747d
                } else if active || over {
                    MINT
                } else {
                    WHITE
                };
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
            let y = cy - 196.;
            c.circle(cx, y, 29., 0x163b39, 0.);
            c.icon(cx, y, "wifi", MINT);
            if self.pin.is_empty() {
                c.center(cx, y + 56., "Pair over Wi-Fi", 23., WHITE, true);
                let status = if self.detail.is_empty() {
                    "Starting local discovery…"
                } else {
                    &self.detail
                };
                let bw = max.min(396.);
                c.center(cx, y + 88., status, 13., MINT, true);
                let connected = self.pin_until.is_some();
                let instruction = if connected {
                    "Follow the prompt on your iPhone. Enter your passcode on the phone only."
                } else {
                    "On your iPhone, open Settings → Privacy & Security → Developer Mode. Under Other Devices, tap DeviceSteer, then Pair."
                };
                c.wrap(Box2(cx, y + 112., max, 86.), instruction, 14., WHITE);
                let left = cx - bw / 2.;
                if !connected {
                    c.rect(Box2(left, y + 204., bw, 137.), 13., SIDE);
                    c.center(
                        cx,
                        y + 226.,
                        if self.windows_discovery {
                            "Still missing?"
                        } else {
                            "DeviceSteer missing?"
                        },
                        14.,
                        WHITE,
                        true,
                    );
                    if self.windows_discovery {
                        c.wrap(Box2(cx,y+244.,bw-24.,86.),"Reopen Developer Mode. Check that Windows Firewall allows DeviceSteer on your trusted private network. Guest networks may block discovery.",12.5,DIM);
                    } else {
                        c.wrap(Box2(cx,y+244.,bw-24.,44.),"Check that both devices use the same home Wi-Fi. Then try the Windows discovery service.",12.5,DIM);
                        view.button(
                            c,
                            Box2(left + 12., y + 290., bw - 24., 39.),
                            Action::WindowsDiscovery,
                            "Try Windows discovery",
                            "refresh",
                            true,
                        );
                    }
                } else {
                    c.wrap(Box2(cx,y+223.,bw-24.,80.),"Waiting for the iPhone to request a code. You can switch apps or minimize this window.",14.,DIM);
                }
                let row = if connected { 2. } else { 3. };
                let tile = (bw - (row - 1.) * 7.) / row;
                if !connected {
                    view.button(
                        c,
                        Box2(left, y + 359., tile, 42.),
                        Action::WifiSettings,
                        "Wi-Fi settings",
                        "",
                        false,
                    );
                }
                view.button(
                    c,
                    Box2(left + bw - 2. * tile - 7., y + 359., tile, 42.),
                    Action::Minimize,
                    "Minimize",
                    "",
                    false,
                );
                view.button(
                    c,
                    Box2(left + bw - tile, y + 359., tile, 42.),
                    Action::Cancel,
                    t("common.cancel"),
                    "",
                    false,
                );
            } else {
                let left = self.code_remaining(std::time::Instant::now());
                let expired = left == Some(0);
                c.center(
                    cx,
                    y + 69.,
                    if expired {
                        "Pairing time ended"
                    } else {
                        t("pair.code")
                    },
                    23.,
                    WHITE,
                    true,
                );
                c.wrap(
                    Box2(cx, y + 113., max, 70.),
                    if expired {
                        "Cancel and choose Pair over Wi-Fi to get a new code."
                    } else {
                        t("pair.typeCode")
                    },
                    14.,
                    DIM,
                );
                if let Some(seconds) = left {
                    let text = format!("{}:{:02} left to pair", seconds / 60, seconds % 60);
                    c.center(
                        cx,
                        y + 279.,
                        &text,
                        13.,
                        if seconds <= 30 { 0xffca89 } else { MINT },
                        true,
                    );
                }
                for (i, digit) in self
                    .pin
                    .chars()
                    .take(if expired { 0 } else { 6 })
                    .enumerate()
                {
                    let x = cx + (i as f32 - 2.5) * 49.;
                    c.rect(Box2(x - 21., y + 201., 42., 56.), 10., 0x203634);
                    c.center(x, y + 229., &digit.to_string(), 24., MINT, true);
                }
                c.wrap(
                    Box2(cx, y + 301., max, 46.),
                    "Keep this code private. If pairing stops on your iPhone, cancel and try again.",
                    13.,
                    DIM,
                );
                view.button(
                    c,
                    Box2(cx - 150., y + 363., 146., 42.),
                    Action::Minimize,
                    "Minimize",
                    "",
                    false,
                );
                view.button(
                    c,
                    Box2(cx + 4., y + 363., 146., 42.),
                    Action::Cancel,
                    t("common.cancel"),
                    "",
                    false,
                );
            }
        } else if self.mode == Mode::Idle
            && let Some(offer) = &self.recovery_offer
        {
            let footer = if sw == 0. { 62. } else { 0. };
            let stage = Box2(sw, 62., width, h - 62. - footer);
            view.recovery_card(
                c,
                stage,
                name,
                if saved { "Saved Wi-Fi" } else { link },
                offer,
            );
        } else if self.mode == Mode::Idle && saved && unsupported.is_none() {
            let y = cy - 135.;
            c.discovery(cx, y, 0.1);
            c.center(
                cx,
                cy - 35.,
                name,
                25_f32.min(25. * max / c.width(name, 25., true).max(1.)),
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
                if self.waiting_for_return() {
                    "Waiting for this iPhone. Keep DeviceSteer in front to reconnect automatically."
                } else {
                    t("p10.wake")
                },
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
            let available = self.can_wait();
            let manage = Box2(
                if available { cx + 3. } else { cx - 75. },
                cy + 176.,
                150.,
                32.,
            );
            view.targets.push((manage, Action::ManagePairings));
            c.center(
                manage.0 + 75.,
                cy + 192.,
                "Manage pairings  ›",
                12.5,
                if self.hover == Some(Action::ManagePairings) {
                    WHITE
                } else {
                    MINT
                },
                true,
            );
            if available {
                view.targets
                    .push((Box2(cx - 153., cy + 176., 150., 32.), Action::OnReturn));
                c.center(
                    cx - 78.,
                    cy + 192.,
                    if self.waiting_for_return() {
                        "Cancel auto-connect"
                    } else {
                        "Connect when nearby"
                    },
                    12.5,
                    if self.hover == Some(Action::OnReturn) {
                        WHITE
                    } else {
                        MINT
                    },
                    true,
                );
            }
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
                    match self.retry_action() {
                        Action::View => "Retry connection",
                        Action::Refresh => t("p7.refresh"),
                        _ => t("common.tryAgain"),
                    },
                    self.retry_action(),
                )
            } else if busy {
                (
                    match self.mode {
                        Mode::Setup => t("setup.heading"),
                        Mode::List if self.paired() => name,
                        Mode::List => t("p7.looking"),
                        Mode::Starting if self.waiting_wifi => "Waiting for iPhone",
                        _ => status,
                    },
                    if self.mode == Mode::List && self.paired() {
                        "Wi-Fi pairing saved. Checking whether your iPhone is nearby."
                    } else if self.mode == Mode::List {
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
                c.icon(
                    cx,
                    cy - 139.,
                    if saved
                        || action == Action::Pair
                        || (self.paired() && !usb)
                        || self.private.is_some()
                    {
                        "wifi"
                    } else {
                        "usb"
                    },
                    MINT,
                );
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

#[cfg(test)]
mod toolbar_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn toolbar_preferences_reject_reserved_unknown_or_repeated_actions() {
        for value in [
            Value::Null,
            json!([]),
            json!(["back", "home", "study", "share"]),
            json!(["back", "home", "study", "share", "view", "lock"]),
            json!(["back", "home", "study", "share", "more"]),
            json!(["back", "home", "study", "share", 17]),
            json!(["study", "home", "study", "share", "view"]),
        ] {
            assert_eq!(Toolbar::read(&value), Toolbar::default());
        }
        let mut bar = Toolbar::default();
        bar.choose(0, Action::More);
        bar.choose(100, Action::Share);
        assert_eq!(bar, Toolbar::default());
    }

    #[test]
    fn each_toolbar_edit_keeps_every_action_available_while_more_stays_put() {
        use Action::*;
        let mut bar = Toolbar::default();
        bar.choose(1, Back);
        assert_eq!(&bar.0[..2], &[Home, Back]);
        for slot in 0..5 {
            for (a, _) in Toolbar::CHOICES {
                bar.choose(slot, a);
                let buttons = bar.buttons().collect::<Vec<_>>();
                assert_eq!(buttons.len(), 16);
                assert_eq!(buttons[slot], a);
                assert_eq!(buttons[5], More);
                assert_eq!(buttons[15], Customize);
                for (i, action) in buttons.iter().enumerate() {
                    assert!(!buttons[..i].contains(action));
                }
                assert_eq!(Toolbar::read(&json!(bar.write())), bar);
            }
        }
    }

    #[test]
    fn recovery_choices_fit_the_smallest_window_and_do_not_cover_other_controls() {
        let mut u = Ui {
            recovery_offer: Some(RecoveryOffer {
                focus: Some(Action::DismissRecovery),
            }),
            ..Default::default()
        };
        u.devices.push(DeviceInfo {
            udid: "test".into(),
            transports: vec![Transport::Usb],
            name: Some("A very long and distinctive device name ".repeat(6)),
            product_type: None,
            model_name: None,
            device_class: None,
            os_version: None,
            build_version: None,
            setup: None,
            unsupported: None,
            error: None,
        });
        u.devices.push(u.devices[0].clone());
        let lang = Catalog::load("en");
        for (w, h, scale) in [
            (365, 595, 1.),
            (550, 895, 1.5),
            (760, 595, 1.),
            (1536, 960, 1.),
        ] {
            let mut c = Canvas::new(w, h, scale);
            let v = u.render(&mut c, &lang);
            assert!(v.targets.iter().all(|(_, a)| *a != Action::View));
            for id in [
                Action::Recover,
                Action::DismissRecovery,
                Action::Pair,
                Action::Refresh,
                Action::Next,
                Action::Tools,
            ] {
                let (r, _) = v.targets.iter().find(|(_, a)| *a == id).unwrap();
                assert_eq!(v.hit(r.0 + r.2 / 2., r.1 + r.3 / 2.), Some(id));
                if matches!(id, Action::Recover | Action::DismissRecovery) {
                    assert!(r.0 >= 0. && r.0 + r.2 <= w as f32 / scale);
                    assert!(r.1 >= 62. && r.1 + r.3 <= h as f32 / scale - 62.);
                    assert!(v.targets.iter().all(|(b, a)| *a == id
                        || b.0 + b.2 <= r.0
                        || b.0 >= r.0 + r.2
                        || b.1 + b.3 <= r.1
                        || b.1 >= r.1 + r.3));
                }
            }
        }
    }

    #[test]
    fn audio_only_hides_phone_and_keeps_visible_controls_for_restoring() {
        let mut u = Ui {
            mode: Mode::Live,
            audio_only: true,
            fullscreen: true,
            ..Default::default()
        };
        let lang = Catalog::load("en");
        for (w, h, scale) in [(365, 595, 1.), (550, 895, 1.5), (1536, 960, 1.)] {
            let mut c = Canvas::new(w, h, scale);
            let v = u.render(&mut c, &lang);
            assert!(v.screen.is_none());
            for id in [Action::AudioOnly, Action::AudioPanel, Action::Fullscreen] {
                let (r, _) = v.targets.iter().find(|(_, a)| *a == id).unwrap();
                assert_eq!(v.hit(r.0 + r.2 / 2., r.1 + r.3 / 2.), Some(id));
            }
        }
        assert!(
            !u.can_activate(Action::Shot)
                && !u.can_activate(Action::Record(true))
                && !u.can_activate(Action::Float)
        );
        u.locked = true;
        assert!(u.can_activate(Action::AudioOnly));
        u.audio_only = false;
        assert!(!u.can_activate(Action::AudioOnly));
    }

    #[test]
    fn keyboard_indicator_and_favorites_survive_small_windows_and_view_only() {
        use Action::*;
        let mut u = Ui {
            mode: Mode::Live,
            toolbar: Toolbar::read(&json!(["keyboard", "study", "share", "view", "dock"])),
            aspect: 1320. / 2868.,
            details: true,
            stats: "CPU 1%".into(),
            exported: Some("photo.png".into()),
            ..Default::default()
        };
        let lang = Catalog::load("en");
        for (w, h, scale) in [(365, 595, 1.), (550, 895, 1.5)] {
            for side in [false, true] {
                u.side = side;
                for view_only in [false, true] {
                    u.view_only = view_only;
                    u.expanded = false;
                    let mut c = Canvas::new(w, h, scale);
                    let closed = u.render(&mut c, &lang);
                    u.expanded = true;
                    let expanded = u.render(&mut c, &lang);
                    let hit = |view: &super::View, a| {
                        view.targets
                            .iter()
                            .find(|(_, id)| *id == a)
                            .map(|(r, _)| *r)
                    };
                    assert!(hit(&closed, Customize).is_none());
                    assert!(hit(&expanded, Customize).is_some());
                    for action in [Study, ViewOnly, KeyTarget, Share, More, Dock, Tools] {
                        let r = hit(&closed, action).unwrap();
                        assert_eq!(hit(&expanded, action), Some(r));
                    }
                    for action in [
                        Home, Back, Switcher, Controls, Alerts, Down, Up, Lock, Keyboard,
                    ] {
                        assert_eq!(hit(&expanded, action).is_none(), view_only);
                        assert_eq!(u.can_activate(action), !view_only);
                    }
                    for view in [closed, expanded] {
                        let screen = view.screen.unwrap();
                        assert!(screen.2 > 100. && screen.3 > 200.);
                        for &(b, a) in &view.targets {
                            assert!(
                                b.0 >= 0.
                                    && b.1 >= 0.
                                    && b.0 + b.2 <= w as f32 / scale
                                    && b.1 + b.3 <= h as f32 / scale
                            );
                            assert!(
                                b.0 + b.2 <= screen.0
                                    || b.0 >= screen.0 + screen.2
                                    || b.1 + b.3 <= screen.1
                                    || b.1 >= screen.1 + screen.3
                            );
                            assert_eq!(view.hit(b.0 + b.2 * 0.5, b.1 + b.3 * 0.5), Some(a));
                        }
                    }
                }
            }
        }
        u.paused = true;
        assert!(!u.can_activate(KeyTarget) && !u.can_activate(Share));
        u.paused = false;
        u.locked = true;
        assert!(!u.can_activate(KeyTarget) && !u.can_activate(Share));
    }

    #[test]
    fn pressing_a_favorite_changes_pixels_but_never_moves_hit_targets() {
        let mut u = Ui {
            mode: Mode::Live,
            hover: Some(Action::Home),
            aspect: 0.46,
            ..Default::default()
        };
        let mut c = Canvas::new(365, 595, 1.);
        let lang = Catalog::load("en");
        let before = u.render(&mut c, &lang);
        let pixels = c.p.clone();
        c.clear();
        u.pressed = u.hover;
        let after = u.render(&mut c, &lang);
        assert_eq!(before.targets, after.targets);
        assert_eq!(before.screen, after.screen);
        assert!(pixels.data() != c.p.data());
    }
}
