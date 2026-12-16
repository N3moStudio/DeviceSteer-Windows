//! Snapshot only the local record names and file metadata. A record with
//! damaged contents can still be forgotten. Never recurse through the store.
use super::{store_dir, valid_udid};
use anyhow::{Result, bail};
use std::{fs, io::ErrorKind, path::Path, time::SystemTime};

#[derive(PartialEq)]
struct Record {
    id: String,
    modified: Option<SystemTime>,
    length: u64,
}

/// A list of DeviceSteer Wi-Fi records to display a confirmation for. Removal
/// rechecks the snapshot after the dialog, including when another viewer is open.
pub struct WifiRemoval {
    selected: Option<String>,
    records: Vec<Record>,
}

fn linked(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Also reject junctions and other reparse points.
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    m.is_symlink()
}

fn check_file(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && !linked(&m) => Ok(Some(m)),
        Ok(_) => bail!("Unexpected item in Wi-Fi pairing store"),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

impl WifiRemoval {
    pub fn one(id: &str) -> Result<Self> {
        Self::snapshot(&store_dir(), Some(id))
    }
    pub fn all() -> Result<Self> {
        Self::snapshot(&store_dir(), None)
    }
    pub fn count(&self) -> usize {
        self.records.len()
    }
    pub fn remove(self) -> Result<usize> {
        self.remove_in(&store_dir())
    }

    fn snapshot(dir: &Path, selected: Option<&str>) -> Result<Self> {
        if selected.is_some_and(|id| !valid_udid(id)) {
            bail!("Invalid phone identifier");
        }
        let mut records = Vec::new();
        match fs::symlink_metadata(dir) {
            Ok(m) if m.is_dir() && !linked(&m) => {}
            Ok(_) => bail!("Unexpected Wi-Fi pairing directory"),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Ok(Self {
                    selected: selected.map(str::to_owned),
                    records,
                });
            }
            Err(e) => return Err(e.into()),
        }
        for item in fs::read_dir(dir)? {
            let path = item?.path();
            if path.extension().is_none_or(|ext| ext != "plist") {
                continue;
            }
            let Some(id) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| valid_udid(s))
            else {
                continue;
            };
            if selected.is_some_and(|wanted| wanted != id) {
                continue;
            }
            let Some(m) = check_file(&path)? else {
                continue;
            };
            check_file(&path.with_extension("json"))?;
            records.push(Record {
                id: id.to_owned(),
                modified: m.modified().ok(),
                length: m.len(),
            });
        }
        records.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(Self {
            selected: selected.map(str::to_owned),
            records,
        })
    }

    fn remove_in(self, dir: &Path) -> Result<usize> {
        if Self::snapshot(dir, self.selected.as_deref())?.records != self.records {
            bail!("Pairings changed. Review your saved phones and try again.");
        }
        let mut failed = false;
        for record in &self.records {
            let path = dir.join(format!("{}.plist", record.id));
            // Delete only the matching optional description and the selected
            // pairing. Leave other settings, Bluetooth and USB trust alone.
            if let Err(e) = fs::remove_file(path.with_extension("json"))
                && e.kind() != ErrorKind::NotFound
            {
                failed = true;
            }
            if fs::remove_file(&path).is_err() {
                failed = true;
            }
        }
        if failed {
            bail!("Could not remove every selected Wi-Fi file. Refresh and check the list.");
        }
        Ok(self.count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn folder() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ds-reset-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&d).unwrap();
        d
    }
    #[test]
    fn forget_one_and_reset_all_include_unreadable_records_and_preserve_other_files() {
        let d = folder();
        for file in [
            "one.plist",
            "one.json",
            "two.plist",
            "three-four.plist",
            "three-four.json",
            "notes.json",
            "preview-settings.json",
            "unrelated.plist.bak",
            "odd.name.plist",
            ".wifi-pending.tmp",
        ] {
            fs::write(d.join(file), b"broken").unwrap();
        }
        fs::create_dir(d.join("nested")).unwrap();
        fs::write(d.join("nested/one.plist"), b"keep").unwrap();
        for id in ["", "..", "../one", "one.plist", "dir/one", "dir\\one"] {
            assert!(WifiRemoval::snapshot(&d, Some(id)).is_err());
        }
        assert_eq!(
            WifiRemoval::snapshot(&d, Some("one"))
                .unwrap()
                .remove_in(&d)
                .unwrap(),
            1
        );
        assert!(
            !d.join("one.json").exists()
                && !d.join("one.plist").exists()
                && d.join("two.plist").is_file()
        );
        let rest = WifiRemoval::snapshot(&d, None).unwrap();
        assert_eq!(rest.count(), 2);
        assert_eq!(rest.remove_in(&d).unwrap(), 2);
        assert_eq!(WifiRemoval::snapshot(&d, None).unwrap().count(), 0);
        for f in [
            "notes.json",
            "preview-settings.json",
            "unrelated.plist.bak",
            "odd.name.plist",
            ".wifi-pending.tmp",
            "nested/one.plist",
        ] {
            assert!(d.join(f).is_file());
        }
        assert!(!d.join("three-four.json").exists());
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn changed_snapshot_or_unexpected_cache_fails_closed() {
        let d = folder();
        fs::write(d.join("one.plist"), b"old").unwrap();
        let original = WifiRemoval::snapshot(&d, None).unwrap();
        fs::write(d.join("two.plist"), b"second").unwrap();
        assert!(original.remove_in(&d).is_err());
        let one = WifiRemoval::snapshot(&d, Some("one")).unwrap();
        fs::write(d.join("one.plist"), b"replaced").unwrap();
        assert!(one.remove_in(&d).is_err());
        fs::create_dir(d.join("one.json")).unwrap();
        assert!(WifiRemoval::snapshot(&d, None).is_err());
        assert!(d.join("one.plist").is_file() && d.join("two.plist").is_file());
        fs::remove_dir_all(d).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn redirected_store_and_links_are_untouched() {
        let d = folder();
        let link = d.join("redirect");
        std::os::unix::fs::symlink(&d, &link).unwrap();
        fs::write(d.join("one.plist"), b"original").unwrap();
        assert!(WifiRemoval::snapshot(&link, None).is_err());
        std::os::unix::fs::symlink(d.join("one.plist"), d.join("two.plist")).unwrap();
        assert!(WifiRemoval::snapshot(&d, None).is_err());
        assert_eq!(fs::read(d.join("one.plist")).unwrap(), b"original");
        fs::remove_dir_all(d).unwrap();
    }
}
