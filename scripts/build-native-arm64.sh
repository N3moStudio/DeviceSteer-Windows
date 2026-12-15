#!/usr/bin/env bash
# Run on Linux x86_64 with aarch64-w64-mingw32-clang (LLVM-MinGW UCRT),
# Python 3.11+ and Rust stable with the aarch64-pc-windows-gnullvm target.
set -euo pipefail
cd "$(dirname "$0")/.."
target=aarch64-pc-windows-gnullvm
export CARGO_TARGET_AARCH64_PC_WINDOWS_GNULLVM_LINKER=aarch64-w64-mingw32-clang
export CC_aarch64_pc_windows_gnullvm=aarch64-w64-mingw32-clang
export AR_aarch64_pc_windows_gnullvm=aarch64-w64-mingw32-ar
export RC_aarch64_pc_windows_gnullvm=aarch64-w64-mingw32-windres
export WINDRES=aarch64-w64-mingw32-windres
export CARGO_PROFILE_RELEASE_OPT_LEVEL=2 CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_STRIP=debuginfo
export CARGO_NET_GIT_FETCH_WITH_CLI=true
bash scripts/build-hevc.sh arm64
cargo clippy --locked --target "$target" --release -p devicesteer-native -- -D warnings
cargo build --locked --target "$target" --release -p devicesteer-native
python3 scripts/package-native.py
