//! Windows pulls HEVC frames as needed. Only compressed samples cross into WinRT.
//! The surface and the UI are separate. No video frame goes through the UI paint loop.
use crate::{
    engine::{Event, Notify},
    layout::{Box2, placement},
};
use devicesteer_core::{Display, Frame, Rotation};
use std::cell::Cell;
use tokio::sync::{broadcast, mpsc};
use windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Media::{Core::*, MediaProperties::VideoEncodingProperties, Playback::*},
    Security::Cryptography::CryptographicBuffer,
    UI::Composition::{Desktop::DesktopWindowTarget, *},
    Win32::{
        Foundation::HWND,
        Graphics::Dxgi::IDXGISwapChain1,
        System::WinRT::Composition::{ICompositorDesktopInterop, ICompositorInterop},
    },
    core::{Interface, Result},
};
use windows_numerics::{Vector2, Vector3};

pub struct Pull(
    MediaStreamSourceSampleRequest,
    MediaStreamSourceSampleRequestDeferral,
);
impl Drop for Pull {
    fn drop(&mut self) {
        let _ = self.1.Complete();
    }
}

pub struct Start {
    coded: (u32, u32),
    requests: mpsc::Sender<Pull>,
}

pub async fn pump(mut frames: broadcast::Receiver<Frame>, notify: Notify) -> anyhow::Result<()> {
    let (tx, mut rx) = mpsc::channel::<Pull>(8);
    let first = tokio::time::timeout(std::time::Duration::from_secs(6), frames.recv()).await??;
    let p = first
        .params
        .as_ref()
        .filter(|_| first.keyframe)
        .ok_or_else(|| anyhow::anyhow!("No HEVC keyframe"))?;
    let coded = (p.width, p.height);
    notify(Event::Start(Start {
        coded,
        requests: tx,
    }));
    let mut next = Some(first);
    let mut last = -1;
    loop {
        let Some(req) = tokio::time::timeout(std::time::Duration::from_secs(12), rx.recv()).await?
        else {
            return Ok(());
        };
        let f = match next.take() {
            Some(f) => f,
            None => frames.recv().await?,
        };
        let ts = (f.pts_us as i64 * 10).max(last + 1);
        let sample = MediaStreamSample::CreateFromBuffer(
            &CryptographicBuffer::CreateFromByteArray(f.annexb.as_slice())?,
            TimeSpan { Duration: ts },
        )?;
        sample.SetKeyFrame(f.keyframe)?;
        if last < 0 {
            sample.SetDiscontinuous(true)?;
        }
        last = ts;
        req.0.SetSample(&sample)?;
    }
}

// Only the window thread binds and positions visuals. The decoder owns
// Present and retains the same swap chain across frames and rotations.
pub struct Attach {
    pub chain: IDXGISwapChain1,
    pub result: std::sync::mpsc::Sender<bool>,
}

// The compositor retains its geometry. Avoid repeat WinRT calls for
// hover/status repaints. Each new surface starts with an empty cache.
#[derive(Clone, Copy, PartialEq)]
struct Bounds {
    rect: Box2,
    rotation: Rotation,
    scale: f32,
    floating: bool,
    crop: Option<(f64, f64)>,
}

pub struct Direct {
    applied: Cell<Option<Bounds>>,
    target: DesktopWindowTarget,
    sprite: SpriteVisual,
    corners: CompositionRoundedRectangleGeometry,
}
impl Direct {
    pub fn visible(&self, on: bool) -> Result<()> {
        self.sprite.SetIsVisible(on)
    }
    pub fn place(&self, rect: Box2, display: &Display, scale: f32, floating: bool) -> Result<()> {
        let key = Bounds {
            rect,
            rotation: display.rotation,
            scale,
            floating,
            crop: None,
        };
        if self.applied.get() == Some(key) {
            return Ok(());
        }
        self.applied.set(None);
        let (x, y, w, h, angle) = placement(rect, display.rotation);
        let size = Vector2 {
            X: w * scale,
            Y: h * scale,
        };
        let r = if floating {
            0.
        } else {
            size.X.min(size.Y) * 0.077
        };
        self.corners.SetSize(size)?;
        self.corners.SetCornerRadius(Vector2 { X: r, Y: r })?;
        self.sprite.SetSize(size)?;
        self.sprite.SetRotationAngleInDegrees(angle)?;
        self.sprite.SetOffset(Vector3 {
            X: x * scale,
            Y: y * scale,
            Z: 0.,
        })?;
        self.applied.set(Some(key));
        Ok(())
    }
}
impl Drop for Direct {
    fn drop(&mut self) {
        let _ = self.target.SetRoot(None);
    }
}

pub struct Layer {
    target: DesktopWindowTarget,
    compositor: Compositor,
}
impl Layer {
    pub fn new(hwnd: HWND) -> Result<Self> {
        let compositor = Compositor::new()?;
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        // The target is owned by the HWND's dispatcher thread.
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, true) }?;
        Ok(Self { target, compositor })
    }
    pub fn attach(&self, chain: &IDXGISwapChain1, visible: bool) -> Result<Direct> {
        let interop: ICompositorInterop = self.compositor.cast()?;
        // The decoder transferred an owned, free-threaded DXGI reference.
        let surface = unsafe { interop.CreateCompositionSurfaceForSwapChain(chain)? };
        let brush = self.compositor.CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::Fill)?;
        let sprite = self.compositor.CreateSpriteVisual()?;
        sprite.SetBrush(&brush)?;
        let corners = self.compositor.CreateRoundedRectangleGeometry()?;
        sprite.SetClip(&self.compositor.CreateGeometricClipWithGeometry(&corners)?)?;
        sprite.SetIsVisible(visible)?;
        self.target.SetRoot(&sprite)?;
        Ok(Direct {
            applied: Cell::default(),
            target: self.target.clone(),
            sprite,
            corners,
        })
    }
    pub fn play(&self, start: Start, notify: Notify, visible: bool) -> Result<Video> {
        let (w, h) = start.coded;
        let props = VideoEncodingProperties::CreateHevc()?;
        props.SetWidth(w)?;
        props.SetHeight(h)?;
        props.FrameRate()?.SetNumerator(60)?;
        props.FrameRate()?.SetDenominator(1)?;
        let desc = VideoStreamDescriptor::Create(&props)?;
        let stream = MediaStreamSource::CreateFromDescriptor(&desc)?;
        stream.SetBufferTime(TimeSpan { Duration: 0 })?;
        stream.SetCanSeek(false)?;
        stream.SetIsLive(true)?;
        let tx = start.requests;
        stream.SampleRequested(&TypedEventHandler::<
            MediaStreamSource,
            MediaStreamSourceSampleRequestedEventArgs,
        >::new(move |_, args| {
            let req = args.ok()?.Request()?;
            let wait = req.GetDeferral()?;
            let _ = tx.try_send(Pull(req, wait));
            Ok(())
        }))?;
        let player = MediaPlayer::new()?;
        player.CommandManager()?.SetIsEnabled(false)?;
        player.SetAutoPlay(false)?;
        player.SetRealTimePlayback(true)?;
        let opened = notify.clone();
        player.MediaOpened(&TypedEventHandler::new(move |_, _| {
            opened(Event::Playing);
            Ok(())
        }))?;
        player.MediaFailed(
            &TypedEventHandler::<MediaPlayer, MediaPlayerFailedEventArgs>::new(move |_, args| {
                let Ok(args) = args.ok() else {
                    notify(Event::Error(format!("Windows HEVC MediaFailed ({w}×{h})")));
                    return Ok(());
                };
                let why = args.ErrorMessage().unwrap_or_default().to_string();
                let kind = args.Error().map(|v| v.0).unwrap_or(-1);
                let hr = args.ExtendedErrorCode().unwrap_or_else(|e| e.code());
                notify(Event::Error(format!(
                    "Windows HEVC 0x{:08X} (type {kind}, {w}×{h}) {why}",
                    hr.0 as u32
                )));
                Ok(())
            }),
        )?;
        // Bound the composition output, independent of the full-resolution decoder input.
        let scale = (1080.0 / (w.max(h) as f32)).min(1.0);
        let surface = player.GetSurface(&self.compositor)?;
        // Older media stacks choose their own output size.
        let _ = player.SetSurfaceSize(windows::Foundation::Size {
            Width: (w as f32 * scale).round(),
            Height: (h as f32 * scale).round(),
        });
        let brush = self
            .compositor
            .CreateSurfaceBrushWithSurface(&surface.CompositionSurface()?)?;
        brush.SetStretch(CompositionStretch::Fill)?;
        let sprite = self.compositor.CreateSpriteVisual()?;
        sprite.SetBrush(&brush)?;
        let clip = self.compositor.CreateInsetClip()?;
        sprite.SetClip(&clip)?;
        let source = MediaSource::CreateFromMediaStreamSource(&stream)?;
        let video = Video {
            applied: Cell::default(),
            target: self.target.clone(),
            sprite,
            surface,
            player,
            source,
            clip,
            coded: (w, h),
        };
        video.sprite.SetIsVisible(visible)?;
        self.target.SetRoot(&video.sprite)?;
        video.player.SetSource(&video.source)?;
        video.player.Play()?;
        Ok(video)
    }
}
pub struct Video {
    applied: Cell<Option<Bounds>>,
    target: DesktopWindowTarget,
    sprite: SpriteVisual,
    surface: MediaPlayerSurface,
    player: MediaPlayer,
    source: MediaSource,
    clip: InsetClip,
    coded: (u32, u32),
}
impl Video {
    pub fn visible(&self, on: bool) -> Result<()> {
        self.sprite.SetIsVisible(on)
    }
    pub fn place(&self, rect: Box2, display: &Display, scale: f32) -> Result<()> {
        let (pw, ph) = display.picture_px(self.coded);
        let key = Bounds {
            rect,
            rotation: display.rotation,
            scale,
            floating: false,
            crop: Some((pw, ph)),
        };
        if self.applied.get() == Some(key) {
            return Ok(());
        }
        self.applied.set(None);
        let (x, y, w, h, angle) = placement(rect, display.rotation);
        let width = w * scale * self.coded.0 as f32 / pw as f32;
        let height = h * scale * self.coded.1 as f32 / ph as f32;
        self.sprite.SetSize(Vector2 {
            X: width,
            Y: height,
        })?;
        self.clip.SetRightInset((width - w * scale).max(0.))?;
        self.clip.SetBottomInset((height - h * scale).max(0.))?;
        self.sprite.SetRotationAngleInDegrees(angle)?;
        self.sprite.SetOffset(Vector3 {
            X: x * scale,
            Y: y * scale,
            Z: 0.,
        })?;
        self.applied.set(Some(key));
        Ok(())
    }
}
impl Drop for Video {
    fn drop(&mut self) {
        let _ = self.target.SetRoot(None);
        let _ = self.player.Close();
        let _ = self.surface.Close();
        let _ = self.source.Close();
    }
}
