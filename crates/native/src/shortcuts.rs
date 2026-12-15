//! App-local function keys. Always leave Settings available on F2. Assigning
//! an occupied key swaps the two commands so neither becomes unreachable.
use serde_json::Value;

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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
