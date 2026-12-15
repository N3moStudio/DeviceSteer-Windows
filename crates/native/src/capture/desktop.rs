//! The Windows half of a clipboard transfer. Always close the clipboard before doing
//! image conversion or waiting on the phone. No file paths or rich formats are copied.
use std::{ffi::OsString, path::PathBuf, ptr, time::Duration};

use anyhow::{Context, Result, ensure};
use devicesteer_core::Clipboard;
use windows::{
    Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND},
        Graphics::Imaging::*,
        System::{Com::*, DataExchange::*, Memory::*, SystemInformation::GetLocalTime},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

use super::transfer::{MAX_BYTES, MAX_TEXT, bitmap, decode_text, dib_header, encode_text};

// Standard Winuser.h clipboard formats. Registered PNG is preferred for transparency.
const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;

pub(crate) fn folder(video: bool) -> Result<PathBuf> {
    let id = if video {
        FOLDERID_Videos
    } else {
        FOLDERID_Pictures
    };
    storage_dir(id)
}

fn storage_dir(id: windows::core::GUID) -> Result<PathBuf> {
    let base = unsafe {
        let path = SHGetKnownFolderPath(&id, KF_FLAG_CREATE, None)?;
        let name: OsString = path.to_hstring().to_os_string();
        CoTaskMemFree(Some(path.0.cast()));
        name
    };
    let dir = PathBuf::from(base).join("DeviceSteer");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn next_path(video: bool) -> Result<PathBuf> {
    let dir = folder(video)?;
    unique_path(dir, if video { "mp4" } else { "png" })
}
fn unique_path(dir: PathBuf, ext: &str) -> Result<PathBuf> {
    let t = unsafe { GetLocalTime() };
    let stem = format!(
        "DeviceSteer {:04}-{:02}-{:02} {:02}-{:02}-{:02}.{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    );
    for i in 0..100 {
        let extra = if i == 0 {
            String::new()
        } else {
            format!(" ({i})")
        };
        let path = dir.join(format!("{stem}{extra}.{ext}"));
        if !path.try_exists()? && !path.with_extension(format!("{ext}.part")).try_exists()? {
            return Ok(path);
        }
    }
    anyhow::bail!("no free capture name")
}

pub fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

struct Owner(HWND);
impl Drop for Owner {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

struct Open;
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

impl Open {
    fn new(owner: Option<HWND>) -> Result<Self> {
        for _ in 0..4 {
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Ok(Self);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        unsafe {
            OpenClipboard(owner)?;
        }
        Ok(Self)
    }

    fn available(&self, format: u32) -> bool {
        format != 0 && unsafe { IsClipboardFormatAvailable(format) }.is_ok()
    }

    fn bytes(&self, format: u32, limit: usize) -> Result<Vec<u8>> {
        // These formats are HGLOBALs owned by Windows. Copy while both the clipboard
        // and the handle are locked. The allocation, not the sender, bounds the read.
        unsafe {
            let handle = HGLOBAL(GetClipboardData(format)?.0);
            let len = GlobalSize(handle);
            ensure!(len != 0 && len <= limit, "invalid clipboard size");
            let ptr = GlobalLock(handle).cast::<u8>();
            ensure!(!ptr.is_null(), "clipboard lock failed");
            let bytes = std::slice::from_raw_parts(ptr, len).to_vec();
            let _ = GlobalUnlock(handle);
            Ok(bytes)
        }
    }

    fn private(&self) -> bool {
        for name in [
            w!("ExcludeClipboardContentFromMonitorProcessing"),
            w!("Clipboard Viewer Ignore"),
        ] {
            let id = unsafe { RegisterClipboardFormatW(name) };
            if id == 0 || self.available(id) {
                return true;
            }
        }
        for name in [
            w!("CanIncludeInClipboardHistory"),
            w!("CanUploadToCloudClipboard"),
        ] {
            let id = unsafe { RegisterClipboardFormatW(name) };
            // Only an explicit TRUE allows sharing if the owner supplied a policy.
            if id == 0
                || (self.available(id)
                    && !self
                        .bytes(id, 64)
                        .is_ok_and(|v| v.starts_with(&1u32.to_le_bytes())))
            {
                return true;
            }
        }
        false
    }
}

pub fn read() -> Result<(u32, Clipboard)> {
    let lock = Open::new(None)?;
    if lock.private() {
        return Ok((sequence(), Clipboard::Other));
    }
    let png = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    let value = if lock.available(png) || lock.available(CF_DIB) {
        let is_png = lock.available(png);
        let bytes = lock.bytes(if is_png { png } else { CF_DIB }, MAX_BYTES)?;
        let count = sequence();
        drop(lock);
        let input = if is_png {
            bytes
        } else {
            bitmap(&bytes).context("invalid DIB")?
        };
        // Re-encoding also strips HGLOBAL padding and unrelated metadata.
        let image = Image::decode(&input)?;
        return Ok((
            count,
            Clipboard::Image {
                uti: "public.png".into(),
                bytes: image.into_png()?,
            },
        ));
    } else if lock.available(CF_UNICODETEXT) {
        let data = lock.bytes(CF_UNICODETEXT, 2 * MAX_TEXT + 16)?;
        Clipboard::Text(decode_text(&data).context("invalid Unicode text")?)
    } else {
        Clipboard::Other
    };
    Ok((sequence(), value))
}

pub struct Prepared(Vec<(u32, Vec<u8>)>);

pub fn prepare(value: Clipboard) -> Result<Prepared> {
    let data = match value {
        Clipboard::Text(t) => vec![(CF_UNICODETEXT, encode_text(&t))],
        Clipboard::Image { bytes, .. } => {
            let image = Image::decode(&bytes)?;
            let mut dib = dib_header(image.width, image.height);
            dib.extend_from_slice(&image.bgra);
            let mut formats = vec![(CF_DIB, dib)];
            let png = unsafe { RegisterClipboardFormatW(w!("PNG")) };
            if png != 0 {
                formats.push((png, image.into_png()?));
            }
            formats
        }
        _ => anyhow::bail!("unsupported clipboard"),
    };
    Ok(Prepared(data))
}

struct Block(HGLOBAL);
impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalFree(Some(self.0));
        }
    }
}

impl Block {
    fn new(bytes: &[u8]) -> Result<Self> {
        unsafe {
            let block = Self(GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len())?);
            let ptr = GlobalLock(block.0).cast::<u8>();
            ensure!(!ptr.is_null(), "clipboard lock failed");
            ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            let _ = GlobalUnlock(block.0);
            Ok(block)
        }
    }
}

pub fn write(data: Prepared, before: u32) -> Result<Option<u32>> {
    // Allocate every format before EmptyClipboard, so an allocation failure won't
    // destroy a previous copy. Windows takes ownership only on SetClipboardData success.
    let mut formats = Vec::new();
    for (format, bytes) in data.0 {
        formats.push((format, Block::new(&bytes)?));
    }
    unsafe {
        // OpenClipboard(NULL) followed by EmptyClipboard leaves no valid owner for Set.
        // All formats are rendered eagerly, so this message-only window can go away.
        let owner = Owner(CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            PCWSTR::null(),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )?);
        let lock = Open::new(Some(owner.0))?;
        if sequence() != before {
            return Ok(None);
        }
        EmptyClipboard()?;
        for (format, block) in formats {
            SetClipboardData(format, Some(HANDLE(block.0.0)))?;
            std::mem::forget(block);
        }
        drop(lock);
        drop(owner);
        Ok(Some(sequence()))
    }
}

struct Com;
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

struct Image {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}

impl Image {
    fn decode(bytes: &[u8]) -> Result<Self> {
        // WIC reads the PNG, JPEG and TIFF UTIs exposed by the phone service, as well
        // as BMP on Windows. Do not allocate the pixel buffer from unchecked dimensions.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let _com = Com;
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stream = SHCreateMemStream(Some(bytes)).context("image stream")?;
            let decoder = factory.CreateDecoderFromStream(
                &stream,
                ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )?;
            let frame = decoder.GetFrame(0)?;
            let (mut width, mut height) = (0, 0);
            frame.GetSize(&mut width, &mut height)?;
            ensure!(
                width != 0
                    && height != 0
                    && u64::from(width) * u64::from(height) <= MAX_BYTES as u64 / 4,
                "invalid image size"
            );
            let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &frame)?;
            let mut bgra = vec![0; (width * height * 4) as usize];
            source.CopyPixels(ptr::null(), width * 4, &mut bgra)?;
            Ok(Self {
                width,
                height,
                bgra,
            })
        }
    }

    fn into_png(mut self) -> Result<Vec<u8>> {
        for pixel in self.bgra.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::Fast);
            let mut writer = encoder.write_header()?;
            writer.write_image_data(&self.bgra)?;
            writer.finish()?;
        }
        Ok(bytes)
    }
}

/// Save only an explicit clipboard request, never the source item's path or filename.
pub fn export(value: Clipboard) -> Result<PathBuf> {
    use std::io::Write;
    let (ext, data) = super::files::export_payload(value)?;
    let path = unique_path(storage_dir(FOLDERID_Downloads)?, ext)?;
    let mut file = std::fs::File::create_new(&path)?;
    if let Err(err) = file.write_all(&data) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(err.into());
    }
    Ok(path)
}
