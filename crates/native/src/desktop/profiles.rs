//! Profile changes affect only the live preview. The recording, the phone and
//! stored preferences never inherit the temporary display ceiling.
use super::*;
use crate::{
    metrics::{Advice, Benchmark},
    picture::{Mailbox, Pacing},
};

pub(super) const TIMER: usize = 1715;
const DURATION: Duration = Duration::from_secs(30);

pub(super) struct State {
    battery: bool,
    run: Option<Run>,
    suggestion: Option<(Advice, (usize, usize, Mode))>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            battery: power::on_battery(),
            run: None,
            suggestion: None,
        }
    }
}
impl State {
    pub(super) fn refresh_power(&mut self) {
        self.battery = power::on_battery();
    }
}

struct Run {
    counter: Benchmark,
    session: (usize, usize, Mode),
}

// 0 means full size. A temporary profile must never upscale an explicit
// smaller choice just because the window moved onto a high-DPI display.
fn smaller_edge(a: usize, b: usize) -> usize {
    match (a, b) {
        (0, n) | (n, 0) => n,
        _ => a.min(b),
    }
}

fn apply_preview(p: &mut Preferences, advice: Advice) {
    match advice {
        Advice::Retry | Advice::Keep => return,
        Advice::Adaptive => {}
        Advice::Economy => {
            // Fit ignores any previously saved manual cap.
            p.edge = if p.fit {
                960
            } else {
                smaller_edge(960, p.edge)
            };
            p.fit = false;
        }
    }
    p.adaptive_size = true;
}

impl App {
    pub(super) fn profile_pacing(&self, mailbox: &Mailbox) -> Pacing {
        let p = &self.prefs;
        let ceiling = if p.profiles && self.inactive {
            15
        } else if self.ui.study || (p.profiles && self.profile17.battery) {
            30
        } else {
            0
        };
        let edge = if self.moving && (p.fit || p.adaptive_size || ceiling != 0) {
            mailbox.edge()
        } else {
            let long_side = self
                .view
                .screen
                .map_or(0, |b| (b.2.max(b.3) * self.scale).ceil() as usize);
            let mut edge = p.preview_edge(long_side);
            if (ceiling != 0 || p.adaptive_size) && !p.fit {
                let fit = Preferences { fit: true, ..*p };
                edge = smaller_edge(edge, fit.preview_edge(long_side));
            }
            if self.ui.study {
                edge = smaller_edge(edge, 960);
            }
            edge
        };
        Pacing {
            fps: p.fps,
            adaptive: p.adaptive,
            adaptive_size: p.adaptive_size,
            smooth: p.smooth,
            low_power: self.low_battery && p.battery_cap,
            refresh: self.refresh_hz,
            edge,
            ceiling,
        }
    }

    fn can_measure(&self) -> bool {
        self.ui.live()
            && !self.ui.paused
            && !self.ui.locked
            && !self.exiting
            && !self.minimized
            && !self.covered()
            && !self.occluded()
            && !self.ui.audio_only
            && self.mailbox.is_some()
    }

    pub(super) fn clear_calibration(&mut self) {
        self.profile17.suggestion = None;
        self.ui.recommendation = None;
        self.ui.can_apply = false;
    }

    fn recommend(&mut self, advice: Advice) {
        let p = &self.prefs;
        let (label, offer) = match advice {
            Advice::Retry => ("Retry while scrolling or playing a video.", false),
            Advice::Keep => ("Keep your current preview settings.", false),
            Advice::Adaptive if p.adaptive_size => ("Keep Auto size enabled.", false),
            Advice::Adaptive => ("Try Auto size for this window.", true),
            Advice::Economy if !p.fit && p.edge != 0 && p.edge <= 960 && p.adaptive_size => {
                ("Already optimized. Try Battery saver.", false)
            }
            Advice::Economy => ("Try Auto size with a 960 px ceiling.", true),
        };
        self.ui.recommendation = Some(label);
        self.ui.can_apply = offer;
        self.profile17.suggestion = offer.then(|| (advice, self.session_key()));
    }

    /// The benchmark never writes settings. Only a click in the same live
    /// session can apply a suggestion, preserving lower user-selected caps.
    pub(super) fn apply_calibration(&mut self) {
        let Some((advice, session)) = self.profile17.suggestion else {
            return;
        };
        if session != self.session_key() || !self.can_measure() || self.ui.benchmarking {
            self.clear_calibration();
            return;
        }
        apply_preview(&mut self.prefs, advice);
        self.clear_calibration();
        self.ui.recommendation = Some("Applied to this iPhone. Video recording unchanged.");
        self.update_pacing();
        self.save();
        self.redraw();
        panel::refresh();
    }

    pub(super) fn toggle_benchmark(&mut self) {
        if self.profile17.run.is_some() {
            self.cancel_benchmark();
            return;
        }
        self.clear_calibration();
        if !self.can_measure() {
            self.ui.benchmark = "View an unlocked iPhone with the native decoder first.".into();
        } else if unsafe { SetTimer(Some(self.hwnd), TIMER, 1000, None) } == 0 {
            self.ui.benchmark = "Windows couldn't start the timer. Try again.".into();
        } else if let Some(mailbox) = &self.mailbox {
            self.profile17.run = Some(Run {
                session: self.session_key(),
                counter: Benchmark::begin(),
            });
            mailbox.start_benchmark();
            self.ui.benchmarking = true;
            self.ui.benchmark = progress(DURATION.as_secs());
        }
        panel::refresh();
    }

    fn end_benchmark(&mut self, completed: bool) {
        let Some(run) = self.profile17.run.take() else {
            return;
        };
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER);
        }
        self.ui.benchmarking = false;
        let frames = self.mailbox.as_ref().and_then(Mailbox::finish_benchmark);
        self.ui.benchmark = match frames {
            Some(frames) if completed => {
                let (summary, advice) = run.counter.finish(frames);
                self.recommend(advice);
                summary
            }
            _ => "Test canceled. Keep the live viewer visible for 30 seconds.".into(),
        };
        panel::refresh();
    }

    pub(super) fn cancel_benchmark(&mut self) {
        self.end_benchmark(false);
    }

    pub(super) fn benchmark_tick(&mut self) {
        let Some(run) = &self.profile17.run else {
            return; // A queued timer can arrive after cancellation.
        };
        if !self.can_measure() || run.session != self.session_key() {
            self.cancel_benchmark();
            return;
        }
        let elapsed = run.counter.start.elapsed();
        if let Some(run) = &mut self.profile17.run {
            run.counter.sample_memory();
        }
        if elapsed >= DURATION {
            self.end_benchmark(true);
        } else {
            self.ui.benchmark = progress(DURATION.as_secs() - elapsed.as_secs());
            panel::refresh_page(crate::settings::Page::Performance);
        }
    }
}

fn progress(seconds: u64) -> String {
    format!("{seconds} s left · Scroll or play a video. Keep the viewer visible.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_follow_power_and_focus_and_preserve_explicit_limits() {
        let mut a = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        let m = Mailbox::default();
        a.mailbox = Some(m.clone());
        a.low_battery = false;
        a.refresh_hz = 120;
        a.view.screen = Some(Box2(0., 0., 390., 870.));
        a.prefs.adaptive = false;
        a.prefs.fps = 60;
        a.prefs.profiles = false;
        a.profile17.battery = true;
        a.update_pacing();
        assert_eq!((m.current_cap(), m.edge()), (60, 0));
        a.prefs.profiles = true;
        a.update_pacing();
        assert_eq!((m.current_cap(), m.edge()), (30, 960));
        a.inactive = true;
        a.update_pacing();
        assert_eq!((m.current_cap(), m.edge()), (15, 960));
        a.profile17.battery = false;
        a.update_pacing();
        assert_eq!(m.current_cap(), 15);
        a.inactive = false;
        a.update_pacing();
        assert_eq!((m.current_cap(), m.edge()), (60, 0));
        a.ui.study = true;
        a.prefs.profiles = false;
        a.scale = 2.;
        a.update_pacing();
        assert_eq!((m.current_cap(), m.edge()), (30, 960));
        a.prefs.edge = 720;
        a.prefs.fps = 24;
        a.update_pacing();
        assert_eq!((m.current_cap(), m.edge()), (24, 720));
        a.inactive = true;
        a.update_pacing();
        assert_eq!((m.current_cap(), m.edge()), (24, 720));
        a.prefs.profiles = true;
        a.update_pacing();
        assert_eq!((m.current_cap(), m.edge()), (15, 720));
        a.inactive = false;
        a.ui.study = false;
        a.profile17.battery = true;
        a.update_pacing();
        assert_eq!((m.current_cap(), m.edge()), (24, 720));
        assert_eq!((a.prefs.fps, a.prefs.edge, a.prefs.fit), (24, 720, false));
    }

    #[test]
    fn adaptive_size_matches_window_without_raising_a_lower_manual_limit() {
        let mut a = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        let m = Mailbox::default();
        a.mailbox = Some(m.clone());
        a.view.screen = Some(Box2(0., 0., 410., 875.));
        a.prefs.adaptive_size = true;
        a.update_pacing();
        assert_eq!(m.edge(), 960);
        a.moving = true;
        a.scale = 2.;
        a.update_pacing();
        assert_eq!(m.edge(), 960);
        a.moving = false;
        a.update_pacing();
        assert_eq!(m.edge(), 0);
        a.prefs.edge = 720;
        a.update_pacing();
        assert_eq!(m.edge(), 720);
    }

    #[test]
    fn applying_a_suggestion_keeps_manual_limits_and_recording_preferences() {
        for (fit, edge, expected) in [
            (false, 0, 960),
            (false, 1440, 960),
            (false, 720, 720),
            (true, 720, 960),
        ] {
            let mut p = Preferences::read(&serde_json::Value::Null);
            p.fit = fit;
            p.edge = edge;
            p.fps = 24;
            p.record_audio = true;
            p.auto = true;
            apply_preview(&mut p, Advice::Adaptive);
            assert!(p.adaptive_size);
            assert_eq!((p.fit, p.edge), (fit, edge));
            apply_preview(&mut p, Advice::Economy);
            assert_eq!((p.fit, p.edge, p.fps), (false, expected, 24));
            assert!(p.adaptive_size && p.record_audio && p.auto);
        }
    }

    #[test]
    fn a_recommendation_never_applies_to_the_next_phone() {
        let mut a = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        a.mailbox = Some(Mailbox::default());
        a.ui.mode = Mode::Live;
        for advice in [Advice::Retry, Advice::Keep] {
            a.recommend(advice);
            assert!(!a.ui.can_apply);
        }
        a.recommend(Advice::Economy);
        assert!(a.ui.can_apply && a.ui.recommendation.is_some() && !a.prefs.adaptive_size);
        a.generation += 1;
        a.apply_calibration();
        assert!(!a.prefs.adaptive_size && !a.ui.can_apply && a.ui.recommendation.is_none());
    }

    #[test]
    fn benchmark_ends_once_and_cannot_continue_into_a_new_session() {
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
            let mut a = App::new(hwnd, Preferences::read(&serde_json::Value::Null), 1.);
            let m = Mailbox::default();
            a.ui.mode = Mode::Live;
            a.toggle_benchmark();
            assert!(!a.ui.benchmarking);
            a.mailbox = Some(m.clone());
            a.toggle_benchmark();
            assert!(a.ui.benchmarking);
            a.benchmark_tick();
            assert!(a.ui.benchmark.contains("s left"));
            a.toggle_benchmark();
            assert!(!a.ui.benchmarking && m.finish_benchmark().is_none());
            a.toggle_benchmark();
            a.epoch += 1;
            a.benchmark_tick();
            assert!(!a.ui.benchmarking && !a.ui.benchmark.contains("fps"));
            a.toggle_benchmark();
            power::suspend_view(&mut a);
            assert!(!a.ui.benchmarking && m.finish_benchmark().is_none());
            a.toggle_benchmark();
            for _ in 0..300 {
                m.publish(
                    Picture {
                        direct: true,
                        arrived: Some(Instant::now()),
                        ..Default::default()
                    },
                    false,
                );
            }
            a.profile17.run.as_mut().unwrap().counter.start -= DURATION;
            a.benchmark_tick();
            assert!(!a.ui.benchmarking && m.finish_benchmark().is_none());
            assert!(a.ui.benchmark.contains("fps") && a.ui.benchmark.contains("ms"));
            let result = a.ui.benchmark.clone();
            a.benchmark_tick();
            assert_eq!(a.ui.benchmark, result);
            DestroyWindow(hwnd).unwrap();
        }
    }
}
