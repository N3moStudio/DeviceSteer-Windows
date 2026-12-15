//! Where DeviceSteer keeps per-device state on the host.

use std::path::PathBuf;

/// The portable Windows viewer and its CLI have their own state. Never move pairing
/// material or preferences from another installation into this build.
pub fn state_dir() -> PathBuf {
    let base = if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
    };
    let base = base.unwrap_or_else(std::env::temp_dir);
    let dir = base.join(if cfg!(windows) { WINDOWS_DIR } else { "devicesteer" });
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Retain existing viewer pairings across native Windows updates.
const WINDOWS_DIR: &str = "local.devicesteer.viewer";

/// The file that names the screen-sharing client sessions whose streams may still run on `udid`.
pub(crate) fn media_marker(udid: &str) -> PathBuf {
    state_dir().join(format!("{udid}.media"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_profile_remains_compatible_with_earlier_previews() {
        assert_eq!(super::WINDOWS_DIR, "local.devicesteer.viewer");
    }
}
