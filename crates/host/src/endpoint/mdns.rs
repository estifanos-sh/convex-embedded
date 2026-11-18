//! The local network's DNS-SD on Linux, through the addon's own Multicast DNS (RFC 6762): one UDP
//! socket on mDNS's group in the endpoint's poll, which answers for the endpoint's advertisement
//! and browses for its peers (docs/spec/sync/peers.yaml, Advertised and Book). Linux has no
//! resolver every host runs: avahi-daemon is optional, its socket protocol neither registers nor
//! browses, and the rest of it is D-Bus. The socket shares port 5353 with a responder the host
//! may run, as RFC 6762 15.1 has every responder on a host do.
//!
//! Nothing here waits on time. A browse is one query when it starts (the endpoint opening, the
//! network changing), and the advertisement one announcement then; every later packet answers an
//! event: a peer's question about the advertisement is answered with all of it, a peer's PTR
//! that arrives without its SRV and TXT asks for them, an SRV whose host has no address yet asks
//! for its addresses, and a record with TTL 0, a peer's goodbye, removes what it names. RFC
//! 6762's clocks are not kept: no probing, since the instance and host names are the key's own
//! label and so unique; no repeated announcement or query; and no record lifetime, so a peer
//! that leaves without its goodbye stays in the book, where a stale address costs a failed path
//! (Dialed). IPv4 carries the queries, and the records name every address, IPv6 among them.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, ErrorKind};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4};
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

use mio::net::UdpSocket;
use mio::{Interest, Registry, Token};

use super::Key;
use super::advertised::{SERVICE, Seen, key, record, usable};
use super::net::addresses;

const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const PORT: u16 = 5353;
/// RFC 6762 17: the largest packet a responder sends, and so the largest it reads.
const LARGEST: usize = 9000;
/// RFC 6762 10's lifetimes: 120 s for a record that names a host, 75 minutes for the rest.
const HOST_TTL: u32 = 120;
const OTHER_TTL: u32 = 4500;

const A: u16 = 1;
const PTR: u16 = 12;
const TXT: u16 = 16;
const AAAA: u16 = 28;
const SRV: u16 = 33;
const ANY: u16 = 255;
const IN: u16 = 1;
/// A class's top bit: in a response the cache-flush bit (RFC 6762 10.2), in a question the
/// unicast-response bit (5.4), which a multicast answer also satisfies.
const FLUSH: u16 = 0x8000;
const RESPONSE: u16 = 0x8000;
const AUTHORITATIVE: u16 = 0x0400;

/// One service instance the network named: its key from its TXT, its SRV's host and port.
#[derive(Default)]
struct Instance {
    key: Option<Key>,
    target: Option<String>,
    port: u16,
}

/// What one record of a response says, by its type.
enum Data<'p> {
    Ptr(String),
    Srv { port: u16, target: String },
    Txt(&'p [u8]),
    Ip(IpAddr),
    Other,
}

struct Record<'p> {
    name: String,
    flush: bool,
    ttl: u32,
    data: Data<'p>,
}

/// The advertisement and the browse, on one socket joined to mDNS's group.
pub struct Discovery {
    own: Key,
    /// The service, the instance and the host, as lowercase names without the root's dot.
    service: String,
    instance: String,
    host: String,
    port: u16,
    token: Token,
    socket: Option<UdpSocket>,
    /// The IPv4 interfaces the socket joined the group on, each of which a packet is sent from.
    interfaces: Vec<Ipv4Addr>,
    /// The host's addresses, which its A and AAAA records name.
    addresses: Vec<IpAddr>,
    ready: bool,
    instances: BTreeMap<String, Instance>,
    /// The addresses of each host an instance names.
    hosts: BTreeMap<String, Vec<IpAddr>>,
    /// The instances naming each key, and each host.
    keys: BTreeMap<Key, BTreeSet<String>>,
    targets: BTreeMap<String, BTreeSet<String>>,
    /// Where each key was last reported, so a packet that changes nothing reports nothing.
    reported: BTreeMap<Key, Vec<SocketAddr>>,
    seen: Vec<Seen>,
    buffer: Vec<u8>,
}

impl Discovery {
    /// Advertises `key` at the endpoint's UDP `port` and browses for its peers, the socket
    /// registered with `registry` under `token`. The first event is `Browsed`.
    pub fn open(registry: &Registry, token: Token, key: Key, port: u16) -> io::Result<Self> {
        let label = key.label();
        let service = String::from_utf8_lossy(SERVICE.to_bytes()) + ".local";
        let mut discovery = Self {
            own: key,
            instance: format!("{label}.{service}"),
            host: format!("{label}.local"),
            service: service.into_owned(),
            port,
            token,
            socket: None,
            interfaces: Vec::new(),
            addresses: Vec::new(),
            ready: false,
            instances: BTreeMap::new(),
            hosts: BTreeMap::new(),
            keys: BTreeMap::new(),
            targets: BTreeMap::new(),
            reported: BTreeMap::new(),
            seen: Vec::new(),
            buffer: vec![0; LARGEST],
        };
        discovery.start(registry)?;
        Ok(discovery)
    }

    /// Joins the group on every IPv4 interface, announces the advertisement and asks for the
    /// service's instances.
    fn start(&mut self, registry: &Registry) -> io::Result<()> {
        self.addresses = addresses()
            .into_iter()
            .filter(|ip| !ip.is_loopback())
            .filter_map(usable)
            .collect();
        self.interfaces = self
            .addresses
            .iter()
            .filter_map(|ip| match ip {
                IpAddr::V4(v4) => Some(*v4),
                IpAddr::V6(_) => None,
            })
            .collect();
        let mut socket = joined(&self.interfaces)?;
        registry.register(&mut socket, self.token, Interest::READABLE)?;
        self.socket = Some(socket);
        self.ready = true;
        self.seen.push(Seen::Browsed);
        self.announce(false);
        let service = self.service.clone();
        self.ask(&[(service.as_str(), PTR)]);
        Ok(())
    }

    /// Says goodbye to the advertisement and forgets every instance.
    fn stop(&mut self, registry: &Registry) {
        self.announce(true);
        if let Some(mut socket) = self.socket.take() {
            #[expect(
                clippy::unused_result_ok,
                reason = "a socket the poll no longer holds needs no deregistration"
            )]
            registry.deregister(&mut socket).ok();
        }
        self.instances.clear();
        self.hosts.clear();
        self.keys.clear();
        self.targets.clear();
        self.reported.clear();
    }

    /// Whether `token` is the socket's; marks it ready.
    pub fn ready(&mut self, token: Token) -> bool {
        if token != self.token {
            return false;
        }
        self.ready = true;
        true
    }

    /// Reads every packet the socket holds until it would block, answering and learning from
    /// each. A socket that fails is opened again, its browse starting over.
    pub fn turn(&mut self, registry: &Registry) {
        if !std::mem::take(&mut self.ready) {
            return;
        }
        let mut buffer = std::mem::take(&mut self.buffer);
        let mut failed = false;
        while let Some(socket) = &self.socket {
            match socket.recv_from(&mut buffer) {
                Ok((read, from)) if from.port() == PORT => {
                    if let Some(packet) = buffer.get(..read) {
                        self.packet(packet);
                    }
                }
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        self.buffer = buffer;
        if failed {
            self.restart(registry);
        }
    }

    /// The network changed: the socket joins the new network's interfaces, and the browse starts
    /// over, so what it finds is the new network's.
    pub fn network_changed(&mut self, registry: &Registry) {
        self.restart(registry);
    }

    fn restart(&mut self, registry: &Registry) {
        self.stop(registry);
        #[expect(
            clippy::unused_result_ok,
            reason = "a socket that does not open stays down until the next network change"
        )]
        self.start(registry).ok();
    }

    /// What the last turns found, in order.
    pub fn seen(&mut self) -> std::vec::Drain<'_, Seen> {
        self.seen.drain(..)
    }

    /// Answers a question about the advertisement, or learns from a response; any other packet
    /// (another service's, one that does not parse) is dropped where it stops parsing.
    fn packet(&mut self, packet: &[u8]) {
        let mut reader = Reader { packet, at: 0 };
        let Some([_, flags, questions, answers, authorities, additional]) = reader.header() else {
            return;
        };
        if flags & RESPONSE == 0 {
            let mut asked = false;
            for _ in 0..questions {
                let (Some(name), Some(kind), Some(_)) = (reader.name(), reader.u16(), reader.u16())
                else {
                    break;
                };
                asked |= self.ours(&name, kind);
            }
            if asked {
                self.announce(false);
            }
            return;
        }
        for _ in 0..questions {
            if reader.name().is_none() || reader.u16().is_none() || reader.u16().is_none() {
                return;
            }
        }
        let mut records = Vec::new();
        for _ in 0..u32::from(answers) + u32::from(authorities) + u32::from(additional) {
            let Some(record) = reader.record() else {
                break;
            };
            records.push(record);
        }
        self.learned(&records);
    }

    /// Whether a question names a record of the advertisement.
    fn ours(&self, name: &str, kind: u16) -> bool {
        (name == self.service && matches!(kind, PTR | ANY))
            || (name == self.instance && matches!(kind, SRV | TXT | ANY))
            || (name == self.host && matches!(kind, A | AAAA | ANY))
    }

    /// Learns a response's instances, then the addresses of the hosts they name, asks once for
    /// what the response left out of an instance it first named or a host it first named, and
    /// reports every key whose addresses moved.
    fn learned(&mut self, records: &[Record<'_>]) {
        let mut dirty = BTreeSet::new();
        let mut fresh = BTreeSet::new();
        let mut moved = BTreeSet::new();
        for record in records {
            let instance = match &record.data {
                Data::Ptr(instance) if record.name == self.service => instance,
                Data::Srv { .. } | Data::Txt(_)
                    if record
                        .name
                        .strip_suffix(self.service.as_str())
                        .is_some_and(|label| label.ends_with('.')) =>
                {
                    &record.name
                }
                _ => continue,
            };
            if *instance == self.instance {
                continue;
            }
            if record.ttl == 0 {
                self.remove(instance, &mut dirty);
                fresh.remove(instance);
                continue;
            }
            if !self.instances.contains_key(instance) {
                fresh.insert(instance.clone());
            }
            match &record.data {
                Data::Srv { port, target } => {
                    if self.target(instance, target, *port, &mut dirty) {
                        moved.insert(target.clone());
                    }
                }
                Data::Txt(txt) => {
                    let key = key(txt).filter(|key| *key != self.own);
                    self.key(instance, key, &mut dirty);
                }
                _ => {
                    self.instances.entry(instance.clone()).or_default();
                }
            }
        }
        let mut flushed = BTreeSet::new();
        for record in records {
            let Data::Ip(ip) = record.data else {
                continue;
            };
            let Some(held) = self.hosts.get_mut(&record.name) else {
                continue;
            };
            let Some(ip) = usable(ip) else {
                continue;
            };
            if record.ttl == 0 {
                held.retain(|at| *at != ip);
            } else {
                if record.flush && flushed.insert((record.name.as_str(), ip.is_ipv4())) {
                    held.retain(|at| at.is_ipv4() != ip.is_ipv4());
                }
                if !held.contains(&ip) {
                    held.push(ip);
                }
            }
            for instance in self.targets.get(&record.name).into_iter().flatten() {
                if let Some(key) = self.instances.get(instance).and_then(|held| held.key) {
                    dirty.insert(key);
                }
            }
        }
        let mut asks: Vec<(&str, u16)> = Vec::new();
        for instance in &fresh {
            let Some(held) = self.instances.get(instance) else {
                continue;
            };
            if held.target.is_none() {
                asks.push((instance, SRV));
            }
            if held.key.is_none() {
                asks.push((instance, TXT));
            }
        }
        for target in &moved {
            if self.hosts.get(target).is_some_and(Vec::is_empty) {
                asks.push((target, A));
                asks.push((target, AAAA));
            }
        }
        if !asks.is_empty() {
            self.ask(&asks);
        }
        for key in dirty {
            self.report(key);
        }
    }

    /// Sets `instance`'s host and port from its SRV; answers whether its host changed.
    fn target(
        &mut self,
        instance: &str,
        target: &str,
        port: u16,
        dirty: &mut BTreeSet<Key>,
    ) -> bool {
        let held = self.instances.entry(instance.to_owned()).or_default();
        held.port = port;
        let changed = held.target.as_deref() != Some(target);
        if changed {
            let old = held.target.replace(target.to_owned());
            if let Some(old) = old {
                self.untarget(&old, instance);
            }
            self.targets
                .entry(target.to_owned())
                .or_default()
                .insert(instance.to_owned());
            self.hosts.entry(target.to_owned()).or_default();
        }
        if let Some(key) = self.instances.get(instance).and_then(|held| held.key) {
            dirty.insert(key);
        }
        changed
    }

    /// Sets `instance`'s key from its TXT, none for a TXT naming none or this endpoint's own.
    fn key(&mut self, instance: &str, key: Option<Key>, dirty: &mut BTreeSet<Key>) {
        let held = self.instances.entry(instance.to_owned()).or_default();
        if held.key == key {
            return;
        }
        if let Some(old) = std::mem::replace(&mut held.key, key) {
            self.unkey(&old, instance);
            dirty.insert(old);
        }
        if let Some(key) = key {
            self.keys
                .entry(key)
                .or_default()
                .insert(instance.to_owned());
            dirty.insert(key);
        }
    }

    /// A goodbye: `instance` left.
    fn remove(&mut self, instance: &str, dirty: &mut BTreeSet<Key>) {
        let Some(held) = self.instances.remove(instance) else {
            return;
        };
        if let Some(key) = held.key {
            self.unkey(&key, instance);
            dirty.insert(key);
        }
        if let Some(target) = held.target {
            self.untarget(&target, instance);
        }
    }

    fn unkey(&mut self, key: &Key, instance: &str) {
        if let Some(instances) = self.keys.get_mut(key) {
            instances.remove(instance);
            if instances.is_empty() {
                self.keys.remove(key);
            }
        }
    }

    fn untarget(&mut self, target: &str, instance: &str) {
        if let Some(instances) = self.targets.get_mut(target) {
            instances.remove(instance);
            if instances.is_empty() {
                self.targets.remove(target);
                self.hosts.remove(target);
            }
        }
    }

    /// Reports where `key` answers now when that moved: every address of every host its
    /// instances name, at each instance's port, sorted.
    fn report(&mut self, key: Key) {
        let mut addresses = Vec::new();
        for instance in self.keys.get(&key).into_iter().flatten() {
            let Some(held) = self.instances.get(instance) else {
                continue;
            };
            let ips = held
                .target
                .as_ref()
                .and_then(|target| self.hosts.get(target));
            for ip in ips.into_iter().flatten() {
                addresses.push(SocketAddr::new(*ip, held.port));
            }
        }
        addresses.sort_unstable();
        addresses.dedup();
        if self.reported.get(&key).map_or(&[][..], Vec::as_slice) == addresses.as_slice() {
            return;
        }
        if addresses.is_empty() {
            self.reported.remove(&key);
        } else {
            self.reported.insert(key, addresses.clone());
        }
        self.seen.push(Seen::Found { key, addresses });
    }

    /// Sends the whole advertisement as one response, or its goodbye: every record at TTL 0.
    fn announce(&self, goodbye: bool) {
        let ttl = |ttl: u32| if goodbye { 0 } else { ttl };
        let mut packet = Packet::new(RESPONSE | AUTHORITATIVE);
        packet.record(&self.service, PTR, false, ttl(OTHER_TTL), |out| {
            name(out, &self.instance);
        });
        packet.record(&self.instance, SRV, true, ttl(HOST_TTL), |out| {
            out.extend_from_slice(&[0, 0, 0, 0]);
            out.extend_from_slice(&self.port.to_be_bytes());
            name(out, &self.host);
        });
        packet.record(&self.instance, TXT, true, ttl(OTHER_TTL), |out| {
            out.extend_from_slice(&record(&self.own));
        });
        for ip in &self.addresses {
            let (kind, octets) = match ip {
                IpAddr::V4(v4) => (A, v4.octets().to_vec()),
                IpAddr::V6(v6) => (AAAA, v6.octets().to_vec()),
            };
            packet.record(&self.host, kind, true, ttl(HOST_TTL), |out| {
                out.extend_from_slice(&octets);
            });
        }
        self.send(&packet.finish(6));
    }

    /// Sends one query asking each of `questions`.
    fn ask(&self, questions: &[(&str, u16)]) {
        let mut packet = Packet::new(0);
        for (asked, kind) in questions {
            name(&mut packet.bytes, asked);
            packet.bytes.extend_from_slice(&kind.to_be_bytes());
            packet.bytes.extend_from_slice(&IN.to_be_bytes());
            packet.count += 1;
        }
        self.send(&packet.finish(4));
    }

    /// Sends `packet` to the group from every interface the socket joined on. A packet the
    /// socket cannot take now is dropped, as the network may drop any.
    fn send(&self, packet: &[u8]) {
        let Some(socket) = &self.socket else {
            return;
        };
        let group = SocketAddr::V4(SocketAddrV4::new(GROUP, PORT));
        for interface in &self.interfaces {
            let from = libc::in_addr {
                s_addr: u32::from(*interface).to_be(),
            };
            if option(socket, libc::IPPROTO_IP, libc::IP_MULTICAST_IF, &from).is_ok() {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "mDNS is datagrams the network may drop; a dropped one is answered by the next event"
                )]
                socket.send_to(packet, group).ok();
            }
        }
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.announce(true);
    }
}

/// The socket at port 5353, shared with any other responder on the host, joined to the group on
/// each of `interfaces`.
fn joined(interfaces: &[Ipv4Addr]) -> io::Result<UdpSocket> {
    // SAFETY: makes a socket, which `OwnedFd` owns from here on when it is one.
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is the socket just made, which nothing else owns.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let on: libc::c_int = 1;
    option(&fd, libc::SOL_SOCKET, libc::SO_REUSEADDR, &on)?;
    option(&fd, libc::SOL_SOCKET, libc::SO_REUSEPORT, &on)?;
    let bind = libc::sockaddr_in {
        sin_family: libc::sa_family_t::try_from(libc::AF_INET).map_err(io::Error::other)?,
        sin_port: PORT.to_be(),
        sin_addr: libc::in_addr { s_addr: 0 },
        ..sockaddr_in()
    };
    // SAFETY: `bind` is a whole `sockaddr_in` of its stated length, live through the call.
    let bound = unsafe {
        libc::bind(
            fd.as_raw_fd(),
            (&raw const bind).cast(),
            libc::socklen_t::try_from(size_of::<libc::sockaddr_in>()).map_err(io::Error::other)?,
        )
    };
    if bound != 0 {
        return Err(io::Error::last_os_error());
    }
    let socket = std::net::UdpSocket::from(fd);
    socket.set_nonblocking(true)?;
    socket.set_multicast_ttl_v4(255)?;
    socket.set_multicast_loop_v4(true)?;
    for interface in interfaces {
        #[expect(
            clippy::unused_result_ok,
            reason = "an interface that cannot join the group is one this host browses nothing on"
        )]
        socket.join_multicast_v4(&GROUP, interface).ok();
    }
    Ok(UdpSocket::from_std(socket))
}

/// A `sockaddr_in` of zeros, which every field but those `joined` sets keeps.
const fn sockaddr_in() -> libc::sockaddr_in {
    // SAFETY: a `sockaddr_in` is plain integers, for which all zeros is a value.
    unsafe { std::mem::zeroed() }
}

/// Sets the socket option `name` at `level` to `value`.
fn option<T>(
    socket: &impl std::os::fd::AsRawFd,
    level: i32,
    name: i32,
    value: &T,
) -> io::Result<()> {
    // SAFETY: `value` is a whole `T` of the stated length, live through the call, which only
    // reads it.
    let set = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            level,
            name,
            std::ptr::from_ref(value).cast(),
            libc::socklen_t::try_from(size_of::<T>()).map_err(io::Error::other)?,
        )
    };
    if set == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// A packet being written: its header, then its questions or its records.
struct Packet {
    bytes: Vec<u8>,
    count: u16,
}

impl Packet {
    fn new(flags: u16) -> Self {
        let mut bytes = Vec::with_capacity(512);
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&flags.to_be_bytes());
        bytes.extend_from_slice(&[0; 8]);
        Self { bytes, count: 0 }
    }

    fn record(
        &mut self,
        owner: &str,
        kind: u16,
        flush: bool,
        ttl: u32,
        data: impl FnOnce(&mut Vec<u8>),
    ) {
        name(&mut self.bytes, owner);
        self.bytes.extend_from_slice(&kind.to_be_bytes());
        let class = if flush { IN | FLUSH } else { IN };
        self.bytes.extend_from_slice(&class.to_be_bytes());
        self.bytes.extend_from_slice(&ttl.to_be_bytes());
        let at = self.bytes.len();
        self.bytes.extend_from_slice(&[0, 0]);
        data(&mut self.bytes);
        let len = u16::try_from(self.bytes.len() - at - 2).unwrap_or(u16::MAX);
        if let Some(slot) = self.bytes.get_mut(at..at + 2) {
            slot.copy_from_slice(&len.to_be_bytes());
        }
        self.count += 1;
    }

    /// The packet, its count written at byte `at` of the header: the questions' or the answers'.
    fn finish(mut self, at: usize) -> Vec<u8> {
        if let Some(slot) = self.bytes.get_mut(at..at + 2) {
            slot.copy_from_slice(&self.count.to_be_bytes());
        }
        self.bytes
    }
}

/// Writes `name` uncompressed: each of its labels, then the root.
fn name(out: &mut Vec<u8>, name: &str) {
    for label in name.split('.') {
        out.push(u8::try_from(label.len()).unwrap_or(u8::MAX));
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
}

/// A packet being read.
struct Reader<'p> {
    packet: &'p [u8],
    at: usize,
}

impl<'p> Reader<'p> {
    fn bytes(&mut self, len: usize) -> Option<&'p [u8]> {
        let bytes = self.packet.get(self.at..self.at.checked_add(len)?)?;
        self.at += len;
        Some(bytes)
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.bytes(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.bytes(4)?.try_into().ok()?))
    }

    /// The header's id, flags and four counts.
    fn header(&mut self) -> Option<[u16; 6]> {
        Some([
            self.u16()?,
            self.u16()?,
            self.u16()?,
            self.u16()?,
            self.u16()?,
            self.u16()?,
        ])
    }

    /// A name, its compression pointers followed (RFC 1035 4.1.4), in lowercase ASCII without
    /// the root's dot. Each pointer must point before the labels it was reached from, so a
    /// packet's pointers cannot loop; a name past RFC 1035's 255 bytes is refused.
    fn name(&mut self) -> Option<String> {
        let mut name = String::new();
        let mut at = self.at;
        let mut floor = self.at;
        let mut end = None;
        loop {
            let len = *self.packet.get(at)?;
            match len & 0xC0 {
                0x00 if len == 0 => break,
                0x00 => {
                    let label = self.packet.get(at + 1..at + 1 + usize::from(len))?;
                    if !name.is_empty() {
                        name.push('.');
                    }
                    name.extend(
                        label
                            .iter()
                            .map(|byte| char::from(byte.to_ascii_lowercase())),
                    );
                    if name.len() > 255 {
                        return None;
                    }
                    at += 1 + usize::from(len);
                }
                0xC0 => {
                    let low = *self.packet.get(at + 1)?;
                    let target = usize::from(len & 0x3F) << 8 | usize::from(low);
                    if target >= floor {
                        return None;
                    }
                    end.get_or_insert(at + 2);
                    floor = target;
                    at = target;
                }
                _ => return None,
            }
        }
        self.at = end.unwrap_or(at + 1);
        Some(name)
    }

    fn record(&mut self) -> Option<Record<'p>> {
        let name = self.name()?;
        let kind = self.u16()?;
        let class = self.u16()?;
        let ttl = self.u32()?;
        let len = usize::from(self.u16()?);
        let start = self.at;
        let data = self.bytes(len)?;
        let mut inner = Reader {
            packet: self.packet,
            at: start,
        };
        let data = match kind {
            PTR => Data::Ptr(inner.name()?),
            SRV => {
                inner.u32()?;
                let port = inner.u16()?;
                Data::Srv {
                    port,
                    target: inner.name()?,
                }
            }
            TXT => Data::Txt(data),
            A => Data::Ip(IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(data).ok()?))),
            AAAA => Data::Ip(IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(data).ok()?))),
            _ => Data::Other,
        };
        Some(Record {
            name,
            flush: class & FLUSH != 0,
            ttl,
            data,
        })
    }
}
