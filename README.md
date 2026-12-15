# DeviceSteer for Windows

Mirror a paired iPhone in a resizable Windows window and control it with a mouse, trackpad or keyboard. The viewer is written in Rust and uses Win32. Native builds are available for Windows 11 on Arm and for Intel or AMD PCs.

**Preview 14** is an independent, community-maintained adaptation of [DeviceSteer by Sunghyun Kim](https://github.com/sunghyun-k/devicesteer/tree/5faf52bcc319f999dbe7baa90d6944480d476c94). The Windows viewer, installer and release process in this repository are separate from the original project. This preview is unaffiliated with Apple and the upstream project.

<p>
  <img src="docs/images/viewer.png" width="265" alt="Compact viewer with a synthetic Calculator screen and phone controls">
  <img src="docs/images/reconnect.png" width="265" alt="Saved Wi-Fi pairing with a Reconnect button">
</p>

*These examples use the viewer's offline renderer and sample data.*

## New in Preview 14

- **F2 → Audio** defaults to Laptop. Pair in Windows Bluetooth settings and choose your iPhone once in the viewer. DeviceSteer can reopen that receiver for the same phone. If the phone stays audible, select your PC in the iPhone Control Center media card. [Setup and limits](crates/native/README.md#choose-an-audio-output).
- **Both** is a separate opt-in copy with live status, bounded speaker recovery and a restart button. Automatic Bluetooth setup never enables a duplicate stream. Older duplicate speaker settings reset to Laptop on upgrade.
- **F2 → Connection → Hotspot help** walks through using your nearby phone's cellular hotspot. Review the local Wi-Fi gateway before connecting. Private sessions can retry a dropped link to the same verified iPhone. [Cellular, VPN and Wi-Fi requirements](crates/native/CONNECTIVITY.md).

<p>
  <img src="docs/images/audio.png" width="355" alt="Audio settings with Laptop preferred and a Choose iPhone button">
  <img src="docs/images/hotspot.png" width="355" alt="Personal Hotspot guide and gateway review">
</p>

*Offline renders with example settings. Physical Bluetooth routing and hotspot support depend on the devices.*

## Also included from Preview 13

- **F2 → Performance** changes the preview size and frame limit while viewing. Start with Balanced for full resolution. Try **Fit** to shrink the preview buffers in a small window, or Smooth for more frequent updates. The incoming stream and recording resolution stay the same.
- **F2 → Connection** shows incoming FPS, missing packets and frame jitter. A dropped session can retry the same verified iPhone over USB or previously paired Wi-Fi. Recording and clipboard sync require a fresh start after recovery.
- **F2 → Recording** shows time, size and audio activity. The recorder checks available space and tries to save early when storage runs low. PC speaker buffering adapts to late packets.
- **F2 → General** lets you change shortcuts, open capture folders or minimize to the tray. In Phone only, hover at the top center to bring back the full viewer. The tray menu can restore the window, reconnect or stop viewing.
- Display, connection and scrolling settings follow the selected phone. The scroll scheduler sends fewer outdated movements during a slow connection. See [measurements and hardware test limits](docs/VERIFICATION.md) for scrolling and decoder memory results.

<p>
  <img src="docs/images/performance.png" width="355" alt="Performance tab with sample CPU and memory graphs">
  <img src="docs/images/recording.png" width="355" alt="Recording and laptop audio settings">
</p>

*Offline renders with simulated readings and example settings.*

For an optional experiment, stop viewing, select **F2 → All tools → Performance → Direct GPU display**, then reconnect. **HEVC · D3D11 Direct** confirms the new path is active. Keep it off if you see driver or color issues. See the [viewer guide](crates/native/README.md#picture-quality-and-battery) for performance measurements and recovery.

## Get started

1. In **Windows Settings → System → About**, find **System type**. Pick **ARM64** for a Snapdragon PC or **x64** for an Intel or AMD PC. Close any running copy of DeviceSteer before installing an update.
2. Use an installer built from this repository or extract the matching portable ZIP. Keep the viewer and its matching decoder DLL together. Preview installers are unsigned. Keep Windows security protections enabled.
3. Use an iPhone you own or have permission to control, running iOS 27 or later. Review the [setup instructions](crates/native/README.md#pairing-and-recovery) before enabling Developer Mode. It reduces the phone's security. Keep it off if you don't need these developer features.
4. Unlock your iPhone. For USB, use a data cable and verify that Apple Devices recognizes it. For Wi-Fi, join the same trusted network and choose **Pair over Wi-Fi** once. USB trust and the viewer's wireless pairing are separate.
5. Choose **View Screen**. Try a digit in Calculator. If the phone is offline, wake it and choose **Reconnect**. **F5** refreshes the list.

## What you can do

| Task | Control |
| --- | --- |
| Tap, swipe, hold | Left-click, drag or right-click |
| Scroll or pinch | Mouse wheel or two fingers, Ctrl + wheel to zoom |
| Type | Click a text field. Escape releases the keyboard |
| Move a phone-only window | F11, then hover at the top to drag or use Alt + left-drag |
| Settings, All tools, always on top | F2, middle-click, F10 |
| Open Control Center or Notification Center | F12 or Shift + F12 |
| Capture a screenshot or toggle MP4 recording | F3 or F4 |

The full-resolution preview uses the incoming image dimensions. Try a smaller preview in **F2 → Performance** or the Battery saver preset if your PC is busy. The [viewer guide](crates/native/README.md) covers clipboard sharing, file transfers, audio and keyboard shortcuts. The [connection guide](crates/native/CONNECTIVITY.md) covers hotspot and private network experiments.

### Limits and privacy

- Keep the phone nearby and unlocked for control. Protected content may be blank. Developer services and gestures can change across iOS versions.
- iOS selects the media destination. Copying sound in Both mode can leave the phone's speaker audible. Recorded sound depends on the app and the available iPhone audio stream. Start a new recording after changing orientation.
- The app has no hosted relay or unattended access service. Minimized sessions can keep audio, recording and opted-in clipboard sync active. Use **Stop** to end the session.
- Treat the local settings folder and its pairing records as private. See [security and dependency notes](SECURITY.md).

## Build and test

Follow [BUILDING.md](BUILDING.md) to build the Windows binaries, generate an installer or run the automated tests without a phone. Read [the verification notes](docs/VERIFICATION.md) for what was measured and what still needs real hardware.

## Contributing and licensing

See [CONTRIBUTING.md](CONTRIBUTING.md). This repository contains the native viewer, its device library, translations and build tools. The original MIT copyright and [license](LICENSE) are retained. The replaceable FFmpeg adapter is licensed under LGPL-2.1-or-later. The Inter font uses the SIL Open Font License. See [third-party notices](THIRD_PARTY_NOTICES.md) and the [codec notice](crates/native/codec/NOTICE.txt).
