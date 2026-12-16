//! Synchronous WinHTTP on the update worker. Windows verifies TLS. Redirects,
//! cookies and credentials stay disabled on both API and file requests.
use super::{LIMIT, Release};
use std::{
    ffi::c_void,
    io::{self, Read},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows::{
    Win32::Networking::WinHttp::*,
    core::{Error, HSTRING, PCWSTR, Result, w},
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
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

pub(super) struct Response {
    // Drop child handles before their parents.
    request: Handle,
    _host: Handle,
    _session: Handle,
    status: u32,
    deadline: Instant,
}
impl Response {
    fn get(server: &str, path: &str, deadline: Instant) -> Result<Self> {
        if Instant::now() >= deadline {
            return Err(Error::empty());
        }
        unsafe {
            let session = Handle::new(WinHttpOpen(
                w!("DeviceSteer-Windows"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ))?;
            WinHttpSetTimeouts(session.0, 2500, 3000, 3000, 5000)?;
            let host = Handle::new(WinHttpConnect(session.0, &HSTRING::from(server), 443, 0))?;
            let request = Handle::new(WinHttpOpenRequest(
                host.0,
                w!("GET"),
                &HSTRING::from(path),
                PCWSTR::null(),
                PCWSTR::null(),
                null(),
                WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH | WINHTTP_FLAG_ESCAPE_DISABLE_QUERY,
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
            Ok(Self {
                request,
                _host: host,
                _session: session,
                status,
                deadline,
            })
        }
    }
    fn location(&self) -> Result<String> {
        let mut buf = [0u16; 8192];
        let mut bytes = size_of_val(&buf) as u32;
        unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                WINHTTP_QUERY_LOCATION,
                PCWSTR::null(),
                Some(buf.as_mut_ptr().cast()),
                &mut bytes,
                null_mut(),
            )?;
        }
        String::from_utf16(&buf[..bytes as usize / 2]).map_err(|_| Error::empty())
    }
}
impl Read for Response {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        if Instant::now() >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut count = 0;
        unsafe {
            WinHttpReadData(
                self.request.0,
                dst.as_mut_ptr().cast(),
                dst.len().min(64 * 1024) as u32,
                &mut count,
            )
        }
        .map_err(|_| io::Error::other("Update transfer failed"))?;
        Ok(count as usize)
    }
}

pub(super) fn latest() -> Result<(u32, Vec<u8>)> {
    let res = Response::get(
        "api.github.com",
        "/repos/N3moStudio/DeviceSteer-Windows/releases/latest",
        Instant::now() + Duration::from_secs(12),
    )?;
    let status = res.status;
    let mut body = Vec::new();
    if status == 200 {
        res.take(LIMIT as u64 + 1)
            .read_to_end(&mut body)
            .map_err(|_| Error::empty())?;
    }
    Ok((status, body))
}
pub(super) fn installer(release: Release) -> Result<Response> {
    let end = Instant::now() + Duration::from_secs(120);
    let url = release.installer();
    let path = url
        .strip_prefix("https://github.com")
        .ok_or_else(Error::empty)?;
    let mut res = Response::get("github.com", path, end)?;
    if matches!(res.status, 301 | 302 | 303 | 307 | 308) {
        let location = res.location()?;
        let (server, path) = super::install::asset_location(&location).ok_or_else(Error::empty)?;
        res = Response::get(server, path, end)?;
    }
    if res.status != 200 {
        return Err(Error::empty());
    }
    Ok(res)
}
