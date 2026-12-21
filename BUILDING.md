# Building and testing DeviceSteer for Windows

Use the checked-in Cargo.lock. The [patched idevice source](vendor/idevice/DEVICESTEER.md) is included in this checkout. The initial build downloads the remaining dependencies from crates.io. The app does not need a cloud service or an AI account.

## Run the Rust tests

With current stable Rust and Cargo installed (at least Rust 1.89), run these commands in the repository root.

```sh
cargo test --workspace --locked
cargo build --locked --bin devicesteer-native
```

On Windows, install the Visual Studio C++ build tools and Windows SDK for your architecture. Use the native Rust MSVC toolchain. The executable in target/debug can use the Windows player if you click the decoder name under the viewer title until it says **Windows** and have system HEVC support. For the default decoder, put the matching DeviceSteerHEVC.dll beside the executable.

On Linux the binary renders test images. Create the output directory first.

```sh
mkdir -p target/examples
cargo run --locked -p devicesteer-native -- target/examples
```

The [GitHub Actions workflow](.github/workflows/native.yml) uses standard public-repository runners on Windows 11 Arm, Windows x64 and Ubuntu. It has read-only permissions and no release or upload step. It skips private repositories. The Windows jobs check the Rust binary's PE architecture. They do not require an iPhone or install a driver.

## Build the distributable packages

Use Linux x86-64, Bash, stable Rust with Clippy, [LLVM-MinGW UCRT](https://github.com/mstorsjo/llvm-mingw/releases) on PATH, Python 3.11 or later, make, curl, xz, NSIS 3.11 and 7-Zip. The x64 codec also needs NASM. The commands below assume the default target directory.

```sh
rustup target add aarch64-pc-windows-gnullvm x86_64-pc-windows-gnullvm
rustup component add clippy
bash scripts/build-native-arm64.sh
python3 scripts/build-installer.py target/DeviceSteer-Preview25-ARM64.zip
bash scripts/build-native-x64.sh
python3 scripts/build-installer.py target/DeviceSteer-Preview25-x64.zip
```

Each script builds the native EXE and a separate DLL, checks the architecture and collects license texts. The installer builder extracts the finished installer and compares the payload with the original ZIP. See [installer checks](installer/README.md).

The build fetches the unmodified FFmpeg archive and verifies its SHA-256 before extraction. To use an accompanying source bundle with the archive already included, set `export HEVC_BUILD_DIR="$PWD/vendor"` first. When redistributing compiled packages, provide the corresponding sources, licenses and relinking instructions described in [the codec notice](crates/native/codec/NOTICE.txt).

## Exercise the codecs

Install GCC and an FFmpeg executable with libx265 on Linux. The tests create synthetic frames and stereo samples locally.

```sh
export HEVC_BUILD_DIR="$PWD/target/hevc"
bash scripts/build-hevc.sh linux
python3 scripts/test-hevc.py "$HEVC_BUILD_DIR/linux/libhevc.so"
python3 scripts/test-audio.py "$HEVC_BUILD_DIR/linux/libhevc.so"
```

To compare the old frame copy with the mapped conversion, run the command below. It alternates seven pairs of isolated processes per pixel format and checks matching pixels and buffer guards. This Linux fixture uses CPU memory to simulate the padded rows of a mapped texture. It excludes the Windows driver, GPU surfaces and other viewer allocations.

```sh
python3 scripts/test-hevc.py "$HEVC_BUILD_DIR/linux/libhevc.so" --measure-readback
```

## Measure the viewer on Windows

Start one copy of the viewer. In PowerShell, run the read-only measurement script while scrolling for 30 seconds. It reports process CPU as a percentage of total machine capacity and memory in MiB. It never reads the screen or pairing records.

```powershell
./crates/native/Measure-DeviceSteer.ps1 -Scenario Scrolling -Seconds 30
```

For a real four-hour run, use the following command with one live viewer. The meter samples every 15 seconds for long runs and reports average private commit in the final five minutes minus the first five minutes. A positive difference alone cannot diagnose a leak. Use a consistent workload, connection, window size and power mode. The script never captures phone content.

```powershell
./crates/native/Measure-DeviceSteer.ps1 -Scenario LongRun -Seconds 14400
```

Repeat at the same window size with a static screen and while minimized. Note the connection, decoder and preview size for each measurement. The on-screen p95 delay measures local processing. It excludes capture, network transit and display scanout. For a GPU comparison, keep the same preview size, decoder and frame limit, and record the displayed codec name for each run. Test with Direct GPU display off first, then enable it while stopped and reconnect.
