use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::Result;
use devicesteer_core::{
    self as ds, ClipboardService, Controller, Frame, FrameStream, MediaPacket, Recorder, Rotation,
};
use tokio::{
    sync::{broadcast, mpsc, oneshot},
    task::JoinHandle,
};

use super::{
    desktop,
    recording::{Input, Inputs, Soundtrack, Space, Storage, first_picture},
    transfer::{State, fingerprint, shareable},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    DropFile(PathBuf),
    Export,
    Send,
    Receive,
    Sync(bool),
    Screenshot,
    CopyScreenshot(PathBuf, u32),
    Record(bool),
}

pub enum Update {
    Exported(PathBuf),
    Sent,
    Received,
    Sync(bool),
    Recording(bool),
    RecordingReady,
    Progress {
        bytes: u64,
        elapsed: Duration,
        sound: bool,
    },
    Saved(PathBuf),
    Screenshot(PathBuf, Option<tiny_skia::Pixmap>),
    Failed(&'static str),
}

type Notify = Arc<dyn Fn(Update) + Send + Sync>;

pub struct Capture {
    notify: Notify,
    clipboard: Option<ClipboardWorker>,
    screenshot: Option<JoinHandle<()>>,
    recording: Option<Recording>,
}

impl Capture {
    pub fn new(notify: impl Fn(Update) + Send + Sync + 'static) -> Self {
        let notify: Notify = Arc::new(notify);
        Self {
            notify,
            clipboard: None,
            screenshot: None,
            recording: None,
        }
    }

    /// A voluntary transport switch cancels the capture task. Defer until the
    /// writer, screenshot and clipboard are idle. The local worker runs on this
    /// same thread, so dequeue and marking a transfer busy cannot interleave.
    pub fn can_switch(&self) -> bool {
        self.recording
            .as_ref()
            .and_then(|r| r.thread.as_ref())
            .is_none_or(|t| t.is_finished())
            && self.screenshot.as_ref().is_none_or(|t| t.is_finished())
            && self.clipboard.as_ref().is_none_or(ClipboardWorker::idle)
    }

    /// The engine requests an independent frame only after this subscription
    /// exists, so starting a recording never has to restart the viewer.
    pub fn start_record(
        &mut self,
        stream: &FrameStream,
        rotation: Rotation,
        audio: Option<broadcast::Receiver<MediaPacket>>,
    ) -> bool {
        if self
            .recording
            .as_ref()
            .and_then(|r| r.thread.as_ref())
            .is_some_and(|thread| !thread.is_finished())
        {
            return false;
        }
        match Recording::start(stream.subscribe(), rotation, audio, self.notify.clone()) {
            Ok(recording) => {
                self.recording = Some(recording);
                true
            }
            Err(_) => {
                (self.notify)(Update::Recording(false));
                (self.notify)(Update::Failed("capture.recordError"));
                false
            }
        }
    }

    pub fn awaiting_keyframe(&self) -> bool {
        self.recording
            .as_ref()
            .is_some_and(|r| r.waiting.load(Ordering::Acquire))
    }

    pub async fn execute(&mut self, c: &mut Controller, command: Command) {
        match command {
            Command::Record(false) => self.recording = None,
            // The engine owns the live stream and starts recording on that subscription.
            Command::Record(true) => {}
            Command::Screenshot => {
                if self.screenshot.as_ref().is_some_and(|t| !t.is_finished()) {
                    return;
                }
                let mut adapter = c.session.adapter().clone();
                let mut rsd = c.session.rsd().clone();
                let display = c.display().await;
                let notify = self.notify.clone();
                self.screenshot = Some(tokio::task::spawn_local(async move {
                    let saved: Result<Update> = async {
                        // A foldable can stream below panel resolution. Capture the active
                        // panel by its ID and do PNG conversion off the HID thread (#47, #63).
                        let png =
                            ds::screenshot::capture(&mut adapter, &mut rsd, display?.capture_id())
                                .await?;
                        tokio::task::spawn_blocking(move || save_png(png)).await?
                    }
                    .await;
                    notify(match saved {
                        Ok(update) => update,
                        Err(_) => Update::Failed("capture.screenshotError"),
                    });
                }));
            }
            Command::Sync(false) => {
                // Abort in-flight reads too. A delayed phone reply must not change the PC
                // clipboard after the user turned sharing off or locked the viewer.
                self.clipboard = None;
                (self.notify)(Update::Sync(false));
            }
            other => {
                let worker = self.clipboard.get_or_insert_with(|| {
                    ClipboardWorker::new(c.session.clipboard_service(), self.notify.clone())
                });
                if worker.queue.try_send(other).is_err() {
                    (self.notify)(Update::Failed("capture.clipboardError"));
                }
            }
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(task) = self.screenshot.take() {
            task.abort();
        }
    }
}

fn save_png(png: Vec<u8>) -> Result<Update> {
    let image = ds::screenshot::finish(png, false)?;
    let path = desktop::next_path(false)?;
    let mut file = std::fs::File::create_new(&path)?;
    if let Err(e) = file.write_all(&image.png) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(e.into());
    }
    drop(file);
    // The PNG is already saved. A failed preview must never fail the capture.
    Ok(Update::Screenshot(path, thumbnail(&image.png).ok()))
}

// Sample rows on the existing blocking capture thread. No second panel-sized
// pixel buffer survives conversion. The window receives at most 320² RGBA.
fn thumbnail(bytes: &[u8]) -> Result<tiny_skia::Pixmap> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let (w, h) = reader.info().size();
    anyhow::ensure!(!reader.info().interlaced && w.max(h) <= 16384 && w.min(h) > 0);
    let long = w.max(h);
    let edge = |d: u32| ((d * long.min(320) + long / 2) / long).max(1);
    let (tw, th) = (edge(w), edge(h));
    let mut thumb =
        tiny_skia::Pixmap::new(tw, th).ok_or_else(|| anyhow::anyhow!("invalid size"))?;
    let (color, depth) = reader.output_color_type();
    anyhow::ensure!(color != png::ColorType::Indexed && depth == png::BitDepth::Eight);
    let channels = color.samples();
    let mut y = 0;
    let mut target = (h / 2) / th;
    for row in 0..h {
        let Some(data) = reader.next_row()? else {
            break;
        };
        if row != target {
            continue;
        }
        let pixels = data.data();
        anyhow::ensure!(pixels.len() == w as usize * channels);
        for x in 0..tw {
            let sx = (x * w + w / 2) / tw;
            let rgb = &pixels[sx as usize * channels..];
            let (r, g, b) = if channels >= 3 {
                (rgb[0], rgb[1], rgb[2])
            } else {
                (rgb[0], rgb[0], rgb[0])
            };
            let alpha = if channels == 2 || channels == 4 {
                rgb[channels - 1]
            } else {
                255
            };
            thumb.pixels_mut()[(y * tw + x) as usize] =
                tiny_skia::ColorU8::from_rgba(r, g, b, alpha).premultiply();
        }
        y += 1;
        if y == th {
            return Ok(thumb);
        }
        target = (y * h + h / 2) / th;
    }
    anyhow::bail!("incomplete preview")
}

struct Recording {
    waiting: Arc<AtomicBool>,
    stop: Option<oneshot::Sender<Instant>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Recording {
    fn start(
        frames: broadcast::Receiver<Frame>,
        rotation: Rotation,
        audio: Option<broadcast::Receiver<MediaPacket>>,
        notify: Notify,
    ) -> Result<Self> {
        let (stop, done) = oneshot::channel();
        let waiting = Arc::new(AtomicBool::new(true));
        let armed = waiting.clone();
        let thread = std::thread::Builder::new()
            .name("mp4".into())
            .spawn(move || {
                notify(Update::Recording(true));
                // Closing the viewer joins this thread even if the controller
                // runtime is no longer driving timers.
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_time()
                    .build()
                    .map_err(anyhow::Error::from)
                    .and_then(|runtime| {
                        runtime.block_on(async {
                            let input = Inputs::new(frames, audio, done);
                            record(input, rotation, &armed, &notify).await
                        })
                    });
                armed.store(false, Ordering::Release);
                notify(Update::Recording(false));
                match result {
                    Ok(Some(update)) => notify(update),
                    Ok(None) => {}
                    Err(_) => notify(Update::Failed("capture.recordError")),
                }
            })?;
        Ok(Self {
            waiting,
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(Instant::now());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

// Per-user quota on the actual Videos folder, which may be redirected to
// another volume. Run on the recording thread, never on the input or UI thread.
fn available(path: &Path) -> Option<u64> {
    use windows::{Win32::Storage::FileSystem::GetDiskFreeSpaceExW, core::HSTRING};
    let folder = HSTRING::from(path.parent()?.as_os_str());
    let mut bytes = 0;
    unsafe { GetDiskFreeSpaceExW(&folder, Some(&mut bytes), None, None) }.ok()?;
    Some(bytes)
}

async fn record(
    mut input: Inputs,
    rotation: Rotation,
    waiting: &AtomicBool,
    notify: &Notify,
) -> Result<Option<Update>> {
    use crate::audio::encoder::Encoder;
    use crate::picture::{Continuity, Decode};

    let first = first_picture(&mut input.frames, &mut input.stop, Duration::from_secs(6)).await;
    waiting.store(false, Ordering::Release);
    let first = match first {
        Ok(Some(f)) => f,
        Ok(None) => return Ok(None),
        Err(_) => return Ok(Some(Update::Failed("capture.recordTimeout"))),
    };
    // Avoid even a temporary file if the user cancels before a usable picture.
    let path = desktop::next_path(true)?;
    let start = first.arrived;
    let mut storage = Storage::default();
    match storage.check(available(&path), 0, 0, Duration::ZERO) {
        Space::Stop => return Ok(Some(Update::Failed("capture.diskFull"))),
        Space::Warn => notify(Update::Failed("capture.diskLow")),
        Space::Enough => {}
    }
    let mut writer = Recorder::create(&path)?;
    writer.set_rotation(rotation);
    writer.push(&first)?;
    input.started();
    notify(Update::RecordingReady);
    let mut last = first.arrived;
    // Packet loss before a manual recording began must not reject its first IDR.
    let baseline = first.lost;
    let mut continuity = Continuity::default();
    let mut audio = None;
    if input.audio.is_some() {
        match Encoder::new() {
            Ok(codec) => audio = Some(Soundtrack::new(codec, first.arrived)),
            Err(_) => {
                input.audio = None;
                notify(Update::Failed("capture.recordNoAudio"));
            }
        }
    }
    drop(first);

    let mut lagged = false;
    let mut low_storage = false;
    let stop = loop {
        let next = input.next().await;
        if matches!(next, Input::Progress(..)) || storage.burst(writer.bytes()) {
            match storage.check(
                available(&path),
                writer.bytes(),
                writer.frames(),
                start.elapsed(),
            ) {
                Space::Stop => {
                    low_storage = true;
                    break Instant::now();
                }
                Space::Warn => notify(Update::Failed("capture.diskLow")),
                Space::Enough => {}
            }
        }
        let sound = match next {
            Input::Picture(frame) => {
                // Freeze at the last intact image until an independent frame
                // resumes the stream. Its RTP time preserves the entire gap.
                if continuity.check(frame.lost.saturating_sub(baseline), frame.keyframe)
                    == Decode::Skip
                {
                    continue;
                }
                writer.push(&frame)?;
                last = frame.arrived;
                continue;
            }
            Input::Sound(sound) => sound,
            Input::Progress(at, padding) => {
                notify(Update::Progress {
                    bytes: writer.bytes(),
                    elapsed: at.saturating_duration_since(start),
                    sound: audio.as_ref().is_some_and(|track| track.audible(at)),
                });
                padding
            }
            Input::End(at) => break at,
            Input::VideoLag => {
                lagged = true;
                break Instant::now();
            }
        };
        if let Some(track) = &mut audio
            && !track.process(sound, |bytes, ticks| writer.push_audio(bytes, ticks))?
        {
            input.audio = None;
            audio = None;
            notify(Update::Failed("capture.recordNoAudio"));
        }
    };
    if let Some(track) = audio
        && !track.finish(stop, |bytes, ticks| writer.push_audio(bytes, ticks))?
    {
        notify(Update::Failed("capture.recordNoAudio"));
    }
    let saved = writer.finish(stop.saturating_duration_since(last))?;
    anyhow::ensure!(!lagged, "recording fell behind");
    if low_storage {
        notify(Update::Saved(saved.path));
        return Ok(Some(Update::Failed("capture.diskSaved")));
    }
    Ok(Some(Update::Saved(saved.path)))
}

// One serialized queue for manual copies and background checks. Nothing is read until a
// command arrives. No clipboard contents or device errors are passed through to the UI.
struct ClipboardWorker {
    queue: mpsc::Sender<Command>,
    busy: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

impl Drop for ClipboardWorker {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl ClipboardWorker {
    fn idle(&self) -> bool {
        self.task.is_finished()
            || (self.queue.capacity() == self.queue.max_capacity()
                && !self.busy.load(Ordering::Acquire))
    }

    fn new(mut phone: ClipboardService, notify: Notify) -> Self {
        let (queue, mut commands) = mpsc::channel(4);
        let busy = Arc::new(AtomicBool::new(false));
        let active = busy.clone();
        let task = tokio::task::spawn_local(async move {
            let mut state = State::default();
            let mut syncing = false;
            loop {
                active.store(syncing, Ordering::Release);
                tokio::select! {
                    command = commands.recv() => {
                        let Some(command) = command else { return };
                        active.store(true, Ordering::Release);
                        let operation = match command {
                            Command::Sync(true) => {
                                state = State::at(desktop::sequence());
                                syncing = poll_phone(&mut phone, &mut state).await.is_ok();
                                notify(Update::Sync(syncing));
                                if !syncing {
                                    notify(Update::Failed("capture.syncError"));
                                }
                                continue;
                            }
                            Command::DropFile(path) => async {
                                let value = tokio::task::spawn_blocking(move || super::files::read_drop(&path)).await??;
                                phone.write(&value).await?;
                                if syncing {
                                    state.sent(state.pc, fingerprint(&value));
                                }
                                Ok::<_,anyhow::Error>(Update::Sent)
                            }.await,
                            Command::CopyScreenshot(path, before) => async {
                                // Do not upload a screenshot to the iPhone as a side
                                // effect, even while clipboard sync is active.
                                let prepared = tokio::task::spawn_blocking(move || {
                                    desktop::prepare(super::files::read_drop(&path)?)
                                }).await??;
                                let Some(sequence) = desktop::write(prepared, before)? else {
                                    anyhow::bail!("newer copy");
                                };
                                state.pc = sequence;
                                Ok::<_,anyhow::Error>(Update::Received)
                            }.await,
                            Command::Export => async {
                                let (_, value) = phone.read().await?;
                                let path = tokio::task::spawn_blocking(move || desktop::export(value)).await??;
                                Ok::<_,anyhow::Error>(Update::Exported(path))
                            }.await,
                            Command::Send => send(&mut phone, &mut state, true).await.map(|_| Update::Sent),
                            Command::Receive => receive(&mut phone, &mut state, true).await.map(|_| Update::Received),
                            _ => continue,
                        };
                        notify(operation.unwrap_or(Update::Failed("capture.clipboardError")));
                    }
                    _ = tokio::time::sleep(Duration::from_millis(1500)), if syncing => {
                        let result = if desktop::sequence() != state.pc {
                            send(&mut phone, &mut state, false).await
                        } else {
                            poll_phone(&mut phone, &mut state).await
                        };
                        if result.is_err() {
                            syncing = false;
                            notify(Update::Sync(false));
                            notify(Update::Failed("capture.syncError"));
                        }
                    }
                }
            }
        });
        Self { queue, task, busy }
    }
}

async fn send(phone: &mut ClipboardService, state: &mut State, manual: bool) -> Result<()> {
    let (sequence, value) = tokio::task::spawn_blocking(desktop::read).await??;
    if !shareable(&value) || desktop::sequence() != sequence {
        state.pc = sequence;
        anyhow::ensure!(!manual, "clipboard unavailable");
        return Ok(());
    }
    phone.write(&value).await?;
    state.sent(sequence, fingerprint(&value));
    Ok(())
}

async fn poll_phone(phone: &mut ClipboardService, state: &mut State) -> Result<()> {
    if let Some(count) = phone.change_count().await?
        && state.unchanged(count)
    {
        return Ok(());
    }
    receive(phone, state, false).await
}

async fn receive(phone: &mut ClipboardService, state: &mut State, manual: bool) -> Result<()> {
    let before = if manual {
        desktop::sequence()
    } else {
        state.pc
    };
    let (count, value) = phone.read().await?;
    if !state.received(count, fingerprint(&value)) && !manual {
        return Ok(());
    }
    if !shareable(&value) {
        anyhow::ensure!(!manual, "clipboard unavailable");
        return Ok(());
    }
    let prepared = tokio::task::spawn_blocking(move || desktop::prepare(value)).await??;
    // Check the sequence again under OpenClipboard. Prefer a newer PC copy over
    // overwriting it with a slower download. Commit only in this still-live task.
    match desktop::write(prepared, before)? {
        Some(sequence) => state.pc = sequence,
        None if manual => anyhow::bail!("clipboard changed during copy"),
        None => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cable_handoff_waits_for_clipboard_commands_and_screenshots() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut c = Capture::new(|_| {});
            assert!(c.can_switch());
            let (queue, mut rx) = mpsc::channel(4);
            let busy = Arc::new(AtomicBool::new(false));
            c.clipboard = Some(ClipboardWorker {
                queue: queue.clone(),
                busy: busy.clone(),
                task: tokio::spawn(std::future::pending()),
            });
            assert!(c.can_switch());
            queue.try_send(Command::Export).unwrap();
            assert!(!c.can_switch());
            let _ = rx.try_recv().unwrap();
            busy.store(true, Ordering::Release);
            assert!(!c.can_switch());
            busy.store(false, Ordering::Release);
            assert!(c.can_switch());
            c.screenshot = Some(tokio::spawn(std::future::pending()));
            assert!(!c.can_switch());
        });
    }

    #[test]
    fn preview_scales_both_orientations_and_reads_the_actual_png() {
        for (w, h, tw, th) in [
            (1320, 2868, 147, 320),
            (2868, 1320, 320, 147),
            (1, 512, 1, 320),
            (8, 8, 8, 8),
        ] {
            let mut bytes = Vec::new();
            let mut encoder = png::Encoder::new(&mut bytes, w, h);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_compression(png::Compression::Fast);
            let mut writer = encoder.write_header().unwrap();
            let mut data = vec![0; (w * h * 3) as usize];
            data[..(w * h * 3 / 2) as usize].fill(180);
            writer.write_image_data(&data).unwrap();
            writer.finish().unwrap();
            let thumb = thumbnail(&bytes).unwrap();
            assert_eq!((thumb.width(), thumb.height()), (tw, th));
            assert_eq!(thumb.pixels().first().unwrap().red(), 180);
            assert_eq!(thumb.pixels().last().unwrap().red(), 0);
            assert!(thumbnail(&bytes[..bytes.len() / 2]).is_err());
        }
        assert!(thumbnail(b"broken").is_err());
    }
}
