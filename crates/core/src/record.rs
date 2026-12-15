//! The live screen as frames, and recordings of it to MP4.
//!
//! [`FrameStream`] turns a video [`MediaSession`]'s RTP packets into access units. The device sends
//! one keyframe when the stream starts and none after unless asked (PITFALLS #11), so a viewer
//! that joins late, or a lost packet, needs [`MediaSession::request_keyframe`].
//!
//! The track bookkeeping (first keyframe, durations from RTP timestamps) follows iphone-cli
//! `src/record/mod.rs`, MIT, see THIRD_PARTY_NOTICES.md.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use anyhow::{Context, Result, anyhow};
use serde::Serialize;
use tokio::sync::broadcast;

use crate::{
    Rotation,
    media::{MediaPacket, MediaSession, StreamKind},
    mp4::{Writer, seconds, ticks_between, ticks_from_micros},
    video::{Assembler, NAL_PPS, NAL_VPS, ParameterSets, RTP_CLOCK, nal_type},
};

/// One decoded-order frame of the screen video.
#[derive(Debug, Clone)]
pub struct Frame {
    /// RTP timestamp (24 kHz).
    pub rtp_ts: u32,
    /// Microseconds since the stream's first frame, from the RTP clock.
    pub pts_us: u64,
    pub keyframe: bool,
    /// Annex-B (start codes), parameter sets included on keyframes.
    pub annexb: Arc<Vec<u8>>,
    /// Length-prefixed NAL units without parameter sets (MP4 / WebCodecs "hvcC" layout).
    pub sample: Arc<Vec<u8>>,
    /// The stream's parameter sets, once a keyframe brought them.
    pub params: Option<Arc<ParameterSets>>,
    /// When the frame's first packet reached the host.
    pub arrived: Instant,
    /// Packets lost in the stream so far.
    pub lost: u64,
}

/// Assembles frames from a media session's video packets and broadcasts them.
pub struct FrameStream {
    frames: broadcast::Sender<Frame>,
    /// SSRC of the video RTP packets (0 until the first one), for keyframe requests.
    ssrc: Arc<std::sync::atomic::AtomicU32>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for FrameStream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FrameStream {
    pub fn start(media: &mut MediaSession) -> Self {
        Self::start_inner(media, false).0
    }

    /// The native viewer consumes only Annex B. Avoid packing a second MP4 copy of every
    /// picture. Subscribe before the producer can run, including on multithreaded runtimes.
    /// The unused Frame.sample field is empty in this mode.
    pub fn native(media: &mut MediaSession) -> (Self, broadcast::Receiver<Frame>) {
        Self::start_inner(media, true)
    }

    fn start_inner(media: &mut MediaSession, native: bool) -> (Self, broadcast::Receiver<Frame>) {
        let mut packets = media.subscribe();
        let (frames, rx) = broadcast::channel(if native { 64 } else { 256 });
        let empty = Arc::new(Vec::new());
        let tx = frames.clone();
        let ssrc = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let ssrc_w = ssrc.clone();
        let task = tokio::spawn(async move {
            let mut asm = Assembler::default();
            let mut params: Option<Arc<ParameterSets>> = None;
            let mut first_ts: Option<u32> = None;
            let mut arrival: Option<Instant> = None;
            loop {
                let p: MediaPacket = match packets.recv().await {
                    Ok(p) => p,
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!("frame assembler fell {n} packets behind");
                        continue;
                    }
                    Err(_) => break,
                };
                if p.kind != StreamKind::Video || idevice::core_device::is_rtcp(&p.data) {
                    continue;
                }
                if let Some(rtp) = idevice::core_device::RtpPacket::parse(&p.data) {
                    ssrc_w.store(rtp.ssrc, std::sync::atomic::Ordering::Relaxed);
                }
                arrival.get_or_insert(p.at);
                for au in asm.push(&p.data, 0) {
                    let arrived = arrival.take().unwrap_or(p.at);
                    if !au.has_picture() {
                        continue;
                    }
                    if au.is_keyframe()
                        && let Some(ps) = ParameterSets::from_keyframe(&au)
                        && params.as_deref() != Some(&ps)
                    {
                        params = Some(Arc::new(ps));
                    }
                    let first = *first_ts.get_or_insert(au.ts);
                    let ticks = au.ts.wrapping_sub(first);
                    let ticks = if ticks > u32::MAX / 2 { 0 } else { ticks };
                    let _ = tx.send(Frame {
                        rtp_ts: au.ts,
                        pts_us: u64::from(ticks) * 1_000_000 / u64::from(RTP_CLOCK),
                        keyframe: au.is_keyframe(),
                        annexb: Arc::new(au.annexb()),
                        sample: if native { empty.clone() } else { Arc::new(au.sample()) },
                        params: params.clone(),
                        arrived,
                        lost: asm.lost,
                    });
                }
            }
        });
        (Self { frames, ssrc, task }, rx)
    }

    /// The video's RTP SSRC, once a packet came: what [`MediaSession::request_keyframe`] names.
    pub fn ssrc(&self) -> Option<u32> {
        Some(self.ssrc.load(std::sync::atomic::Ordering::Relaxed)).filter(|s| *s != 0)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Frame> {
        self.frames.subscribe()
    }
}

/// What a finished recording reports.
#[derive(Debug, Clone, Serialize)]
pub struct RecordSummary {
    pub path: PathBuf,
    pub bytes: u64,
    pub frames: u64,
    pub keyframes: u64,
    pub seconds: f64,
    /// Frames per second over the recording (the device sends frames only when the screen changes).
    pub fps: f64,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub lost_packets: u64,
    /// How players turn the picture: the screen's rotation when the recording started.
    pub rotation: Rotation,
    /// Frames left out because the stream changed to another picture (a foldable switched
    /// panels, PITFALLS #47): an MP4 track has one set of parameter sets, so the recording ends
    /// where the panel changed.
    #[serde(skip_serializing_if = "is_zero")]
    pub frames_of_another_picture: u64,
}

/// Whether a frame's picture can go on in the track begun with `first`. Only the size counts: a
/// restart of the same panel's stream (PITFALLS #23, #28) goes on in the same track.
fn same_picture(first: Option<&ParameterSets>, now: Option<&ParameterSets>) -> bool {
    let size = |p: Option<&ParameterSets>| p.map(|p| (p.width, p.height));
    same_size(size(first), size(now))
}

fn same_size(first: Option<(u32, u32)>, now: Option<(u32, u32)>) -> bool {
    match (first, now) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// Only a recorder attached to a native viewer needs this conversion. AccessUnit::annexb
/// emits four-byte start codes and no AUD. HEVC escapes embedded start codes in NAL data.
fn native_sample(mut data: &[u8]) -> Result<Vec<u8>> {
    const START: &[u8] = &[0, 0, 0, 1];
    let mut sample = Vec::with_capacity(data.len());
    while !data.is_empty() {
        let payload = data.strip_prefix(START).context("missing HEVC start code")?;
        let end = payload.windows(START.len()).position(|w| w == START).unwrap_or(payload.len());
        let (nal, rest) = payload.split_at(end);
        anyhow::ensure!(nal.len() >= 2, "missing HEVC NAL header");
        if !(NAL_VPS..=NAL_PPS).contains(&nal_type(nal[0])) {
            sample.extend_from_slice(&u32::try_from(nal.len())?.to_be_bytes());
            sample.extend_from_slice(nal);
        }
        data = rest;
    }
    anyhow::ensure!(!sample.is_empty(), "empty HEVC sample");
    Ok(sample)
}

/// Writes HEVC video and optional stereo AAC-LC audio to an MP4 as they come.
pub struct Recorder {
    writer: Option<Writer>,
    params: Option<Arc<ParameterSets>>,
    last_ts: Option<u32>,
    first_ts: Option<u32>,
    frames: u64,
    keyframes: u64,
    lost_at_start: Option<u64>,
    lost: u64,
    turn: Rotation,
    other_picture: u64,
}

impl Recorder {
    pub fn create(path: &Path) -> Result<Self> {
        let writer = Writer::create(path).with_context(|| format!("could not create {}", path.display()))?;
        Ok(Self {
            writer: Some(writer),
            params: None,
            last_ts: None,
            first_ts: None,
            frames: 0,
            keyframes: 0,
            lost_at_start: None,
            lost: 0,
            turn: Rotation::R0,
            other_picture: 0,
        })
    }

    /// Plays the recording turned by `turn`. The picture is the panel in its native orientation
    /// whichever way the interface is turned (PITFALLS #27), so a recording of a landscape screen
    /// needs this to play upright. An MP4 track has one matrix: a turn during the recording plays
    /// sideways from there on.
    pub fn set_rotation(&mut self, turn: Rotation) {
        self.turn = turn;
    }

    /// Appends a frame. Frames before the first keyframe can't be decoded and are skipped.
    pub fn push(&mut self, f: &Frame) -> Result<()> {
        let Some(writer) = self.writer.as_mut() else { return Ok(()) };
        if self.params.is_none() {
            if !f.keyframe || f.params.is_none() {
                return Ok(());
            }
            self.params = f.params.clone();
            self.lost_at_start = Some(f.lost);
        }
        if !same_picture(self.params.as_deref(), f.params.as_deref()) {
            self.other_picture += 1;
            return Ok(());
        }
        if let Some(prev) = self.last_ts {
            writer.set_last_duration(ticks_between(prev, f.rtp_ts));
        }
        if f.sample.is_empty() {
            writer.append(&native_sample(&f.annexb)?, f.keyframe)?;
        } else {
            writer.append(&f.sample, f.keyframe)?;
        }
        self.last_ts = Some(f.rtp_ts);
        self.first_ts.get_or_insert(f.rtp_ts);
        self.frames += 1;
        self.keyframes += u64::from(f.keyframe);
        self.lost = f.lost - self.lost_at_start.unwrap_or(f.lost);
        Ok(())
    }

    /// Append one raw AAC-LC access unit (no ADTS header), with a duration
    /// in 48 kHz ticks. Audio starts at the first recorded video keyframe.
    /// The caller aligns the streams and supplies silence for any gaps.
    pub fn push_audio(&mut self, aac: &[u8], duration: u32) -> Result<()> {
        if self.frames > 0 && let Some(writer) = self.writer.as_mut() {
            writer.append_audio(aac, duration)?;
        }
        Ok(())
    }

    /// Header and accepted sample bytes, including buffered AAC. The final
    /// movie index is written on stop and only included in RecordSummary.
    pub fn bytes(&self) -> u64 {
        self.writer.as_ref().map_or(0, Writer::bytes)
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Writes the index and moves the file into place. The last frame lasts `tail` (the time from
    /// its arrival to the stop).
    pub fn finish(mut self, tail: std::time::Duration) -> Result<RecordSummary> {
        let mut writer = self.writer.take().expect("not finished yet");
        let Some(params) = self.params.clone() else {
            let path = writer.path().to_path_buf();
            writer.discard();
            return Err(anyhow!(
                "no keyframe arrived, so nothing was recorded to {} (the screen video did not start)",
                path.display()
            ));
        };
        writer.set_last_duration_if_unset(ticks_from_micros(tail.as_micros() as u64));
        let path = writer.path().to_path_buf();
        let total = writer.total_ticks();
        let bytes = writer.finish(&params, self.turn)?;
        let secs = seconds(total);
        Ok(RecordSummary {
            path,
            bytes,
            frames: self.frames,
            keyframes: self.keyframes,
            seconds: (secs * 1000.0).round() / 1000.0,
            fps: if secs > 0.0 { ((self.frames as f64 / secs) * 10.0).round() / 10.0 } else { 0.0 },
            width: params.width,
            height: params.height,
            codec: params.codec(),
            lost_packets: self.lost,
            rotation: self.turn,
            frames_of_another_picture: self.other_picture,
        })
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(w) = self.writer.take() {
            w.discard();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::tests::{keyframe_with, sps_nal};

    #[test]
    fn native_recording_matches_the_original_sample() {
        let mut au = keyframe_with(sps_nal(256, 128));
        au.nals.extend([vec![35 << 1, 1], vec![39 << 1, 1, 0, 0, 3, 1, 5], vec![2, 1, 7]]);
        assert_eq!(native_sample(&au.annexb()).unwrap(), au.sample());
        assert!(native_sample(&[0, 0, 0, 1]).is_err());
        assert!(native_sample(&[0, 0, 0, 1, 64, 1, 5]).is_err());
    }

    #[test]
    fn a_native_recording_finishes_with_a_nonempty_track() {
        let au = keyframe_with(sps_nal(320, 240));
        let path = std::env::temp_dir().join(format!("native-{}.mp4", uuid::Uuid::new_v4()));
        let mut writer = Recorder::create(&path).unwrap();
        let header = writer.bytes();
        // Early audio must not create a track before the first video keyframe.
        writer.push_audio(&[1, 2, 3], 1024).unwrap();
        assert_eq!(writer.bytes(), header);
        let mut frame = Frame {
            rtp_ts: 0,
            pts_us: 0,
            keyframe: true,
            annexb: Arc::new(au.annexb()),
            sample: Arc::default(),
            params: ParameterSets::from_keyframe(&au).map(Arc::new),
            arrived: Instant::now(),
            lost: 0,
        };
        writer.push(&frame).unwrap();
        assert!(writer.push_audio(&[], 1024).is_err());
        assert!(writer.push_audio(&[1], 0).is_err());
        frame.rtp_ts = RTP_CLOCK;
        frame.annexb = Arc::new(vec![0, 0, 0, 1, 2, 1, 9]);
        frame.keyframe = false;
        writer.push(&frame).unwrap();
        let accepted = writer.bytes();
        assert_eq!(accepted, header + au.sample().len() as u64 + 7);
        let summary = writer.finish(std::time::Duration::from_secs(1)).unwrap();
        assert!(summary.bytes > accepted);
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!((summary.frames, summary.keyframes, summary.seconds), (2, 1, 2.0));
        assert!(bytes.windows(4).any(|w| w == b"moov"));
        assert!(!bytes.windows(4).any(|w| w == b"mp4a"));
        let first = au.sample();
        assert!(bytes.windows(first.len()).any(|w| w == first));
        assert!(bytes.windows(7).any(|w| w == [0, 0, 0, 3, 2, 1, 9]));
    }

    #[test]
    fn a_track_goes_on_only_with_its_picture_size() {
        // A restart of the same panel's stream: the same size goes on in the track.
        assert!(same_size(Some((1408, 2016)), Some((1408, 2016))));
        // A foldable switched panels: the cover's stream has another size (PITFALLS #47).
        assert!(!same_size(Some((1408, 2016)), Some((1296, 1888))));
        assert!(same_size(Some((1408, 2016)), None));
    }
}
