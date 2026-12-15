# Windows ARM64 and x64 installers

Build the native viewer ZIP first. On Linux, install NSIS 3.11, 7-Zip and Python 3.11 or later. Run this from the repository root with the matching ZIP path.

```sh
python3 scripts/build-installer.py /path/to/DeviceSteer-Preview11-ARM64.zip
python3 scripts/build-installer.py /path/to/DeviceSteer-Preview11-x64.zip
```

The builder reads the preview number from the archive name and checks it against the app. It verifies the checksums and PE machine types for both the viewer and decoder, builds the app icon, compiles the setup wizard and extracts the result to compare every payload file against the ZIP. The verified installer lands beside the archive.

The standard NSIS x86 wizard runs under Windows emulation and checks for the matching native processor before installing. Both the app and its decoder run natively. Setup works offline and requests no administrator privileges.

## Check an upgrade

Use a disposable Windows 11 account on each architecture. Install the earlier setup, then check that **DeviceSteer** appears in Start and **Settings → Apps → Installed apps**. The shortcut should open the viewer from `%LOCALAPPDATA%\Programs\DeviceSteer`.

Open the newer installer while the viewer is running. Close the viewer when prompted, then retry. Verify that the app opens from the same shortcut and Windows shows the updated preview number.

Uninstall from Installed apps. Check that the shortcut and application files disappear. Setup leaves unrelated files alone and keeps `%LOCALAPPDATA%\local.devicesteer.viewer`, which holds pairings and preferences. Use a dummy file for this check. No phone is needed.
