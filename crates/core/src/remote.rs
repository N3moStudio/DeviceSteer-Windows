//! Devices on the local network that usbmuxd doesn't list: CoreDevice's own remote pairing over
//! `_remotepairing._tcp` (PITFALLS #50, #55).
//!
//! ```text
//! mDNS _remotepairing._tcp -> TCP -> RPPairing pair-verify (our stored pairing)
//!   -> createListener -> TCP to that port -> TLS-PSK -> CDTunnel
//!   -> userspace TCP stack -> RSD handshake -> the same services as over USB
//! ```
//!
//! A pairing is ours alone: Xcode's isn't readable, and usbmuxd's lockdown pair record is a
//! different thing. One is made per device, by [`pair`], and kept under the state directory.

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use idevice::{
    remote_pairing::{
        PAIRABLE_HOST_SERVICE_TYPE, PairableHost, PairableHostInfo, PeerDevice, RemotePairingClient, RpPairingFile,
        RpPairingSocket, connect_tls_psk_tunnel_native,
    },
    tcp::{adapter::Adapter, handle::AdapterHandle},
};
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;

use crate::ConnectionDiagnostic as Diagnostic;

mod directed;

/// The service a device on the network answers pairing and tunnel requests on.
const SERVICE: &str = "_remotepairing._tcp.local.";

/// The name this computer gives itself in pairing. The device shows it in its list of paired
/// computers.
const HOST_NAME: &str = "DeviceSteer";

/// How long [`browse`] listens for every device. Devices that are awake answer the first query
/// within a second; [`find`], which wants one, stops as soon as it answers (0.3 to 1.3 s were
/// seen, PITFALLS #63).
pub(crate) const BROWSE_WAIT: Duration = Duration::from_millis(2500);

/// One device's `_remotepairing._tcp` advert.
#[derive(Debug, Clone)]
pub(crate) struct Advert {
    /// The advert's `identifier`. It changes every few minutes (PITFALLS #55), so it names
    /// nothing for long; [`Advert::matches`] tells whose it is.
    pub identifier: String,
    /// Proof of who the device is for those holding its key: SipHash of `identifier` under the
    /// `altIRK` it gave us when we paired.
    pub auth_tag: String,
    /// Where it answers, IPv4 first.
    pub addrs: Vec<SocketAddr>,
}

impl Advert {
    /// An advert from its TXT record, or `None` when it lacks what a match needs.
    pub(crate) fn from_txt(txt: &HashMap<String, String>, mut addrs: Vec<SocketAddr>) -> Option<Self> {
        let identifier = txt.get("identifier").filter(|s| !s.is_empty())?.clone();
        let auth_tag = txt.get("authTag").filter(|s| !s.is_empty())?.clone();
        // IPv4 first: an IPv6 link-local address needs the right interface scope, which a host
        // with several interfaces (Wi-Fi plus Ethernet on one network) can get wrong.
        addrs.sort_by_key(|a| !a.is_ipv4());
        addrs.dedup();
        Some(Self { identifier, auth_tag, addrs })
    }

    /// Whether this advert is the device `pairing` was made with.
    pub(crate) fn matches(&self, pairing: &Pairing) -> bool {
        pairing
            .file
            .alt_irk()
            .is_some_and(|irk| PeerDevice::validate_auth_tag(irk, &self.identifier, &self.auth_tag))
    }
}

/// Every `_remotepairing._tcp` advert heard within `wait`, one per device.
///
/// Needs no Bonjour service: on Windows the system's own mDNS responder answers (PITFALLS #68),
/// elsewhere our own mDNS socket. A device that sleeps is answered for by a sleep proxy, which macOS's Bonjour caches but a fresh
/// query here may not hear; such a device shows up once it wakes (PITFALLS #55).
pub(crate) async fn browse(wait: Duration) -> Result<Vec<Advert>> {
    browse_until(wait, |_| false).await
}

/// The advert of the device `pairing` was made with, as soon as it is heard with an IPv4 address
/// (within `wait`; then with whatever addresses came).
pub(crate) async fn find(wait: Duration, pairing: &Pairing) -> Result<Option<Advert>> {
    // IPv4 because an IPv6 link-local address alone can fail to connect (see `Advert::from_txt`).
    let adverts = browse_until(wait, |a| a.matches(pairing) && a.addrs.iter().any(SocketAddr::is_ipv4)).await?;
    Ok(adverts.into_iter().find(|a| a.matches(pairing)))
}

/// [`browse`], stopping early at the first advert `done` accepts.
async fn browse_until(wait: Duration, done: impl Fn(&Advert) -> bool) -> Result<Vec<Advert>> {
    let mut answers = Answers::start().context(Diagnostic::WifiDiscoveryFailed)?;
    let mut out: Vec<Advert> = Vec::new();
    let end = tokio::time::Instant::now() + wait;
    while let Ok(answer) = tokio::time::timeout_at(end, answers.next()).await {
        let Some((txt, addrs)) = answer else {
            // A closed resolver is different from an ordinary browse deadline.
            answers.stop();
            if out.is_empty() {
                bail!(Diagnostic::WifiDiscoveryFailed);
            }
            return Ok(out);
        };
        if let Some(a) = Advert::from_txt(&txt, addrs) {
            // One device answers on every interface it shares with us, under one identifier.
            match out.iter_mut().find(|o| o.identifier == a.identifier) {
                Some(o) => {
                    o.addrs.extend(a.addrs);
                    o.addrs.sort_by_key(|a| !a.is_ipv4());
                    o.addrs.dedup();
                }
                None => out.push(a),
            }
            if out.iter().any(&done) {
                break;
            }
        }
    }
    answers.stop();
    Ok(out)
}

/// `_remotepairing._tcp` instances as they are resolved: TXT record and addresses.
///
/// Windows asks its own mDNS responder: an mDNS socket of ours there makes the firewall ask the
/// person to allow the program (PITFALLS #68). Elsewhere `mdns-sd` sends the queries itself.
#[cfg(windows)]
struct Answers(crate::dnssd::Browse);

#[cfg(windows)]
impl Answers {
    fn start() -> Result<Self> {
        Ok(Self(crate::dnssd::Browse::start(SERVICE)?))
    }

    async fn next(&mut self) -> Option<(HashMap<String, String>, Vec<SocketAddr>)> {
        self.0.next().await.map(|r| (r.txt, r.addrs))
    }

    fn stop(self) {}
}

#[cfg(not(windows))]
struct Answers {
    mdns: mdns_sd::ServiceDaemon,
    rx: mdns_sd::Receiver<mdns_sd::ServiceEvent>,
}

#[cfg(not(windows))]
impl Answers {
    fn start() -> Result<Self> {
        let mdns = mdns_sd::ServiceDaemon::new().context("could not start mDNS discovery")?;
        let rx = mdns.browse(SERVICE).context("could not start mDNS discovery")?;
        Ok(Self { mdns, rx })
    }

    async fn next(&mut self) -> Option<(HashMap<String, String>, Vec<SocketAddr>)> {
        loop {
            let mdns_sd::ServiceEvent::ServiceResolved(info) = self.rx.recv_async().await.ok()? else { continue };
            let txt = info.get_properties().iter().map(|p| (p.key().to_string(), p.val_str().to_string())).collect();
            let port = info.get_port();
            let addrs = info.get_addresses().iter().filter_map(|a| socket_addr(a, port)).collect();
            return Some((txt, addrs));
        }
    }

    fn stop(self) {
        let _ = self.mdns.shutdown();
    }
}

#[cfg(not(windows))]
fn socket_addr(a: &mdns_sd::ScopedIp, port: u16) -> Option<SocketAddr> {
    match a {
        mdns_sd::ScopedIp::V4(v4) => Some(SocketAddr::new(IpAddr::V4(*v4.addr()), port)),
        mdns_sd::ScopedIp::V6(v6) => Some(SocketAddr::V6(std::net::SocketAddrV6::new(*v6.addr(), port, 0, v6.scope_id().index))),
        _ => None,
    }
}

// ---------- the pairing store ----------

/// A pairing we made with one device, and what we last learned about it.
#[derive(Clone)]
pub(crate) struct Pairing {
    pub udid: String,
    pub file: RpPairingFile,
    pub about: About,
}

/// What the device told us, kept so a Wi-Fi device can be listed without opening a tunnel.
/// Personal data (the name): stays in the state directory, never logged.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct About {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_version: Option<String>,
}

fn store_dir() -> PathBuf {
    let d = crate::paths::state_dir().join("remote-pairing");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Whether `udid` is safe as a file name: UDIDs are hex digits and dashes.
fn valid_udid(udid: &str) -> bool {
    !udid.is_empty() && udid.len() <= 64 && udid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn usable(file: &RpPairingFile) -> bool {
    !file.identifier().trim().is_empty()
        && file.alt_irk().is_some_and(|irk| irk.len() == 16)
        && file.e_private_key.verifying_key() == file.e_public_key
}

fn read_about(path: &Path) -> About {
    std::fs::read(path.with_extension("json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Missing, unreadable, and a valid pairing whose phone is asleep are different states.
fn pairing_in(dir: &Path, udid: &str) -> Result<Option<Pairing>> {
    if !valid_udid(udid) {
        bail!("Invalid device identifier");
    }
    let path = dir.join(format!("{udid}.plist"));
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => bail!(Diagnostic::PairingUnreadable),
    };
    let file = RpPairingFile::from_bytes(&bytes).ok().filter(usable).context(Diagnostic::PairingUnreadable)?;
    Ok(Some(Pairing { udid: udid.to_owned(), file, about: read_about(&path) }))
}

pub(crate) fn pairing(udid: &str) -> Result<Option<Pairing>> {
    pairing_in(&store_dir(), udid)
}

/// Return usable records independently of unreadable ones. Never remove a failed read.
pub(crate) fn pairings() -> (Vec<Pairing>, bool) {
    pairings_in(&store_dir())
}

fn pairings_in(dir: &Path) -> (Vec<Pairing>, bool) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => return (Vec::new(), e.kind() != std::io::ErrorKind::NotFound),
    };
    let mut unreadable = false;
    let mut out = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else {
            unreadable = true;
            continue;
        };
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "plist") {
            continue;
        }
        let udid = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
        match pairing_in(dir, udid) {
            Ok(Some(p)) => out.push(p),
            Ok(None) => {} // Removed during enumeration.
            Err(_) => unreadable = true,
        }
    }
    out.sort_by(|a, b| a.udid.cmp(&b.udid));
    (out, unreadable)
}

fn save_in(dir: &Path, udid: &str, file: &RpPairingFile, about: &About) -> Result<()> {
    if !valid_udid(udid) || !usable(file) {
        bail!(Diagnostic::PairingIncomplete);
    }
    let path = dir.join(format!("{udid}.plist"));
    write_private(&path, &file.to_bytes()).context(Diagnostic::PairingWriteFailed)?;
    // The optional name/model cache must never turn an accepted code into a pairing failure.
    let _ = save_about(&path, about);
    Ok(())
}

fn save_about(path: &Path, about: &About) -> Result<()> {
    write_private(&path.with_extension("json"), &serde_json::to_vec_pretty(about)?)
}

/// Stage on the same volume. A failed write must never truncate a working pairing.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;

    let tmp = path.with_file_name(format!(".wifi-{}.tmp", uuid::Uuid::new_v4()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    if let Err(e) = result.and_then(|_| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(tmp);
        return Err(e.into());
    }
    Ok(())
}

/// Reconnecting updates the optional device description only. Never reserialize or
/// recreate the pairing itself, even if another process is pairing or forgetting it.
pub(crate) fn remember(udid: &str, fresh: About) {
    remember_in(&store_dir(), udid, fresh);
}

fn remember_in(dir: &Path, udid: &str, fresh: About) {
    if !valid_udid(udid) {
        return;
    }
    let path = dir.join(format!("{udid}.plist"));
    if !path.is_file() {
        return;
    }
    let old = read_about(&path);
    let mut a = old.clone();
    a.name = fresh.name.or(a.name.take());
    a.product_type = fresh.product_type.or(a.product_type.take());
    a.device_class = fresh.device_class.or(a.device_class.take());
    a.os_version = fresh.os_version.or(a.os_version.take());
    a.build_version = fresh.build_version.or(a.build_version.take());
    if a != old {
        let _ = save_about(&path, &a);
    }
}

/// Forgets the pairing with `udid`. The device keeps its side until the user removes it there.
pub(crate) fn forget(udid: &str) -> Result<bool> {
    if !valid_udid(udid) {
        bail!("not a UDID: {udid}");
    }
    let path = store_dir().join(format!("{udid}.plist"));
    let existed = path.exists();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("json"));
    Ok(existed)
}

/// The stored pairing each advert belongs to, as (advert, pairing). Adverts that match none are
/// returned apart.
pub(crate) fn match_adverts(adverts: Vec<Advert>, pairings: &[Pairing]) -> (Vec<(Advert, Pairing)>, Vec<Advert>) {
    let mut matched = Vec::new();
    let mut unmatched = Vec::new();
    for a in adverts {
        match pairings.iter().find(|p| a.matches(p)) {
            Some(p) => matched.push((a, p.clone())),
            None => unmatched.push(a),
        }
    }
    (matched, unmatched)
}

// ---------- the tunnel ----------

/// An open tunnel to a device over the network.
pub(crate) struct RemoteTunnel {
    pub adapter: AdapterHandle,
    pub rsd_port: u16,
    /// The pairing connection the tunnel was asked for on. The tunnel was seen to outlive it
    /// (PITFALLS #55); it is kept anyway for the tunnel's life, as nothing says the device won't
    /// tear down tunnels whose pairing connection is gone.
    _control: RemotePairingClient<RpPairingSocket<TcpStream>>,
}

/// A known phone did not advertise during discovery. Pair verification
/// and tunnel failures must remain separate so they can still be diagnosed.
#[derive(Debug)]
pub struct WifiUnanswered;

impl std::fmt::Display for WifiUnanswered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Wi-Fi connection unavailable. {}", Diagnostic::WifiUnanswered)
    }
}

impl std::error::Error for WifiUnanswered {}

/// The single response that ended an explicit reconnect wait. This contains no
/// pairing keys. Only the discovery code can construct it and it is consumed once.
pub struct WifiAnswer {
    udid: String,
    advert: Advert,
}

impl WifiAnswer {
    fn recheck(self, udid: &str, current: Option<Pairing>) -> Result<(Pairing, Advert)> {
        let p = current.context(Diagnostic::NoPairing)?;
        if self.udid != udid || p.udid != udid || !self.advert.matches(&p) {
            bail!(Diagnostic::IdentityMismatch);
        }
        Ok((p, self.advert))
    }
}

/// Capture the matching answer without connecting, so a sleeping phone only
/// needs to reply once. Never persist addresses or open a tunnel in the UI.
pub async fn wifi_answer(udid: &str, wait: Duration) -> Result<Option<WifiAnswer>> {
    let Some(p) = pairing(udid)? else { return Ok(None) };
    Ok(find(wait, &p).await?.map(|advert| WifiAnswer { udid: p.udid, advert }))
}

pub(crate) async fn open_answer(udid: &str, answer: WifiAnswer) -> Result<RemoteTunnel> {
    // Pairing may have been removed or replaced since the watch began.
    let (p, advert) = answer.recheck(udid, pairing(udid)?)?;
    open_verified(p, advert).await
}

/// Opens a tunnel to `udid` over the network with its stored pairing.
pub(crate) async fn open(udid: &str) -> Result<RemoteTunnel> {
    let pairing = pairing(udid)?.context(Diagnostic::NoPairing)?;
    let Some(advert) = find(BROWSE_WAIT, &pairing).await? else {
        return Err(WifiUnanswered.into());
    };

    open_verified(pairing, advert).await
}

/// Only an existing local pairing can be selected by a single-address query. Even a
/// valid response from another paired phone must not redirect a reconnect.
fn match_one(advert: &Advert, stored: Vec<Pairing>, expected: Option<&str>) -> Result<Pairing> {
    let mut matched = stored.into_iter().filter(|p| advert.matches(p));
    let p = matched.next().context(Diagnostic::IdentityMismatch)?;
    if matched.next().is_some() || expected.is_some_and(|id| p.udid != id) {
        bail!(Diagnostic::IdentityMismatch);
    }
    Ok(p)
}

pub(crate) async fn at_address(ip: std::net::Ipv4Addr, expected: Option<&str>) -> Result<(Pairing, Advert)> {
    let (stored, unreadable) = pairings();
    if unreadable && (stored.is_empty() || expected.is_some_and(|id| !stored.iter().any(|p| p.udid == id))) {
        bail!(Diagnostic::PairingUnreadable);
    }
    if stored.is_empty() {
        bail!(Diagnostic::NoPairing);
    }
    let advert = directed::discover(ip).await.context(Diagnostic::AddressFailed)?;
    let p = match_one(&advert, stored, expected)?;
    Ok((p, advert))
}

pub(crate) async fn open_at(ip: std::net::Ipv4Addr, udid: &str) -> Result<RemoteTunnel> {
    let (pairing, advert) = at_address(ip, Some(udid)).await?;
    open_verified(pairing, advert).await
}

fn verification_failure(error: &idevice::IdeviceError) -> Diagnostic {
    use idevice::remote_pairing::errors::RemotePairingError;
    match error {
        idevice::IdeviceError::RemotePairing(RemotePairingError::PairVerifyFailed) => Diagnostic::PairingRejected,
        idevice::IdeviceError::Socket(e) if e.kind() == std::io::ErrorKind::TimedOut => Diagnostic::WifiHandshakeTimeout,
        _ => Diagnostic::WifiInterrupted,
    }
}

async fn verify_step<T>(fut: impl Future<Output = Result<T, idevice::IdeviceError>>) -> Result<T> {
    match tokio::time::timeout(crate::STEP_TIMEOUT, fut).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(e)) => bail!(verification_failure(&e)),
        Err(_) => bail!(Diagnostic::WifiHandshakeTimeout),
    }
}

/// After pair verification, protect the diagnostic from tunnel library errors
/// that can carry addresses or data returned by the device.
pub(crate) async fn tunnel_step<T, E>(fut: impl Future<Output = Result<T, E>>) -> Result<T> {
    match tokio::time::timeout(crate::STEP_TIMEOUT, fut).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(_)) => bail!(Diagnostic::WifiTunnelFailed),
        Err(_) => bail!(Diagnostic::WifiTunnelTimeout),
    }
}

async fn open_verified(mut pairing: Pairing, advert: Advert) -> Result<RemoteTunnel> {
    let (stream, reachable) = connect_any(&advert.addrs).await?;
    let mut control = RemotePairingClient::new(RpPairingSocket::new(stream), HOST_NAME);
    verify_step(control.attempt_pair_verify()).await?;
    verify_step(control.validate_pairing(&mut pairing.file)).await?;
    let port = tunnel_step(control.create_tcp_listener()).await?;
    // The verified control connection already found a working interface.
    // Avoid waiting on a stale route twice, especially after laptop sleep.
    let routes = tunnel_routes(&advert.addrs, reachable, port);
    let (stream, _) = connect_any(&routes).await.map_err(|e| match e {
        Diagnostic::WifiReachTimeout => Diagnostic::WifiTunnelTimeout,
        _ => Diagnostic::WifiTunnelFailed,
    })?;
    let tunnel = tunnel_step(connect_tls_psk_tunnel_native(stream, control.encryption_key())).await?;
    let client: IpAddr = tunnel.info.client_address.parse().context(Diagnostic::WifiTunnelFailed)?;
    let server: IpAddr = tunnel.info.server_address.parse().context(Diagnostic::WifiTunnelFailed)?;
    let rsd_port = tunnel.info.server_rsd_port;
    let adapter = Adapter::new(Box::new(tunnel.into_inner()), client, server).to_async_handle();
    Ok(RemoteTunnel { adapter, rsd_port, _control: control })
}

fn tunnel_routes(addrs: &[SocketAddr], reachable: SocketAddr, port: u16) -> Vec<SocketAddr> {
    let mut routes = Vec::with_capacity(addrs.len());
    for mut addr in std::iter::once(reachable).chain(addrs.iter().copied()) {
        addr.set_port(port);
        if !routes.contains(&addr) {
            routes.push(addr);
        }
    }
    routes
}

/// Return the working address including its IPv6 interface scope.
async fn connect_any(addrs: &[SocketAddr]) -> Result<(TcpStream, SocketAddr), Diagnostic> {
    let mut timed_out = false;
    for &a in addrs {
        match tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(a)).await {
            Ok(Ok(s)) => {
                let _ = s.set_nodelay(true);
                return Ok((s, a));
            }
            Ok(Err(e)) => timed_out |= e.kind() == std::io::ErrorKind::TimedOut,
            Err(_) => timed_out = true,
        }
    }
    Err(if timed_out { Diagnostic::WifiReachTimeout } else { Diagnostic::WifiUnreachable })
}

// ---------- pairing ----------

/// How pairing is going, for the person doing it.
#[derive(Debug, Clone)]
pub(crate) enum PairEvent {
    /// This computer is offered on the network; the user picks it on the device.
    Advertising,
    /// A device connected and asks for the code; show it to the user, who types it on the device.
    Code(String),
}

/// Pairs with a device on the network, started from the device (iOS 27 and later; PITFALLS #56):
/// this computer offers itself as "DeviceSteer", the user picks it on the device and types the
/// code `events` receives. Returns the new device's UDID once the pairing is saved.
///
/// The device connects to us, so this listens on every interface: the one place DeviceSteer
/// accepts connections from the network. On Windows that makes the firewall ask, once per
/// executable, whether to allow it; a per-user install can't add the rule beforehand (PITFALLS #68).
pub(crate) async fn pair(wait: Duration, events: impl Fn(PairEvent) + Send) -> Result<String> {
    // One listener per family on the same port: `::` takes IPv4 too on macOS, but is IPv6-only
    // on Windows, where IPv4 connections were refused (PITFALLS #59).
    let v4 = tokio::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, 0))
        .await
        .context(Diagnostic::PairingUnavailable)?;
    let port = v4.local_addr().context(Diagnostic::PairingUnavailable)?.port();
    let v6 = match tokio::net::TcpListener::bind(std::net::SocketAddrV6::new(std::net::Ipv6Addr::UNSPECIFIED, port, 0, 0))
        .await
    {
        Ok(l) => Some(l),
        Err(e) => {
            tracing::debug!("no IPv6 listener for pairing: {e}");
            None
        }
    };
    let accept = async {
        match &v6 {
            Some(v6) => tokio::select! {
                r = v4.accept() => r,
                r = v6.accept() => r,
            },
            None => v4.accept().await,
        }
    };

    let mut file = RpPairingFile::generate(HOST_NAME);
    // `generate` derives the identifier from the name, which would make every DeviceSteer
    // computer the same one to the device.
    file.identifier = uuid::Uuid::new_v4().to_string().to_uppercase();
    let info = PairableHostInfo::generate(HOST_NAME, host_model());
    let sid = file.identifier.clone();

    let mdns = mdns_sd::ServiceDaemon::new().context(Diagnostic::PairingUnavailable)?;
    // The service type's name, `remotepairing-pairable-host`, is past mdns-sd's limit of 15
    // (RFC 6335's); with the default the daemon drops the registration and says nothing
    // (PITFALLS #59). 30 is the most it takes.
    mdns.set_service_name_len_max(30).context(Diagnostic::PairingUnavailable)?;
    // Loopback addresses in the advert only send the device to itself.
    let _ = mdns.disable_interface(vec![mdns_sd::IfKind::LoopbackV4, mdns_sd::IfKind::LoopbackV6]);
    let txt = info.mdns_txt_records(&sid);
    let props: Vec<(&str, &str)> = txt.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let host = format!("devicesteer-{}.local.", sid[..8].to_lowercase());
    let service = mdns_sd::ServiceInfo::new(PAIRABLE_HOST_SERVICE_TYPE, &sid, &host, "", port, &props[..])
        .context(Diagnostic::PairingUnavailable)?
        .enable_addr_auto();
    mdns.register(service).context(Diagnostic::PairingUnavailable)?;
    events(PairEvent::Advertising);

    let result = async {
        let (stream, _) = match tokio::time::timeout(wait, accept).await {
            Ok(r) => r.context(Diagnostic::PairingUnavailable)?,
            Err(_) => bail!(
                "no device asked to pair within {}s. On the device, pick \"{HOST_NAME}\" where it lists computers \
                 to pair with, then run `devicesteer setup wifi` again{FIREWALL_HINT}",
                wait.as_secs()
            ),
        };
        let mut host = PairableHost::new(RpPairingSocket::new_device(stream), info);
        let peer = tokio::time::timeout(wait, host.accept(&mut file, |code| async { events(PairEvent::Code(code)) }))
            .await
            .map_err(|_| Diagnostic::PairingFailed)?
            .map_err(|_| Diagnostic::PairingFailed)?;
        let about = About { name: Some(peer.name.clone()), product_type: Some(peer.model.clone()), ..About::default() };
        save_in(&store_dir(), &peer.remotepairing_udid, &file, &about)?;
        Ok(peer.remotepairing_udid)
    }
    .await;
    if let Ok(rx) = mdns.shutdown() {
        let _ = rx.recv_timeout(Duration::from_secs(1));
    }
    result
}

/// Added to the timeout when no device connected: on Windows a refused firewall prompt blocks the
/// device's connection without a word (PITFALLS #68).
#[cfg(windows)]
const FIREWALL_HINT: &str = ". If Windows asked whether to allow DeviceSteer on the network and it was not allowed, the \
    device can't connect: ask the user to allow it on private networks in Windows Security > Firewall & network \
    protection > Allow an app through firewall";
#[cfg(not(windows))]
const FIREWALL_HINT: &str = "";

/// What the device is told this computer is. iOS shows computers by a Mac model; on other
/// systems the generic Mac identifier stands in.
fn host_model() -> String {
    #[cfg(target_os = "macos")]
    if let Ok(o) = std::process::Command::new("sysctl").args(["-n", "hw.model"]).output() {
        let m = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if m.starts_with("Mac") || m.contains("Book") {
            return m;
        }
    }
    "Mac17,7".into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    fn txt(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn tunnel_prefers_verified_interface_and_keeps_distinct_scopes() {
        let stale = "192.0.2.7:123".parse().unwrap();
        let reachable = "[fe80::1%3]:123".parse().unwrap();
        let other = "[fe80::1%4]:123".parse().unwrap();
        let addresses = [stale, other, reachable, stale, "[fe80::1%3]:321".parse().unwrap()];
        let routes = tunnel_routes(&addresses, reachable, 9000);
        assert_eq!(routes, vec![
            "[fe80::1%3]:9000".parse::<SocketAddr>().unwrap(),
            "192.0.2.7:9000".parse().unwrap(),
            "[fe80::1%4]:9000".parse().unwrap(),
        ]);
    }

    #[test]
    fn advert_needs_identifier_and_tag() {
        let a: SocketAddr = "[fe80::1%1]:49152".parse().unwrap();
        let b: SocketAddr = "192.0.2.7:49152".parse().unwrap();
        let ad = Advert::from_txt(&txt(&[("identifier", "ID"), ("authTag", "AAAAAAAA"), ("ver", "26")]), vec![a, b])
            .unwrap();
        assert_eq!(ad.addrs, vec![b, a], "IPv4 first");
        assert!(Advert::from_txt(&txt(&[("identifier", "ID")]), vec![]).is_none());
        assert!(Advert::from_txt(&txt(&[("identifier", ""), ("authTag", "x")]), vec![]).is_none());
    }

    fn pairing_with(irk: [u8; 16], udid: &str) -> Pairing {
        let mut file = RpPairingFile::generate("test");
        file.alt_irk = Some(irk.to_vec());
        Pairing { udid: udid.into(), file, about: About::default() }
    }

    #[test]
    fn adverts_match_by_auth_tag() {
        let irk = [7u8; 16];
        let tag = base64::engine::general_purpose::STANDARD
            .encode(idevice::remote_pairing::compute_auth_tag(&irk, "11111111-2222-3333-4444-555555555555"));
        let ours = Advert { identifier: "11111111-2222-3333-4444-555555555555".into(), auth_tag: tag.clone(), addrs: vec![] };
        // Same tag, other identifier (it rotated, or someone copied the tag): no match.
        let moved = Advert { identifier: "99999999-2222-3333-4444-555555555555".into(), auth_tag: tag, addrs: vec![] };
        let pairings = vec![pairing_with([1u8; 16], "A"), pairing_with(irk, "B")];
        let (m, u) = match_adverts(vec![ours, moved], &pairings);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].1.udid, "B");
        assert_eq!(u.len(), 1);
        // A pairing without an altIRK matches nothing.
        let mut none = pairing_with(irk, "C");
        none.file.alt_irk = None;
        assert!(!m[0].0.matches(&none));
    }

    #[test]
    fn reconnect_requires_the_original_phone_and_current_matching_record() {
        let irk = [42u8; 16];
        let identifier = "11111111-2222-3333-4444-555555555555".to_owned();
        let auth_tag = base64::engine::general_purpose::STANDARD
            .encode(idevice::remote_pairing::compute_auth_tag(&irk, &identifier));
        let addr = "192.0.2.7:49152".parse().unwrap();
        let advert = Advert { identifier, auth_tag, addrs: vec![addr] };
        let reply = || WifiAnswer { udid: "A".into(), advert: advert.clone() };
        assert!(reply().recheck("A", None).is_err());
        assert!(reply().recheck("A", Some(pairing_with([23; 16], "A"))).is_err());
        assert!(reply().recheck("B", Some(pairing_with(irk, "B"))).is_err());
        assert!(reply().recheck("A", Some(pairing_with(irk, "B"))).is_err());
        let (p, seen) = reply().recheck("A", Some(pairing_with(irk, "A"))).unwrap();
        assert_eq!(p.udid, "A");
        assert_eq!(seen.addrs, [addr]);
    }

    #[test]
    fn private_address_requires_the_same_paired_device() {
        let irk = [3u8; 16];
        let identifier = "11111111-2222-3333-4444-555555555555".to_owned();
        let auth_tag = base64::engine::general_purpose::STANDARD
            .encode(idevice::remote_pairing::compute_auth_tag(&irk, &identifier));
        let a = Advert { identifier, auth_tag, addrs: vec![] };
        let ours = pairing_with(irk, "A");
        let other = pairing_with([2u8; 16], "B");
        let stored = vec![other.clone(), ours.clone()];
        assert_eq!(match_one(&a, stored.clone(), None).unwrap().udid, "A");
        assert_eq!(match_one(&a, stored.clone(), Some("A")).unwrap().udid, "A");
        assert!(match_one(&a, stored, Some("B")).is_err());
        assert!(match_one(&a, vec![other], None).is_err());
        assert!(match_one(&a, vec![ours.clone(), ours], None).is_err());
    }

    #[test]
    fn only_explicit_verification_rejection_suggests_pairing_again() {
        let refused = idevice::remote_pairing::errors::RemotePairingError::PairVerifyFailed.into();
        let reset = idevice::IdeviceError::Socket(std::io::ErrorKind::ConnectionReset.into());
        let unexpected = idevice::IdeviceError::UnexpectedResponse("private details".into());
        assert_eq!(verification_failure(&refused), Diagnostic::PairingRejected);
        assert!(verification_failure(&refused).advice().contains("Pair again"));
        for e in [reset, unexpected] {
            let msg = verification_failure(&e).to_string();
            assert!(msg.contains("still saved"));
            assert!(!msg.contains("Pair again"));
            assert!(!msg.contains("private details"));
        }
    }

    #[tokio::test]
    async fn connection_errors_keep_the_failed_stage_without_private_details() {
        let timeout = idevice::IdeviceError::Socket(std::io::ErrorKind::TimedOut.into());
        let err = verify_step(async { Err::<(), _>(timeout) }).await.unwrap_err();
        assert_eq!(Diagnostic::from_error(&err), Some(Diagnostic::WifiHandshakeTimeout));
        assert_eq!(connect_any(&[]).await.unwrap_err(), Diagnostic::WifiUnreachable);
        let err = tunnel_step(async { Err::<(), _>("private details") }).await.unwrap_err();
        assert_eq!(Diagnostic::from_error(&err), Some(Diagnostic::WifiTunnelFailed));
        assert!(!format!("{err:#}").contains("private details"));
    }

    #[test]
    fn discovery_diagnostics_preserve_wait_behavior_and_ignore_arbitrary_error_text() {
        let waiting = anyhow::Error::new(WifiUnanswered).context("while reconnecting");
        assert!(waiting.is::<WifiUnanswered>());
        assert_eq!(Diagnostic::from_error(&waiting), Some(Diagnostic::WifiUnanswered));
        let raw = anyhow::anyhow!("pairing rejected at 192.0.2.1 by private-device");
        assert_eq!(Diagnostic::from_error(&raw), None);
        let failure = raw.context(Diagnostic::WifiDiscoveryFailed).context("private details");
        let diagnostic = Diagnostic::from_error(&failure).unwrap();
        assert_eq!(diagnostic, Diagnostic::WifiDiscoveryFailed);
        for fragment in ["192.0.2.1", "private", "rejected", "Pair again"] {
            assert!(!diagnostic.to_string().contains(fragment));
        }
    }

    #[test]
    fn pairing_read_distinguishes_absent_invalid_and_usable_records() {
        let dir = std::env::temp_dir().join(format!("devicesteer-store-test-{}", uuid::Uuid::new_v4()));
        assert!(!pairings_in(&dir).1, "new profile");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(pairing_in(&dir, "phone").unwrap().is_none());
        assert!(pairing_in(&dir, "../phone").is_err());
        let p = pairing_with([7; 16], "phone");
        save_in(&dir, &p.udid, &p.file, &p.about).unwrap();
        let path = dir.join("phone.plist");
        let original = std::fs::read(&path).unwrap();
        let mut invalid = p.file.clone();
        invalid.alt_irk = Some(vec![1; 15]);
        assert!(save_in(&dir, &p.udid, &invalid, &p.about).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original, "incomplete replacement refused");
        invalid.alt_irk = p.file.alt_irk.clone();
        invalid.e_public_key = pairing_with([1; 16], "other").file.e_public_key;
        assert!(save_in(&dir, &p.udid, &invalid, &p.about).is_err());
        std::fs::write(dir.join("bad.plist"), invalid.to_bytes()).unwrap();
        let err = pairing_in(&dir, "bad").err().unwrap();
        assert_eq!(Diagnostic::from_error(&err), Some(Diagnostic::PairingUnreadable));
        assert!(pairings_in(&dir).1);
        assert!(dir.join("bad.plist").is_file());
        assert!(pairing_in(&dir, "phone").unwrap().is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reconnect_only_updates_the_description() {
        let dir = std::env::temp_dir().join(format!("devicesteer-store-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = pairing_with([4; 16], "phone");
        let before = About { product_type: Some("iPhone18,2".into()), ..About::default() };
        save_in(&dir, &p.udid, &p.file, &before).unwrap();
        let path = dir.join("phone.plist");
        // A prior version's plist may be encoded differently. It must survive byte-for-byte.
        let mut bytes = Vec::new();
        let record: plist::Dictionary = plist::from_bytes(&p.file.to_bytes()).unwrap();
        plist::to_writer_binary(&mut bytes, &record).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let fresh = About { os_version: Some("27.3".into()), ..About::default() };
        remember_in(&dir, &p.udid, fresh.clone());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        let (saved, unreadable) = pairings_in(&dir);
        assert!(!unreadable);
        assert_eq!(saved[0].about.product_type, before.product_type);
        assert_eq!(saved[0].about.os_version, fresh.os_version);
        std::fs::remove_file(&path).unwrap();
        remember_in(&dir, &p.udid, before);
        assert!(!path.exists(), "a reconnect must never recreate a forgotten pairing");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn metadata_write_failure_still_leaves_a_usable_pairing() {
        let dir = std::env::temp_dir().join(format!("devicesteer-store-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("phone.json")).unwrap();
        let p = pairing_with([8; 16], "phone");
        save_in(&dir, &p.udid, &p.file, &p.about).unwrap();
        let new = pairing_with([6; 16], "phone");
        save_in(&dir, &new.udid, &new.file, &new.about).unwrap();
        let (saved, unreadable) = pairings_in(&dir);
        assert!(!unreadable);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].file.alt_irk(), new.file.alt_irk());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "failed rename cleans up its temp file");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn store_round_trip() {
        let dir = std::env::temp_dir().join(format!("devicesteer-store-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = pairing_with([3u8; 16], "00008150-000A1B2C3D4E5F60");
        let about = About { product_type: Some("iPad16,3".into()), ..About::default() };
        save_in(&dir, &p.udid, &p.file, &about).unwrap();
        assert!(save_in(&dir, "../x", &p.file, &about).is_err(), "UDIDs become file names");
        std::fs::write(dir.join("junk.plist"), b"not a plist").unwrap();
        let (back, unreadable) = pairings_in(&dir);
        assert!(unreadable);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].udid, p.udid);
        assert_eq!(back[0].file.alt_irk(), p.file.alt_irk());
        assert_eq!(back[0].file.identifier, p.file.identifier);
        assert_eq!(back[0].about.product_type.as_deref(), Some("iPad16,3"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(format!("{}.plist", p.udid))).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
