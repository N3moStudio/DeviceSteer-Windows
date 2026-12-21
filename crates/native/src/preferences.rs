//! Only local preferences. Profiles use a digest of the phone identifier. No screenshots or clipboard data.
use crate::{controls::WheelOptions, shortcuts::Shortcuts, ui::Playback};
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub struct Preferences {
    pub adaptive_size: bool,
    pub bindings: crate::shortcuts::Bindings,
    pub corners: u8,
    pub accent: u8,
    pub launch: bool,
    pub cable: bool,
    pub profiles: bool,
    pub snap: bool,
    pub tour_seen: bool,
    pub toolbar: crate::ui::Toolbar,
    pub privacy: bool,
    pub theme: Theme,
    pub wifi: bool,
    pub failover: bool,
    pub fit: bool,
    pub smooth: bool,
    pub battery_cap: bool,
    pub tray: bool,
    pub shortcuts: Shortcuts,
    pub auto: bool,
    pub stop_minimized: bool,
    pub audio: bool,
    pub laptop: bool,
    pub record_audio: bool,
    pub tune_gpu: bool,
    pub processor: bool,
    pub direct: bool,
    pub stats: bool,
    pub save_history: bool,
    pub edge: usize,
    pub adaptive: bool,
    pub updates: bool,
    pub fps: u32,
    pub wheel: WheelOptions,
    pub backend: Playback,
    pub side: bool,
    pub hidden: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    System,
    Light,
    Dark,
    Black,
}
impl Theme {
    pub fn light(self, system: bool) -> bool {
        match self {
            Self::System => system,
            Self::Dark | Self::Black => false,
            Self::Light => true,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Black => "black",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Laptop,
    Phone,
    Copy,
}
impl Output {
    fn name(self) -> &'static str {
        match self {
            Self::Laptop => "laptop",
            Self::Phone => "phone",
            Self::Copy => "copy",
        }
    }
}
impl Preferences {
    pub fn output(&self) -> Output {
        if self.audio {
            Output::Copy
        } else if self.laptop {
            Output::Laptop
        } else {
            Output::Phone
        }
    }
    #[cfg(any(windows, test))]
    pub fn set_output(&mut self, mode: Output) {
        self.audio = mode == Output::Copy;
        self.laptop = mode == Output::Laptop;
    }
    pub fn read(v: &Value) -> Self {
        let flag = |k: &str| v[k].as_bool().unwrap_or(false);
        Self {
            adaptive_size: flag("adaptive_size"),
            bindings: crate::shortcuts::Bindings::read(&v["bindings"]),
            corners: v["corners"].as_u64().filter(|i| *i <= 2).unwrap_or(1) as u8,
            accent: v["accent"].as_u64().filter(|i| *i <= 4).unwrap_or(0) as u8,
            launch: flag("launch_saved_phone"),
            cable: flag("prefer_cable"),
            profiles: flag("power_profiles"),
            snap: flag("snap_edges"),
            tour_seen: flag("tour_seen"),
            toolbar: crate::ui::Toolbar::read(&v["toolbar"]),
            privacy: flag("privacy"),
            theme: match v["theme"].as_str() {
                Some("light") => Theme::Light,
                Some("dark") => Theme::Dark,
                Some("black") => Theme::Black,
                _ => Theme::System,
            },
            wifi: v["wifi"].as_bool().unwrap_or(true),
            failover: v["failover"].as_bool().unwrap_or(true),
            fit: flag("fit_window"),
            smooth: flag("smooth"),
            battery_cap: v["battery_cap"].as_bool().unwrap_or(true),
            tray: flag("tray"),
            shortcuts: Shortcuts::read(&v["shortcuts"]),
            auto: flag("auto_record"),
            stop_minimized: flag("stop_minimized"),
            // Old mirror_audio enabled a second copy. Never silently revive
            // duplication when updating to the new media routing controls.
            audio: v["speaker_mode"] == "copy",
            laptop: !matches!(v["speaker_mode"].as_str(), Some("phone" | "copy")),
            record_audio: flag("record_audio"),
            tune_gpu: v["tune_gpu"].as_bool().unwrap_or(true),
            processor: flag("processor"),
            direct: flag("direct_gpu"),
            // Preview 23 keeps diagnostics out of the viewer until explicitly requested.
            stats: flag("show_viewer_stats"),
            save_history: flag("save_connection_history"),
            side: flag("side"),
            hidden: v["hidden"].as_bool().unwrap_or(true),
            edge: match v["edge"].as_u64() {
                // Earlier builds persisted 960 even when the user never chose a size.
                Some(960) if v["sizeChosen"] != true => 0,
                Some(n @ (0 | 720 | 960 | 1440)) => n as usize,
                _ => 0,
            },
            adaptive: v["adaptive"].as_bool().unwrap_or(true)
                && !matches!(v["fps"].as_u64(), Some(15 | 24 | 30 | 60)),
            updates: flag("check_updates"),
            fps: match v["fps"].as_u64() {
                Some(n @ (15 | 24 | 30 | 60)) => n as u32,
                _ => 0,
            },
            wheel: WheelOptions {
                speed: v["speed"]
                    .as_u64()
                    .filter(|v| (1..=5).contains(v))
                    .unwrap_or(3) as u8,
                reversed: flag("reverse"),
                back: flag("back"),
                switcher: flag("switcher"),
            },
            backend: match v["decoder"].as_str() {
                Some("cpu") => Playback::Cpu,
                Some("windows") => Playback::Windows,
                _ => Playback::Auto,
            },
        }
    }
    pub fn write(&self, window: Value) -> Value {
        json!({"window":window,"adaptive_size":self.adaptive_size,"bindings":self.bindings.write(),
            "accent":self.accent,"corners":self.corners,"toolbar":self.toolbar.write(),"tour_seen":self.tour_seen,
            "launch_saved_phone":self.launch,"prefer_cable":self.cable,"power_profiles":self.profiles,"snap_edges":self.snap,"privacy":self.privacy,"theme":self.theme.name(), "stop_minimized":self.stop_minimized, "wifi":self.wifi, "auto_record":self.auto, "speaker_mode":self.output().name(),
            "fit_window":self.fit,"smooth":self.smooth,"battery_cap":self.battery_cap,"failover":self.failover,
            "tray":self.tray,"shortcuts":self.shortcuts.write(),"record_audio":self.record_audio,"tune_gpu":self.tune_gpu,
            "save_connection_history":self.save_history,
            "processor":self.processor,"direct_gpu":self.direct,"show_viewer_stats":self.stats,"side":self.side,"hidden":self.hidden,
            "adaptive":self.adaptive,"check_updates":self.updates,"sizeChosen":true,"edge":self.edge,"fps":self.fps,"speed":self.wheel.speed,"reverse":self.wheel.reversed,
            "back":self.wheel.back,"switcher":self.wheel.switcher,
            "decoder":match self.backend{Playback::Auto=>"auto", Playback::Cpu=>"cpu",Playback::Windows=>"windows"}})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upgrading_starts_with_a_clean_viewer_until_stats_are_chosen_again() {
        let mut p = Preferences::read(&json!({"stats":true}));
        assert!(!p.stats);
        p.stats = true;
        let restored = Preferences::read(&p.write(Value::Null));
        assert!(restored.stats && !restored.save_history);
    }

    #[test]
    fn connection_history_requires_its_own_explicit_opt_in() {
        for old in [
            Value::Null,
            json!({"stats":true, "show_viewer_stats":true, "history":true}),
            json!({"save_connection_history":"yes"}),
        ] {
            let mut p = Preferences::read(&old);
            assert!(!p.save_history);
            for enabled in [true, false] {
                p.save_history = enabled;
                let mut profiles = Profiles::default();
                let active = profiles.select(Some("A"), p);
                assert_eq!(profiles.select(Some("B"), active).save_history, enabled);
                assert_eq!(
                    Preferences::read(&p.write(Value::Null)).save_history,
                    enabled
                );
            }
        }
    }

    #[test]
    fn privacy_is_opt_in_and_theme_follows_windows_unless_overridden() {
        let mut p = Preferences::read(&Value::Null);
        assert!(!p.privacy && p.theme.light(true) && !p.theme.light(false));
        p.theme = Theme::Light;
        p.privacy = true;
        let restored = Preferences::read(&p.write(Value::Null));
        assert!(restored.privacy && restored.theme.light(false));
        assert!(!Theme::Dark.light(true));
    }
    #[test]
    fn workspace_choices_roundtrip_and_manual_presets_leave_auto_size() {
        let old = Preferences::read(&json!({"corners":123,"accent":999}));
        assert_eq!((old.corners, old.accent, old.adaptive_size), (1, 0, false));
        let mut p = Preferences::read(
            &json!({"theme":"black","corners":2,"accent":4,"adaptive_size":true}),
        );
        p = Preferences::read(&p.write(Value::Null));
        assert_eq!(
            (p.theme, p.corners, p.accent, p.adaptive_size),
            (Theme::Black, 2, 4, true)
        );
        assert!(Preset::ALL.into_iter().all(|s| !s.selected(&p)));
        Preset::Quality.apply(&mut p);
        assert!(!p.adaptive_size && Preset::Quality.selected(&p));
    }
    #[test]
    fn direct_display_is_separate_from_older_scaling_preference() {
        let mut p = Preferences::read(&json!({"processor":true}));
        assert!(!p.direct && p.processor);
        p.direct = true;
        assert!(Preferences::read(&p.write(Value::Null)).direct);
    }
    #[test]
    fn soundtracks_are_independent_of_speakers_and_tuning_is_reversible() {
        let mut p = Preferences::read(&json!({"speaker_mode":"copy","auto_record":true}));
        assert!(p.tune_gpu && p.audio && !p.record_audio);
        p.record_audio = true;
        p.audio = false;
        p.tune_gpu = false;
        let p = Preferences::read(&p.write(Value::Null));
        assert!(p.record_audio && !p.audio && !p.tune_gpu);
    }
    #[test]
    fn migration_and_mode_changes_never_silently_start_duplication() {
        for old in [
            json!({"mirror_audio":true}),
            json!({"speaker_mode":"broken"}),
            Value::Null,
        ] {
            let mut p = Preferences::read(&old);
            assert_eq!(p.output(), Output::Laptop);
            for mode in [Output::Copy, Output::Phone, Output::Laptop] {
                p.set_output(mode);
                assert!(!p.laptop || !p.audio);
                assert_eq!(Preferences::read(&p.write(Value::Null)).output(), mode);
                assert!(!p.record_audio);
            }
        }
    }
    #[test]
    fn duplicate_audio_requires_a_new_opt_in() {
        let mut p = Preferences::read(&json!({"audio":true}));
        assert!(!p.audio);
        p.audio = true;
        assert!(Preferences::read(&p.write(Value::Null)).audio);
    }
    #[test]
    fn full_size_is_default_and_explicit_limits_survive() {
        assert_eq!(Preferences::read(&Value::Null).edge, 0);
        assert_eq!(Preferences::read(&json!({"edge":960})).edge, 0);
        for edge in [0, 720, 960, 1440] {
            let mut p = Preferences::read(&Value::Null);
            p.edge = edge;
            assert_eq!(Preferences::read(&p.write(Value::Null)).edge, edge);
        }
        assert_eq!(Preferences::read(&json!({"edge":720,"fps":24})).edge, 720);
    }
    #[test]
    fn adaptive_respects_manual_limits_and_updates_require_opt_in() {
        let mut p = Preferences::read(&Value::Null);
        assert!(p.adaptive && !p.updates);
        p.updates = true;
        p.adaptive = false;
        let p = Preferences::read(&p.write(Value::Null));
        assert!(p.updates && !p.adaptive);
        assert!(!Preferences::read(&json!({"fps":24,"adaptive":true})).adaptive);
        assert!(!Preferences::read(&json!({"fps":60})).adaptive);
    }
    #[test]
    fn invalid_preferences_are_safe() {
        let p = Preferences::read(
            &json!({"edge":9999999,"fps":-1,"speed":43,"audio":1,"auto_record":"true","decoder":"other"}),
        );
        assert!(
            !p.stop_minimized
                && !p.auto
                && !p.audio
                && !p.stats
                && !p.processor
                && p.wifi
                && p.hidden
        );
        assert_eq!(
            (p.edge, p.fps, p.wheel.speed, p.backend),
            (0, 0, 3, Playback::Auto)
        );
    }
    #[test]
    fn restore_options_but_never_clipboard_or_live_sessions() {
        let p = Preferences::read(
            &json!({"stop_minimized":true,"edge":0,"fps":30,"back":true,"reverse":true,"sync":true,"auto_record":true,"side":true}),
        );
        let v = p.write(json!({"x":42}));
        assert!(v.get("sync").is_none());
        let q = Preferences::read(&v);
        assert!(q.stop_minimized && q.auto && q.side && q.wheel.back && q.wheel.reversed);
        assert_eq!((q.edge, q.fps), (0, 30));
        assert_eq!(v["window"]["x"], 42);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Preset {
    Saver,
    Balanced,
    Smooth,
    Quality,
}
impl Preset {
    pub const ALL: [Self; 4] = [Self::Saver, Self::Balanced, Self::Smooth, Self::Quality];
    pub fn label(self) -> &'static str {
        match self {
            Self::Saver => "Battery saver",
            Self::Balanced => "Balanced",
            Self::Smooth => "Smooth",
            Self::Quality => "Max quality",
        }
    }
    fn settings(self) -> (usize, u32, bool, bool) {
        match self {
            Self::Saver => (720, 24, false, false),
            Self::Balanced => (0, 0, true, false),
            Self::Smooth => (0, 0, true, true),
            Self::Quality => (0, 0, false, false),
        }
    }
    pub fn selected(self, p: &Preferences) -> bool {
        !p.adaptive_size
            && !p.fit
            && self.settings() == (p.edge, p.fps, p.adaptive, p.adaptive && p.smooth)
    }
    pub fn apply(self, p: &mut Preferences) {
        p.adaptive_size = false;
        p.fit = false;
        (p.edge, p.fps, p.adaptive, p.smooth) = self.settings();
    }
}

impl Preferences {
    /// Select a bounded size at least as large as the visible phone. Bucket
    /// changes avoid rebuilding GPU resources for every pixel of a resize.
    pub fn preview_edge(&self, long_side: usize) -> usize {
        if !self.fit {
            return self.edge;
        }
        match long_side {
            0 => 0,
            1..=720 => 720,
            721..=960 => 960,
            961..=1440 => 1440,
            _ => 0,
        }
    }
}

// Keep profiles separate from the copyable preferences used by the worker.
// Store only display, control, output and connection choices. Global preferences
// (recording and clipboard), updates, window layout and shortcuts never
// change silently as discovery changes the selected iPhone.
const PHONE_KEYS: &[&str] = &[
    "adaptive_size",
    "wifi",
    "speaker_mode",
    "failover",
    "edge",
    "sizeChosen",
    "fit_window",
    "fps",
    "adaptive",
    "smooth",
    "battery_cap",
    "processor",
    "direct_gpu",
    "tune_gpu",
    "decoder",
    "speed",
    "reverse",
    "back",
    "switcher",
];
fn phone_values(v: &Value) -> Value {
    let mut values = json!({});
    for k in PHONE_KEYS {
        let x = &v[*k];
        if x.is_boolean()
            || x.is_u64()
            || (*k == "speaker_mode" && matches!(x.as_str(), Some("phone" | "laptop" | "copy")))
            || (*k == "decoder" && matches!(x.as_str(), Some("cpu" | "auto" | "windows")))
        {
            values[*k] = x.clone();
        }
    }
    values
}
fn apply_phone(v: &mut Value, phone: &Value) {
    if let (Some(out), Some(fields)) = (v.as_object_mut(), phone.as_object()) {
        for key in PHONE_KEYS {
            if let Some(x) = fields.get(*key) {
                out.insert((*key).into(), x.clone());
            }
        }
    }
}
#[derive(Default)]
pub struct Profiles {
    base: Value,
    phones: serde_json::Map<String, Value>,
    selected: Option<String>,
}
impl Profiles {
    pub fn load(settings: &Value) -> Self {
        let mut profiles = Self {
            base: phone_values(&Preferences::read(settings).write(Value::Null)),
            ..Self::default()
        };
        if let Some(phones) = settings["phones"].as_object() {
            for (key, v) in phones
                .iter()
                .filter(|(k, _)| k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit()))
                .take(64)
            {
                profiles.phones.insert(key.clone(), phone_values(v));
            }
        }
        profiles
    }
    fn id(udid: &str) -> String {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(udid.as_bytes()))
    }
    fn remember(&mut self, v: &Value) {
        let values = phone_values(v);
        if let Some(key) = &self.selected {
            if self.phones.len() < 64 || self.phones.contains_key(key) {
                self.phones.insert(key.clone(), values);
            }
        } else {
            self.base = values;
        }
    }
    pub fn select(&mut self, phone: Option<&str>, p: Preferences) -> Preferences {
        let key = phone.filter(|s| !s.is_empty()).map(Self::id);
        if key == self.selected {
            return p;
        }
        let mut v = p.write(Value::Null);
        self.remember(&v);
        self.selected = key;
        apply_phone(&mut v, &self.base);
        if let Some(saved) = self.selected.as_ref().and_then(|id| self.phones.get(id)) {
            apply_phone(&mut v, saved);
        }
        Preferences::read(&v)
    }
    pub fn write(&self, p: Preferences, window: Value) -> Value {
        let mut v = p.write(window);
        let mut phones = self.phones.clone();
        if let Some(id) = &self.selected {
            if phones.len() < 64 || phones.contains_key(id) {
                phones.insert(id.clone(), phone_values(&v));
            }
            apply_phone(&mut v, &self.base);
        }
        v["phones"] = Value::Object(phones);
        v
    }
}
#[cfg(test)]
mod profile_tests {
    use super::*;
    #[test]
    fn presets_only_change_preview_and_fit_avoids_upscaling() {
        let mut p = Preferences::read(
            &json!({"auto_record":true,"reverse":true,"record_audio":true,"processor":true}),
        );
        for profile in Preset::ALL {
            profile.apply(&mut p);
            assert!(profile.selected(&p));
            assert_eq!(Preset::ALL.iter().filter(|s| s.selected(&p)).count(), 1);
            assert!(p.processor && p.auto && p.wheel.reversed && p.record_audio);
        }
        assert_eq!(p.preview_edge(710), 0);
        p.fit = true;
        assert_eq!(
            [0, 705, 720, 721, 954, 1241, 1502].map(|h| p.preview_edge(h)),
            [0, 720, 720, 960, 960, 1440, 0]
        );
    }
    #[test]
    fn phone_switches_preserve_global_choices_and_migrate_old_defaults() {
        let old = json!({"edge":1440,"fps":30});
        let mut profiles = Profiles::load(&old);
        let mut p = profiles.select(Some("phone-identifier-A"), Preferences::read(&old));
        p.set_output(Output::Copy);
        p.fps = 60;
        p.wheel.speed = 5;
        p.wifi = false;
        p.tray = true;
        p = profiles.select(Some("phone-identifier-B"), p);
        assert_eq!(p.output(), Output::Laptop);
        p.set_output(Output::Phone);
        assert!(p.wifi && p.tray && p.fps == 30 && p.wheel.speed == 3);
        p.auto = true;
        p.fit = true;
        let mut saved = profiles.write(p, json!({"h":123}));
        assert!(!saved.to_string().contains("phone-identifier"));
        saved["phones"][Profiles::id("phone-identifier-A")]["auto_record"] = json!(false);
        let mut next = Profiles::load(&saved);
        let a = next.select(Some("phone-identifier-A"), Preferences::read(&saved));
        assert_eq!(a.output(), Output::Copy);
        assert!(a.auto && !a.wifi && a.fps == 60 && a.wheel.speed == 5 && !a.fit);
        let b = next.select(Some("phone-identifier-B"), a);
        assert_eq!(b.output(), Output::Phone);
        assert!(b.fit && b.fps == 30 && b.wifi && b.auto);
        assert_eq!(saved["window"]["h"], 123);
    }
}
