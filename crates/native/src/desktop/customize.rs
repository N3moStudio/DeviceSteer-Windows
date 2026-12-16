//! A native menu lets either keyboard or pointer users arrange their five
//! favorites. Message dispatch runs without borrowing the app or its settings.
use super::*;

pub(super) const OPEN: u32 = WM_APP + 76;
const RESET: usize = 1;
const DONE: usize = 2;
const FIRST: usize = 3;

impl App {
    pub(super) fn customize(&mut self) {
        self.disarm();
        self.cut_wheel();
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), OPEN, WPARAM(0), LPARAM(0));
        }
    }
}

struct Menu(HMENU);
impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

fn name(action: Action) -> &'static str {
    use Action::*;
    match action {
        Back => "Back",
        Home => "Home",
        Switcher => "App Switcher",
        Controls => "Control Center",
        Alerts => "Notifications",
        Down => "Volume down",
        Up => "Volume up",
        Lock => "Sleep / Wake",
        Keyboard => "Keyboard",
        Float => "Phone only",
        Dock => "Move toolbar",
        Share => "Share",
        Study => "Study mode",
        ViewOnly => "View only",
        _ => unreachable!(),
    }
}

fn menu(bar: Toolbar) -> Result<Menu> {
    unsafe {
        let root = Menu(CreatePopupMenu()?);
        AppendMenuW(
            root.0,
            MF_STRING | MF_GRAYED,
            0,
            w!("Choose a toolbar position"),
        )?;
        for (i, &current) in bar.favorites().iter().enumerate() {
            let submenu = Menu(CreatePopupMenu()?);
            let heading = format!("&{}     {}", i + 1, name(current));
            for (j, &(action, _)) in Toolbar::CHOICES.iter().enumerate() {
                let mut label = name(action).to_owned();
                let mut flags = MF_STRING;
                if current == action {
                    flags |= MF_CHECKED;
                } else if let Some(other) = bar.favorites().iter().position(|&a| a == action) {
                    label.push_str(&format!("\tSwap with {}", other + 1));
                }
                let id = FIRST + i * Toolbar::CHOICES.len() + j;
                AppendMenuW(submenu.0, flags, id, &HSTRING::from(label))?;
            }
            AppendMenuW(
                root.0,
                MF_POPUP,
                submenu.0.0 as usize,
                &HSTRING::from(heading),
            )?;
            // DestroyMenu now releases this submenu along with its parent.
            std::mem::forget(submenu);
        }
        AppendMenuW(root.0, MF_SEPARATOR, 0, None)?;
        AppendMenuW(root.0, MF_STRING, RESET, w!("Restore &defaults"))?;
        AppendMenuW(root.0, MF_STRING, DONE, w!("&Finish"))?;
        Ok(root)
    }
}

fn changed(mut bar: Toolbar, id: usize) -> Option<Toolbar> {
    match id {
        0 | DONE => return None,
        RESET => bar = Toolbar::default(),
        _ => {
            let index = id.checked_sub(FIRST)?;
            let slot = index / Toolbar::CHOICES.len();
            if slot >= bar.favorites().len() {
                return None;
            }
            bar.choose(slot, Toolbar::CHOICES[index % Toolbar::CHOICES.len()].0);
        }
    }
    Some(bar)
}

pub(super) fn open(hwnd: HWND) {
    let mut pos = POINT::default();
    if unsafe { GetCursorPos(&mut pos) }.is_err() {
        return;
    }
    // Reopen at the same location after each edit, so successive changes
    // don't require a trip back through Settings. Clicking outside ends it.
    loop {
        let Some((bar, session)) = APP.with(|slot| {
            let guard = slot.try_borrow().ok()?;
            let app = guard.as_ref()?;
            (app.ui.tools_available() && !app.exiting && !app.minimized)
                .then(|| (app.ui.toolbar, app.session_key()))
        }) else {
            return;
        };
        let Ok(popup) = menu(bar) else {
            return;
        };
        let choice = unsafe {
            TrackPopupMenu(
                popup.0,
                TPM_RETURNCMD | TPM_RIGHTALIGN | TPM_NONOTIFY,
                pos.x,
                pos.y,
                None,
                hwnd,
                None,
            )
        }
        .0;
        let Some(next) = changed(bar, choice as usize) else {
            return;
        };
        let valid = APP.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut()
                && let Some(app) = guard.as_mut()
                && !app.exiting
                && !app.minimized
                && app.session_key() == session
                && app.ui.toolbar == bar
            {
                if next != bar {
                    app.prefs.toolbar = next;
                    app.ui.toolbar = next;
                    app.ui.hover = None;
                    app.save();
                    app.redraw();
                }
                return true;
            }
            false
        });
        if !valid {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_menu_marks_the_selected_action_in_every_slot() {
        let mut bar = Toolbar::default();
        bar.choose(0, Action::Share);
        bar.choose(1, Action::ViewOnly);
        let popup = menu(bar).unwrap();
        unsafe {
            for (i, &current) in bar.favorites().iter().enumerate() {
                let sub = GetSubMenu(popup.0, i as i32 + 1);
                assert!(IsMenu(sub).as_bool());
                assert_eq!(GetMenuItemCount(Some(sub)), Toolbar::CHOICES.len() as i32);
                for (j, &(action, _)) in Toolbar::CHOICES.iter().enumerate() {
                    let state = GetMenuState(sub, j as u32, MF_BYPOSITION);
                    assert_ne!(state, u32::MAX);
                    assert_eq!(state & MF_CHECKED.0 != 0, current == action);
                    let id = GetMenuItemID(sub, j as i32) as usize;
                    assert_eq!(changed(bar, id).unwrap().favorites()[i], action);
                }
            }
        }
    }
    #[test]
    fn menu_ids_keep_cancel_finish_reset_and_all_swaps_distinct() {
        let original = Toolbar::default();
        assert!(changed(original, 0).is_none());
        assert!(changed(original, DONE).is_none());
        assert!(changed(original, usize::MAX).is_none());
        for i in 0..5 {
            for (j, &(a, _)) in Toolbar::CHOICES.iter().enumerate() {
                let next = changed(original, FIRST + i * Toolbar::CHOICES.len() + j).unwrap();
                assert_eq!(next.favorites()[i], a);
                assert_eq!(changed(next, RESET), Some(original));
                assert!(!name(a).is_empty());
            }
        }
    }
}
