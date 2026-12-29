//! Offline screenshot fixtures. Excluded from the Windows application.
use crate::{draw::*, layout::Box2, ui::*};
use devicesteer_core::{DeviceInfo, Transport};
fn calculator(c: &mut Canvas, Box2(x, y, w, h): Box2) {
    let m = w / 4.;
    c.rect(Box2(x, y, w, h), 0., 0x030304);
    c.text(x + w * 0.086, y + 0.091 * w, "9:41", w * 0.046, WHITE, true);
    c.rect(
        Box2(x + w * 0.805, y + w * 0.07, w * 0.09, w * 0.038),
        3.,
        0xd5dbdd,
    );
    for i in 0..4 {
        let a = i as f32;
        c.rect(
            Box2(
                x + w * (0.73 + a * 0.014),
                y + w * (0.093 - a * 0.008),
                w * 0.009,
                w * (0.014 + a * 0.008),
            ),
            1.,
            WHITE,
        );
    }
    c.circle(x + w * 0.108, y + w * 0.26, w * 0.068, 0x29292c, 0.);
    c.circle(x + w * 0.108, y + w * 0.26, w * 0.033, WHITE, 1.4);
    c.line(
        &[
            (x + w * 0.108, y + w * 0.241),
            (x + w * 0.108, y + w * 0.26),
            (x + w * 0.126, y + w * 0.274),
        ],
        WHITE,
        1.3,
    );
    let previous = "247 × 18%";
    c.text(
        x + w * 0.92 - c.width(previous, w * 0.076, false),
        y + h - 6.26 * m,
        previous,
        w * 0.076,
        0x9d9da2,
        false,
    );
    let num = "44.46";
    c.text(
        x + w * 0.936 - c.width(num, w * 0.206, false),
        y + h - 5.57 * m,
        num,
        w * 0.206,
        WHITE,
        false,
    );
    for (i, k) in [
        "AC", "±", "%", "÷", "7", "8", "9", "×", "4", "5", "6", "−", "1", "2", "3", "+", "⌗", "0",
        ".", "=",
    ]
    .into_iter()
    .enumerate()
    {
        let a = i % 4;
        let b = i / 4;
        let ox = x + w * 0.151 + a as f32 * m * 0.93;
        let oy = y + h - m * (4.55 - b as f32 * 0.929);
        c.circle(
            ox,
            oy,
            m * 0.413,
            if a == 3 {
                0xff9f0a
            } else if b == 0 {
                0x626266
            } else {
                0x2a2a2c
            },
            0.,
        );
        if i == 16 {
            c.rect(Box2(ox - 9., oy - 11., 18., 22.), 4., WHITE);
            c.rect(Box2(ox - 7.5, oy - 9.5, 15., 19.), 3., 0x2a2a2c);
            c.rect(Box2(ox - 5., oy - 7., 10., 4.), 1., WHITE);
            for dx in [-4., 0., 4.] {
                for dy in [1., 5.] {
                    c.circle(ox + dx, oy + dy, 1., WHITE, 0.);
                }
            }
        } else {
            c.center(
                ox,
                oy,
                k,
                if i == 0 {
                    m * 0.29
                } else if a == 3 {
                    m * 0.47
                } else {
                    m * 0.363
                },
                0xffffff,
                false,
            );
        }
    }
    c.rect(
        Box2(x + w * 0.32, y + h - 0.045 * w, w * 0.36, w * 0.012),
        3.,
        WHITE,
    );
}
pub fn demo() -> Ui {
    let dev = DeviceInfo {
        udid: String::new(),
        transports: vec![Transport::Wifi],
        name: Some("iPhone 17 Pro Max".into()),
        product_type: None,
        model_name: Some("iPhone 17 Pro Max".into()),
        device_class: None,
        os_version: Some("27.2".into()),
        build_version: None,
        setup: None,
        unsupported: None,
        error: None,
    };
    Ui {
        devices: vec![dev],
        wifi_saved: vec![String::new()],
        aspect: 1320. / 2868.,
        ..Default::default()
    }
}
pub fn run() {
    let root = std::env::args().nth(1).unwrap_or_else(|| ".".to_string());
    std::fs::create_dir_all(&root).expect("Create screenshot directory");
    let lang = Catalog::load("en");
    settings_panels(&root);
    let mut cover = Canvas::new(378, 792, 1.);
    privacy_card(&mut cover, false);
    cover
        .p
        .save_png(format!("{root}/Rust-privacy.png"))
        .unwrap();
    for kind in [
        "work",
        "work-dark",
        "work-passcode",
        "passcode-ready",
        "work-typing",
        "work-more",
        "work-compact",
        "work-landscape",
        "ready",
        "recovery",
        "recovery-dark",
        "live",
        "oled",
        "audio-only",
        "light",
        "pair",
        "pair-wait",
        "pair-interrupted",
        "retry-saved",
        "cached",
        "returning",
        "compact",
        "more",
        "custom",
        "view-only",
        "recording",
        "phone",
        "wide",
        "transfer",
        "offline",
        "refresh",
        "empty",
        "waiting",
        "unreadable",
        "usb",
    ] {
        let mut ui = demo();
        let (w, h) = match kind {
            "waiting" => {
                ui.mode = Mode::Starting;
                ui.waiting_wifi = true;
                (365, 595)
            }
            "usb" => {
                ui.devices[0].transports = vec![Transport::Usb];
                (365, 595)
            }
            "unreadable" => {
                ui.devices.clear();
                ui.wifi_saved.clear();
                ui.wifi_unreadable = true;
                (365, 595)
            }
            "retry-saved" | "cached" | "returning" => {
                ui.devices[0].udid = "example".into();
                ui.wifi_saved = vec!["example".into()];
                if kind == "retry-saved" {
                    ui.mode = Mode::Error;
                    ui.last_failure = Some(devicesteer_core::ConnectionDiagnostic::PairingRejected);
                } else {
                    ui.devices[0].transports.clear();
                    if kind == "cached" {
                        ui.mode = Mode::List;
                    } else {
                        ui.return_to = Some("example".into());
                    }
                }
                (365, 595)
            }
            "pair-interrupted" => {
                ui.mode = Mode::Error;
                ui.devices.clear();
                ui.wifi_saved.clear();
                ui.last_failure =
                    Some(devicesteer_core::ConnectionDiagnostic::PairingCodeInterrupted);
                (365, 595)
            }
            "pair-wait" => {
                ui.mode = Mode::Pair;
                ui.devices.clear();
                ui.detail = "Waiting for iPhone".into();
                (365, 595)
            }
            "pair" => {
                ui.mode = Mode::Pair;
                ui.devices.clear();
                ui.pin = "381704".to_owned();
                ui.pin_until =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(122));
                (378, 792)
            }
            "recovery" | "recovery-dark" => {
                ui.recovery_offer = Some(RecoveryOffer::default());
                if kind == "recovery" {
                    ui.devices[0].transports = vec![Transport::Usb];
                    (365, 595)
                } else {
                    (1016, 754)
                }
            }
            "ready" => (378, 792),
            "empty" => {
                ui.devices.clear();
                (365, 595)
            }
            "refresh" => {
                ui.devices.clear();
                ui.mode = Mode::List;
                ui.phase = 0.82;
                (378, 792)
            }
            "offline" => {
                ui.devices[0].udid = "example".into();
                ui.wifi_saved = vec!["example".into()];
                ui.devices[0].transports.clear();
                (378, 792)
            }
            _ => {
                ui.mode = Mode::Live;
                if matches!(kind, "work-passcode" | "passcode-ready") {
                    ui.locked = true;
                    ui.confirmed_lock = true;
                    ui.connected = Some(Transport::Wifi);
                    if kind == "passcode-ready" {
                        ui.passcode = crate::passcode::Stage::Ready;
                    }
                }
                ui.pixels = Some((1320, 2868));
                ui.side = kind == "wide";
                ui.expanded = matches!(kind, "more" | "wide" | "compact");
                ui.recording = kind == "recording";
                if matches!(kind, "custom" | "view-only") {
                    ui.toolbar = Toolbar::read(&serde_json::json!([
                        "back", "home", "study", "share", "view"
                    ]));
                    ui.view_only = kind == "view-only";
                    ui.keyboard = !ui.view_only;
                }
                if kind == "transfer" {
                    ui.exported = Some("Photo.png".into());
                }
                ui.live_codec = Some("HEVC · D3D11");
                ui.output_status = "Receiver open";
                ui.reply_ms = Some(14);
                ui.quality = Some(devicesteer_core::StreamQuality {
                    fps: 60.,
                    lost: 0,
                    jitter_ms: Some(3.4),
                    window_secs: 4.,
                });
                ui.details = kind == "compact";
                ui.keyboard |= ui.details;
                ui.floating = kind == "phone";
                if kind.starts_with("work") {
                    ui.hidden = true;
                    ui.connected = Some(Transport::Usb);
                    ui.expanded = kind == "work-more";
                    ui.keyboard = kind == "work-typing";
                    ui.output_status = "Receiver open";
                    match kind {
                        "work-compact" => (450, 595),
                        "work-landscape" => {
                            ui.aspect = 2868. / 1320.;
                            (1140, 618)
                        }
                        "work-dark" => (610, 808),
                        _ => (536, 641),
                    }
                } else if ui.floating {
                    (254, 550)
                } else if ui.side {
                    (1016, 754)
                } else {
                    (378, 792)
                }
            }
        };
        if ui.live() {
            ui.battery = Some(devicesteer_core::PhoneBattery {
                percent: 78,
                charging: Some(true),
            });
        }
        ui.audio_only = kind == "audio-only";
        set_accent(if kind == "oled" { 2 } else { 0 }, kind == "oled");
        set_light(
            matches!(kind, "light" | "recovery") || kind.starts_with("work") && kind != "work-dark",
        );
        let mut c = Canvas::new(w, h, 1.);
        let v = ui.render(&mut c, &lang);
        set_light(false);
        set_accent(0, false);
        if let Some(r) = v.screen {
            let backing = c.p.clone();
            if ui.locked {
                c.rect(r, 0., 0x262536);
                c.center(
                    r.0 + r.2 / 2.,
                    r.1 + r.3 * 0.30,
                    "Enter Passcode",
                    14.,
                    WHITE,
                    true,
                );
                for i in 0..6 {
                    c.rect(
                        Box2(
                            r.0 + r.2 / 2. - 43. + i as f32 * 16.,
                            r.1 + r.3 * 0.36,
                            6.,
                            6.,
                        ),
                        3.,
                        WHITE,
                    );
                    c.rect(
                        Box2(
                            r.0 + r.2 / 2. - 42. + i as f32 * 16.,
                            r.1 + r.3 * 0.36 + 1.,
                            4.,
                            4.,
                        ),
                        2.,
                        0x262536,
                    );
                }
            } else {
                calculator(&mut c, r);
            }
            if !ui.floating {
                let radius = r.2.min(r.3) * 0.077;
                for (idx, pixel) in c.p.pixels_mut().iter_mut().enumerate() {
                    let x = (idx as u32 % w) as f32 + 0.5 - r.0;
                    let y = (idx as u32 / w) as f32 + 0.5 - r.1;
                    let dx = (radius - x.min(r.2 - x)).max(0.);
                    let dy = (radius - y.min(r.3 - y)).max(0.);
                    if dx * dx + dy * dy > radius * radius {
                        *pixel = backing.pixels()[idx];
                    }
                }
            }
        }
        if ui.floating {
            // Preview the rounded Win32 region used by the borderless HWND.
            let radius = w.min(h) as f32 / 10.;
            for (idx, pixel) in c.p.pixels_mut().iter_mut().enumerate() {
                let (x, y) = ((idx as u32 % w) as f32 + 0.5, (idx as u32 / w) as f32 + 0.5);
                let dx = (radius - x.min(w as f32 - x)).max(0.);
                let dy = (radius - y.min(h as f32 - y)).max(0.);
                if dx * dx + dy * dy > radius * radius {
                    *pixel = tiny_skia::PremultipliedColorU8::TRANSPARENT;
                }
            }
        }
        c.p.save_png(format!("{root}/Rust-{kind}.png")).unwrap();
        if ui.floating {
            preview_float(&root, &c, "float-dark");
            set_light(true);
            preview_float(&root, &c, "float");
            set_light(false);
        }
    }
}

fn settings_panels(root: &str) {
    use crate::{preferences::Preferences, settings::*};
    let mut chart = Chart::default();
    for n in 0..46 {
        let t = n as f32;
        chart.push(
            Some(
                2.3 + 0.57 * (t * 0.58).sin()
                    + 0.4 * (t * 1.91).cos()
                    + if n == 20 { 1.7 } else { 0. },
            ),
            Some(132. + t * 1.05 + 8. * (t * 0.3).sin() + 2. * (t * 2.9).cos()),
            Some(59.8),
        );
    }
    chart.cap = Some(60);
    for (name, page) in [
        ("quick", Page::Quick),
        ("workspace", Page::Workspace),
        ("advice", Page::Performance),
        ("customize", Page::Everyday),
        ("guide", Page::Guide(0)),
        ("guide2", Page::Guide(1)),
        ("guide3", Page::Guide(2)),
        ("search", Page::Search),
        ("light", Page::Quick),
        ("updates", Page::Updates),
        ("performance", Page::Performance),
        ("sound", Page::Sound),
        ("audio", Page::Audio),
        ("hotspot", Page::Hotspot),
        ("connection", Page::Connection),
        ("pairings", Page::Pairings),
        ("offline", Page::Connection),
        ("general", Page::General),
    ] {
        let mut ui = demo();
        let mut prefs = Preferences::read(&serde_json::Value::Null);
        if matches!(name, "offline" | "hotspot" | "pairings") {
            ui.devices[0].transports.clear();
        } else {
            ui.mode = Mode::Live;
            ui.connected = Some(Transport::Wifi);
            ui.live_codec = Some("HEVC · D3D11 VP");
            ui.local_delay = Some(8);
            ui.reply_ms = Some(14);
            ui.skipped = 12;
            prefs.record_audio = true;
            ui.quality = Some(devicesteer_core::StreamQuality {
                fps: 59.8,
                lost: 0,
                jitter_ms: Some(2.3),
                window_secs: 4.,
            });
            if page == Page::Sound {
                ui.recording = true;
                ui.recording_sound = true;
                ui.recording_bytes = 48234496;
                ui.recording_time = std::time::Duration::from_secs(87);
            }
        }
        if name == "workspace" {
            ui.battery = Some(devicesteer_core::PhoneBattery {
                percent: 78,
                charging: Some(true),
            });
            prefs.theme = crate::preferences::Theme::Black;
            prefs.accent = 2;
            prefs.corners = 2;
        }
        if name == "advice" {
            ui.can_apply = true;
            ui.recommendation = Some("Try Auto size with a 960 px ceiling.");
            ui.benchmark = "30 s  ·  56 fps  ·  4% CPU  ·  146 MiB".into();
            prefs.adaptive_size = true;
        }
        set_accent(prefs.accent, name == "workspace");
        set_light(name == "light");
        let mut c = Canvas::new((W * 1.5) as u32, (H * 1.5) as u32, 1.5);
        Panel {
            ui: &ui,
            prefs,
            speaker: crate::settings::SpeakerState {
                no_saved: true,
                ..Default::default()
            },
            page,
            focus: None,
            chart: &chart,
        }
        .paint(
            &mut c,
            &finder::Finder {
                query: "audio".into(),
                offset: 0,
            },
        );
        c.p.save_png(format!("{root}/Settings-{name}.png")).unwrap();
        set_light(false);
        set_accent(0, false);
    }
}

#[path = "desktop/toolbar/rail_style.rs"]
mod rail_style;

// The phone and its two side rails use separate windows on Windows.
// For this fixture, compose their independent renders on a neutral desktop at 125% scaling.
fn preview_float(root: &str, phone: &Canvas, kind: &str) {
    use rail_style::Rail;
    use tiny_skia::{Color, PixmapPaint, Transform};
    let pad = 20;
    let dpi = 1.25;
    let top = pad;
    let x = pad + phone.p.width() + (10_f32 * dpi).round() as u32;
    let width = (Rail::Navigation.width() * dpi).round() as u32;
    let mut desktop = Canvas::new(x + width + pad, phone.p.height() + top + pad, 1.);
    desktop.p.fill(Color::from_rgba8(229, 234, 242, 255));
    let mut place = |x: u32, y: u32, c: &Canvas| {
        desktop.p.draw_pixmap(
            x as i32,
            y as i32,
            c.p.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    };
    place(pad, top, phone);
    for rail in [Rail::Navigation, Rail::Tools] {
        let height = (rail.height() * dpi).round() as u32;
        let mut layer = Canvas::new(width, height, dpi);
        layer.p.fill(Color::TRANSPARENT);
        rail.paint(&mut layer, true, false, None);
        let y = match rail {
            Rail::Navigation => top,
            Rail::Tools => top + phone.p.height() - height,
        };
        place(x, y, &layer);
    }
    desktop
        .p
        .save_png(format!("{root}/Rust-{kind}.png"))
        .unwrap();
}
