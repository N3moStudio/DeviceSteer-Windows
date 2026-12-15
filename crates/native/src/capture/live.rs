use std::{
    io::Write,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Result;
use devicesteer_core::{
    self as ds, ClipboardService, Controller, Frame, FrameStream, Recorder, Rotation,
};
use tokio::{
    sync::{broadcast, mpsc, oneshot},
    task::JoinHandle,
};

use super::{
    desktop,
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
    Record(bool),
}

pub enum Update {
    Exported(PathBuf),
    Sent,
    Received,
    Sync(bool),
    Recording(bool),
    Saved(PathBuf),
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

    /// Called before yielding to the fresh stream's producer. The same subscription point
    /// serves a manual restart and opt-in recording on connect (PITFALLS #11, #13, #28).
    pub fn auto_record(&mut self, stream: &FrameStream, rotation: Rotation) {
        match Recording::start(stream.subscribe(), rotation, self.notify.clone()) {
            Ok(recording) => self.recording = Some(recording),
            Err(_) => {
                (self.notify)(Update::Recording(false));
                (self.notify)(Update::Failed("capture.recordError"));
            }
        }
    }

    pub async fn execute(&mut self, c: &mut Controller, command: Command) {
        match command {
            Command::Record(false) => self.recording = None,
            // The engine handles Record(true) by obtaining a fresh stream first.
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
                    let saved: Result<PathBuf> = async {
                        // A foldable can stream below panel resolution. Capture the active
                        // panel by its ID and do PNG conversion off the HID thread (#47, #63).
                        let png =
                            ds::screenshot::capture(&mut adapter, &mut rsd, display?.capture_id())
                                .await?;
                        tokio::task::spawn_blocking(move || save_png(png)).await?
                    }
                    .await;
                    notify(match saved {
                        Ok(path) => Update::Saved(path),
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

fn save_png(png: Vec<u8>) -> Result<PathBuf> {
    let image = ds::screenshot::finish(png, false)?;
    let path = desktop::next_path(false)?;
    let mut file = std::fs::File::create_new(&path)?;
    if let Err(e) = file.write_all(&image.png) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(e.into());
    }
    Ok(path)
}

struct Recording {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Recording {
    fn start(
        mut frames: broadcast::Receiver<Frame>,
        rotation: Rotation,
        notify: Notify,
    ) -> Result<Self> {
        let runtime = tokio::runtime::Handle::current();
        let (stop, done) = oneshot::channel();
        let thread = std::thread::Builder::new()
            .name("mp4".into())
            .spawn(move || {
                let result = runtime.block_on(record(&mut frames, done, rotation, &notify));
                notify(Update::Recording(false));
                notify(match result {
                    Ok(path) => Update::Saved(path),
                    Err(_) => Update::Failed("capture.recordError"),
                });
            })?;
        Ok(Self {
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        // A runtime shutdown cancels ordinary tasks. This independent writer waits only on
        // channels and finishes the moov box even when the outer watch future was cancelled.
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn record(
    frames: &mut broadcast::Receiver<Frame>,
    mut stop: oneshot::Receiver<()>,
    rotation: Rotation,
    notify: &Notify,
) -> Result<PathBuf> {
    let mut writer = Recorder::create(&desktop::next_path(true)?)?;
    writer.set_rotation(rotation);
    let mut continuity = crate::picture::Continuity::default();
    notify(Update::Recording(true));
    let mut last = Instant::now();
    loop {
        tokio::select! {
            biased;
            // Consume queued pictures up to stop. The same thread that signals stop
            // joins this worker, so the current-thread producer cannot add more.
            next = frames.recv() => match next {
                Ok(frame) => {
                    // Freeze at the last good image if a packet is lost. The next
                    // independent picture advances MP4 time by the full gap.
                    if continuity.check(frame.lost, frame.keyframe)==crate::picture::Decode::Skip{ continue; }
                    writer.push(&frame)?;
                    last = frame.arrived;
                }
                Err(broadcast::error::RecvError::Closed) => break,
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    // Remaining delta frames cannot be decoded without the lost pictures.
                    let _ = writer.finish(last.elapsed());
                    anyhow::bail!("recording fell behind");
                }
            },
            _ = &mut stop => break,
        }
    }
    Ok(writer.finish(last.elapsed())?.path)
}

// One serialized queue for manual copies and background checks. Nothing is read until a
// command arrives. No clipboard contents or device errors are passed through to the UI.
struct ClipboardWorker {
    queue: mpsc::Sender<Command>,
    task: JoinHandle<()>,
}

impl Drop for ClipboardWorker {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl ClipboardWorker {
    fn new(mut phone: ClipboardService, notify: Notify) -> Self {
        let (queue, mut commands) = mpsc::channel(4);
        let task = tokio::task::spawn_local(async move {
            let mut state = State::default();
            let mut syncing = false;
            loop {
                tokio::select! {
                    command = commands.recv() => {
                        let Some(command) = command else { return };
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
        Self { queue, task }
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
