//! Consent for one manual entry on one live viewer. No text buffer, serialization,
//! retries, or key values in window messages, UI state or diagnostic events.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Stage {
    #[default]
    Idle,
    Connecting,
    Ready,
    Sending,
    Sent,
    Stopped,
    Failed,
}

impl Stage {
    pub fn active(self) -> bool {
        matches!(self, Self::Connecting | Self::Ready | Self::Sending)
    }
}

const LIFETIME: Duration = Duration::from_secs(30);
const KEY_LIFETIME: Duration = Duration::from_secs(1);
const DELETE: u8 = 42;

struct Slot {
    until: Instant,
    cancelled: AtomicBool,
    pending: Mutex<Option<(u8, Instant)>>,
}

#[derive(Clone)]
pub struct Permit(Arc<Slot>);

impl Permit {
    pub fn new() -> Self {
        Self(Arc::new(Slot {
            until: Instant::now() + LIFETIME,
            cancelled: AtomicBool::new(false),
            pending: Mutex::new(None),
        }))
    }
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    pub fn until(&self) -> Instant {
        self.0.until
    }
    pub fn active(&self) -> bool {
        !self.0.cancelled.load(Ordering::Acquire) && Instant::now() < self.until()
    }
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
        self.0.pending.lock().unwrap().take();
    }
    // The worker queue holds a wake-up only. Cancellation clears even the
    // single pending usage while an asynchronous lock check is outstanding.
    pub fn put(&self, vk: usize) -> bool {
        let usage = match vk {
            0x30..=0x39 | 0x60..=0x69 => crate::layout::key_usage(vk).unwrap(),
            0x08 => DELETE,
            _ => return false,
        };
        let mut pending = self.0.pending.lock().unwrap();
        if !self.active() || pending.is_some() {
            return false;
        }
        *pending = Some((usage, Instant::now() + KEY_LIFETIME));
        true
    }
    pub fn take(&self, now: Instant) -> Option<u8> {
        let (key, expires) = self.0.pending.lock().unwrap().take()?;
        (self.active() && now < expires).then_some(key)
    }
}

// Only the length and progress are needed. Never send Enter or submit a retry.
pub struct Limit {
    target: u8,
    count: u8,
    corrections: u8,
}
impl Limit {
    pub fn new(target: u8) -> Option<Self> {
        matches!(target, 4 | 6).then_some(Self {
            target,
            count: 0,
            corrections: 0,
        })
    }
    pub fn accept(&mut self, usage: u8) -> Option<bool> {
        if self.count >= self.target {
            return None;
        }
        match usage {
            30..=39 => self.count += 1,
            DELETE if self.count > 0 && self.corrections < self.target => {
                self.count -= 1;
                self.corrections += 1;
            }
            _ => return None,
        }
        Some(self.count == self.target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_plain_numeric_keys_and_backspace() {
        let p = Permit::new();
        for vk in 0..=255 {
            assert_eq!(p.put(vk), matches!(vk, 0x30..=0x39 | 0x60..=0x69 | 8));
            let usage = p.take(Instant::now());
            if let Some(n) = usage {
                assert!(matches!(n, 30..=39 | DELETE));
            }
            assert!(p.take(Instant::now()).is_none());
        }
        for offset in 0..10 {
            assert!(p.put(0x30 + offset));
            let row = p.take(Instant::now());
            assert!(p.put(0x60 + offset));
            assert_eq!(row, p.take(Instant::now()));
        }
    }
    #[test]
    fn no_queue_replay_or_reuse_after_cancellation() {
        let p = Permit::new();
        let worker = p.clone();
        assert!(p.same(&worker));
        assert!(!p.same(&Permit::new()));
        assert!(p.put(0x30));
        assert!(!p.put(0x31));
        assert!(worker.take(Instant::now() + KEY_LIFETIME).is_none());
        assert!(worker.take(Instant::now()).is_none());
        assert!(p.put(0x30));
        p.cancel();
        assert!(!worker.active());
        assert!(worker.take(Instant::now()).is_none());
        assert!(!worker.put(0x31));
    }
    #[test]
    fn stops_at_selected_length_and_bounds_corrections() {
        for target in 0..=10 {
            let Some(mut limit) = Limit::new(target) else {
                assert!(!matches!(target, 4 | 6));
                continue;
            };
            assert_eq!(limit.accept(DELETE), None);
            assert_eq!(limit.accept(40), None);
            for _ in 0..target {
                assert_eq!(limit.accept(30), Some(false));
                assert_eq!(limit.accept(DELETE), Some(false));
            }
            for n in 1..=target {
                assert_eq!(limit.accept(39), Some(n == target));
                assert_eq!(limit.accept(DELETE), None);
            }
            assert_eq!(limit.accept(30), None);
        }
    }
}
