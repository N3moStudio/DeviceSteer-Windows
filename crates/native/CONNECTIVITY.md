# Connect your iPhone near you or away from home

## Reconnect a saved iPhone

On startup, DeviceSteer reads the saved phones in the current Windows account before it searches over USB and Wi-Fi. A saved phone can appear before it is reachable. With multiple phones, use the device selector or **Manage pairings → Next phone** to choose one.

- Choose **Reconnect** for a saved iPhone. If verification fails, unlock it and use **Retry connection**. This keeps the same phone and pairing. **Refresh** updates the list. **Pair over Wi-Fi** starts a new pairing if the iPhone forgot the computer or keeps rejecting it.
- On an offline phone, choose **Connect when nearby** for one automatic attempt. A timed-out manual connection leaves this option off. Switching away pauses the search. Keep DeviceSteer open and in front. Choose **Cancel auto-connect** to disarm it, or select another phone. The watch never creates a new pairing. It checks the selected phone’s identity and skips automatic recording.
- To use the last phone after restarting DeviceSteer, enable **Settings → Quick → Customize → Open last iPhone on startup**. The initial ten-second search can continue as a watch on that saved phone’s offline card. A manual address is excluded. Nothing starts at Windows sign-in.
- Both devices must be reachable on the same local network for this discovery method. The watch follows the saved phone’s identity across networks. It is independent of the Wi-Fi network name. School or guest networks can block local discovery.
- During a new pairing, the timer counts down the PC’s three-minute setup window starting when the phone connects. The phone can end its prompt sooner. DeviceSteer distinguishes a timeout before the code, an interrupted connection, a code it could not verify and an expired attempt. After **Wi-Fi pairing saved**, cancelling the remaining check leaves the new pairing in place.

## Check your connection

Click the phone name in the live Workspace or open **Settings → Connection**. Live diagnostics run while this page is visible and the session is active. Allow time for a new sample each time you open the page. **Reply** measures the round trip of an existing display request, including iPhone processing. After the first reading, the app uses the median of three successful requests. **Lost packets** counts missing video packet sequence numbers in the recent window, including possible local receive overruns. **Local p95** measures processing on the PC. None of these measures total touch-to-display delay. A dash means no fresh reading. A still screen can have a reply time without fresh video statistics.

Enable **Settings → Quick → Workspace → Save connection history** to keep up to 24 recent events locally. Choose **Connection history** to review or export them. History starts off, including on upgrade. Older entries stay on this PC and remain hidden while off. If the app offers recovery after an interruption, confirm only when you want to reopen the same phone.

## If your iPhone says Connection Interrupted

If the PC shows a six-digit code, the phone has already reached DeviceSteer. Dismiss the message on the iPhone and click **Cancel** on the PC if the code is still visible. Leave your saved pairings and network settings alone.

1. Close older copies of DeviceSteer and open Preview 26. Keep both devices on the same trusted Wi-Fi.
2. Choose **Pair over Wi-Fi** on the PC, or **Try Again** on the pairing error screen. On the iPhone, open **Settings → Privacy & Security → Developer Mode → Other Devices**, select **DeviceSteer** and tap **Pair**.
3. Enter your iPhone passcode only on the iPhone. Wait for the separate pairing prompt there, then enter the new six digits shown on the PC. A previous code will no longer work.
4. If interrupted again, note the Windows error title or whether the PC still displays the code. Keep both codes private. Once pairing succeeds, use **Reconnect** for later sessions.

## If the laptop is missing on the iPhone

1. Join the same trusted, non-guest home Wi-Fi and unlock the iPhone. On the laptop, choose **Pair over Wi-Fi** and leave that screen open.
2. On the iPhone go to **Settings → Privacy & Security → Developer Mode → Other Devices**. Select **DeviceSteer** and tap **Pair**. Follow the iPhone prompts. Enter your phone passcode only on the iPhone. DeviceSteer shows a separate six-digit code when the iPhone asks for it. Keep both private.
3. If the PC says **Waiting for iPhone** and DeviceSteer is missing, choose **Try Windows discovery**. Leave the PC pairing window open or minimized. On the iPhone, go back one page and reopen **Developer Mode**. Leave its switch on. **Windows discovery** means Windows accepted the announcement. **Windows unavailable · Local retry** means DeviceSteer is trying its own announcement again. Neither status confirms that the iPhone received it.
4. If the phone still cannot see the PC, check **Windows Security → Firewall & network protection → Allow an app through firewall**. On a trusted home network with a Private profile, check the Private rule for the installed `%LOCALAPPDATA%\Programs\DeviceSteer\devicesteer-native.exe`. Keep the firewall enabled. Guest, school and isolated networks can block communication even with the same Wi-Fi name. If you change networks, cancel and start pairing again.
5. **Reconnect** uses an existing trust relationship. It cannot replace a record removed from the iPhone. A timeout by itself is not a reason to erase pairings or reset network settings. USB trust and Windows Bluetooth pairing are separate.

## Test the connection

For the first test, keep your iPhone and PC together. Pair over Wi-Fi in DeviceSteer, choose **View Screen**, open Calculator and click a digit. Verify it appears on the phone. This confirms picture and input independently. A previous USB trust prompt alone does not create the wireless pairing used by the private IP option.

| Where the phone is | What to try | What can prevent it |
|---|---|---|
| Same room, regular Wi-Fi unavailable | Personal Hotspot or the laptop’s mobile hotspot | The iPhone may offer internet access without advertising its developer services. |
| Same room, Wi-Fi radios unavailable | Try Bluetooth Personal Area Network, or USB with the iPhone using LTE or 5G | Bluetooth tethering is an experiment. Video needs significantly more bandwidth than keyboard events. |
| At home, no second PC | A home router with remote-access VPN service and **Connect by private IP** | Experimental. The phone must be reachable, awake and willing to answer. |
| At home, second PC available | Run the viewer beside the iPhone, preferably over USB. Use a private remote desktop session to that PC. | Additional latency, home PC power settings, Windows edition and iPhone lock. |
| The iPhone itself is away on cellular only | If both devices already have a trusted private VPN, try the phone’s VPN address. | Highly experimental. iOS may expose neither discovery nor screen sharing on this interface. There is no unattended cloud service. |

## Recovery while viewing

**Settings → Connection → Switch on disconnect** lets a dropped session try the same phone on
another available transport. Set it while stopped. USB needs a trusted data connection.
Wi-Fi needs an existing DeviceSteer pairing and a reachable phone. The viewer can also
notice a reconnected cable while waiting for that phone. Recovery may interrupt viewing.
No automatic switching occurs during a healthy stream or a private address session.
Check the transport after recovery and restart any recording and clipboard sync you need.
If a live PC wakes with switching enabled, the viewer asks the existing media session for
its video stream identity and requests a fresh frame. A failed check can trigger recovery
to the same verified phone. An idle viewer only resumes discovery. Authentication or
setup failures require your attention. Sleeping or locked phones may still need unlocking.

**Prefer Wi-Fi** controls the first connection. It cannot create a Wi-Fi pairing or keep both
transports streaming at once. The Connection tab shows recent incoming video rate, packet
gaps and frame jitter. A low arrival rate can also mean the phone screen is still.

A previously live **private address** session can retry the same address and phone up to
four times within a shared 32-second reopening budget. Stop cancels recovery. Pairing
and identity errors stop the attempt. A new private connection still requires your action.

## Same room without a Wi-Fi router

**Settings → Connection → Hotspot help** has the steps and a shortcut to Windows Wi-Fi settings.
You still need a working local link between the phone and laptop. The internet connection
can use cellular data. No router or second PC is needed to try the nearby hotspot option.

1. On the iPhone open **Settings → Personal Hotspot → Allow Others to Join**. Stay there while Windows joins the iPhone’s hotspot. If the network name is missing, try **Maximize Compatibility**. Your carrier must support hotspot use. Laptop internet traffic can use your data allowance.
2. Unlock the iPhone, disconnect the USB cable and click **Refresh** in the viewer. Choose the phone and **View Screen**. Test Calculator.
3. If the list is empty, stop viewing and choose **Hotspot help → Review gateway**. This reads the current PC’s adapter settings. A single private IPv4 gateway on the connected Wi-Fi subnet may appear in an editable prompt. **Only use it while joined to your own iPhone hotspot.** A household router can also be a gateway. If the box is empty, check the IPv4 default gateway in the connected Wi-Fi properties. Press Connect only after checking the address. No query goes out until you confirm. DeviceSteer still verifies the saved pairing.
4. If needed, try the reverse. When Windows can share its connection, open **Settings → Network & internet → Mobile hotspot**, share over Wi-Fi and connect the iPhone to that network. Click **Refresh**. For the address test use **Settings → Wi-Fi → ⓘ → IP Address** on the phone.
5. Turn off any temporary hotspot after the test. If both devices lack working Wi-Fi radios, use USB. To force a USB trial, turn off **Prefer Wi-Fi on connect**, click **Refresh**, connect and check for **USB** in the live header.

[Apple Personal Hotspot guidance](https://support.apple.com/guide/iphone/iph45447ca6/ios) covers internet sharing. Apple does not promise that a phone hosting a hotspot advertises its developer services. A second phone’s hotspot or a travel router can also work if it lets connected devices communicate with each other.

## No USB and no working Wi-Fi radio

[Apple](https://support.apple.com/en-gb/guide/iphone/iph45447ca6/26/ios) and [Microsoft](https://support.microsoft.com/en-us/windows/hardware/bluetooth/connect-to-a-bluetooth-network-in-windows) describe Bluetooth internet sharing. **DeviceSteer video over Bluetooth tethering is unverified.** Use a phone previously paired over Wi-Fi with DeviceSteer. Ordinary Bluetooth pairing by itself gives the app no control.

1. Turn on Personal Hotspot and Bluetooth on your iPhone. Pair the PC and iPhone through Windows Bluetooth settings.
2. In Windows, go to **Settings → Bluetooth & devices → Devices**, expand your iPhone and look for **Personal Area Network (PAN) → Join → Access Point → Connect**. The option depends on the Bluetooth drivers and hotspot support.
3. Click **Refresh** in the viewer. If needed, use the private address test with the **IPv4 default gateway of the connected Bluetooth adapter**. You can find it in Windows Terminal by running `ipconfig`. Do not share the full output.
4. If the phone does not respond or the video falls behind, disconnect the PAN. Use a separate hotspot, a working wireless adapter or USB. The viewer’s frame cap reduces local rendering work. It does not lower the incoming video bitrate.

## Test one private address

1. Start at home with **both devices on the same trusted network**. Stop viewing. Check the iPhone's IPv4 address in **Settings → Wi-Fi → ⓘ**.
2. In the viewer, open **Settings → Connection → Connect by address**. Enter the phone's address. The viewer checks only that one address. It requires an existing DeviceSteer Wi-Fi pairing. It does not save the IP between launches.
3. Check the displayed phone name and **Private network** label before choosing **View Screen**. Click a digit in Calculator, then stop. Click **Refresh** to return to normal automatic discovery.
4. If the private address test fails on the home network but **Refresh** works, use automatic discovery. This result means the phone or network did not complete directed discovery or the connection. A longer-distance attempt is unlikely to improve it.

The experimental path sends a short [directed DNS-SD query](https://www.rfc-editor.org/rfc/rfc6762#section-5.5) for the phone’s existing service. The viewer checks the pairing tag, performs pair verification and opens an encrypted tunnel. It checks the device identity again on every connection. There is no public listener or port-forwarding setup. A timeout is not a reason to erase the pairing.

## At school with the iPhone at home

A home router that provides a **VPN server for access to the home network** can stay on without a PC. A VPN subscription that only changes your internet exit location does not provide this route. Use networks and VPNs you have permission to use.

- First run the private address test above. If possible, reserve the iPhone’s home Wi-Fi address in your router’s DHCP settings. Save the address privately.
- Use the router manufacturer’s remote-access VPN instructions. From another permitted network, connect the PC to your home VPN and repeat the address test. Test while still near the iPhone so you can see any prompts. A VPN can carry the traffic, but local discovery, the additional tunnel connection and sleep behavior remain device-dependent.
- Test after the iPhone locks. **If the iPhone asks for Face ID or your passcode, unlock on the physical phone.** Remote control can end at that point. Keep your normal locking settings. Do not count on all-day school access or leave the phone unlocked.

Without a working private network route or a second trusted host, a phone at home cannot be reached from the viewer at school. Never expose the phone’s developer services, pairing files or Windows Remote Desktop on the public internet.

## Using another Windows PC at home

Use the matching ARM64 or x64 build on your own compatible host. Pair that PC locally and check that input works. Through a trusted private network, open **… → Open Windows Remote Desktop** on the PC, then connect to the home PC in the Microsoft client. Start DeviceSteer inside that session and test the USB connection. The menu launches the Windows client only. It changes no permissions, enables no server and stores no credentials. [Windows Home cannot host Microsoft Remote Desktop](https://learn.microsoft.com/en-us/windows-server/remote/remote-desktop-services/remotepc/remote-desktop-allow-access). The host must stay awake. Some remote sessions may need the CPU decoder. Physical unlocking can still be required.

## How this compares with a Mac

[Apple iPhone Mirroring](https://support.apple.com/en-us/120421) also requires a nearby iPhone for live control. It keeps the phone locked, routes audio and integrates notifications, the clipboard and supported file transfers. Notifications can reach the Mac from farther away. Windows Preview 17 uses developer services, requires Developer Mode and provides local screen control, optional PC sound, text and image clipboard transfer and session recording. For file transfers, drop local files on the viewer or drag an exported clipboard item into Explorer. Other files and Windows notifications can use Microsoft Phone Link on a nearby PC. See START HERE.txt for setup. Arbitrary items inside a mirrored iPhone app cannot be dragged straight into Explorer.

**Dim iPhone screen** sends six brightness decreases. Turning it off or closing normally attempts the same number of increases. iOS auto-brightness, a minimum level and connection loss can affect the result. Dimming does not lock or secure the physical display.
