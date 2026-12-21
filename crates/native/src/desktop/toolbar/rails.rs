//! Independent, non-activating owned windows. The phone owns the session,
//! while the rails own their pointer capture and never forward a tap to iOS.
use super::{
    rail_layout::{Choice, Place, RAILS, controls},
    *,
};
use serde_json::{Value, json};
const CLASS: windows::core::PCWSTR = w!("DeviceSteer.FloatRail");
const REFLOW: u32 = WM_APP + 65;
const RESET_PHONE: usize = 20;

#[derive(Clone, Copy)]
struct Host {
    hwnd: HWND,
    place: Place,
    over: Option<Action>,
    wheel: i32,
}

#[derive(Clone, Copy)]
struct Press {
    hwnd: HWND,
    origin: POINT,
    rect: RECT,
    button: Option<Action>,
    moved: bool,
}

thread_local! {
    static PREFS:Cell<[Choice;2]>=Cell::new([Choice::default();2]);
    static WINDOWS:Cell<[Option<Host>;RAILS.len()]>=const{Cell::new([None;RAILS.len()])};
    static LAST:Cell<Option<Status>>=const{Cell::new(None)};
    static POSTED:Cell<bool>=const{Cell::new(false)};
    static PRESS:Cell<Option<Press>>=const{Cell::new(None)};
}

pub(in crate::desktop) fn load(v: &Value) {
    let mut rails = [Choice::read(&v["navigation"]), Choice::read(&v["tools"])];
    // Older versions always saved both default visible flags, even if the
    // user never opened Float. Start phone-only once on upgrade. Retain
    // dragged anchors and zoom, and honor all subsequent explicit choices.
    if v["enabled"] != true {
        for rail in &mut rails {
            rail.hidden = true;
        }
    }
    PREFS.set(rails);
}
pub(in crate::desktop) fn save() -> Value {
    let [n, t] = PREFS.get();
    json!({"enabled":visible(),"navigation":n.save(),"tools":t.save()})
}

pub(in crate::desktop) fn register(instance: HINSTANCE) -> Result<()> {
    unsafe {
        let cls = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            lpszClassName: CLASS,
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&cls) == 0 {
            return Err(windows::core::Error::from_thread());
        }
    }
    Ok(())
}

pub(in crate::desktop) fn has_hidden() -> bool {
    PREFS.get().iter().any(|rail| rail.hidden)
}

pub(in crate::desktop) fn visible() -> bool {
    PREFS.get().iter().any(|rail| !rail.hidden)
}

// A hidden rail has no HWND, pointer capture or periodic work.
pub(in crate::desktop) fn set_both(a: &App, show: bool) {
    if !a.ui.can_activate(Action::Sidebars) || a.exiting {
        return;
    }
    let mut prefs = PREFS.get();
    for rail in &mut prefs {
        rail.hidden = !show;
    }
    PREFS.set(prefs);
    a.save();
    taskbar::sync(a);
    schedule(a.hwnd);
}

fn remember(i: usize, h: Option<Host>) {
    let mut all = WINDOWS.get();
    all[i] = h;
    WINDOWS.set(all);
}

fn lookup(hwnd: HWND) -> Option<(usize, Host)> {
    WINDOWS
        .get()
        .into_iter()
        .enumerate()
        .find_map(|(i, h)| h.filter(|h| h.hwnd == hwnd).map(|h| (i, h)))
}

fn schedule(owner: HWND) {
    if !POSTED.replace(true)
        && unsafe { PostMessageW(Some(owner), REFLOW, WPARAM(0), LPARAM(0)) }.is_err()
    {
        POSTED.set(false);
    }
}

pub(in crate::desktop) fn sync(a: &App) {
    let next = Status::rail(a);
    if LAST.get() != next {
        schedule(a.hwnd);
    }
}

fn owner_bounds(hwnd: HWND) -> Option<(RECT, RECT, f32)> {
    let mut phone = RECT::default();
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        GetWindowRect(hwnd, &mut phone).ok()?;
        GetMonitorInfoW(MonitorFromRect(&phone, MONITOR_DEFAULTTONEAREST), &mut mi)
            .ok()
            .ok()?;
        Some((
            phone,
            mi.rcWork,
            (GetDpiForWindow(hwnd) as f32 / 96.).max(1.),
        ))
    }
}

fn reflow(owner: HWND) {
    let Ok(next) = APP.with(|slot| {
        slot.try_borrow()
            .map(|app| app.as_ref().and_then(Status::rail))
    }) else {
        return;
    };
    let old = LAST.replace(next);
    let show = next.is_some()
        && floating::active()
        && unsafe { IsWindowVisible(owner).as_bool() && !IsIconic(owner).as_bool() };
    let prefs = PREFS.get();
    let places = (show && visible())
        .then(|| owner_bounds(owner))
        .flatten()
        .map(|(phone, work, dpi)| controls(prefs, phone, work, dpi))
        .unwrap_or_default();
    let changed_session = old.map(|s| s.session) != next.map(|s| s.session);
    for (i, h) in WINDOWS.get().into_iter().enumerate() {
        if let Some(host) = h
            && (changed_session || places[i].is_none())
        {
            let _ = unsafe { DestroyWindow(host.hwnd) };
        }
        if let Some(target) = places[i] {
            let _ = place(owner, i, target, old != next);
        }
    }
}

fn place(owner: HWND, i: usize, p: Place, refresh: bool) -> Result<()> {
    let r = p.rect;
    let (width, height) = (r.right - r.left, r.bottom - r.top);
    let old = WINDOWS.get()[i];
    unsafe {
        let hwnd = if let Some(host) = old {
            host.hwnd
        } else {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS,
                match i {
                    0 => w!("DeviceSteer navigation"),
                    _ => w!("DeviceSteer tools"),
                },
                WS_POPUP,
                r.left,
                r.top,
                width,
                height,
                Some(owner),
                None,
                Some(HINSTANCE(GetModuleHandleW(None)?.0)),
                None,
            )?
        };
        let resized = old.is_none_or(|host| host.place.scale != p.scale);
        let mut host = old.unwrap_or(Host {
            hwnd,
            place: p,
            over: None,
            wheel: 0,
        });
        host.place = p;
        remember(i, Some(host));
        if old.is_some_and(|old| old.place != p) {
            SetWindowPos(
                hwnd,
                None,
                r.left,
                r.top,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
            )?;
        }
        if resized {
            let d = (2. * rail_style::RADIUS * p.scale).round() as i32;
            let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, d, d);
            if !region.is_invalid() && SetWindowRgn(hwnd, Some(region), true) == 0 {
                let _ = DeleteObject(region.into());
            }
        }
        if old.is_none() {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        if resized || refresh {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
    Ok(())
}

fn persist(owner: HWND) {
    APP.with(|slot| {
        if let Ok(app) = slot.try_borrow()
            && let Some(a) = app.as_ref()
            && a.hwnd == owner
            && !a.exiting
        {
            a.save();
            taskbar::sync(a);
        }
    });
    schedule(owner);
}

fn action(status: Status, what: Action) {
    APP.with(|slot| {
        if let Ok(mut app) = slot.try_borrow_mut()
            && let Some(a) = app.as_mut()
            && Status::of(a).is_some_and(|s| s.session == status.session)
            && a.ui.can_activate(what)
        {
            a.activate(what);
        }
    });
}

struct Popup(HMENU);
impl Drop for Popup {
    fn drop(&mut self) {
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

const SHORTCUTS: [(Action, &str); 5] = [
    (Action::Float, "Full viewer\tEsc"),
    (Action::Share, "Share…"),
    (Action::ViewOnly, "View only"),
    (Action::Tools, "Settings"),
    (Action::Stop, "Stop viewing"),
];

fn choose(owner: HWND, selected: usize, status: Status) -> Result<usize> {
    let prefs = PREFS.get();
    unsafe {
        let menu = Popup(CreatePopupMenu()?);
        let item = |id, name: &str, flags| {
            AppendMenuW(menu.0, MF_STRING | flags, id, &HSTRING::from(name))
        };
        let separator = || AppendMenuW(menu.0, MF_SEPARATOR, 0, None);
        {
            let i = selected;
            item(
                0,
                if i == 0 {
                    "Navigation sidebar"
                } else {
                    "Tools sidebar"
                },
                MF_GRAYED,
            )?;
            item(
                1,
                "Larger\tCtrl + wheel up",
                if prefs[i].step == 3 {
                    MF_GRAYED
                } else {
                    MF_ENABLED
                },
            )?;
            item(
                2,
                "Smaller\tCtrl + wheel down",
                if prefs[i].step == -2 {
                    MF_GRAYED
                } else {
                    MF_ENABLED
                },
            )?;
            item(3, "Reset this sidebar", MF_ENABLED)?;
            separator()?;
        }
        for (i, name) in ["Navigation sidebar", "Tools sidebar"].iter().enumerate() {
            let verb = if prefs[i].hidden { "Show" } else { "Hide" };
            item(4 + i, &format!("{verb} {name}"), MF_ENABLED)?;
        }
        item(
            6,
            if prefs.iter().all(|p| p.hidden) {
                "Show sidebars"
            } else {
                "Hide sidebars"
            },
            MF_ENABLED,
        )?;
        item(7, "Reset both sidebars", MF_ENABLED)?;
        if !status.study {
            item(RESET_PHONE, "Reset phone size", MF_ENABLED)?;
        }
        separator()?;
        for (i, (a, name)) in SHORTCUTS.iter().enumerate() {
            item(
                8 + i,
                name,
                if *a == Action::ViewOnly && status.view_only {
                    MF_CHECKED
                } else {
                    MF_ENABLED
                },
            )?;
        }
        let mut pt = POINT::default();
        GetCursorPos(&mut pt)?;
        Ok(TrackPopupMenu(
            menu.0,
            TPM_NONOTIFY | TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            None,
            owner,
            None,
        )
        .0 as usize)
    }
}

fn change(p: &mut [Choice; 2], selected: usize, id: usize) -> bool {
    match id {
        1..=3 => {
            let Some(entry) = p.get_mut(selected) else {
                return false;
            };
            if id == 3 {
                *entry = Choice::default()
            } else {
                entry.step = (entry.step + if id == 1 { 1 } else { -1 }).clamp(-2, 3);
            }
        }
        4 | 5 => p[id - 4].hidden = !p[id - 4].hidden,
        6 => {
            let hide = p.iter().any(|p| !p.hidden);
            for item in p {
                item.hidden = hide
            }
        }
        7 => *p = [Choice::default(); 2],
        _ => return false,
    }
    true
}

fn menu(owner: HWND, selected: usize, status: Status) {
    // TrackPopupMenu pumps messages. Take no App borrow across it, and
    // never deliver commands to a replacement session after the menu.
    let Ok(id) = choose(owner, selected, status) else {
        return;
    };
    if id == 0
        || !APP.with(|slot| {
            slot.try_borrow().is_ok_and(|app| {
                app.as_ref().is_some_and(|a| {
                    a.hwnd == owner && Status::of(a).is_some_and(|s| s.session == status.session)
                })
            })
        })
    {
        return;
    }
    if id == RESET_PHONE {
        // The menu can outlive a switch to Study. Its temporary bounds
        // must never be persisted as the user's Float size.
        if !status.study
            && LAST.get().is_some_and(|s| !s.study)
            && floating::reset_float_size(owner)
        {
            persist(owner);
        }
        return;
    }
    let mut prefs = PREFS.get();
    if change(&mut prefs, selected, id) {
        PREFS.set(prefs);
        persist(owner);
    } else if let Some(&(cmd, _)) = id.checked_sub(8).and_then(|i| SHORTCUTS.get(i)) {
        action(status, cmd);
    }
}

fn wheel(owner: HWND, i: usize, mut host: Host, wp: WPARAM) {
    const CONTROL: usize = 0x0008; // WM_MOUSEWHEEL, MK_CONTROL
    if wp.0 & CONTROL == 0 || PRESS.get().is_some() {
        return;
    }
    let delta = host.wheel + (wp.0 >> 16) as i16 as i32;
    host.wheel = delta % 120;
    remember(i, Some(host));
    let mut prefs = PREFS.get();
    let step = (prefs[i].step + delta / 120).clamp(-2, 3);
    if prefs[i].step != step {
        prefs[i].step = step;
        PREFS.set(prefs);
        persist(owner);
    }
}

pub(in crate::desktop) fn message(
    owner: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> Option<LRESULT> {
    if msg == REFLOW {
        POSTED.set(false);
        reflow(owner);
        return Some(LRESULT(0));
    }
    if !(floating::active() || LAST.get().is_some()) {
        return None;
    }
    match msg {
        WM_MOVE | WM_SIZE | WM_SHOWWINDOW | WM_DISPLAYCHANGE | WM_DPICHANGED | WM_EXITSIZEMOVE
        | WM_SETTINGCHANGE
            if visible() =>
        {
            schedule(owner)
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let pt = POINT {
                x: lp.0 as i16 as i32,
                y: (lp.0 >> 16) as i16 as i32,
            };
            if let Some((i, h)) = lookup(unsafe { WindowFromPoint(pt) }) {
                if msg == WM_MOUSEWHEEL {
                    wheel(owner, i, h, wp);
                }
                return Some(LRESULT(0));
            }
        }
        _ => {}
    }
    None
}

fn pointer(owner: HWND, i: usize, mut h: Host, msg: u32, lp: LPARAM) {
    let hwnd = h.hwnd;
    let scale = h.place.scale;
    let hit = RAILS[i].hit(
        lp.0 as i16 as f32 / scale,
        (lp.0 >> 16) as i16 as f32 / scale,
    );
    let mut pt = POINT::default();
    unsafe {
        if GetCursorPos(&mut pt).is_err() {
            return;
        }
        if hit != h.over {
            h.over = hit;
            remember(i, Some(h));
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        if msg == WM_LBUTTONDOWN {
            PRESS.set(Some(Press {
                hwnd,
                origin: pt,
                rect: h.place.rect,
                button: hit,
                moved: false,
            }));
            SetCapture(hwnd);
            if GetCapture() != hwnd {
                PRESS.set(None);
            }
            return;
        }
        if msg == WM_MOUSEMOVE {
            track_leave(hwnd);
            let grip = PRESS.get().is_some_and(|p| p.moved) || hit.is_none();
            if let Ok(c) = LoadCursorW(None, if grip { IDC_SIZEALL } else { IDC_HAND }) {
                let _ = SetCursor(Some(c));
            }
        }
        let Some(mut press) = PRESS.get().filter(|p| p.hwnd == hwnd) else {
            return;
        };
        let dx = pt.x - press.origin.x;
        let dy = pt.y - press.origin.y;
        if press.moved || dx.abs().max(dy.abs()) as f32 >= 4. * scale {
            press.moved = true;
            PRESS.set(Some(press));
            if let Some((phone, _, dpi)) = owner_bounds(owner) {
                let mut prefs = PREFS.get();
                let mut r = press.rect;
                r.left += dx;
                r.right += dx;
                r.top += dy;
                r.bottom += dy;
                prefs[i].move_to(r, phone, dpi);
                PREFS.set(prefs);
                schedule(owner);
            }
        }
        if msg == WM_LBUTTONUP {
            PRESS.set(None);
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
            if press.moved {
                persist(owner);
            } else if let Some(cmd) = hit
                && Some(cmd) == press.button
                && let Some(status) = LAST.get()
            {
                if cmd == Action::More {
                    menu(owner, i, status);
                } else {
                    action(status, cmd);
                }
            }
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_MOUSEACTIVATE {
            return LRESULT(MA_NOACTIVATE as isize);
        }
        if msg == WM_ERASEBKGND {
            return LRESULT(1);
        }
        let Some((i, mut host)) = lookup(hwnd) else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        if msg == WM_DESTROY {
            if PRESS.get().is_some_and(|p| p.hwnd == hwnd) {
                PRESS.set(None);
            }
            remember(i, None);
            return LRESULT(0);
        }
        let Ok(owner) = GetWindow(hwnd, GW_OWNER) else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                if let Some(status) = LAST.get() {
                    let r = host.place.rect;
                    let (w, h) = (r.right - r.left, r.bottom - r.top);
                    if w > 0 && h > 0 {
                        let mut c = Canvas::new(w as u32, h as u32, host.place.scale);
                        RAILS[i].paint(&mut c, status.pin, status.view_only, host.over);
                        App::blit(dc, &mut c, 0, 0, w, h);
                    }
                }
                let _ = EndPaint(hwnd, &ps);
            }
            WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => pointer(owner, i, host, msg, lp),
            WM_RBUTTONUP if PRESS.get().is_none() => {
                if let Some(status) = LAST.get() {
                    menu(owner, i, status);
                }
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                if PRESS.get().is_some_and(|p| p.hwnd == hwnd) {
                    PRESS.set(None);
                    if GetCapture() == hwnd {
                        let _ = ReleaseCapture();
                    }
                }
            }
            MOUSE_LEAVE => {
                host.over = None;
                remember(i, Some(host));
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            WM_MOUSEWHEEL => wheel(owner, i, host, wp),
            WM_MOUSEHWHEEL | WM_XBUTTONDOWN | WM_XBUTTONUP | WM_RBUTTONDOWN => {}
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upgrade_starts_phone_only_and_explicit_choices_survive_restart() {
        let previous = PREFS.get();
        for data in [
            Value::Null,
            json!({"navigation":{"hidden":false,"size":-1,"anchor":[true,false,12,9]},"tools":{"hidden":false,"size":2}}),
        ] {
            load(&data);
            assert!(!visible());
            assert!(PREFS.get().iter().all(|p| p.hidden));
            let mut choices = PREFS.get();
            assert!(change(&mut choices, 0, 6));
            PREFS.set(choices);
            load(&save());
            assert!(visible() && !has_hidden());
            if !data.is_null() {
                assert_eq!(save()["navigation"]["anchor"], json!([true, false, 12, 9]));
                assert_eq!(save()["tools"]["size"], 2);
            }
            assert!(change(&mut choices, 0, 4));
            PREFS.set(choices);
            load(&save());
            assert!(visible() && has_hidden());
            assert_eq!(choices, PREFS.get());
            assert!(change(&mut choices, 0, 6));
            PREFS.set(choices);
            load(&save());
            assert!(!visible());
        }
        PREFS.set(previous);
    }
    #[test]
    fn float_never_consumes_motion_or_hover_near_the_phone_edges() {
        let status = Status {
            session: (1, 1),
            pin: false,
            study: false,
            view_only: false,
            theme: (false, 0),
        };
        let previous = LAST.replace(Some(status));
        const MOUSE_HOVER: u32 = 0x02A1;
        for y in [1, 25, 460, 949] {
            for x in [7, 220, 409] {
                for msg in [WM_MOUSEMOVE, MOUSE_HOVER, MOUSE_LEAVE] {
                    assert_eq!(
                        message(HWND_MESSAGE, msg, WPARAM(0), LPARAM((y << 16) | x)),
                        None
                    );
                }
            }
        }
        assert!(WINDOWS.get().iter().all(Option::is_none));
        LAST.set(previous);
    }
    #[test]
    fn rail_status_follows_the_phone_and_respects_privacy_and_minimize() {
        let mut a = App::new(HWND_MESSAGE, Preferences::read(&Value::Null), 1.);
        a.ui.mode = Mode::Live;
        assert!(Status::rail(&a).is_none());
        a.ui.floating = true;
        a.ui.study = true;
        a.moving = true;
        assert!(Status::rail(&a).is_some() && Status::of(&a).is_none());
        a.moving = false;
        a.minimized = true;
        assert!(Status::rail(&a).is_none());
        a.minimized = false;
        a.prefs.privacy = true;
        a.inactive = true;
        assert!(Status::rail(&a).is_none());
        a.inactive = false;
        assert!(Status::rail(&a).is_some());
        a.exiting = true;
        assert!(Status::rail(&a).is_none());
    }
    #[test]
    fn menus_resize_hide_reveal_and_reset_without_changing_the_other_rail() {
        let mut p = [Choice::default(); 2];
        for _ in 0..20 {
            assert!(change(&mut p, 0, 1));
            assert!(change(&mut p, 1, 2));
        }
        assert_eq!((p[0].step, p[1].step), (3, -2));
        assert!(change(&mut p, 0, 4));
        assert!(p[0].hidden && !p[1].hidden);
        assert!(change(&mut p, 0, 6));
        assert!(p[0].hidden && p[1].hidden);
        assert!(change(&mut p, 0, 6));
        assert!(!p[0].hidden && !p[1].hidden);
        assert!(change(&mut p, 0, 3));
        assert_eq!((p[0].step, p[1].step), (0, -2));
        assert!(!change(&mut p, RAILS.len(), 1));
        assert!(change(&mut p, 0, 7));
        assert_eq!(p, [Choice::default(); 2]);
    }
}
