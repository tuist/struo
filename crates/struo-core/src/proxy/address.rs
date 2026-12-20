use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// Where an address points, as far as the proxy's rules care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AddressClass {
    Public,
    Private,
    Loopback,
    /// Link-local addresses, such as cloud metadata services. Never reachable.
    LinkLocal,
    /// Unspecified, multicast, broadcast, and reserved addresses.
    Refused,
}

pub(super) fn classify(ip: IpAddr) -> AddressClass {
    match ip {
        IpAddr::V4(ip) => classify_v4(ip),
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(mapped) => classify_v4(mapped),
            None => classify_v6(ip),
        },
    }
}

/// Metadata and host-agent services that cloud providers place outside the
/// link-local ranges.
const METADATA_V4: [Ipv4Addr; 2] = [
    Ipv4Addr::new(100, 100, 100, 200),
    Ipv4Addr::new(168, 63, 129, 16),
];
const METADATA_V6: [Ipv6Addr; 2] = [
    Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254),
    Ipv6Addr::new(0xfd20, 0xce, 0, 0, 0, 0, 0, 0x254),
];

fn classify_v4(ip: Ipv4Addr) -> AddressClass {
    let [a, b, ..] = ip.octets();
    if METADATA_V4.contains(&ip) {
        AddressClass::LinkLocal
    } else if ip.is_loopback() {
        AddressClass::Loopback
    } else if ip.is_link_local() {
        AddressClass::LinkLocal
    } else if ip.is_private() || (a == 100 && (64..128).contains(&b)) {
        AddressClass::Private
    } else if ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() || a == 0 || a >= 240 {
        AddressClass::Refused
    } else {
        AddressClass::Public
    }
}

fn classify_v6(ip: Ipv6Addr) -> AddressClass {
    let segments = ip.segments();
    let first = segments[0];
    let [.., a, b, c, d] = ip.octets();
    // NAT64 and IPv4-compatible addresses reach the IPv4 address they carry.
    let nat64 = segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0];
    let compatible = segments[..6] == [0; 6] && !ip.is_loopback() && !ip.is_unspecified();
    if nat64 || compatible {
        classify_v4(Ipv4Addr::new(a, b, c, d))
    } else if METADATA_V6.contains(&ip) {
        AddressClass::LinkLocal
    } else if segments[..3] == [0x64, 0xff9b, 1] {
        AddressClass::Private
    } else if first & 0xffc0 == 0xfec0 {
        AddressClass::Refused
    } else if ip.is_loopback() {
        AddressClass::Loopback
    } else if first & 0xffc0 == 0xfe80 {
        AddressClass::LinkLocal
    } else if first & 0xfe00 == 0xfc00 {
        AddressClass::Private
    } else if ip.is_unspecified() || ip.is_multicast() {
        AddressClass::Refused
    } else {
        AddressClass::Public
    }
}

pub(super) fn allowed(class: AddressClass, allow_private: bool) -> bool {
    match class {
        AddressClass::Public => true,
        AddressClass::Private | AddressClass::Loopback => allow_private,
        AddressClass::LinkLocal | AddressClass::Refused => false,
    }
}

/// Lowercase, without a trailing dot or IPv6 brackets, so `Example.COM.`
/// and `example.com` name the same host.
pub(super) fn normalize_host(host: &str) -> String {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase()
}

/// The addresses `host` resolves to that the rules allow. Fails when none
/// remain, naming why.
pub(super) async fn resolve_allowed(
    host: &str,
    port: u16,
    allow_private: bool,
) -> Result<Vec<SocketAddr>, String> {
    let addresses: Vec<SocketAddr> = match host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => tokio::net::lookup_host((host, port))
            .await
            .map_err(|error| format!("resolving `{host}` failed: {error}"))?
            .collect(),
    };
    let permitted: Vec<SocketAddr> = addresses
        .iter()
        .copied()
        .filter(|address| allowed(classify(address.ip()), allow_private))
        .collect();
    if permitted.is_empty() {
        return Err(match addresses.first() {
            Some(address) => format!(
                "`{host}` resolves to {}, a {:?} address the step may not reach",
                address.ip(),
                classify(address.ip())
            ),
            None => format!("`{host}` resolves to no address"),
        });
    }
    Ok(permitted)
}

/// A resolver for upstream clients that only returns permitted addresses,
/// so the client connects to the exact addresses that were checked.
pub(super) struct PolicyResolver {
    pub(super) allow_private: bool,
}

impl reqwest::dns::Resolve for PolicyResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let allow_private = self.allow_private;
        Box::pin(async move {
            let addresses = resolve_allowed(&host, 0, allow_private).await?;
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}
