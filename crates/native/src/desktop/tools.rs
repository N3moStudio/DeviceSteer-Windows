//! Native, keyboard-navigable popup. Never hold the app borrow during the menu
//! message loop. A command may only affect the session that opened the menu.
use super::*;
use crate::settings::finder::Section;
use crate::{capture::Command, preferences::Preset, shortcuts};
#[derive(Clone)]
pub(super) enum Tool {
    Settings,
    Privacy,
    Appearance(crate::preferences::Theme),
    RecordAudio,
    Tune,
    PhoneLink,
    Notices,
    Address,
    HotspotAddress,
    BluetoothSettings,
    WifiSettings,
    OutputMode(crate::preferences::Output),
    RetryRoute,
    RemoteDesktop,
    TestSound,
    Mixer,
    Audio,
    Bluetooth,
    Dim,
    ControlCenter,
    Notifications,
    Spotlight,
    Siri,
    SoftKeys,
    Zoom(f64),
    Capture(Command),
    Pin,
    StopMinimized,
    Float,
    Stats,
    DirectGpu,
    Gpu,
    Edge(usize),
    Rate(u32),
    Adaptive,
    AutoSize,
    CheckUpdates,
    AutoUpdates,
    Releases,
    Apply(Preset),
    BatteryCap,
    Fit,
    Swap(usize, usize),
    ResetKeys,
    Keys,
    Tray,
    Failover,
    Folder(bool),
    Auto,
    Wifi,
    Back,
    Apps,
    Reverse,
    Speed(u8),
    Decoder,
    Stop,
}

struct Menu(HMENU);
impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}
impl Menu {
    fn new() -> Result<Self> {
        unsafe { CreatePopupMenu().map(Self) }
    }
    fn sub(&self, title: &str) -> Result<HMENU> {
        Self::child(self.0, title)
    }
    fn child(parent: HMENU, title: &str) -> Result<HMENU> {
        let child = Self::new()?;
        unsafe {
            AppendMenuW(parent, MF_POPUP, child.0.0 as usize, &HSTRING::from(title))?;
        }
        let handle = child.0;
        std::mem::forget(child);
        Ok(handle)
    }
    fn separator(&self) -> Result<()> {
        unsafe { AppendMenuW(self.0, MF_SEPARATOR, 0, None) }
    }
}
struct Popup {
    menu: Menu,
    selected: Option<HMENU>,
    items: Vec<Tool>,
    position: POINT,
    session: (usize, usize, Mode),
}
impl App {
    pub(super) fn session_key(&self) -> (usize, usize, Mode) {
        (
            self.generation,
            self.epoch,
            if self.ui.mode == Mode::List {
                Mode::Idle
            } else {
                self.ui.mode
            },
        )
    }
    fn popup(&self, keys_only: bool, section: usize) -> Result<Popup> {
        let mut pos = POINT::default();
        unsafe {
            GetCursorPos(&mut pos)?;
        }
        if let Some((rect, _)) = self.view.targets.iter().find(|(_, a)| *a == Action::Tools) {
            pos = POINT {
                x: ((rect.0 + rect.2) * self.scale) as i32,
                y: ((rect.1 + rect.3) * self.scale) as i32,
            };
            unsafe {
                let _ = ClientToScreen(self.hwnd, &mut pos);
            }
        }
        let root = Menu::new()?;
        let m = root.0;
        let mut selected = None;
        let mut link = |menu, kind: Section| {
            if kind as usize == section {
                selected = Some(menu);
            }
        };
        let u = &self.ui;
        let p = &self.prefs;
        let t = |k: &str| self.lang.t(k);
        let mut items = Vec::new();
        let mut add =
            |menu: HMENU, item: Tool, text: &str, checked: bool, enabled: bool| -> Result<()> {
                items.push(item);
                let mut flags = MF_STRING;
                if checked {
                    flags |= MF_CHECKED;
                }
                if !enabled {
                    flags |= MF_GRAYED;
                }
                unsafe { AppendMenuW(menu, flags, items.len(), &HSTRING::from(text)) }
            };
        use Tool::*;
        if keys_only {
            add(
                m,
                ResetKeys,
                "Select a command, then its new key",
                false,
                false,
            )?;
            root.separator()?;
            for (command, label) in shortcuts::ACTIONS {
                let submenu =
                    root.sub(&format!("{}    ·    {}", label, p.shortcuts.label(command)))?;
                for vk in shortcuts::KEYS {
                    let used = p.shortcuts.resolve(vk);
                    let caption = shortcuts::ACTIONS
                        .iter()
                        .find(|(v, _)| *v == used)
                        .map_or("Available", |(_, label)| *label);
                    let text = format!("{}    ·    {}", shortcuts::key_name(vk), caption);
                    add(submenu, Swap(command, vk), &text, used == command, true)?;
                }
            }
            root.separator()?;
            add(m, ResetKeys, "Restore default keys", false, true)?;
            return Ok(Popup {
                menu: root,
                selected,
                items,
                position: pos,
                session: self.session_key(),
            });
        }
        // Also offer the viewer toggle in the fallback menu.
        // Keep both commands above the fold even on a small, high-DPI display.
        if u.live() {
            if u.floating {
                add(
                    m,
                    Float,
                    &format!("{}\tEsc", t("p6.showViewer")),
                    false,
                    true,
                )?;
            } else {
                add(m, Float, t("native.phoneOnly"), false, !u.audio_only)?;
            }
        }
        add(m, Pin, t("p4.pin"), floating::pinned(self.hwnd), true)?;
        add(m, Settings, t("bar.settings"), false, true)?;
        add(
            m,
            Privacy,
            "Hide mirror when switching apps",
            p.privacy,
            true,
        )?;
        add(m, Tray, "Minimize to system tray", p.tray, true)?;
        add(m, StopMinimized, t("native.eco"), p.stop_minimized, true)?;
        root.separator()?;
        let access = !u.locked && !u.paused;
        if u.live() {
            let input = access && !u.view_only && !u.audio_only;
            let controls = root.sub(t("p4.control"))?;
            link(controls, Section::Controls);
            add(controls, ControlCenter, t("p4.cc"), false, input)?;
            add(controls, Notifications, t("p4.notifications"), false, input)?;
            add(controls, Spotlight, "Spotlight", false, input)?;
            add(controls, Siri, "Siri", false, input)?;
            add(controls, SoftKeys, t("keyboard.software"), false, input)?;
            add(controls, Zoom(1.7), t("p4.zoomIn"), false, input)?;
            add(controls, Zoom(0.59), t("p4.zoomOut"), false, input)?;
            if section == Section::Controls as usize {
                add(controls, Dim, t("p4.dim"), self.dim, input || self.dim)?;
            }
            add(m, Dim, t("p4.dim"), self.dim, input || self.dim)?;
            let bt = self.bt.enabled();
            add(
                m,
                Audio,
                t("p6.mirror"),
                p.audio,
                !bt && (access || p.audio),
            )?;
            let label = if bt { "p6.disconnect" } else { "p6.bt" };
            add(m, Bluetooth, t(label), bt, bt || access)?;
            let clipboard = root.sub(t("p4.clipboard"))?;
            link(clipboard, Section::Clipboard);
            add(
                clipboard,
                Capture(Command::Export),
                t("p5.export"),
                false,
                access && !u.audio_only,
            )?;
            add(
                clipboard,
                Capture(Command::Send),
                t("p4.send"),
                false,
                input,
            )?;
            add(
                clipboard,
                Capture(Command::Receive),
                t("p4.receive"),
                false,
                access && !u.audio_only,
            )?;
            add(
                clipboard,
                Capture(Command::Sync(!self.sync)),
                t("p4.sync"),
                self.sync,
                input || self.sync,
            )?;
            root.separator()?;
            add(
                m,
                Capture(Command::Screenshot),
                t("p4.shot"),
                false,
                access && !u.audio_only,
            )?;
            let label = if u.recording { "p4.end" } else { "p4.record" };
            add(
                m,
                Capture(Command::Record(!u.recording)),
                t(label),
                u.recording,
                (access && !u.audio_only) || u.recording,
            )?;
        }
        let check = root.sub(t("p5.audioCheck"))?;
        let status = if self.bt.enabled() && !self.bt.pending() {
            Some("p6.btReady")
        } else {
            self.meter.as_ref().map(|m| m.key(Instant::now()))
        };
        if let Some(key) = status {
            unsafe {
                AppendMenuW(check, MF_STRING | MF_GRAYED, 0, &HSTRING::from(t(key)))?;
            }
        }
        add(check, TestSound, t("p5.test"), false, !self.testing_sound)?;
        add(check, Mixer, t("p5.mixer"), false, true)?;
        let links = root.sub(t("p5.link"))?;
        link(links, Section::Link);
        add(links, PhoneLink, t("p5.open"), false, true)?;
        add(links, Notices, t("p5.settings"), false, true)?;
        add(
            m,
            RecordAudio,
            t("p12.recordAudio"),
            p.record_audio,
            !u.recording,
        )?;
        add(m, Auto, t("p4.auto"), p.auto, true)?;
        root.separator()?;
        add(m, Keys, "Keyboard shortcuts…", false, true)?;
        let gestures = root.sub(t("p4.gestures"))?;
        link(gestures, Section::Gestures);
        add(gestures, Back, t("p4.back"), p.wheel.back, true)?;
        add(gestures, Apps, t("p4.apps"), p.wheel.switcher, true)?;
        add(gestures, Reverse, t("p4.reverse"), u.reversed, true)?;
        for (n, label) in ["0.5×", "0.75×", "1×", "1.5×", "2×"]
            .into_iter()
            .enumerate()
        {
            let speed = n as u8 + 1;
            add(gestures, Speed(speed), label, p.wheel.speed == speed, true)?;
        }
        let perf = root.sub(t("p4.perf"))?;
        link(perf, Section::Graphics);
        let can_set = (u.idle() || u.live()) && u.backend != Playback::Windows;
        add(perf, Stats, t("p4.stats"), p.stats, true)?;
        if !u.idle() && u.mode != Mode::List {
            add(
                perf,
                Decoder,
                "Stop viewing to change decoder or GPU mode",
                false,
                false,
            )?;
        }
        add(perf, Decoder, u.backend.label(), false, u.idle())?;
        let modes = Menu::child(perf, "Presets")?;
        for preset in Preset::ALL {
            add(
                modes,
                Apply(preset),
                preset.label(),
                preset.selected(p),
                can_set,
            )?;
        }
        add(
            perf,
            BatteryCap,
            "Limit Auto to 30 FPS on low battery",
            p.battery_cap,
            true,
        )?;
        let automatic = u.idle() && u.backend == Playback::Auto;
        add(
            perf,
            Tune,
            t("p12.tune"),
            p.tune_gpu && !p.direct && !p.processor,
            automatic && !p.direct && !p.processor,
        )?;
        add(perf, DirectGpu, t("p9.direct"), p.direct, automatic)?;
        add(
            perf,
            Gpu,
            t("p4.gpu"),
            p.processor || p.direct,
            automatic && !p.direct,
        )?;
        add(
            perf,
            AutoSize,
            "Preview size   ·   Auto",
            p.adaptive_size,
            can_set,
        )?;
        add(
            perf,
            Fit,
            "Preview size   ·   Fit window",
            p.fit && !p.adaptive_size,
            can_set,
        )?;
        for edge in [0, 1440, 960, 720] {
            let option = if edge == 0 {
                t("p4.native").to_owned()
            } else {
                format!("{edge} px")
            };
            add(
                perf,
                Edge(edge),
                &format!("{}   ·   {option}", t("p4.resolution")),
                !p.adaptive_size && !p.fit && p.edge == edge,
                can_set,
            )?;
        }
        add(perf, Adaptive, t("p10.adaptive"), p.adaptive, can_set)?;
        for fps in [15, 24, 30, 60, 0] {
            let option = if fps == 0 {
                t("p4.max").to_owned()
            } else {
                format!("{fps} FPS")
            };
            add(
                perf,
                Rate(fps),
                &format!("{}   ·   {option}", t("p4.fps")),
                !p.adaptive && p.fps == fps,
                can_set,
            )?;
        }
        let updates = root.sub(t("p10.updates"))?;
        if let Some(status) = self.update_label() {
            add(updates, CheckUpdates, &status, false, false)?;
        }
        add(
            updates,
            CheckUpdates,
            t("p10.check"),
            false,
            self.checking.is_none(),
        )?;
        add(updates, AutoUpdates, t("p10.auto"), p.updates, true)?;
        add(updates, Releases, t("p10.releases"), false, true)?;
        let files = root.sub("Open capture folder")?;
        add(files, Folder(true), "Recordings", false, true)?;
        add(files, Folder(false), "Screenshots", false, true)?;
        add(m, Wifi, t("p4.wifi"), p.wifi && !p.cable, !p.cable)?;
        add(
            m,
            Failover,
            "Switch USB / Wi-Fi on disconnect",
            p.failover || p.cable,
            u.idle() && !p.cable,
        )?;
        if u.idle() {
            add(m, Address, t("p4.address"), false, true)?;
            add(m, RemoteDesktop, t("p4.desktop"), false, true)?;
        }
        if u.live() {
            let hint = if u.floating || u.keyboard || u.fullscreen || u.audio_only {
                ""
            } else {
                "\tEsc"
            };
            add(
                m,
                Stop,
                &format!("{}{hint}", t("session.stop")),
                false,
                true,
            )?;
        }
        Ok(Popup {
            menu: root,
            selected,
            items,
            position: pos,
            session: self.session_key(),
        })
    }
    fn apply_output(&mut self, mode: crate::preferences::Output) {
        use crate::preferences::Output;
        if mode != Output::Phone && (self.ui.paused || self.ui.locked) {
            return;
        }
        if mode == Output::Copy && !self.ui.live() {
            return;
        }
        if mode != Output::Laptop {
            bluetooth::disconnect(self);
        }
        let copying = self.prefs.audio || self.meter.is_some();
        self.prefs.set_output(mode);
        if self.ui.live() {
            self.audio_tried = true;
            if copying || mode == Output::Copy {
                self.send(Input::Audio(mode == Output::Copy));
            }
            if mode == Output::Laptop {
                bluetooth::reconnect(self);
            }
        }
    }
    pub(super) fn run_tool(&mut self, tool: Tool) {
        use Tool::*;
        match tool {
            Settings => self.activate(Action::Tools),
            Privacy => {
                self.prefs.privacy = !self.prefs.privacy;
                self.refresh_privacy();
            }
            Appearance(t) => {
                self.prefs.theme = t;
                self.follow_theme();
            }
            RecordAudio => {
                if !self.ui.recording {
                    self.prefs.record_audio = !self.prefs.record_audio;
                }
            }
            Tune => self.prefs.tune_gpu = !self.prefs.tune_gpu,
            PhoneLink => {
                if !sharing::shell(
                    self.hwnd,
                    w!("shell:AppsFolder\\Microsoft.YourPhone_8wekyb3d8bbwe!App"),
                ) && !sharing::shell(self.hwnd, w!("ms-settings:mobile-devices"))
                {
                    self.note(self.lang.t("p4.failed").into());
                }
            }
            Notices => {
                if !sharing::shell(self.hwnd, w!("ms-settings:notifications")) {
                    self.note(self.lang.t("p4.failed").into());
                }
            }
            Address | HotspotAddress => unsafe {
                let is_hotspot = usize::from(matches!(tool, HotspotAddress));
                let _ = PostMessageW(Some(self.hwnd), ADDRESS, WPARAM(is_hotspot), LPARAM(0));
            },
            WifiSettings | BluetoothSettings => {
                let uri = if matches!(tool, WifiSettings) {
                    w!("ms-settings:network-wifi")
                } else {
                    w!("ms-settings:bluetooth")
                };
                if !sharing::shell(self.hwnd, uri) {
                    self.note(self.lang.t("p4.failed").into());
                }
            }
            RemoteDesktop => {
                if open_desktop().is_none() {
                    self.note(self.lang.t("p4.failed").to_owned());
                }
            }
            Pin => self.toggle_pin(),
            StopMinimized => {
                self.prefs.stop_minimized = !self.prefs.stop_minimized;
                self.ui.stop_minimized = self.prefs.stop_minimized;
            }
            Float => self.activate(Action::Float),
            Stop => self.stop(),
            Dim => self.send(Input::Dim(!self.dim)),
            TestSound => {
                if self.testing_sound {
                    return;
                }
                let hwnd = self.hwnd.0 as usize;
                self.tone_result = None;
                self.testing_sound = std::thread::Builder::new()
                    .spawn(move || {
                        let ok = crate::audio::test_output().is_ok();
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(hwnd as _)),
                                SPEAKERS,
                                WPARAM(usize::from(ok)),
                                LPARAM(0),
                            );
                        }
                    })
                    .is_ok();
                if !self.testing_sound {
                    self.tone_result = Some(false);
                    self.note(self.lang.t("p5.output").into());
                }
            }
            Mixer => {
                if !sharing::shell(self.hwnd, w!("ms-settings:apps-volume")) {
                    self.note(self.lang.t("p4.failed").into());
                }
            }
            Bluetooth if self.bt.enabled() => self.apply_output(crate::preferences::Output::Phone),
            Bluetooth => bluetooth::toggle(self),
            RetryRoute => bluetooth::reconnect(self),
            OutputMode(mode) => self.apply_output(mode),
            Audio => self.apply_output(if self.prefs.audio {
                crate::preferences::Output::Phone
            } else {
                crate::preferences::Output::Copy
            }),
            ControlCenter => self.activate(Action::Controls),
            Notifications => self.activate(Action::Alerts),
            Spotlight => self.send(Input::Spotlight),
            Siri => self.send(Input::Siri),
            SoftKeys => {
                self.arm();
                self.send(Input::Button(Button::Eject));
            }
            Zoom(f) => {
                if let Some(d) = &self.display {
                    let (x, y) = d.size();
                    self.send(Input::Pinch((x / 2., y / 2.), f));
                }
            }
            Capture(command) => {
                // A failed new export must not leave the last photo offered for drag.
                if matches!(command, Command::Export) {
                    self.ui.exported = None;
                }
                self.send(Input::Capture(command));
            }
            Stats => {
                self.prefs.stats = !self.prefs.stats;
                self.reset_stats();
            }
            DirectGpu => self.prefs.direct = !self.prefs.direct,
            Gpu => self.prefs.processor = !self.prefs.processor,
            AutoSize => {
                self.prefs.adaptive_size = true;
            }
            Edge(n) => {
                self.prefs.adaptive_size = false;
                self.prefs.fit = false;
                self.prefs.edge = n;
            }
            Rate(n) => {
                self.prefs.adaptive = false;
                self.prefs.fps = n;
            }
            Adaptive => {
                self.prefs.adaptive = !self.prefs.adaptive;
                self.prefs.fps = 0;
            }
            CheckUpdates => self.check_updates(true),
            AutoUpdates => {
                self.prefs.updates = !self.prefs.updates;
                self.offer_on_idle = false;
            }
            Releases => {
                let uri = HSTRING::from(crate::updates::RELEASES);
                if !sharing::shell(self.hwnd, windows::core::PCWSTR(uri.as_ptr())) {
                    self.note(self.lang.t("p4.failed").into());
                }
            }
            BatteryCap => self.prefs.battery_cap = !self.prefs.battery_cap,
            Apply(preset) => {
                preset.apply(&mut self.prefs);
            }
            Fit => {
                self.prefs.adaptive_size = false;
                self.prefs.fit = true;
            }
            Failover => self.prefs.failover = !self.prefs.failover,
            Tray => self.prefs.tray = !self.prefs.tray,
            Swap(command, vk) => {
                self.prefs.shortcuts.assign(command, vk);
            }
            ResetKeys => self.prefs.shortcuts = Default::default(),
            Keys => unsafe {
                let _ = PostMessageW(Some(self.hwnd), KEYS_MENU, WPARAM(0), LPARAM(0));
            },
            Folder(video) => {
                let opened = crate::capture::folder(video).is_ok_and(|path| {
                    let arg = HSTRING::from(path.as_os_str());
                    sharing::shell(self.hwnd, windows::core::PCWSTR(arg.as_ptr()))
                });
                if !opened {
                    self.note(self.lang.t("p4.failed").into());
                }
            }
            Auto => self.prefs.auto = !self.prefs.auto,
            Wifi => self.prefs.wifi = !self.prefs.wifi,
            Decoder => self.activate(Action::Decoder),
            Back => self.prefs.wheel.back = !self.prefs.wheel.back,
            Apps => self.prefs.wheel.switcher = !self.prefs.wheel.switcher,
            Reverse => self.ui.reversed = !self.ui.reversed,
            Speed(n) => self.prefs.wheel.speed = n,
        }
        self.update_pacing();
        panel::refresh();
        self.pan = Pan::default();
        self.save();
        self.redraw();
    }
}
pub(super) fn show(hwnd: HWND) {
    menu(hwnd, false)
}
pub(super) fn menu(hwnd: HWND, keys_only: bool) {
    open_menu(hwnd, keys_only, 0)
}
pub(super) fn show_section(hwnd: HWND, section: usize) {
    open_menu(hwnd, false, section)
}
fn open_menu(hwnd: HWND, keys_only: bool, section: usize) {
    let Some(popup) = APP.with(|slot| {
        let guard = slot.try_borrow().ok()?;
        let app = guard.as_ref()?;
        if !app.ui.tools_available() {
            return None;
        }
        app.popup(keys_only, section).ok()
    }) else {
        return;
    };
    if section != 0 && popup.selected.is_none() {
        APP.with_borrow_mut(|s| {
            if let Some(a) = s {
                a.note("View your iPhone to use these tools.".into())
            }
        });
        return;
    }
    let pt = popup.position;
    let choice = unsafe {
        TrackPopupMenu(
            popup.selected.unwrap_or(popup.menu.0),
            TPM_RETURNCMD | TPM_RIGHTALIGN | TPM_NONOTIFY,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        )
    }
    .0;
    if choice > 0
        && let Some(item) = popup.items.get(choice as usize - 1)
    {
        APP.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut()
                && let Some(app) = guard.as_mut()
                && popup.session == app.session_key()
            {
                app.run_tool(item.clone());
            }
        });
    }
}

// User-initiated launcher only. Windows owns the connection dialog and credentials.
// Never pass a host, prompt for credentials here or change inbound access settings.
fn open_desktop() -> Option<()> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut path = [0u16; 512];
    let len = unsafe { GetSystemDirectoryW(Some(&mut path)) } as usize;
    if len == 0 || len >= path.len() {
        return None;
    }
    let executable = PathBuf::from(OsString::from_wide(&path[..len])).join("mstsc.exe");
    std::process::Command::new(executable)
        .spawn()
        .ok()
        .map(|_| ())
}
