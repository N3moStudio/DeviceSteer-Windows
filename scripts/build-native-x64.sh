#!/usr/bin/env bash
# Portable viewer for Intel and AMD PCs. Run on Linux with LLVM-MinGW UCRT,
# NASM, Python 3.11+ and Rust stable with the x86_64-pc-windows-gnullvm target.
set -euo pipefail
cd "$(dirname "$0")/.."
target=x86_64-pc-windows-gnullvm
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang
export CC_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang
export AR_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-ar
export RC_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-windres
export WINDRES=x86_64-w64-mingw32-windres
export CARGO_PROFILE_RELEASE_OPT_LEVEL=2 CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_STRIP=debuginfo
export CARGO_NET_GIT_FETCH_WITH_CLI=true
bash scripts/build-hevc.sh x64
cargo clippy --locked --target "$target" --release -p devicesteer-native -- -D warnings
cargo build --locked --target "$target" --release -p devicesteer-native
python3 scripts/package-native.py x64
