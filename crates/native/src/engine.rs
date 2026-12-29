//! A single local executor per active job. No background service or polling at idle.
use crate::controls::{DragBatch, Focus, Point, Scroll, Step, WheelBatch, ZoomBatch};
use crate::{
    audio,
    capture::{self, Command},
    codec,
    picture::{Continuity, Decode, Mailbox},
    preferences::Preferences,
    ui::Playback,
    video,
};
use anyhow::{Context, Result, bail};
use devicesteer_core::{
    self as ds, Button, Controller, Display, DisplayPoller, FrameStream, MediaMode, Session,
    SetupStep, TouchPhase, setup,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, oneshot},
    time::timeout,
};
mod entry;
mod navigation;
use crate::passcode::{Permit, Stage};
use navigation::{Panel, Panels};

pub type Notify = Arc<dyn Fn(Event) + Send + Sync>;
pub enum Event {
    Located(std::net::Ipv4Addr, Box<ds::DeviceInfo>),
    Found(ds::DeviceList, Option<String>),
    Cached(Box<ds::DeviceList>, Option<String>),
    PairDeadline(Instant),
    DiscoveryStatus(&'static str),
    ReplyTime(u16),
    WaitingWifi,
    Nearby(String, Option<Box<ds::WifiAnswer>>),
    Offline(String, ds::ConnectionDiagnostic),
    Restart,
    Paused(bool),
    Transport(ds::Transport),
    Quality(ds::StreamQuality),
    Capture(capture::Update),
    Battery(Option<ds::PhoneBattery>),
    Dim(bool),
    Audio(Option<Arc<audio::Meter>>),
    Lock(Option<bool>, usize),
    Passcode(Permit, Stage),
    Failed(&'static str),
    Progress(String, Option<String>),
    Display(Display, usize),
    Start(video::Start),
    Playing,
    Attach(video::Attach),
    Picture(Mailbox),
    ConnectionFailed(ds::ConnectionDiagnostic),
    Error(String),
    Done,
}
pub enum Input {
    Presented(Instant),
    Resume,
    CheckCable,
    Button(Button),
    Touch(TouchPhase, Option<(f64, f64)>),
    Drag(DragBatch),
    Wheel(WheelBatch),
    LongPress(Point),
    RightUp(Option<Point>),
    Pinch(Point, f64),
    Zoom(ZoomBatch),
    Dim(bool),
    Audio(bool),
    StartRecording { audio: bool },
    RestartAndRecord { audio: bool },
    Capture(Command),
    ControlCenter,
    Notifications,
    Spotlight,
    Siri,
    Back,
    Switcher,
    Detach,
    Key(u8, bool, Focus),
    BeginPasscode(Permit, u8),
    PasscodeKey(Permit),
    Release,
}
pub enum Job {
    List,
    Pair(oneshot::Receiver<()>),
    Setup(String, SetupStep),
    Direct(std::net::Ipv4Addr),
    Watch(
        String,
        Preferences,
        Option<std::net::Ipv4Addr>,
        Option<Box<ds::WifiAnswer>>,
    ),
}
/// A cancellable DNS-SD watch while the saved phone card is visible.
/// Retry at widening intervals so Windows can re-resolve a sleeping device.
/// The next user action drops the sender. No session or HID input is started.
pub fn listen(udid: String, notify: Notify) -> Option<oneshot::Sender<()>> {
    let (tx, mut cancel) = oneshot::channel();
    std::thread::Builder::new()
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            rt.block_on(async move {
                let mut windows = [5, 10, 15, 30].map(Duration::from_secs);
                loop {
                    tokio::select! {
                        biased;
                        _ = &mut cancel => return,
                        nearby = watch_wifi(windows, |wait| ds::wifi_answer(&udid,wait)) => {
                            match nearby {
                                Ok(answer) => {
                                    // Consume the first matching response once. The session
                                    // rechecks the pairing and identity before any media.
                                    notify(Event::Nearby(udid.clone(), Some(Box::new(answer))));
                                    return;
                                }
                                Err(reason) if requires_action(reason) => return,
                                Err(_) => {}
                            }
                        }
                    }
                    // Keep listening after the first minute without frequent
                    // rescans. Dropping the card immediately cancels the query.
                    windows = [Duration::from_secs(60); 4];
                }
            });
        })
        .ok()?;
    Some(tx)
}

// A transport change cannot repair a rejected pairing, identity mismatch
// or missing setup. Only a new explicit request may retry these conditions.
fn requires_action(reason: ds::ConnectionDiagnostic) -> bool {
    use ds::ConnectionDiagnostic as D;
    matches!(
        reason,
        D::IdentityMismatch
            | D::NoPairing
            | D::PairingWriteFailed
            | D::PairingIncomplete
            | D::PairingRejected
            | D::PairingFailed
            | D::PairingApprovalTimeout
            | D::PairingCodeUnverified
            | D::PairingCodeInterrupted
            | D::PairingCodeExpired
            | D::PairingNoReply
            | D::PairingUnavailable
            | D::PairingUnreadable
            | D::SetupRequired
            | D::UnsupportedOs
    )
}

// On resume the Wi-Fi adapter may still be starting. An immediate DNS-SD
// error should neither end the search nor burn through all attempts at once.
async fn watch_wifi<T, F: Future<Output = Result<Option<T>>>, const N: usize>(
    windows: [Duration; N],
    mut find: impl FnMut(Duration) -> F,
) -> std::result::Result<T, ds::ConnectionDiagnostic> {
    let mut failure = ds::ConnectionDiagnostic::WifiUnanswered;
    for window in windows {
        let end = tokio::time::Instant::now() + window;
        // Give discovery a chance to return a partial (IPv6-only) result
        // at its own deadline, before the outer watchdog cancels the query.
        let budget = window.saturating_sub((window / 10).min(Duration::from_millis(100)));
        failure = match tokio::time::timeout_at(end, find(budget)).await {
            Ok(Ok(Some(answer))) => return Ok(answer),
            Ok(Ok(None)) => ds::ConnectionDiagnostic::WifiUnanswered,
            Ok(Err(e)) => ds::ConnectionDiagnostic::from_error(&e)
                .unwrap_or(ds::ConnectionDiagnostic::WifiDiscoveryFailed),
            Err(_) => ds::ConnectionDiagnostic::WifiDiscoveryFailed,
        };
        if requires_action(failure) {
            return Err(failure);
        }
        if tokio::time::Instant::now() < end {
            tokio::time::sleep_until(end).await;
        }
    }
    Err(failure)
}

// A resolver which fails immediately cannot deliver a late answer. Never
// leave a rejoined adapter unobserved for the last two minutes of a wait.
const REJOIN_WINDOWS: [u64; 8] = [5, 10, 15, 30, 30, 30, 30, 30];

/// Only a visible settings page requests optional phone measurements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Probes {
    #[default]
    Off,
    Connection,
    Battery,
}

type ProbeMode = tokio::sync::watch::Receiver<Probes>;

struct ConnectionSamples<T> {
    mode: ProbeMode,
    values: Option<T>,
}
impl<T: Default> ConnectionSamples<T> {
    fn new(mut mode: ProbeMode) -> Self {
        let values = (*mode.borrow_and_update() == Probes::Connection).then(T::default);
        Self { mode, values }
    }
    fn current(&mut self) -> Option<&mut T> {
        // A close and reopen between two frames must start a fresh window too.
        if self.mode.has_changed().unwrap_or(false) {
            self.values = (*self.mode.borrow_and_update() == Probes::Connection).then(T::default);
        }
        self.values.as_mut()
    }
}

pub struct Worker {
    probes: tokio::sync::watch::Sender<Probes>,
    pub input: mpsc::Sender<(usize, usize, Input)>,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Worker {
    #[cfg(test)]
    pub fn inert() -> Self {
        Self::test_channel().0
    }
    #[cfg(test)]
    pub fn test_channel() -> (Self, mpsc::Receiver<(usize, usize, Input)>) {
        let (input, rx) = mpsc::channel(8);
        (
            Self {
                input,
                probes: tokio::sync::watch::channel(Probes::Off).0,
                stop: None,
                thread: None,
            },
            rx,
        )
    }
    pub fn start(job: Job, notify: Notify) -> Self {
        let (tx, rx) = mpsc::channel(128);
        let (probes, mode) = tokio::sync::watch::channel(Probes::Off);
        let (stop, cancel) = oneshot::channel();
        let thread = std::thread::spawn(move || {
            use windows::Win32::System::WinRT::*;
            // Each device thread owns an MTA for the WinRT sample buffers.
            let init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
            let result = (|| -> Result<()> {
                init.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                let local = tokio::task::LocalSet::new();
                let r = local.block_on(&rt, run(job, notify.clone(), rx, cancel, mode));
                drop(local);
                rt.shutdown_timeout(Duration::from_millis(300));
                r
            })();
            if init.is_ok() {
                unsafe { RoUninitialize() };
            }
            if let Err(e) = result {
                match ds::ConnectionDiagnostic::from_error(&e) {
                    Some(reason) => notify(Event::ConnectionFailed(reason)),
                    None => notify(Event::Error(format!("{e:#}"))),
                }
            }
            notify(Event::Done);
        });
        Self {
            input: tx,
            probes,
            stop: Some(stop),
            thread: Some(thread),
        }
    }
    pub fn set_probes(&self, mode: Probes) {
        self.probes
            .send_if_modified(|old| std::mem::replace(old, mode) != mode);
    }
    pub fn stop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[derive(Default)]
struct Retries {
    used: u8,
    viewed: bool,
    private_until: Option<Instant>,
}

impl Retries {
    const OPEN_TIMEOUT: Duration = Duration::from_secs(32);

    fn open_budget(&self) -> Duration {
        self.private_until.map_or(Self::OPEN_TIMEOUT, |until| {
            until.saturating_duration_since(Instant::now())
        })
    }

    /// Only time spent actually viewing can replenish retries. Slow tunnel or media setup
    /// must never turn an unreachable device into a permanent reconnect loop.
    fn after_failure(
        &mut self,
        elapsed: Duration,
        viewed_for: Option<Duration>,
        private_error: Option<&anyhow::Error>,
    ) -> Option<Duration> {
        use ds::ConnectionDiagnostic as D;
        // An IP may now belong to another phone. Stop on identity, pairing
        // or setup errors. Untyped media errors get only the ordinary retries.
        let transient = match private_error.and_then(D::from_error) {
            Some(
                D::AddressFailed
                | D::WifiUnreachable
                | D::WifiReachTimeout
                | D::WifiHandshakeTimeout
                | D::WifiInterrupted
                | D::WifiTunnelFailed
                | D::WifiTunnelTimeout,
            ) => true,
            Some(_) => return None,
            None => false,
        };
        if let Some(viewed_for) = viewed_for {
            self.viewed = true;
            self.private_until = private_error.map(|_| Instant::now() + Self::OPEN_TIMEOUT);
            if viewed_for >= Duration::from_secs(90) {
                self.used = 0;
            }
        } else if elapsed >= Duration::from_secs(30) {
            return None;
        }
        // Give a hotspot or VPN a little longer to rejoin after a live view.
        // All attempts share one deadline and reverify the same host and ID.
        let delay = match self.used {
            0 => Duration::from_millis(900),
            1 if self.viewed => Duration::from_millis(1800),
            2 | 3 if transient && self.private_until.is_some() => {
                Duration::from_secs(if self.used == 2 { 4 } else { 8 })
            }
            _ => return None,
        };
        if delay + Duration::from_secs(1) > self.open_budget() {
            return None;
        }
        self.used += 1;
        Some(delay)
    }
}

// Three valid samples reject isolated scheduling spikes. At most one UI
// update per three existing display polls after the first reading.
#[derive(Default)]
struct ReplyWindow {
    samples: [u16; 3],
    next: usize,
    started: bool,
}
impl ReplyWindow {
    fn push(&mut self, elapsed: Duration) -> Option<u16> {
        let ms = elapsed.as_millis().clamp(1, u16::MAX as u128) as u16;
        self.samples[self.next] = ms;
        self.next = (self.next + 1) % self.samples.len();
        if !self.started {
            self.started = true;
            return Some(ms);
        }
        if self.next != 0 {
            return None;
        }
        let mut values = self.samples;
        values.sort_unstable();
        Some(values[1])
    }
}

#[derive(Default)]
struct PlaybackState {
    epoch: usize,
    presented: Option<Instant>,
    handoff: Option<Instant>,
}

/// Only establish a recovery route after the first displayed frame. An explicit
/// one-time recording restart stays on its current transport. A private address
/// never participates in USB or saved Wi-Fi selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Resume {
    previous: ds::Transport,
    switch: bool,
}

// Some Windows adapters report DNS-SD errors while rejoining a network.
// Give a lost Wi-Fi view the same bounded, cancellable watch as a sleeping
// saved phone. Keep first-time discovery failures visible immediately.
fn watch_after_failure(private: bool, route: Option<Resume>, error: &anyhow::Error) -> bool {
    use ds::ConnectionDiagnostic as D;
    !private
        && match D::from_error(error) {
            Some(D::WifiUnanswered) => true,
            Some(D::WifiDiscoveryFailed) => {
                route.is_some_and(|r| r.switch && r.previous == ds::Transport::Wifi)
            }
            _ => false,
        }
}

// Do not jump between Wi-Fi and USB just because a local presentation path
// needs resetting or the phone has switched to another display.
#[derive(Debug)]
struct SameTransport(&'static str);
impl std::fmt::Display for SameTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

fn resume_route(
    previous: ds::Transport,
    private: bool,
    failover: bool,
    outcome: &Result<End>,
) -> Option<Resume> {
    if private || matches!(outcome, Ok(End::Stop)) {
        return None;
    }
    Some(Resume {
        previous,
        switch: failover
            && (matches!(outcome, Ok(End::PreferUsb))
                || outcome.as_ref().is_err_and(|e| !e.is::<SameTransport>())),
    })
}

// Only during an interrupted active view. The enclosing connection attempt
// or Wi-Fi watch owns the deadline. Cancelling it drops this future and any
// outstanding local USB lookup. Idle phone cards never run this loop.
async fn wait_for_cable(id: &str) {
    let mut delay = Duration::from_secs(1);
    loop {
        tokio::time::sleep(delay).await;
        if timeout(Duration::from_secs(1), ds::on_usb(id))
            .await
            .unwrap_or(false)
        {
            return;
        }
        delay = (delay * 2).min(Duration::from_secs(10));
    }
}

fn cable_grace(previous: ds::Transport, failure: &anyhow::Error) -> bool {
    use ds::ConnectionDiagnostic as D;
    // WifiUnanswered already enters the longer saved-phone wait, which
    // watches for a cable too. Never mask a setup or identity problem.
    previous == ds::Transport::Usb
        && matches!(
            D::from_error(failure),
            Some(
                D::NoDevice
                    | D::UsbUnavailable
                    | D::WifiDiscoveryFailed
                    | D::WifiUnreachable
                    | D::WifiReachTimeout
                    | D::WifiHandshakeTimeout
                    | D::WifiInterrupted
                    | D::WifiTunnelFailed
                    | D::WifiTunnelTimeout
            )
        )
}

async fn resume_viewer(id: &str, route: Resume, answer: Option<ds::WifiAnswer>) -> Result<Session> {
    let opened = Session::resume_viewer(id, route.previous, route.switch, answer).await;
    // With no usable Wi-Fi and a missing cable, two immediate retries may
    // expire before the user can even plug the phone back in. Stay within
    // the existing open deadline, then recheck the same identity on USB.
    if let Err(error) = &opened
        && cable_grace(route.previous, error)
        && timeout(Duration::from_secs(9), wait_for_cable(id))
            .await
            .is_ok()
    {
        return Session::resume_viewer(id, ds::Transport::Usb, false, None).await;
    }
    opened
}

// Recheck the selected identity inside the tunnel before any control,
// capture or media worker starts. Automatic launch requires positive
// identification. Manual sessions continue to tolerate a missing property.
fn verify_viewer_id(expected: &str, target: &str, seen: Option<&str>, launch: bool) -> Result<()> {
    if expected.is_empty() || expected != target || seen.map_or(launch, |s| s != expected) {
        bail!(ds::ConnectionDiagnostic::IdentityMismatch);
    }
    Ok(())
}

async fn run(
    job: Job,
    notify: Notify,
    rx: mpsc::Receiver<(usize, usize, Input)>,
    mut cancel: oneshot::Receiver<()>,
    probes: ProbeMode,
) -> Result<()> {
    if let Job::Watch(id, mut options, address, discovered) = job {
        let mut rx = rx;
        let mut state = PlaybackState::default();
        let mut retries = Retries::default();
        let mut waited_for_wifi = false;
        let mut returning = discovered.map(|reply| *reply);
        let mut resume: Option<Resume> = None;
        let mut restart_recording = None;
        loop {
            // Consume once, before opening. An unsuccessful recording restart
            // must never arm an automatic retry after sleep or a route change.
            let record_once = restart_recording.take();
            let started = Instant::now();
            state.presented = None;
            let budget = retries.open_budget();
            let opened = tokio::select! {
                biased;
                _ = &mut cancel => return Ok(()),
                result = timeout(budget, async{
                    // After sleep a zero timeout can still poll the future once.
                    if budget.is_zero() {
                        bail!(ds::ConnectionDiagnostic::ConnectionTimedOut);
                    }
                    let session = match (address, resume, returning.take()) {
                        (Some(ip), _, _) => Session::open_at(&id, ip).await,
                        (None, Some(route), answer) => resume_viewer(&id, route, answer).await,
                        (None, None, Some(answer)) => Session::reconnect(&id, options.wifi, answer).await,
                        // USB first, with the same bounded fallback to trusted Wi-Fi
                        // used for interrupted sessions if the cable is stale.
                        (None, None, None) if options.cable =>
                            Session::resume_viewer(&id, ds::Transport::Wifi, true, None).await,
                        (None, None, None) => Session::open_preferred(&id, options.wifi).await,
                    }?;
                    let seen = session.rsd().properties.get("UniqueDeviceID").and_then(|v| v.as_string());
                    verify_viewer_id(&id, &session.udid, seen, options.launch)?;
                    Ok::<_, anyhow::Error>(session)
                }) =>
                    result.context(ds::ConnectionDiagnostic::ConnectionTimedOut).and_then(|s| s),
            };
            let mut controller = None;
            let outcome = match opened {
                Ok(session) => {
                    notify(Event::Transport(session.transport));
                    let c = controller.insert(Controller::new(session, MediaMode::Video));
                    let gate = Gate::default();
                    let cb = gate.bind(notify.clone());
                    if let Some(audio) = record_once {
                        options.record_audio = audio;
                        options.auto = true;
                    }
                    let result = watch(
                        c,
                        &mut rx,
                        cb,
                        &mut options,
                        &mut state,
                        &mut cancel,
                        probes.clone(),
                    )
                    .await;
                    if record_once.is_some() {
                        options.auto = false;
                    }
                    result
                }
                // A cold launch is one opportunity. Do not turn a stale
                // listing into a delayed viewing session minutes later.
                Err(e) if options.launch && resume.is_none() => {
                    if watch_after_failure(false, None, &e) {
                        notify(Event::Offline(id, ds::ConnectionDiagnostic::WifiUnanswered));
                        return Ok(());
                    }
                    return Err(e);
                }
                Err(e) if watch_after_failure(address.is_some(), resume, &e) => {
                    if !waited_for_wifi {
                        waited_for_wifi = true;
                        notify(Event::WaitingWifi);
                        let windows = REJOIN_WINDOWS.map(Duration::from_secs);
                        let seen = tokio::select! {
                            biased;
                            _ = &mut cancel => return Ok(()),
                            _ = wait_for_cable(&id), if resume.is_some_and(|r| r.switch) => continue,
                            seen = watch_wifi(windows, |wait| ds::wifi_answer(&id,wait)) => seen,
                        };
                        match seen {
                            Ok(answer) => {
                                returning = Some(answer);
                                continue;
                            }
                            Err(reason) if requires_action(reason) => return Err(reason.into()),
                            Err(reason) => {
                                notify(Event::Offline(id, reason));
                                return Ok(());
                            }
                        }
                    }
                    notify(Event::Offline(
                        id,
                        ds::ConnectionDiagnostic::from_error(&e)
                            .unwrap_or(ds::ConnectionDiagnostic::WifiUnanswered),
                    ));
                    return Ok(());
                }
                Err(e) => Err(e),
            };
            if state.presented.is_some()
                && let Some(active) = &controller
            {
                // A later outage of the same active session has its own wait budget.
                waited_for_wifi = false;
                resume = resume_route(
                    active.session.transport,
                    address.is_some(),
                    options.failover,
                    &outcome,
                );
            }
            // If the USB tunnel opened but its video never started, restore
            // the old Wi-Fi route on retry instead of trying USB repeatedly.
            if state.presented.is_none()
                && controller
                    .as_ref()
                    .is_some_and(|c| c.session.transport == ds::Transport::Usb)
                && resume
                    == Some(Resume {
                        previous: ds::Transport::Wifi,
                        switch: true,
                    })
            {
                resume = Some(Resume {
                    previous: ds::Transport::Wifi,
                    switch: false,
                });
            }
            let delay = match &outcome {
                Ok(End::Stop) => None,
                Ok(End::PreferUsb) => {
                    state.handoff = Some(Instant::now());
                    Some(Duration::ZERO)
                }
                Ok(End::RestartAndRecord { audio }) => {
                    retries.private_until = None;
                    restart_recording = Some(*audio);
                    Some(Duration::ZERO)
                }
                Err(e) if ds::ConnectionDiagnostic::from_error(e).is_some_and(requires_action) => {
                    None
                }
                Err(e) => retries.after_failure(
                    started.elapsed(),
                    state.presented.map(|at| at.elapsed()),
                    address.map(|_| e),
                ),
            };
            // Invalidate the old picture and input immediately, before waiting for teardown.
            if delay.is_some() {
                state.epoch += 1;
                notify(Event::Restart);
            }
            if let Some(mut controller) = controller {
                // Keep cleanup outside select: the emergency stop cancels work, never the
                // release of a held key, gesture or brightness adjustment.
                let _ = timeout(Duration::from_secs(3), controller.close()).await;
            }
            let Some(delay) = delay else {
                if outcome.as_ref().is_err_and(|e| {
                    ds::ConnectionDiagnostic::from_error(e)
                        == Some(ds::ConnectionDiagnostic::WifiUnanswered)
                }) {
                    notify(Event::Offline(id, ds::ConnectionDiagnostic::WifiUnanswered));
                    return Ok(());
                }
                return outcome.map(|_| ());
            };
            tokio::select! {
                biased;
                _ = &mut cancel => return Ok(()),
                _ = tokio::time::sleep(delay) => {}
            }
        }
    }
    let cb = notify.clone();
    let progress: setup::ProgressFn = Arc::new(move |p| cb(Event::Progress(p.message, p.code)));
    let wait = Duration::from_secs(600);
    let work = async {
        match job {
            Job::List => {
                let devices = ds::viewer_devices_with_cache(|list| {
                    notify(Event::Cached(Box::new(list), None));
                })
                .await?;
                notify(Event::Found(devices, None));
                Ok(())
            }
            Job::Direct(ip) => {
                let dev = Session::identify_at(ip).await?;
                notify(Event::Located(ip, Box::new(dev)));
                Ok(())
            }
            Job::Pair(retry) => {
                use setup::PairEvent;
                let wait = Duration::from_secs(180);
                let retry = async move {
                    if retry.await.is_err() {
                        return std::future::pending().await;
                    }
                    crate::desktop::wifi_index()
                };
                let fallback = std::sync::atomic::AtomicBool::new(false);
                let id = setup::pair_wifi_with_retry(
                    wait,
                    |event| {
                        let status = match event {
                            PairEvent::Advertising
                                if fallback.load(std::sync::atomic::Ordering::Relaxed) =>
                            {
                                "Windows unavailable · Local retry"
                            }
                            PairEvent::Advertising => "Waiting for iPhone",
                            PairEvent::WindowsDiscovery(wifi) => {
                                return notify(Event::DiscoveryStatus(if wifi {
                                    "Windows discovery · Wi-Fi"
                                } else {
                                    "Windows discovery · Local network"
                                }));
                            }
                            PairEvent::WindowsUnavailable => {
                                fallback.store(true, std::sync::atomic::Ordering::Relaxed);
                                return notify(Event::DiscoveryStatus(
                                    "Windows unavailable · Local retry",
                                ));
                            }
                            PairEvent::NoAnnouncement => "No announcement yet · Check Wi-Fi",
                            PairEvent::Connected => {
                                // The setup timeout starts at accept, before the PIN callback.
                                notify(Event::PairDeadline(Instant::now() + wait));
                                "Connected · Approve pairing on iPhone"
                            }
                            PairEvent::Code(pin) => {
                                return notify(Event::Progress(String::new(), Some(pin)));
                            }
                        };
                        notify(Event::Progress(status.into(), None));
                    },
                    retry,
                )
                .await?;
                let devices = ds::viewer_devices_after_setup_with_cache(&id, |list| {
                    notify(Event::Cached(Box::new(list), Some(id.clone())));
                })
                .await?;
                notify(Event::Found(devices, Some(id)));
                Ok(())
            }
            Job::Setup(id, step) => {
                let u = Some(id.as_str());
                match step {
                    SetupStep::Trust => setup::trust(u, wait, progress).await?,
                    SetupStep::DeveloperMode => {
                        setup::developer_mode(u, Some(wait), progress).await?
                    }
                    SetupStep::DiskImage => setup::disk_image(u, None, progress).await?,
                };
                let devices = ds::viewer_devices_after_setup(&id).await?;
                notify(Event::Found(devices, Some(id)));
                Ok(())
            }
            Job::Watch(..) => unreachable!(),
        }
    };
    tokio::select! {_=&mut cancel=>Ok(()),r=work=>r}
}

// Closing a stream invalidates its callbacks before the UI accepts the next session.
// A blocking decoder may finish one last frame while a new tunnel is opening.
#[derive(Default)]
struct Gate(Arc<std::sync::Mutex<bool>>);
impl Gate {
    fn bind(&self, notify: Notify) -> Notify {
        let gate = self.0.clone();
        Arc::new(move |e| {
            let closed = gate.lock().unwrap();
            if !*closed {
                notify(e);
            }
        })
    }
}
impl Drop for Gate {
    fn drop(&mut self) {
        *self.0.lock().unwrap() = true;
    }
}

struct Abort<T>(tokio::task::JoinHandle<T>);
impl<T> Drop for Abort<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn spotlight(c: &mut Controller) -> Result<()> {
    let attached = c.keyboard_state().0;
    if !attached {
        c.set_keyboard(true).await?;
    }
    let press = async {
        c.key(227, true).await?;
        c.key(44, true).await?;
        tokio::time::sleep(Duration::from_millis(60)).await;
        Ok::<_, anyhow::Error>(())
    }
    .await;
    c.release_keys().await?;
    if !attached {
        c.set_keyboard(false).await?;
    }
    press
}

// Start only after the first picture. A low-priority, independent request
// must never stall the HID / video loop. Dropping Abort cancels sleep or I/O.
fn phone_battery(session: &Session, notify: Notify) -> Abort<()> {
    let probe = ds::BatteryProbe::new(session);
    Abort(tokio::task::spawn_local(async move {
        let Some(mut probe) = probe else { return };
        let mut last = None;
        let mut misses = 0;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        loop {
            let current = probe.ask().await;
            if current != last {
                notify(Event::Battery(current));
                last = current;
            }
            if current.is_some() {
                misses = 0;
            } else {
                misses += 1;
                if misses >= 3 {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_secs(45)).await;
        }
    }))
}

fn start_audio(
    media: &mut ds::MediaSession,
    on: bool,
    notify: &Notify,
) -> Option<Abort<Result<()>>> {
    let meter = (on && media.has_audio()).then(|| Arc::new(audio::Meter::default()));
    let audio = meter
        .as_ref()
        .map(|m| Abort(audio::spawn(media.subscribe(), m.clone())));
    notify(Event::Audio(meter));
    if on && audio.is_none() {
        notify(Event::Failed("p4.noAudio"));
    }
    audio
}

async fn deadline(when: Option<Instant>) {
    match when {
        Some(at) => tokio::time::sleep_until(at.into()).await,
        None => std::future::pending().await,
    }
}

// During a key hold or keyboard attachment the device can send more than the 64 frames
// in the broadcast ring. Observe continuity independently and queue only state changes.
enum VideoChange {
    Lost,
    Clean(Instant),
}

fn observe(
    stream: &FrameStream,
    notify: Notify,
    probes: ProbeMode,
) -> (Abort<()>, mpsc::Receiver<VideoChange>) {
    let mut frames = stream.subscribe();
    let (tx, rx) = mpsc::channel(8);
    let task = tokio::task::spawn_local(async move {
        let mut continuity = Continuity::default();
        let mut waiting = false;
        let mut quality = ConnectionSamples::<ds::QualityMeter>::new(probes);
        while let Ok(frame) = frames.recv().await {
            if let Some(sample) = quality.current().and_then(|m| m.observe(&frame)) {
                notify(Event::Quality(sample));
            }
            let change = match continuity.check(frame.lost, frame.keyframe) {
                Decode::Skip if !waiting => {
                    waiting = true;
                    VideoChange::Lost
                }
                Decode::Resume => {
                    waiting = false;
                    VideoChange::Clean(frame.arrived)
                }
                _ => continue,
            };
            if tx.send(change).await.is_err() {
                break;
            }
        }
    });
    (Abort(task), rx)
}

#[derive(Default)]
struct Recovery {
    deadline: Option<Instant>,
    clean: Option<Instant>,
    displayed: Option<Instant>,
}

impl Recovery {
    fn lost(&mut self) -> bool {
        // Additional damage invalidates the previous keyframe but never extends the timeout.
        self.clean = None;
        if self.deadline.is_some() {
            // The UI may already have acknowledged the *next* clean picture.
            // Keep its timestamp. resume() rejects any older acknowledgement.
            return false;
        }
        self.displayed = None;
        self.deadline = Some(Instant::now() + Duration::from_millis(1100));
        true
    }

    fn resume(&mut self) -> bool {
        // Codec and monitor are independent. Either can report first, and the mailbox
        // can replace a keyframe with a later decoded frame before the UI paints.
        if matches!((self.clean, self.displayed), (Some(clean), Some(shown)) if shown >= clean) {
            *self = Self::default();
            return true;
        }
        false
    }
}

#[derive(Default)]
struct Gesture {
    scroll: Scroll,
    deadline: Option<Instant>,
    right: Option<RightPress>,
}

enum RightPress {
    Held(Point),
    Dragging,
    Released,
}

impl Gesture {
    fn long_press(&mut self, at: Point) {
        self.right = Some(RightPress::Held(at));
        self.deadline = Some(Instant::now() + Duration::from_millis(750));
    }

    fn drag(&mut self, p: Point) -> bool {
        match self.right {
            Some(RightPress::Held(origin)) if (origin.0 - p.0).hypot(origin.1 - p.1) > 4.0 => {
                self.right = Some(RightPress::Dragging);
                self.deadline = None;
                true
            }
            Some(RightPress::Dragging) => true,
            _ => false,
        }
    }

    fn right_up(&mut self) -> bool {
        if self.right.is_none() {
            return false;
        }
        // A quick stationary click lasts 750 ms. A drag ends on release, even if the
        // mouse moved and came up before the long press would have fired.
        if self.deadline.is_some() {
            self.right = Some(RightPress::Released);
            return false;
        }
        self.right = None;
        true
    }

    fn reset(&mut self) -> bool {
        self.deadline = None;
        let right = self.right.take().is_some();
        self.scroll.reset() || right
    }

    // Prioritize a queued key, tap or wheel reversal over a stationary sample.
    // Keep advancing through a sustained stream at a screen edge, too.
    fn defer_sample(&self, now: Instant) -> bool {
        self.scroll.settling() && self.deadline.is_some_and(|due| now < due + Scroll::TICK)
    }

    async fn step(&mut self, c: &mut Controller) -> Result<()> {
        use TouchPhase::{Down, Move, Up};
        self.deadline = None;
        if self.right.is_some() {
            if matches!(self.right, Some(RightPress::Released)) {
                c.touch(Up, None).await?;
                self.right = None;
            }
            return Ok(());
        }
        // Send at most one stationary sample per turn. A resumed scroll
        // reuses the live contact and a tap can interrupt between samples.
        if self.scroll.settling() && c.settle_scroll().await? {
            self.deadline = Some(self.scroll.after_sample(Instant::now()));
            return Ok(());
        }
        let started = Instant::now();
        match self.scroll.step(started) {
            Step::Begin(p, q) => {
                c.touch(Down, Some(p)).await?;
                c.touch(Move, Some(q)).await?;
            }
            Step::Move(p) => {
                c.touch(Move, Some(p)).await?;
            }
            Step::Lift => {
                c.touch(Up, None).await?;
            }
            Step::Idle => {}
        }
        self.deadline = self.scroll.after_step(started, Instant::now());
        Ok(())
    }
}

async fn detach(c: &mut Controller) -> Result<()> {
    c.release_keys().await?;
    if c.keyboard_state().0 {
        c.set_keyboard(false).await?;
    }
    Ok(())
}

async fn suspend(
    c: &mut Controller,
    gesture: &mut Gesture,
    cap: &mut capture::Capture,
) -> Result<()> {
    gesture.reset();
    cap.execute(c, Command::Sync(false)).await;
    if c.touching() {
        c.touch(TouchPhase::Up, None).await?;
    }
    detach(c).await
}

// A still iPhone may send no pictures for a long time. Probe the existing
// media control channel once on wake and ask for a fresh frame. A healthy
// session keeps its recorder. A failed probe follows the normal close and
// verified reconnect path, without starting a new recording or clipboard sync.
async fn check_after_wake(c: &mut Controller, stream: &FrameStream) -> Result<()> {
    let media = c.media_mut().context("Media session ended during sleep")?;
    let active = timeout(Duration::from_secs(3), media.video_active())
        .await
        .context("No response from the iPhone after sleep")??;
    if !active {
        bail!("The iPhone stopped streaming during sleep");
    }
    if let Some(ssrc) = stream.ssrc() {
        // A phone can ignore refresh requests while showing a static image.
        let _ = timeout(Duration::from_millis(300), media.request_keyframe(ssrc)).await;
    }
    Ok(())
}

impl Input {
    // Presentation acknowledges the same video stream across a rotation or
    // lock. Release commands must still unwind contacts from the old view.
    fn current(&self, issued: usize, revision: usize) -> bool {
        issued == revision || self.allowed_during_recovery()
    }

    // Use one policy in the UI and the worker. Stopping an active feature
    // must remain possible when the stream is waiting for a clean frame.
    pub fn allowed_during_recovery(&self) -> bool {
        self.cleanup() || matches!(self, Self::Presented(_))
    }

    fn cleanup(&self) -> bool {
        matches!(
            self,
            Self::Release
                | Self::Detach
                | Self::RightUp(_)
                | Self::Capture(Command::Sync(false) | Command::Record(false))
                | Self::Audio(false)
                | Self::Dim(false)
        )
    }

    fn discard(self) {
        // The batch is shared with the UI. Drain its pending wake-up as well as the command.
        match self {
            Self::BeginPasscode(p, _) | Self::PasscodeKey(p) => p.cancel(),
            Self::Wheel(batch) => {
                batch.take();
            }
            Self::Zoom(batch) => {
                batch.take();
            }
            Self::Drag(batch) => {
                batch.take();
            }
            _ => {}
        }
    }
}

enum End {
    Stop,
    PreferUsb,
    RestartAndRecord { audio: bool },
}

// WM_DEVICECHANGE can arrive before Apple's USB service sees the phone.
// Probe twice at most, only on that signal. Never hold a second live tunnel.
// The task belongs to one stream and dropping it aborts all pending work.
#[derive(Default)]
struct CableProbe(Option<Abort<bool>>);
impl CableProbe {
    fn begin(&mut self, id: &str, last: Option<Instant>) {
        if self.0.is_some() || last.is_some_and(|t| t.elapsed() < Duration::from_secs(6)) {
            return;
        }
        let id = id.to_owned();
        self.0 = Some(Abort(tokio::task::spawn_local(async move {
            for attempt in 0..2 {
                if attempt > 0 {
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                }
                if timeout(Duration::from_secs(4), setup::trusted_usb(&id))
                    .await
                    .unwrap_or(false)
                {
                    return true;
                }
            }
            false
        })));
    }

    async fn ready(&mut self) -> bool {
        let Some(probe) = &mut self.0 else {
            return std::future::pending().await;
        };
        let ready = (&mut probe.0).await.unwrap_or(false);
        self.0.take();
        ready
    }
}

fn soundtrack(
    media: &mut ds::MediaSession,
    enabled: bool,
    notify: &Notify,
) -> Option<tokio::sync::broadcast::Receiver<ds::MediaPacket>> {
    if !enabled {
        return None;
    }
    if !media.has_audio() {
        notify(Event::Failed("capture.recordNoAudio"));
        return None;
    }
    Some(media.subscribe())
}

async fn watch(
    c: &mut Controller,
    rx: &mut mpsc::Receiver<(usize, usize, Input)>,
    notify: Notify,
    options: &mut Preferences,
    state: &mut PlaybackState,
    cancel: &mut oneshot::Receiver<()>,
    mut probes: ProbeMode,
) -> Result<End> {
    let display = tokio::select! {
        biased;
        _ = &mut *cancel => return Ok(End::Stop),
        result = timeout(Duration::from_secs(10), c.display()) => result??,
    };
    let mut revision = 0usize;
    notify(Event::Display(display.clone(), revision));
    let mut poller = DisplayPoller::new(c.session.adapter().clone(), c.session.rsd().clone());
    let mut probe = ds::LockProbe::new(c.session.adapter().clone(), c.session.rsd().clone());
    let cb = notify.clone();
    let mut cap = capture::Capture::new(move |u| cb(Event::Capture(u)));
    let media = {
        let started = std::cell::Cell::new(false);
        let opening = async {
            started.set(true);
            c.ensure_media().await
        };
        tokio::pin!(opening);
        tokio::select! {
            biased;
            _ = &mut *cancel => {
                // A partially started stream lives inside the open future until it returns.
                // Give it a short chance to reach Controller::close for a named stop.
                if started.get() {
                    let _ = timeout(Duration::from_millis(900), opening).await;
                }
                return Ok(End::Stop);
            }
            result = timeout(Duration::from_secs(20), &mut opening) => result??,
        }
    };
    let sid = media.session_token();
    let (stream, frames) = FrameStream::native(media);
    let mut rotation = display.rotation;
    let mut record_retry = None;
    if options.auto {
        let soundtrack = soundtrack(media, options.record_audio, &notify);
        if cap.start_record(&stream, rotation, soundtrack) {
            record_retry = Some(Instant::now() + Duration::from_millis(1500));
        }
        // A reconnect after interruption must not silently start a new recording.
        options.auto = false;
    }
    let (_monitor, mut changes) = observe(&stream, notify.clone(), probes.clone());
    let mut audio = start_audio(media, options.audio, &notify);
    let mut battery = None;
    let mut show_battery = *probes.borrow_and_update() == Probes::Battery;
    let backend = options.backend;
    let render = codec::Options {
        edge: options.edge,
        fps: options.fps,
        processor: options.processor,
        tune_gpu: options.tune_gpu
            && backend == Playback::Auto
            && !options.processor
            && !options.direct,
        direct: options.direct,
        adaptive: options.adaptive && options.fps == 0,
    };
    let mut pump = Abort(if backend == Playback::Windows {
        tokio::task::spawn_local(video::pump(frames, notify.clone()))
    } else {
        let panel = display.clone();
        let receiver = notify.clone();
        tokio::task::spawn_blocking(move || {
            codec::pump(frames, panel, receiver, backend == Playback::Auto, render)
        })
    });
    let (status, mut lock) = mpsc::channel(1);
    let _probe = Abort(tokio::task::spawn_local(async move {
        let mut last = None;
        loop {
            let state = probe.ask().await.locked();
            if state != last {
                if status.send(state).await.is_err() {
                    break;
                }
                last = state;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }));
    let mut locked = false;
    let mut confirmed_lock = false;
    let mut entry = entry::Entry::default();
    // Separate display connection so rotation checks never block pointer events.
    let (tx, mut turns) = mpsc::channel(1);
    let mut size = display.size();
    let mut previous = display;
    let reply_notify = notify.clone();
    let mut replies = ConnectionSamples::<ReplyWindow>::new(probes.clone());
    let _poll = Abort(tokio::task::spawn_local(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(900)).await;
            // Keep checking orientation for correct input mapping. Only time
            // the existing request while Connection is showing the result.
            let d = if let Some(window) = replies.current() {
                let Ok((d, elapsed)) = poller.ask_timed().await else {
                    break;
                };
                if let Some(ms) = window.push(elapsed) {
                    reply_notify(Event::ReplyTime(ms));
                }
                d
            } else {
                let Ok(d) = poller.ask().await else { break };
                d
            };
            if d != previous {
                previous = d.clone();
                if tx.send(d).await.is_err() {
                    break;
                }
            }
        }
    }));
    let mut gesture = Gesture::default();
    let mut panels = Panels::default();
    let mut cable = CableProbe::default();
    let mut startup = Some(Instant::now() + Duration::from_secs(9));
    let mut recovery = Recovery::default();
    use TouchPhase::{Down, Move, Up};
    let active = async {
        loop {
            let defer_sample = !rx.is_empty() && gesture.defer_sample(Instant::now());
            tokio::select! {
                // Invalidate stale input before polling the queue or advancing a gesture.
                biased;
                exit = &mut pump.0 => {
                    exit?.context(SameTransport("Video playback failed"))?;
                    bail!("Video ended")
                },
                _ = deadline(entry.deadline()) => entry.finish(c, &notify, Stage::Stopped).await?,
                _ = deadline(startup) => bail!("Timed out waiting for video playback"),
                _ = deadline(recovery.deadline) => bail!("Timed out waiting for a fresh video frame"),
                change = changes.recv() => {
                    match change {
                        None => bail!("Video connection closed"),
                        Some(VideoChange::Lost) => {
                            if recovery.lost() {
                                entry.finish(c, &notify, Stage::Stopped).await?;
                                panels = Panels::Idle;
                                battery.take();
                                cable.0.take();
                                state.epoch += 1;
                                notify(Event::Paused(true));
                                // The Windows media source cannot flush the old reference chain.
                                // Reopen it rather than showing a possibly damaged picture.
                                if backend == Playback::Windows {
                                    bail!("Windows video stream interrupted");
                                }
                                timeout(Duration::from_millis(750), suspend(c, &mut gesture, &mut cap)).await??;
                                if let (Some(ssrc), Some(media)) = (stream.ssrc(), c.media_mut()) {
                                    let _ = timeout(Duration::from_millis(300), media.request_keyframe(ssrc)).await;
                                }
                            }
                        }
                        Some(VideoChange::Clean(at)) => recovery.clean = Some(at),
                    }
                }
                status = lock.recv() => {
                    let Some(status) = status else { bail!("Device connection closed") };
                    confirmed_lock = status == Some(true);
                    entry.finish(c, &notify, Stage::Stopped).await?;
                    // A missing reply cannot unlock a previously locked phone.
                    let next = status.unwrap_or(locked);
                    if next != locked || status.is_none() {
                        panels = Panels::Idle;
                    }
                    if next != locked {
                        revision += 1;
                    }
                    locked = next;
                    notify(Event::Lock(status, revision));
                    if locked {
                        battery.take();
                        cable.0.take();
                        suspend(c, &mut gesture, &mut cap).await?;
                    }
                }
                changed = probes.changed() => {
                    if changed.is_err() { return Ok(End::Stop); }
                    show_battery = *probes.borrow_and_update() == Probes::Battery;
                    battery.take();
                }
                d = turns.recv() => {
                    let Some(d) = d else { bail!("Display connection closed") };
                    entry.finish(c, &notify, Stage::Stopped).await?;
                    panels = Panels::Idle;
                    gesture.reset();
                    if c.touching() { c.touch(Up, None).await?; }
                    size = d.size();
                    rotation = d.rotation;
                    if c.set_display(d.clone()).await? { bail!(SameTransport("Display changed. Reconnect to resume.")) }
                    // Delayed taps still carry their old coordinate space.
                    // Mark them stale before notifying the UI (PITFALLS #27).
                    revision += 1;
                    notify(Event::Display(d, revision));
                }
                _ = async {
                    match &mut audio {
                        Some(a) => { let _ = (&mut a.0).await; },
                        None => std::future::pending().await
                    }
                } => {
                    audio = None;
                    options.audio = false;
                    notify(Event::Audio(None));
                    notify(Event::Failed("p4.noAudio"));
                }
                _ = deadline(record_retry) => {
                    record_retry = None;
                    if cap.awaiting_keyframe() && let (Some(ssrc), Some(media)) = (stream.ssrc(), c.media_mut()) {
                        let _ = timeout(Duration::from_millis(300), media.request_keyframe(ssrc)).await;
                    }
                }
                _ = deadline(gesture.deadline), if !defer_sample => gesture.step(c).await?,
                cmd = rx.recv() => {
                    let Some((source, issued, cmd)) = cmd else { return Ok(End::Stop) };
                    if source != state.epoch || !cmd.current(issued,revision) {
                        cmd.discard();
                        continue;
                    }
                    panels.observe(&cmd);
                    let allowed = locked && confirmed_lock && startup.is_none()
                        && recovery.deadline.is_none() && cap.can_switch();
                    match cmd {
                        Input::BeginPasscode(p, length) => {
                            entry.begin(c, &notify, p, length, allowed).await?;
                            continue;
                        }
                        Input::PasscodeKey(p) => {
                            entry.stroke(c, &notify, p, allowed).await?;
                            continue;
                        }
                        Input::Presented(_) | Input::CheckCable => {}
                        _ => entry.finish(c, &notify, Stage::Stopped).await?,
                    }
                    // A cancelled or balanced zoom must not lift an unrelated touch.
                    let cmd = match cmd {
                        Input::Zoom(batch) => {
                            let Some((anchor, factor)) = batch.take() else { continue };
                            Input::Pinch(anchor, factor)
                        }
                        other => other,
                    };
                    if let Input::Presented(at) = cmd {
                        state.presented.get_or_insert_with(Instant::now);
                        startup = None;
                        recovery.displayed = Some(at);
                    } else if matches!(cmd, Input::CheckCable) {
                        if options.cable && c.session.transport == ds::Transport::Wifi
                            && !locked && startup.is_none() && recovery.deadline.is_none() && cap.can_switch()
                        {
                            cable.begin(&c.session.udid, state.handoff);
                        }
                    } else if matches!(cmd, Input::Resume) {
                        cable.0.take();
                        battery.take();
                        notify(Event::Battery(None));
                        if options.failover && state.presented.is_some() && recovery.deadline.is_none() {
                            check_after_wake(c, &stream).await?;
                        }
                    } else {
                        if matches!(cmd, Input::Dim(true) | Input::StartRecording { .. } | Input::Capture(_)) {
                            cable.0.take();
                        }
                        let wake = matches!(cmd, Input::Button(Button::Lock | Button::Home | Button::VolumeUp | Button::VolumeDown));
                        if !cmd.cleanup() && (recovery.deadline.is_some() || (startup.is_some() && !wake) || (locked && !wake)) {
                            cmd.discard();
                            if locked { notify(Event::Failed("p4.locked")); }
                            continue;
                        }
                        if !matches!(cmd, Input::Wheel(_) | Input::Key(..) | Input::Detach | Input::RightUp(_) | Input::Drag(_) | Input::Touch(Move, _))
                            && gesture.reset() {
                            c.touch(Up, None).await?;
                        }
                        match cmd {
                            Input::Presented(_) | Input::Resume | Input::CheckCable | Input::Zoom(_)
                            | Input::BeginPasscode(..) | Input::PasscodeKey(_) => unreachable!(),
                            Input::RightUp(point) => {
                                // Button-up can arrive before the next sampled move.
                                // A stale release still cleans up, without old coordinates.
                                let at = point.filter(|&p| issued == revision && gesture.drag(p));
                                if gesture.right_up() { c.touch(Up, at).await?; }
                            }
                            Input::RestartAndRecord { audio } => {
                                // Explicit, one-time fallback for devices that ignore PLI/FIR.
                                // Never entered by F4, a timeout or a dropped video packet.
                                return Ok(End::RestartAndRecord { audio });
                            }
                            Input::StartRecording { audio } => {
                                // Subscribe first so even the immediate response to a refresh
                                // request can start the file. Never reopen the viewing session.
                                if let Some(media) = c.media_mut() {
                                    let soundtrack = soundtrack(media,audio,&notify);
                                    if cap.start_record(&stream, rotation, soundtrack) {
                                        record_retry = Some(Instant::now() + Duration::from_millis(1500));
                                        if let Some(ssrc) = stream.ssrc() {
                                            let _ = timeout(Duration::from_millis(300), media.request_keyframe(ssrc)).await;
                                        }
                                    }
                                }
                            }
                            Input::Capture(command) => cap.execute(c, command).await,
                            Input::Dim(on) => {
                                c.dim(on).await?;
                                notify(Event::Dim(on));
                            }
                            Input::Audio(on) => {
                                audio.take();
                                options.audio = on;
                                if let Some(media) = c.media_mut() {
                                    audio = start_audio(media, on, &notify);
                                }
                            }
                            Input::ControlCenter | Input::Notifications => {
                                let panel = if matches!(cmd, Input::ControlCenter) { Panel::Controls } else { Panel::Alerts };
                                panels.request(c, panel, size).await?;
                            }
                            Input::Pinch(p, factor) => {
                                if c.pinch_at(p, factor).await.is_err() {
                                    notify(Event::Failed("p4.failed"));
                                }
                            }
                            Input::Spotlight => spotlight(c).await?,
                            Input::Siri => c.siri().await?,
                            Input::Button(Button::Eject) => {
                                if !c.keyboard_state().0 { c.set_keyboard(true).await?; }
                                c.button(Button::Eject).await?;
                            }
                            Input::Button(b) => c.button(b).await?,
                            Input::Drag(batch) => {
                                if let Some(p) = batch.take()
                                    && c.touching()
                                    && (gesture.right.is_none() || gesture.drag(p)) {
                                    c.touch(Move, Some(p)).await?;
                                }
                            }
                            Input::Touch(phase, p) => {
                                if phase != Move || c.touching() { c.touch(phase, p).await?; }
                            }
                            Input::Wheel(batch) => {
                                if let Some(w) = batch.take()
                                    && gesture.right.is_none()
                                    && (!c.touching() || gesture.deadline.is_some()) {
                                    gesture.scroll.add(w, size);
                                    gesture.deadline = Some(gesture.scroll.ready_at(Instant::now()));
                                }
                            }
                            Input::LongPress(p) => {
                                if !c.touching() {
                                    c.touch(Down, Some(p)).await?;
                                    gesture.long_press(p);
                                }
                            }
                            Input::Back => navigation::back(c).await?,
                            Input::Switcher => {
                                c.button(Button::Home).await?;
                                tokio::time::sleep(Duration::from_millis(70)).await;
                                c.button(Button::Home).await?;
                            }
                            Input::Detach => detach(c).await?,
                            Input::Key(usage, down, focus) => {
                                if focus.active() && down && !c.keyboard_state().0 { c.set_keyboard(true).await?; }
                                if focus.active() && c.keyboard_state().0 { c.key(usage, down).await?; }
                            }
                            Input::Release => { c.release_keys().await?; c.touch(Up, None).await?; }
                        }
                    }
                }
                // Drain intervening input and lock/rotation notices before
                // completing a switch between iOS system panels.
                _ = deadline(panels.deadline()) => {
                    if let Some(panel) = panels.due(Instant::now())
                        && !locked && recovery.deadline.is_none() && !c.touching()
                    {
                        panels.request(c, panel, size).await?;
                    }
                }
                // Process queued commands before considering a handoff. In
                // particular a just-started recording or copy wins the race.
                trusted = cable.ready() => {
                    if trusted && !locked && recovery.deadline.is_none() && cap.can_switch()
                        && !c.touching() && c.keys_down().is_empty()
                    {
                        return Ok(End::PreferUsb);
                    }
                }
            }
            if c.media().is_none_or(|m| m.session_token() != sid) {
                bail!(SameTransport("Stream restarted. Reconnect to resume."))
            }
            if recovery.resume() {
                notify(Event::Paused(false));
            }
            if show_battery && startup.is_none() && recovery.deadline.is_none() && !locked {
                battery.get_or_insert_with(|| phone_battery(&c.session, notify.clone()));
            }
        }
    };
    tokio::select! {
        biased;
        _ = cancel => Ok(End::Stop),
        result = active => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_samples_only_exist_while_connection_is_visible() {
        let (tx, rx) = tokio::sync::watch::channel(Probes::Off);
        let mut samples = ConnectionSamples::<u32>::new(rx);
        assert_eq!(samples.current(), None);
        tx.send(Probes::Connection).unwrap();
        *samples.current().unwrap() = 9;
        assert_eq!(samples.current().copied(), Some(9));
        tx.send(Probes::Off).unwrap();
        tx.send(Probes::Connection).unwrap();
        assert_eq!(samples.current().copied(), Some(0));
        tx.send(Probes::Battery).unwrap();
        assert_eq!(samples.current(), None);
    }

    #[test]
    fn reply_display_rejects_spikes_and_limits_update_frequency() {
        let mut replies = ReplyWindow::default();
        let readings: Vec<_> = [7, 800, 9, 18, 14, 1200]
            .into_iter()
            .filter_map(|ms| replies.push(Duration::from_millis(ms)))
            .collect();
        assert_eq!(readings, [7, 9, 18]);
        assert_eq!(
            ReplyWindow::default().push(Duration::from_micros(50)),
            Some(1)
        );
    }

    #[test]
    fn cold_launch_demands_an_exact_in_tunnel_match_without_logging_ids() {
        assert!(verify_viewer_id("wanted", "wanted", Some("wanted"), true).is_ok());
        assert!(verify_viewer_id("wanted", "wanted", None, false).is_ok());
        for (target, seen) in [
            ("wanted", None),
            ("other", Some("wanted")),
            ("wanted", Some("other")),
        ] {
            let err = verify_viewer_id("wanted", target, seen, true).unwrap_err();
            assert_eq!(
                ds::ConnectionDiagnostic::from_error(&err),
                Some(ds::ConnectionDiagnostic::IdentityMismatch)
            );
            assert!(!format!("{err:#}").contains("wanted"));
        }
    }

    #[test]
    fn cable_request_cannot_override_direct_connection_or_disable_input_cleanup() {
        use ds::Transport::Wifi;
        let upgrade = Ok(End::PreferUsb);
        assert_eq!(resume_route(Wifi, true, true, &upgrade), None);
        assert_eq!(
            resume_route(Wifi, false, true, &upgrade),
            Some(Resume {
                previous: Wifi,
                switch: true
            })
        );
        assert!(!Input::CheckCable.allowed_during_recovery());
        assert!(!Input::CheckCable.current(0, 1));
        // No runtime here. Starting a repeated probe would panic.
        let mut probe = CableProbe::default();
        probe.begin("same", Some(Instant::now()));
        assert!(probe.0.is_none());
    }

    #[tokio::test]
    async fn cable_events_coalesce_and_a_cancelled_stream_cannot_finish_its_probe() {
        let (tx, rx) = oneshot::channel();
        let mut cable = CableProbe(Some(Abort(tokio::spawn(async move { rx.await.is_ok() }))));
        // A second notification must leave the original task intact.
        cable.begin("same", None);
        tx.send(()).unwrap();
        assert!(cable.ready().await && cable.0.is_none());

        let (mut tx, rx) = oneshot::channel();
        cable.0 = Some(Abort(tokio::spawn(async move { rx.await.is_ok() })));
        cable.0.take();
        timeout(Duration::from_secs(1), tx.closed()).await.unwrap();
        assert!(tx.send(()).is_err());
    }

    #[test]
    fn changes_of_orientation_or_lock_discard_old_controls_but_keep_cleanup() {
        let tap = Input::Touch(TouchPhase::Down, Some((120., 240.)));
        assert!(tap.current(0, 0));
        assert!(!tap.current(0, 1));
        assert!(!Input::Button(Button::Home).current(0, 2));
        assert!(!Input::Capture(Command::Send).current(0, 2));
        assert!(!Input::Resume.current(0, 2));
        assert!(Input::Capture(Command::Sync(false)).current(0, 1));
        assert!(Input::Release.current(0, 1));
        assert!(Input::Detach.current(0, 2));
        assert!(Input::Presented(Instant::now()).current(0, 1));
    }
    #[test]
    fn recovery_accepts_stop_commands_and_disallows_starting_or_sending() {
        for input in [
            Input::Audio(false),
            Input::Dim(false),
            Input::Release,
            Input::Detach,
            Input::Capture(Command::Sync(false)),
            Input::Capture(Command::Record(false)),
            Input::Presented(Instant::now()),
        ] {
            assert!(input.allowed_during_recovery());
        }
        for input in [
            Input::Audio(true),
            Input::Resume,
            Input::Dim(true),
            Input::Switcher,
            Input::Capture(Command::Sync(true)),
            Input::StartRecording { audio: true },
            Input::RestartAndRecord { audio: true },
            Input::Capture(Command::Screenshot),
            Input::Capture(Command::Send),
            Input::Zoom(ZoomBatch::default()),
        ] {
            assert!(!input.allowed_during_recovery());
        }
    }

    #[test]
    fn a_rejoining_adapter_gets_a_bounded_search_only_for_the_active_wifi_route() {
        use ds::{ConnectionDiagnostic as D, Transport};
        assert_eq!(REJOIN_WINDOWS.iter().sum::<u64>(), 180);
        assert!(REJOIN_WINDOWS.into_iter().all(|s| (1..=30).contains(&s)));
        let wifi = Resume {
            previous: Transport::Wifi,
            switch: true,
        };
        let error = anyhow::Error::new(D::WifiDiscoveryFailed).context("adapter not ready");
        assert!(watch_after_failure(false, Some(wifi), &error));
        assert!(!watch_after_failure(true, Some(wifi), &error));
        assert!(!watch_after_failure(false, None, &error));
        assert!(!watch_after_failure(
            false,
            Some(Resume {
                switch: false,
                ..wifi
            }),
            &error
        ));
        assert!(!watch_after_failure(
            false,
            Some(Resume {
                previous: Transport::Usb,
                ..wifi
            }),
            &error
        ));
        let unanswered = anyhow::Error::new(ds::WifiUnanswered);
        assert!(watch_after_failure(false, None, &unanswered));
        assert!(!watch_after_failure(true, None, &unanswered));
        let rejected = unanswered.context(D::PairingRejected);
        assert!(!watch_after_failure(false, Some(wifi), &rejected));
        for reason in [D::SetupRequired, D::PairingRejected, D::IdentityMismatch] {
            assert!(!watch_after_failure(false, Some(wifi), &reason.into()));
        }
    }

    #[tokio::test]
    async fn discovery_does_not_keep_trying_after_pairing_changes() {
        use ds::ConnectionDiagnostic as D;
        for reason in [
            D::PairingUnreadable,
            D::PairingRejected,
            D::IdentityMismatch,
            D::NoPairing,
        ] {
            let mut calls = 0;
            let answer = watch_wifi([Duration::from_millis(5); 4], |_| {
                calls += 1;
                std::future::ready(Err::<Option<u8>, _>(
                    anyhow::Error::new(reason).context("opening saved phone"),
                ))
            })
            .await;
            assert_eq!(answer, Err(reason));
            assert_eq!(calls, 1);
        }
    }

    #[tokio::test]
    async fn offline_watch_recovers_after_adapter_failure_but_never_spins() {
        let windows = [Duration::from_millis(2); 4];
        let mut calls = 0;
        let started = Instant::now();
        let result = watch_wifi(windows, |_| {
            calls += 1;
            std::future::ready(match calls {
                1 => Err(anyhow::anyhow!("adapter asleep")),
                2 => Ok(None),
                _ => Ok(Some(42)),
            })
        })
        .await;
        assert_eq!(result, Ok(42));
        assert_eq!(calls, 3);
        assert!(started.elapsed() >= windows[0] * 2);
        let mut calls = 0;
        assert_eq!(
            watch_wifi(windows, |_| {
                calls += 1;
                std::future::ready(Ok(None::<u8>))
            })
            .await,
            Err(ds::ConnectionDiagnostic::WifiUnanswered)
        );
        assert_eq!(calls, 4);
        assert_eq!(
            watch_wifi(windows, |_| std::future::ready(Err::<Option<u8>, _>(
                anyhow::anyhow!("adapter asleep")
            )))
            .await,
            Err(ds::ConnectionDiagnostic::WifiDiscoveryFailed)
        );
    }

    #[tokio::test]
    async fn reconnect_consumes_the_first_reply_without_browsing_again() {
        let mut probes = 0;
        let window = Duration::from_secs(5);
        let answer = watch_wifi([window; 4], |budget| {
            assert!(budget < window);
            probes += 1;
            std::future::ready(Ok(Some(String::from("matching phone"))))
        })
        .await;
        assert_eq!(answer.as_deref(), Ok("matching phone"));
        assert_eq!(probes, 1);
    }

    #[test]
    fn only_a_failed_ordinary_view_can_change_transport() {
        for previous in [ds::Transport::Usb, ds::Transport::Wifi] {
            let failure = Err(anyhow::anyhow!("session interrupted"));
            use ds::ConnectionDiagnostic as D;
            for reason in [D::NoDevice, D::UsbUnavailable, D::WifiDiscoveryFailed] {
                assert_eq!(
                    cable_grace(previous, &reason.into()),
                    previous == ds::Transport::Usb
                );
            }
            for reason in [
                D::IdentityMismatch,
                D::SetupRequired,
                D::WifiUnanswered,
                D::PairingRejected,
            ] {
                assert!(!cable_grace(previous, &reason.into()));
            }
            assert_eq!(resume_route(previous, true, true, &failure), None);
            assert_eq!(resume_route(previous, false, true, &Ok(End::Stop)), None);
            let local = Err(anyhow::anyhow!(SameTransport("display changed")));
            assert!(!resume_route(previous, false, true, &local).unwrap().switch);
            assert_eq!(
                resume_route(previous, false, true, &failure),
                Some(Resume {
                    previous,
                    switch: true
                })
            );
            assert_eq!(
                resume_route(previous, false, false, &failure),
                Some(Resume {
                    previous,
                    switch: false
                })
            );
            assert_eq!(
                resume_route(
                    previous,
                    false,
                    true,
                    &Ok(End::RestartAndRecord { audio: true })
                ),
                Some(Resume {
                    previous,
                    switch: false
                })
            );
        }
    }

    #[test]
    fn long_or_repeated_startup_failures_stop() {
        let private = anyhow::Error::new(ds::ConnectionDiagnostic::AddressFailed);
        for error in [None, Some(&private)] {
            let mut budget = Retries::default();
            assert!(
                budget
                    .after_failure(Duration::from_secs(92), None, error)
                    .is_none()
            );
            assert!(
                budget
                    .after_failure(Duration::from_secs(3), None, error)
                    .is_some()
            );
            assert!(
                budget
                    .after_failure(Duration::from_secs(3), None, error)
                    .is_none()
            );
        }
    }

    #[test]
    fn restart_budget_depends_on_actual_viewing() {
        let mut budget = Retries::default();
        let failed = Duration::from_secs(100);
        let flash = Some(Duration::from_secs(1));
        assert!(budget.after_failure(failed, flash, None).is_some());
        assert!(budget.after_failure(failed, flash, None).is_some());
        assert!(budget.after_failure(failed, flash, None).is_none());
        assert!(
            budget
                .after_failure(failed, Some(Duration::from_secs(91)), None)
                .is_some()
        );
    }

    #[test]
    fn live_private_retries_share_a_deadline_and_require_transient_failures() {
        use ds::ConnectionDiagnostic as D;
        let mut budget = Retries::default();
        let brief = Duration::from_secs(1);
        let stream = anyhow::anyhow!("stream ended");
        let address = anyhow::Error::new(D::AddressFailed);
        let timeout = anyhow::Error::new(D::WifiReachTimeout);
        for (attempt, (error, ms)) in [
            (&stream, 900),
            (&address, 1800),
            (&timeout, 4000),
            (&address, 8000),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                budget.after_failure(brief, (attempt == 0).then_some(brief), Some(error)),
                Some(Duration::from_millis(ms))
            );
        }
        assert!(budget.after_failure(brief, None, Some(&address)).is_none());
        assert!(
            budget
                .after_failure(brief, Some(brief), Some(&stream))
                .is_none()
        );

        let long = Duration::from_secs(91);
        assert!(
            budget
                .after_failure(long, Some(long), Some(&stream))
                .is_some()
        );
        let until = budget.private_until.unwrap();
        assert!(budget.after_failure(brief, None, Some(&address)).is_some());
        assert_eq!(budget.private_until, Some(until));
        assert!(budget.after_failure(brief, None, Some(&stream)).is_none());
        budget.private_until = Some(Instant::now() + Duration::from_secs(3));
        assert!(budget.after_failure(brief, None, Some(&timeout)).is_none());
        assert!(budget.open_budget() <= Duration::from_secs(3));
        budget.private_until = Some(Instant::now());
        assert!(budget.open_budget().is_zero());
    }

    #[test]
    fn private_reconnect_stops_immediately_on_unverified_or_wrong_phone() {
        use ds::ConnectionDiagnostic as D;
        for reason in [
            D::NoPairing,
            D::PairingUnreadable,
            D::PairingRejected,
            D::IdentityMismatch,
            D::UnsupportedOs,
            D::SetupRequired,
        ] {
            let failure = anyhow::Error::new(reason).context("opening private route");
            let brief = Duration::from_secs(1);
            let mut budget = Retries::default();
            assert!(budget.after_failure(brief, None, Some(&failure)).is_none());
            assert!(
                budget
                    .after_failure(brief, Some(brief), Some(&failure))
                    .is_none()
            );
        }
    }

    #[test]
    fn damaged_video_requires_a_displayed_picture_from_the_clean_chain() {
        let mut r = Recovery::default();
        let before = Instant::now();
        let clean = before + Duration::from_millis(8);
        assert!(r.lost());
        let limit = r.deadline;
        r.displayed = Some(before);
        r.clean = Some(clean);
        assert!(!r.resume());
        assert!(!r.lost());
        assert_eq!(r.deadline, limit);
        r.displayed = Some(clean + Duration::from_millis(8));
        assert!(!r.resume());
        r.clean = Some(clean);
        assert!(r.resume());
        assert!(r.deadline.is_none());
        assert!(!r.resume());
    }

    #[test]
    fn repeated_loss_keeps_a_fast_display_ack_until_the_monitor_catches_up() {
        let mut r = Recovery::default();
        assert!(r.lost());
        let deadline = r.deadline;
        // The UI caught up before the monitor reported the second gap.
        // A quiet or minimized phone might never send another picture.
        let second = Instant::now();
        r.displayed = Some(second);
        assert!(!r.resume());
        assert!(!r.lost());
        assert_eq!(r.deadline, deadline);
        assert!(!r.resume());
        r.clean = Some(second);
        assert!(r.resume());
        assert!(r.deadline.is_none());
    }

    #[test]
    fn queued_input_preempts_stationary_samples_but_cannot_starve_lift() {
        use crate::{controls::Wheel, layout::Box2};
        let mut g = Gesture::default();
        let t = Instant::now();
        let size = (440., 956.);
        let wheel = Wheel::inside(Box2(0., 0., 440., 956.), 150., 400., size, false, 14.).unwrap();
        g.scroll.add(wheel, size);
        assert!(matches!(g.scroll.step(t), Step::Begin(..)));
        g.deadline = g.scroll.after_step(t, t);
        let due = g.deadline.unwrap();
        assert!(g.defer_sample(due));
        assert!(!g.defer_sample(due + Scroll::TICK));
        // A key preserves the contact. A touch or release cancels the remaining timer.
        g.deadline = Some(g.scroll.after_sample(due));
        assert!(g.defer_sample(g.deadline.unwrap()));
        assert!(g.reset());
        assert!(g.deadline.is_none());
        assert!(!g.defer_sample(due));
        assert_eq!(g.scroll.step(due), Step::Idle);
    }

    #[test]
    fn quick_right_click_waits_but_drag_releases_immediately() {
        let mut g = Gesture::default();
        let at = (20., 30.);
        g.long_press(at);
        assert!(!g.drag((21., 31.)));
        assert!(!g.right_up());
        assert!(g.deadline.is_some());
        assert!(g.reset());
        assert!(g.deadline.is_none());
        g.long_press(at);
        assert!(g.drag((40., 50.)));
        assert!(g.deadline.is_none());
        assert!(g.right_up());
        assert!(!g.right_up());
    }
}
