//! Only local preferences. No screenshots, phone identifiers or clipboard data here.
use crate::{controls::WheelOptions, ui::Playback};
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub struct Preferences {
    pub wifi: bool,
    pub auto: bool,
    pub stop_minimized: bool,
    pub audio: bool,
    pub record_audio: bool,
    pub tune_gpu: bool,
    pub processor: bool,
    pub direct: bool,
    pub stats: bool,
    pub edge: usize,
    pub adaptive: bool,
    pub updates: bool,
    pub fps: u32,
    pub wheel: WheelOptions,
    pub backend: Playback,
    pub side: bool,
    pub hidden: bool,
}

impl Preferences {
    pub fn read(v: &Value) -> Self {
        let flag = |k: &str| v[k].as_bool().unwrap_or(false);
        Self {
            wifi: v["wifi"].as_bool().unwrap_or(true),
            auto: flag("auto_record"),
            stop_minimized: flag("stop_minimized"),
            audio: flag("mirror_audio"),
            record_audio: flag("record_audio"),
            tune_gpu: v["tune_gpu"].as_bool().unwrap_or(true),
            processor: flag("processor"),
            direct: flag("direct_gpu"),
            stats: flag("stats"),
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
        json!({"window":window, "stop_minimized":self.stop_minimized, "wifi":self.wifi, "auto_record":self.auto, "mirror_audio":self.audio,
            "record_audio":self.record_audio,"tune_gpu":self.tune_gpu,
            "processor":self.processor,"direct_gpu":self.direct,"stats":self.stats,"side":self.side,"hidden":self.hidden,
            "adaptive":self.adaptive,"check_updates":self.updates,"sizeChosen":true,"edge":self.edge,"fps":self.fps,"speed":self.wheel.speed,"reverse":self.wheel.reversed,
            "back":self.wheel.back,"switcher":self.wheel.switcher,
            "decoder":match self.backend{Playback::Auto=>"auto", Playback::Cpu=>"cpu",Playback::Windows=>"windows"}})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_display_is_separate_from_older_scaling_preference() {
        let mut p = Preferences::read(&json!({"processor":true}));
        assert!(!p.direct && p.processor);
        p.direct = true;
        assert!(Preferences::read(&p.write(Value::Null)).direct);
    }
    #[test]
    fn soundtracks_are_independent_of_speakers_and_tuning_is_reversible() {
        let mut p = Preferences::read(&json!({"mirror_audio":true,"auto_record":true}));
        assert!(p.tune_gpu && p.audio && !p.record_audio);
        p.record_audio = true;
        p.audio = false;
        p.tune_gpu = false;
        let p = Preferences::read(&p.write(Value::Null));
        assert!(p.record_audio && !p.audio && !p.tune_gpu);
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
