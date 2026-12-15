# Preview 8 verification

This is a record of local checks for the Windows preview. The test machine was a Linux x86-64 cloud computer. No personal phone or physical Windows laptop was attached.

## Functional checks

| Check | Result | What it establishes |
| --- | --- | --- |
| Rust tests in this repository | 126 core tests and 55 Linux viewer tests passed | Device logic, pairing fixtures, capture rules, layout, gestures, buffering and rotation |
| Windows x64 test binary under Wine | 126 core tests and 56 viewer tests passed | Windows-specific logic including focus, capture, the close path and stale discovery responses. Some tests also run on Linux. |
| ARM64 Windows Clippy | Passed with warnings denied | Type checks and lints for all native Rust targets |
| HEVC decoder on Linux | 60 synthetic frames passed | Six input and output combinations, including padded 8-bit and 10-bit 1328 × 2880 frames cropped to 1320 × 2868. Checks include flush, distinct output and buffer boundaries. |
| AAC-ELD decoder on Linux | Left, right and silent fixtures passed | Correct channel and sample counts. No Windows speaker was attached. |
| Workflow validation | actionlint passed | Workflow syntax and static checks. This is separate from executing a hosted runner. |

The RustSec review covered 246 dependency entries. The [two remaining advisories](../SECURITY.md) include one flagged in the Windows ARM64 target check. The 8.30.1 Gitleaks scan found no known secret patterns in the publication directory. Neither check proves that all defects are absent.

Both per-user installers were cross-built on Linux. The installer builder checked each EXE and decoder's target machine, SHA-256 manifest and all extracted payload files. Installation, uninstallation and upgrade on Windows hardware remain untested.

## Rotation benchmark

The previous renderer wrote pixels a full row apart. The replacement processes 8 × 8 tiles, handles partial tiles and reuses a rotated image for repaints until another frame arrives. It releases this scratch buffer on minimize. At 1320 × 2868 a single 32-bit rotation buffer occupies about 14.4 MiB.

The table shows one run of the rotation function on synthetic 32-bit pixels. Both versions ran alternately on identical buffers for 31 iterations after warmup, with Rust optimization level 2. Pixel output matched. The table reports median elapsed time in milliseconds.

| Rotation | Previous | Preview 8 |
| --- | ---: | ---: |
| 90° | 7.225 | 5.480 |
| 270° | 7.152 | 3.964 |
| 180° | 3.487 | 1.323 |

This measures CPU image rotation alone. The normal portrait path skips this operation. No claim about end-to-end latency, frame rate, CPU percentage or battery life on Snapdragon follows from this benchmark.

## Checks to repeat on real hardware

1. On Windows on Arm and Intel/AMD, [install, update and uninstall](../installer/README.md) the matching package using test data. Verify that user settings survive.
2. With an unlocked test phone, open Calculator. Check USB and Wi-Fi separately. Wake a saved device after a missed search and confirm that the app waits for an explicit viewing action.
3. Rotate during a scroll or a drag. Verify that a stale tap does not hit the next screen. Switch applications while typing, then close during a recording. Confirm that keys release and the MP4 opens.
4. Compare static, scrolling and minimized runs using [the measurement procedure](../BUILDING.md#measure-the-viewer-on-windows). Check whether audio duplicates on the phone and PC.
5. Review [dependency limitations](../SECURITY.md) before distributing builds. The unsigned preview and the media adapter still require hardware and driver testing.
