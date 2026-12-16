//! Exercises the real publisher and a separate browser on an isolated mDNS
//! port. No Apple service type, device data or pairing credentials are used.
use super::*;
use mdns_sd::{IfKind, ServiceEvent};
use tokio::{sync::oneshot, time::timeout};

fn local() -> ServiceDaemon {
    let daemon = ServiceDaemon::new_with_port(56884).unwrap();
    daemon.disable_interface(IfKind::All).unwrap();
    daemon.enable_interface(IfKind::LoopbackV4).unwrap();
    daemon.set_service_name_len_max(30).unwrap();
    daemon
}

#[derive(Debug, Clone, Copy)]
enum End {
    Success,
    Failure,
    Cancel,
}

#[tokio::test]
#[ignore = "requires IPv4 multicast on loopback"]
async fn stays_visible_during_code_entry() {
    for end in [End::Success, End::Failure, End::Cancel] {
        timeout(Duration::from_secs(20), attempt(end))
            .await
            .expect("pairing test stalled");
    }
}

async fn attempt(end: End) {
    let ty = "_ds-pair-test._tcp.local.";
    let observer = local();
    let changes = observer.browse(ty).unwrap();
    let name = format!("test-{end:?}-{}", std::process::id());
    let service = ServiceInfo::new(ty, &name, "test.local.", "127.0.0.1", 54999, None).unwrap();
    let full = service.get_fullname().to_owned();
    let offer = Offer {
        daemon: local(),
        service,
    };
    let (accept, connected) = oneshot::channel();
    let (display, code) = oneshot::channel();
    let (complete, verify) = oneshot::channel();
    let removed = async {
        while let Ok(event) = changes.recv_async().await {
            if let ServiceEvent::ServiceRemoved(_, n) = event
                && n.eq_ignore_ascii_case(&full)
            {
                return;
            }
        }
        panic!("browser stopped")
    };
    tokio::pin!(removed);
    {
        let pairing = offer.run(
            async {
                connected.await.unwrap();
                Ok(())
            },
            Duration::from_secs(12),
            &|_| {},
            async |()| {
                display.send(()).unwrap();
                verify.await.unwrap();
                anyhow::ensure!(matches!(end, End::Success), "simulated pairing failure");
                Ok(())
            },
        );
        tokio::pin!(pairing);
        let phone = async {
            loop {
                if let ServiceEvent::ServiceFound(_, n) = changes.recv_async().await.unwrap()
                    && n.eq_ignore_ascii_case(&full)
                {
                    break;
                }
            }
            accept.send(()).unwrap();
            code.await.unwrap();
            // A goodbye can take a second to evict the service from cache.
            assert!(
                timeout(Duration::from_secs(3), &mut removed).await.is_err(),
                "withdrew the service before code verification"
            );
        };
        tokio::select! {
            r = &mut pairing => panic!("pairing ended during code entry: {r:?}"),
            () = phone => {}
        }
        if !matches!(end, End::Cancel) {
            complete.send(()).unwrap();
            assert_eq!(pairing.await.is_ok(), matches!(end, End::Success));
        }
    }
    timeout(Duration::from_secs(6), removed)
        .await
        .expect("did not withdraw the pairing service");
    let _ = observer.shutdown();
}
