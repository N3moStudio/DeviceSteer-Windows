//! Lock state from CoreDevice. Adapted from DeviceSteer beta 8, crates/core/src/lock.rs
//! (Sunghyun Kim, MIT, see LICENSE). Some iOS versions refuse this request.

use std::time::Duration;

use anyhow::Result;
use idevice::{RsdService, rsd::RsdHandshake, tcp::handle::AdapterHandle};

use crate::{coredevice::CoreDeviceError, display::DeviceInfoLink, step};

const FEATURE_LOCK_STATE: &str = "com.apple.coredevice.feature.getlockstate";
/// The device info service can go silent (PITFALLS #27). Bound connection setup too, so a stale
/// unlocked state can be replaced by Unknown even while the device is unreachable.
const ASK_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LockState {
    Locked,
    Unlocked,
    #[default]
    Unknown,
}

impl LockState {
    pub fn locked(self) -> Option<bool> {
        match self {
            Self::Locked => Some(true),
            Self::Unlocked => Some(false),
            Self::Unknown => None,
        }
    }
}

/// PasswordProtected only says whether a passcode is set. Never infer lock state from it.
fn parse(output: &plist::Value) -> LockState {
    let Some(d) = output.as_dictionary() else { return LockState::Unknown };
    match ["passcodeLocked", "locked"].iter().find_map(|k| d.get(k).and_then(plist::Value::as_boolean)) {
        Some(true) => LockState::Locked,
        Some(false) => LockState::Unlocked,
        None => LockState::Unknown,
    }
}

/// Asks whether the device is locked, on its own connection so the display poller can run independently.
pub struct LockProbe {
    adapter: AdapterHandle,
    rsd: RsdHandshake,
    link: Option<DeviceInfoLink>,
    unsupported: bool,
}

impl LockProbe {
    pub fn new(adapter: AdapterHandle, rsd: RsdHandshake) -> Self {
        Self { adapter, rsd, link: None, unsupported: false }
    }

    /// A device refusal disables further requests on this tunnel. A transport failure or timeout
    /// drops only this connection, so the next poll can retry.
    pub async fn ask(&mut self) -> LockState {
        if self.unsupported {
            return LockState::Unknown;
        }
        match tokio::time::timeout(ASK_TIMEOUT, self.query()).await {
            Ok(Ok(state)) => return state,
            Ok(Err(e)) if e.chain().any(|c| c.is::<CoreDeviceError>()) => {
                tracing::info!("device refused getlockstate: {e:#}");
                self.unsupported = true;
            }
            Ok(Err(e)) => tracing::debug!("lock state: {e:#}"),
            Err(_) => tracing::debug!("lock state: no answer within {ASK_TIMEOUT:?}"),
        }
        LockState::Unknown
    }

    async fn query(&mut self) -> Result<LockState> {
        let mut link = match self.link.take() {
            Some(link) => link,
            None => step("lock state connection", DeviceInfoLink::connect_rsd(&mut self.adapter, &mut self.rsd)).await?,
        };
        let output = link.invoke(FEATURE_LOCK_STATE, idevice::xpc::Dictionary::new(), None).await?;
        self.link = Some(link);
        Ok(parse(&output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(pairs: &[(&str, plist::Value)]) -> plist::Value {
        plist::Value::Dictionary(pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
    }

    #[test]
    fn reads_passcode_locked_then_locked() {
        assert_eq!(parse(&dict(&[("passcodeLocked", true.into())])), LockState::Locked);
        assert_eq!(parse(&dict(&[("locked", false.into())])), LockState::Unlocked);
        // passcodeLocked wins when both are there.
        assert_eq!(parse(&dict(&[("passcodeLocked", false.into()), ("locked", true.into())])), LockState::Unlocked);
    }

    #[test]
    fn anything_else_is_unknown() {
        assert_eq!(parse(&dict(&[])), LockState::Unknown);
        assert_eq!(parse(&dict(&[("PasswordProtected", true.into())])), LockState::Unknown);
        assert_eq!(parse(&dict(&[("locked", "yes".into())])), LockState::Unknown);
        assert_eq!(parse(&plist::Value::Boolean(true)), LockState::Unknown);
    }

    #[test]
    fn unknown_never_counts_as_unlocked() {
        assert_eq!(LockState::Locked.locked(), Some(true));
        assert_eq!(LockState::Unlocked.locked(), Some(false));
        assert_eq!(LockState::Unknown.locked(), None);
    }
}
