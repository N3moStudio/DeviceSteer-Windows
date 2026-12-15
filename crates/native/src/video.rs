//! Windows pulls HEVC frames as needed. Only compressed samples cross into WinRT.
//! The surface and the UI are separate. No video frame goes through the UI paint loop.
use crate::{
    engine::{Event, Notify},
    layout::{Box2, placement},
};
use devicesteer_core::{Display, Frame};
use tokio::sync::{broadcast, mpsc};
use windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Media::{Core::*, MediaProperties::VideoEncodingProperties, Playback::*},
    Security::Cryptography::CryptographicBuffer,
    UI::Composition::{Desktop::DesktopWindowTarget, *},
    Win32::{Foundation::HWND, System::WinRT::Composition::ICompositorDesktopInterop},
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
    pub fn play(&self, start: Start, notify: Notify) -> Result<Video> {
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
            target: self.target.clone(),
            sprite,
            surface,
            player,
            source,
            clip,
            coded: (w, h),
        };
        self.target.SetRoot(&video.sprite)?;
        video.player.SetSource(&video.source)?;
        video.player.Play()?;
        Ok(video)
    }
}
pub struct Video {
    target: DesktopWindowTarget,
    sprite: SpriteVisual,
    surface: MediaPlayerSurface,
    player: MediaPlayer,
    source: MediaSource,
    clip: InsetClip,
    coded: (u32, u32),
}
impl Video {
    pub fn place(&self, rect: Box2, display: &Display, scale: f32) -> Result<()> {
        let (x, y, w, h, angle) = placement(rect, display.rotation);
        let (pw, ph) = display.picture_px(self.coded);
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
