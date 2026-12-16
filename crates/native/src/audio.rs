//! Listen to the active session only. Dropping the async forwarder closes the
//! worker's channel even when the phone is silent and the session stays alive.
#[cfg(windows)]
pub(crate) mod encoder;
use anyhow::Result;
use devicesteer_core::{MediaPacket, StreamKind};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::{sync::broadcast, task::JoinHandle};

// A snapshot when Tools opens avoids per-packet messages and idle UI timers.
// Retain timestamps and queue state, never sample data.
#[derive(Default)]
struct Signal {
    latest: Option<Instant>,
    audible: Option<Instant>,
    queued: Option<Instant>,
    retrying: bool,
}
// Only the optional PC copy passes through this playout queue. The iOS
// Bluetooth route and the recording codec own their own clocks.
#[derive(Default)]
struct PreviewTiming {
    frames: [u32; 5],
    count: usize,
    latest: Option<Instant>,
}

impl PreviewTiming {
    const MAX_GAP: Duration = Duration::from_millis(250);

    fn fresh(&self, now: Instant) -> bool {
        self.latest
            .is_some_and(|at| now.saturating_duration_since(at) < Self::MAX_GAP)
    }

    fn observe(&mut self, arrived: Instant, now: Instant) {
        let Some(delay) = now.checked_duration_since(arrived) else {
            return;
        };
        if !self.fresh(now) {
            self.count = 0;
        }
        if delay >= Self::MAX_GAP {
            return;
        }
        self.latest = Some(now);
        self.frames.rotate_left(1);
        self.frames[4] = delay.as_micros() as u32;
        self.count = (self.count + 1).min(self.frames.len());
    }

    // A solitary slow keyframe or sporadic update on a static screen should
    // never increase audio latency. Expire samples without an idle timer.
    fn median_us(&self, now: Instant) -> u32 {
        if self.count < self.frames.len() || !self.fresh(now) {
            return 0;
        }
        let mut samples = self.frames;
        samples.sort_unstable();
        samples[2]
    }
}

#[derive(Default)]
pub struct Meter {
    signal: Mutex<Signal>,
    preview: Mutex<PreviewTiming>,
}

impl Meter {
    pub fn video_frame(&self, arrived: Instant) {
        // Neither side waits on the other. A missed sample is harmless.
        if let Ok(mut preview) = self.preview.try_lock() {
            preview.observe(arrived, Instant::now());
        }
    }

    fn video_delay_us(&self, now: Instant) -> u32 {
        self.preview.try_lock().map_or(0, |p| p.median_us(now))
    }

    fn record(&self, signal: i32, now: Instant) {
        let mut s = self.signal.lock().unwrap_or_else(|e| e.into_inner());
        s.latest = Some(now);
        if signal >= 0 {
            s.queued = Some(now);
            s.retrying = false;
        }
        if signal > 0 {
            s.audible = Some(now);
        }
    }
    fn retrying(&self, now: Instant) {
        // The old device's queued and audible timestamps are no longer valid.
        *self.signal.lock().unwrap_or_else(|e| e.into_inner()) = Signal {
            latest: Some(now),
            retrying: true,
            ..Signal::default()
        };
    }
    pub fn key(&self, now: Instant) -> &'static str {
        let s = self.signal.lock().unwrap_or_else(|e| e.into_inner());
        let recent = |t: Option<Instant>, ms| {
            t.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(ms))
        };
        if !recent(s.latest, 1600) {
            "p5.wait"
        } else if s.retrying {
            "p14.audioRetry"
        } else if !recent(s.queued, 1600) {
            "p5.busy"
        } else if recent(s.audible, 1100) {
            "p5.playing"
        } else {
            "p5.quiet"
        }
    }
}

// WinMM can fail for several seconds while Windows changes outputs. Retry
// from arriving packets so stopping playback never waits for a timer.
#[derive(Default)]
struct Recovery {
    retry_at: Option<Instant>,
    retries: u8,
    accepted: u8,
    full_since: Option<Instant>,
}

impl Recovery {
    fn ready(&self, now: Instant) -> bool {
        self.retry_at.is_none_or(|at| now >= at)
    }

    fn stalled(&mut self, signal: i32, now: Instant) -> bool {
        if signal < 0 {
            // A burst can fill all six 10 ms buffers. A quarter second with
            // no released slot indicates a driver that stopped draining.
            let start = *self.full_since.get_or_insert(now);
            return now.saturating_duration_since(start) >= Duration::from_millis(250);
        }
        self.full_since = None;
        if self.retries != 0 {
            // A broken device may accept six blocks on every open and then
            // stall again. Require evidence of draining before resetting.
            self.accepted += 1;
            if self.accepted >= 12 {
                *self = Self::default();
            }
        }
        false
    }

    fn retry(&mut self, now: Instant) -> bool {
        // 100, 200, 400, 800 ms, then one second per retry. Limit repeated
        // opens to 12 attempts (9.5 s of backoff) on a missing output.
        if self.retries >= 12 {
            return false;
        }
        let millis = (100u64 << self.retries).min(1_000);
        self.retries += 1;
        self.retry_at = Some(now + Duration::from_millis(millis));
        self.accepted = 0;
        self.full_since = None;
        true
    }
}

#[cfg(windows)]
pub use winmm::test_output;
#[cfg(windows)]
pub fn spawn(
    rx: broadcast::Receiver<MediaPacket>,
    meter: std::sync::Arc<Meter>,
) -> JoinHandle<Result<()>> {
    forward(rx, move |rx| winmm::play(rx, &meter))
}

// Keep the newest 40 ms if the driver or DLL loader stalls. A full FIFO
// that discards new arrivals would replay the oldest audio on recovery.
const AUDIO_SLOTS: usize = 4;

struct AudioInbox(broadcast::Receiver<MediaPacket>);

impl AudioInbox {
    fn blocking_recv(&mut self) -> Option<MediaPacket> {
        loop {
            match self.0.blocking_recv() {
                Ok(_) if self.0.is_closed() => return None,
                Ok(packet) => return Some(packet),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }
}

fn forward(
    mut rx: broadcast::Receiver<MediaPacket>,
    play: impl FnOnce(AudioInbox) -> Result<()> + Send + 'static,
) -> JoinHandle<Result<()>> {
    tokio::spawn(async move {
        let (tx, audio) = broadcast::channel(AUDIO_SLOTS);
        let mut worker = tokio::task::spawn_blocking(move || play(AudioInbox(audio)));
        loop {
            tokio::select! {
                result = &mut worker => return result?,
                packet = rx.recv() => match packet {
                    Ok(p) if p.kind == StreamKind::Audio && p.audio_frame().is_some() => {
                        // Never block the device runtime on the audio driver.
                        let _ = tx.send(p);
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => rx = rx.resubscribe(),
                    Err(broadcast::error::RecvError::Closed) => {
                        drop(tx);
                        return worker.await?;
                    }
                }
            }
        }
    })
}

#[derive(Default)]
struct Stream {
    last: Option<(u16, Instant)>,
    // Recent peak arrival deviation in microseconds, decaying by 1/64 per
    // packet. A late burst raises the next safety cushion immediately. A
    // settled link sheds the extra delay without a timer or packet buffer.
    jitter: u32,
    late: u32,
}

impl Stream {
    fn next<'a>(&mut self, packet: &'a MediaPacket, now: Instant) -> Option<&'a [u8]> {
        // Device and audio driver stalls must not build up a delayed soundtrack.
        if now.saturating_duration_since(packet.at) > Duration::from_millis(40) {
            self.last = None;
            return None;
        }
        let (seq, payload) = packet.audio_frame()?;
        if let Some((prev, at)) = self.last
            && packet.at.saturating_duration_since(at) < Duration::from_millis(500)
        {
            let step = seq.wrapping_sub(prev);
            if step == 0 || step >= 0x8000 {
                return None;
            }
            // Each AAC-ELD packet carries 480 samples at 48 kHz. A skipped
            // sequence number accounts for 10 ms of missing source audio.
            let interval = packet.at.saturating_duration_since(at).as_micros() as u32;
            let expected = u32::from(step) * 10_000;
            self.jitter = (self.jitter * 63 / 64).max(interval.abs_diff(expected).min(30_000));
            // Approximate how much of the current burst remains in flight.
            // Bleed 100 µs per packet to tolerate sender/host clock drift.
            self.late = (self.late.saturating_sub(100) + interval)
                .saturating_sub(expected)
                .min(30_000);
        } else {
            // Start with a single 10 ms block on a fresh stream.
            self.jitter = 0;
            self.late = 0;
        }
        self.last = Some((seq, packet.at));
        Some(payload)
    }

    /// Target queue lead, in 10 ms PCM packets. Six hardware buffers
    /// remain the hard limit even after a large burst.
    fn lead(&self, now: Instant, video_delay_us: u32) -> u32 {
        let blocks = match self.jitter {
            0..=2_500 => 1,
            2_501..=8_500 => 2,
            _ => 3,
        };
        // Leave space for the remaining packets in the burst. Adding a full
        // 30 ms of silence to a packet already 30 ms late can fill all six
        // driver buffers before those packets have caught up.
        let age = self.last.map_or(0, |(_, at)| {
            now.saturating_duration_since(at).as_micros().min(45_000) as u32
        });
        // Use local video delay only as a small bias. The OS audio device
        // and display have additional, unmeasured latency. Never stack a
        // longer lead on already-late audio, nor delay frames for audio.
        let target = video_delay_us.saturating_sub(age + 5_000) / 10_000;
        let room = (45_000 - self.late).saturating_sub(age) / 10_000;
        blocks.max(target.min(3)).min(room.max(1))
    }
}

#[cfg(windows)]
mod winmm {
    use super::*;
    use anyhow::{Context, ensure};
    use std::ffi::c_void;
    use windows::{
        Win32::{
            Foundation::{FreeLibrary, HMODULE},
            System::LibraryLoader::*,
        },
        core::{HSTRING, s},
    };

    type Open = unsafe extern "C" fn() -> *mut c_void;
    type Play = unsafe extern "C" fn(*mut c_void, *const u8, i32) -> i32;
    type Delay = unsafe extern "C" fn(*mut c_void, u32);
    type SignalFn = unsafe extern "C" fn(*mut c_void) -> i32;
    type TestFn = unsafe extern "C" fn() -> i32;
    type Close = unsafe extern "C" fn(*mut c_void);

    pub(super) struct Library(pub(super) HMODULE);
    impl Drop for Library {
        fn drop(&mut self) {
            unsafe {
                let _ = FreeLibrary(self.0);
            }
        }
    }

    struct Player {
        _module: Library,
        ctx: *mut c_void,
        send: Play,
        signal: SignalFn,
        delay: Option<Delay>,
        lead: u32,
        close: Close,
    }

    impl Drop for Player {
        fn drop(&mut self) {
            // Flush queued sound and release WinMM while the DLL is resident.
            unsafe { (self.close)(self.ctx) };
        }
    }

    impl Library {
        pub(super) fn load() -> Result<Self> {
            let path = std::env::current_exe()?.with_file_name("DeviceSteerHEVC.dll");
            unsafe {
                Ok(Self(
                    LoadLibraryExW(
                        &HSTRING::from(path.as_os_str()),
                        None,
                        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                    )
                    .context("DeviceSteerHEVC.dll")?,
                ))
            }
        }
    }

    pub fn test_output() -> Result<()> {
        let module = Library::load()?;
        unsafe {
            let test = std::mem::transmute::<unsafe extern "system" fn() -> isize, TestFn>(
                GetProcAddress(module.0, s!("ds_audio_test")).context("ds_audio_test")?,
            );
            ensure!(test() == 0, "WinMM output test");
        }
        Ok(())
    }

    impl Player {
        fn new() -> Result<Self> {
            let module = Library::load()?;
            // The signatures are the playback entry points in codec/audio.c.
            unsafe {
                macro_rules! entry {
                    ($name:literal, $t:ty) => {
                        std::mem::transmute::<unsafe extern "system" fn() -> isize, $t>(
                            GetProcAddress(module.0, s!($name)).context($name)?,
                        )
                    };
                }
                let open = entry!("ds_audio_open", Open);
                let send = entry!("ds_audio_play", Play);
                let signal = entry!("ds_audio_signal", SignalFn);
                // Older DLLs keep their fixed 20 ms priming delay.
                let delay = GetProcAddress(module.0, s!("ds_audio_delay"))
                    .map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, Delay>(f));
                let close = entry!("ds_audio_close", Close);
                let ctx = open();
                ensure!(!ctx.is_null(), "AAC-ELD ds_audio_open");
                Ok(Self {
                    _module: module,
                    ctx,
                    send,
                    signal,
                    delay,
                    lead: 2,
                    close,
                })
            }
        }
    }

    pub(super) fn play(mut rx: AudioInbox, meter: &Meter) -> Result<()> {
        let mut player = Player::new()?;
        let mut stream = Stream::default();
        let mut errors = 0;
        let mut recovery = Recovery::default();
        while let Some(packet) = rx.blocking_recv() {
            let before = Instant::now();
            let Some(data) = stream.next(&packet, before) else {
                continue;
            };
            if !recovery.ready(packet.at) {
                continue;
            }
            let lead = stream.lead(before, meter.video_delay_us(before));
            if player.lead != lead
                && let Some(delay) = player.delay
            {
                unsafe { delay(player.ctx, lead) };
                player.lead = lead;
            }
            // ds_audio_play copies the input and queues only DLL-owned samples.
            let status =
                unsafe { (player.send)(player.ctx, data.as_ptr(), i32::try_from(data.len())?) };
            if status < 0 {
                errors += 1;
                ensure!(errors < 10, "AAC-ELD ds_audio_play ({status})");
                if errors == 5 {
                    player = Player::new()?;
                }
                continue;
            }
            errors = 0;
            let now = Instant::now();
            if status == 0 {
                let signal = unsafe { (player.signal)(player.ctx) };
                if !recovery.stalled(signal, now) {
                    meter.record(signal, now);
                    continue;
                }
            }
            if !recovery.retry(now) {
                ensure!(status != 0, "WinMM playback stalled");
                anyhow::bail!("WinMM waveOut ({status})");
            }
            meter.retrying(now);
            // Drop the stale output now. ds_audio_play opens the current
            // Windows default lazily when a fresh packet can be delivered.
            player = Player::new()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc, time::Instant};
    use tokio::{sync::oneshot, time::timeout};

    #[test]
    fn status_expires_and_distinguishes_silence_from_no_packets() {
        let meter = Meter::default();
        let now = Instant::now();
        let later = |ms| now + Duration::from_millis(ms);
        assert_eq!(meter.key(now), "p5.wait");
        meter.record(-1, now);
        assert_eq!(meter.key(now), "p5.busy");
        meter.record(0, now);
        assert_eq!(meter.key(now), "p5.quiet");
        meter.record(1, now);
        meter.record(-1, later(20));
        meter.record(0, later(80));
        assert_eq!(meter.key(later(500)), "p5.playing");
        assert_eq!(meter.key(later(1200)), "p5.quiet");
        assert_eq!(meter.key(later(2000)), "p5.wait");
    }

    #[test]
    fn reconnecting_clears_the_disconnected_speakers_signal() {
        let meter = Meter::default();
        let now = Instant::now();
        meter.record(1, now);
        meter.retrying(now);
        meter.record(-1, now);
        assert_eq!(meter.key(now), "p14.audioRetry");
        meter.record(0, now);
        assert_eq!(meter.key(now), "p5.quiet");
        meter.retrying(now);
        assert_eq!(meter.key(now + Duration::from_secs(2)), "p5.wait");
    }

    #[test]
    fn unavailable_outputs_have_a_bounded_packet_driven_retry_budget() {
        let mut r = Recovery::default();
        let start = Instant::now();
        let mut now = start;
        assert!(r.ready(now));
        for ms in [
            100, 200, 400, 800, 1000, 1000, 1000, 1000, 1000, 1000, 1000, 1000,
        ] {
            assert!(r.retry(now));
            now += Duration::from_millis(ms);
            assert!(!r.ready(now - Duration::from_millis(1)));
            assert!(r.ready(now));
        }
        assert_eq!(now.duration_since(start), Duration::from_millis(9500));
        assert!(!r.retry(now));
    }

    #[test]
    fn only_sustained_stalls_reopen_and_draining_restores_the_budget() {
        let mut r = Recovery::default();
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        assert!(!r.stalled(-1, now));
        assert!(!r.stalled(-1, at(50)));
        assert!(!r.stalled(1, at(60)));
        assert!(!r.stalled(-1, at(300)));
        assert!(!r.stalled(-1, at(549)));
        assert!(r.stalled(-1, at(550)));
        assert!(r.retry(at(550)));
        for i in 0..6 {
            assert!(!r.stalled(0, at(650 + i * 10)));
        }
        assert!(!r.stalled(-1, at(710)));
        assert!(r.stalled(-1, at(960)));
        assert!(r.retry(at(960)));
        assert!(!r.ready(at(1060)));
        assert!(r.ready(at(1160)));
        for i in 0..12 {
            assert!(!r.stalled(1, at(1160 + i * 10)));
        }
        assert!(r.retry(at(1300)));
        assert!(r.ready(at(1400)));
    }

    fn packet(seq: u16) -> MediaPacket {
        let mut data = vec![0; 13];
        data[..2].copy_from_slice(&[0x80, 96]);
        data[2..4].copy_from_slice(&seq.to_be_bytes());
        MediaPacket {
            kind: StreamKind::Audio,
            at: Instant::now(),
            data: Arc::new(data),
        }
    }

    #[test]
    fn accepts_wraparound_and_skips_stale_packets_and_duplicates() {
        let mut stream = Stream::default();
        assert!(stream.next(&packet(65535), Instant::now()).is_some());
        assert!(stream.next(&packet(0), Instant::now()).is_some());
        assert!(stream.next(&packet(65535), Instant::now()).is_none());
        assert!(stream.next(&packet(0), Instant::now()).is_none());
        let mut stale = packet(1);
        stale.at -= Duration::from_secs(1);
        assert!(stream.next(&stale, Instant::now()).is_none());
        assert!(stream.next(&packet(2), Instant::now()).is_some());
    }

    #[test]
    fn stalls_keep_only_the_latest_audio_and_abort_discards_the_tail() {
        let (tx, rx) = broadcast::channel(AUDIO_SLOTS);
        let mut inbox = AudioInbox(rx);
        for seq in 0..20 {
            tx.send(packet(seq)).unwrap();
        }
        for seq in 16..19 {
            assert_eq!(inbox.blocking_recv().unwrap().audio_frame().unwrap().0, seq);
        }
        drop(tx);
        assert!(inbox.blocking_recv().is_none());
    }

    #[test]
    fn matching_video_delay_is_bounded_and_expires_on_idle() {
        let meter = Meter::default();
        let now = Instant::now();
        meter.video_frame(now);
        assert_eq!(meter.video_delay_us(now), 0);
        let mut timing = PreviewTiming::default();
        for ms in [5, 6, 120, 5, 4] {
            timing.observe(now - Duration::from_millis(ms), now);
        }
        let mut stream = Stream::default();
        assert_eq!(stream.lead(now, timing.median_us(now)), 1);
        for ms in [32, 40, 110, 35, 33] {
            timing.observe(now - Duration::from_millis(ms), now);
        }
        assert_eq!(timing.median_us(now), 35_000);
        assert_eq!(stream.lead(now, timing.median_us(now)), 3);
        assert_eq!(stream.lead(now, 27_000), 2);
        assert_eq!(stream.lead(now, 200_000), 3);
        let quiet = now + Duration::from_millis(250);
        assert_eq!(timing.median_us(quiet), 0);
        timing.observe(quiet - Duration::from_millis(40), quiet);
        assert_eq!(timing.median_us(quiet), 0);
        let mut p = packet(19);
        p.at = now;
        assert!(stream.next(&p, now).is_some());
        assert_eq!(stream.lead(now + Duration::from_millis(25), 35_000), 1);
        assert!(stream.next(&p, now + Duration::from_millis(41)).is_none());
        assert!(stream.last.is_none());
    }

    #[test]
    fn four_hours_of_simulated_audio_never_accumulate_preview_delay() {
        let mut stream = Stream::default();
        let mut p = packet(0);
        let start = p.at;
        for seq in 0..1_440_000_u64 {
            // Repeated sequence rollovers, brief packet bursts and driver stalls.
            Arc::get_mut(&mut p.data).unwrap()[2..4].copy_from_slice(&(seq as u16).to_be_bytes());
            let ms = seq * 10;
            let burst = (seq % 311) < 4;
            p.at =
                start + Duration::from_millis(if burst { ms + (3 - seq % 311) * 10 } else { ms });
            let age = if seq % 2_001 == 0 { 70 } else { seq % 10 };
            let now = p.at + Duration::from_millis(age);
            assert_eq!(stream.next(&p, now).is_some(), age <= 40);
            let preview = if seq % 1_000 < 100 { 130_000 } else { 5_000 };
            let lead = stream.lead(now, preview);
            assert!((1..=3).contains(&lead));
            // Once jitter has decayed and video is fast, every burst recovers.
            if seq % 311 > 200 && preview == 5_000 {
                assert_eq!(lead, 1);
            }
        }
    }

    #[test]
    fn speaker_delay_rises_on_bursts_and_recovers_without_growing_a_backlog() {
        let mut stream = Stream::default();
        let start = Instant::now();
        let receive = |s: &mut Stream, seq, ms| {
            let mut p = packet(seq);
            p.at = start + Duration::from_millis(ms);
            assert!(s.next(&p, p.at).is_some());
            s.lead(p.at, 0)
        };
        assert_eq!(receive(&mut stream, 0, 0), 1);
        for seq in 1..100 {
            receive(&mut stream, seq, 10 * u64::from(seq));
        }
        // The 2 skipped packets are loss, not excess arrival delay.
        assert_eq!(receive(&mut stream, 102, 1020), 1);
        assert_eq!(receive(&mut stream, 103, 1055), 2);
        assert_eq!(receive(&mut stream, 104, 1055), 3);
        for seq in 105..300 {
            receive(&mut stream, seq, 10 * u64::from(seq));
        }
        assert_eq!(stream.lead(stream.last.unwrap().1, 0), 1);
        assert_eq!(receive(&mut stream, 300, 3200), 1);
        // After a real pause the sender can resume with another sequence.
        assert_eq!(receive(&mut stream, 7, 3900), 1);
    }

    #[tokio::test]
    async fn abort_releases_a_silent_worker_during_an_active_session() {
        let (tx, rx) = broadcast::channel(8);
        let (started, first) = oneshot::channel();
        let (stopped, done) = oneshot::channel();
        let task = forward(rx, move |mut audio| {
            let first = audio.blocking_recv().unwrap();
            started.send(first.kind).unwrap();
            assert!(audio.blocking_recv().is_none());
            stopped.send(()).unwrap();
            Ok(())
        });
        let mut video = packet(1);
        video.kind = StreamKind::Video;
        tx.send(video).unwrap();
        tx.send(packet(2)).unwrap();
        let kind = timeout(Duration::from_secs(2), first).await;
        task.abort();
        assert_eq!(kind.unwrap().unwrap(), StreamKind::Audio);
        timeout(Duration::from_secs(2), done)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(tx.receiver_count(), 0);
    }
}
