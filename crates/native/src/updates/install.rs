//! Stream into an unpublished file and verify GitHub's digest, the exact
//! byte count and this project's NSIS launcher before exposing an .exe.
use super::Release;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};

const INVALID: &str = "Installer verification failed. Nothing was installed.";
const NETWORK: &str = "Update transfer failed. Check your network and try again.";
const DISK: &str = "Could not save the verified installer in Downloads.";

// The GitHub asset URL is derived from the validated release tag and name.
// At most one HTTPS redirect, to an exact GitHub release storage hostname.
// Never log or persist the signed query string.
pub(super) fn asset_location(location: &str) -> Option<(&str, &str)> {
    if location.len() > 8192
        || !location
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'#' | b'\\'))
    {
        return None;
    }
    let url = location.strip_prefix("https://")?;
    let (host, path) = url.split_at(url.find('/')?);
    if matches!(
        host,
        "release-assets.githubusercontent.com" | "objects.githubusercontent.com"
    ) && path.starts_with("/github-production-release-asset/")
    {
        Some((host, path))
    } else {
        None
    }
}

// Both supported builds have an x86 NSIS stub. Architecture refers to the
// native payload. Check our versioned OriginalFilename in the PE resource
// section as well as the API asset's architecture-specific name and hash.
fn installer_header(header: &[u8], name: &str) -> Option<()> {
    fn word(b: &[u8], i: usize) -> Option<u16> {
        Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
    }
    fn number(b: &[u8], i: usize) -> Option<usize> {
        Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize)
    }
    if !header.starts_with(b"MZ") {
        return None;
    }
    let offset = number(header, 60)?;
    if !(64..=65536).contains(&offset) {
        return None;
    }
    let pe = header.get(offset..)?;
    if !pe.starts_with(b"PE\0\0\x4c\x01")
        || word(pe, 20)? != 224
        || word(pe, 22)? & 0x2002 != 2
        || word(pe, 24)? != 0x10b
        || word(pe, 24 + 68)? != 2
    {
        return None;
    }
    let count = word(pe, 6)? as usize;
    if !(1..=96).contains(&count) {
        return None;
    }
    let sections = pe.get(248..248 + 40 * count)?.as_chunks::<40>().0;
    let section = sections
        .iter()
        .find(|entry| entry.starts_with(b".rsrc\0\0\0"))?;
    let start = number(section, 20)?;
    let resources = header.get(start..start.checked_add(number(section, 16)?)?)?;
    let marker: Vec<_> = format!("OriginalFilename\0{name}\0")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    resources
        .windows(marker.len())
        .any(|v| v == marker)
        .then_some(())
}

fn verify(
    mut input: impl Read,
    mut output: impl Write,
    release: Release,
) -> Result<(), &'static str> {
    const HEADER_LIMIT: usize = 1024 * 1024;
    let mut header = Vec::new();
    let mut hash = Sha256::new();
    let mut total = 0;
    let mut buf = [0u8; 32 * 1024];
    loop {
        let n = input.read(&mut buf).map_err(|_| NETWORK)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > release.size {
            return Err(INVALID);
        }
        let chunk = &buf[..n];
        hash.update(chunk);
        header.extend_from_slice(&chunk[..n.min(HEADER_LIMIT - header.len())]);
        output.write_all(chunk).map_err(|_| DISK)?;
    }
    if total != release.size
        || <[u8; 32]>::from(hash.finalize()) != release.digest
        || installer_header(&header, &release.name()).is_none()
    {
        return Err(INVALID);
    }
    Ok(())
}

#[cfg(windows)]
pub fn download(release: Release) -> Result<std::path::PathBuf, &'static str> {
    let dir = windows_files::folder()?;
    windows_files::save(&dir, release, || {
        super::http::installer(release).map_err(|_| NETWORK)
    })
}

#[cfg(windows)]
mod windows_files {
    use super::*;
    use std::{
        fs::{self, File, OpenOptions},
        os::windows::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawHandle,
        },
        path::{Path, PathBuf},
    };
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_GENERIC_WRITE, FILE_RENAME_INFO,
            FILE_SHARE_READ, FileRenameInfo, SetFileInformationByHandle,
        },
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_Downloads, KF_FLAG_CREATE, SHGetKnownFolderPath},
    };
    pub(super) fn folder() -> Result<PathBuf, &'static str> {
        let downloads = unsafe {
            let name = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_CREATE, None)
                .map_err(|_| DISK)?;
            let dir = PathBuf::from(name.to_hstring().to_os_string());
            CoTaskMemFree(Some(name.0.cast()));
            dir
        };
        let dir = downloads.join("DeviceSteer");
        fs::create_dir_all(&dir).map_err(|_| DISK)?;
        Ok(dir)
    }
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if !self.0.as_os_str().is_empty() {
                let _ = fs::remove_file(&self.0);
            }
        }
    }

    // Publish the same handle we just verified. Reopening the staging path
    // by name would let another process substitute a different file.
    fn publish(file: &File, dest: &Path) -> windows::core::Result<()> {
        let path: Vec<u16> = dest.as_os_str().encode_wide().collect();
        if path.len() >= 32768 || !dest.is_absolute() {
            return Err(windows::core::Error::empty());
        }
        let bytes = path.len() * size_of::<u16>();
        let len = size_of::<FILE_RENAME_INFO>() + bytes;
        // FILE_RENAME_INFO ends in a variable-size UTF-16 name. Use pointer
        // alignment and leave ReplaceIfExists false and RootDirectory null.
        let mut buf = vec![0usize; len.div_ceil(size_of::<usize>())];
        unsafe {
            let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
            (*info).FileNameLength = bytes as u32;
            std::ptr::copy_nonoverlapping(
                path.as_ptr(),
                std::ptr::addr_of_mut!((*info).FileName).cast(),
                path.len(),
            );
            SetFileInformationByHandle(
                HANDLE(file.as_raw_handle()),
                FileRenameInfo,
                info.cast(),
                len as u32,
            )
        }
    }

    pub(super) fn save<R: Read>(
        dir: &Path,
        release: Release,
        fetch: impl FnOnce() -> Result<R, &'static str>,
    ) -> Result<PathBuf, &'static str> {
        const EXISTS: &str = "There is already an installer with this name in Downloads.";
        let meta = dir.symlink_metadata().map_err(|_| DISK)?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(DISK);
        }
        let name = release.name();
        let dest = dir.join(&name);
        if dest.try_exists().map_err(|_| DISK)? {
            return Err(EXISTS);
        }
        let body = fetch()?;
        let temp = dir.join(format!(".{name}.{}.part", std::process::id()));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ.0)
            .access_mode(FILE_GENERIC_WRITE.0 | DELETE.0)
            .open(&temp)
            .map_err(|_| DISK)?;
        // The cleanup guard is created only after the exclusive create, so it
        // cannot remove a file that was already present.
        let mut pending = Cleanup(temp);
        {
            let mut file = file;
            verify(body, &mut file, release)?;
            file.sync_all().map_err(|_| DISK)?;
            // Keep Windows' protections for Internet downloads. Fail closed if
            // the selected filesystem cannot retain the security zone stream.
            let mut zone = pending.0.as_os_str().to_owned();
            zone.push(":Zone.Identifier");
            let mut marker = File::create_new(zone).map_err(|_| DISK)?;
            let text = format!(
                "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl={}\r\n",
                release.installer()
            );
            marker
                .write_all(text.as_bytes())
                .and_then(|_| marker.sync_all())
                .map_err(|_| DISK)?;
            drop(marker);
            publish(&file, &dest).map_err(|_| if dest.exists() { EXISTS } else { DISK })?;
            pending.0.clear();
        }
        Ok(dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn fixture() -> (Release, Vec<u8>) {
        let mut body = vec![0u8; 2048];
        let mut r = Release {
            version: 23,
            prefix: "preview-",
            arch: "ARM64",
            size: body.len() as u64,
            digest: [0; 32],
        };
        body[..2].copy_from_slice(b"MZ");
        body[60] = 128;
        let pe = &mut body[128..];
        pe[0..6].copy_from_slice(b"PE\0\0\x4c\x01");
        pe[6] = 1;
        pe[20] = 224;
        pe[22] = 2;
        pe[24] = 11;
        pe[25] = 1;
        pe[24 + 68] = 2;
        pe[248..253].copy_from_slice(b".rsrc");
        pe[248 + 16..248 + 20].copy_from_slice(&512u32.to_le_bytes());
        pe[248 + 20..248 + 24].copy_from_slice(&512u32.to_le_bytes());
        let marker: Vec<_> = format!("OriginalFilename\0{}\0", r.name())
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        body[576..576 + marker.len()].copy_from_slice(&marker);
        r.digest = Sha256::digest(&body).into();
        (r, body)
    }

    #[test]
    fn exact_tls_storage_host_and_bounded_location_only() {
        let asset = "/github-production-release-asset/123/target?token=test";
        for host in [
            "release-assets.githubusercontent.com",
            "objects.githubusercontent.com",
        ] {
            assert_eq!(
                asset_location(&format!("https://{host}{asset}")),
                Some((host, asset))
            );
        }
        for base in [
            "http://release-assets.githubusercontent.com",
            "https://objects.githubusercontent.com:443",
            "https://example.org",
            "https://github.com",
            "https://objects.githubusercontent.com@localhost",
            "https://objects.githubusercontent.com.fake",
            "https://objects.githubusercontent.com\\attacker",
            "https://objects.githubusercontent.com/other",
            "https://objects.githubusercontent.com\n",
        ] {
            assert!(asset_location(&format!("{base}{asset}")).is_none());
        }
        assert!(
            asset_location(&format!(
                "https://objects.githubusercontent.com{asset}{}",
                "0".repeat(8193)
            ))
            .is_none()
        );
    }

    #[test]
    fn wrong_architecture_version_launcher_or_corrupt_sections_fail_even_with_a_matching_hash() {
        let (r, body) = fixture();
        let check = |bytes: Vec<u8>, release: Release| {
            let digest = Sha256::digest(&bytes).into();
            verify(
                Cursor::new(bytes),
                std::io::sink(),
                Release { digest, ..release },
            )
        };
        assert_eq!(
            check(body.clone(), Release { arch: "x64", ..r }),
            Err(INVALID)
        );
        assert_eq!(
            check(body.clone(), Release { version: 24, ..r }),
            Err(INVALID)
        );
        for index in [0, 60, 128, 132, 134, 148, 151, 152, 220, 376, 395, 399, 602] {
            let mut damaged = body.clone();
            damaged[index] ^= 0xff;
            assert_eq!(check(damaged, r), Err(INVALID), "{index}");
        }
    }

    #[test]
    fn require_size_and_sha256_for_all_bytes_including_payload() {
        let (r, mut body) = fixture();
        let mut output = Vec::new();
        assert_eq!(verify(Cursor::new(&body), &mut output, r), Ok(()));
        assert_eq!(output, body);
        assert_eq!(
            verify(Cursor::new(&body[1..]), std::io::sink(), r),
            Err(INVALID)
        );
        body[1600] = 0xab;
        assert_eq!(verify(Cursor::new(&body), std::io::sink(), r), Err(INVALID));
        body.push(0);
        assert_eq!(verify(Cursor::new(&body), std::io::sink(), r), Err(INVALID));
        assert_eq!(
            verify(
                Cursor::new(body),
                &mut [0u8; 8][..],
                Release {
                    size: r.size + 1,
                    ..r
                }
            ),
            Err(DISK)
        );
    }

    #[cfg(windows)]
    #[test]
    fn publishes_the_checked_image_and_preserves_the_windows_internet_zone() {
        use super::windows_files::save;
        use std::{fs, path::Path};
        let dir = std::env::temp_dir().join(format!(
            "ds-check-publish-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&dir).unwrap();
        let (r, body) = fixture();
        let path = save(&dir, r, || Ok(Cursor::new(&body))).unwrap();
        assert_eq!(path, dir.join(r.name()));
        assert_eq!(fs::read(&path).unwrap(), body);
        // A POSIX-backed Wine drive may represent an alternate data stream
        // as a visible sidecar. Native NTFS must carry the mark on rename.
        let stream = |path: &Path| {
            let mut name = path.as_os_str().to_owned();
            name.push(":Zone.Identifier");
            name
        };
        let probe = dir.join("probe");
        fs::write(&probe, b"").unwrap();
        fs::write(stream(&probe), b"probe").unwrap();
        let renamed = dir.join("renamed");
        fs::rename(probe, &renamed).unwrap();
        if fs::read(stream(&renamed)).is_ok() || std::env::var_os("GITHUB_ACTIONS").is_some() {
            let zone = fs::read_to_string(stream(&path)).unwrap();
            assert!(zone.contains("ZoneId=3") && zone.contains(&r.installer()));
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn failed_verification_cleans_up_and_setup_never_replaces_existing_files() {
        use super::windows_files::save;
        use std::fs;
        let dir = std::env::temp_dir().join(format!(
            "ds-check-install-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&dir).unwrap();
        let (r, mut body) = fixture();
        body[1600] = 42;
        assert_eq!(save(&dir, r, || Ok(Cursor::new(&body))), Err(INVALID));
        assert_eq!(dir.read_dir().unwrap().count(), 0);
        fs::write(dir.join(r.name()), "prior download").unwrap();
        assert!(save(&dir, r, || Ok(Cursor::new(&body))).is_err());
        assert_eq!(fs::read(dir.join(r.name())).unwrap(), b"prior download");
        fs::remove_dir_all(dir).unwrap();
    }
}
