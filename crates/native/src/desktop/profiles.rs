//! Profile changes affect only the live preview. The recording, the phone and
//! stored preferences never inherit the temporary display ceiling.
use super::*;
use crate::{
    metrics::Benchmark,
    picture::{Mailbox, Pacing},
};

pub(super) const TIMER: usize = 1715;
const DURATION: Duration = Duration::from_secs(30);

pub(super) struct State {
    battery: bool,
    run: Option<Run>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            battery: power::on_battery(),
            run: None,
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

impl App {
    pub(super) fn profile_pacing(&self, mailbox: &Mailbox) -> Pacing {
        let p = &self.prefs;
        let ceiling = if self.ui.study || (p.profiles && self.inactive) {
            15
        } else if p.profiles && self.profile17.battery {
            30
        } else {
            0
        };
        let edge = if self.moving && (p.fit || ceiling != 0) {
            mailbox.edge()
        } else {
            let long_side = self
                .view
                .screen
                .map_or(0, |b| (b.2.max(b.3) * self.scale).ceil() as usize);
            let mut edge = p.preview_edge(long_side);
            if ceiling != 0 && !p.fit {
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
            && self.mailbox.is_some()
    }

    pub(super) fn toggle_benchmark(&mut self) {
        if self.profile17.run.is_some() {
            self.cancel_benchmark();
            return;
        }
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
            Some(frames) if completed => run.counter.finish(frames),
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
        assert_eq!((m.current_cap(), m.edge()), (15, 960));
        a.prefs.edge = 720;
        a.prefs.fps = 24;
        a.update_pacing();
        assert_eq!((m.current_cap(), m.edge()), (15, 720));
        a.ui.study = false;
        a.prefs.profiles = true;
        a.profile17.battery = true;
        a.update_pacing();
        assert_eq!((m.current_cap(), m.edge()), (24, 720));
        assert_eq!((a.prefs.fps, a.prefs.edge, a.prefs.fit), (24, 720, false));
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
