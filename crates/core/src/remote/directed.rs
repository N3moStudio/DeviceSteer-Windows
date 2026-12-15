//! Best-effort RFC 6762 legacy unicast to one explicitly chosen private host.
//! Some iOS interfaces and VPNs discard these queries. No multicast fallback.
//! The caller must match the returned tag against its stored pairing before TCP.
use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
};

use anyhow::{Context, Result, ensure};
use tokio::net::UdpSocket;

use super::{Advert, BROWSE_WAIT, SERVICE};

const PTR: u16 = 12;
const TXT: u16 = 16;
const SRV: u16 = 33;
const MAX_REPLY: usize = 4096;

pub(super) fn allowed(ip: Ipv4Addr) -> bool {
    let [a, b, _, d] = ip.octets();
    (ip.is_private() || (a == 100 && (64..=127).contains(&b))) && !matches!(d, 0 | 255)
}

pub(crate) async fn discover(ip: Ipv4Addr) -> Result<Advert> {
    ensure!(allowed(ip), "Choose a single private LAN or VPN IPv4 host");
    tokio::time::timeout(BROWSE_WAIT, async {
        // An ephemeral source port requests a legacy unicast reply. A connected
        // socket only accepts replies from this exact IP and service port.
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
        socket.connect((ip, 5353)).await?;
        socket.set_ttl(255)?;
        query(&socket, ip).await
    })
    .await
    .context("No directed Wi-Fi pairing response. iOS or the network may block unicast discovery")?
}

async fn query(socket: &UdpSocket, ip: Ipv4Addr) -> Result<Advert> {
    let (instance, mut details) = ask(socket, &service(), PTR).await?;
    // DNS-SD may omit additional records. Follow only the returned instance
    // and never resolve an advertised hostname or use an advertised A/AAAA.
    for kind in [TXT, SRV] {
        if (kind == TXT && details.txt.is_none()) || (kind == SRV && details.port.is_none()) {
            let (_, more) = ask(socket, &instance, kind).await?;
            details.txt = details.txt.or(more.txt);
            details.port = details.port.or(more.port);
        }
    }
    details
        .advert(ip, &instance)
        .context("Incomplete Wi-Fi pairing advert")
}

// Keep label boundaries in wire format, including the terminating root label.
type Name = Vec<u8>;

fn service() -> Name {
    let mut name = Vec::new();
    for label in SERVICE.split('.') {
        name.push(label.len() as u8);
        name.extend_from_slice(label.as_bytes());
    }
    name
}

fn question(id: u16, name: &[u8], kind: u16) -> Vec<u8> {
    let mut message = vec![0; 12];
    message[..2].copy_from_slice(&id.to_be_bytes());
    message[5] = 1;
    message.extend_from_slice(name);
    message.extend_from_slice(&kind.to_be_bytes());
    message.extend_from_slice(&1u16.to_be_bytes()); // IN
    message
}

async fn ask(socket: &UdpSocket, name: &[u8], kind: u16) -> Result<(Name, Details)> {
    let id = (uuid::Uuid::new_v4().as_u128() as u16).max(1);
    socket.send(&question(id, name, kind)).await?;
    let mut data = vec![0; MAX_REPLY + 1];
    let len = socket.recv(&mut data).await?;
    reply(&data[..len], id, name, kind).context("Invalid directed Wi-Fi pairing response")
}

#[derive(Default)]
struct Details {
    txt: Option<HashMap<String, String>>,
    port: Option<u16>,
}

impl Details {
    fn advert(self, ip: Ipv4Addr, instance: &[u8]) -> Option<Advert> {
        let txt = self.txt?;
        let identifier = txt.get("identifier")?;
        // The rotating identifier is both the instance label and the exact
        // (case-sensitive) input to the pairing tag check in Advert::matches.
        let label = instance.get(1..1 + usize::from(*instance.first()?))?;
        if !label.eq_ignore_ascii_case(identifier.as_bytes()) {
            return None;
        }
        Advert::from_txt(&txt, vec![SocketAddr::from((ip, self.port?))])
    }
}

fn txt(mut data: &[u8]) -> Option<HashMap<String, String>> {
    let mut fields = HashMap::new();
    while let Some((&len, rest)) = data.split_first() {
        let item = rest.get(..usize::from(len))?;
        data = &rest[item.len()..];
        let Some(eq) = item.iter().position(|b| *b == b'=') else {
            continue;
        };
        for key in ["identifier", "authTag"] {
            if item[..eq].eq_ignore_ascii_case(key.as_bytes()) {
                let value = std::str::from_utf8(&item[eq + 1..]).ok()?;
                if value.is_empty()
                    || !value.bytes().all(|b| b.is_ascii_graphic())
                    || fields.insert(key.to_owned(), value.to_owned()).is_some()
                {
                    return None;
                }
            }
        }
    }
    Some(fields)
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    // Only earlier, validated label boundaries can be compression targets.
    // Expanding once avoids recursion, cycles and pointers into record data.
    suffixes: HashMap<usize, Name>,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let data = self.data.get(self.at..self.at.checked_add(len)?)?;
        self.at += len;
        Some(data)
    }

    fn word(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }

    fn name(&mut self) -> Option<Name> {
        let mut name = Vec::new();
        let mut labels = Vec::new();
        loop {
            labels.push((self.at, name.len()));
            let len = self.take(1)?[0];
            match len {
                0 => {
                    name.push(0);
                    break;
                }
                1..=63 => {
                    name.push(len);
                    name.extend_from_slice(self.take(usize::from(len))?);
                    if name.len() > 254 {
                        return None;
                    }
                }
                0xc0..=0xff => {
                    let offset = u16::from_be_bytes([len & 0x3f, self.take(1)?[0]]);
                    name.extend_from_slice(self.suffixes.get(&usize::from(offset))?);
                    break;
                }
                _ => return None,
            }
        }
        if name.len() > 255 {
            return None;
        }
        // Length octets are always < 64, so ASCII case folding leaves them intact.
        name.make_ascii_lowercase();
        for (offset, start) in labels {
            self.suffixes.insert(offset, name[start..].to_vec());
        }
        Some(name)
    }
}

fn reply(data: &[u8], id: u16, name: &[u8], kind: u16) -> Option<(Name, Details)> {
    if data.len() > MAX_REPLY {
        return None;
    }
    let mut r = Reader {
        data,
        at: 0,
        suffixes: HashMap::new(),
    };
    if r.word()? != id || !matches!(r.word()?, 0x8400 | 0x8000) {
        return None;
    }
    let questions = r.word()?;
    let answers = usize::from(r.word()?);
    let authorities = usize::from(r.word()?);
    let count = answers + authorities + usize::from(r.word()?);
    if answers == 0 || count > 64 || questions > 1 {
        return None;
    }
    if questions == 1 && (r.name()? != name || r.word()? != kind || r.word()? != 1) {
        return None;
    }
    let mut instance = (kind != PTR).then(|| name.to_vec());
    let mut details: HashMap<Name, Details> = HashMap::new();
    let mut answered = false;
    for n in 0..count {
        let owner = r.name()?;
        let rr = r.word()?;
        let class = r.word()?;
        let ttl = r.take(4)?;
        let len = usize::from(r.word()?);
        let end = r.at.checked_add(len)?;
        if (answers..answers + authorities).contains(&n) || class & 0x7fff != 1 || ttl == [0; 4] {
            r.take(len)?;
            continue;
        }
        let requested = n < answers && owner == name && rr == kind;
        answered |= requested;
        match rr {
            PTR => {
                let target = r.name()?;
                if requested {
                    let prefix = usize::from(*target.first()?);
                    if prefix == 0
                        || target.get(1 + prefix..)? != name
                        || instance.replace(target).is_some()
                    {
                        return None;
                    }
                }
            }
            TXT => {
                let fields = txt(r.take(len)?)?;
                if details
                    .entry(owner)
                    .or_default()
                    .txt
                    .replace(fields)
                    .is_some()
                {
                    return None;
                }
            }
            SRV => {
                r.take(4)?; // priority and weight
                let port = r.word()?;
                if port == 0
                    || r.name()?.len() <= 1
                    || details
                        .entry(owner)
                        .or_default()
                        .port
                        .replace(port)
                        .is_some()
                {
                    return None;
                }
            }
            _ => {
                r.take(len)?;
            }
        }
        if r.at != end {
            return None;
        }
    }
    if !answered || r.at != data.len() {
        return None;
    }
    let instance = instance?;
    let selected = details.remove(&instance).unwrap_or_default();
    Some((instance, selected))
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 3);
    const ID: u16 = 0x1234;
    const FIELDS: &[u8] = b"\x0eidentifier=AbC\x10authTag=AAAAAAAA";
    const PORT: &[u8] = b"\0\0\0\0\xc0\x01\x04host\x05local\0";

    fn response(name: &[u8], kind: u16) -> Vec<u8> {
        let mut msg = question(ID, name, kind);
        msg[2] = 0x84;
        msg[7] = 1;
        msg
    }

    fn record(msg: &mut Vec<u8>, owner: &[u8], kind: u16, data: &[u8]) -> usize {
        msg.extend_from_slice(owner);
        msg.extend_from_slice(&kind.to_be_bytes());
        msg.extend_from_slice(&[0x80, 1, 0, 0, 0, 10]);
        msg.extend_from_slice(&(data.len() as u16).to_be_bytes());
        let at = msg.len();
        msg.extend_from_slice(data);
        at
    }

    fn complete() -> (Vec<u8>, usize) {
        let mut msg = response(&service(), PTR);
        msg[11] = 3;
        let at = record(&mut msg, &[0xc0, 12], PTR, b"\x03abc\xc0\x0c");
        let owner = [0xc0, at as u8];
        record(&mut msg, &owner, TXT, FIELDS);
        record(&mut msg, &owner, SRV, PORT);
        record(&mut msg, &PORT[6..], 1, &[203, 0, 113, 2]);
        (msg, at)
    }

    #[tokio::test]
    async fn connected_socket_resolves_full_or_split_adverts() {
        for split in [false, true] {
            let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            client.connect(server.local_addr().unwrap()).await.unwrap();
            let responder = async {
                let instance = [b"\x03abc".as_slice(), &service()].concat();
                for kind in [PTR, TXT, SRV] {
                    let mut buf = [0; 512];
                    let (len, peer) = server.recv_from(&mut buf).await.unwrap();
                    let id = u16::from_be_bytes([buf[0], buf[1]]);
                    let name = if kind == PTR {
                        service()
                    } else {
                        instance.clone()
                    };
                    assert_eq!(&buf[..len], question(id, &name, kind));
                    let mut response = if split {
                        let mut reply = response(&name, kind);
                        let data = match kind {
                            PTR => instance.as_slice(),
                            TXT => FIELDS,
                            _ => PORT,
                        };
                        record(&mut reply, &[0xc0, 12], kind, data);
                        reply
                    } else {
                        complete().0
                    };
                    response[..2].copy_from_slice(&buf[..2]);
                    server.send_to(&response, peer).await.unwrap();
                    if !split {
                        break;
                    }
                }
            };
            let (found, ()) = tokio::time::timeout(BROWSE_WAIT, async {
                tokio::join!(query(&client, IP), responder)
            })
            .await
            .unwrap();
            let advert = found.unwrap();
            assert_eq!(advert.identifier, "AbC");
            assert_eq!(advert.addrs, vec![SocketAddr::from((IP, 49153))]);
        }
    }

    #[test]
    fn private_host_only() {
        for ip in [
            "10.0.0.1",
            "172.16.0.2",
            "172.31.255.254",
            "192.168.1.2",
            "100.64.0.1",
            "100.127.255.254",
        ] {
            assert!(allowed(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "0.0.0.0",
            "10.0.0.0",
            "172.15.0.1",
            "172.32.0.1",
            "192.168.1.255",
            "100.63.0.1",
            "100.128.0.1",
            "127.0.0.1",
            "169.254.1.1",
            "224.0.0.251",
            "203.0.113.1",
        ] {
            assert!(!allowed(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn compressed_reply_keeps_the_selected_address_and_exact_tag_input() {
        let (msg, _) = complete();
        assert_eq!(service(), b"\x0e_remotepairing\x04_tcp\x05local\0");
        assert_eq!(&msg[12 + service().len()..][..4], &[0, 12, 0, 1]);
        let (name, details) = reply(&msg, ID, &service(), PTR).unwrap();
        let ad = details.advert(IP, &name).unwrap();
        assert_eq!(ad.identifier, "AbC");
        assert_eq!(ad.auth_tag, "AAAAAAAA");
        assert_eq!(ad.addrs, vec![SocketAddr::from((IP, 49153))]);
    }

    #[test]
    fn resolve_only_the_pointed_instance() {
        let mut msg = response(&service(), PTR);
        msg[11] = 1;
        record(&mut msg, &[0xc0, 12], PTR, b"\x03abc\xc0\x0c");
        record(&mut msg, b"\x03xyz\xc0\x0c", SRV, PORT);
        let (name, details) = reply(&msg, ID, &service(), PTR).unwrap();
        assert!(details.port.is_none() && details.txt.is_none());
        let mut msg = response(&name, SRV);
        record(&mut msg, &[0xc0, 12], SRV, PORT);
        let (_, mut fields) = reply(&msg, ID, &name, SRV).unwrap();
        let mut msg = response(&name, TXT);
        record(&mut msg, &[0xc0, 12], TXT, FIELDS);
        fields.txt = reply(&msg, ID, &name, TXT).unwrap().1.txt;
        assert!(fields.advert(IP, &name).is_some());
        assert!(reply(&msg, ID, &name, SRV).is_none());
        let different = [b"\x03xyz".as_slice(), &service()].concat();
        assert!(reply(&msg, ID, &different, TXT).is_none());
        assert!(
            reply(&msg, ID, &name, TXT)
                .unwrap()
                .1
                .advert(IP, &different)
                .is_none()
        );
    }

    #[test]
    fn rejects_truncation_bad_headers_and_invalid_compression() {
        let (msg, at) = complete();
        for n in 0..msg.len() {
            assert!(reply(&msg[..n], ID, &service(), PTR).is_none(), "{n}");
        }
        assert!(reply(&msg, ID + 1, &service(), PTR).is_none());
        for (index, bad) in [
            (2, 0x86),
            (2, 0),
            (3, 3),
            (5, 2),
            (7, 255),
            (at - 1, 1),
            (at, 64),
            (at + 5, 0),
            (at + 5, 13),
            (at + 5, at as u8),
            (at + 5, 255),
        ] {
            let mut corrupt = msg.clone();
            corrupt[index] = bad;
            assert!(reply(&corrupt, ID, &service(), PTR).is_none(), "{index}");
        }
        assert!(txt(b"\x05abc").is_none());
        assert!(txt(&[FIELDS, FIELDS].concat()).is_none());
        let mut huge = vec![1u8; 256];
        huge.push(0);
        let mut reader = Reader {
            data: &huge,
            at: 0,
            suffixes: HashMap::new(),
        };
        assert!(reader.name().is_none());
    }
}
