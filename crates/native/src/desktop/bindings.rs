//! Viewer-local Ctrl+Shift combinations and mouse side buttons. Windows owns
//! the menu loop. Never keep an App borrow across TrackPopupMenu.
use super::*;
use crate::shortcuts::{Bindings, TARGETS};

pub(super) const OPEN: u32 = WM_APP + 96;

#[derive(Default)]
pub(super) struct Held(u64);

#[derive(Debug, PartialEq)]
enum Dispatch {
    Forward,
    Consume,
    Invoke(Action),
}

impl Held {
    // Release the same key we consumed, even if Ctrl and Shift came up first.
    // Never swallow the release of a letter originally forwarded as plain text.
    fn event(
        &mut self,
        vk: usize,
        down: bool,
        repeat: bool,
        map: &Bindings,
        chord: impl FnOnce() -> bool,
    ) -> Dispatch {
        if !matches!(vk,0x30..=0x39|0x41..=0x5a) {
            return Dispatch::Forward;
        }
        let bit = 1u64 << (vk - 0x30);
        if !down || repeat {
            let swallowed = self.0 & bit != 0;
            if !down {
                self.0 &= !bit;
            }
            return if swallowed {
                Dispatch::Consume
            } else {
                Dispatch::Forward
            };
        }
        // Recover from a lost key-up in a nested native modal loop.
        self.0 &= !bit;
        if let Some(i) = map.lookup(vk as u8)
            && chord()
        {
            self.0 |= bit;
            Dispatch::Invoke(TARGETS[i].2)
        } else {
            Dispatch::Forward
        }
    }
}

fn combination_down() -> bool {
    let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0 as i32) < 0 };
    down(VK_CONTROL) && down(VK_SHIFT) && !down(VK_MENU) && !down(VK_LWIN) && !down(VK_RWIN)
}

impl App {
    pub(super) fn edit_bindings(&mut self) {
        self.disarm();
        self.cut_wheel();
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), OPEN, WPARAM(0), LPARAM(0));
        }
    }

    fn invoke_binding(&mut self, action: Action) {
        if self.exiting
            || self.minimized
            || self.inactive
            || self.finger
            || self.right
            || self.pressed.is_some()
            || !self.ui.tools_available()
        {
            return;
        }
        // Apply exactly the same lock, view-only and context gates as a
        // toolbar click. Evaluate the recording switch at dispatch time.
        self.activate(match action {
            Action::Record(_) => Action::Record(!self.ui.recording),
            other => other,
        });
    }

    pub(super) fn side_button(&mut self, button: u16) {
        let slot = match button {
            XBUTTON1 => 0,
            XBUTTON2 => 1,
            _ => return,
        };
        if let Some(action) = self.prefs.bindings.side(slot) {
            self.invoke_binding(action);
        }
    }

    pub(super) fn handle_binding(&mut self, vk: usize, down: bool, repeat: bool) -> bool {
        match self
            .binding_keys
            .event(vk, down, repeat, &self.prefs.bindings, combination_down)
        {
            Dispatch::Forward => return false,
            Dispatch::Consume => {}
            Dispatch::Invoke(action) => self.invoke_binding(action),
        }
        true
    }
}

const RESET: usize = 1;
const DONE: usize = 2;
const MOUSE: usize = 3;
const MOUSE_CHOICES: usize = TARGETS.len() + 1;
const KEY: usize = MOUSE + 2 * MOUSE_CHOICES;
const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
const KEY_CHOICES: usize = LETTERS.len() + 1;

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
    fn child(&self, label: &str, menu: Self) -> Result<()> {
        unsafe {
            AppendMenuW(self.0, MF_POPUP, menu.0.0 as usize, &HSTRING::from(label))?;
        }
        // DestroyMenu on the parent now releases this submenu.
        std::mem::forget(menu);
        Ok(())
    }
    fn item(&self, label: &str, id: usize, checked: bool) -> Result<()> {
        let mut flags = MF_STRING;
        if id == 0 {
            flags |= MF_GRAYED;
        }
        if checked {
            flags |= MF_CHECKED;
        }
        unsafe { AppendMenuW(self.0, flags, id, &HSTRING::from(label)) }
    }
    fn separator(&self) -> Result<()> {
        unsafe { AppendMenuW(self.0, MF_SEPARATOR, 0, None) }
    }
}

fn menu(map: Bindings) -> Result<Menu> {
    let root = Menu::new()?;
    for slot in 0..2 {
        let current = map.side(slot);
        let mut selected = "Off";
        let items = Menu::new()?;
        let id = MOUSE + slot * MOUSE_CHOICES;
        items.item("Off", id, current.is_none())?;
        for (i, &(_, title, target)) in TARGETS.iter().enumerate() {
            let active = Some(target) == current;
            if active {
                selected = title;
            }
            items.item(title, id + i + 1, active)?;
        }
        let label = if slot == 0 {
            "Mouse 4 (Back)"
        } else {
            "Mouse 5 (Forward)"
        };
        root.child(&format!("{label}\t{selected}"), items)?;
    }
    root.separator()?;
    root.item("Keyboard   ·   Ctrl + Shift + letter or digit", 0, false)?;
    for (i, &(_, title, _)) in TARGETS.iter().enumerate() {
        let key = map.key_for(i);
        let items = Menu::new()?;
        let id = KEY + i * KEY_CHOICES;
        items.item("Unassigned", id, key.is_none())?;
        // Keep submenus short enough for a scaled laptop display. Only
        // explicit assignments take over a Ctrl+Shift combination.
        for (label, range) in [("A – M", 0..13), ("N – Z", 13..26), ("0 – 9", 26..36)] {
            let group = Menu::new()?;
            for index in range {
                let vk = LETTERS[index];
                let active = Some(vk) == key;
                let mut text = format!("Ctrl + Shift + {}", char::from(vk));
                if let Some(other) = map.lookup(vk).filter(|&j| j != i) {
                    let verb = if key.is_some() {
                        "Swap with"
                    } else {
                        "Move from"
                    };
                    text.push_str(&format!("\t{verb} {}", TARGETS[other].1));
                }
                group.item(&text, id + index + 1, active)?;
            }
            items.child(label, group)?;
        }
        let assigned = key.map_or_else(
            || "—".to_owned(),
            |k| format!("Ctrl+Shift+{}", char::from(k)),
        );
        root.child(&format!("{title}\t{assigned}"), items)?;
    }
    root.separator()?;
    root.item("Restore mouse and combo defaults", RESET, false)?;
    root.item("Finish", DONE, false)?;
    Ok(root)
}

fn changed(mut map: Bindings, id: usize) -> Option<Bindings> {
    match id {
        0 | DONE => return None,
        RESET => map = Bindings::default(),
        id if id < KEY => {
            let entry = id - MOUSE;
            let slot = entry / MOUSE_CHOICES;
            let item = entry % MOUSE_CHOICES;
            let action = item.checked_sub(1).map(|i| TARGETS[i].2);
            map.set_side(slot, action);
        }
        _ => {
            let entry = id - KEY;
            let slot = entry / KEY_CHOICES;
            let item = entry % KEY_CHOICES;
            let key = item.checked_sub(1).map(|i| LETTERS[i]);
            if !map.assign_key(slot, key) {
                return None;
            }
        }
    }
    Some(map)
}

pub(super) fn open(hwnd: HWND) {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return;
    }
    loop {
        let Some((before, session)) = APP.with(|slot| {
            let guard = slot.try_borrow().ok()?;
            let a = guard.as_ref()?;
            (!a.exiting && !a.minimized && a.ui.tools_available())
                .then(|| (a.prefs.bindings, a.session_key()))
        }) else {
            return;
        };
        let Ok(menu) = menu(before) else {
            return;
        };
        let id = unsafe {
            TrackPopupMenu(
                menu.0,
                TPM_RETURNCMD | TPM_RIGHTALIGN | TPM_NONOTIFY,
                pt.x,
                pt.y,
                None,
                hwnd,
                None,
            )
        }
        .0;
        let Some(next) = changed(before, id as usize) else {
            return;
        };
        let applied = APP.with(|slot| {
            let Ok(mut guard) = slot.try_borrow_mut() else {
                return false;
            };
            let Some(a) = guard.as_mut() else {
                return false;
            };
            if a.exiting || a.minimized || a.session_key() != session || a.prefs.bindings != before
            {
                return false;
            }
            if next != before {
                a.prefs.bindings = next;
                a.save();
            }
            true
        });
        if !applied {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_order_and_repeats_do_not_leak_or_latch_a_phone_key() {
        let mut held = Held::default();
        let mut map = Bindings::default();
        let slot = TARGETS.iter().position(|t| t.2 == Action::Shot).unwrap();
        map.assign_key(slot, Some(b'S'));
        let s = usize::from(b'S');
        assert_eq!(
            held.event(s, true, false, &map, || false),
            Dispatch::Forward
        );
        assert_eq!(
            held.event(s, false, false, &map, || true),
            Dispatch::Forward
        );
        assert_eq!(
            held.event(s, true, false, &map, || true),
            Dispatch::Invoke(Action::Shot)
        );
        assert_eq!(held.event(s, true, true, &map, || false), Dispatch::Consume);
        assert_eq!(
            held.event(s, false, false, &map, || false),
            Dispatch::Consume
        );
        assert_eq!(
            held.event(s, true, false, &map, || false),
            Dispatch::Forward
        );
        for other in [
            0x09,
            0x1b,
            0x71,
            0x11,
            0x10,
            0x5b,
            0x5c,
            0x6a,
            0x41,
            usize::MAX,
        ] {
            assert_eq!(
                held.event(other, true, false, &map, || panic!(
                    "unassigned combo checked"
                )),
                Dispatch::Forward
            );
        }
    }

    #[test]
    fn native_menu_commands_round_trip_across_both_mouse_buttons_and_all_chords() {
        let base = Bindings::default();
        let menu = menu(base).unwrap();
        assert!(
            changed(base, 0).is_none()
                && changed(base, DONE).is_none()
                && changed(base, usize::MAX).is_none()
        );
        unsafe {
            for slot in 0..2 {
                let sub = GetSubMenu(menu.0, slot as i32);
                assert_eq!(GetMenuItemCount(Some(sub)), MOUSE_CHOICES as i32);
                for i in 0..MOUSE_CHOICES {
                    let id = GetMenuItemID(sub, i as i32) as usize;
                    let next = changed(base, id).unwrap();
                    assert_eq!(next.side(slot), i.checked_sub(1).map(|j| TARGETS[j].2));
                    assert_eq!(next.side(1 - slot), base.side(1 - slot));
                }
            }
            for n in 0..TARGETS.len() {
                let commands = GetSubMenu(menu.0, 4 + n as i32);
                assert!(IsMenu(commands).as_bool());
                let mut count = 0;
                for group in 1..=3 {
                    let letters = GetSubMenu(commands, group);
                    for li in 0..GetMenuItemCount(Some(letters)) {
                        let id = GetMenuItemID(letters, li) as usize;
                        let next = changed(base, id).unwrap();
                        assert_eq!(next.key_for(n), Some(LETTERS[count]));
                        assert_eq!(
                            changed(next, GetMenuItemID(commands, 0) as usize),
                            Some(base)
                        );
                        assert_eq!(changed(next, RESET), Some(base));
                        count += 1;
                    }
                }
                assert_eq!(count, LETTERS.len());
            }
        }
    }
    #[test]
    fn side_button_uses_the_same_guards_as_the_visible_keyboard_button() {
        let mut app = App::new(
            HWND_MESSAGE,
            Preferences::read(&serde_json::Value::Null),
            1.,
        );
        app.ui.mode = Mode::Live;
        app.prefs.bindings.set_side(1, Some(Action::Keyboard));
        app.ui.view_only = true;
        app.side_button(XBUTTON2);
        assert!(!app.ui.keyboard);
        app.ui.view_only = false;
        app.ui.locked = true;
        app.side_button(XBUTTON2);
        assert!(!app.ui.keyboard);
        app.ui.locked = false;
        app.right = true;
        app.side_button(XBUTTON2);
        assert!(!app.ui.keyboard);
        app.right = false;
        app.side_button(XBUTTON2);
        assert!(app.ui.keyboard);
        app.side_button(XBUTTON2);
        assert!(!app.ui.keyboard);
    }
}
