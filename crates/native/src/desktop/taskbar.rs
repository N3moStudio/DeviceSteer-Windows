//! Explorer's thumbnail toolbar. Shell COM calls may re-enter the window proc.
//! Post changed state only and borrow neither the viewer nor a COM object on entry.
use super::*;
use std::cell::Cell;
use windows::Win32::{
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    UI::Shell::{
        ITaskbarList3, THB_FLAGS, THB_ICON, THB_TOOLTIP, THBF_DISABLED, THBF_DISMISSONCLICK,
        THBF_ENABLED, THBF_HIDDEN, THBN_CLICKED, THUMBBUTTON, TaskbarList,
    },
};

const REFRESH: u32 = WM_APP + 80;
const FIRST_ID: u32 = 0x6200;
const COUNT: usize = 6;
thread_local! {
    static CREATED: Cell<u32> = const {Cell::new(0)};
    static READY: Cell<bool> = const {Cell::new(false)};
    static POSTED: Cell<bool> = const {Cell::new(false)};
    static SENT: Cell<Option<State>> = const {Cell::new(None)};
    static SHELL: Cell<Option<ITaskbarList3>> = const {Cell::new(None)};
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Button {
    action: Action,
    icon: &'static str,
    label: &'static str,
    enabled: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct State {
    session: (usize, usize, Mode),
    buttons: [Button; COUNT],
}

impl State {
    fn read(app: &App) -> Self {
        let ui = &app.ui;
        let live = ui.live();
        let button = |action, icon, label, available| Button {
            action,
            icon,
            label,
            enabled: !app.exiting && available && ui.can_activate(action),
        };
        Self {
            session: app.session_key(),
            buttons: [
                button(Action::Tools, "settings", "Settings", ui.tools_available()),
                button(
                    Action::Float,
                    if ui.floating { "pane" } else { "float" },
                    if ui.floating {
                        "Show full viewer"
                    } else {
                        "Phone only"
                    },
                    live,
                ),
                button(
                    Action::Pin,
                    "pin",
                    if ui.pinned {
                        "Unpin window"
                    } else {
                        "Always on top"
                    },
                    live,
                ),
                button(
                    Action::Shot,
                    "camera",
                    "Save screenshot",
                    live && !app.covered(),
                ),
                button(
                    Action::Stop,
                    "stop",
                    if ui.mode == Mode::Pair {
                        "Cancel pairing"
                    } else if ui.mode == Mode::Starting {
                        "Cancel connection"
                    } else if ui.recording {
                        "Finish recording and stop viewing"
                    } else {
                        "Stop viewing"
                    },
                    live || matches!(ui.mode, Mode::Starting | Mode::Pair),
                ),
                button(
                    Action::Sidebars,
                    "sidebars",
                    if toolbar::visible() {
                        "Hide sidebars"
                    } else {
                        "Show sidebars"
                    },
                    ui.floating,
                ),
            ],
        }
    }

    fn action(self, id: u32) -> Option<Action> {
        self.buttons
            .get(id.checked_sub(FIRST_ID)? as usize)
            .filter(|b| b.enabled)
            .map(|b| b.action)
    }
}

pub(super) fn install() {
    CREATED.set(unsafe { RegisterWindowMessageW(w!("TaskbarButtonCreated")) });
}

fn request(hwnd: HWND) {
    if !POSTED.replace(true)
        && unsafe { PostMessageW(Some(hwnd), REFRESH, WPARAM(0), LPARAM(0)) }.is_err()
    {
        POSTED.set(false);
    }
}

pub(super) fn sync(app: &App) {
    if READY.get() && !POSTED.get() && SENT.get() != Some(State::read(app)) {
        request(app.hwnd);
    }
}

// Use the same line artwork as the viewer. A transparent, premultiplied BGRA
// bitmap lets Explorer draw its own focus, hover and disabled backgrounds.
struct Icon(HICON);
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.0);
        }
    }
}

fn icon(name: &str, size: i32) -> Result<Icon> {
    let size = size.clamp(16, 64);
    let mut c = Canvas::new(size as u32, size as u32, size as f32 / 24.);
    c.p.data_mut().fill(0);
    c.icon(
        12.,
        12.,
        name,
        if name == "stop" { 0xe34353 } else { 0x16839b },
    );
    for pixel in c.p.data_mut().as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        std::ptr::copy_nonoverlapping(c.p.data().as_ptr(), bits.cast(), c.p.data().len());
        // Mask scan lines are word aligned. The largest requested icon is 64².
        let mask = CreateBitmap(size, size, 1, 1, Some([0u8; 512].as_ptr().cast()));
        let result = if mask.is_invalid() {
            Err(windows::core::Error::from_thread())
        } else {
            let result = CreateIconIndirect(&ICONINFO {
                fIcon: true.into(),
                hbmMask: mask,
                hbmColor: color,
                ..Default::default()
            });
            let _ = DeleteObject(mask.into());
            result
        };
        let _ = DeleteObject(color.into());
        result.map(Icon)
    }
}

fn submit(hwnd: HWND, state: State, previous: Option<State>) -> Result<()> {
    let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(hwnd)) };
    let mut icons = Vec::with_capacity(COUNT);
    let mut buttons = [THUMBBUTTON::default(); COUNT];
    for (i, button) in buttons.iter_mut().enumerate() {
        let b = state.buttons[i];
        button.iId = FIRST_ID + i as u32;
        button.dwMask = THB_FLAGS | THB_TOOLTIP;
        if previous.is_none_or(|old| old.buttons[i].icon != b.icon) {
            let image = icon(b.icon, size)?;
            button.hIcon = image.0;
            icons.push(image);
            button.dwMask |= THB_ICON;
        }
        button.dwFlags = if b.action == Action::Sidebars && !b.enabled {
            THBF_HIDDEN
        } else if !b.enabled {
            THBF_DISABLED
        } else if matches!(b.action, Action::Pin | Action::Shot) {
            THBF_ENABLED
        } else {
            THBF_DISMISSONCLICK
        };
        for (unit, ch) in button.szTip[..259].iter_mut().zip(b.label.encode_utf16()) {
            *unit = ch;
        }
    }
    unsafe {
        // Explorer copies the icons. Release them at return, keeping only
        // this STA's proxy until Explorer restarts or the viewer is destroyed.
        let shell = match SHELL.take() {
            Some(active) => active,
            None => {
                let proxy: ITaskbarList3 =
                    CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)?;
                proxy.HrInit()?;
                proxy
            }
        };
        if previous.is_some() {
            shell.ThumbBarUpdateButtons(hwnd, &buttons)?;
        } else {
            // The toolbar may have survived hiding and restoring to the tray.
            shell
                .ThumbBarAddButtons(hwnd, &buttons)
                .or_else(|_| shell.ThumbBarUpdateButtons(hwnd, &buttons))?;
        }
        if READY.get() {
            SHELL.set(Some(shell));
        }
        Ok(())
    }
}

fn snapshot() -> Option<State> {
    APP.with(|s| Some(State::read(s.try_borrow().ok()?.as_ref()?)))
}

fn update(hwnd: HWND) {
    if !READY.get() || !POSTED.get() {
        return;
    }
    let Some(state) = snapshot() else {
        POSTED.set(false);
        return;
    };
    let previous = SENT.get();
    if previous.is_none_or(|old| old.buttons != state.buttons)
        && submit(hwnd, state, previous).is_err()
    {
        // Shell unavailable. Wait for its next TaskbarButtonCreated notification
        // instead of retrying on every frame.
        READY.set(false);
    }
    POSTED.set(false);
    if READY.get() {
        SENT.set(Some(state));
        if snapshot().is_some_and(|new| new != state) {
            request(hwnd);
        }
    }
}

fn click(hwnd: HWND, id: u32) {
    let Some(state) = SENT.get().filter(|s| READY.get() && Some(*s) == snapshot()) else {
        return;
    };
    let Some(action) = state.action(id) else {
        return;
    };
    if matches!(action, Action::Tools | Action::Float | Action::Sidebars) {
        tray::show(hwnd);
    }
    APP.with(|slot| {
        let Ok(mut guard) = slot.try_borrow_mut() else {
            return;
        };
        let Some(a) = guard.as_mut() else { return };
        // Restoring may have pumped connection, recording or privacy changes.
        let now = State::read(a);
        if now.session == state.session
            && now.action(id) == Some(action)
            && now.buttons[(id - FIRST_ID) as usize] == state.buttons[(id - FIRST_ID) as usize]
        {
            a.activate(action);
        }
    });
}

pub(super) fn message(hwnd: HWND, msg: u32, wp: WPARAM) -> bool {
    match msg {
        WM_DESTROY => {
            SENT.set(None);
            POSTED.set(false);
            READY.set(false);
            CREATED.set(0);
            SHELL.set(None);
            return false;
        }
        id if id != 0 && id == CREATED.get() => {
            SENT.set(None);
            SHELL.set(None);
            READY.set(true);
            request(hwnd);
        }
        REFRESH => update(hwnd),
        WM_COMMAND if (wp.0 >> 16) as u16 as u32 == THBN_CLICKED => click(hwnd, wp.0 as u16 as u32),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app() -> App {
        App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        )
    }

    #[test]
    fn only_displayed_enabled_commands_can_fire() {
        let mut a = app();
        let s = State::read(&a);
        assert_eq!(s.action(FIRST_ID), Some(Action::Tools));
        assert_eq!(s.action(FIRST_ID - 1), None);
        assert_eq!(s.action(FIRST_ID + COUNT as u32), None);
        assert_eq!(s.action(FIRST_ID + 4), None);
        a.ui.mode = Mode::Pair;
        let s = State::read(&a);
        assert_eq!(s.action(FIRST_ID + 4), Some(Action::Stop));
        assert_eq!(s.buttons[4].label, "Cancel pairing");
        assert_eq!(s.action(FIRST_ID + 2), None);
        a.ui.mode = Mode::Starting;
        let s = State::read(&a);
        assert_eq!(s.action(FIRST_ID + 4), Some(Action::Stop));
        assert_eq!(s.action(FIRST_ID + 1), None);
        a.ui.mode = Mode::Live;
        a.ui.floating = true;
        let live = State::read(&a);
        assert!(live.buttons[1].label.contains("full viewer"));
        assert_eq!(live.action(FIRST_ID + 3), Some(Action::Shot));
        a.ui.paused = true;
        assert_eq!(State::read(&a).action(FIRST_ID + 3), None);
        a.ui.paused = false;
        a.ui.locked = true;
        assert_eq!(State::read(&a).action(FIRST_ID + 3), None);
        a.ui.locked = false;
        a.prefs.privacy = true;
        a.inactive = true;
        assert_eq!(State::read(&a).action(FIRST_ID + 3), None);
        a.inactive = false;
        a.epoch += 1;
        assert_ne!(live, State::read(&a));
        a.exiting = true;
        assert!(State::read(&a).buttons.iter().all(|b| !b.enabled));
    }

    #[test]
    fn phone_only_taskbar_toggle_follows_visibility_and_session() {
        let saved = toolbar::save();
        let mut a = app();
        toolbar::load(&serde_json::Value::Null);
        a.ui.mode = Mode::Live;
        assert_eq!(State::read(&a).action(FIRST_ID + 5), None);
        a.ui.floating = true;
        let hidden = State::read(&a);
        assert_eq!(hidden.action(FIRST_ID + 5), Some(Action::Sidebars));
        assert_eq!(hidden.buttons[5].label, "Show sidebars");
        toolbar::load(&serde_json::json!({"enabled":true}));
        assert_eq!(State::read(&a).buttons[5].label, "Hide sidebars");
        a.ui.mode = Mode::Closing;
        assert_eq!(State::read(&a).action(FIRST_ID + 5), None);
        toolbar::load(&saved);
    }

    #[test]
    fn native_icons_can_be_created_for_every_button() {
        for b in State::read(&app()).buttons {
            for size in [16, 20, 32, 64] {
                assert!(!icon(b.icon, size).unwrap().0.is_invalid());
            }
        }
    }
}
