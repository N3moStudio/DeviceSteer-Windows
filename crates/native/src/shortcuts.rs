//! App-local shortcuts. Always leave Settings available on F2. Assigning
//! an occupied key swaps the two commands so neither becomes unreachable.
use crate::ui::Action;
use serde_json::{Value, json};

const FIRST: usize = 0x70;
const SETTINGS: usize = 0x71;
const LABELS: [&str; 12] = [
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
];

// F1 starts unassigned. Its vacant slot follows the command moved onto F1.
pub const KEYS: [usize; 11] = [
    0x70, 0x72, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x7b,
];
pub const ACTIONS: [(usize, &str); 10] = [
    (0x72, "Save screenshot"),
    (0x73, "Start or stop recording"),
    (0x74, "Refresh devices"),
    (0x75, "App Switcher"),
    (0x76, "Reverse scrolling"),
    (0x77, "Change decoder"),
    (0x78, "Lock or wake"),
    (0x79, "Always on top"),
    (0x7a, "Phone only"),
    (0x7b, "Control Center / Shift for notifications"),
];

pub fn key_name(physical_vk: usize) -> &'static str {
    LABELS
        .get(physical_vk.wrapping_sub(FIRST))
        .copied()
        .unwrap_or("")
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Shortcuts {
    // Index by physical F-key. Store the virtual key of the original command.
    commands: [u8; 12],
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            commands: std::array::from_fn(|i| (FIRST + i) as u8),
        }
    }
}

impl Shortcuts {
    pub fn resolve(&self, physical_vk: usize) -> usize {
        self.commands
            .get(physical_vk.wrapping_sub(FIRST))
            .map_or(physical_vk, |&k| usize::from(k))
    }

    pub fn key(&self, default_vk: usize) -> usize {
        self.commands
            .iter()
            .position(|&k| usize::from(k) == default_vk)
            .map_or(default_vk, |i| FIRST + i)
    }

    pub fn label(&self, default_vk: usize) -> &'static str {
        key_name(self.key(default_vk))
    }

    pub fn assign(&mut self, default_vk: usize, physical_vk: usize) -> bool {
        if !ACTIONS.iter().any(|&(vk, _)| vk == default_vk) || !KEYS.contains(&physical_vk) {
            return false;
        }
        let old = self.key(default_vk);
        self.commands.swap(old - FIRST, physical_vk - FIRST);
        true
    }

    // Store portable F-key numbers in physical-key order, including the blank.
    // Reject the entire mapping if any slot is invalid or duplicated.
    pub fn write(&self) -> Value {
        Value::Array(
            self.commands
                .iter()
                .map(|&v| Value::from(usize::from(v) - FIRST + 1))
                .collect(),
        )
    }

    pub fn read(v: &Value) -> Self {
        let Some(keys) = v.as_array().filter(|a| a.len() == LABELS.len()) else {
            return Self::default();
        };
        let mut keys_out = Self::default();
        let mut seen = [false; 12];
        for (out, key) in keys_out.commands.iter_mut().zip(keys) {
            let Some(n) = key.as_u64().filter(|n| (1..=12).contains(n)) else {
                return Self::default();
            };
            let idx = n as usize - 1;
            if std::mem::replace(&mut seen[idx], true) {
                return Self::default();
            }
            *out = (FIRST + idx) as u8;
        }
        if keys_out.resolve(SETTINGS) != SETTINGS {
            return Self::default();
        }
        keys_out
    }
}

// Keep the pointer and chord mappings independent of the legacy function-key
// permutations. Stable names in the file are never interpreted as key strokes.
pub const TARGETS: [(&str, &str, Action); 13] = [
    ("back", "Back", Action::Back),
    ("home", "Home", Action::Home),
    ("apps", "App Switcher", Action::Switcher),
    ("controls", "Control Center", Action::Controls),
    ("alerts", "Notifications", Action::Alerts),
    ("screenshot", "Save screenshot", Action::Shot),
    ("record", "Start or stop recording", Action::Record(true)),
    ("pin", "Always on top", Action::Pin),
    ("float", "Phone only", Action::Float),
    ("study", "Study mode", Action::Study),
    ("share", "Quick share", Action::Share),
    ("keyboard", "Toggle keyboard", Action::Keyboard),
    ("settings", "Settings", Action::Tools),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bindings {
    // One nonzero virtual-key code per assigned command. Every key here is
    // Ctrl+Shift plus an ASCII letter or a top-row digit. No global hotkeys.
    keys: [u8; TARGETS.len()],
    mouse: [Option<Action>; 2],
}

impl Default for Bindings {
    fn default() -> Self {
        Self {
            keys: [0; TARGETS.len()],
            mouse: [Some(Action::Back), None],
        }
    }
}

impl Bindings {
    pub fn side(self, slot: usize) -> Option<Action> {
        self.mouse.get(slot).copied().flatten()
    }
    pub fn set_side(&mut self, slot: usize, action: Option<Action>) -> bool {
        let Some(item) = self.mouse.get_mut(slot) else {
            return false;
        };
        if action.is_some_and(|a| !TARGETS.iter().any(|(_, _, cmd)| *cmd == a)) {
            return false;
        }
        *item = action;
        true
    }
    pub fn key_for(&self, index: usize) -> Option<u8> {
        self.keys.get(index).copied().filter(|&v| v != 0)
    }
    pub fn lookup(&self, key: u8) -> Option<usize> {
        if key == 0 {
            return None;
        }
        self.keys.iter().position(|&v| v == key)
    }
    pub fn assign_key(&mut self, index: usize, key: Option<u8>) -> bool {
        if index >= self.keys.len() {
            return false;
        }
        if let Some(v) = key {
            if !v.is_ascii_uppercase() && !v.is_ascii_digit() {
                return false;
            }
            if let Some(other) = self.lookup(v) {
                self.keys.swap(index, other);
                return true;
            }
        }
        self.keys[index] = key.unwrap_or_default();
        true
    }

    pub fn write(&self) -> Value {
        let mut keys = json!({});
        for (i, (name, _, _)) in TARGETS.iter().enumerate() {
            if let Some(v) = self.key_for(i) {
                keys[*name] = Value::String(char::from(v).into());
            }
        }
        let mouse = self.mouse.map(|slot| {
            TARGETS
                .iter()
                .find(|(_, _, cmd)| Some(*cmd) == slot)
                .map_or("off", |(id, _, _)| *id)
        });
        json!({"mouse":mouse, "ctrl_shift": keys})
    }
    pub fn read(v: &Value) -> Self {
        let mut out = Self::default();
        if let Some(mouse) = v["mouse"].as_array().filter(|items| items.len() == 2) {
            for (slot, val) in mouse.iter().enumerate() {
                if val == "off" {
                    out.mouse[slot] = None;
                } else if let Some(&(_, _, cmd)) = TARGETS.iter().find(|(name, _, _)| val == *name)
                {
                    out.mouse[slot] = Some(cmd);
                }
            }
        }
        // Invalid chords never shadow normal typing. Reject duplicate keys
        // as a group instead of guessing which command the user intended.
        for (i, (name, _, _)) in TARGETS.iter().enumerate() {
            let key = &v["ctrl_shift"][*name];
            if key.is_null() {
                continue;
            }
            let Some(letter) = key
                .as_str()
                .filter(|s| s.len() == 1)
                .map(|s| s.as_bytes()[0])
            else {
                continue;
            };
            if out.lookup(letter).is_some() {
                out.keys.fill(0);
                break;
            }
            out.assign_key(i, Some(letter));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extra_shortcuts_are_opt_in_and_independent_of_existing_function_keys() {
        let mut b = Bindings::read(&Value::Null);
        assert_eq!(b, Bindings::default());
        assert_eq!(b.side(0), Some(Action::Back));
        assert_eq!(b.side(1), None);
        assert!(!b.set_side(2, Some(Action::Home)));
        assert!(!b.set_side(0, Some(Action::Pair)));
        assert!(!b.assign_key(usize::MAX, Some(b'S')));
        for (index, &(_, _, cmd)) in TARGETS.iter().enumerate() {
            assert!(b.set_side(index % 2, Some(cmd)));
            assert_eq!(b.side(index % 2), Some(cmd));
            for key in (b'A'..=b'Z').chain(b'0'..=b'9') {
                assert!(b.assign_key(index, Some(key)));
                assert_eq!(b.lookup(key), Some(index));
                assert_eq!(Bindings::read(&b.write()), b);
            }
        }
        assert!(b.assign_key(0, Some(b'A')));
        assert!(b.assign_key(1, Some(b'B')));
        assert!(b.assign_key(0, Some(b'B')));
        assert_eq!(b.key_for(1), Some(b'A'));
        assert!(b.assign_key(1, None));
        assert_eq!(b.lookup(b'A'), None);
        assert!(b.set_side(0, None));
        assert_eq!(Bindings::read(&b.write()), b);
    }

    #[test]
    fn invalid_combinations_never_change_typing_or_bind_hidden_commands() {
        let mut b = Bindings::default();
        for key in 0..=255u8 {
            if !key.is_ascii_digit() && !key.is_ascii_uppercase() {
                assert!(!b.assign_key(0, Some(key)));
            }
        }
        assert_eq!(b, Bindings::default());
        for bad in [
            json!({"home":"A","back":"A"}),
            json!({"home":"a","record":"ESC","stop":"Q"}),
            json!({"home":"\t","screenshot":"!"}),
            json!(42),
        ] {
            let mut b = Bindings::read(&json!({"mouse":["off","apps"],"ctrl_shift":bad}));
            assert_eq!(b.mouse, [None, Some(Action::Switcher)]);
            b.mouse = Bindings::default().mouse;
            assert_eq!(b, Bindings::default());
        }
    }

    #[test]
    fn swapping_function_keys_keeps_each_command_available_after_reload() {
        for (action, _) in ACTIONS {
            for key in KEYS {
                let mut options = Shortcuts::default();
                assert!(options.assign(action, key));
                let loaded = Shortcuts::read(&options.write());
                assert_eq!(loaded, options);
                assert_eq!(loaded.resolve(key), action);
                assert_eq!(loaded.resolve(action), key);
                assert_eq!(loaded.label(action), key_name(key));
                for vk in FIRST..(FIRST + LABELS.len()) {
                    assert_eq!(loaded.key(loaded.resolve(vk)), vk);
                }
            }
        }
    }

    #[test]
    fn the_spare_slot_follows_reassignments_and_reserved_keys_are_unchanged() {
        let mut options = Shortcuts::default();
        assert!(options.assign(0x79, FIRST));
        assert!(options.assign(0x73, 0x79));
        assert!(options.assign(0x7b, FIRST));
        assert_eq!(options.label(0x79), "F12");
        assert_eq!(options.label(0x73), "F10");
        assert_eq!(options.label(0x7b), "F1");
        assert_eq!(options.resolve(0x73), FIRST);
        let before = options;
        for k in [SETTINGS, 0x09, 0x1b, 0x4b, 0xa6, usize::MAX] {
            assert!(!options.assign(k, FIRST));
            assert!(!options.assign(0x73, k));
            assert_eq!(options.resolve(k), k);
        }
        assert_eq!(options, before);
        assert_eq!(options, Shortcuts::read(&options.write()));
    }

    #[test]
    fn missing_broken_or_ambiguous_bindings_restore_defaults() {
        for invalid in [
            Value::Null,
            json!({"F2":3}),
            json!([1, 2, 3]),
            json!([2, 1, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]),
            json!([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 11]),
            json!([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13]),
            json!([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, "12"]),
            json!([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 0]),
        ] {
            assert_eq!(Shortcuts::read(&invalid), Shortcuts::default());
        }
    }
}
