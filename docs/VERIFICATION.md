# Preview 9 verification

Local testing used Linux x86-64, a Windows x64 build under Wine, and Windows cross-compilers. No physical iPhone or Windows laptop was attached. See [GitHub Actions](https://github.com/N3moStudio/DeviceSteer-Windows/actions) for the native Windows jobs for each commit.

## Scroll behavior

The same simulated wheel notch was passed to Preview 8 and Preview 9 at the center of a 440 × 956 point display, with default speed and a wheel delta of −120. Both traveled 124.28 points. The first movement decreased from 36.04 to 14.91 points. The new algorithm spaces updates from the start of each step, includes the time spent sending the previous step and limits how much a late update can move.

| Simulated work per step | Preview 8 motion | Preview 9 motion | Largest step in Preview 8 | Largest step in Preview 9 |
| --- | ---: | ---: | ---: | ---: |
| 0 ms | 126 ms | 144 ms | 36.04 pt | 22.74 pt |
| 6 ms | 180 ms | 144 ms | 36.04 pt | 22.74 pt |
| 20 ms | 306 ms | 198 ms | 36.04 pt | 31.36 pt |

Motion time runs from the first movement to the last scheduled movement. It excludes the final pause before lifting, network jitter, Windows scheduling and iOS processing. The zero-delay case takes 18 ms longer for a gentler start. These are deterministic timing simulations. They cannot predict the actual frame rate or input latency on a laptop.

## Local checks

| Check | Result |
| --- | --- |
| Linux Rust tests | 127 core and 61 viewer tests passed |
| Windows x64 under Wine | 127 core and 64 viewer tests passed |
| ARM64 Windows Clippy | Passed for all targets with warnings denied |
| Synthetic HEVC | 60 frames passed with 8-bit and 10-bit input, cropping, scaling, flush and buffer guards |
| Windows x64 decoder DLL under Wine | With software decoding, Direct GPU display returned unavailable. The same 1320 × 2868 visible frame rendered successfully into memory. |
| AAC-ELD | Left, right and silent fixtures passed |
| Pairing compatibility | A synthetic pairing serialized by the Preview 8 library was read by the updated library. Its identifier, public key, corresponding signing key and discovery identity matched. |
| Offline layouts | All ten generated sample images matched Preview 8 byte for byte. These samples exclude native menus. |
| Dependency audit | [One unresolved advisory](../SECURITY.md) across 252 lockfile entries. No advisories suppressed. |
| Publication checks | actionlint passed. Gitleaks found no known secret patterns in the source directory. |

## Checks to repeat on hardware

1. Install over Preview 8 and verify the selected device and settings survive. Follow the [installer checklist](../installer/README.md) for uninstall tests.
2. In Settings on an unlocked phone, scroll one notch, reverse several times and make a slow two-finger drag. Check for accidental taps, missed movements and motion after release. Repeat over USB and Wi-Fi.
3. Use [the measurement procedure](../BUILDING.md#measure-the-viewer-on-windows) for the same static, scrolling, resizing and minimized cases. Compare the default path and **Direct GPU display** at the same resolution. Check the codec label, colors, rotation, rounded corners, keyboard focus and a static screen immediately after restoring.
4. Wake a saved phone after the laptop sleeps. Check discovery before viewing. Confirm the viewer never starts a session by itself.
5. Test Bluetooth with a working device and an unavailable device. Confirm failed connections preserve the previous audio setting. Test a local video and select the PC as the iPhone media output. Check that recordings finish normally when closing the viewer.

Direct GPU display is experimental and disabled by default. The software fallback check does not exercise a hardware swap chain. No end-to-end CPU, memory, battery, input latency or audio routing improvement has been measured on a Snapdragon laptop.

## Earlier rotation benchmark from Preview 8

The previous renderer wrote pixels a full row apart. The replacement processes 8 × 8 tiles, handles partial tiles and reuses a rotated image for repaints until another frame arrives. It releases this scratch buffer on minimize. At 1320 × 2868 a single 32-bit rotation buffer occupies about 14.4 MiB.

The table shows one run of the rotation function on synthetic 32-bit pixels. Both versions ran alternately on identical buffers for 31 iterations after warmup, with Rust optimization level 2. Pixel output matched. The table reports median elapsed time in milliseconds.

| Rotation | Previous | Preview 8 |
| --- | ---: | ---: |
| 90° | 7.225 | 5.480 |
| 270° | 7.152 | 3.964 |
| 180° | 3.487 | 1.323 |

This measures CPU image rotation alone. The normal portrait path skips this operation. No claim about end-to-end latency, frame rate, CPU percentage or battery life on Snapdragon follows from this benchmark.
