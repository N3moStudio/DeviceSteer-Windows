# DeviceSteer Native · Preview 16 · Windows 11 ARM64 and x64

## Install or update

Close all copies of DeviceSteer. Choose one package. The viewer can reuse your existing DeviceSteer Wi-Fi pairing on the same Windows account.

- **ARM64 setup for Windows on Arm** — Run `DeviceSteer-Preview16-Setup-ARM64.exe`, then open DeviceSteer from Start.
- **x64 setup for Intel and AMD** — Run `DeviceSteer-Preview16-Setup-x64.exe`.

  Both installers update the app for your Windows account in
  `%LOCALAPPDATA%\Programs\DeviceSteer`. For future updates, close the app and run the new Setup.
- **Portable ZIP** — Use Extract All on `DeviceSteer-Preview16-ARM64.zip` in a new folder on ARM64.
  Use `DeviceSteer-Preview16-x64.zip` on an Intel or AMD PC.
  Run `devicesteer-native.exe` with its matching `DeviceSteerHEVC.dll` beside it.

Check that the title says Preview 16. This prototype is unsigned. Keep Windows protections enabled.

**Settings → Quick → Updates** checks GitHub for a newer public release with the matching
Windows installer. **Check for updates on startup** is off by default. The automatic prompt
waits for the idle viewer. Choose **Get installer** or confirm the prompt to open a browser
download. Close DeviceSteer before running Setup yourself. Downloads never run automatically.
Source commits, draft releases and prereleases do not trigger notifications.

## Quick settings

While viewing, click the three sections below the title to open **Connection**, **Audio**
or **Quick settings**. Click **Settings → Quick** to reach the same controls in either layout.

- **Play audio on** changes the requested output. Choose **Audio setup** to pair Bluetooth.
  **Receiver open** confirms Windows opened a Bluetooth receiver. Check where iOS actually
  sends the audio in Control Center. Only **Both** has a meter for the copied audio signal.
- **Full** preserves incoming resolution. **Fit** reduces preview storage in a small window.
  **Auto** adjusts the frame rate to activity. A fixed limit takes precedence.
- **Windows** follows the system app color. Choose **Light** or **Dark** to override it.
- **Privacy mode** hides the mirror when you switch applications. The first click back
  activates the viewer without tapping the iPhone. This is a visual cover only. Audio,
  recording and clipboard sync can continue, and the cover cannot prevent screen capture.
  Choose **Stop viewing** to end the connection.
- The viewer remembers normal and phone-only bounds for each iPhone and monitor.
  A monitor change or different Windows scaling can move or resize the restored window.
  The pin setting applies across phones.

## Connect and check the picture

1. Unlock your iPhone. Use the same trusted Wi-Fi network as the laptop or a USB data cable.
   For first-time setup, see “Pairing and recovery” below.
2. If the phone is **Ready**, choose **View Screen**. If it is **Offline** with **Wi-Fi pairing saved**,
   choose **Reconnect**. Either button starts a viewing attempt. **Pair another** starts a new pairing.
3. Open Calculator on the iPhone. Click a digit in the viewer and verify it appears on the phone.

**Do I need another code?** Normally no. DeviceSteer saves a Wi-Fi pairing for this phone and
Windows account. USB trust, Apple Devices Wi-Fi sync and Bluetooth use separate pairings.
Closing the viewer, unplugging USB and installing an update under the same account all preserve
the saved record. Keep the local pairing folder private.

- **Offline** means the viewer has a saved phone. Wake it on the same Wi-Fi. The viewer keeps
  listening for that phone while the offline card is visible. **Refresh** only refreshes the list.
  Passive discovery never starts viewing. A network that isolates clients can prevent discovery.
- **Reconnect** waits up to three minutes for a missing Wi-Fi advertisement after the initial
  lookup. The viewer uses the matching reply directly and verifies the current pairing.
  Choose Cancel or press Escape to stop waiting. Minimizing pauses discovery and cancels
  this wait. A live session has separate minimize settings.
- **Wi-Fi record unreadable** means a saved record could not be loaded. Confirm the Windows
  account, then try Refresh. If the record is gone, still unreadable, or the unlocked iPhone
  repeatedly rejects the computer, pair that phone once more. A timeout alone is no reason
  to reset your iPhone or network settings.

Click **Settings** in the top right. Select **All tools** for the full menu.
Close Settings with the window’s × button. Keyboard shortcuts are optional.

**Settings → Connection** shows the last connection or discovery result for the selected phone.
It distinguishes a missing reply, failed discovery, unreadable pairing, verification failure
and tunnel timeout. No new probes run just because this panel is open. If a saved phone
doesn't reply, wake it on the same network and try Refresh or Reconnect before pairing again.
**Connect by address** uses the experimental single-address option in CONNECTIVITY.md.

**Settings** stays available while refreshing. The search animation follows the Windows
animation setting.

**Prefer Wi-Fi on connect** is on by default, even with a cable attached. To test USB, stop
viewing, switch this preference off and reconnect. Check for USB in the viewer. For a Wi-Fi
test, unplug the cable before connecting.

**Switch on disconnect** is on by default. If a live session drops, the viewer can reopen
the same verified iPhone over USB or a saved Wi-Fi pairing. Expect a pause. Connecting a
cable during a working Wi-Fi session does not interrupt it. Private IP sessions stay on the
specified address. After a reconnect, check the connection label and restart recording
and clipboard sync yourself. Turn off switching under **Settings → Connection** while stopped.

**Settings → Connection** also shows incoming video FPS, missing video packets and frame jitter
over the most recent sample. Jitter measures the average difference between frame spacing at
the sender and at the receiver. The last sample can remain visible on a static screen.
Compare incoming FPS with **Settings → Performance** to distinguish a quiet phone from a busy viewer.
**Packet loss** flags missing sequence numbers. **Uneven** flags at least 20 ms of average
frame jitter. **Waiting** means there is no recent timing sample. A still screen can be healthy
even at very low FPS. **Local p95** is the recent 95th percentile of the PC processing delay.
**Skipped** counts local skips including rate limiting. Neither measures network round-trip time.

With **Switch on disconnect** on, waking the PC during a live session checks that the same
video stream is still active and asks for a fresh frame. If the link fails, recovery can wait
up to three minutes for that paired iPhone to reappear on Wi-Fi. Stop or cancel at any time.
Waking an idle viewer only restarts discovery.

## Window and controls

- **Back**, **Home** and **Apps** go back, show the Home Screen and open App Switcher.
  **Controls** opens Control Center. **Alerts** opens Notification Center.
- Click **More** for volume, Sleep or Wake, Keyboard and Phone only. Choose **Side** to move
  the buttons beside the screen or **Bottom** to bring them back. Click **Less** to hide the extra buttons.
- **More → Phone only** hides the window frame. Hover near the top center of the phone and
  click **Full viewer** to return. You can also right-click the DeviceSteer icon near the Windows
  clock and choose **Show full viewer**, or use **Settings → General → Full viewer**.
  Drag the top handle to move the phone. Drag an edge or corner to resize it.
- Click the **pushpin** next to the camera to toggle Always on top. Green means pinned.
  The setting applies in both layouts. Click the phone to start typing again after switching apps.
- Click the Windows tray icon to restore DeviceSteer. Right-click for Settings, reconnect,
  stop or exit. **Settings → General → Minimize to system tray** is optional. **Stop viewing when
  minimized** still ends the session when enabled, even if you hide the window in the tray.
- **Settings → General → Keyboard shortcuts** lets you reassign optional shortcuts.
  Choosing an occupied key swaps the two actions. Choose **Restore default keys** to undo your changes.
- Minimizing keeps the session running. Any active audio, recording and clipboard sync
  can continue in the background. Use the red Stop button to end the session or check
  **Settings → All tools → Stops when minimized** to restore the previous behavior. With the bundled decoder
  the preview is limited to 15 fps while moving or resizing the window. During a resize
  the surrounding controls may temporarily look softer. Minimizing releases the spare
  picture and rotation buffers. The decoder keeps receiving reference frames but skips
  routine display conversion until you restore the window. Startup and recovery frames
  still pass through. The optional Windows player manages its own rate.
- **Left-click** to tap or drag to swipe. A quick right-click holds for about 0.75 seconds.
  Keep the right button down for a longer press or drag before releasing.
- **Scroll** with the wheel or two fingers. Shift+wheel scrolls sideways. Ctrl+wheel pinches
  in apps that support zoom. Use **Settings → All tools → Scrolling and gestures → Reverse scrolling** to change direction.
  With continuous Ctrl + wheel input, the first delta starts a 60 ms timer. Later deltas
  adjust the pending pinch without postponing it. Clicking or switching windows cancels
  a queued zoom. The viewer discards leftover motion at screen edges and pauses briefly before lifting
  to reduce flings. Fast dragging skips stale intermediate points while keeping the release point.
- **Settings → All tools → Phone controls** also includes Spotlight, Siri and Toggle Software Keyboard.
- **All tools → Scrolling and gestures** adjusts speed from 0.5× to 2×. Turn on **Swipe right to go back** or
  **Swipe up at bottom for apps** to use trackpad navigation. Start the upward swipe with
  the pointer at the bottom center. A wheel there can also trigger App Switcher.
- **Click a text field** to type. **More → Keyboard** toggles the PC keyboard. Try typing 123 in a blank
  note, click **Keyboard** to release input, then check that typing in a Windows editor stays there.
  The viewer forwards Page Up, Page Down, End and numeric keypad arithmetic keys.
  Individual apps decide how to interpret those keys.
- **Escape** first releases the keyboard, then leaves Phone only, then stops viewing.

## Move files and copied content

**From the PC to the iPhone**

1. Start a live session and unlock the phone. Drop one local PNG, JPEG or UTF-8 text file
   (.txt, .md or .csv) from File Explorer onto DeviceSteer.
2. Choose **Copy contents to iPhone for pasting**. This replaces the iPhone clipboard.
   Open a note on the phone, press and hold in the note and choose Paste. If prompted,
   allow pasting only in the app you intended. Use Escape to cancel the drop menu.
3. For PDFs, videos, multiple files or an original file with its name, use
   **Share with Windows…** and choose **My Phone** or **Phone Link** when available.
   The Windows picker also supports other installed share targets. Check your destination
   before sending. The picker accepts up to 32 local files in one drop.

**From the iPhone to the PC**

1. Copy some text in Notes or choose **Copy Photo** on a small picture in Photos.
2. Choose **Settings → All tools → Clipboard → Save iPhone copy to Downloads**. The new TXT, PNG, JPG or TIFF goes to
   **Downloads\\DeviceSteer**. Drag the green strip into File Explorer or a Windows app
   that accepts the file. Click the strip to select the saved file in Explorer.
   Dragging copies it, so the Downloads copy remains until you delete it.
3. For original files use **Share → Link to Windows → your PC** in the iPhone app
   if available. Check the Phone Link notification on Windows.

Direct clipboard actions use the active DeviceSteer session over USB or Wi-Fi. The app
must support copying or pasting the content. Text is limited to 1 MiB and images to
64 MiB. The export saves the encoded image provided by the iPhone clipboard. It may
contain private metadata such as location. A copied photo can differ from the original
file. Share the file itself to preserve the original. The mirror does not expose arbitrary iOS drag objects.

**Optional Microsoft file sharing** uses a separate pairing. Update Phone Link on Windows
and install Link to Windows on the iPhone. Set up file sharing in Phone Link. If the
share target is missing, try **Start → Send Files** where available. Microsoft rolls
these features out separately. Another option is to install and sign in to OneDrive on
both devices and enable OneDrive in **Files → Browse → … → Edit** on iPhone. Files placed
there sync through your cloud account.

## iPhone notifications in Windows

1. Choose **Settings → All tools → Phone Link and notifications → Open Phone Link**, select iPhone and
   follow the Bluetooth pairing steps. If the shortcut opens Windows settings, open
   Phone Link from Start. Keep both devices nearby with Bluetooth on.
2. On iPhone, open **Settings → Bluetooth → ⓘ** next to the PC. Turn on **Share System
   Notifications**. This can expose private messages on the PC.
3. Use **Settings → All tools → Phone Link and notifications → Windows notification settings**. Allow
   notifications and banners for Phone Link and check Do not disturb. Test with a new
   reminder. Use the same settings to turn banners back off.

Phone Link handles alerts independently. DeviceSteer does not collect them or run a
notification service. **Settings → All tools → Phone controls → Notification Center** just shows the
iPhone's own notification list on the live screen.

[Microsoft file sharing](https://blogs.windows.com/windows-insider/2024/12/11/sharing-files-between-your-iphone-and-windows-pc-rolling-out-to-windows-insiders/)
 · [Start menu](https://support.microsoft.com/en-us/windows/apps/phonelink/mobile-device-in-start-menu)
 · [Notification setup](https://support.microsoft.com/en-us/windows/apps/phonelink/setting-up-notifications-in-the-phone-link)
 · [Apple Files guide](https://support.apple.com/en-us/102238)

## Choose an audio output

**Settings → Audio → Laptop** is the default media preference, including when upgrading from
the older duplicate speaker switch. This uses the laptop as a nearby Bluetooth receiver.
The picture can still travel over USB or Wi-Fi. Keep Bluetooth on for both devices.

1. Choose **Bluetooth settings** on the Audio tab. Pair your iPhone in Windows and
   confirm the pairing on the iPhone. This is separate from DeviceSteer Wi-Fi pairing.
2. Start viewing the unlocked phone. Open **Settings → Audio → Choose iPhone…** and select
   your iPhone. Select the correct phone even if two have similar names. Older versions
   remembered a picker position only, so choose once again after upgrading.
3. Play a local video at low volume. If you hear the phone, open iPhone **Control Center**,
   tap the playback destination icon on the media card, and select your PC. A connected
   Windows receiver cannot confirm which speaker iOS selected.
4. On later connections, Laptop mode tries the last successful Bluetooth device only
   when its saved fingerprint and the mirrored iPhone fingerprint both match. A missing
   device or timeout gets one automatic retry. Use **Retry saved iPhone** for another
   attempt or **Choose iPhone…** if pairing changed. If an open receiver drops during
   sleep or just after wake, the viewer can retry the same receiver once. Other established
   disconnects wait for your choice, so you can switch to headphones.

Choose **iPhone** to close the viewer’s receiver and stop copying sound on Windows.
To forget a selection, disconnect the receiver and use **Choose iPhone… → Forget
preferred audio device**. Ending the session also releases the receiver. DeviceSteer
does not change iPhone volume. Keep the phone nearby. Calls, alerts and some apps may
use a different destination. Bluetooth can add latency. See [Apple’s output guide](https://support.apple.com/guide/iphone/play-audio-iphone-a-bluetooth-accessory-iph01b6ea9a3/ios)
and [Microsoft’s Bluetooth receiver documentation](https://learn.microsoft.com/en-us/windows/apps/develop/media-playback/enable-remote-audio-playback).

**Both** requests a second audio copy over the existing video connection. The phone
may remain audible. This mode is optional and can produce an echo. A Bluetooth
failure never turns it on automatically. Speaker preferences are separate from MP4 sound.

## Check sound

1. Start with the PC volume low. Choose **Settings → Audio → Test speakers**. Windows plays
   a short tone even without a phone. If you hear nothing, check **Volume mixer**.
2. To test a copy specifically, choose **Both** while live. Play a local video in Photos
   with sound enabled. Return to **Laptop** afterward for Bluetooth output.
3. Watch **Settings → Audio** or reopen **Settings → All tools → Audio check** for a fresh reading.
   If the Windows output fails or stalls, the copy can reopen the default device while
   new packets arrive. Automatic retries back off for about ten seconds. Select
   **Restart PC sound** after changing the default device or if the retries finish.

| Status | What to check |
| --- | --- |
| Waiting for iPhone audio | No recent decoded frames. Try reconnecting after closing calls and the Camera app, then compare USB with Wi-Fi. |
| iPhone is sending silence | Check that the video has sound. Try a different clip or app. |
| iPhone sound sent to Windows | Windows accepted audio samples. Check DeviceSteer in the Windows volume mixer, headphones and speaker choice. |
| Reconnecting to Windows audio… | Check that the intended output is available. Only fresh audio is played after recovery. |
| Windows audio queue full | Choose a working output and select Restart PC sound. |
| iPhone audio unavailable | The session did not offer audio or the decoder or driver failed. Check the speaker test, matching DLL and connection. |

PC playback starts with a short audio buffer and adjusts its target between 10 and 30 ms
when incoming packets arrive unevenly. This is only one part of playback latency.
Some apps may withhold audio. The phone may still play sound. Recording audio has its own switch.

## Capture and clipboard

- The **camera** button saves a PNG in **Pictures\DeviceSteer**.
- The **red circle** beside the camera starts an MP4 in **Videos\DeviceSteer**. An amber dot means the viewer is
  waiting for an independent video frame. Red means the file is recording. Click the square in that same button to finish or
  cancel while waiting. **Settings → Recording** shows elapsed time, file size and audio activity.
  **Settings → General** opens the recordings and screenshots folders.
- If Windows reports free space, the viewer warns at about 256 MiB and attempts to finish
  the clip early at about 64 MiB, allowing extra room for the MP4 index. Other programs
  can still fill the disk faster than the viewer checks it. Keep free space for long clips.
- **Start recording** uses the current connection. If the phone ignores both frame requests, the viewer gives
  up after six seconds and leaves the live view running. **Settings → Recording → Restart & record**
  then offers a one-time reconnect to capture the first frame. Keep one orientation per clip.
- For a soundtrack, enable **Settings → Recording → Include iPhone audio** before starting.
  This saves the available iPhone audio as stereo AAC-LC. It never opens the laptop microphone
  or enables speaker playback. A missing audio stream or encoder leaves video recording available.
  Start a short test clip in Photos and play the saved file to confirm that the app supplies sound.
- **Record on connection** and **Include iPhone audio** are independent and off by default.
  They are saved for later sessions. If both are on, starting a new viewing session can capture
  private video and sound automatically. An interrupted recording does not restart on an automatic retry.
- **Clipboard** offers Copy to iPhone and Copy to PC for text and images. Paste in the
  destination app. **Sync text and images this session** shares new copies both ways.
  Enable it separately each session and turn it off before copying private information.

If the stream pauses to recover from packet loss, choose **Settings → Recording → Stop recording** to finish.
You can turn off audio duplication, clipboard sync or dimming during recovery. New
recordings and phone controls remain unavailable until the video recovers.

## Picture quality and battery

On quiet screens, Auto can reuse identical software preview frames and skip repeated
rotations and drawing. Changing to a smaller size releases oversized spare storage at
the first smaller frame. The Windows allocator decides when process memory falls.

Change the preview size, frame limit and preset in **Settings → Performance** even while live.
Use the default **D3D11 / CPU** decoder to access all options. Stop viewing before changing
decoder or GPU modes. These preview controls leave the incoming stream and MP4 size alone.

| Preset | Picture | Frame rate |
| --- | --- | --- |
| Battery saver | Up to 720 pixels on the long side | Up to 24 fps |
| Balanced (new install) | Full | Auto, up to 60 fps and the display refresh rate |
| Smooth | Full | Auto, up to the display refresh rate, with higher limits during light motion |
| Max quality | Full | No manual frame limit |

The phone determines how many frames it sends. A higher limit cannot create additional frames.

- **Settings → Performance** shows live CPU and memory graphs for DeviceSteer and the current
  rendering path. The graphs keep up to 46 samples, about 45 seconds, only while visible.
  The frame counter counts previews presented by the viewer. The Windows player
  does not expose that counter.
- **Automatic GPU tuning** is on by default. It compares conversion and scaling time on
  up to 12 ordinary preview frames when using hardware decoding. The viewer keeps D3D11
  video processing when it saves at least 10% and 0.25 ms at the median. Look for **D3D11 VP**.
  Fixed GPU scaling, Direct GPU display and manual decoders take precedence. Disable tuning
  while stopped for fixed CPU conversion with hardware decoding.
- **Preview size** defaults to **Full resolution**, the size of the incoming picture.
  **Fit** uses the smallest of 720, 960, 1440 or Full that covers the visible phone’s
  long edge in physical pixels. It updates after resizing as fresh frames arrive.
  A smaller window still fits the entire screen. Full resolution can use more CPU
  and memory. For smoother playback on a busy PC, try a 1440, 960 or 720 pixel limit.
  Preview 6 and earlier saved 960 for both the default and a manual choice. Upgrading from those versions
  moves both to Full resolution once. Select 960 again to keep that limit.
  Saved 720 and 1440 settings are preserved.
- When no new preview image arrives for several seconds, the viewer releases the spare
  pixel buffer and keeps the visible picture. This applies to display paths that copy
  pixels into system memory. Direct GPU display normally needs no such buffer.
- **Auto** uses the sizes of incoming video updates to estimate activity. As updates
  get smaller and stay small, Balanced steps down through 30, 15, 10 and 5 fps. Smooth
  uses 60, 30, 15 and 10 fps. Larger updates lift those limits. Input lifts the quiet-screen
  limit for one second. Sustained expensive conversion can still limit Auto to 30 fps.
  **General → Low battery limit** also caps Auto at 30 fps on battery when Windows energy
  saver is active or charge is at 20% or below. A still screen can receive zero new frames.
- **Frame rate** also offers 15, 24, 30, 60 fps or Max. These override Auto, including its
  low battery limit. The separate moving and resizing limit still applies. Existing fixed
  choices survive an upgrade. Auto leaves resolution unchanged and still decodes reference frames.
- **Direct GPU display (experimental)** is off by default. To try it, stop viewing,
  select **Settings → All tools → Performance → Direct GPU display**, then reconnect. Look for
  **HEVC · D3D11 Direct** in device details. This sends the video processor output to
  Windows Composition and avoids copying every displayed frame back to the CPU.
  If the driver or Windows rejects the display setup, the viewer tries the usual
  display path on the same frame. If the image is blank or colors look wrong, stop,
  uncheck the option and reconnect. This option includes GPU scaling.
- **GPU scaling** alone uses the video processor but still copies pixels back to Windows
  for display. The earlier scaling preference is preserved when you try Direct GPU display.
- **Show statistics** reports viewer CPU as a share of the whole machine, RAM working set,
  preview fps and local frame delay. The p95 value is the delay that 95% of sampled
  frames met or beat in the last refresh, up to 256 samples. It measures arrival on
  the PC to processing by the window thread. It excludes phone capture, network travel
  and final display scanout. The down arrow includes frames skipped for rate limiting.
  Compare the same scrolling list at the same window size with each setting.

For a black picture, stop viewing. Click the decoder name under the title until it shows **CPU**, then try **View Screen** again. The name cycles
through automatic D3D11 / CPU, CPU and the Windows player. The Windows player relies on
system HEVC support and disables the preview size and frame rate options.

## Pairing and recovery

- **First connection** requires iOS 27 or later and Developer Mode under Settings → Privacy
  & Security. Developer Mode reduces phone security. Follow the viewer's setup prompts.
  Preparing developer tools may download files and contact Apple.
- **First Wi-Fi pairing** — Choose Pair over Wi-Fi. On the phone, open Settings → Privacy & Security →
  Developer Mode → Other Devices. Select DeviceSteer. If asked, enter your own passcode
  on the phone first, then the separate six-digit pairing code shown on the PC.
- **USB** — Open [Apple Devices](https://apps.microsoft.com/detail/9np83lwlpz9k) and check
  that it sees your unlocked phone. Trust your PC on the phone if prompted.
  Windows needs compatible Apple drivers for the computer’s processor.
- **More → Sleep** or **More → Wake** sends a short Sleep / Wake press. Locking can interrupt control and lock detection
  can fail. Unlock on the physical iPhone and reconnect if needed. **Dim iPhone screen**
  changes brightness only. Restoration is approximate, so check brightness afterward.
- **Away from home** — USB works alongside cellular data. For a nearby phone without a router, see **Settings → Connection → Hotspot help**. Join the iPhone hotspot before choosing **Review gateway**. Verify it belongs to your phone before pressing Connect. A hotspot may only share internet access.
  The **Connect by private IP (experimental)** command checks one previously paired phone
  on a private network. A phone alone on cellular may not answer. For tests with a home VPN,
  a hotspot or a second PC, read [CONNECTIVITY.md](CONNECTIVITY.md).

Display, speaker mode, scrolling and connection choices are remembered separately for each iPhone.
Recording choices, keyboard shortcuts and window preferences apply across phones.
Settings are in `%LOCALAPPDATA%\local.devicesteer.viewer\preview-settings.json`. Keep this
folder private because it also holds pairing data. Uninstalling via Windows Settings →
Apps → Installed apps leaves settings, pairings and captures in place.

See `DeviceSteer-Preview16-Source.zip` for source and build scripts and `Licenses\FFmpeg.txt`
for library licensing and rebuild instructions.
