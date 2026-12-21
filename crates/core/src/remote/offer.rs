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
    retry: impl Future<Output = u32> + Send,
    finish: impl AsyncFnOnce(T) -> Result<R>,
) -> Result<R> {
    #[cfg(not(windows))]
    {
        drop(retry);
        start(service)?.run(accept, timeout, events, finish).await
    }
    #[cfg(windows)]
    {
        let mut accept = std::pin::pin!(accept);
        let interface = match start(service.clone()) {
            Ok(offer) => {
                let selected = select_retry(offer.wait(&mut accept, timeout, events), retry).await;
                match selected {
                    Ok(stream) => {
                        let result = finish(stream?).await;
                        drop(offer);
                        return result;
                    }
                    Err(index) => index,
                }
            }
            // A socket conflict on UDP 5353 need not prevent the OS
            // publisher from working. The original TCP socket is still open.
            Err(_) => 0,
        };
        let registered = tokio::time::timeout(
            Duration::from_secs(6),
            crate::dnssd::publish::start(&service, interface),
        )
        .await;
        if let Ok(Some(publication)) = registered {
            events(PairEvent::WindowsDiscovery(interface != 0));
            let stream = tokio::time::timeout(timeout, &mut accept)
                .await
                .context(Diagnostic::PairingNoReply)?
                .context(Diagnostic::PairingUnavailable)?;
            let result = finish(stream).await;
            drop(publication);
            return result;
        }
        events(PairEvent::WindowsUnavailable);
        // A Windows build may reject a nonstandard DNS-SD service type.
        // Retry via the original publisher on Wi-Fi alone when identified.
        let mut service = service;
        if interface != 0 {
            service.set_interfaces(vec![
                mdns_sd::IfKind::IndexV4(interface),
                mdns_sd::IfKind::IndexV6(interface),
            ]);
        }
        start(service)?.run(accept, timeout, events, finish).await
    }
}

// Prefer an already arriving iPhone over a simultaneous retry click.
// Once the phone is connected, nobody polls the retry channel again.
#[cfg(any(windows, test))]
async fn select_retry<T>(
    waiting: impl Future<Output = T>,
    retry: impl Future<Output = u32>,
) -> Result<T, u32> {
    tokio::select! {
        biased;
        result = waiting => Ok(result),
        index = retry => Err(index),
    }
}

fn start(service: ServiceInfo) -> Result<Offer> {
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
    Ok(offer)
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
        let retry = tokio::time::sleep(Duration::from_secs(8));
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
    #[tokio::test]
    async fn waiting_can_switch_publishers_but_a_phone_already_connecting_wins() {
        use std::future::{pending, ready};
        assert_eq!(select_retry(ready(42), ready(9)).await, Ok(42));
        assert_eq!(select_retry(pending::<i32>(), ready(9)).await, Err(9));
        assert_eq!(select_retry(ready(42), pending()).await, Ok(42));
    }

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
