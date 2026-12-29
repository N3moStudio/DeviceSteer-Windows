# Preview 29 verification

Local testing used Linux x86-64, a Windows x64 build under Wine, and Windows cross-compilers. No physical iPhone or Windows laptop was attached. See [GitHub Actions](https://github.com/N3moStudio/DeviceSteer-Windows/actions) for the native Windows jobs for each commit.

## Preview 29 checks

The manual-entry tests cover number-row and keypad mapping, rejection of unrelated keys, one pending key, expiration, cancellation and the four- and six-digit limits. Render tests exercise the lock controls in narrow and wide windows and their absence in Float. A Windows message-only window exercises focus changes, rapid input, minimization, session changes, lost lock state and recording during an attempt. These tests cannot establish that iOS accepts keys while locked.

To check on hardware, start with the paired iPhone unlocked and keep it in reach. Test USB first, then local Wi-Fi. Stay in Workspace and stop recording. Lock the phone, bring up **Enter Passcode** and check all dots are empty. Choose the matching length, wait for **Ready**, type only the first digit privately and verify exactly one dot fills on the physical iPhone. If the phone ignores it, cancel and finish on the phone. Avoid repeated attempts. To check cancellation, switch windows before typing any digits and verify the viewer stops listening. A reconnect must never resume entry. Report only transport, status label and whether one dot appeared. Never share a code or capture a real unlock.

## Preview 28 checks

Layout tests check that the initial sidebar positions survive moving, resizing and rotating the phone. They cover moving or resizing a single sidebar, hiding one or both, importing Preview 27 offsets, restoring positions after a restart and unplugging a display with different scaling. The native Windows test moves a hidden owner window, checks its two owned windows and recalculates the sidebar positions after each change.

For a live check, open Float, show the sidebars and leave them untouched. Alt+drag the phone, resize it from all four corners and rotate the iPhone. Each sidebar should stay at the same desktop coordinates, even if you move the phone underneath it. Drag one sidebar by its grip, resize the other with Ctrl+wheel and repeat. Hide one, use **Bring sidebars here**, and confirm only the visible sidebar returns to the phone. Show both, hide both and restart. Repeat after moving the viewer to a second display, if available.

## Preview 27 checks

The native Windows test creates a hidden top-level viewer, enters Float and sends activation and frame paint messages. It checks that the entire window remains usable for the phone, that the window remains eligible for app switching, and that leaving Float restores the caption. Other tests cover Windows keyboard and minimize handling, restoring older layouts without showing sidebars, taskbar commands, sidebar hit areas, and glyphs at fractional display scales.

On a Windows PC, open a live stream after upgrading and choose **Float**. Verify that only the phone appears. Use Alt+Tab to switch to another app and back while the phone displays a still screen. Repeat during video and after minimizing. Check the top edge for a caption and verify that Alt+drag, edge resizing and Esc still work. Use the thumbnail toolbar or tray menu to show the sidebars, reposition them, hide them, and restart. Check that the chosen visibility persists and that showing them again retains the layout. Repeat with the privacy cover enabled and with the pin off and on. The automated test does not operate the Windows shell or a physical iPhone.

## Preview 26 checks

The tests cover pairing layout and hit areas, minimize and cancel during pairing, retry priority when a connection arrives, and selection of a single active Wi-Fi adapter. Native Windows tests construct a DNS service record without advertising it and use a hidden window to check pin suspension and restoration. The separate loopback test exercises local discovery while a simulated phone enters a code.

On Windows, pin the viewer, enter full screen, switch to another app, then minimize and restore the viewer. Repeat during **Pair over Wi-Fi**. Check that Alt+Tab puts the chosen app in front and that minimizing keeps pairing active. Cancel from the taskbar while another app is in front. Confirm that the viewer restores the pin only after returning to its regular window in the foreground.

With an unlocked iPhone on the same trusted network, check **Other Devices** before and after **Try Windows discovery**. Select DeviceSteer, follow the phone prompts and confirm that the retry button disappears on connection. Complete pairing, close the app, then reopen it and reconnect. This requires physical devices. A successful announcement alone cannot verify delivery.

## Preview 25 checks

The Windows tests exercise the two rail slots in every visibility combination. They check that the rails leave pointer movement and hover messages on the phone alone, and that the tray offers to restore hidden rails in a floating session. The offline renderer draws the phone and two optional rails.

On a paired device, hover along the top and bottom of Float and Study for several seconds. Both edges should stay clear. Drag down from the clock and battery, then up from the bottom center. Hold Alt and drag the window. Hide both rails, then use **Show both rails** from the Windows tray icon. Confirm that rail positions and sizes survive. Return to Workspace with the expand button and repeat with Esc.

## Preview 24 checks

- The control repaint test compares the changed regions to a full render after Apps, Home, Alerts, leaving the controls, keyboard, Full screen, Fit and Settings. It requires that no partial repaint overlaps the mirror and that fewer than 20 percent of the window pixels are painted per transition. At 536 × 641, the Apps to Home transition painted 7,772 of 343,576 pixels. This measures the area drawn, not total CPU or screen latency.
- The scroll tests cover reversal, queued input and interruptible stationary reports. Four 16 ms samples and the final interval now take about 80 ms of scheduled time. The earlier path waited 65 ms before four more 16 ms waits. Windows scheduling and iPhone processing can add delay.
- Geometry tests exercise independent rail sizing, dots and hit areas, placement against work-area boundaries, centered edge drags and fixed opposite corners. Swipe tests cover the clock and battery, horizontal movement, taps, and the center of the screen. Other tests check tab selection after focus changes.
- The small-preview tests cover modest downscaling of 336 × 720 frames, flat colors, contrast on thin strokes, and preservation of straight edges and color channels. These tests exercise the CPU-backed filter.

On a paired device, play a video while moving the mouse between the navigation buttons and the background. Try a trackpad reversal and a tap immediately after scrolling. Compare small text in Float with Study at several display scales. Pull down from each corner. Check that moving the phone with Alt held does not tap the display. Resize from all four edges, open Settings twice and check that the viewer stays open. Repeat over Wi-Fi and USB. These device checks require the laptop and iPhone.

## Preview 23 checks

- The offline renderer checks the toolbar and hit targets across the compact, Workspace and wide layouts. The tests compare the entire viewer before and after receiving new network readings. A temporary message must leave the Workspace phone rectangle and targets unchanged.
- Unit tests check that each rail can be moved, resized, hidden and restored separately. They cover small displays, negative monitor coordinates and the taskbar work area. The Windows tests also exercise the right-click commands and saved layout.
- Connection tests cover diagnostic subscription changes, fresh sampling windows, cancellation, visibility, offline discovery and deferred USB scans. History tests cover explicit consent, old entries, report filtering, crash recovery and skipping unnecessary writes.
- Synthetic image tests check thin lines, color averages, cached output and the slow-filter fallback. The high-quality filter is limited to 650,000 output pixels. It falls back after four slow frames of at least 6 ms each, with faster samples reducing the counter.

For a hardware check, try a dense text page on a real phone over both USB and Wi-Fi. Compare stationary text, scrolling and taps in Workspace, Float and a maximized window. Check **Fit**, move each rail, hide both and restore them from the tray icon. Minimize and restore on a scaled secondary display. Confirm that manual reconnect can time out without entering a continuous search. Use **Settings → Connection** for a short diagnostic sample, then close it and compare idle CPU use. Synthetic renderings cannot establish live latency, device-specific power usage or display clarity.

## Preview 22 checks

The Windows renderer test paints alternating colors into an offscreen 32-bit bitmap. It checks both regular and floating layouts and verifies that the caller’s scaling mode and brush origin survive the draw. In a separate Wine comparison of the two GDI modes, a 1320 × 2868 test pattern reduced to 436 × 945 exceeded a two-level channel tolerance at every pixel with BLACKONWHITE and at zero pixels with HALFTONE. The same result held at 312 × 678. Both passed at 1:1. These measurements cover a synthetic pattern and do not estimate iPhone image quality or frame rate.

Auto pacing tests cover backlogs after missed deadlines, an always-ready receiver and the final frame after a burst. Navigation tests check the shortcut and the timing and cancellation of pending panel switches. Recovery tests cover intentional shutdown, keyboard focus, identity and a stale temporary file.

For a hardware check, use the bundled decoder over USB first. Look at Calculator and scroll a long Settings list in the maximized viewer, then compare Study mode. Use **Full viewer** or Escape to exit. Check **Back** in a nested Settings screen, then at a list root. Try **Controls → Alerts** and the reverse a second apart. Repeat over Wi-Fi. If a problem remains, report the viewer version and decoder label together with **Settings → Connection** and a 30-second scrolling benchmark. Avoid messages, pairing codes and other personal information in screenshots.

## Preview 21 checks

The compact renderer checks the primary button with a saved phone both online and offline, along with code retries, identity failures, timer expiry and the offline controls. Windows event tests exercise cancellation before and after the saved-device notification, a second selected phone, an inactive viewer, startup cancellation and one-shot return. Meter tests check smoothing and update frequency. The local mDNS test runs separately and uses synthetic services.

To validate on hardware, upgrade under the same Windows account and use a saved phone. Start the viewer with the phone offline, choose **Connect when nearby**, then wake the iPhone on home Wi-Fi. Verify the selected phone opens once with no recording. Repeat with **Cancel auto-connect** and confirm the viewer stays idle. On a phone that needs pairing, check the countdown, approve pairing and cancel during the post-save check. Confirm the new phone remains in the list. During playback compare the live strip to **Settings → Connection**. Keep pairing codes and phone identifiers out of reports.

## Preview 20 checks

With an isolated loopback observer and a synthetic TCP client, Preview 19 sent an mDNS goodbye while the test client waited at the code step. In the same test Preview 20 kept the service visible for the duration of the simulated verification delay and withdrew it on completion. This reproduces the premature withdrawal on the PC. Only a physical iPhone can confirm whether it caused a particular interruption.

To repeat the regression test on a host with IPv4 multicast on loopback, run `cargo test -p devicesteer-core --locked stays_visible_during_code_entry -- --ignored`. It uses a test service on UDP port 56884, simulates a connection and checks withdrawal after success, failure and cancellation. The Linux workflow runs it separately. The renderer tests also check that **Try Again** starts pairing after an interruption or timeout even when another saved phone exists.

For a hardware check, use a phone that needs a new pairing. Follow [the pairing steps](../crates/native/CONNECTIVITY.md#if-your-iphone-says-connection-interrupted). Leave the code screen open briefly and check that the phone still accepts the code. Confirm that **Reconnect** works after closing the viewer. Report only the stage and error title. No pairing secrets or screenshots of the code are needed.

## Preview 19 checks

The pairing tests cover single and bulk removal, invalid names, unreadable files, unexpected directories, changed records and stale viewer sessions. The Linux suite also checks symlink handling. UI tests cover small windows and distinguish retrying a new pairing from reconnecting a saved one.

A separate local test ran a publisher and a browser on IPv4 loopback using a synthetic service and a dedicated test port. Both offers were discovered, and the observer received withdrawal events after each cancellation. No physical iPhone or home or school network was involved.

For a hardware test use a spare pairing. Confirm Cancel leaves the phone saved. Forget it on the phone and then choose Forget this phone on the PC. Start Pair over Wi-Fi on trusted home Wi-Fi. Note which stage appears before any failure. Never include the passcode or pairing code in reports. Check that a second phone remains saved after forgetting one, and that USB still works. Avoid resetting other pairings just to diagnose a discovery timeout.

## Preview 18 checks

- Tests cover display sizing under sustained load, benchmark recommendations, window coverage, full-screen placement, reconnect cancellation, recovery safeguards, audio-only transitions, mouse and keyboard assignments, audio queue bounds, diagnostic filtering and installer verification.
- A synthetic stream of 1,296,000 frame transfers in an isolated Linux queue test included 2,160 hide and restore cycles. Median resident memory in the first and last 100 samples was about 37.3 MiB. This excludes Windows, the real decoder and the iPhone. It does not measure total viewer memory or predict savings on a laptop.
- Four hours of simulated audio covered jitter, driver stalls and sequence rollovers. Battery tests used a mock iPhone battery service. Offline screens contain example readings. The local certificate comparison used generated keys.
- With a real phone, test foreground startup, a disconnected phone and a second trusted phone. Confirm that backgrounding the app cancels startup. Hide the video during Wi-Fi recovery and check that **Show screen** restores input. Compare battery status with the iPhone.
- On a physical Windows laptop, check speaker routing and lip sync, high-DPI and mixed-monitor placement, mouse side buttons, and the direct GPU path with rotation. Compare Task Manager under the same workload at Full and Auto sizes. Verify a real published installer download separately.

## Preview 17 changes

The Linux tests exercise settings navigation, search filtering, defaults, toolbar persistence and small-window layouts. The Windows tests additionally exercise pointer and keyboard routing, view-only dispatch, first-launch selection, suppression of automatic recording, cable switching gates, work area snapping, Study layout restoration, screenshot preview actions, audio diagnostics, taskbar button state and benchmark counters. CI checks the executable architecture on both Windows targets.

An isolated 30-second Windows timer test under Wine counted 900 synthetic frames at 30 fps. Its 5.4 ms local delay came from injected timing data. That checks the meter. Measure the actual viewer separately for each laptop, stream, resolution and display size.

### Hardware checklist

1. On a trusted Wi-Fi pairing, enable startup connection, watch the intended phone and reopen the viewer. Repeat with only a different phone present. Verify that no other device starts and no automatic recording begins.
2. Turn on cable preference while stopped. Watch over Wi-Fi and connect a trusted data cable. Check the transport after a brief pause, then unplug and verify recovery. Repeat while recording to check that a voluntary switch is deferred or skipped.
3. In Calculator, verify **View only** blocks taps and typing. Check the keyboard label after switching Windows apps. Try Study from both normal and phone-only layouts and return with the book button. Try snapping on monitors with different scaling.
4. Use a non-sensitive image for Share, screenshot copy and Explorer drag. Check thumbnail controls in the Windows taskbar. Lock the phone or use Privacy mode to check preview dismissal.
5. At low volume, run **Check audio** with Bluetooth off, then on. Confirm the output in Control Center. Compare two 30-second benchmarks under identical scrolling and power conditions. Report source resolution, playback backend, connection, screen size, profile, CPU, peak memory, displayed FPS and local delay.

## Preview 16 changes

- On Windows, an in-process message test simulates an application switch. It confirms that the privacy cover releases typing, discards touch targets, leaves an existing recording active and consumes the activation click. Test actual screen composition and task switching on a laptop as well.
- The layout suite exercises Quick, Audio, Connection and update controls. It checks both palettes, ten locales, horizontal and vertical placement, and both expanded and collapsed controls in a 365 × 595 client area. The sample viewer images use synthetic content.
- Wake tests use a mock stream identity, connection failures and simulated receiver transitions. They check the exact stream, opt-out, input release, matching saved receiver, expired callbacks and bounded Wi-Fi rejoin. A connected Bluetooth receiver cannot confirm the iPhone playback destination.
- The pacing test advances a simulated clock over four hours at 60 Hz with stalls and periods of quiet, low battery and interaction. It checks deadline bounds and recovery. It does not stream for four hours or establish a leak-free memory profile. Use the [Windows meter](../BUILDING.md#measure-the-viewer-on-windows) on a live phone for that comparison.
- Additional tests check byte-for-byte comparison of quiet frames, a changed pixel, stale flags and spare storage after a smaller frame. A full-size spare at 1320 × 2868 can hold 14.44 MiB. Releasing a buffer may not immediately reduce Task Manager memory.
- The installer tests cover missing and extra payloads, invalid hashes, mismatched architecture, incorrect preview numbers and signing failures. SignTool has only been exercised with a simulated provider here. Actual signing requires a release certificate.

## Preview 15 changes

- Pointer tests cover the main actions, expanded controls, side and bottom positions, portrait and landscape screens, and 100%, 125%, 150% and 200% scaling. They check both hit areas and button positions before and after expanding the controls.
- Tests cover the phone-only toolbar on a 90-unit-high landscape window through 300% scaling. The window stays non-activating. The tray and Settings tests check that an outdated choice cannot switch the layout after it changes.
- A Windows message-only window exercises the actual **More → Keyboard** clicks and verifies that opening the controls preserves the current typing state so one click on **Keyboard** releases it.
- Lock and recovery tests check that the viewer disables phone actions and new captures, while allowing an existing recording to finish. A stale record button cannot invert the new recording state.
- A separate stress run used the unchanged x64 software decoder under Wine. It cycled a synthetic 1320 × 2868 frame through Full, 1440, 960 and 720 for 600 rounds. Output checksums stayed consistent for each size and the buffer guards held. Sampled resident memory for the test process had the same median of 48.74 MiB in the first seven post-warmup samples and the last seven. A second run using the Preview 15 package measured 48.89 MiB for both medians. These tests exclude the viewer, GPU and a real phone connection. It does not establish a RAM limit for DeviceSteer.

## Preview 14 changes

- The audio preference migrates earlier copies to Laptop. Tests cover selecting Both explicitly, independent MP4 recording, storing separate phone choices, rejecting an unbound or different Bluetooth target, bounded retries, cancellation, expired callbacks, pairing changes, and speaker setup during minimize or lock.
- A Windows x64 test under Wine used the decoder and a simulated audio driver. Output removal, short and persistent outages, a full queue during silence and disabling playback during recovery were exercised. The app drops stale audio on recovery. The simulator cannot verify a real Bluetooth connection or where iOS plays media.
- Synthetic adapter snapshots cover connected Wi-Fi, ambiguous gateways, disconnected or malformed adapters, mismatched subnets and a gateway matching a local address. The dialog test checks the suggested address and the empty fallback. Connection tests bound private reconnect time, reject a different phone and stop retrying after failed verification. No hotspot or VPN hardware was connected.
- A repeat of the isolated memory experiment below reported 5.85 MiB less peak resident memory for NV12 and 11.74 MiB less for P010. The full viewer still needs a Windows hardware comparison.

## Preview 13 changes

### Where memory goes

One uncompressed 1320 × 2868 image at four bytes per pixel occupies 14.44 MiB. The Windows process also holds decoder state, the window, input and audio queues, fonts, and other allocations. The GPU can keep additional reference pictures. The measurements below are separate experiments. They cannot be added together or subtracted from a Task Manager screenshot.

1. **Same resolution.** The normal D3D11 readback path can use the padded rows of the mapped texture directly. [The isolated Linux fixture](../BUILDING.md#exercise-the-codecs) alternated seven pairs of runs per format. All output checksums matched. The table reports median peak resident memory of the conversion process. The decoder also asks for two fewer GPU surfaces where permitted by the codec. The driver decides the actual allocation.
2. **Smaller preview.** In a synthetic live switch from Full to 1440, 960 and 720, the combined allocated capacity of two CPU preview buffers went from 28.88 to 7.21, 3.28 and 1.85 MiB. Returning to Full restored the original capacity. This trades away preview detail in a small window. Rotation can require another image. Direct GPU display normally avoids those CPU preview buffers.
3. **FPS.** Auto reduces conversion work on small frame changes. It still decodes dependencies and keeps the picture at the selected resolution. A lower FPS limit alone need not reduce memory.

| Synthetic conversion | Extra copy | Mapped rows | Reduction |
| --- | ---: | ---: | ---: |
| NV12, 8 bit | 29.31 MiB | 23.46 MiB | 5.85 MiB |
| P010, 10 bit | 41.09 MiB | 29.29 MiB | 11.80 MiB |

### Input, connection and recording

- A simulated −120 wheel notch at the center of a 440 × 956 point screen traveled 124.28 points in both previews. With 20 ms of simulated work per send, motion took 198 ms in Preview 12 and 132 ms in Preview 13. With 6 ms per send, the times were 144 and 108 ms. These exclude the pause before release and actual phone processing.
- Tests exercise the same running decoder during live preset, DPI, resize and power changes. Additional checks cover the reserved Settings shortcut, swapping assignments, per-phone preferences, the tray menu, narrow toolbar targets and connection recovery restricted to the selected phone. Quality samples cover clock wrap, counter resets and quiet gaps.
- An isolated x64 recording worker under Wine used synthetic media and simulated disk space. It warned at 200 MiB, saved early at 62 MiB and declined to start at 10 MiB. FFmpeg reported track durations within one 48 kHz sample on the early save. Playback buffer simulations cannot predict speaker latency on a specific computer.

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
| Linux Rust tests | 147 core and 135 viewer tests passed |
| Windows x64 under Wine | 147 core and 171 viewer tests passed |
| ARM64 Windows Clippy | Passed for all targets with warnings denied |
| Synthetic HEVC | 60 frames passed with 8-bit and 10-bit input, cropping, scaling, flush and buffer guards |
| Windows x64 decoder DLL under Wine | With software decoding, Direct GPU display returned unavailable. The same 1320 × 2868 visible frame rendered successfully into memory. |
| AAC-ELD | Left, right and silent fixtures passed |
| Pairing compatibility | A synthetic pairing serialized by the Preview 8 library was read by the updated library. Its identifier, public key, corresponding signing key and discovery identity matched. |
| Offline layouts | The renderer generated 17 viewer screens and ten settings views. Minimum-size button tests cover all ten locales. Native menus require Windows. |
| Dependency audit | [One unresolved advisory](../SECURITY.md) across 252 lockfile entries. No advisories suppressed. |
| Publication checks | actionlint passed. Gitleaks found no known secret patterns in the source directory. |

## Checks to repeat on hardware

1. Install over Preview 15 and verify the selected device and settings survive. Follow the [installer checklist](../installer/README.md) for uninstall tests.
2. In Settings on an unlocked phone, scroll one notch, reverse several times and make a slow two-finger drag. Check for accidental taps, missed movements and motion after release. Repeat over USB and Wi-Fi. In Photos, hold Ctrl and rotate the wheel for a second, then switch away and check that zoom stops.
3. Use [the measurement procedure](../BUILDING.md#measure-the-viewer-on-windows) for the same static, scrolling, resizing and minimized cases. Compare the default path and **Direct GPU display** at the same resolution. Check the codec label, colors, rotation, rounded corners, keyboard focus and a static screen immediately after restoring.
4. Wake a saved phone after more than a minute and confirm discovery leaves the viewer idle. Choose Reconnect while the phone is asleep, then unlock it on the same Wi-Fi. Verify that viewing starts without a new code. Repeat with Cancel and confirm viewing stays off.
5. Test Bluetooth with a working device and an unavailable device. Confirm failed connections preserve the previous audio setting. Test a local video and select the PC as the iPhone media output. Check that recordings finish normally when closing the viewer.
6. With a local clip playing, enable **Include iPhone audio**, disable speaker duplication and click **Start recording**. Verify the viewer keeps its connection, click **Stop recording**, then play the file and check speech synchronization. If the dot stays amber for six seconds, try **Restart & record** and confirm the next session has automatic recording off. Repeat with a silent clip.
7. Compare the default GPU decision with both fixed conversion modes under the same load. Check the settings window at laptop and external monitor scaling and make sure keyboard input stays local while it has focus.
8. Check the **Settings → Quick → Updates** status on Windows with and without network access. Verify startup checking remains off until explicitly enabled.

9. During a live session try Full, Fit and Full again at a fixed window size while scrolling. Compare working set and FPS in the Performance tab. Try Smooth, then resize and move to another display. Confirm the entire screen remains visible and a Calculator tap lands correctly.
10. With both transports ready and USB active, disconnect the cable. Confirm the same phone returns over Wi-Fi, check the transport label and verify that any recording and clipboard sharing stay stopped. Repeat with switching off. Verify that a different phone cannot take over the session.
11. Return from Float using the navigation rail, set a shortcut, then minimize to the tray and restore. Repeat after an Explorer restart.
12. Choose the paired iPhone in **Settings → Audio**. Verify the selected media destination on the phone, reconnect the viewer and check that no extra copy plays. Test with the phone out of range, then return and explicitly retry. Switch to iPhone to confirm the viewer releases its receiver. In Both mode, unplug the active audio output and check recovery.
13. With a saved pairing, join the nearby phone's hotspot. Refresh first. Check the suggested address under Hotspot help against Windows network properties. Cancel first, then test with your own phone and verify Calculator taps. Repeat with Bluetooth audio enabled. Record whether the phone offered developer services on that network.
14. In a compact window use **Apps**, **Controls** and **Alerts**. Open **More**, choose **Side** and confirm the full phone stays visible. Try **Phone only** and return using the navigation rail and the tray menu in separate runs. Repeat on a display with different scaling.
15. Put the laptop to sleep while viewing, then wake it. Check discovery, pairing, audio destination and input focus. Confirm a paused session cannot send clicks or start a capture.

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
