//! What every platform's DNS-SD reads and writes of the advertisement (docs/spec/sync/peers.yaml,
//! Advertised), and what it reports to the endpoint's owner.

use std::ffi::CStr;
use std::net::{IpAddr, SocketAddr};

use super::Key;

/// The service type, under `local.`.
pub(super) const SERVICE: &CStr = c"_convex-embedded._udp";

/// What the local network told the endpoint's owner, in order.
#[derive(Debug, PartialEq, Eq)]
pub enum Seen {
    /// A browse started: every local address learned before it is stale.
    Browsed,
    /// Where `key` answers now, sorted; none when its last instance left.
    Found {
        key: Key,
        addresses: Vec<SocketAddr>,
    },
}

/// The key a TXT record's `k` names: RFC 6763 6.1's length-prefixed strings, each `key=value`
/// with the key matched without regard to case (6.4). The first `k` decides (6.4), so a `k`
/// with no value or one that does not decode names no key; every other key is ignored.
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

/// The advertisement's TXT record: `k=` and the key's label.
pub(super) fn record(key: &Key) -> Vec<u8> {
    let entry = format!("k={}", key.label());
    let mut txt = Vec::with_capacity(entry.len() + 1);
    txt.push(u8::try_from(entry.len()).unwrap_or(u8::MAX));
    txt.extend_from_slice(entry.as_bytes());
    txt
}

/// `ip` as a peer's address, `None` for one a dial cannot use: unspecified, multicast, or IPv6
/// link-local, which needs a scope a socket address here does not carry.
pub(super) fn usable(ip: IpAddr) -> Option<IpAddr> {
    let ip = ip.to_canonical();
    (!ip.is_unspecified()
        && !ip.is_multicast()
        && !matches!(ip, IpAddr::V6(v6) if v6.is_unicast_link_local()))
    .then_some(ip)
}
