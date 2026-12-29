//! Runs on the existing viewer task. No listener or extra probe outside a
//! user-initiated attempt. A failed handoff never forwards input to a new link.
use super::*;
use crate::passcode::{Limit, Permit, Stage};

struct Attempt {
    permit: Permit,
    limit: Limit,
    probe: ds::LockProbe,
}

#[derive(Default)]
pub(super) struct Entry(Option<Attempt>);

impl Entry {
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.0.as_ref().map(|a| a.permit.until())
    }

    pub(super) async fn finish(
        &mut self,
        c: &mut Controller,
        notify: &Notify,
        stage: Stage,
    ) -> Result<()> {
        if let Some(a) = self.0.take() {
            a.permit.cancel();
            notify(Event::Passcode(a.permit, stage));
            // Abort the session on uncertain keyboard state, without surfacing
            // any report or transport error containing user input.
            if !matches!(timeout(Duration::from_secs(2), detach(c)).await, Ok(Ok(()))) {
                bail!("Could not detach the keyboard");
            }
        }
        Ok(())
    }

    pub(super) async fn begin(
        &mut self,
        c: &mut Controller,
        notify: &Notify,
        permit: Permit,
        length: u8,
        allowed: bool,
    ) -> Result<()> {
        self.finish(c, notify, Stage::Stopped).await?;
        let Some(limit) = Limit::new(length).filter(|_| allowed && permit.active()) else {
            permit.cancel();
            notify(Event::Passcode(permit, Stage::Stopped));
            return Ok(());
        };
        let mut probe = ds::LockProbe::new(c.session.adapter().clone(), c.session.rsd().clone());
        if probe.ask().await.locked() != Some(true) || !permit.active() {
            permit.cancel();
            notify(Event::Passcode(permit, Stage::Failed));
            return Ok(());
        }
        self.0 = Some(Attempt {
            permit: permit.clone(),
            limit,
            probe,
        });
        if !matches!(
            timeout(Duration::from_secs(4), c.set_keyboard(true)).await,
            Ok(Ok(()))
        ) || c.keyboard_state() != (true, true)
            || !permit.active()
        {
            return self.finish(c, notify, Stage::Failed).await;
        }
        notify(Event::Passcode(permit, Stage::Ready));
        Ok(())
    }

    pub(super) async fn stroke(
        &mut self,
        c: &mut Controller,
        notify: &Notify,
        permit: Permit,
        allowed: bool,
    ) -> Result<()> {
        let Some(a) = self.0.as_mut().filter(|a| a.permit.same(&permit)) else {
            permit.cancel();
            notify(Event::Passcode(permit, Stage::Stopped));
            return Ok(());
        };
        // Do all waits before taking the usage. Focus loss, timeout or an
        // unlock while waiting must discard it, even with a stalled Wi-Fi link.
        if !allowed
            || !permit.active()
            || c.keyboard_state() != (true, true)
            || a.probe.ask().await.locked() != Some(true)
        {
            return self.finish(c, notify, Stage::Stopped).await;
        }
        let Some(usage) = permit.take(Instant::now()) else {
            return self.finish(c, notify, Stage::Stopped).await;
        };
        let Some(last) = a.limit.accept(usage) else {
            return self.finish(c, notify, Stage::Stopped).await;
        };
        if !permit.active() {
            return self.finish(c, notify, Stage::Stopped).await;
        }
        if !matches!(
            timeout(Duration::from_secs(1), c.tap_attached_key(usage)).await,
            Ok(Ok(()))
        ) {
            return self.finish(c, notify, Stage::Failed).await;
        }
        if last {
            self.finish(c, notify, Stage::Sent).await
        } else if !permit.active() {
            self.finish(c, notify, Stage::Stopped).await
        } else {
            notify(Event::Passcode(permit, Stage::Ready));
            Ok(())
        }
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        if let Some(a) = self.0.take() {
            a.permit.cancel();
        }
    }
}
