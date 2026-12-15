# Preview 12 verification

Local testing used Linux x86-64, a Windows x64 build under Wine, and Windows cross-compilers. No physical iPhone or Windows laptop was attached. See [GitHub Actions](https://github.com/N3moStudio/DeviceSteer-Windows/actions) for the native Windows jobs for each commit.

## Preview 12 changes

- The recording tests use synthetic packets. The x64 worker under Wine wrote 48 HEVC frames and 94 AAC-LC packets. FFmpeg decoded the MP4, and the tracks started at zero with end times within one 48 kHz sample of each other. A leading pause, left channel, gap and right channel were verified. Turning audio off and using the older DLL both produced playable video-only files.
- Additional tests cover cancellation before the first independent frame, frame timeouts, stereo packing, dropped audio and a sender clock reset. The MP4 tests check track time bases, orientation and seek points across interleaved audio chunks.
- Simulated conversion times check the automatic GPU decision, including slower hardware paths and inconclusive trials. This does not predict Snapdragon performance.
- Settings tests exercise keyboard and pointer targets at four scales, the bounded history, disabled options, and a Windows message-only window for tab, hide, show and close events. The checked-in screenshots use generated sample data.
- Discovery tests separate an unanswered request from failed browsing, validate the selected saved identity and preserve a typed reason without exposing connection details.

## Preview 11 changes

- Reconnect tests pass a matching discovery reply forward on the first attempt and reject a removed or replaced pairing, a different selected device and a mismatched device record. The viewer still performs normal pair verification when opening the tunnel.
- A zoom test feeds fine trackpad deltas and a burst of 500 further wheel events. The tests check the latest anchor, bounded scale, cancellation, direction changes and separation across focus changes. The 60 ms timer controls the first dispatch. The phone takes additional time to perform a pinch.
- A 1320 × 2868 synthetic buffer test releases spare storage while retaining both the current and pending images. Each full-size 32-bit allocation with padding uses 15,143,104 bytes. A Windows message test checks that recent frames keep the spare, idle frames allow it to be reclaimed and minimizing stops the timer. Windows checks every three seconds during activity. A quiet viewer normally drops the spare after three to six seconds. The allocator and OS determine when the process working set changes.
- Recovery tests allow stop commands for recording, clipboard sync, dimming and duplicated audio. New capture requests, input and enabling these options remain blocked during recovery.

## Reconnect, input and rendering

- A scratch compatibility test generated a synthetic record with the Preview 8 dependency. It checked the identifier, discovery identity, public key and corresponding signing key during 50 successive device description changes. The Preview 11 pairing file remained byte-for-byte identical. No personal pairing records were used.
- The store tests cover an incomplete replacement, a corrupt record, a failed metadata write and a deleted pairing. The setup tests verify that a timeout leaves the phone visible and that a response for another phone cannot update the selected row.
- The Windows message tests exercise stale discovery events, a missing pairing, a matching saved phone, and minimizing during an explicit reconnect. Discovering a phone leaves the app idle. None of these tests pairs with a physical iPhone.
- The scroll tests cover both axes, reversals, the screen edges, and the quiet period before lifting. With a 440 × 956 point fixture, three standard notches travel about 372.84 points. A subsequent notch travels about 124.28 points. Drag tests check command order and release coordinates.
- The adaptive pacing tests exercise small updates, expensive conversions, manual limits, interaction and restore. With statistics off, a simulated direct display suppressed 120 routine window notifications. Forced updates, recovery and software fallback still notify the window. A second packet loss cannot erase a valid early display acknowledgement for the next clean frame.
- The release tests use local response fixtures, including incorrect architectures and unexpected asset URLs. They do not contact GitHub. Bluetooth preference tests use synthetic IDs.

## Earlier scroll measurements from Preview 9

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
| Linux Rust tests | 140 core and 98 viewer tests passed |
| Windows x64 under Wine | 140 core and 107 viewer tests passed |
| ARM64 Windows Clippy | Passed for all targets with warnings denied |
| Synthetic HEVC | 60 frames passed with 8-bit and 10-bit input, cropping, scaling, flush and buffer guards |
| Windows x64 decoder DLL under Wine | With software decoding, Direct GPU display returned unavailable. The same 1320 × 2868 visible frame rendered successfully into memory. |
| AAC-ELD | Left, right and silent fixtures passed |
| Pairing compatibility | A synthetic pairing serialized by the Preview 8 library was read by the updated library. Its identifier, public key, corresponding signing key and discovery identity matched. |
| Offline layouts | The renderer generated 13 viewer screens and three settings views. Minimum-size button tests cover all ten locales. Native menus require Windows. |
| Dependency audit | [One unresolved advisory](../SECURITY.md) across 252 lockfile entries. No advisories suppressed. |
| Publication checks | actionlint passed. Gitleaks found no known secret patterns in the source directory. |

## Checks to repeat on hardware

1. Install over Preview 11 and verify the selected device and settings survive. Follow the [installer checklist](../installer/README.md) for uninstall tests.
2. In Settings on an unlocked phone, scroll one notch, reverse several times and make a slow two-finger drag. Check for accidental taps, missed movements and motion after release. Repeat over USB and Wi-Fi. In Photos, hold Ctrl and rotate the wheel for a second, then switch away and check that zoom stops.
3. Use [the measurement procedure](../BUILDING.md#measure-the-viewer-on-windows) for the same static, scrolling, resizing and minimized cases. Compare the default path and **Direct GPU display** at the same resolution. Check the codec label, colors, rotation, rounded corners, keyboard focus and a static screen immediately after restoring.
4. Wake a saved phone after more than a minute and confirm discovery leaves the viewer idle. Choose Reconnect while the phone is asleep, then unlock it on the same Wi-Fi. Verify that viewing starts without a new code. Repeat with Cancel and confirm viewing stays off.
5. Test Bluetooth with a working device and an unavailable device. Confirm failed connections preserve the previous audio setting. Test a local video and select the PC as the iPhone media output. Check that recordings finish normally when closing the viewer.
6. With a local clip playing, enable **Include iPhone audio**, disable speaker duplication and press F4. Verify the viewer keeps its connection, press F4 again, then play the file and check speech synchronization. If the dot stays amber for six seconds, try **Restart & record** and confirm the next session has automatic recording off. Repeat with a silent clip.
7. Compare the default GPU decision with both fixed conversion modes under the same load. Check the settings window at laptop and external monitor scaling and make sure keyboard input stays local while it has focus.
8. Check the **F2 → All tools → Updates** status on Windows with and without network access. Verify startup checking remains off until explicitly enabled.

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
