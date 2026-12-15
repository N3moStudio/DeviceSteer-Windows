//! Recording uses the original media packets independently of speaker playback.
//! Keep only a partial stereo block. The encoder handles its own short lookahead.
use anyhow::Result;
use devicesteer_core::{Frame, MediaPacket};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, oneshot};

/// Subscribe before asking the phone for an independent picture. A hot queue
/// of deltas must never delay a stop or extend the deadline.
pub(super) async fn first_picture(
    frames: &mut broadcast::Receiver<Frame>,
    stop: &mut oneshot::Receiver<Instant>,
    wait: Duration,
) -> Result<Option<Frame>> {
    let deadline = tokio::time::sleep(wait);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            biased;
            _ = &mut *stop => return Ok(None),
            _ = &mut deadline => anyhow::bail!("no recording keyframe"),
            frame = frames.recv() => match frame {
                Ok(f) if f.keyframe && f.params.is_some() => return Ok(Some(f)),
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return Ok(None),
            }
        }
    }
}

const MIB: u64 = 1024 * 1024;

/// MP4 writes the sample index last. Leave space for that final write, the
/// AAC encoder tail, buffered file data and activity from other applications.
#[derive(Default)]
pub(super) struct Storage {
    warned: bool,
    checked_at: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Space {
    Enough,
    Warn,
    Stop,
}

impl Storage {
    /// Check every second and again after large bursts in between ticks.
    pub(super) fn burst(&self, bytes: u64) -> bool {
        bytes.saturating_sub(self.checked_at) >= 16 * MIB
    }

    pub(super) fn check(
        &mut self,
        available: Option<u64>,
        bytes: u64,
        frames: u64,
        elapsed: Duration,
    ) -> Space {
        self.checked_at = bytes;
        // Some remote volumes cannot report quotas. An unknown result alone
        // must not prevent an otherwise valid capture.
        let Some(available) = available else {
            return Space::Enough;
        };
        // 48 packets/s conservatively covers the AAC-LC rate of 48000/1024.
        let samples = frames.saturating_add(elapsed.as_secs().saturating_mul(48));
        let index = samples.saturating_mul(64);
        if available <= (64 * MIB).saturating_add(index) {
            Space::Stop
        } else if !self.warned && available <= (256 * MIB).saturating_add(index) {
            self.warned = true;
            Space::Warn
        } else {
            Space::Enough
        }
    }
}

const BACKLOG: Duration = Duration::from_millis(500);
const RATE: u64 = 48_000;
const INPUT: u64 = 480;
const OUTPUT: u64 = 1024;

fn ticks(elapsed: Duration) -> u64 {
    (elapsed.as_micros() * u128::from(RATE) / 1_000_000) as u64
}

/// First packet arrival sets the offset from the first accepted video frame.
/// One ELD access unit is exactly 480 stereo samples. Use that cadence and RTP
/// sequence deltas to ignore network jitter and preserve missing packet time.
#[derive(Default)]
struct Clock {
    previous: Option<u16>,
    end: u64,
}

impl Clock {
    fn position(&mut self, seq: u16, arrived: u64) -> Option<u64> {
        let mut start = arrived;
        if let Some(prev) = self.previous
            && arrived <= self.end + RATE / 2
        {
            let step = seq.wrapping_sub(prev);
            if step == 0 || step >= 0x8000 {
                return None;
            }
            let expected = self.end + u64::from(step - 1) * INPUT;
            // Anchor again after a sender discontinuity or sustained drift.
            // A corrupt sequence jump must not synthesize minutes of silence.
            if expected.abs_diff(arrived) <= RATE / 10 {
                start = expected;
            }
        }
        self.previous = Some(seq);
        self.end = start + INPUT;
        Some(start)
    }
}

pub(super) trait Codec {
    fn decode(&mut self, payload: &[u8], pcm: &mut [i16; 960]) -> Result<()>;
    fn encode(&mut self, pcm: &[i16; 2048]) -> Result<Option<&[u8]>>;
    fn flush(&mut self) -> Result<Option<&[u8]>>;
}

#[cfg(windows)]
impl Codec for crate::audio::encoder::Encoder {
    fn decode(&mut self, payload: &[u8], pcm: &mut [i16; 960]) -> Result<()> {
        self.decode(payload, pcm)
    }

    fn encode(&mut self, pcm: &[i16; 2048]) -> Result<Option<&[u8]>> {
        self.encode(pcm)
    }

    fn flush(&mut self) -> Result<Option<&[u8]>> {
        self.flush()
    }
}

pub(super) enum Sound {
    Packet(MediaPacket),
    SilenceTo(Instant),
}

pub(super) struct Soundtrack<C> {
    codec: C,
    start: Instant,
    clock: Clock,
    block: [i16; 2048],
    filled: u64,
    written: u64,
    errors: u8,
    last_sound: Option<Instant>,
}

impl<C: Codec> Soundtrack<C> {
    pub(super) fn new(codec: C, start: Instant) -> Self {
        Self {
            codec,
            start,
            clock: Clock::default(),
            block: [0; 2048],
            filled: 0,
            written: 0,
            errors: 0,
            last_sound: None,
        }
    }

    pub(super) fn audible(&self, now: Instant) -> bool {
        self.last_sound
            .is_some_and(|at| now.saturating_duration_since(at) <= Duration::from_secs(1))
    }

    /// False disables just the codec. Errors writing MP4 must reach the caller.
    pub(super) fn process(
        &mut self,
        sound: Sound,
        mut write: impl FnMut(&[u8], u32) -> Result<()>,
    ) -> Result<bool> {
        match sound {
            Sound::Packet(packet) => self.push(&packet, write),
            Sound::SilenceTo(at) => self.fill(
                ticks(at.saturating_duration_since(self.start)),
                None,
                &mut write,
            ),
        }
    }

    fn push(
        &mut self,
        packet: &MediaPacket,
        mut write: impl FnMut(&[u8], u32) -> Result<()>,
    ) -> Result<bool> {
        let Some((seq, payload)) = packet.audio_frame() else {
            return Ok(true);
        };
        let Some(elapsed) = packet.at.checked_duration_since(self.start) else {
            return Ok(true);
        };
        let Some(offset) = self.clock.position(seq, ticks(elapsed)) else {
            return Ok(true);
        };
        let mut pcm = [0; 960];
        if self.codec.decode(payload, &mut pcm).is_err() {
            self.errors += 1;
            return Ok(self.errors < 10);
        }
        self.errors = 0;
        if !self.fill(offset, None, &mut write)? {
            return Ok(false);
        }
        // Match the speaker meter's noise floor. Padding, decoded silence
        // and samples that arrived after their slot never light the meter.
        let end = offset + INPUT;
        let used = end.saturating_sub(self.filled).min(INPUT) as usize * 2;
        if pcm[pcm.len() - used..]
            .iter()
            .any(|sample| sample.unsigned_abs() > 32)
        {
            self.last_sound = Some(packet.at);
        }
        self.fill(end, Some(&pcm), &mut write)
    }

    fn fill(
        &mut self,
        until: u64,
        pcm: Option<&[i16; 960]>,
        write: &mut impl FnMut(&[u8], u32) -> Result<()>,
    ) -> Result<bool> {
        // Normal silence is filled once per second. Avoid an unbounded burst
        // of encoder work if the whole computer sleeps during a recording.
        if until > self.filled + RATE * 5 {
            return Ok(false);
        }
        while self.filled < until {
            let from = self.filled % OUTPUT;
            let count = (OUTPUT - from).min(until - self.filled);
            let dst = &mut self.block[(from * 2) as usize..((from + count) * 2) as usize];
            if let Some(src) = pcm {
                let first = src.len() - ((until - self.filled) * 2) as usize;
                dst.copy_from_slice(&src[first..first + dst.len()]);
            } else {
                dst.fill(0);
            }
            self.filled += count;
            if from + count == OUTPUT && !self.submit(write)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn submit(&mut self, write: &mut impl FnMut(&[u8], u32) -> Result<()>) -> Result<bool> {
        let Ok(encoded) = self.codec.encode(&self.block) else {
            return Ok(false);
        };
        if let Some(packet) = encoded {
            let valid = self.filled.saturating_sub(self.written).min(OUTPUT);
            if valid > 0 {
                write(packet, valid as u32)?;
                self.written += valid;
            }
        }
        Ok(true)
    }

    /// Pad the last encoder input but index only real time, then drain delayed
    /// packets. This also covers recordings shorter than one AAC-LC frame.
    pub(super) fn finish(
        mut self,
        stop: Instant,
        mut write: impl FnMut(&[u8], u32) -> Result<()>,
    ) -> Result<bool> {
        let end = ticks(stop.saturating_duration_since(self.start));
        if self.filled > 0 && !self.fill(end, None, &mut write)? {
            return Ok(false);
        }
        let used = self.filled % OUTPUT;
        self.filled = self.filled.min(end);
        if used != 0 {
            self.block[(used * 2) as usize..].fill(0);
            if !self.submit(&mut write)? {
                return Ok(false);
            }
        }
        loop {
            match self.codec.flush() {
                Ok(Some(packet)) => {
                    let valid = self.filled.saturating_sub(self.written).min(OUTPUT);
                    if valid > 0 {
                        write(packet, valid as u32)?;
                        self.written += valid;
                    }
                }
                Ok(None) => return Ok(self.written >= self.filled),
                Err(_) => return Ok(false),
            }
        }
    }
}

pub(super) enum Input {
    Picture(Frame),
    Sound(Sound),
    Progress(Instant, Sound),
    End(Instant),
    VideoLag,
}

/// Limit stop to the queue snapshot taken on cancellation. Even a producer
/// continuously publishing on another thread cannot keep the writer alive.
pub(super) struct Inputs {
    pub frames: broadcast::Receiver<Frame>,
    pub audio: Option<broadcast::Receiver<MediaPacket>>,
    pub stop: oneshot::Receiver<Instant>,
    end: Option<Instant>,
    video_left: usize,
    audio_left: usize,
    progress: tokio::time::Interval,
}

impl Inputs {
    pub(super) fn new(
        frames: broadcast::Receiver<Frame>,
        audio: Option<broadcast::Receiver<MediaPacket>>,
        stop: oneshot::Receiver<Instant>,
    ) -> Self {
        let second = Duration::from_secs(1);
        let mut progress = tokio::time::interval_at(tokio::time::Instant::now() + second, second);
        progress.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        Self {
            frames,
            progress,
            audio,
            stop,
            end: None,
            video_left: usize::MAX,
            audio_left: usize::MAX,
        }
    }

    pub(super) fn started(&mut self) {
        self.progress.reset();
    }

    pub(super) async fn next(&mut self) -> Input {
        use broadcast::error::RecvError;
        loop {
            tokio::select! {
                biased;
                at = &mut self.stop, if self.end.is_none() => {
                    self.end = Some(at.unwrap_or_else(|_| Instant::now()));
                    self.video_left = self.frames.len();
                    self.audio_left = self.audio.as_ref().map_or(0, broadcast::Receiver::len);
                }
                _ = self.progress.tick(), if self.end.is_none() => {
                    // A quiet screen still needs disk checks. Use the same timer
                    // for audio padding, always behind the pending packet queue.
                    let now = Instant::now();
                    return Input::Progress(now, Sound::SilenceTo(now - BACKLOG));
                }
                frame = self.frames.recv(), if self.video_left != 0 => {
                    self.video_left -= 1;
                    match frame {
                        Ok(f) if self.end.is_none_or(|end| f.arrived <= end) => return Input::Picture(f),
                        Ok(_) | Err(RecvError::Closed) => {
                            self.end.get_or_insert_with(Instant::now);
                            self.video_left = 0;
                            self.audio_left = self.audio.as_ref().map_or(0, broadcast::Receiver::len);
                        }
                        Err(RecvError::Lagged(_)) => return Input::VideoLag,
                    }
                }
                next = async { self.audio.as_mut().unwrap().recv().await },
                    if self.audio.is_some() && self.audio_left != 0 => {
                    self.audio_left -= 1;
                    match next {
                        Ok(p) => {
                            let end = self.end.unwrap_or_else(Instant::now);
                            if p.kind == devicesteer_core::StreamKind::Audio
                                && p.at <= end
                                && end.duration_since(p.at) <= BACKLOG
                            {
                                return Input::Sound(Sound::Packet(p));
                            }
                        }
                        Err(RecvError::Lagged(_)) => {
                            // A stale ring can contain thousands of video fragments.
                            // Resume at the live end and fill lost audio from its clock.
                            self.audio = self.audio.as_ref().map(broadcast::Receiver::resubscribe);
                            if self.end.is_some() {
                                self.audio_left = 0;
                            }
                        }
                        Err(RecvError::Closed) => self.audio = None,
                    }
                }
                else => return Input::End(self.end.unwrap_or_else(Instant::now)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use devicesteer_core::StreamKind;
    use std::sync::Arc;

    fn packet(seq: u16, at: Instant, sample: u8) -> MediaPacket {
        let mut data = vec![0; 13];
        data[..2].copy_from_slice(&[0x80, 96]);
        data[2..4].copy_from_slice(&seq.to_be_bytes());
        data[12] = sample;
        MediaPacket {
            kind: StreamKind::Audio,
            data: Arc::new(data),
            at,
        }
    }

    fn delta(at: Instant) -> Frame {
        Frame {
            rtp_ts: 0,
            pts_us: 0,
            keyframe: false,
            annexb: Arc::default(),
            sample: Arc::default(),
            params: None,
            arrived: at,
            lost: 0,
        }
    }

    #[test]
    fn reserve_accounts_for_index_growth_and_warns_once() {
        let mut storage = Storage::default();
        let check = |s: &mut Storage, free| s.check(free, 20 * MIB, 0, Duration::ZERO);
        assert_eq!(check(&mut storage, None), Space::Enough);
        assert!(!storage.burst(35 * MIB));
        assert!(storage.burst(36 * MIB));
        assert_eq!(check(&mut storage, Some(257 * MIB)), Space::Enough);
        assert_eq!(check(&mut storage, Some(256 * MIB)), Space::Warn);
        assert_eq!(check(&mut storage, Some(128 * MIB)), Space::Enough);
        assert_eq!(check(&mut storage, Some(64 * MIB)), Space::Stop);
        assert_eq!(
            storage.check(Some(80 * MIB), 1000, 216_000, Duration::from_secs(3600)),
            Space::Stop
        );
        assert_eq!(
            Storage::default().check(Some(0), 0, 0, Duration::ZERO),
            Space::Stop
        );
    }

    #[tokio::test]
    async fn silent_recording_reports_progress_and_can_stop_before_a_pending_tick() {
        let (_tx, frames) = broadcast::channel(2);
        let (stop, done) = oneshot::channel();
        let mut input = Inputs::new(frames, None, done);
        input.started();
        input.progress.reset_immediately();
        let update = tokio::time::timeout(Duration::from_millis(500), input.next())
            .await
            .unwrap();
        assert!(
            matches!(update,Input::Progress(at, Sound::SilenceTo(pad)) if at.duration_since(pad)==BACKLOG)
        );
        input.progress.reset_immediately();
        stop.send(Instant::now()).unwrap();
        assert!(matches!(input.next().await, Input::End(_)));
    }

    #[test]
    fn recording_meter_tracks_actual_decoded_samples_and_ignores_padding() {
        let start = Instant::now();
        let mut track = Soundtrack::new(Delayed::default(), start);
        let sink = |_: &[u8], _: u32| Ok(());
        track.push(&packet(1, start, 32), sink).unwrap();
        assert!(!track.audible(start));
        let active = start + Duration::from_millis(10);
        track.push(&packet(2, active, 55), sink).unwrap();
        assert!(track.audible(active));
        let later = active + Duration::from_millis(1010);
        assert!(track.process(Sound::SilenceTo(later), sink).unwrap());
        assert!(!track.audible(later));
    }

    #[tokio::test]
    async fn arming_honors_cancel_and_expires_without_a_usable_picture() {
        let (tx, mut frames) = broadcast::channel(2);
        let (stop, mut done) = oneshot::channel();
        let mut incomplete = delta(Instant::now());
        incomplete.keyframe = true;
        tx.send(incomplete).unwrap();
        tx.send(delta(Instant::now())).unwrap();
        assert!(
            first_picture(&mut frames, &mut done, Duration::from_millis(5))
                .await
                .is_err()
        );
        tx.send(delta(Instant::now())).unwrap();
        stop.send(Instant::now()).unwrap();
        assert!(
            first_picture(&mut frames, &mut done, Duration::from_secs(1))
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(frames.len(), 1);
    }

    #[tokio::test]
    async fn stop_drains_only_the_original_queue_even_with_continuous_producers() {
        let (tx, frames) = broadcast::channel(2);
        let (audio, rx) = broadcast::channel(2);
        let (stop, done) = oneshot::channel();
        let mut input = Inputs::new(frames, Some(rx), done);
        let now = Instant::now();
        for i in 0..2 {
            tx.send(delta(now)).unwrap();
            audio.send(packet(i, now, 1)).unwrap();
        }
        stop.send(now).unwrap();
        for _ in 0..2 {
            let Input::Picture(f) = input.next().await else {
                panic!()
            };
            assert_eq!(f.arrived, now);
            tx.send(delta(now)).unwrap();
        }
        for _ in 0..2 {
            let Input::Sound(Sound::Packet(p)) = input.next().await else {
                panic!()
            };
            assert_eq!(p.at, now);
            audio.send(packet(3, now, 1)).unwrap();
        }
        assert!(matches!(input.next().await, Input::End(end) if end == now));
    }

    #[tokio::test]
    async fn stale_packets_and_lag_do_not_block_finalization() {
        let (_tx, frames) = broadcast::channel(2);
        let (audio, rx) = broadcast::channel(2);
        let (stop, done) = oneshot::channel();
        let mut input = Inputs::new(frames, Some(rx), done);
        let now = Instant::now();
        audio
            .send(packet(1, now - Duration::from_secs(1), 1))
            .unwrap();
        audio.send(packet(2, now, 1)).unwrap();
        assert!(matches!(input.next().await, Input::Sound(Sound::Packet(p)) if p.at == now));
        for i in 0..10 {
            audio.send(packet(i, now, 1)).unwrap();
        }
        drop(stop);
        assert!(matches!(input.next().await, Input::End(_)));
    }

    // Model the real encoder's two-block latency. Return a one-byte ID so
    // the test can also check decoded channel order and silence placement.
    #[derive(Default)]
    struct Delayed {
        blocks: Vec<[i16; 2048]>,
        next: usize,
        id: u8,
    }

    impl Codec for Delayed {
        fn decode(&mut self, payload: &[u8], pcm: &mut [i16; 960]) -> Result<()> {
            anyhow::ensure!(payload[0] != 0, "damaged");
            for pair in pcm.as_chunks_mut::<2>().0 {
                let left = i16::from(payload[0]);
                *pair = [left, -left];
            }
            Ok(())
        }

        fn encode(&mut self, pcm: &[i16; 2048]) -> Result<Option<&[u8]>> {
            self.blocks.push(*pcm);
            if self.blocks.len() <= 2 {
                Ok(None)
            } else {
                self.flush()
            }
        }

        fn flush(&mut self) -> Result<Option<&[u8]>> {
            if self.next == self.blocks.len() {
                return Ok(None);
            }
            self.next += 1;
            self.id = self.next as u8;
            Ok(Some(std::slice::from_ref(&self.id)))
        }
    }

    #[test]
    fn audio_starts_at_keyframe_accounts_for_wrap_loss_and_jitter_and_flushes() {
        let origin = Instant::now();
        let mut track = Soundtrack::new(Delayed::default(), origin);
        let mut out = Vec::new();
        let mut write = |bytes: &[u8], duration| {
            out.push((bytes[0], duration));
            Ok(())
        };
        assert!(
            track
                .push(&packet(1, origin - Duration::from_millis(1), 8), &mut write)
                .unwrap()
        );
        for (seq, ms, value) in [
            (65535, 10, 1),
            (0, 26, 2),
            (0, 27, 9),
            (65535, 28, 7),
            (2, 40, 3),
            (3, 50, 0),
            (4, 60, 4),
        ] {
            let p = packet(seq, origin + Duration::from_millis(ms), value);
            assert!(track.push(&p, &mut write).unwrap());
        }
        assert_eq!(track.filled, 3360);
        let samples: Vec<_> = track.codec.blocks.iter().flatten().copied().collect();
        for (i, value) in [0, 1, 2, 0, 3, 0].into_iter().enumerate() {
            assert!(
                samples[i * 960..(i + 1) * 960]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .all(|p| *p == [value, -value])
            );
        }
        assert!(
            track
                .finish(origin + Duration::from_millis(67), &mut write)
                .unwrap()
        );
        assert_eq!(out, [(1, 1024), (2, 1024), (3, 1024), (4, 144)]);
    }

    #[test]
    fn short_audio_is_padded_once_and_timestamp_discontinuities_are_bounded() {
        let now = Instant::now();
        let mut track = Soundtrack::new(Delayed::default(), now);
        let ignore = |_: &[u8], _: u32| Ok(());
        assert!(track.push(&packet(0, now, 1), ignore).unwrap());
        assert!(
            track
                .push(&packet(30000, now + Duration::from_millis(10), 1), ignore)
                .unwrap()
        );
        let mut durations = Vec::new();
        assert!(
            track
                .finish(now + Duration::from_millis(20), |_, n| {
                    durations.push(n);
                    Ok(())
                })
                .unwrap()
        );
        assert_eq!(durations, [960]);

        let mut track = Soundtrack::new(Delayed::default(), now);
        assert!(
            !track
                .push(&packet(1, now + Duration::from_secs(600), 1), ignore)
                .unwrap()
        );
        assert!(track.codec.blocks.is_empty());
    }

    #[test]
    fn long_pauses_and_sequence_resets_keep_the_soundtrack_in_sync() {
        let now = Instant::now();
        let mut track = Soundtrack::new(Delayed::default(), now);
        let mut ticks = 0;
        let mut write = |_: &[u8], n: u32| {
            ticks += n;
            Ok(())
        };
        for sec in 1..=16 {
            let at = now + Duration::from_secs(sec);
            assert!(
                track
                    .process(Sound::SilenceTo(at - BACKLOG), &mut write)
                    .unwrap()
            );
            if sec == 8 || sec == 16 {
                let p = packet(if sec == 8 { 50 } else { 2 }, at, 7);
                assert!(track.process(Sound::Packet(p), &mut write).unwrap());
                assert_eq!(track.filled, sec * RATE + INPUT);
            }
        }
        assert!(
            track
                .finish(now + Duration::from_secs(17), &mut write)
                .unwrap()
        );
        assert_eq!(u64::from(ticks), 17 * RATE);
    }

    #[test]
    fn codec_failure_disables_audio_but_output_failure_propagates() {
        let now = Instant::now();
        let mut track = Soundtrack::new(Delayed::default(), now);
        for seq in 0..10 {
            let p = packet(seq, now + Duration::from_millis(u64::from(seq) * 10), 0);
            assert_eq!(track.push(&p, |_, _| unreachable!()).unwrap(), seq < 9);
        }
        let mut track = Soundtrack::new(Delayed::default(), now);
        assert!(
            track
                .push(&packet(0, now, 1), |_, _| unreachable!())
                .unwrap()
        );
        assert!(
            track
                .finish(now + Duration::from_secs(1), |_, _| anyhow::bail!(
                    "disk full"
                ))
                .is_err()
        );
    }
}
