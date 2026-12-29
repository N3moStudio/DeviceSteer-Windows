#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(any(windows, test))]
mod audio;
#[cfg(any(windows, test))]
mod capture;
#[cfg(windows)]
mod codec;
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
mod controls;
mod draw;
#[cfg(windows)]
mod engine;
mod layout;
#[cfg(any(windows, test))]
mod metrics;
#[cfg_attr(not(windows), allow(dead_code))]
mod passcode;
#[cfg(any(windows, test))]
mod picture;
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
mod preferences;
#[cfg(not(windows))]
mod preview;
#[cfg(any(windows, test))]
mod reduction;
mod settings;
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
mod shortcuts;
mod ui;
#[cfg(any(windows, test))]
mod updates;
#[cfg(windows)]
mod video;
#[cfg(not(windows))]
fn main() {
    preview::run()
}
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod floating;
#[cfg(windows)]
fn main() {
    if let Err(e) = desktop::run() {
        desktop::report(e)
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::{draw::Canvas, layout::*, preview::demo, ui::*};
    use devicesteer_core::{Rotation, SetupStep};
    #[test]
    fn refresh_preserves_selected_phone_and_prefers_new_pairing_even_on_usb() {
        use devicesteer_core::{DeviceList, Transport};
        let mut ui = demo();
        ui.devices[0].udid = "first".into();
        let list = || {
            let mut old = demo().devices.remove(0);
            old.udid = "first".into();
            old.transports.clear();
            let mut new = demo().devices.remove(0);
            new.udid = "second".into();
            new.transports = vec![Transport::Usb];
            DeviceList {
                discovery: Default::default(),
                devices: vec![new, old],
                usbmuxd_missing: None,
                wifi_saved: vec!["first".into(), "second".into()],
                wifi_unreadable: false,
            }
        };
        ui.found(list(), None);
        assert!(ui.paired() && ui.offline() && ui.selected == 1);
        ui.found(list(), Some("second".into()));
        assert!(ui.paired() && !ui.offline() && ui.selected == 0);
        let mut broken = list();
        broken.wifi_saved.remove(1);
        broken.wifi_unreadable = true;
        ui.found(broken, None);
        assert!(!ui.paired() && ui.wifi_unreadable);
    }
    #[test]
    fn resizing_reuses_clean_pixels_without_carrying_swizzled_colors() {
        let mut c = Canvas::new(410, 600, 1.);
        let ptr = c.p.data().as_ptr();
        c.p.data_mut().fill(71);
        let c = c.resized(380, 595, 1.25);
        assert_eq!(ptr, c.p.data().as_ptr());
        assert_eq!(c.s, 1.25);
        assert_eq!(c.p.data(), Canvas::new(380, 595, 1.25).p.data());
        let c = c.resized(620, 610, 1.);
        assert_eq!(c.p.data(), Canvas::new(620, 610, 1.).p.data());
    }
    #[test]
    fn only_the_selected_idle_saved_phone_can_become_ready() {
        let mut ui = demo();
        ui.devices[0].udid = "saved".into();
        ui.wifi_saved = vec!["saved".into()];
        ui.devices[0].transports.clear();
        for mode in [
            Mode::Live,
            Mode::Starting,
            Mode::List,
            Mode::Pair,
            Mode::Error,
        ] {
            ui.mode = mode;
            assert!(!ui.nearby("saved"));
        }
        ui.mode = Mode::Idle;
        ui.private = Some(std::net::Ipv4Addr::new(10, 0, 0, 3));
        assert!(!ui.nearby("saved"));
        ui.private = None;
        assert!(!ui.nearby("different"));
        assert!(ui.offline());
        ui.wifi_saved.clear();
        assert!(!ui.nearby("saved"));
        ui.wifi_saved.push("saved".into());
        assert!(ui.nearby("saved"));
        assert!(!ui.nearby("saved"));
        assert_eq!(ui.mode, Mode::Idle);
        assert_eq!(
            ui.devices[0].transports,
            [devicesteer_core::Transport::Wifi]
        );
    }

    #[test]
    fn tools_stay_separate_from_status_while_scanning_and_offline() {
        let mut ui = demo();
        ui.devices[0].transports.clear();
        let lang = Catalog::load("en");
        for width in [365, 378, 760, 1016] {
            for mode in [Mode::Idle, Mode::List, Mode::Error] {
                ui.mode = mode;
                let v = ui.render(&mut Canvas::new(width, 595, 1.), &lang);
                assert_eq!(v.spinner.is_some(), mode == Mode::List);
                let r = v
                    .targets
                    .iter()
                    .find(|(_, a)| *a == Action::Tools)
                    .unwrap()
                    .0;
                let status = v.badge.unwrap();
                assert!(status.0 + status.2 + 24. <= r.0);
                assert_eq!(v.hit(r.0 + 20., r.1 + 20.), Some(Action::Tools));
                if mode == Mode::Idle {
                    for action in [Action::View, Action::Refresh, Action::Pair] {
                        let b = v.targets.iter().find(|(_, a)| *a == action).unwrap().0;
                        assert!(
                            b.0 >= 0.
                                && b.1 >= 0.
                                && b.0 + b.2 <= width as f32
                                && b.1 + b.3 <= 595.
                        );
                        assert_eq!(v.hit(b.0 + b.2 * 0.5, b.1 + b.3 * 0.5), Some(action));
                    }
                }
            }
        }
        ui.devices.clear();
        ui.mode = Mode::Idle;
        let v = ui.render(&mut Canvas::new(365, 595, 1.), &lang);
        assert_eq!(
            v.targets
                .iter()
                .filter(|(_, a)| *a == Action::Refresh)
                .count(),
            1
        );
        assert!(v.targets.iter().any(|(_, a)| *a == Action::Pair));
        assert!(!v.targets.iter().any(|(_, a)| *a == Action::View));
    }

    #[test]
    fn connection_controls_never_intersect_even_at_minimum_height() {
        for (width, height) in [(365, 595), (378, 620), (760, 595), (1016, 754)] {
            for n in [1, 2] {
                let mut ui = demo();
                if n == 2 {
                    ui.devices.push(demo().devices.remove(0));
                }
                for saved in [false, true] {
                    if saved {
                        ui.devices[0].transports.clear();
                    }
                    let v = ui.render(&mut Canvas::new(width, height, 1.), &Catalog::load("en"));
                    for (i, (a, first)) in v.targets.iter().enumerate() {
                        for (b, second) in &v.targets[..i] {
                            assert!(
                                a.0 + a.2 <= b.0
                                    || b.0 + b.2 <= a.0
                                    || a.1 + a.3 <= b.1
                                    || b.1 + b.3 <= a.1,
                                "{first:?} {a:?} overlaps {second:?} {b:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn pairing_and_fullscreen_always_offer_a_local_minimize_action() {
        let mut ui = demo();
        let lang = Catalog::load("en");
        for (w, h) in [(365, 595), (448, 650), (960, 640), (1242, 872)] {
            ui.mode = Mode::Pair;
            ui.fullscreen = false;
            ui.pin.clear();
            ui.pin_until = None;
            ui.windows_discovery = false;
            for step in 0..4 {
                match step {
                    1 => ui.windows_discovery = true,
                    2 => {
                        ui.pin_until =
                            Some(std::time::Instant::now() + std::time::Duration::from_secs(180))
                    }
                    3 => ui.pin = "123456".into(),
                    _ => {}
                }
                let v = ui.render(&mut Canvas::new(w, h, 1.), &lang);
                for (id, enabled) in [
                    (Action::Minimize, true),
                    (Action::Cancel, true),
                    (Action::WifiSettings, step < 2),
                    (Action::WindowsDiscovery, step == 0),
                    (Action::Pin, false),
                ] {
                    assert_eq!(ui.can_activate(id), enabled);
                    let target = v.targets.iter().find(|(_, action)| *action == id);
                    assert_eq!(target.is_some(), enabled);
                    if let Some((Box2(x, y, bw, bh), _)) = target {
                        assert!(*x >= 0. && *y >= 62. && x + bw <= w as f32 && y + bh <= h as f32);
                        assert_eq!(v.hit(x + bw / 2., y + bh / 2.), Some(id));
                    }
                }
            }
            ui.mode = Mode::Live;
            ui.fullscreen = true;
            ui.pinned = true;
            let v = ui.render(&mut Canvas::new(w, h, 1.), &lang);
            for id in [Action::Minimize, Action::Fullscreen] {
                let Box2(x, y, bw, bh) = v.targets.iter().find(|(_, a)| *a == id).unwrap().0;
                assert_eq!(v.hit(x + bw / 2., y + bh / 2.), Some(id));
            }
            assert!(!v.targets.iter().any(|(_, a)| *a == Action::Pin));
        }
    }

    #[test]
    fn pairing_actions_follow_the_phone_handshake_in_a_small_window() {
        let mut ui = demo();
        ui.devices[0].transports.clear();
        let lang = Catalog::load("en");
        let paint = |ui: &Ui| ui.render(&mut Canvas::new(365, 595, 1.), &lang);
        let has = |ui: &Ui, action| {
            let view = paint(ui);
            view.targets.iter().any(|(b, id)| {
                *id == action && view.hit(b.0 + b.2 / 2., b.1 + b.3 / 2.) == Some(action)
            })
        };
        assert!(
            has(&ui, Action::ManagePairings) && has(&ui, Action::View) && has(&ui, Action::Pair)
        );
        ui.mode = Mode::Pair;
        assert!(has(&ui, Action::WifiSettings) && has(&ui, Action::Cancel));
        assert!(!ui.can_activate(Action::ManagePairings) && !ui.can_activate(Action::Pair));
        ui.pin = "123456".to_owned();
        assert!(!has(&ui, Action::WifiSettings) && has(&ui, Action::Cancel));
        ui.pin.clear();
        ui.mode = Mode::Error;
        use devicesteer_core::ConnectionDiagnostic as D;
        for reason in [
            D::PairingNoReply,
            D::PairingFailed,
            D::PairingApprovalTimeout,
            D::PairingCodeUnverified,
            D::PairingCodeInterrupted,
            D::PairingCodeExpired,
        ] {
            ui.last_failure = Some(reason);
            assert_eq!(paint(&ui).hit(182., 480.), Some(Action::Pair));
        }
        ui.last_failure = Some(devicesteer_core::ConnectionDiagnostic::WifiUnanswered);
        assert_eq!(paint(&ui).hit(182., 480.), Some(Action::View));
    }
    #[test]
    fn retry_keeps_the_saved_target_for_online_and_sleeping_phones() {
        use devicesteer_core::{ConnectionDiagnostic as D, Transport};
        let lang = Catalog::load("en");
        let mut ui = demo();
        ui.mode = Mode::Error;
        ui.devices[0].udid = "saved".into();
        ui.wifi_saved = vec!["saved".into()];
        let primary = |ui: &Ui| {
            ui.render(&mut Canvas::new(365, 595, 1.), &lang)
                .hit(182., 480.)
        };
        for routes in [vec![Transport::Wifi], vec![]] {
            ui.devices[0].transports = routes;
            for failure in [
                D::PairingRejected,
                D::WifiInterrupted,
                D::WifiHandshakeTimeout,
                D::WifiReachTimeout,
                D::WifiTunnelTimeout,
                D::WifiDiscoveryFailed,
            ] {
                ui.last_failure = Some(failure);
                assert_eq!(primary(&ui), Some(Action::View), "{failure:?}");
            }
            ui.last_failure = Some(D::IdentityMismatch);
            assert_eq!(primary(&ui), Some(Action::Refresh));
        }
        ui.wifi_saved.clear();
        ui.last_failure = Some(D::PairingRejected);
        assert_eq!(primary(&ui), Some(Action::Refresh));
    }

    #[test]
    fn time_left_uses_the_original_deadline_and_never_goes_negative() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let mut ui = demo();
        assert_eq!(ui.code_remaining(now), None);
        ui.pin_until = Some(now + Duration::from_secs(180));
        assert_eq!(ui.code_remaining(now + Duration::from_secs(40)), Some(140));
        assert_eq!(
            ui.code_remaining(now + Duration::from_millis(179_950)),
            Some(1)
        );
        assert_eq!(ui.code_remaining(now + Duration::from_secs(180)), Some(0));
        assert_eq!(ui.code_remaining(now + Duration::from_secs(900)), Some(0));
    }

    #[test]
    fn nearby_control_only_arms_one_usable_saved_target() {
        let mut ui = demo();
        ui.devices[0].udid = "one".into();
        ui.devices[0].transports.clear();
        ui.wifi_saved = vec!["one".into()];
        let lang = Catalog::load("en");
        for w in [365, 378, 760, 1016] {
            let view = ui.render(&mut Canvas::new(w, 595, 1.), &lang);
            for action in [Action::OnReturn, Action::ManagePairings, Action::View] {
                let b = view.targets.iter().find(|(_, a)| *a == action).unwrap().0;
                assert_eq!(view.hit(b.0 + b.2 / 2., b.1 + b.3 / 2.), Some(action));
            }
        }
        assert!(ui.can_activate(Action::OnReturn));
        ui.return_to = Some("other".into());
        assert!(!ui.waiting_for_return());
        ui.return_to = Some("one".into());
        assert!(ui.waiting_for_return());
        ui.private = Some(std::net::Ipv4Addr::LOCALHOST);
        assert!(!ui.waiting_for_return());
        ui.private = None;
        ui.devices[0].setup = Some(SetupStep::Trust);
        assert!(!ui.waiting_for_return());
        ui.devices[0].setup = None;
        ui.wifi_saved.clear();
        assert!(!ui.waiting_for_return() && !ui.can_activate(Action::OnReturn));
    }

    #[test]
    fn saved_wait_offers_only_cancel_and_unreadable_offers_recovery() {
        let mut ui = demo();
        let mut c = Canvas::new(365, 595, 1.);
        for code in [
            "en", "de", "es", "fr", "it", "ja", "ko", "pt-BR", "zh-Hans", "zh-Hant",
        ] {
            let lang = Catalog::load(code);
            for key in [
                "p10.wait",
                "p12.settings",
                "p12.tune",
                "p12.recordAudio",
                "capture.recordNoAudio",
                "capture.recordTimeout",
                "capture.diskLow",
                "capture.diskFull",
                "capture.diskSaved",
            ] {
                assert_ne!(lang.t(key), "—");
            }
            ui.mode = Mode::Starting;
            ui.waiting_wifi = true;
            let v = ui.render(&mut c, &lang);
            assert!(v.targets.iter().any(|(_, a)| *a == Action::Cancel));
            assert!(
                v.targets
                    .iter()
                    .all(|(_, a)| !matches!(a, Action::View | Action::Pair))
            );
            ui.mode = Mode::Idle;
            ui.waiting_wifi = false;
            ui.devices.clear();
            ui.wifi_saved.clear();
            ui.wifi_unreadable = true;
            let v = ui.render(&mut c, &lang);
            assert!(v.targets.iter().any(|(_, a)| *a == Action::Refresh));
            assert!(v.targets.iter().any(|(_, a)| *a == Action::Pair));
            assert!(!v.targets.iter().any(|(_, a)| *a == Action::View));
            ui = demo();
        }
    }
    #[test]
    fn discovery_animation_stays_inside_the_reusable_patch() {
        let mut canvas = Canvas::new(148, 148, 1.);
        let bg = canvas.p.pixels()[0];
        canvas.discovery(74., 74., 0.);
        let first = canvas.p.clone();
        canvas.clear();
        canvas.discovery(74., 74., 0.49);
        assert!(first.data() != canvas.p.data());
        for pixmap in [&first, &canvas.p] {
            for (i, pixel) in pixmap.pixels().iter().enumerate() {
                if i % 148 == 0 || i % 148 == 147 || i / 148 == 0 || i / 148 == 147 {
                    assert_eq!(*pixel, bg);
                }
            }
        }
    }

    #[test]
    fn visible_corners_map_to_phone_points() {
        let r = Box2(50., 20., 220., 478.);
        assert_eq!(r.point(160., 259., (440., 956.)), (220., 478.));
        assert_eq!(r.point(-2., 0., (440., 956.)), (0., 0.));
        assert_eq!(r.point(800., 900., (440., 956.)), (439.99, 955.99));
        assert!(!r.contains(270., 40.));
    }
    #[test]
    fn rotation_keeps_the_video_inside_its_viewport() {
        let r = Box2(13., 21., 360., 160.);
        for rot in [Rotation::R0, Rotation::R90, Rotation::R180, Rotation::R270] {
            let (x, y, w, h, a) = placement(r, rot);
            let (sin, cos) = a.to_radians().sin_cos();
            for (i, j) in [(0., 0.), (0., h), (w, 0.), (w, h)] {
                assert!([13., 373.].contains(&(x + i * cos - j * sin).round()));
                assert!([21., 181.].contains(&(y + i * sin + j * cos).round()));
            }
        }
    }
    #[test]
    fn shortcuts_map_to_hid() {
        assert_eq!(key_usage(0x41), Some(4));
        assert_eq!(key_usage(0x5a), Some(29));
        assert_eq!(key_usage(17), Some(227));
        assert_eq!(key_usage(0x30), Some(39));
        assert_eq!(key_usage(0x5b), None);
    }
    #[test]
    fn numeric_keypad_matches_the_digit_row_with_num_lock() {
        for i in 0..10 {
            assert_eq!(key_usage(0x60 + i), key_usage(0x30 + i));
        }
        assert_eq!(key_usage(0x6e), key_usage(0xbe));
        for (key, usage) in [
            (0x6a, 85),
            (0x6b, 87),
            (0x6d, 86),
            (0x6f, 84),
            (0x21, 75),
            (0x22, 78),
            (0x23, 77),
            (0xe2, 100),
        ] {
            assert_eq!(key_usage(key), Some(usage));
        }
    }
    #[test]
    fn phone_only_has_no_controls_or_screen_crop() {
        let mut ui = demo();
        ui.mode = Mode::Live;
        ui.floating = true;
        let lang = Catalog::load("en");
        for (w, h) in [(140, 304), (320, 695), (695, 320), (478, 220)] {
            ui.aspect = w as f32 / h as f32;
            let v = ui.render(&mut Canvas::new(w, h, 1.), &lang);
            assert!(v.targets.is_empty());
            assert_eq!(v.screen, Some(Box2(0., 0., w as f32, h as f32)));
        }
    }
    #[test]
    fn narrow_details_and_complete_dock_remain_accessible() {
        let mut ui = demo();
        ui.mode = Mode::Live;
        ui.keyboard = true;
        ui.expanded = true;
        let lang = Catalog::load("en");
        for side in [true, false] {
            ui.side = side;
            for details in [true, false] {
                ui.details = details;
                let v = ui.render(&mut Canvas::new(365, 595, 1.), &lang);
                for a in [
                    Action::Tools,
                    Action::Shot,
                    Action::Details,
                    Action::Stop,
                    Action::Home,
                    Action::Back,
                    Action::Switcher,
                    Action::Controls,
                    Action::Alerts,
                    Action::More,
                    Action::Record(true),
                    Action::Up,
                    Action::Down,
                    Action::Lock,
                    Action::Keyboard,
                    Action::Pin,
                    Action::Float,
                    Action::Dock,
                ] {
                    let (r, _) = v.targets.iter().find(|(_, item)| *item == a).unwrap();
                    assert_eq!(v.hit(r.0 + r.2 * 0.5, r.1 + r.3 * 0.5), Some(a));
                    assert!(r.0 >= 0. && r.1 >= 0. && r.0 + r.2 <= 365. && r.1 + r.3 <= 595.);
                }
                if details {
                    assert!(v.screen.unwrap().1 > 103.);
                }
            }
        }
    }
    #[test]
    fn more_keeps_buttons_in_place_and_outside_the_phone_at_every_scale() {
        use Action::*;
        let lang = Catalog::load("en");
        let mut u = demo();
        u.mode = Mode::Live;
        for (w, h, scale) in [
            (365, 595, 1.),
            (448, 595, 1.),
            (519, 602, 1.),
            (520, 651, 1.),
            (500, 850, 1.25),
            (1140, 900, 1.5),
            (2032, 1508, 2.),
        ] {
            for side in [true, false] {
                u.side = side;
                u.aspect = if side { 0.46 } else { 2.17 };
                let render = |u: &Ui| u.render(&mut Canvas::new(w, h, scale), &lang);
                u.expanded = false;
                let closed = render(&u);
                u.expanded = true;
                let open = render(&u);
                let get = |v: &crate::ui::View, id| {
                    v.targets.iter().find(|(_, a)| *a == id).map(|(r, _)| *r)
                };
                for id in [
                    Back,
                    Home,
                    Switcher,
                    Controls,
                    Alerts,
                    More,
                    FitWindow,
                    Fullscreen,
                    Pin,
                    Shot,
                    Record(true),
                    Tools,
                    Stop,
                ] {
                    let r = get(&closed, id).unwrap();
                    assert_eq!(get(&open, id), Some(r), "{id:?}");
                }
                for id in [Down, Up, Lock, Keyboard, Dock] {
                    assert!(get(&closed, id).is_none() && get(&open, id).is_some());
                }
                // Workspace has a dedicated Float control even before opening More.
                assert!(get(&open, Float).is_some());
                if let Some(button) = get(&closed, Float) {
                    assert_eq!(get(&open, Float), Some(button));
                }
                for v in [&closed, &open] {
                    for (idx, &(r, a)) in v.targets.iter().enumerate() {
                        let separate = |s: Box2| {
                            r.0 + r.2 <= s.0
                                || s.0 + s.2 <= r.0
                                || r.1 + r.3 <= s.1
                                || s.1 + s.3 <= r.1
                        };
                        assert!(separate(v.screen.unwrap()), "{a:?}");
                        assert!(
                            r.0 >= 0.
                                && r.1 >= 0.
                                && r.0 + r.2 <= w as f32 / scale
                                && r.1 + r.3 <= h as f32 / scale
                        );
                        assert_eq!(v.hit(r.0 + r.2 / 2., r.1 + r.3 / 2.), Some(a));
                        for &(other, b) in &v.targets[..idx] {
                            assert!(separate(other), "{a:?} {r:?} overlaps {b:?} {other:?}");
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn viewer_is_stable_during_toasts_and_ignores_diagnostic_samples() {
        let lang = Catalog::load("en");
        for w in [365, 448, 536, 920] {
            let mut u = demo();
            u.mode = Mode::Live;
            u.aspect = 0.46;
            let render = |u: &Ui| {
                let mut c = Canvas::new(w, 641, 1.);
                let v = u.render(&mut c, &lang);
                (v, c.p)
            };
            let (initial, pixels) = render(&u);
            u.reply_ms = Some(177);
            u.quality = Some(devicesteer_core::StreamQuality {
                fps: 59.1,
                lost: 12,
                jitter_ms: Some(55.),
                window_secs: 4.,
            });
            assert!(render(&u).1.data() == pixels.data());
            if w >= 448 {
                for action in [
                    Action::FitWindow,
                    Action::Float,
                    Action::LinkPanel,
                    Action::AudioPanel,
                    Action::KeyTarget,
                    Action::Quick,
                    Action::Study,
                    Action::Share,
                ] {
                    assert!(
                        initial.targets.iter().any(|&(_, a)| a == action),
                        "{action:?}"
                    );
                }
                u.toast = "Choose the laptop receiver in Control Center".into();
                let (with_toast, _) = render(&u);
                assert_eq!(initial.screen, with_toast.screen);
                assert_eq!(initial.targets, with_toast.targets);
            }
        }
    }

    #[test]
    fn quality_uses_loss_and_jitter_independently_of_idle_fps() {
        let mut u = demo();
        u.mode = Mode::Live;
        let mut q = devicesteer_core::StreamQuality {
            fps: 0.5,
            lost: 0,
            jitter_ms: Some(3.),
            window_secs: 4.,
        };
        assert_eq!(u.link_health(), ("Waiting", false));
        u.quality = Some(q);
        assert_eq!(u.link_health(), ("Stable", false));
        q.jitter_ms = Some(24.);
        u.quality = Some(q);
        assert_eq!(u.link_health(), ("Uneven", true));
        q.lost = 1;
        u.quality = Some(q);
        assert_eq!(u.link_health(), ("Packet loss", true));
        u.paused = true;
        assert_eq!(u.link_health(), ("Recovering", true));
    }
    #[test]
    fn quick_access_survives_both_themes_and_the_smallest_window() {
        let mut u = demo();
        u.mode = Mode::Live;
        u.output_status = "BT disconnected";
        u.details = true;
        u.stats = "CPU 1%".into();
        u.exported = Some("sample.png".into());
        let mut previous = None;
        for light in [false, true] {
            crate::draw::set_light(light);
            for locale in [
                "en", "it", "es", "de", "fr", "pt-BR", "ja", "ko", "zh-Hant", "zh-Hans",
            ] {
                let lang = Catalog::load(locale);
                for side in [true, false] {
                    for expanded in [true, false] {
                        u.side = side;
                        u.expanded = expanded;
                        let mut c = Canvas::new(365, 595, 1.);
                        let view = u.render(&mut c, &lang);
                        let screen = view.screen.unwrap();
                        for id in [Action::Quick, Action::LinkPanel, Action::AudioPanel] {
                            let (b, _) = view.targets.iter().find(|(_, a)| *a == id).unwrap();
                            assert_eq!(view.hit(b.0 + b.2 / 2., b.1 + b.3 / 2.), Some(id));
                            assert!(b.0 >= 0. && b.0 + b.2 <= 365. && b.1 + b.3 < screen.1);
                        }
                        if locale == "en" && !side && !expanded {
                            let px = c.p.pixels()[0];
                            if let Some(old) = previous {
                                assert_ne!(old, px);
                            }
                            previous = Some(px);
                        }
                    }
                }
            }
        }
        crate::draw::set_light(false);
    }

    #[test]
    fn stale_record_clicks_and_unavailable_phone_actions_are_ignored() {
        use Action::*;
        let mut u = demo();
        u.mode = Mode::Live;
        assert!(u.can_activate(Record(true)) && !u.can_activate(Record(false)));
        u.recording = true;
        assert!(!u.can_activate(Record(true)) && u.can_activate(Record(false)));
        u.expanded = true;
        let lang = Catalog::load("en");
        for paused in [false, true] {
            u.paused = paused;
            u.locked = !paused;
            let view = u.render(&mut Canvas::new(365, 595, 1.), &lang);
            let visible = |id| view.targets.iter().any(|(_, a)| *a == id);
            assert!(visible(Record(false)) && visible(More) && visible(Float) && visible(Tools));
            assert_eq!(visible(Lock), !paused);
            for id in [
                Shot,
                Record(true),
                Back,
                Home,
                Switcher,
                Controls,
                Alerts,
                Up,
                Down,
                Keyboard,
            ] {
                assert!(!visible(id) && !u.can_activate(id));
            }
            u.recording = false;
            assert!(!u.can_activate(Record(true)) && !u.can_activate(Record(false)));
            u.recording = true;
        }
    }
    #[test]
    fn live_controls_do_not_cover_screen() {
        let mut ui = demo();
        ui.mode = Mode::Live;
        let lang = Catalog::load("en");
        for (w, h, scale, side) in [
            (365, 595, 1., true),
            (1016, 754, 1., true),
            (1300, 940, 1.5, false),
            (400, 790, 1., false),
            (760, 595, 1., true),
        ] {
            ui.side = side;
            for ratio in [0.46, 2.17] {
                ui.aspect = ratio;
                let view = ui.render(&mut Canvas::new(w, h, scale), &lang);
                let Box2(x, y, a, b) = view.screen.unwrap();
                assert!(
                    x >= 0. && y >= 65. && x + a <= w as f32 / scale && y + b <= h as f32 / scale
                );
                for &(r, action) in &view.targets {
                    assert!(
                        r.0 >= 0.
                            && r.1 >= 0.
                            && r.0 + r.2 <= w as f32 / scale
                            && r.1 + r.3 <= h as f32 / scale,
                        "{action:?} {r:?}"
                    );
                    assert!(
                        r.0 + r.2 <= x || r.0 >= x + a || r.1 + r.3 <= y || r.1 >= y + b,
                        "{action:?} {r:?}"
                    );
                    assert_eq!(view.hit(r.0 + r.2 / 2., r.1 + r.3 / 2.), Some(action));
                }
                assert!(view.targets.iter().any(|(_, a)| *a == Action::Stop));
            }
        }
    }
    #[test]
    fn setup_and_pairing_gate_control() {
        let lang = Catalog::load("en");
        let mut ui = demo();
        for mode in [
            Mode::Idle,
            Mode::List,
            Mode::Pair,
            Mode::Starting,
            Mode::Setup,
            Mode::Error,
            Mode::Closing,
        ] {
            ui.mode = mode;
            ui.devices[0].setup = Some(SetupStep::Trust);
            let v = ui.render(&mut Canvas::new(790, 600, 1.), &lang);
            assert!(v.screen.is_none());
            assert_eq!(
                v.targets.iter().any(|(_, a)| *a == Action::View),
                mode == Mode::Idle
            );
            assert!(!v.targets.iter().any(|(_, a)| *a == Action::Home));
        }
    }
    #[test]
    fn decoder_choice_is_available_after_a_failed_connection() {
        let mut ui = demo();
        ui.mode = Mode::Error;
        for (idx, expected) in [
            Playback::Auto,
            Playback::Cpu,
            Playback::Windows,
            Playback::Auto,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(ui.backend, expected);
            let width = if idx % 2 == 0 { 395 } else { 1024 };
            let v = ui.render(&mut Canvas::new(width, 640, 1.), &Catalog::load("en"));
            let (target, _) = v
                .targets
                .iter()
                .find(|(_, a)| *a == Action::Decoder)
                .unwrap();
            assert_eq!(v.hit(target.0 + 10., target.1 + 12.), Some(Action::Decoder));
            ui.backend = ui.backend.next();
        }
        ui.mode = Mode::Live;
        ui.live_codec = Some("HEVC · CPU");
        let v = ui.render(&mut Canvas::new(395, 640, 1.), &Catalog::load("en"));
        assert!(!v.targets.iter().any(|(_, a)| *a == Action::Decoder));
    }
    #[test]
    fn private_and_recovery_controls_fit_the_smallest_window() {
        let mut ui = demo();
        ui.private = Some(std::net::Ipv4Addr::new(172, 20, 10, 1));
        let lang = Catalog::load("en");
        for mode in [Mode::Idle, Mode::Error, Mode::Live] {
            ui.mode = mode;
            ui.stats = "CPU 1.2% · 178 MiB".into();
            ui.details = true;
            ui.locked = true;
            ui.recording = true;
            for side in [true, false] {
                ui.side = side;
                let view = ui.render(&mut Canvas::new(365, 595, 1.), &lang);
                assert!(view.targets.iter().any(|(_, a)| *a == Action::Tools));
                for &(r, a) in &view.targets {
                    assert_eq!(view.hit(r.0 + r.2 / 2., r.1 + r.3 / 2.), Some(a));
                    assert!(
                        r.0 >= 0. && r.1 >= 0. && r.0 + r.2 <= 365. && r.1 + r.3 <= 595.,
                        "{a:?} {r:?}"
                    );
                    if let Some(Box2(x, y, w, h)) = view.screen {
                        assert!(
                            r.0 + r.2 <= x || r.0 >= x + w || r.1 + r.3 <= y || r.1 >= y + h,
                            "{a:?}"
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn exported_item_only_available_on_active_unlocked_screen() {
        let mut ui = demo();
        ui.exported = Some("Test.png".into());
        ui.stats = "CPU 1.2% · 178 MiB".into();
        let lang = Catalog::load("en");
        for side in [true, false] {
            ui.side = side;
            for (mode, locked, paused, show) in [
                (Mode::Idle, false, false, false),
                (Mode::Live, true, false, false),
                (Mode::Live, false, true, false),
                (Mode::Live, false, false, true),
            ] {
                ui.mode = mode;
                ui.locked = locked;
                ui.paused = paused;
                let view = ui.render(&mut Canvas::new(365, 595, 1.), &lang);
                assert_eq!(view.targets.iter().any(|(_, a)| *a == Action::Export), show);
                for &(r, a) in &view.targets {
                    assert_eq!(view.hit(r.0 + r.2 / 2., r.1 + r.3 / 2.), Some(a));
                    assert!(r.1 >= 0. && r.1 + r.3 <= 595., "{a:?} {r:?}");
                    if a == Action::Export {
                        assert!(r.1 + r.3 <= view.screen.unwrap().1);
                    }
                }
            }
        }
    }

    #[test]
    fn unsupported_phones_cannot_start() {
        let mut ui = demo();
        ui.devices[0].unsupported = Some("iOS 26".to_string());
        let v = ui.render(&mut Canvas::new(975, 640, 1.), &Catalog::load("en"));
        assert!(!v.targets.iter().any(|(_, a)| *a == Action::View));
    }
}
