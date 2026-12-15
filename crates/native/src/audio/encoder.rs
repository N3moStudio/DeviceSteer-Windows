//! A recording worker owns both codecs. This path does not enable PC playback.
use super::winmm::Library;
use anyhow::{Context, Result, ensure};
use std::{ffi::c_void, mem::size_of_val, ptr};
use windows::{Win32::System::LibraryLoader::GetProcAddress, core::s};

type Open = unsafe extern "C" fn() -> *mut c_void;
type Close = unsafe extern "C" fn(*mut c_void);
type Decode = unsafe extern "C" fn(*mut c_void, *const u8, i32, *mut i16, usize) -> i32;
type Encode = unsafe extern "C" fn(*mut c_void, *const i16, usize, *mut u8, usize) -> i32;

pub struct Encoder {
    _module: Library,
    decoder: *mut c_void,
    encoder: *mut c_void,
    decode: Decode,
    encode: Encode,
    close_decoder: Close,
    close_encoder: Close,
    packet: [u8; 2048],
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // Both contexts belong to the module, which remains loaded until Drop returns.
        unsafe {
            (self.close_encoder)(self.encoder);
            (self.close_decoder)(self.decoder);
        }
    }
}

impl Encoder {
    pub fn new() -> Result<Self> {
        Self::from_library(Library::load()?)
    }

    fn from_library(module: Library) -> Result<Self> {
        // Resolve every symbol before allocating codec state. These signatures
        // match the C entry points in codec/audio.c, including byte lengths.
        unsafe {
            macro_rules! entry {
                ($name:literal, $t:ty) => {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $t>(
                        GetProcAddress(module.0, s!($name)).context($name)?,
                    )
                };
            }
            // Probe the new export first. A decoder-only DLL from a previous
            // installation fails here before any entry point is invoked.
            let open_encoder = entry!("ds_aac_open", Open);
            let open_decoder = entry!("ds_audio_open", Open);
            let decode = entry!("ds_audio_decode", Decode);
            let encode = entry!("ds_aac_encode", Encode);
            let close_decoder = entry!("ds_audio_close", Close);
            let close_encoder = entry!("ds_aac_close", Close);
            let decoder = open_decoder();
            ensure!(!decoder.is_null(), "AAC-ELD recording decoder");
            let encoder = open_encoder();
            if encoder.is_null() {
                close_decoder(decoder);
                anyhow::bail!("AAC-LC recording encoder");
            }
            Ok(Self {
                _module: module,
                decoder,
                encoder,
                decode,
                encode,
                close_decoder,
                close_encoder,
                packet: [0; 2048],
            })
        }
    }

    /// Decode one AAC-ELD payload into 10 ms of interleaved stereo PCM.
    pub fn decode(&mut self, payload: &[u8], pcm: &mut [i16; 960]) -> Result<()> {
        let size = size_of_val(pcm);
        let written = unsafe {
            (self.decode)(
                self.decoder,
                payload.as_ptr(),
                payload.len().try_into()?,
                pcm.as_mut_ptr(),
                size,
            )
        };
        ensure!(written == size as i32, "AAC-ELD decode ({written})");
        Ok(())
    }

    /// Feed 1024 stereo samples. The first calls may yield no packet.
    pub fn encode(&mut self, pcm: &[i16; 2048]) -> Result<Option<&[u8]>> {
        self.submit(Some(pcm))
    }

    /// Call until None to recover every delayed packet after the final block.
    pub fn flush(&mut self) -> Result<Option<&[u8]>> {
        self.submit(None)
    }

    fn submit(&mut self, pcm: Option<&[i16; 2048]>) -> Result<Option<&[u8]>> {
        let (data, len) = pcm.map_or((ptr::null(), 0), |p| (p.as_ptr(), size_of_val(p)));
        let written = unsafe {
            (self.encode)(
                self.encoder,
                data,
                len,
                self.packet.as_mut_ptr(),
                self.packet.len(),
            )
        };
        ensure!(written >= 0, "AAC-LC encode ({written})");
        if written == 0 {
            return Ok(None);
        }
        let packet = self
            .packet
            .get(..written as usize)
            .context("AAC-LC packet size")?;
        Ok(Some(packet))
    }
}

#[cfg(test)]
#[test]
fn no_encoder_export_returns_error_before_calling_any_codec() -> Result<()> {
    use windows::{
        Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        core::w,
    };
    // A system DLL provides a valid loader handle without any codec exports.
    let module = unsafe {
        Library(LoadLibraryExW(
            w!("kernel32.dll"),
            None,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )?)
    };
    let err = Encoder::from_library(module)
        .err()
        .context("missing export")?;
    assert_eq!(err.to_string(), "ds_aac_open");
    Ok(())
}
