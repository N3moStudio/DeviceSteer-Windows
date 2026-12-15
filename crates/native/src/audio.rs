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
use tokio::{
    sync::{broadcast, mpsc},
    task::JoinHandle,
};

// A snapshot when Tools opens avoids per-packet messages and idle UI timers.
// Only two timestamps and the queue state are retained, never sample data.
#[derive(Default)]
struct Signal {
    latest: Option<Instant>,
    audible: Option<Instant>,
    queued: Option<Instant>,
}
#[derive(Default)]
pub struct Meter(Mutex<Signal>);

impl Meter {
    fn record(&self, signal: i32, now: Instant) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.latest = Some(now);
        if signal >= 0 {
            s.queued = Some(now);
        }
        if signal > 0 {
            s.audible = Some(now);
        }
    }
    pub fn key(&self, now: Instant) -> &'static str {
        let s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let recent = |t: Option<Instant>, ms| {
            t.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(ms))
        };
        if !recent(s.latest, 1600) {
            "p5.wait"
        } else if !recent(s.queued, 1600) {
            "p5.busy"
        } else if recent(s.audible, 1100) {
            "p5.playing"
        } else {
            "p5.quiet"
        }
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

fn forward(
    mut rx: broadcast::Receiver<MediaPacket>,
    play: impl FnOnce(mpsc::Receiver<MediaPacket>) -> Result<()> + Send + 'static,
) -> JoinHandle<Result<()>> {
    tokio::spawn(async move {
        let (tx, audio) = mpsc::channel(6);
        let mut worker = tokio::task::spawn_blocking(move || play(audio));
        loop {
            tokio::select! {
                result = &mut worker => return result?,
                packet = rx.recv() => match packet {
                    Ok(p) if p.kind == StreamKind::Audio => {
                        // Never block the device runtime on the audio driver.
                        let _ = tx.try_send(p);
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
    fn next<'a>(&mut self, packet: &'a MediaPacket) -> Option<&'a [u8]> {
        // Device and audio driver stalls must not build up a delayed soundtrack.
        if packet.at.elapsed() > Duration::from_millis(60) {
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
    fn lead(&self) -> u32 {
        let blocks = match self.jitter {
            0..=2_500 => 1,
            2_501..=8_500 => 2,
            _ => 3,
        };
        // Leave space for the remaining packets in the burst. Adding a full
        // 30 ms of silence to a packet already 30 ms late can fill all six
        // driver buffers before those packets have caught up.
        blocks.min((45_000 - self.late) / 10_000)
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

    pub(super) fn play(mut rx: mpsc::Receiver<MediaPacket>, meter: &Meter) -> Result<()> {
        let mut player = Player::new()?;
        let mut stream = Stream::default();
        let mut errors = 0;
        let mut retried = false;
        while let Some(packet) = rx.blocking_recv() {
            if rx.is_closed() {
                break;
            }
            let Some(data) = stream.next(&packet) else {
                continue;
            };
            let lead = stream.lead();
            if player.lead != lead
                && let Some(delay) = player.delay
            {
                unsafe { delay(player.ctx, lead) };
                player.lead = lead;
            }
            // ds_audio_play copies the input and queues only DLL-owned samples.
            let status =
                unsafe { (player.send)(player.ctx, data.as_ptr(), i32::try_from(data.len())?) };
            if status > 0 {
                // Retry the default output once after device removal or failure.
                ensure!(!retried, "WinMM waveOut ({status})");
                retried = true;
                player = Player::new()?;
                continue;
            }
            if status < 0 {
                errors += 1;
                ensure!(errors < 10, "AAC-ELD ds_audio_play ({status})");
                if errors == 5 {
                    player = Player::new()?;
                }
            } else {
                errors = 0;
                retried = false;
                meter.record(unsafe { (player.signal)(player.ctx) }, Instant::now());
            }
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
        assert!(stream.next(&packet(65535)).is_some());
        assert!(stream.next(&packet(0)).is_some());
        assert!(stream.next(&packet(65535)).is_none());
        assert!(stream.next(&packet(0)).is_none());
        let mut stale = packet(1);
        stale.at -= Duration::from_secs(1);
        assert!(stream.next(&stale).is_none());
        assert!(stream.next(&packet(2)).is_some());
    }

    #[test]
    fn speaker_delay_rises_on_bursts_and_recovers_without_growing_a_backlog() {
        let mut stream = Stream::default();
        let start = Instant::now();
        let receive = |s: &mut Stream, seq, ms| {
            let mut p = packet(seq);
            p.at = start + Duration::from_millis(ms);
            assert!(s.next(&p).is_some());
            s.lead()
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
        assert_eq!(stream.lead(), 1);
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
