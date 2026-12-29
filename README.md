# DeviceSteer for Windows

Mirror a paired iPhone in a resizable Windows window and control it with a mouse, trackpad or keyboard. The viewer is written in Rust and uses Win32. Native builds are available for Windows 11 on Arm and for Intel or AMD PCs.

**Preview 29** is an independent, community-maintained adaptation of [DeviceSteer by Sunghyun Kim](https://github.com/sunghyun-k/devicesteer/tree/5faf52bcc319f999dbe7baa90d6944480d476c94). The Windows viewer, installer and release process in this repository are separate from the original project. This preview is unaffiliated with Apple and the upstream project.

<p>
  <img src="docs/images/viewer.png" width="461" alt="Workspace with the iPhone and its controls side by side">
  <img src="docs/images/phone-only.png" width="248" alt="Float showing only the iPhone screen">
</p>

*Rendered by DeviceSteer with a sample Calculator screen.*

## Preview 29

**Experimental lock-screen typing** works through an existing paired USB or local Wi-Fi session if iOS keeps the session alive and accepts its hardware keyboard. Open Workspace with recording off. When the phone shows **Enter Passcode** with all dots empty, select **4 digits** or **6 digits**. Wait for **Ready** before each digit. Check the first dot on the actual phone before continuing. If it does not appear, stop and use the iPhone.

DeviceSteer sends individual key presses and never assembles, saves or logs the passcode. Switching apps cancels pending input. You still need the iPhone to pair, trust the computer or complete any unlock that iOS requires on the device. See the [viewer guide](crates/native/README.md#whats-new-in-preview-29) for limitations.

## Preview 28

- In **Float** and **Study**, the optional sidebars stay where you put them on the desktop. Move, resize or rotate the phone without moving either sidebar. Drag a sidebar by its grip. Hold **Ctrl** and scroll over it to resize it independently.
- Right-click a sidebar or the DeviceSteer icon near the Windows clock and choose **Bring sidebars here** to place the visible sidebars beside the phone again. This preserves their sizes.
- Choose **Hide sidebars** for just the phone. To restore them, use **Show sidebars** in the tray or on the taskbar thumbnail. You can also right-click a sidebar to hide just that one.

## Preview 27

- **Float** and **Study** start with just the phone, including the first time after an upgrade. Alt+Tab returns to the same window. Float and full screen now handle Windows frame painting during focus changes.
- Hover over DeviceSteer on the Windows taskbar and click **Show sidebars** on the thumbnail. You can also right-click DeviceSteer near the clock. **Hide sidebars** returns to the phone alone. Your choices, sizes and positions are saved.
- The optional sidebars match the app’s light or dark theme. Only an enabled pin uses the accent color. To unpin while the sidebars are hidden, hover over the taskbar icon and click **Unpin window**.

<img src="docs/images/float.png" width="295" alt="Float with both optional sidebars enabled in light mode">

## Preview 26

- **Pair over Wi-Fi** and **Full screen** temporarily release **Always on top**. Switch apps with Alt+Tab or use **Minimize**. The viewer remembers your pin choice when you return to the regular window.
- If **DeviceSteer** is missing from **Other Devices** on the iPhone, choose **Try Windows discovery**. This asks Windows to announce the same pairing session, using the active Wi-Fi adapter when possible. You can minimize the window while you wait.

## Preview 25

- Float and Study leave the phone edges clear. The separate handle and hover menu are gone. Pull down from the clock for notifications or from the battery for Control Center.
- Hold **Alt** and drag the phone to move it. Drag its edge or corner to resize it. Click the expand button on the navigation rail or press **Esc** to return to Workspace.
- Right-click a side rail to change its size or visibility. If both are hidden, right-click DeviceSteer near the Windows clock and choose **Show sidebars**.

## Preview 24

- **Fit** sizes the window around the phone. The four-arrow **Full screen** button beside it fills the monitor. Pin stays on or off when you switch between Workspace and Float.
- A green **Windows** button means typing stays on the PC. A gray button with a phone icon sends typing to the iPhone. Click a text field to type on the phone, then click **Windows** to return to the PC.
- **Float** starts smaller for new layouts. Right-click a rail and choose **Reset phone size** for a previously saved window. The two side rails have separate grips and size controls.
- Hovering repaints just the changed controls in a live viewer. Wheel scrolling handles new input between stationary samples. Small previews preserve more detail on thin text.
- **Settings** keeps the six tabs visible with a blue selection line. The dialog avoids opening its close button directly under the pointer when space permits.

<p>
  <img src="docs/images/quick.png" width="460" alt="Quick settings with the six sections along the top">
</p>

## Preview 23

- **Workspace** sizes itself around your phone the first time you mirror. Click **Fit** to remove extra space after resizing. **More** reveals extra controls without moving the screen. Narrow windows switch to a compact toolbar.
- Choose **Float** for just the phone and two separate toolbars. Drag either grip and right-click to resize or hide that rail. Choose **Full viewer** from either rail’s menu.
- The Windows preview now averages the area of each output pixel at large reductions to preserve small text. It falls back to the Windows filter if the extra work is too slow.
- The viewer starts without performance numbers. Open **Settings → Connection** for network readings or **Settings → Quick → Workspace** for the iPhone battery. Close the page to stop those measurements.
- **Save connection history** starts off. A manual connection timeout returns to the saved phone. Choose **Connect when nearby** if you want the app to keep looking while in front.

## Preview 22

- The Windows renderer keeps colors and fine text intact when reducing the picture to fit the window. Auto frame pacing now catches up after stalls without converting every superseded picture.
- **Back** sends the app navigation shortcut instead of swiping across a message. Switching between **Controls** and **Alerts** now tries to close the previous panel.
- Study mode allows up to 30 fps. Choose **Full viewer** from the rail menu or press Escape once to return. A new in-app **Reconnect** prompt replaces the recovery dialog.

## Preview 21

- **Retry connection** reuses the selected iPhone’s saved pairing, even after the phone answered discovery. New pairing attempts have their own retry action and a visible countdown.
- **Connect when nearby** watches for the selected offline iPhone. Keep the viewer in front and choose **Cancel auto-connect** to stop. The phone must be reachable on your local network.
- Saved phones appear before the USB and network searches finish. Cancelling the setup check after a successful pairing keeps the new phone selected.
- Click the live connection indicator for the iPhone’s response time, lost video packets, jitter and local processing delay.

<p>
  <img src="docs/images/retry-saved.png" width="212" alt="Retry the existing saved connection">
  <img src="docs/images/returning.png" width="212" alt="Wait for the saved iPhone or cancel auto-connect">
  <img src="docs/images/connection.png" width="317" alt="Connection settings with sample response time and packet loss">
</p>

[How Wi-Fi pairing and reconnection work](crates/native/CONNECTIVITY.md#reconnect-a-saved-iphone)

[If your iPhone says Connection Interrupted while the PC shows a code](crates/native/CONNECTIVITY.md#if-your-iphone-says-connection-interrupted)

## Manage pairings

Choose **Settings → Connection → Manage pairings** or **Manage pairings** below Reconnect. Stop viewing or cancel any pending connection first.

- **Forget this phone** removes the selected phone’s DeviceSteer Wi-Fi pairing from this Windows account. Use **Next phone** to select another device when several are listed.
- **Reset all pairings** removes all local DeviceSteer Wi-Fi pairing records, including damaged records, and their matching name and model files. Both actions ask for confirmation. USB trust, Bluetooth, saved preferences, photos and recordings stay in place. Any iPhone-side entry remains on the phone.
- **Pair over Wi-Fi** creates a fresh pairing. If you already forgot the computer on the iPhone, use this instead of waiting for Reconnect. You can pair again without deleting every other pairing.

<p>
  <img src="docs/images/pairings.png" width="365" alt="Wi-Fi settings with separate buttons to forget one phone or reset all saved pairings">
  <img src="docs/images/pair-wait.png" width="228" alt="The PC has announced itself and is waiting for an iPhone">
</p>

[What to check if the PC doesn’t appear on the iPhone](crates/native/CONNECTIVITY.md#if-the-laptop-is-missing-on-the-iphone)

## Workspace and performance

Open **Settings → Quick → Workspace** for full screen, audio only, mouse and keyboard assignments, five accents, OLED black and corner options. This page also shows the iPhone battery when available. Enable local connection history here to save up to 24 events and export a diagnostic report.

<p>
  <img src="docs/images/workspace.png" width="365" alt="Workspace with a lilac accent and OLED appearance">
  <img src="docs/images/audio-only.png" width="180" alt="Audio-only view with Show screen and Audio settings">
</p>

- **Preview size → Auto** adapts the native preview to the visible window and sustained load. Run a benchmark for a recommendation and click **Apply now** to use it. Full remains the initial size.
- Startup can wait briefly for the last phone. If a previous session ended unexpectedly, recovery asks before reconnecting. A covered window can skip presentation work.
- **Audio only** hides the screen and disables input. The stream stays connected. iOS still selects the final audio route.

Click **Settings → Quick → Customize** to choose your five toolbar favorites, turn on edge snapping or try Study mode. Use the expand button on the navigation rail to restore the full viewer. **View only** lets you watch without sending taps or keys to the iPhone. The Windows button turns green when typing stays on the PC.

- **Find a setting** jumps to the right page or submenu. Reopen the skippable tour with **Customize → First steps**.
- **Open last iPhone on startup** and **Prefer a connected USB cable** are optional. They use the last viewed phone or an already trusted cable. Switching connections briefly interrupts the stream. Automatic launch skips automatic recording.
- **More → Share** moves supported text and images. A saved screenshot gets a thumbnail with Copy, Open and drag actions. Windows taskbar thumbnails also offer viewer controls.
- **Audio → Check audio** checks Windows sound and Bluetooth and plays a short test tone. **Performance → Run 30 s benchmark** measures the current native preview. Optional power profiles reduce preview size and rate on battery or in the background.

<p>
  <img src="docs/images/customize.png" width="355" alt="Startup and power preferences alongside Study and View only buttons">
  <img src="docs/images/search.png" width="355" alt="Searching for audio settings">
</p>

See [the guide](crates/native/README.md#whats-new-in-preview-29) for the controls, supported file types and connection limits. The [verification notes](docs/VERIFICATION.md) separate automated checks from physical hardware testing.

## Quick settings and privacy

- Click **Quick settings** below the viewer title to change speaker preference, preview size, frame limit, appearance, pinning or privacy mode. Click the signal or audio label to see details.
- **Privacy mode** covers the mirror when you switch apps. Audio, clipboard sync and recording can continue. The viewer remembers full and phone-only layouts per phone and monitor.
- A live view can recheck its stream after sleep and recover the same trusted connection. **Receiver open** describes the PC Bluetooth receiver. Check the iPhone media output to confirm where audio plays.
- **Settings → Quick → Updates** offers optional startup checks and asks before downloading the matching installer. DeviceSteer verifies the file against the release digest and saves it for manual installation. It requires a public GitHub Release. Preview builds remain unsigned unless a maintainer signs them.
- Auto can skip identical quiet frames. A smaller preview now discards oversized spare image storage sooner. [Test scope and hardware checklist](docs/VERIFICATION.md).

<p>
  <img src="docs/images/quick.png" width="355" alt="Quick settings in light mode with Windows appearance selected">
  <img src="docs/images/connection.png" width="355" alt="Connection diagnostics with sample local delay, jitter and packet loss">
</p>

*The panels use illustrative data.*

## Viewer controls

- Click **Apps** for App Switcher, **Controls** for Control Center or **Alerts** for Notification Center. Use **More** for volume, sleep, typing, phone-only mode and toolbar position.
- Click the expand button on the navigation rail or press **Esc**. You can also right-click the DeviceSteer tray icon and choose **Show full viewer**.
- **Settings** opens the main panel. **Settings → All tools** has the full menu. Keyboard shortcuts are optional.

## Audio and connections from Preview 14

- **Settings → Audio** defaults to Laptop. Pair in Windows Bluetooth settings and choose your iPhone once in the viewer. DeviceSteer can reopen that receiver for the same phone. If the phone stays audible, select your PC in the iPhone Control Center media card. [Setup and limits](crates/native/README.md#choose-an-audio-output).
- **Both** is a separate opt-in copy with live status, bounded speaker recovery and a restart button. Automatic Bluetooth setup never enables a duplicate stream. Older duplicate speaker settings reset to Laptop on upgrade.
- **Settings → Connection → Hotspot help** walks through using your nearby phone's cellular hotspot. Review the local Wi-Fi gateway before connecting. Private sessions can retry a dropped link to the same verified iPhone. [Cellular, VPN and Wi-Fi requirements](crates/native/CONNECTIVITY.md).

<p>
  <img src="docs/images/audio.png" width="355" alt="Audio settings with Laptop preferred and a Choose iPhone button">
  <img src="docs/images/hotspot.png" width="355" alt="Personal Hotspot guide and gateway review">
</p>

*Offline renders with example settings. Physical Bluetooth routing and hotspot support depend on the devices.*

## Also included from Preview 13

- **Settings → Performance** changes the preview size and frame limit while viewing. Start with Balanced for full resolution. Try **Fit** to shrink the preview buffers in a small window, or Smooth for more frequent updates. The incoming stream and recording resolution stay the same.
- **Settings → Connection** shows incoming FPS, lost packets, reply time and frame jitter. A dropped session can retry the same verified iPhone over USB or previously paired Wi-Fi. Recording and clipboard sync require a fresh start after recovery.
- **Settings → Recording** shows time, size and audio activity. The recorder checks available space and tries to save early when storage runs low. PC speaker buffering adapts to late packets.
- **Settings → General** lets you change shortcuts, open capture folders or minimize to the tray. In Phone only, click the expand icon on the navigation rail to restore the full viewer. The tray menu can restore the window, reconnect or stop viewing.
- Display, connection and scrolling settings follow the selected phone. The scroll scheduler sends fewer outdated movements during a slow connection. See [measurements and hardware test limits](docs/VERIFICATION.md) for scrolling and decoder memory results.

<p>
  <img src="docs/images/performance.png" width="355" alt="Performance tab with sample CPU and memory graphs">
  <img src="docs/images/recording.png" width="355" alt="Recording and laptop audio settings">
</p>

*Offline renders with simulated readings and example settings.*

For an optional experiment, stop viewing, select **Settings → All tools → Performance → Direct GPU display**, then reconnect. **HEVC · D3D11 Direct** confirms the new path is active. Keep it off if you see driver or color issues. See the [viewer guide](crates/native/README.md#picture-quality-and-battery) for performance measurements and recovery.

## Get started

1. In **Windows Settings → System → About**, find **System type**. Pick **ARM64** for a Snapdragon PC or **x64** for an Intel or AMD PC. Close any running copy of DeviceSteer before installing an update.
2. Use an installer built from this repository or extract the matching portable ZIP. Keep the viewer and its matching decoder DLL together. Preview installers are unsigned. Keep Windows security protections enabled.
3. Use an iPhone you own or have permission to control, running iOS 27 or later. Review the [setup instructions](crates/native/README.md#pairing-and-recovery) before enabling Developer Mode. It reduces the phone's security. Keep it off if you don't need these developer features.
4. Unlock your iPhone. For USB, use a data cable and verify that Apple Devices recognizes it. For Wi-Fi, join the same trusted network and choose **Pair over Wi-Fi** once. USB trust and the viewer's wireless pairing are separate.
5. Choose **View Screen**. Try a digit in Calculator. If the phone is offline, wake it and choose **Reconnect**. **Refresh** refreshes the list.

## What you can do

| Task | Control |
| --- | --- |
| Tap, swipe, hold | Left-click, drag or right-click |
| Scroll or pinch | Mouse wheel or two fingers, Ctrl + wheel to zoom |
| Type | Click a text field. **More → Keyboard** releases the keyboard |
| Move a phone-only window | **Float**, then hold **Alt** and drag the phone |
| Keep the viewer on top | Click the pushpin next to the camera |
| Open Control Center or Notification Center | **Controls** or **Alerts** |
| Capture a screenshot or toggle MP4 recording | Camera or red record button, also in **Settings → Recording** |

The full-resolution preview uses the incoming image dimensions. Try a smaller preview in **Settings → Performance** or the Battery saver preset if your PC is busy. The [viewer guide](crates/native/README.md) covers clipboard sharing, file transfers, audio and keyboard shortcuts. The [connection guide](crates/native/CONNECTIVITY.md) covers hotspot and private network experiments.

### Limits and privacy

- Keep the phone nearby and unlocked for control. Protected content may be blank. Developer services and gestures can change across iOS versions.
- iOS selects the media destination. Copying sound in Both mode can leave the phone's speaker audible. Recorded sound depends on the app and the available iPhone audio stream. Start a new recording after changing orientation.
- The app has no hosted relay or unattended access service. Minimized sessions can keep audio, recording and opted-in clipboard sync active. Use **Stop** to end the session.
- Treat the local settings folder and its pairing records as private. See [security and dependency notes](SECURITY.md).

## Build and test

Follow [BUILDING.md](BUILDING.md) to build the Windows binaries, generate an installer or run the automated tests without a phone. Read [the verification notes](docs/VERIFICATION.md) for what was measured and what still needs real hardware.

## Contributing and licensing

See [CONTRIBUTING.md](CONTRIBUTING.md). This repository contains the native viewer, its device library, translations and build tools. The original MIT copyright and [license](LICENSE) are retained. The replaceable FFmpeg adapter is licensed under LGPL-2.1-or-later. The Inter font uses the SIL Open Font License. See [third-party notices](THIRD_PARTY_NOTICES.md) and the [codec notice](crates/native/codec/NOTICE.txt).
