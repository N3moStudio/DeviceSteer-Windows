//! Local pairing advertisement. Being accepted into the daemon's queue
//! does not mean it actually sent an announcement on a network interface.
use super::{Diagnostic, PairEvent};
use anyhow::{Context, Result};
use mdns_sd::{DaemonEvent, ServiceDaemon, ServiceInfo};
use std::time::Duration;

struct Offer {
    daemon: ServiceDaemon,
    service: ServiceInfo,
}

impl Drop for Offer {
    fn drop(&mut self) {
        // Also run when the viewer cancels a pairing future. Explicit
        // withdrawal sends goodbye records for any cached host name.
        let _ = self.daemon.unregister(self.service.get_fullname());
        let _ = self.daemon.shutdown();
    }
}

#[derive(Default)]
struct Status {
    announced: bool,
    warned: bool,
}

impl Status {
    fn event(&mut self, event: DaemonEvent) -> Result<Option<PairEvent>> {
        match event {
            DaemonEvent::Announce(..) if !self.announced => {
                self.announced = true;
                Ok(Some(PairEvent::Advertising))
            }
            DaemonEvent::Error(_) => Err(Diagnostic::PairingUnavailable.into()),
            _ => Ok(None),
        }
    }
    fn check(&mut self) -> Option<PairEvent> {
        if self.announced || self.warned {
            return None;
        }
        self.warned = true;
        Some(PairEvent::NoAnnouncement)
    }
    fn timeout(&self) -> Diagnostic {
        if self.announced {
            Diagnostic::PairingNoReply
        } else {
            Diagnostic::PairingUnavailable
        }
    }
}

// Accept only one phone. Keep this exact service alive through the passcode
// prompt, setup code, verification and save. Sending an mDNS goodbye on TCP
// accept can cause iOS to dismiss pairing while the PC still displays the code.
pub(super) async fn serve<T, R>(
    service: ServiceInfo,
    accept: impl Future<Output = std::io::Result<T>>,
    timeout: Duration,
    events: &(impl Fn(PairEvent) + Send),
    finish: impl AsyncFnOnce(T) -> Result<R>,
) -> Result<R> {
    let unavailable = Diagnostic::PairingUnavailable;
    let offer = Offer {
        daemon: ServiceDaemon::new().context(unavailable)?,
        service,
    };
    offer
        .daemon
        .disable_interface(vec![
            mdns_sd::IfKind::LoopbackV4,
            mdns_sd::IfKind::LoopbackV6,
        ])
        .context(unavailable)?;
    offer.run(accept, timeout, events, finish).await
}

impl Offer {
    async fn run<T, R>(
        self,
        accept: impl Future<Output = std::io::Result<T>>,
        timeout: Duration,
        events: &(impl Fn(PairEvent) + Send),
        finish: impl AsyncFnOnce(T) -> Result<R>,
    ) -> Result<R> {
        let stream = self.wait(accept, timeout, events).await?;
        let result = finish(stream).await;
        drop(self);
        result
    }

    async fn wait<T>(
        &self,
        accept: impl Future<Output = std::io::Result<T>>,
        timeout: Duration,
        events: &(impl Fn(PairEvent) + Send),
    ) -> Result<T> {
        let unavailable = Diagnostic::PairingUnavailable;
        let mdns = &self.daemon;
        let monitor = mdns.monitor().context(unavailable)?;
        // Apple uses a service name longer than the RFC 6335 default.
        mdns.set_service_name_len_max(30).context(unavailable)?;
        mdns.register(self.service.clone()).context(unavailable)?;
        let mut state = Status::default();
        let deadline = tokio::time::sleep(timeout);
        let check = tokio::time::sleep(Duration::from_secs(6));
        let retry = tokio::time::sleep(Duration::from_secs(25));
        tokio::pin!(accept, deadline, check, retry);
        loop {
            tokio::select! {
                stream=&mut accept =>return stream.context(unavailable),
                _=&mut deadline =>return Err(state.timeout().into()),
                _=&mut check, if !state.announced && !state.warned => {
                    if let Some(e)=state.check(){events(e);}
                }
                _=&mut retry=>{
                    // Reuse the same offer if the first multicast was lost or the
                    // user switched networks while checking the iPhone settings.
                    mdns.register(self.service.clone()).context(unavailable)?;
                    retry.as_mut().reset(tokio::time::Instant::now()+Duration::from_secs(25));
                }
                event=monitor.recv_async()=>{
                    if let Some(e)=state.event(event.context(unavailable)?)?{events(e);}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_announcement_recovers_without_repeated_notices() {
        let mut status = Status::default();
        assert_eq!(status.timeout(), Diagnostic::PairingUnavailable);
        assert!(matches!(status.check(), Some(PairEvent::NoAnnouncement)));
        assert!(status.check().is_none());
        let announce = || DaemonEvent::Announce("offer".into(), "ignored".into());
        assert!(matches!(
            status.event(announce()).unwrap(),
            Some(PairEvent::Advertising)
        ));
        assert!(status.event(announce()).unwrap().is_none());
        assert_eq!(status.timeout(), Diagnostic::PairingNoReply);
    }
    #[test]
    fn local_announcement_is_distinct_from_a_phone_reply() {
        let mut status = Status::default();
        assert!(
            status
                .event(DaemonEvent::Respond("ignored".into()))
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            status
                .event(DaemonEvent::Announce("test".into(), "ignored".into()))
                .unwrap(),
            Some(PairEvent::Advertising)
        ));
        assert!(status.check().is_none());
        assert_eq!(status.timeout(), Diagnostic::PairingNoReply);
    }
}

#[cfg(test)]
mod loopback;
