# Windows ARM64 and x64 installers

Build the native viewer ZIP first. On Linux, install NSIS 3.11, 7-Zip and Python 3.11 or later. Run from the repository root with the matching ZIP path.

```sh
python3 installer/test_installer.py
python3 scripts/build-installer.py /path/to/DeviceSteer-Preview28-ARM64.zip
python3 scripts/build-installer.py /path/to/DeviceSteer-Preview28-x64.zip
```

The default build works offline and produces an unsigned installer beside the archive. The builder checks the exact set of files, checksums, preview number, icons and the machine types of the viewer and decoder. It extracts the completed installer and compares each payload file against the ZIP. Use trusted build inputs. The ZIP contains its own checksums, so they cannot establish who created it.

The standard NSIS x86 wizard runs under Windows emulation and checks for the matching native processor. The viewer and decoder run natively. Setup works offline and requests no administrator privileges.

## Optional signing for release maintainers

Use a trusted Windows build machine with NSIS 3.11, 7-Zip and Python 3.11 or later on PATH. Make the Windows SDK signing tool available by its absolute path. The current user's personal certificate store must have access to the intended code signing certificate and its private key through the configured provider. Set the three environment variables in this PowerShell example to the tool path, the certificate's 40-digit hexadecimal thumbprint and the provider's HTTPS RFC 3161 timestamp URL. Timestamping and trust verification may require network access.

```powershell
python scripts/build-installer.py .\DeviceSteer-Preview28-ARM64.zip `
    --signtool $env:SIGNTOOL_PATH `
    --sign-thumbprint $env:SIGNING_THUMBPRINT `
    --timestamp-url $env:TIMESTAMP_URL
```

The thumbprint selects the certificate. SignTool uses SHA-256 for the signature and timestamp. The builder signs and verifies the viewer, decoder, embedded uninstaller and Setup, recalculating the packaged checksums. A signing or verification error stops publication. The original ZIP stays untouched. The resulting ZIP and installer appear in a new folder beside it, such as `DeviceSteer-Preview28-ARM64-signed`. Publish only the verified outputs from that folder. Keep signing keys and passwords out of the workspace.

Before distribution, check the publisher, timestamp and Windows trust chain on a separate Windows machine. Verify Setup and the three installed binaries. The offline tests use simulated signing operations. They do not check Windows certificate trust.

## Check an upgrade

Use a disposable Windows 11 account on each architecture. Install the earlier setup, then check that **DeviceSteer** appears in Start and **Settings → Apps → Installed apps**. The shortcut should open the viewer from `%LOCALAPPDATA%\Programs\DeviceSteer`.

Open the newer installer while the viewer is running. Close the viewer when prompted, then retry. Verify that the app opens from the same shortcut and Windows shows the updated preview number.

Starting with Preview 16, Setup checks for locked files, conflicting files at unregistered locations, redirected paths and newer installed versions before making changes. Verify these cases in a disposable account. An older installer built before these checks may still permit a downgrade. If Setup reports a collision, review and back up the existing file before moving it. A preflight check cannot guarantee rollback after a disk or power failure.

Uninstall from Installed apps. Check that the shortcut and application files disappear. Setup leaves unrelated files alone and keeps `%LOCALAPPDATA%\local.devicesteer.viewer`, which holds pairings and preferences. Use a dummy file for this check. No phone is needed.
