# Security and privacy

Pair only on a network you trust. Keep physical access to the phone. This viewer uses iOS developer services and can send input to a paired device. Remove unused pairings on the phone. Do not expose developer services directly to the internet.

Never post the contents of `%LOCALAPPDATA%\local.devicesteer.viewer`. It can contain pairing keys. Uninstall keeps this state, your preferences and saved captures. Clipboard sync is optional per session. A minimized session may keep running.

Use GitHub's private vulnerability reporting feature if available. If it is unavailable, ask the maintainer for a private reporting channel without posting sensitive details publicly.

## Dependency review for Preview 8

After updating the Serde family and pin-project-lite, the RustSec check of the native workspace still reports two advisories through the pinned idevice dependency.

- [RUSTSEC-2023-0071](https://rustsec.org/advisories/RUSTSEC-2023-0071.html) concerns timing leakage in RSA operations. The dependency requires rsa 0.9, while the advisory lists 0.10 as the patched line. This is unresolved. The check did not establish exploitability in the viewer.
- [RUSTSEC-2026-0620](https://rustsec.org/advisories/RUSTSEC-2026-0620.html) concerns an AVX-512 implementation in curve25519-dalek. The locked 4.1.3 version requires nightly Rust for that backend. These builds use stable Rust, and ARM64 does not use x86 AVX-512. The dependency still appears in the lockfile report.

RustSec also lists chrono and ttf-parser as unmaintained. Moving the device library to new major cryptography dependencies needs pairing and reconnect tests on physical hardware. No advisories are suppressed. Repeat the lockfile check with `cargo audit` after installing cargo-audit. A dependency check does not certify the app, Windows drivers or the multimedia library.
