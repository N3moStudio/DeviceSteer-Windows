# Security and privacy

Pair only on a network you trust. Keep physical access to the phone. This viewer uses iOS developer services and can send input to a paired device. Remove unused pairings on the phone. Do not expose developer services directly to the internet.

Never post the contents of `%LOCALAPPDATA%\local.devicesteer.viewer`. It can contain pairing keys. Uninstall keeps this state, your preferences and saved captures. Clipboard sync is optional per session. A minimized session may keep running. Including audio in MP4 files is opt-in. If enabled with automatic recording, starting a viewing session can save screen contents and phone audio without another prompt. The viewer never opens the PC microphone.

Use GitHub's private vulnerability reporting feature if available. If it is unavailable, ask the maintainer for a private reporting channel without posting sensitive details publicly.

The local `preview-settings.json` stores per-phone display, speaker mode, connection and scrolling preferences keyed by a SHA-256 digest of the phone identifier. A digest is still a stable identifier. Keep the file private. Automatic recording preferences apply to all selected phones. Switching transports after a disconnect requires the same phone and does not restart recording or clipboard sync.

The viewer stages a new Wi-Fi credential file before replacing the previous file. A regular reconnect only updates optional device details. Treat backups of the pairing folder as sensitive. Laptop mode remembers one successful Bluetooth selection as SHA-256 digests of the Windows device ID and mirrored iPhone ID. DeviceSteer tries to reconnect that same pair automatically while viewing. The initial selection is yours. Windows cannot prove a Bluetooth display name belongs to the mirrored phone. Select **iPhone** in Audio to disable the receiver or forget the preferred device in the picker.

Hotspot gateway review reads local adapter information on demand. The suggested IP can be a router. Verify your own hotspot before confirming. A directed connection checks the saved pairing. No gateway address is added to settings.

The optional update check contacts the GitHub Releases API over HTTPS. Like any website, GitHub receives the connection's network address. The request includes no phone identifiers or pairing data. Checking on startup is disabled by default.

Window positions use a composite digest of the phone and monitor identifiers. Up to 64 layouts are stored locally. Privacy mode covers the visible mirror on application switch. It does not secure recordings, disable sharing, block other capture software or mute the speakers.

Optional update checks validate a public release, a newer version number and the expected GitHub installer asset for this CPU architecture. After confirmation the app hands the download to the browser. It never executes a downloaded installer. Check publisher trust and review the [signing and packaging notes](installer/README.md).

## Preview 17 controls

Startup connection and automatic USB preference are off initially. Startup stores a SHA-256 digest of the last viewed device identifier only when enabled. Automatic viewing requires a matching device and a verified identifier in the session. Private address sessions are excluded. Launching automatically does not start a recording.

View only blocks new phone input and clipboard writes to the phone. It does not censor the displayed screen, stop recording or prevent screenshots. Turning off sync does not undo transfers already in progress. Screenshots are saved to disk even after the preview disappears. Windows clipboard history and sync can retain copies. Use non-sensitive data when testing.

## Dependency review for Preview 16 and 17

The [pinned idevice update](https://github.com/jkcoxson/idevice/commit/49e95846aede47a819177fcd51fcfbf92f1087a1) brings in curve25519-dalek 5.1.0. This resolves [RUSTSEC-2026-0620](https://rustsec.org/advisories/RUSTSEC-2026-0620.html). A locally generated Preview 8 pairing record loaded in the updated library with the same identity and matching keys. Physical pairing and reconnect tests remain necessary.

[RUSTSEC-2023-0071](https://rustsec.org/advisories/RUSTSEC-2023-0071.html) remains open for rsa 0.9.10, including in the ARM64 dependency check. The advisory describes timing leakage in RSA operations. Both pairing features in the pinned device library still require the 0.9 series. The advisory lists the 0.10 series as patched. The pinned library uses RSA during USB certificate generation. The viewer's Wi-Fi verification path uses Ed25519 and X25519. Cargo rejected the 0.10 upgrade with the current dependency requirements. The review did not establish exploitability in this viewer.

RustSec also lists chrono and ttf-parser as unmaintained. No advisories are suppressed. Repeat the lockfile check with `cargo audit` after installing cargo-audit. A dependency check does not certify the app, Windows drivers or the multimedia library.
