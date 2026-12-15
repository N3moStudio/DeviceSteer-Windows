# Security and privacy

Pair only on a network you trust. Keep physical access to the phone. This viewer uses iOS developer services and can send input to a paired device. Remove unused pairings on the phone. Do not expose developer services directly to the internet.

Never post the contents of `%LOCALAPPDATA%\local.devicesteer.viewer`. It can contain pairing keys. Uninstall keeps this state, your preferences and saved captures. Clipboard sync is optional per session. A minimized session may keep running.

Use GitHub's private vulnerability reporting feature if available. If it is unavailable, ask the maintainer for a private reporting channel without posting sensitive details publicly.

## Dependency review for Preview 9

The [pinned idevice update](https://github.com/jkcoxson/idevice/commit/49e95846aede47a819177fcd51fcfbf92f1087a1) brings in curve25519-dalek 5.1.0. This resolves [RUSTSEC-2026-0620](https://rustsec.org/advisories/RUSTSEC-2026-0620.html). A locally generated Preview 8 pairing record loaded in the updated library with the same identity and matching keys. Physical pairing and reconnect tests remain necessary.

[RUSTSEC-2023-0071](https://rustsec.org/advisories/RUSTSEC-2023-0071.html) remains open for rsa 0.9.10, including in the ARM64 dependency check. The advisory describes timing leakage in RSA operations. Both pairing features in the pinned device library still require the 0.9 series. The advisory lists the 0.10 series as patched. The review did not establish exploitability in this viewer.

RustSec also lists chrono and ttf-parser as unmaintained. No advisories are suppressed. Repeat the lockfile check with `cargo audit` after installing cargo-audit. A dependency check does not certify the app, Windows drivers or the multimedia library.
