//! Device discovery through usbmuxd.

use anyhow::{Context, Result, bail};
use idevice::{
    IdeviceError,
    usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdConnection, UsbmuxdDevice},
};
use serde::Serialize;

use crate::{ConnectionDiagnostic, Discovery, STEP_TIMEOUT, setup::SetupStep, step};

/// How a device is reachable through usbmuxd.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    Usb,
    Wifi,
}

/// One device, merged across transports (a phone on USB with Wi-Fi sync on is listed twice by
/// usbmuxd).
#[derive(Debug, Clone, Serialize)]
pub struct DeviceInfo {
    pub udid: String,
    /// Every transport usbmuxd currently lists for this device, USB first.
    pub transports: Vec<Transport>,
    /// The user-visible device name. Personal data: don't log or commit it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Hardware model identifier, such as `iPhone17,1`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_type: Option<String>,
    /// What Apple calls the model, such as `iPhone 16 Pro Max`, when `product_type` is one the
    /// table in `models.rs` knows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_class: Option<String>,
    /// iOS / iPadOS version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_version: Option<String>,
    /// The first setup step the device still needs (`devicesteer setup status` says more). Absent
    /// when it is ready.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup: Option<SetupStep>,
    /// Why DeviceSteer can't work with this device (its OS is older than iOS 27), as a sentence to
    /// show. Such a device has no `setup`: no step would make it usable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unsupported: Option<String>,
    /// Why the device could not be read (connection dropped, lockdown failed). A device that is
    /// only waiting for setup has `setup` instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The oldest major OS version DeviceSteer works with. CoreDeviceProxy, RSD and RemoteXPC exist from
/// iOS 17, but before iOS 27 the device refuses the screen-sharing session that the live screen,
/// recording and touch input need (CoreDevice error 9021), and has no accessibility service for
/// `ui` (PITFALLS #65).
pub const MIN_OS_MAJOR: u32 = 27;

/// The major version in a lockdown `ProductVersion` such as `15.8.8`.
fn os_major(version: &str) -> Option<u32> {
    version.trim().split('.').next()?.parse().ok()
}

/// Why a device running `version` can't be used, or `None` when it can (or the version doesn't
/// parse: the later steps then say what is wrong). `device_class` is lockdown's `DeviceClass`, to
/// name the OS as the owner knows it.
///
/// The wording must not say "connection" or "tunnel": the daemon would take it for a dropped
/// connection and keep retrying (lib.rs `step`).
pub fn unsupported_reason(version: &str, device_class: Option<&str>) -> Option<String> {
    let major = os_major(version)?;
    if major >= MIN_OS_MAJOR {
        return None;
    }
    let os = if device_class == Some("iPad") { "iPadOS" } else { "iOS" };
    // Says why, not just "too old": iOS 17 to 26 look new enough and take the setup steps.
    Some(format!(
        "DeviceSteer needs {os} {MIN_OS_MAJOR} or later; this device runs {os} {}, which refuses screen sharing \
         and remote control",
        version.trim()
    ))
}

/// [`unsupported_reason`] for a device's lockdown values.
pub(crate) fn unsupported_in(values: &plist::Dictionary) -> Option<String> {
    let s = |k: &str| values.get(k).and_then(|v| v.as_string());
    unsupported_reason(s("ProductVersion")?, s("DeviceClass"))
}

pub(crate) fn transport_of(c: &Connection) -> Option<Transport> {
    match c {
        Connection::Usb => Some(Transport::Usb),
        Connection::Network(_) => Some(Transport::Wifi),
        Connection::Unknown(_) => None,
    }
}

pub(crate) fn mux_addr() -> UsbmuxdAddr {
    // `USBMUXD_SOCKET_ADDRESS` lets a remote or non-default usbmuxd be used; fall back to the
    // platform default (Unix socket on macOS/Linux, TCP 27015 on Windows).
    UsbmuxdAddr::from_env_var().unwrap_or_default()
}

/// The Microsoft Store page of Apple Devices, which brings Apple's usbmuxd to Windows.
pub const APPLE_DEVICES_STORE_URL: &str = "ms-windows-store://pdp/?ProductId=9NP83LWLPZ9K";

/// Nothing listens where usbmuxd should be: on Windows, Apple Devices (or iTunes) isn't
/// installed, or was never opened (PITFALLS #53). Callers find it with `downcast_ref` to list the
/// Wi-Fi-paired devices anyway and to show the viewer's setup card.
///
/// The message says "connection" so the daemon treats it as a connection failure (lib.rs `step`).
#[derive(Debug, Clone)]
pub struct UsbmuxdMissing {
    /// Where usbmuxd was looked for, such as `127.0.0.1:27015`.
    pub addr: String,
}

impl std::fmt::Display for UsbmuxdMissing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "usbmuxd connection failed: nothing answers at {}, so Apple's device support isn't running. Install \
             Apple Devices from the Microsoft Store ({APPLE_DEVICES_STORE_URL}) or iTunes, open it once and accept \
             its license (its usbmuxd starts only after that), then reconnect the device. Devices paired over Wi-Fi \
             work without it",
            self.addr
        )
    }
}

impl std::error::Error for UsbmuxdMissing {}

/// Whether connecting to usbmuxd failed because nothing listens there. Only a refused TCP
/// connection counts: a Unix socket that is missing is a macOS or Linux problem the Store advice
/// doesn't fix.
fn refused(addr: &UsbmuxdAddr, e: &IdeviceError) -> bool {
    matches!(addr, UsbmuxdAddr::TcpSocket(_))
        && matches!(e, IdeviceError::Socket(io) if io.kind() == std::io::ErrorKind::ConnectionRefused)
}

/// Connects to usbmuxd, as [`step`] would, but says what to install when it isn't there on Windows.
pub(crate) async fn mux_connect() -> Result<UsbmuxdConnection> {
    let addr = mux_addr();
    match tokio::time::timeout(STEP_TIMEOUT, addr.connect(0)).await {
        Ok(Ok(c)) => Ok(c),
        Ok(Err(e)) if cfg!(windows) && refused(&addr, &e) => {
            let addr = match &addr {
                UsbmuxdAddr::TcpSocket(a) => a.to_string(),
                #[allow(unreachable_patterns)]
                _ => String::new(),
            };
            Err(UsbmuxdMissing { addr }.into())
        }
        Ok(Err(e)) => bail!("usbmuxd connection failed (connection error: {e:?})"),
        Err(_) => bail!("usbmuxd connection timed out after {}s (connection stalled)", STEP_TIMEOUT.as_secs()),
    }
}

/// Raw usbmuxd entries, one per (device, transport).
pub(crate) async fn mux_devices() -> Result<Vec<UsbmuxdDevice>> {
    let mut mux = mux_connect().await?;
    step("usbmuxd device list", mux.get_devices()).await
}

/// What `devices` found.
#[derive(Debug, Clone, Serialize)]
pub struct DeviceList {
    pub devices: Vec<DeviceInfo>,
    /// Set when usbmuxd isn't there (Windows without Apple Devices or iTunes): what to install, as
    /// [`UsbmuxdMissing`] says it. `devices` then holds only the Wi-Fi-paired devices that answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usbmuxd_missing: Option<String>,
    /// Valid local DeviceSteer pairings, independent of the currently available transports.
    /// Do not expose offline phone identifiers in CLI output.
    #[serde(skip)]
    pub wifi_saved: Vec<String>,
    /// At least one local pairing could not be read. Existing files are left in place.
    #[serde(skip)]
    pub wifi_unreadable: bool,
    /// A failed lookup is distinct from a completed search with no answer.
    #[serde(skip)]
    pub discovery: Discovery,
}

/// Every device usbmuxd lists, with what lockdown says about it, and every device paired over
/// Wi-Fi that answers on the network (PITFALLS #50).
pub async fn list_devices() -> Result<DeviceList> {
    discover(false, |_| {}).await
}

/// The viewer can show a saved phone that hasn't answered yet. An empty transport
/// list explicitly means offline. Other callers still receive reachable devices only.
pub async fn viewer_devices() -> Result<DeviceList> {
    viewer_devices_with_cache(|_| {}).await
}

/// Publish the local inventory before either network probe starts. Only
/// metadata leaves the device layer. The caller can keep showing the list
/// while probing and even if the rest of the operation is cancelled.
pub async fn viewer_devices_with_cache(cached: impl FnOnce(DeviceList)) -> Result<DeviceList> {
    discover(true, cached).await
}

/// After explicit setup, check the next step for the selected phone. Ordinary
/// refreshes never open a tunnel. Keep the saved row even if this check stalls.
pub async fn viewer_devices_after_setup(udid: &str) -> Result<DeviceList> {
    viewer_devices_after_setup_with_cache(udid, |_| {}).await
}

pub async fn viewer_devices_after_setup_with_cache(udid: &str, cached: impl FnOnce(DeviceList)) -> Result<DeviceList> {
    let mut list = viewer_devices_with_cache(cached).await?;
    // USB devices have already been probed by list_mux_devices.
    if list.wifi_saved.iter().any(|id| id == udid)
        && let Some(phone) = list.devices.iter_mut().find(|d| d.udid == udid)
        && !phone.transports.contains(&Transport::Usb)
    {
        check_saved_setup(phone, crate::setup::status(Some(udid)), std::time::Duration::from_secs(8)).await;
    }
    Ok(list)
}

async fn check_saved_setup(
    phone: &mut DeviceInfo,
    probe: impl Future<Output = Result<crate::SetupStatus>>,
    wait: std::time::Duration,
) {
    if let Ok(Ok(status)) = tokio::time::timeout(wait, probe).await
        && status.udid == phone.udid
    {
        phone.setup = status.step;
        phone.unsupported = status.unsupported;
        phone.transports = status.transports;
        phone.error = None;
    }
}

/// Listen only for a matching saved Wi-Fi pairing. This never opens a tunnel.
pub async fn wait_for_wifi(udid: &str, wait: std::time::Duration) -> Result<bool> {
    Ok(crate::remote::wifi_answer(udid, wait).await?.is_some())
}

fn add_saved(list: &mut Vec<DeviceInfo>, saved: impl Iterator<Item = DeviceInfo>) {
    for mut info in saved {
        if !list.iter().any(|live| live.udid == info.udid) {
            info.transports.clear();
            list.push(info);
        }
    }
}

fn cached_inventory(stored: &[crate::remote::Pairing], wifi_unreadable: bool) -> DeviceList {
    let devices = stored.iter().map(|p| {
        let mut phone = remote_metadata(p.udid.clone(), p.about.clone());
        phone.transports.clear();
        phone
    }).collect();
    DeviceList {
        devices,
        wifi_saved: stored.iter().map(|p| p.udid.clone()).collect(),
        wifi_unreadable,
        usbmuxd_missing: None,
        discovery: Discovery::default(),
    }
}

async fn discover(viewer: bool, cached: impl FnOnce(DeviceList)) -> Result<DeviceList> {
    let (stored, wifi_unreadable) = crate::remote::pairings();
    if viewer && (!stored.is_empty() || wifi_unreadable) {
        cached(cached_inventory(&stored, wifi_unreadable));
    }
    // The network search runs while usbmuxd and lockdown are asked, and only when there is a
    // pairing it could find.
    let adverts = async {
        if stored.is_empty() {
            Ok(Vec::new())
        } else if viewer && stored.len() == 1 {
            // A reply from the only paired phone completes the search immediately.
            crate::remote::find(crate::remote::BROWSE_WAIT, &stored[0])
                .await
                .map(|answer| answer.into_iter().collect())
        } else {
            crate::remote::browse(crate::remote::BROWSE_WAIT).await
        }
    };
    let mux = async {
        if viewer && (!stored.is_empty() || wifi_unreadable) {
            // A stalled Apple Devices probe must not hide saved Wi-Fi phones indefinitely.
            tokio::time::timeout(STEP_TIMEOUT, list_mux_devices(viewer)).await?
        } else {
            list_mux_devices(viewer).await
        }
    };
    let (mut list, adverts) = tokio::join!(mux, adverts);
    let discovery = Discovery { wifi_failed: adverts.is_err(), usb_failed: list.is_err() };
    let (matched, _) = crate::remote::match_adverts(adverts.unwrap_or_default(), &stored);
    let mut usbmuxd_missing = None;
    if let Err(e) = &list {
        // No usbmuxd at all (Windows without Apple's device support): not a failure of the list,
        // which still has the Wi-Fi pairings; another usbmuxd failure is one unless they found
        // something.
        if let Some(m) = e.downcast_ref::<UsbmuxdMissing>() {
            usbmuxd_missing = Some(m.to_string());
            list = Ok(Vec::new());
        } else if !matched.is_empty() || (viewer && (!stored.is_empty() || wifi_unreadable)) {
            list = Ok(Vec::new());
        }
    }
    let mut list = list.context(ConnectionDiagnostic::UsbUnavailable)?;
    for (_, p) in matched {
        match list.iter_mut().find(|i| i.udid == p.udid) {
            Some(info) => {
                if !info.transports.contains(&Transport::Wifi) {
                    info.transports.push(Transport::Wifi);
                }
            }
            None => list.push(remote_info(p)),
        }
    }
    let wifi_saved = stored.iter().map(|p| p.udid.clone()).collect();
    if viewer {
        add_saved(&mut list, stored.into_iter().map(remote_info));
    }
    Ok(DeviceList {
        devices: list,
        usbmuxd_missing,
        wifi_saved,
        wifi_unreadable,
        discovery,
    })
}

/// A device reached only through our Wi-Fi pairing, described from what it said when we last
/// connected (its tunnel isn't opened just to list it).
pub(crate) fn remote_info(p: crate::remote::Pairing) -> DeviceInfo {
    remote_metadata(p.udid, p.about)
}

fn remote_metadata(udid: String, a: crate::remote::About) -> DeviceInfo {
    DeviceInfo {
        udid,
        transports: vec![Transport::Wifi],
        name: a.name,
        model_name: a.product_type.as_deref().and_then(crate::models::marketing_name).map(str::to_owned),
        product_type: a.product_type,
        device_class: a.device_class,
        unsupported: a.os_version.as_deref().and_then(|v| unsupported_reason(v, None)),
        os_version: a.os_version,
        build_version: a.build_version,
        setup: None,
        error: None,
    }
}

async fn list_mux_devices(viewer: bool) -> Result<Vec<DeviceInfo>> {
    let raw = mux_devices().await?;
    let mut out: Vec<(DeviceInfo, UsbmuxdDevice)> = Vec::new();
    for d in raw {
        let Some(t) = transport_of(&d.connection_type) else {
            continue;
        };
        match out.iter_mut().find(|(i, _)| i.udid == d.udid) {
            Some((info, best)) => {
                info.transports.push(t);
                info.transports.sort_by_key(|t| *t != Transport::Usb);
                if t == Transport::Usb {
                    *best = d;
                }
            }
            None => out.push((
                DeviceInfo {
                    udid: d.udid.clone(),
                    transports: vec![t],
                    name: None,
                    product_type: None,
                    model_name: None,
                    device_class: None,
                    os_version: None,
                    build_version: None,
                    setup: None,
                    unsupported: None,
                    error: None,
                },
                d,
            )),
        }
    }

    let mut list = Vec::with_capacity(out.len());
    for (mut info, dev) in out {
        let provider = dev.to_provider(mux_addr(), "devicesteer");
        match crate::setup::probe(&provider).await {
            Ok(p) => {
                info.setup = p.step();
                info.unsupported = p.unsupported.clone();
                let values = &p.values;
                let s = |k: &str| values.get(k).and_then(|v| v.as_string()).map(str::to_owned);
                info.name = s("DeviceName");
                info.product_type = s("ProductType");
                info.model_name = info.product_type.as_deref().and_then(crate::models::marketing_name).map(str::to_owned);
                info.device_class = s("DeviceClass");
                info.os_version = s("ProductVersion");
                info.build_version = s("BuildVersion");
            }
            Err(_) if viewer => {
                info.error = Some(ConnectionDiagnostic::mux_failure(info.transports.first().copied()).to_string());
            }
            Err(e) => info.error = Some(e.to_string()),
        }
        list.push(info);
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str) -> DeviceInfo {
        DeviceInfo {
            udid: id.into(),
            transports: vec![Transport::Wifi],
            name: None,
            product_type: None,
            model_name: None,
            device_class: None,
            os_version: None,
            build_version: None,
            setup: None,
            unsupported: None,
            error: None,
        }
    }

    #[test]
    fn early_inventory_includes_all_saved_phones_without_claiming_reachability() {
        let phones = ["first", "second"].map(|name| crate::remote::Pairing {
            udid: name.into(),
            file: idevice::remote_pairing::RpPairingFile::generate("offline-test"),
            about: crate::remote::About { name: Some(name.into()), ..Default::default() },
        });
        let preview = cached_inventory(&phones, true);
        assert!(preview.wifi_unreadable);
        assert_eq!(preview.wifi_saved, ["first", "second"]);
        assert_eq!(preview.devices.len(), 2);
        assert!(preview.devices.iter().all(|p| p.transports.is_empty()));
        assert_eq!(preview.devices[1].name.as_deref(), Some("second"));
    }

    #[tokio::test]
    async fn setup_failure_does_not_discard_a_saved_phone() {
        let mut phone = device("saved");
        phone.transports.clear();
        let failed = async { bail!("temporary connection failure") };
        check_saved_setup(&mut phone, failed, STEP_TIMEOUT).await;
        check_saved_setup(&mut phone, std::future::pending(), std::time::Duration::ZERO).await;
        assert_eq!(phone.udid, "saved");
        assert!(phone.transports.is_empty());
        assert!(phone.setup.is_none() && phone.error.is_none());
    }

    #[tokio::test]
    async fn setup_success_only_updates_the_selected_phone() {
        let mut phone = device("saved");
        phone.transports.clear();
        let status = |udid: &str, step: SetupStep| std::future::ready(Ok(crate::SetupStatus {
            udid: udid.to_owned(),
            transports: vec![Transport::Wifi],
            ready: false,
            unsupported: None,
            step: Some(step),
            steps: Vec::new(),
            next: String::new(),
        }));
        check_saved_setup(&mut phone, status("other", SetupStep::Trust), STEP_TIMEOUT).await;
        assert!(phone.transports.is_empty() && phone.setup.is_none());
        for step in [SetupStep::DeveloperMode, SetupStep::DiskImage] {
            check_saved_setup(&mut phone, status("saved", step), STEP_TIMEOUT).await;
            assert_eq!(phone.setup, Some(step));
            assert_eq!(phone.transports, [Transport::Wifi]);
        }
    }

    #[test]
    fn only_absent_saved_devices_are_listed_offline() {
        let mut online = vec![device("usb"), device("wifi")];
        online[0].transports = vec![Transport::Usb];
        let saved = ["wifi", "late", "usb", "late"].map(device);
        add_saved(&mut online, saved.into_iter());
        assert_eq!(online.len(), 3);
        assert_eq!(online[0].transports, [Transport::Usb]);
        assert_eq!(online[1].transports, [Transport::Wifi]);
        assert_eq!(online[2].udid, "late");
        assert!(online[2].transports.is_empty());
    }

    #[test]
    fn failed_discovery_and_no_reply_give_distinct_advice_for_the_selected_phone() {
        use ConnectionDiagnostic::*;
        let mut usb = device("cable");
        usb.transports = vec![Transport::Usb];
        let mut list = DeviceList {
            devices: vec![usb, device("online")],
            usbmuxd_missing: None,
            wifi_saved: vec!["offline".into(), "online".into()],
            wifi_unreadable: false,
            discovery: Discovery::default(),
        };
        add_saved(&mut list.devices, std::iter::once(device("offline")));
        assert_eq!(list.diagnostic(0), UsbFound);
        assert_eq!(list.diagnostic(1), WifiFound);
        assert_eq!(list.diagnostic(2), WifiUnanswered);
        list.discovery.wifi_failed = true;
        assert_eq!(list.diagnostic(0), UsbFound);
        assert_eq!(list.diagnostic(1), WifiFound);
        assert_eq!(list.diagnostic(2), WifiDiscoveryFailed);
        list.discovery.wifi_failed = false;
        list.wifi_saved.push("cable".into());
        assert_eq!(list.diagnostic(0), WifiSaved);
        list.devices[0].error = Some("private Apple driver message".into());
        assert_eq!(list.diagnostic(0), UsbConnectionFailed);
        assert!(!list.diagnostic(0).to_string().contains("private Apple"));
    }

    #[test]
    fn discovery_keeps_unreadable_records_distinct_from_missing_usb_support() {
        use ConnectionDiagnostic::*;
        let mut list = DeviceList {
            devices: Vec::new(),
            usbmuxd_missing: None,
            wifi_saved: Vec::new(),
            wifi_unreadable: false,
            discovery: Discovery::default(),
        };
        assert_eq!(list.diagnostic(0), NoDevice);
        list.discovery.usb_failed = true;
        assert_eq!(list.diagnostic(0), UsbUnavailable);
        list.wifi_unreadable = true;
        assert_eq!(list.diagnostic(0), PairingUnreadable);
        list.wifi_saved.push("offline-id".into());
        add_saved(&mut list.devices, std::iter::once(device("offline-id")));
        assert_eq!(list.diagnostic(0), WifiUnanswered);
        list.devices.clear();
        assert_eq!(serde_json::to_string(&list).unwrap(), r#"{"devices":[]}"#);
    }

    #[test]
    fn versions_below_27_are_unsupported() {
        assert_eq!(os_major("15.8.8"), Some(15));
        assert_eq!(os_major("17"), Some(17));
        assert_eq!(os_major("27.3"), Some(27));
        assert_eq!(os_major(""), None);
        assert_eq!(os_major("beta"), None);

        assert_eq!(
            unsupported_reason("15.8.8", Some("iPhone")).as_deref(),
            Some(
                "DeviceSteer needs iOS 27 or later; this device runs iOS 15.8.8, which refuses screen sharing and \
                 remote control"
            )
        );
        assert_eq!(
            unsupported_reason("17.7.11", Some("iPad")).as_deref(),
            Some(
                "DeviceSteer needs iPadOS 27 or later; this device runs iPadOS 17.7.11, which refuses screen \
                 sharing and remote control"
            )
        );
        assert!(unsupported_reason("26.1", None).is_some());
        assert!(unsupported_reason("27.0", Some("iPhone")).is_none());
        assert!(unsupported_reason("28.1", None).is_none());
        // Unreadable: not refused here.
        assert!(unsupported_reason("x.y", None).is_none());
    }

    #[test]
    fn reason_does_not_read_as_a_connection_failure() {
        for v in ["12.5.7", "17.7.11", "26.4"] {
            let r = unsupported_reason(v, None).unwrap();
            assert!(!r.contains("connection") && !r.contains("tunnel"));
        }
    }

    #[test]
    fn only_a_refused_tcp_connection_means_usbmuxd_is_missing() {
        let tcp = UsbmuxdAddr::TcpSocket("127.0.0.1:27015".parse().unwrap());
        let io = |k| IdeviceError::Socket(std::io::Error::from(k));
        assert!(refused(&tcp, &io(std::io::ErrorKind::ConnectionRefused)));
        assert!(!refused(&tcp, &io(std::io::ErrorKind::TimedOut)));
        assert!(!refused(&tcp, &io(std::io::ErrorKind::ConnectionReset)));
        #[cfg(unix)]
        assert!(!refused(
            &UsbmuxdAddr::UnixSocket("/var/run/usbmuxd".into()),
            &io(std::io::ErrorKind::ConnectionRefused)
        ));
    }

    #[test]
    fn missing_usbmuxd_reads_as_a_connection_failure_and_says_what_to_install() {
        let m = UsbmuxdMissing {
            addr: "127.0.0.1:27015".into(),
        }
        .to_string();
        assert!(m.contains("connection"));
        assert!(m.contains(APPLE_DEVICES_STORE_URL) && m.contains("iTunes") && m.contains("license"));
        // Callers find it through anyhow, after context is added too.
        let e = anyhow::Error::new(UsbmuxdMissing { addr: String::new() }).context("listing");
        assert!(e.downcast_ref::<UsbmuxdMissing>().is_some());
    }

    #[test]
    fn reason_comes_from_lockdown_values() {
        let values = plist::Dictionary::from_iter([
            ("ProductVersion".to_string(), plist::Value::String("15.8.8".into())),
            ("DeviceClass".to_string(), plist::Value::String("iPhone".into())),
        ]);
        assert!(unsupported_in(&values).unwrap().contains("runs iOS 15.8.8,"));
        let values = plist::Dictionary::from_iter([
            ("ProductVersion".to_string(), plist::Value::String("27.2.1".into())),
            ("DeviceClass".to_string(), plist::Value::String("iPad".into())),
        ]);
        assert!(unsupported_in(&values).is_none());
        assert!(unsupported_in(&plist::Dictionary::new()).is_none());
    }
}
