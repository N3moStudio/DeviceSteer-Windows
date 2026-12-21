//! A user-requested hint from the local IPv4 configuration. The gateway is
//! not proof of the peer's identity. It must still pass normal pair verification.
use std::{mem::MaybeUninit, net::Ipv4Addr};
use windows::Win32::{
    Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR},
    NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
    Networking::WinSock::{AF_INET, IpDadStatePreferred, SOCKADDR_IN, SOCKET_ADDRESS},
};

pub(super) fn suggestion() -> Option<Ipv4Addr> {
    adapters(|s| s.gateway())
}

// Prefer the single active 802.11 adapter over a VPN or virtual switch.
// Zero asks Windows to select interfaces on Ethernet or ambiguous setups.
pub(crate) fn wifi_index() -> u32 {
    adapters(|s| s.wifi_index()).unwrap_or(0)
}

fn adapters<T>(read: impl FnOnce(Snapshot<'_>) -> Option<T>) -> Option<T> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER
        | GAA_FLAG_SKIP_FRIENDLY_NAME;
    // Windows recommends 15 KiB initially. Bound both allocations and retries
    // if an interface changes during enumeration. No DNS or socket operations.
    let mut bytes = 15_u32 * 1024;
    for _ in 0..3 {
        if !(size_of::<IP_ADAPTER_ADDRESSES_LH>()..=1024 * 1024).contains(&(bytes as usize)) {
            return None;
        }
        let mut storage = vec![MaybeUninit::new(0_u64); (bytes as usize).div_ceil(8)];
        let head = storage.as_mut_ptr().cast();
        // The allocation has the required eight-byte alignment and lives
        // until all the linked records have been consumed.
        let status =
            unsafe { GetAdaptersAddresses(AF_INET.0.into(), flags, None, Some(head), &mut bytes) };
        if status == NO_ERROR.0 {
            return read(Snapshot(&storage));
        }
        if status != ERROR_BUFFER_OVERFLOW.0 {
            return None;
        }
    }
    None
}

struct Snapshot<'a>(&'a [MaybeUninit<u64>]);
impl Snapshot<'_> {
    // Only called for plain Win32 records. Never dereference a pointer
    // returned by the OS directly. Derive it from the checked allocation.
    unsafe fn read<T: Copy>(&self, ptr: *const T, len: usize) -> Option<T> {
        let base = self.0.as_ptr().cast::<u8>();
        let start = ptr.addr().checked_sub(base.addr())?;
        if len < size_of::<T>() || start.checked_add(len)? > size_of_val(self.0) {
            return None;
        }
        Some(unsafe { base.add(start).cast::<T>().read_unaligned() })
    }
    // The three IP_ADAPTER_* records used here start with a DWORD Length.
    unsafe fn node<T: Copy>(&self, ptr: *const T) -> Option<T> {
        let length = unsafe { self.read(ptr.cast::<u32>(), 4)? };
        unsafe { self.read(ptr, length as usize) }
    }
    fn address(&self, s: SOCKET_ADDRESS) -> Option<Ipv4Addr> {
        let ip: SOCKADDR_IN =
            unsafe { self.read(s.lpSockaddr.cast(), s.iSockaddrLength.try_into().ok()?)? };
        if ip.sin_family != AF_INET {
            return None;
        }
        // The four bytes of in_addr in memory are already in network order.
        Some(Ipv4Addr::from(
            unsafe { ip.sin_addr.S_un.S_addr }.to_ne_bytes(),
        ))
    }
    fn wifi_index(&self) -> Option<u32> {
        let mut next = self.0.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let mut wifi = None;
        for _ in 0..512 {
            if next.is_null() {
                return wifi;
            }
            let card = unsafe { self.node(next)? };
            if card.IfType == IF_TYPE_IEEE80211
                && card.OperStatus == IfOperStatusUp
                && !card.FirstUnicastAddress.is_null()
            {
                if wifi.is_some() {
                    return None;
                }
                // The checked IP_ADAPTER_ADDRESSES_LH version includes IfIndex.
                wifi = Some(unsafe { card.Anonymous1.Anonymous.IfIndex });
            }
            next = card.Next;
        }
        None
    }

    fn gateway(&self) -> Option<Ipv4Addr> {
        let mut ptr = self.0.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let mut locals = Vec::new();
        let mut result = None;
        // Cap all list walks, including malformed lists with cycles.
        let mut budget = 2048_usize;
        while !ptr.is_null() {
            budget = budget.checked_sub(1)?;
            let card = unsafe { self.node(ptr)? };
            ptr = card.Next;
            let wifi = card.IfType == IF_TYPE_IEEE80211 && card.OperStatus == IfOperStatusUp;
            let mut peer = None;
            if wifi {
                if result.is_some() {
                    return None;
                }
                let route = unsafe { self.node(card.FirstGatewayAddress)? };
                if !route.Next.is_null() {
                    return None;
                }
                peer = Some(self.address(route.Address)?);
            }
            let mut addr = card.FirstUnicastAddress;
            let mut on_link = false;
            while !addr.is_null() {
                budget = budget.checked_sub(1)?;
                let row = unsafe { self.node(addr)? };
                addr = row.Next;
                let ip = self.address(row.Address)?;
                locals.push(ip);
                if let Some(candidate) = peer {
                    on_link |= row.DadState == IpDadStatePreferred
                        && valid(ip, candidate, row.OnLinkPrefixLength);
                }
            }
            if wifi {
                if !on_link {
                    return None;
                }
                result = peer;
            }
        }
        result.filter(|ip| !locals.contains(ip))
    }
}

fn valid(local: Ipv4Addr, peer: Ipv4Addr, prefix: u8) -> bool {
    if !local.is_private()
        || !peer.is_private()
        || local == peer
        || matches!(peer.octets()[3], 0 | 255)
        || !(1..=30).contains(&prefix)
    {
        return false;
    }
    let host = u32::MAX >> prefix;
    let a = u32::from(local);
    let b = u32::from(peer);
    (a & !host) == (b & !host) && [a, b].iter().all(|ip| (1..host).contains(&(ip & host)))
}

#[cfg(test)]
mod tests {
    use super::*;
    const PHONE: Ipv4Addr = Ipv4Addr::new(172, 20, 10, 1);
    const LAPTOP: Ipv4Addr = Ipv4Addr::new(172, 20, 10, 2);

    #[test]
    fn requires_a_distinct_private_host_on_the_same_subnet() {
        assert!(valid(LAPTOP, PHONE, 28));
        for prefix in [0, 31, 32, 255] {
            assert!(!valid(LAPTOP, PHONE, prefix));
        }
        for address in [
            "172.20.10.2",
            "172.20.10.0",
            "172.20.10.15",
            "172.20.10.17",
            "127.0.0.1",
            "169.254.10.1",
            "100.65.0.1",
            "224.0.0.1",
            "203.0.113.2",
        ] {
            assert!(!valid(LAPTOP, address.parse().unwrap(), 28));
        }
    }

    #[derive(Default)]
    #[repr(C)]
    struct Fixture {
        card: IP_ADAPTER_ADDRESSES_LH,
        other: IP_ADAPTER_ADDRESSES_LH,
        route: IP_ADAPTER_GATEWAY_ADDRESS_LH,
        local: IP_ADAPTER_UNICAST_ADDRESS_LH,
        alias: IP_ADAPTER_UNICAST_ADDRESS_LH,
        own: SOCKADDR_IN,
        gateway: SOCKADDR_IN,
    }
    fn lookup(change: impl FnOnce(&mut Fixture)) -> Option<Ipv4Addr> {
        fixture(change, |s| s.gateway())
    }

    fn fixture<T>(change: impl FnOnce(&mut Fixture), read: impl FnOnce(Snapshot<'_>) -> T) -> T {
        // Native records in one contiguous allocation just like the API.
        let mut f = Fixture::default();
        f.card.Anonymous1.Anonymous.Length = size_of::<IP_ADAPTER_ADDRESSES_LH>() as u32;
        f.card.IfType = IF_TYPE_IEEE80211;
        f.card.OperStatus = IfOperStatusUp;
        f.card.FirstGatewayAddress = &raw mut f.route;
        f.card.FirstUnicastAddress = &raw mut f.local;
        f.route.Anonymous.Anonymous.Length = size_of::<IP_ADAPTER_GATEWAY_ADDRESS_LH>() as u32;
        f.local.Anonymous.Anonymous.Length = size_of::<IP_ADAPTER_UNICAST_ADDRESS_LH>() as u32;
        f.local.OnLinkPrefixLength = 28;
        f.local.DadState = IpDadStatePreferred;
        f.own.sin_family = AF_INET;
        f.own.sin_addr.S_un.S_addr = u32::from_ne_bytes(LAPTOP.octets());
        f.gateway.sin_family = AF_INET;
        f.gateway.sin_addr.S_un.S_addr = u32::from_ne_bytes(PHONE.octets());
        f.local.Address.lpSockaddr = (&raw mut f.own).cast();
        f.route.Address.lpSockaddr = (&raw mut f.gateway).cast();
        f.local.Address.iSockaddrLength = size_of::<SOCKADDR_IN>() as i32;
        f.route.Address.iSockaddrLength = size_of::<SOCKADDR_IN>() as i32;
        change(&mut f);
        // The first record enforces 8-byte alignment. Padding may be uninitialized.
        read(Snapshot(unsafe {
            std::slice::from_raw_parts((&raw const f).cast(), size_of::<Fixture>() / 8)
        }))
    }

    #[test]
    fn windows_discovery_prefers_the_only_active_wifi_adapter() {
        let setup = |f: &mut Fixture| {
            f.card.Anonymous1.Anonymous.IfIndex = 7;
            f.other = f.card;
            f.other.Anonymous1.Anonymous.IfIndex = 98;
            f.other.IfType = IF_TYPE_ETHERNET_CSMACD;
            f.card.Next = &raw mut f.other;
        };
        assert_eq!(fixture(setup, |s| s.wifi_index()), Some(7));
        assert_eq!(
            fixture(
                |f| {
                    setup(f);
                    f.other.IfType = IF_TYPE_IEEE80211;
                },
                |s| s.wifi_index()
            ),
            None
        );
        assert_eq!(
            fixture(
                |f| {
                    setup(f);
                    f.card.OperStatus = Default::default();
                },
                |s| s.wifi_index()
            ),
            None
        );
        assert_eq!(
            fixture(
                |f| {
                    setup(f);
                    f.card.Next = &raw mut f.card;
                },
                |s| s.wifi_index()
            ),
            None
        );
    }

    #[test]
    fn accepts_one_wifi_gateway_and_rejects_ambiguous_or_inactive_paths() {
        assert_eq!(lookup(|_| {}), Some(PHONE));
        assert_eq!(lookup(|f| f.card.IfType = IF_TYPE_ETHERNET_CSMACD), None);
        assert_eq!(lookup(|f| f.card.OperStatus = Default::default()), None);
        assert_eq!(
            lookup(|f| f.card.FirstGatewayAddress = std::ptr::null_mut()),
            None
        );
        assert_eq!(lookup(|f| f.route.Next = &raw mut f.route), None);
        assert_eq!(
            lookup(|f| {
                f.other = f.card;
                f.card.Next = &raw mut f.other;
            }),
            None
        );
        assert_eq!(lookup(|f| f.local.DadState = Default::default()), None);
        assert_eq!(lookup(|f| f.local.Address = f.route.Address), None);
        // Even a distinct on-link address is ineligible if our own Ethernet
        // adapter has the same address as the Wi-Fi gateway.
        assert_eq!(
            lookup(|f| {
                f.alias = f.local;
                f.alias.Address = f.route.Address;
                f.other = f.card;
                f.other.IfType = IF_TYPE_ETHERNET_CSMACD;
                f.other.FirstUnicastAddress = &raw mut f.alias;
                f.card.Next = &raw mut f.other;
            }),
            None
        );
    }
    #[test]
    fn malformed_records_fail_closed() {
        assert_eq!(lookup(|f| f.route.Anonymous.Anonymous.Length = 4), None);
        assert_eq!(lookup(|f| f.route.Address.iSockaddrLength = 2), None);
        assert_eq!(
            lookup(|f| f.route.Address.lpSockaddr = std::ptr::dangling_mut()),
            None
        );
        assert_eq!(lookup(|f| f.local.Next = &raw mut f.local), None);
    }
}
