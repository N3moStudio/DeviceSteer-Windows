//! A small trailing window built from existing video frame arrivals. No clock
//! synchronization, network probes, packet copies or periodic timers.

use crate::{Frame, video::RTP_CLOCK};
use std::time::{Duration, Instant};

/// Inbound video, measured before the viewer applies its own frame limit.
/// Frame spacing is independent of round-trip latency and audio buffering.
#[derive(Debug, Clone, Copy)]
pub struct StreamQuality {
    /// Assembled video frames per second in this window.
    pub fps: f32,
    /// Missing RTP sequence numbers seen by the assembler, including any
    /// local receive overruns. Counts packets, not frames or percentages.
    pub lost: u64,
    /// Mean absolute difference between observed and RTP frame intervals.
    pub jitter_ms: Option<f32>,
    pub window_secs: f32,
}

#[derive(Clone, Copy, Default)]
struct Bucket {
    elapsed: Duration,
    frames: u32,
    lost: u64,
    deviation_ms: f64,
    intervals: u32,
}

#[derive(Clone, Copy)]
struct Arrival {
    at: Instant,
    timestamp: u32,
    lost: u64,
}

/// Emit at most once per second while frames arrive. Keep four completed
/// intervals and discard old history when the phone stops sending changes.
#[derive(Default)]
pub struct QualityMeter {
    previous: Option<Arrival>,
    active: Bucket,
    history: [Bucket; 4],
}

impl QualityMeter {
    pub fn observe(&mut self, frame: &Frame) -> Option<StreamQuality> {
        self.push(Arrival {
            at: frame.arrived,
            timestamp: frame.rtp_ts,
            lost: frame.lost,
        })
    }

    fn push(&mut self, next: Arrival) -> Option<StreamQuality> {
        let prior = self.previous.replace(next)?;
        let elapsed = next.at.saturating_duration_since(prior.at);
        // A quiet screen or a fresh packet counter invalidates the old window.
        if elapsed > Duration::from_secs(2) || next.at < prior.at || next.lost < prior.lost {
            self.active = Bucket::default();
            self.history.fill(Bucket::default());
            return None;
        }

        let current = &mut self.active;
        current.frames += 1;
        current.elapsed += elapsed;
        current.lost += next.lost - prior.lost;
        let ticks = next.timestamp.wrapping_sub(prior.timestamp);
        if (1..=2 * RTP_CLOCK).contains(&ticks) {
            let sender_secs = f64::from(ticks) / f64::from(RTP_CLOCK);
            current.deviation_ms += 1000. * (elapsed.as_secs_f64() - sender_secs).abs();
            current.intervals += 1;
        }
        if current.elapsed < Duration::from_secs(1) {
            return None;
        }
        self.history.rotate_left(1);
        self.history[3] = std::mem::take(current);
        let mut total = Bucket::default();
        for b in self.history {
            total.frames += b.frames;
            total.elapsed += b.elapsed;
            total.lost += b.lost;
            total.deviation_ms += b.deviation_ms;
            total.intervals += b.intervals;
        }
        let window_secs = total.elapsed.as_secs_f32();
        Some(StreamQuality {
            fps: total.frames as f32 / window_secs,
            lost: total.lost,
            jitter_ms: (total.intervals != 0)
                .then(|| (total.deviation_ms / f64::from(total.intervals)) as f32),
            window_secs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_expire_after_four_windows_and_sender_timestamps_wrap() {
        let mut meter = QualityMeter::default();
        let start = Instant::now();
        let mut samples = 0;
        for i in 0..=250u32 {
            let frame = Arrival {
                at: start + Duration::from_millis(20 * u64::from(i)),
                timestamp: (u32::MAX - 650).wrapping_add(i * 480),
                lost: if i < 10 { 10 } else { 13 },
            };
            if let Some(q) = meter.push(frame) {
                samples += 1;
                assert_eq!(q.fps, 50.);
                assert_eq!(q.window_secs, (samples as f32).min(4.));
                assert_eq!(q.lost, if i <= 200 { 3 } else { 0 });
                assert_eq!(q.jitter_ms, Some(0.));
            }
        }
        assert_eq!(samples, 5);
    }

    #[test]
    fn pacing_changes_are_compared_with_rtp_and_idle_resets_history() {
        let mut meter = QualityMeter::default();
        let start = Instant::now();
        let frame = |ms, timestamp| Arrival {
            at: start + Duration::from_millis(ms),
            timestamp,
            lost: 0,
        };
        assert!(meter.push(frame(0, 0)).is_none());
        assert!(meter.push(frame(510, 12000)).is_none());
        let q = meter.push(frame(1000, 24000)).unwrap();
        assert_eq!(q.jitter_ms, Some(10.));
        assert!(meter.push(frame(9000, 0)).is_none());
        let q = meter.push(frame(10000, 0)).unwrap();
        assert_eq!(q.jitter_ms, None);
        assert_eq!(q.fps, 1.);
        assert_eq!(q.window_secs, 1.);
    }
}
