//! docs/spec/sync/peers.yaml, Advertised; docs/spec/runtime/host.yaml, Station

use std::ffi::CStr;
use std::net::{IpAddr, SocketAddr};

use super::Key;

/// docs/spec/sync/peers.yaml, Advertised; docs/spec/runtime/host.yaml, Station
pub(super) const SERVICE: &CStr = c"_convex-embedded._udp";

/// docs/spec/runtime/host.yaml, Station
#[derive(Debug, PartialEq, Eq)]
pub enum Seen {
    /// docs/spec/runtime/host.yaml, Station
    Browsed,
    /// docs/spec/runtime/host.yaml, Station
    Found {
        key: Key,
        addresses: Vec<SocketAddr>,
    },
}

/// docs/spec/sync/peers.yaml, Advertised; docs/spec/runtime/host.yaml, Station
pub(super) fn key(txt: &[u8]) -> Option<Key> {
    let mut rest = txt;
    while let Some((&len, tail)) = rest.split_first() {
        let (entry, after) = tail.split_at_checked(usize::from(len))?;
        rest = after;
        let (name, value) = match entry.iter().position(|byte| *byte == b'=') {
            Some(at) => {
                let (name, value) = entry.split_at(at);
                (name, value.get(1..))
            }
            None => (entry, None),
        };
        if name.eq_ignore_ascii_case(b"k") {
            return Key::decode(std::str::from_utf8(value?).ok()?);
        }
    }
    None
}

/// docs/spec/sync/peers.yaml, Advertised; docs/spec/runtime/host.yaml, Station
pub(super) fn record(key: &Key) -> Vec<u8> {
    let entry = format!("k={}", key.label());
    let mut txt = Vec::with_capacity(entry.len() + 1);
    txt.push(u8::try_from(entry.len()).unwrap_or(u8::MAX));
    txt.extend_from_slice(entry.as_bytes());
    txt
}

/// docs/spec/sync/peers.yaml, Advertised; docs/spec/runtime/host.yaml, Station
pub(super) fn usable(ip: IpAddr) -> Option<IpAddr> {
    let ip = ip.to_canonical();
    (!ip.is_unspecified()
        && !ip.is_multicast()
        && !matches!(ip, IpAddr::V6(v6) if v6.is_unicast_link_local()))
    .then_some(ip)
}
