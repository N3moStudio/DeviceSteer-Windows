//! Searching never applies a setting. Rows jump to the relevant page and
//! put the focus underline on a control when that control is available.
use super::{
    Choice::{self, *},
    Page, *,
};
use Page::{Audio, Connection, Everyday, General, Performance, Quick, Sound};
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Section {
    Gestures = 1,
    Controls,
    Graphics,
    Clipboard,
    Link,
}
pub const ROWS: usize = 6;
pub struct Entry(pub &'static str, &'static str, pub Page, pub Choice);

const ENTRIES: &[Entry] = &[
    Entry(
        "Startup · Open last iPhone",
        "automatically auto connect launch reconnect paired phone",
        Everyday,
        Launch,
    ),
    Entry(
        "Study mode",
        "mini floating pin always on top multitask low ram",
        Everyday,
        Study,
    ),
    Entry(
        "View only",
        "lock input disable control mouse keyboard typing",
        Everyday,
        ViewOnly,
    ),
    Entry(
        "Toolbar layout",
        "customize move reorder buttons actions bottom side",
        Everyday,
        Customize,
    ),
    Entry(
        "Quick share",
        "clipboard transfer files copy photos text paste drag drop",
        Everyday,
        Share,
    ),
    Entry(
        "Power profiles",
        "automatic performance battery ac charger background multitasking",
        Everyday,
        Profiles,
    ),
    Entry(
        "Magnetic window edges",
        "magnetic snapping corner drag position",
        Everyday,
        Snap,
    ),
    Entry(
        "Prefer USB when plugged in",
        "switch cable smart wired automatic wifi",
        Everyday,
        Cable,
    ),
    Entry(
        "First steps",
        "tour walkthrough welcome help guide tutorial",
        Page::Guide(0),
        Tab(Page::Guide(1)),
    ),
    Entry(
        "Accent colors",
        "theme mint sky lilac rose gold",
        Page::Workspace,
        Accent(0),
    ),
    Entry(
        "OLED black",
        "dark appearance theme",
        Page::Workspace,
        Appearance(Theme::Black),
    ),
    Entry(
        "Mini corners",
        "round square shape phone only",
        Page::Workspace,
        Corners(1),
    ),
    Entry(
        "Custom mouse & keys",
        "side buttons mouse4 mouse5 ctrl shift keyboard bindings shortcuts",
        Page::Workspace,
        Bindings,
    ),
    Entry(
        "Full screen",
        "fullscreen maximize restore double click",
        Page::Workspace,
        Fullscreen,
    ),
    Entry(
        "Save connection history",
        "privacy event log timestamps tracking diagnostics",
        Page::Workspace,
        SaveHistory,
    ),
    Entry(
        "Connection history",
        "session reconnect recent errors log",
        Page::Workspace,
        History,
    ),
    Entry(
        "Export diagnostics",
        "report troubleshooting download",
        Page::Workspace,
        ExportReport,
    ),
    Entry(
        "Audio only",
        "hide video show screen music",
        Audio,
        AudioOnly,
    ),
    Entry(
        "Automatic preview size",
        "auto adaptive resolution fit cpu",
        Performance,
        AdaptiveSize,
    ),
    Entry("Always on top", "pin unpin floating", Quick, Pin),
    Entry(
        "Privacy mode",
        "hide blur cover app switching alt tab",
        Quick,
        Privacy,
    ),
    Entry(
        "Appearance",
        "theme dark light windows system",
        Quick,
        Appearance(Theme::System),
    ),
    Entry(
        "Play audio on laptop or iPhone",
        "sound output bluetooth both speakers route",
        Audio,
        Route(Output::Laptop),
    ),
    Entry(
        "Bluetooth receiver",
        "choose iphone pair device audio",
        Audio,
        ChoosePhone,
    ),
    Entry(
        "Check audio",
        "diagnostics troubleshoot speaker test echo sound bluetooth",
        Audio,
        CheckAudio,
    ),
    Entry(
        "Windows volume mixer",
        "speaker output mute audio",
        Audio,
        Mixer,
    ),
    Entry(
        "Windows Bluetooth settings",
        "iphone pair audio receiver",
        Audio,
        BluetoothSettings,
    ),
    Entry("Test speakers", "tone sound audio", Audio, SpeakerTest),
    Entry(
        "Preview size",
        "fit resolution 720 960 1440 full quality",
        Performance,
        Fit,
    ),
    Entry(
        "Frame rate",
        "video auto fps limit 15 24 30 60 max cap",
        Performance,
        Rate(None),
    ),
    Entry(
        "Performance presets",
        "smooth balanced battery saver fast",
        Performance,
        Apply(Preset::Balanced),
    ),
    Entry(
        "Run 30 second benchmark",
        "speed cpu ram memory fps delay test performance",
        Performance,
        Benchmark,
    ),
    Entry(
        "Viewer statistics",
        "show stats fps cpu ram memory performance",
        Performance,
        Stats,
    ),
    Entry(
        "Automatic GPU tuning",
        "hardware graphics decoder scaling",
        General,
        Tune,
    ),
    Entry("Low battery limit", "save power", General, BatteryCap),
    Entry(
        "Minimize to system tray",
        "hide background taskbar restore",
        General,
        Tray,
    ),
    Entry(
        "Stop viewing when minimized",
        "end session minimize background",
        General,
        StopMinimized,
    ),
    Entry(
        "Phone only or full viewer",
        "mini floating border window restore",
        General,
        PhoneOnly(true),
    ),
    Entry("Keyboard shortcuts", "hotkeys reassign keys", General, Keys),
    Entry(
        "Open screenshots",
        "folder pictures png saved",
        General,
        Folder(false),
    ),
    Entry(
        "Open recordings",
        "folder video mp4 saved",
        General,
        Folder(true),
    ),
    Entry("Record on connection", "auto video capture", Sound, Auto),
    Entry(
        "Recording audio",
        "include sound mp4 soundtrack",
        Sound,
        Soundtrack,
    ),
    Entry(
        "Save screenshot",
        "capture picture photo png",
        Sound,
        Screenshot,
    ),
    Entry(
        "Pair over Wi-Fi",
        "wifi wireless new phone pair again developer mode",
        Page::Pairings,
        NewWifi,
    ),
    Entry(
        "Forget this phone",
        "delete remove unpair wifi wi-fi pairing saved device",
        Page::Pairings,
        ForgetPhone,
    ),
    Entry(
        "Reset all Wi-Fi pairings",
        "forget remove delete clear wifi unpair devices",
        Page::Pairings,
        ResetWifi,
    ),
    Entry(
        "Prefer Wi-Fi",
        "wifi wireless discovery pairing network",
        Connection,
        Wifi,
    ),
    Entry(
        "Switch on disconnect",
        "failover recovery reconnect usb wifi wake",
        Connection,
        Failover,
    ),
    Entry(
        "Connection quality",
        "packet loss jitter lag latency local delay fps",
        Connection,
        Tab(Connection),
    ),
    Entry("Connect by address", "private ip vpn", Connection, Address),
    Entry(
        "Personal Hotspot",
        "cellular mobile data gateway",
        Page::Hotspot,
        HotspotAddress,
    ),
    Entry(
        "Update checks",
        "startup automatic installer release download",
        Page::Updates,
        AutoUpdates,
    ),
    Entry(
        "All tools · Scrolling and gestures",
        "mouse swipe speed reverse wheel trackpad pinch zoom",
        Quick,
        Submenu(Section::Gestures),
    ),
    Entry(
        "All tools · Phone controls",
        "siri spotlight software keyboard",
        Quick,
        Submenu(Section::Controls),
    ),
    Entry(
        "All tools · Dim iPhone screen",
        "brightness display physical",
        Quick,
        Submenu(Section::Controls),
    ),
    Entry(
        "All tools · Performance",
        "direct gpu display scaling decoder hevc hardware cpu",
        Quick,
        Submenu(Section::Graphics),
    ),
    Entry(
        "All tools · Clipboard",
        "sync copy paste files sharing photos text",
        Quick,
        Submenu(Section::Clipboard),
    ),
    Entry(
        "All tools · Phone Link",
        "notifications file transfer share",
        Quick,
        Submenu(Section::Link),
    ),
];
#[derive(Default)]
pub struct Finder {
    pub query: String,
    pub offset: usize,
}
impl Finder {
    pub fn matches(&self) -> Vec<usize> {
        let q = self.query.to_ascii_lowercase().replace(['-', '‑'], "");
        ENTRIES
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                let label = e.0.to_ascii_lowercase().replace('-', "");
                q.split_whitespace()
                    .all(|s| label.contains(s) || e.1.contains(s))
                    .then_some(i)
            })
            .collect()
    }
    #[cfg(any(windows, test))]
    pub fn type_char(&mut self, ch: char) -> bool {
        match ch {
            '\u{8}' => {
                self.query.pop();
            }
            c if (c.is_ascii_graphic() || c == ' ') && self.query.len() < 48 => self.query.push(c),
            _ => return false,
        }
        self.offset = 0;
        true
    }
    pub fn entry(i: usize) -> Option<&'static Entry> {
        ENTRIES.get(i)
    }
}
impl Entry {
    pub fn section(&self) -> &'static str {
        if matches!(self.3, Submenu(_)) {
            return "Open menu";
        }
        match self.2 {
            Page::Workspace => "Workspace",
            Quick => "Quick",
            Everyday => "Customize",
            Audio => "Audio",
            Sound => "Recording",
            General => "General",
            Performance => "Performance",
            Connection => "Connection",
            Page::Pairings => "Wi-Fi pairings",
            Page::Hotspot => "Hotspot",
            Page::Updates => "Updates",
            Page::Guide(_) => "Guide",
            Page::Search => "Search",
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terms_are_case_insensitive_and_scoped_to_the_same_result() {
        let mut f = Finder {
            offset: 6,
            ..Default::default()
        };
        for ch in "AUTO uSb".chars() {
            assert!(f.type_char(ch));
        }
        assert_eq!(f.offset, 0);
        let actions = |f: &Finder| {
            f.matches()
                .iter()
                .map(|i| ENTRIES[*i].3)
                .collect::<Vec<_>>()
        };
        assert_eq!(actions(&f), vec![Cable]);
        f.query = "wi-fi".into();
        assert!(actions(&f).contains(&Wifi));
        f.query = "ram".into();
        assert!(actions(&f).contains(&Benchmark));
        f.query = "clipboard sync".into();
        assert!(actions(&f).contains(&Submenu(Section::Clipboard)));
        assert!(f.type_char('\u{8}'));
        assert_eq!(f.query, "clipboard syn");
        for _ in 0..100 {
            f.type_char('a');
        }
        assert_eq!(f.query.len(), 48);
        assert!(f.matches().is_empty());
        assert!(Finder::entry(usize::MAX).is_none());
    }
}
