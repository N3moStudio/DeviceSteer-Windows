//! Validate the release locally. Construct the installer URL using only
//! recognized literals and a bounded version. Never run downloaded code.
pub const RELEASES: &str = "https://github.com/N3moStudio/DeviceSteer-Windows/releases";
const LIMIT: usize = 256 * 1024;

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
    prefix: &'static str,
    arch: &'static str,
}
impl Release {
    fn name(self) -> String {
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
    let release_info = Release {
        version,
        prefix,
        arch,
    };
    let name = release_info.name();
    let url = release_info.installer();
    let assets = release["assets"].as_array().ok_or(())?;
    let found = assets.iter().any(|a| {
        a["name"] == name
            && a["state"] == "uploaded"
            && a["size"].as_u64().is_some_and(|n| n > 0)
            && a["browser_download_url"] == url
    });
    Ok(found.then_some(release_info))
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
mod http {
    use std::{
        ffi::c_void,
        ptr::{null, null_mut},
        time::{Duration, Instant},
    };
    use windows::{
        Win32::Networking::WinHttp::*,
        core::{Error, PCWSTR, Result, w},
    };

    struct Handle(*mut c_void);
    impl Handle {
        fn new(raw: *mut c_void) -> Result<Self> {
            if raw.is_null() {
                Err(Error::from_thread())
            } else {
                Ok(Self(raw))
            }
        }
    }
    impl Drop for Handle {
        fn drop(&mut self) {
            // Each live handle is owned once and dropped after its children.
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    pub(super) fn latest() -> Result<(u32, Vec<u8>)> {
        let end = Instant::now() + Duration::from_secs(12);
        // All calls are synchronous on a worker. Buffers stay live for the
        // duration of each call, and WinHTTP validates the server certificate.
        unsafe {
            let session = Handle::new(WinHttpOpen(
                w!("DeviceSteer-Windows"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ))?;
            WinHttpSetTimeouts(session.0, 2500, 3000, 3000, 3000)?;
            let host = Handle::new(WinHttpConnect(session.0, w!("api.github.com"), 443, 0))?;
            let request = Handle::new(WinHttpOpenRequest(
                host.0,
                w!("GET"),
                w!("/repos/N3moStudio/DeviceSteer-Windows/releases/latest"),
                PCWSTR::null(),
                PCWSTR::null(),
                null(),
                WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
            ))?;
            let disabled = WINHTTP_DISABLE_REDIRECTS
                | WINHTTP_DISABLE_COOKIES
                | WINHTTP_DISABLE_AUTHENTICATION;
            WinHttpSetOption(
                Some(request.0),
                WINHTTP_OPTION_DISABLE_FEATURE,
                Some(&disabled.to_ne_bytes()),
            )?;
            WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
            WinHttpReceiveResponse(request.0, null_mut())?;
            let mut status = 0u32;
            let mut size = size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&raw mut status).cast()),
                &mut size,
                null_mut(),
            )?;
            let mut body = Vec::new();
            if status == 200 {
                let mut chunk = [0u8; 8192];
                loop {
                    if Instant::now() >= end {
                        return Err(Error::empty());
                    }
                    let mut read = 0;
                    WinHttpReadData(
                        request.0,
                        chunk.as_mut_ptr().cast(),
                        chunk.len() as u32,
                        &mut read,
                    )?;
                    if read == 0 {
                        break;
                    }
                    if body.len() + read as usize > super::LIMIT {
                        return Err(Error::empty());
                    }
                    body.extend_from_slice(&chunk[..read as usize]);
                }
            }
            Ok((status, body))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> serde_json::Value {
        let name = "DeviceSteer-Preview11-Setup-ARM64.exe";
        json!({
            "draft":false,"prerelease":false,"tag_name":"v1.0.0-preview.11",
            "assets":[{"name":name,"state":"uploaded","size":1234,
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
