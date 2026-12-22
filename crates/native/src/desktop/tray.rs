//! The shell icon belongs to the main HWND. Keep a usable taskbar button if
//! Explorer is unavailable, and never hold an App borrow through a shell call.
use super::*;
use std::cell::Cell;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETFOCUS,
    NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};

const CALLBACK: u32 = WM_APP + 60;
const REFRESH: u32 = WM_APP + 61;
const MINIMIZE: u32 = WM_APP + 62;
const ID: u32 = 1;
const KEY_SELECT: u32 = NIN_SELECT | 1;
const SHOW: i32 = 1;
const SETTINGS_ITEM: i32 = 2;
const RECONNECT: i32 = 3;
const STOP: i32 = 4;
const TO_TRAY: i32 = 5;
const EXIT: i32 = 6;
const FULL_VIEWER: i32 = 7;
const SHOW_RAILS: i32 = 8;
const HIDE_RAILS: i32 = 9;
const BRING_RAILS: i32 = 10;
thread_local! {
    static OWNER: Cell<Option<HWND>> = const { Cell::new(None) };
    static RESTART: Cell<u32> = const { Cell::new(0) };
    static SHELL_V4: Cell<Option<bool>> = const { Cell::new(None) };
    static HIDDEN: Cell<bool> = const { Cell::new(false) };
    static TIP: Cell<&'static str> = const { Cell::new("DeviceSteer") };
    static IN_MENU: Cell<bool> = const { Cell::new(false) };
}

fn tooltip(u: &Ui) -> &'static str {
    if u.recording && u.waiting_for_frame {
        "DeviceSteer · Waiting for recording"
    } else if u.recording {
        "DeviceSteer · Recording"
    } else if u.live() {
        "DeviceSteer · Viewing iPhone"
    } else if u.waiting_wifi {
        "DeviceSteer · Waiting for Wi-Fi"
    } else {
        "DeviceSteer"
    }
}

pub(super) fn sync(a: &App) {
    if OWNER.get() == Some(a.hwnd) {
        taskbar::sync(a);
        let tip = tooltip(&a.ui);
        if TIP.replace(tip) != tip {
            unsafe {
                let _ = PostMessageW(Some(a.hwnd), REFRESH, WPARAM(0), LPARAM(0));
            }
        }
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ID,
        ..Default::default()
    }
}

fn notify(hwnd: HWND, add: bool) -> bool {
    let mut icon = data(hwnd);
    icon.uFlags = NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP | NIF_ICON;
    icon.uCallbackMessage = CALLBACK;
    for (dst, src) in icon.szTip[..127].iter_mut().zip(TIP.get().encode_utf16()) {
        *dst = src;
    }
    unsafe {
        // Shared application icon. It must not be destroyed with the tray item.
        icon.hIcon = HICON(GetClassLongPtrW(hwnd, GCLP_HICON) as _);
        if (!add || !Shell_NotifyIconW(NIM_ADD, &icon).as_bool())
            && !Shell_NotifyIconW(NIM_MODIFY, &icon).as_bool()
        {
            SHELL_V4.set(None);
            if HIDDEN.replace(false) {
                let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
            }
            return false;
        }
        if add {
            icon.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            SHELL_V4.set(Some(Shell_NotifyIconW(NIM_SETVERSION, &icon).as_bool()));
        }
    }
    true
}

pub(super) fn install(hwnd: HWND) {
    OWNER.set(Some(hwnd));
    taskbar::install();
    RESTART.set(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    notify(hwnd, true);
}

pub(super) fn show(hwnd: HWND) {
    unsafe {
        HIDDEN.set(false);
        if IsIconic(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

fn minimize(hwnd: HWND) {
    // WM_SIZE is delivered mid-transition. Hide only after normal minimize
    // handling, and only if the user hasn't restored in the meantime.
    let enabled = APP.with(|slot| {
        let guard = slot.try_borrow().ok()?;
        let app = guard.as_ref()?;
        Some(app.minimized && app.prefs.tray && !app.exiting)
    });
    if enabled == Some(true)
        && RESTART.get() != 0
        && !HIDDEN.get()
        && unsafe { IsIconic(hwnd).as_bool() }
        && notify(hwnd, SHELL_V4.get().is_none())
        && unsafe { IsIconic(hwnd).as_bool() }
    {
        HIDDEN.set(true);
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn can_reconnect(u: &Ui) -> bool {
    u.idle()
        && u.recovery_offer.is_none()
        && u.private.is_none()
        && u.paired()
        && u.device()
            .is_some_and(|d| d.setup.is_none() && d.unsupported.is_none() && d.error.is_none())
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Snapshot {
    session: (usize, usize, Mode),
    selected: usize,
    reconnect: bool,
    auto: bool,
    tray: bool,
    settings: bool,
    phone_only: bool,
    show_rails: bool,
    hide_rails: bool,
    stop: bool,
}

impl Snapshot {
    fn from_app(a: &App) -> Self {
        Self {
            session: a.session_key(),
            selected: a.ui.selected,
            reconnect: can_reconnect(&a.ui) && a.worker.is_none(),
            auto: a.prefs.auto,
            tray: a.prefs.tray,
            settings: a.ui.tools_available(),
            phone_only: a.ui.live() && a.ui.floating,
            show_rails: a.ui.can_activate(Action::Sidebars) && toolbar::has_hidden(),
            hide_rails: a.ui.can_activate(Action::Sidebars) && toolbar::visible(),
            stop: matches!(a.ui.mode, Mode::Starting | Mode::Live | Mode::Pair),
        }
    }
}

fn menu(hwnd: HWND, pos: POINT, state: Snapshot) -> Result<i32> {
    unsafe {
        let menu = CreatePopupMenu()?;
        let add = |id: i32, label: &str, enabled: bool| {
            let mut flags = if enabled { MF_STRING } else { MF_GRAYED };
            if id == TO_TRAY && state.tray {
                flags |= MF_CHECKED;
            }
            AppendMenuW(menu, flags, id as usize, &HSTRING::from(label))
        };
        let built = (|| -> Result<()> {
            add(SHOW, "Show DeviceSteer", true)?;
            if state.phone_only {
                add(FULL_VIEWER, "Show full viewer", true)?;
            }
            if state.show_rails {
                add(SHOW_RAILS, "Show sidebars", true)?;
            }
            if state.hide_rails {
                add(HIDE_RAILS, "Hide sidebars", true)?;
                add(BRING_RAILS, "Bring sidebars here", true)?;
            }
            add(SETTINGS_ITEM, "Settings…", state.settings)?;
            AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
            add(
                RECONNECT,
                if state.auto {
                    "Reconnect saved iPhone and record"
                } else {
                    "Reconnect saved iPhone"
                },
                state.reconnect,
            )?;
            add(
                STOP,
                if state.session.2 == Mode::Pair {
                    "Cancel pairing"
                } else if state.session.2 == Mode::Starting {
                    "Cancel connection"
                } else {
                    "Stop viewing"
                },
                state.stop,
            )?;
            AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
            add(TO_TRAY, "Minimize to tray", true)?;
            add(EXIT, "Exit DeviceSteer", true)?;
            Ok(())
        })();
        let result = built.map(|()| {
            let _ = SetForegroundWindow(hwnd);
            let choice = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_WORKAREA,
                pos.x,
                pos.y,
                None,
                hwnd,
                None,
            )
            .0;
            // End the shell's modal menu before processing a second right-click.
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            choice
        });
        let _ = DestroyMenu(menu);
        result
    }
}

fn popup(hwnd: HWND, pos: POINT) {
    let Some(state) = APP.with(|slot| {
        let mut guard = slot.try_borrow_mut().ok()?;
        let a = guard.as_mut().filter(|a| !a.exiting)?;
        if a.focus.is_some() || a.finger || a.right {
            a.leave_viewer();
        }
        Some(Snapshot::from_app(a))
    }) else {
        return;
    };
    let choice = menu(hwnd, pos, state).unwrap_or_default();
    if OWNER.get() != Some(hwnd) {
        return;
    }
    if choice == EXIT {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        return;
    }
    if choice == 0 {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_SETFOCUS, &data(hwnd));
        }
        return;
    }
    if matches!(
        choice,
        SHOW | RECONNECT | SETTINGS_ITEM | FULL_VIEWER | SHOW_RAILS | BRING_RAILS
    ) || (choice == TO_TRAY && state.tray && HIDDEN.get())
    {
        show(hwnd);
    }
    APP.with(|slot| {
        let Ok(mut guard) = slot.try_borrow_mut() else {
            return;
        };
        let Some(a) = guard.as_mut() else { return };
        // TrackPopupMenu dispatches worker messages. Never use an old menu to
        // act on a replacement phone or enable an automatic recording.
        if a.exiting || state != Snapshot::from_app(a) {
            return;
        }
        match choice {
            SHOW_RAILS if state.show_rails => toolbar::set_both(a, true),
            HIDE_RAILS if state.hide_rails => toolbar::set_both(a, false),
            BRING_RAILS if state.hide_rails => toolbar::bring_here(a),
            FULL_VIEWER if state.phone_only => a.activate(Action::Float),
            SETTINGS_ITEM if state.settings => a.activate(Action::Tools),
            RECONNECT if state.reconnect => a.activate(Action::View),
            STOP if state.stop => a.activate(Action::Stop),
            TO_TRAY => {
                a.prefs.tray = !state.tray;
                a.save();
                panel::refresh();
            }
            _ => {}
        }
    });
}

fn callback(hwnd: HWND, wp: WPARAM, lp: LPARAM) {
    let event = lp.0 as u16 as u32;
    let pos = match SHELL_V4.get() {
        Some(true) if (lp.0 >> 16) as u16 as u32 == ID => {
            if matches!(event, NIN_SELECT | KEY_SELECT) {
                show(hwnd);
                return;
            }
            if event != WM_CONTEXTMENU {
                return;
            }
            POINT {
                x: wp.0 as i16 as i32,
                y: (wp.0 >> 16) as i16 as i32,
            }
        }
        Some(false) if wp.0 == ID as usize => {
            if event == WM_LBUTTONUP {
                show(hwnd);
                return;
            }
            if event != WM_RBUTTONUP {
                return;
            }
            let mut point = POINT::default();
            if unsafe { GetCursorPos(&mut point) }.is_err() {
                return;
            }
            point
        }
        _ => return,
    };
    if !IN_MENU.replace(true) {
        popup(hwnd, pos);
        IN_MENU.set(false);
    }
}

pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if OWNER.get() != Some(hwnd) {
        return None;
    }
    if taskbar::message(hwnd, msg, wp) || soundcheck::message(hwnd, msg, wp) {
        return Some(LRESULT(0));
    }
    match msg {
        WM_SIZE if wp.0 == SIZE_MINIMIZED as usize => {
            if SHELL_V4.get().is_some() && !HIDDEN.get() {
                unsafe {
                    let _ = PostMessageW(Some(hwnd), MINIMIZE, WPARAM(0), LPARAM(0));
                }
            }
            return None;
        }
        WM_DESTROY => {
            OWNER.set(None);
            HIDDEN.set(false);
            SHELL_V4.set(None);
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
            }
            return None;
        }
        MINIMIZE => minimize(hwnd),
        CALLBACK => callback(hwnd, wp, lp),
        REFRESH => {
            notify(hwnd, SHELL_V4.get().is_none());
        }
        id if id != 0 && id == RESTART.get() => {
            notify(hwnd, true);
        }
        _ => return None,
    }
    Some(LRESULT(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_viewer_item_is_specific_to_the_current_phone_only_session() {
        let mut a = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        a.ui.mode = Mode::Live;
        a.ui.floating = true;
        let menu = Snapshot::from_app(&a);
        assert!(menu.phone_only);
        let saved = toolbar::save();
        toolbar::load(&serde_json::json!({"tools": {"hidden":true,"size":2}}));
        assert!(Snapshot::from_app(&a).show_rails);
        a.ui.floating = false;
        assert!(!Snapshot::from_app(&a).show_rails);
        toolbar::load(&saved);
        assert!(!Snapshot::from_app(&a).phone_only);
        a.ui.floating = true;
        a.ui.mode = Mode::Closing;
        assert!(!Snapshot::from_app(&a).phone_only);
    }
    #[test]
    fn reconnect_requires_the_current_saved_phone_and_never_runs_setup() {
        let mut u = Ui::default();
        let device = devicesteer_core::DeviceInfo {
            udid: "phone-a".into(),
            transports: vec![],
            name: None,
            model_name: None,
            product_type: None,
            device_class: None,
            os_version: None,
            build_version: None,
            unsupported: None,
            setup: None,
            error: None,
        };
        u.devices.push(device);
        u.wifi_saved.push("phone-b".into());
        assert!(!can_reconnect(&u));
        u.wifi_saved.push("phone-a".into());
        assert!(can_reconnect(&u));
        u.mode = Mode::Starting;
        assert!(!can_reconnect(&u));
        u.mode = Mode::Idle;
        u.private = Some(std::net::Ipv4Addr::LOCALHOST);
        assert!(!can_reconnect(&u));
        u.private = None;
        u.devices[0].error = Some("unavailable".into());
        assert!(!can_reconnect(&u));
    }
    #[test]
    fn shell_tip_reports_capture_and_never_contains_private_text() {
        let mut u = Ui {
            mode: Mode::Live,
            detail: "private data".into(),
            recording: true,
            waiting_for_frame: true,
            ..Default::default()
        };
        assert!(tooltip(&u).contains("Waiting"));
        u.waiting_for_frame = false;
        assert!(tooltip(&u).contains("Recording"));
        u.recording = false;
        assert!(tooltip(&u).contains("Viewing"));
        assert!(!tooltip(&u).contains(&u.detail));
    }
}
