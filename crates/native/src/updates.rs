//! Validate the release locally. Construct the installer URL using only
//! recognized literals and a bounded version. Never run downloaded code.
pub const RELEASES: &str = "https://github.com/N3moStudio/DeviceSteer-Windows/releases";
const LIMIT: usize = 256 * 1024;
const MAX_INSTALLER: u64 = 128 * 1024 * 1024;

fn sha256(value: &str) -> Option<[u8; 32]> {
    let hex = value.strip_prefix("sha256:")?;
    if hex.len() != 64 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let mut digest = [0; 32];
    for (i, item) in digest.iter_mut().enumerate() {
        *item = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(digest)
}

fn preview(tag: &str) -> Option<u32> {
    let n = tag
        .strip_prefix("v1.0.0-preview.")
        .or_else(|| tag.strip_prefix("1.0.0-preview."))
        .or_else(|| tag.strip_prefix("preview-"))?;
    // Match the installer builder's decimal preview range.
    if n.len() > 4 || n.starts_with('0') || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Release {
    pub version: u32,
    pub size: u64,
    digest: [u8; 32],
    prefix: &'static str,
    arch: &'static str,
}
impl Release {
    pub fn name(self) -> String {
        format!(
            "DeviceSteer-Preview{}-Setup-{}.exe",
            self.version, self.arch
        )
    }
    pub fn installer(self) -> String {
        format!(
            "{RELEASES}/download/{}{}/{}",
            self.prefix,
            self.version,
            self.name()
        )
    }
}
fn available(status: u32, bytes: &[u8], current: u32, arch: &str) -> Result<Option<Release>, ()> {
    if status == 404 {
        return Ok(None);
    }
    if status != 200 || bytes.len() > LIMIT {
        return Err(());
    }
    let release: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| ())?;
    if release["draft"] != false || release["prerelease"] != false {
        return Ok(None);
    }
    let tag = release["tag_name"].as_str().ok_or(())?;
    let version = preview(tag).ok_or(())?;
    if version <= current {
        return Ok(None);
    }
    let arch = match arch {
        "ARM64" => "ARM64",
        "x64" => "x64",
        _ => return Err(()),
    };
    let prefix = ["v1.0.0-preview.", "1.0.0-preview.", "preview-"]
        .into_iter()
        .find(|s| tag.starts_with(s))
        .ok_or(())?;
    let mut release_info = Release {
        version,
        prefix,
        arch,
        size: 0,
        digest: [0; 32],
    };
    let name = release_info.name();
    let assets = release["assets"].as_array().ok_or(())?;
    let mut matching = assets.iter().filter(|a| a["name"] == name);
    let Some(asset) = matching.next() else {
        return Ok(None);
    };
    if matching.next().is_some() {
        return Err(());
    }
    if asset["state"] != "uploaded" || asset["browser_download_url"] != release_info.installer() {
        return Ok(None);
    }
    let size = asset["size"].as_u64().ok_or(())?;
    if size == 0 {
        return Ok(None);
    }
    if !(512..=MAX_INSTALLER).contains(&size) {
        return Err(());
    }
    release_info.size = size;
    release_info.digest = asset["digest"].as_str().and_then(sha256).ok_or(())?;
    Ok(Some(release_info))
}

#[cfg(windows)]
pub fn check() -> Result<Option<Release>, ()> {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "ARM64",
        "x86_64" => "x64",
        _ => return Err(()),
    };
    let current = preview(env!("CARGO_PKG_VERSION")).ok_or(())?;
    let (status, bytes) = http::latest().map_err(|_| ())?;
    available(status, &bytes, current, arch)
}

#[cfg(windows)]
mod http;
mod install;
#[cfg(windows)]
pub use install::download;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> serde_json::Value {
        let name = "DeviceSteer-Preview11-Setup-ARM64.exe";
        json!({
            "draft":false,"prerelease":false,"tag_name":"v1.0.0-preview.11",
            "assets":[{"name":name,"state":"uploaded","size":1234, "digest":format!("sha256:{}", "ab".repeat(32)),
                "browser_download_url":format!("{RELEASES}/download/v1.0.0-preview.11/{name}")}]
        })
    }

    #[test]
    fn requires_a_newer_release_with_matching_architecture() {
        let data = fixture().to_string();
        let check = |current, arch| {
            available(200, data.as_bytes(), current, arch).map(|v| v.map(|r| r.version))
        };
        assert_eq!(check(10, "ARM64"), Ok(Some(11)));
        assert_eq!(check(10, "x64"), Ok(None));
        assert_eq!(check(11, "ARM64"), Ok(None));
        assert_eq!(check(12, "ARM64"), Ok(None));
        assert_eq!(
            available(200, data.replace("ARM64", "x64").as_bytes(), 10, "x64")
                .map(|v| v.map(|r| r.version)),
            Ok(Some(11))
        );
    }

    #[test]
    fn download_prompt_only_uses_known_tags_and_the_current_build() {
        let data = fixture().to_string();
        for prefix in ["preview-", "1.0.0-preview.", "v1.0.0-preview."] {
            let data = data.replace("v1.0.0-preview.", prefix);
            let r = available(200, data.as_bytes(), 10, "ARM64")
                .unwrap()
                .unwrap();
            assert_eq!(
                r.installer(),
                format!("{RELEASES}/download/{prefix}11/DeviceSteer-Preview11-Setup-ARM64.exe")
            );
        }
        assert!(available(200, data.as_bytes(), 10, "../unsafe").is_err());
    }
    #[test]
    fn rejects_incomplete_or_untrusted_assets() {
        let check = |v: serde_json::Value| available(200, v.to_string().as_bytes(), 10, "ARM64");
        for key in ["draft", "prerelease"] {
            let mut v = fixture();
            v[key] = json!(true);
            assert_eq!(check(v), Ok(None));
        }
        for (key, value) in [
            ("state", json!("starter")),
            ("size", json!(0)),
            ("name", json!("DeviceSteer-Preview10-Setup-ARM64.exe")),
            (
                "browser_download_url",
                json!("https://example.com/other.exe"),
            ),
        ] {
            let mut v = fixture();
            v["assets"][0][key] = value;
            assert_eq!(check(v), Ok(None));
        }
    }

    #[test]
    fn downloadable_release_needs_one_exact_bounded_digest() {
        let check = |v: serde_json::Value| available(200, v.to_string().as_bytes(), 10, "ARM64");
        let r = check(fixture()).unwrap().unwrap();
        assert_eq!(r.size, 1234);
        assert_eq!(r.digest, [0xab; 32]);
        for digest in [
            json!(null),
            json!(""),
            json!("md5:000000"),
            json!("sha256:ab"),
            json!(format!("sha256:{}", "æ".repeat(32))),
            json!(format!("sha256:{}", "gg".repeat(32))),
            json!(format!("sha256:{}", "ff".repeat(33))),
        ] {
            let mut v = fixture();
            v["assets"][0]["digest"] = digest;
            assert_eq!(check(v), Err(()));
        }
        let mut v = fixture();
        v["assets"][0]["size"] = json!(MAX_INSTALLER + 1);
        assert_eq!(check(v), Err(()));
        let mut v = fixture();
        let duplicate = v["assets"][0].clone();
        v["assets"].as_array_mut().unwrap().push(duplicate);
        assert_eq!(check(v), Err(()));
    }
    #[test]
    fn strict_version_and_response_bounds() {
        assert!(preview(env!("CARGO_PKG_VERSION")).is_some());
        assert_eq!(preview("preview-12"), Some(12));
        for tag in [
            "preview-0",
            "preview-01",
            "preview-+4",
            "preview-10000",
            "v1.0.0-preview.2-rc1",
            "v1.0.0-preview.4/other",
        ] {
            assert_eq!(preview(tag), None);
        }
        assert_eq!(available(404, &[], 10, "ARM64"), Ok(None));
        for code in [301, 403, 429, 500] {
            assert_eq!(available(code, &[], 10, "ARM64"), Err(()));
        }
        assert_eq!(available(200, b"bad", 10, "ARM64"), Err(()));
        let mut large = fixture().to_string();
        large.push_str(&" ".repeat(LIMIT));
        assert_eq!(available(200, large.as_bytes(), 10, "ARM64"), Err(()));
    }
}
