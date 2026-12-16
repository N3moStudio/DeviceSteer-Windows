//! Load the optional decoder from the EXE directory only. All calls happen on a
//! dedicated blocking thread, never in the window procedure or the device runtime.
use crate::{
    engine::{Event, Notify},
    picture::{
        Adaptive, Continuity, ConversionTrial, Decode, Mailbox, Pacing, Picture, Resolution,
        TrialStep, output_size,
    },
};
use anyhow::{Context, Result, bail, ensure};
use devicesteer_core::{Display, Frame};
use std::ffi::c_void;
use tokio::sync::broadcast::{Receiver, error::RecvError};
use tokio::time::Instant;
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        Graphics::Dxgi::IDXGISwapChain1,
        System::LibraryLoader::*,
    },
    core::{HSTRING, Interface, s},
};

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub edge: usize,
    pub fps: u32,
    pub adaptive: bool,
    pub processor: bool,
    pub direct: bool,
    pub tune_gpu: bool,
}
type Open = unsafe extern "C" fn(i32) -> *mut c_void;
type Close = unsafe extern "C" fn(*mut c_void);
type Dimensions = unsafe extern "C" fn(*mut c_void, *mut i32, *mut i32);
type SendPacket = unsafe extern "C" fn(*mut c_void, *const u8, i32) -> i32;
type Render = unsafe extern "C" fn(*mut c_void, i32, i32, i32, i32, *mut u8, i32, usize) -> i32;
type SetProcessor = unsafe extern "C" fn(*mut c_void, i32);
type Present = unsafe extern "C" fn(*mut c_void, i32, i32, i32, i32) -> *mut c_void;
struct Library(HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}
struct Decoder {
    _module: Library,
    close: Close,
    flush: unsafe extern "C" fn(*mut c_void),
    dimensions: Dimensions,
    send: SendPacket,
    render: Render,
    trial: Option<(SetProcessor, ConversionTrial)>,
    present: Option<Present>,
    bound: Option<IDXGISwapChain1>,
    ctx: *mut c_void,
}
impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            (self.close)(self.ctx);
        }
    }
}
impl Decoder {
    fn new(gpu: bool, options: Options) -> Result<Self> {
        let path = std::env::current_exe()?.with_file_name("DeviceSteerHEVC.dll");
        // Dynamic entry points match the exported C signatures in codec/decoder.c.
        // The library stays resident until ds_close returns.
        unsafe {
            let lib = Library(
                LoadLibraryExW(
                    &HSTRING::from(path.as_os_str()),
                    None,
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
                .context("DeviceSteerHEVC.dll")?,
            );
            macro_rules! get {
                ($name:literal,$t:ty) => {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $t>(
                        GetProcAddress(lib.0, s!($name)).context($name)?,
                    )
                };
            }
            let open = get!("ds_open", Open);
            let close = get!("ds_close", Close);
            let flush = get!("ds_flush", unsafe extern "C" fn(*mut c_void));
            let dimensions = get!("ds_dimensions", Dimensions);
            let send = get!("ds_send", SendPacket);
            let render = get!("ds_render", Render);
            // Preserve compatibility with a replaceable Preview 8 decoder.
            let present = if gpu && options.direct {
                GetProcAddress(lib.0, s!("ds_present")).map(|f| {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, Present>(f)
                })
            } else {
                None
            };
            // Auto starts with ordinary D3D11 readback. Old, replaceable
            // decoders without the switch keep that path for the session.
            let trial = if gpu && options.tune_gpu && !options.processor && !options.direct {
                GetProcAddress(lib.0, s!("ds_set_processor")).map(|f| {
                    let set = std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        SetProcessor,
                    >(f);
                    (set, ConversionTrial::default())
                })
            } else {
                None
            };
            let ctx = open(if gpu && (options.processor || present.is_some()) {
                2
            } else {
                i32::from(gpu)
            });
            ensure!(!ctx.is_null(), "HEVC ds_open");
            Ok(Self {
                _module: lib,
                close,
                flush,
                dimensions,
                send,
                render,
                trial,
                present,
                bound: None,
                ctx,
            })
        }
    }
    fn decode(&mut self, f: &Frame) -> Result<i32> {
        let bytes = f.annexb.as_slice();
        let len = i32::try_from(bytes.len())?;
        // ds_send synchronously copies the bytes, and never retains a Rust pointer.
        let mode = unsafe { (self.send)(self.ctx, bytes.as_ptr(), len) };
        ensure!(mode >= 0, "HEVC ds_send ({mode})");
        Ok(mode)
    }
    fn present_direct(
        &mut self,
        visible: (usize, usize),
        size: (usize, usize),
        notify: &Notify,
    ) -> bool {
        let Some(present) = self.present else {
            return false;
        };
        // A non-null return owns one reference. Adopt it even on the fast path.
        let raw = unsafe {
            present(
                self.ctx,
                visible.0 as i32,
                visible.1 as i32,
                size.0 as i32,
                size.1 as i32,
            )
        };
        if raw.is_null() {
            return false;
        }
        let chain = unsafe { IDXGISwapChain1::from_raw(raw) };
        if self.bound.as_ref().is_some_and(|old| old.as_raw() == raw) {
            return true;
        }
        // Only the initial bind or a changed output needs a round trip.
        // Never wait indefinitely on a busy, closing, or unsupported UI.
        let (result, reply) = std::sync::mpsc::channel();
        notify(Event::Attach(crate::video::Attach {
            chain: chain.clone(),
            result,
        }));
        if reply.recv_timeout(std::time::Duration::from_millis(600)) == Ok(true) {
            self.bound = Some(chain);
            true
        } else {
            false
        }
    }
    fn render(
        &mut self,
        display: &Display,
        edge: usize,
        hardware: bool,
        mailbox: &Mailbox,
        notify: &Notify,
    ) -> Result<Picture> {
        let (mut dw, mut dh) = (0, 0);
        unsafe { (self.dimensions)(self.ctx, &mut dw, &mut dh) };
        ensure!(dw > 0 && dh > 0, "HEVC dimensions");
        // The decoded image can include black padding even at full resolution.
        let (pw, ph) = display.picture_px((dw as u32, dh as u32));
        let visible = (pw as usize, ph as usize);
        ensure!(
            visible.0 > 0 && visible.1 > 0 && visible.0 <= dw as usize && visible.1 <= dh as usize,
            "HEVC crop"
        );
        let (w, h) = output_size(visible.0, visible.1, edge);
        ensure!(w <= 4096 && h <= 4096, "HEVC output size");
        // Give the UI the entire decode interval to return its previous buffer.
        let mut picture = if self.present_direct(visible, (w, h), notify) {
            Picture {
                processor: true,
                direct: true,
                ..Default::default()
            }
        } else {
            mailbox.buffer()
        };
        picture.w = w;
        picture.h = h;
        picture.decoded = (dw as usize, dh as usize);
        if picture.direct {
            return Ok(picture);
        }
        // Do not retry a failed driver or composition binding every frame.
        self.present = None;
        self.bound = None;
        picture.prepare_pixels();
        if let Some((set, trial)) = &mut self.trial
            && trial.change_edge(edge)
        {
            unsafe { set(self.ctx, 0) };
        }
        // Measure synchronous transfer, scaling and color conversion only.
        let trial = self
            .trial
            .as_mut()
            .map(|(set, trial)| (*set, trial, Instant::now()));
        let code = unsafe {
            (self.render)(
                self.ctx,
                visible.0 as i32,
                visible.1 as i32,
                w as i32,
                h as i32,
                picture.pixels.as_mut_ptr().cast(),
                (w * 4) as i32,
                picture.pixels.len() * 4,
            )
        };
        ensure!(code >= 0, "HEVC ds_render ({code})");
        picture.processor = code == 1;
        if let Some((set, trial, start)) = trial {
            let step = trial.sample((w, h), hardware, picture.processor, start.elapsed());
            // Keep the D3D11 label stable until the processor wins.
            picture.processor = step == TrialStep::KeepProcessor;
            match step {
                TrialStep::Collect => {}
                TrialStep::TryProcessor => unsafe { set(self.ctx, 1) },
                TrialStep::KeepProcessor => self.trial = None,
                TrialStep::UseCpu => {
                    unsafe { set(self.ctx, 0) };
                    self.trial = None;
                }
            }
        }
        Ok(picture)
    }
}
/// Once ds_send has copied a packet, the preview needs its arrival time
/// but no compressed data. Keep only hardware keyframes eligible for retry.
struct Pending {
    mode: i32,
    arrived: std::time::Instant,
    keyframe: bool,
    retry: Option<Frame>,
}
impl Pending {
    fn new(mode: i32, f: Frame) -> Self {
        Self {
            mode,
            arrived: f.arrived,
            keyframe: f.keyframe,
            retry: (mode == 2 && f.keyframe).then_some(f),
        }
    }
}

pub fn pump(
    mut frames: Receiver<Frame>,
    display: Display,
    notify: Notify,
    gpu: bool,
    options: Options,
) -> Result<()> {
    let mut decoder = Decoder::new(gpu, options).or_else(|_| Decoder::new(false, options))?;
    let mailbox = Mailbox::default();
    mailbox.set_pacing(Pacing {
        edge: options.edge,
        fps: options.fps,
        adaptive: options.adaptive,
        ..Pacing::default()
    });
    let runtime = tokio::runtime::Handle::current();
    let mut continuity = Continuity::default();
    let mut adaptive = Adaptive::default();
    let mut resolution = Resolution::default();
    let mut last = None;
    let mut pending = None;
    let mut submitted = 0_u64;
    let mut dropped = 0;
    loop {
        // All waits happen on this worker. Idle sessions have no video timer.
        let incoming = if pending.is_some() {
            runtime
                .block_on(mailbox.next(&mut frames, last, adaptive))
                .transpose()
        } else {
            Some(frames.blocking_recv())
        };
        if let Some(result) = incoming {
            let f = match result {
                Ok(f) => f,
                Err(RecvError::Closed) => return Ok(()),
                Err(RecvError::Lagged(n)) => bail!("HEVC queue (+{n})"),
            };
            match continuity.check(f.lost, f.keyframe) {
                Decode::Skip => {
                    dropped += 1;
                    continue;
                }
                Decode::Resume => {
                    if pending.take().is_some() {
                        dropped += 1;
                    }
                    unsafe { (decoder.flush)(decoder.ctx) };
                    submitted = 0;
                    last = None;
                    adaptive = Adaptive::default();
                }
                Decode::Continue => {}
            }
            f.params.as_ref().context("HEVC VPS/SPS/PPS")?;
            ensure!(submitted != 0 || f.keyframe, "HEVC IDR");
            // Decode every reference, even if its output is superseded before
            // the next transfer. No compressed packet is dropped to limit FPS.
            let mode = match decoder.decode(&f) {
                Err(_) if gpu && f.keyframe => {
                    if pending.take().is_some() {
                        dropped += 1;
                    }
                    decoder = Decoder::new(false, options)?;
                    decoder.decode(&f)?
                }
                result => result?,
            };
            submitted += 1;
            adaptive.decoded(f.annexb.len(), f.keyframe);
            if mode > 0 && pending.replace(Pending::new(mode, f)).is_some() {
                dropped += 1;
            }
            ensure!(
                last.is_some() || pending.is_some() || submitted < 12,
                "HEVC no output"
            );
            continue;
        }
        let Pending {
            mut mode,
            arrived,
            keyframe,
            retry,
        } = pending.take().context("HEVC pending picture")?;
        // Start the next interval before scaling to include the transfer cost.
        let start = Instant::now();
        let first = last.replace(start).is_none();
        let previous = decoder.bound.as_ref().map(Interface::as_raw);
        let tuning = decoder.trial.is_some();
        let edge = mailbox.render_edge(&mut resolution, start, adaptive);
        let mut picture = match decoder.render(&display, edge, mode == 2, &mailbox, &notify) {
            Err(_) if retry.is_some() => {
                decoder = Decoder::new(false, options)?;
                mode = decoder.decode(&retry.context("HEVC fallback frame")?)?;
                ensure!(mode > 0, "HEVC software fallback");
                decoder.render(&display, edge, false, &mailbox, &notify)?
            }
            result => result?,
        };
        picture.gpu = mode == 2;
        picture.arrived = Some(arrived);
        picture.dropped = dropped;
        let rebound = previous != decoder.bound.as_ref().map(Interface::as_raw);
        if !first && !rebound && !tuning {
            adaptive.converted(start.elapsed());
        }
        if mailbox.publish(picture, first || rebound || keyframe) {
            notify(Event::Picture(mailbox.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn pending_frames_hold_only_hardware_keyframe_retry_data() {
        for (mode, keyframe, retained) in [
            (1, false, false),
            (1, true, false),
            (2, false, false),
            (2, true, true),
        ] {
            let packet = Arc::new(vec![0; 1024]);
            let arrived = std::time::Instant::now();
            let frame = Frame {
                rtp_ts: 0,
                pts_us: 0,
                keyframe,
                annexb: packet.clone(),
                sample: Arc::default(),
                params: None,
                arrived,
                lost: 0,
            };
            let pending = Pending::new(mode, frame);
            assert_eq!(pending.keyframe, keyframe);
            assert_eq!(pending.mode, mode);
            assert_eq!(pending.arrived, arrived);
            assert_eq!(pending.retry.is_some(), retained);
            assert_eq!(Arc::strong_count(&packet), 1 + usize::from(retained));
            drop(pending);
            assert_eq!(Arc::strong_count(&packet), 1);
        }
    }
}
