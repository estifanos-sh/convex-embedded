//! docs/spec/runtime/host.yaml, Multicast, Bounded

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use super::Key;
use super::advertised::{SERVICE, Seen, key, record, usable};

/// docs/spec/runtime/host.yaml, Bounded
pub(super) const LARGEST: usize = 9000;
/// docs/spec/runtime/host.yaml, Bounded
const NAME: usize = 255;
const LABELS: usize = 127;
/// docs/spec/runtime/host.yaml, Multicast
const HOST_TTL: u32 = 120;
const OTHER_TTL: u32 = 4500;

const A: u16 = 1;
const PTR: u16 = 12;
const TXT: u16 = 16;
const AAAA: u16 = 28;
const SRV: u16 = 33;
const ANY: u16 = 255;
const IN: u16 = 1;
/// docs/spec/runtime/host.yaml, Bounded
const FLUSH: u16 = 0x8000;
const RESPONSE: u16 = 0x8000;
const AUTHORITATIVE: u16 = 0x0400;
/// docs/spec/runtime/host.yaml, Bounded
const OPCODE: u16 = 0x7800;
const RCODE: u16 = 0x000F;
/// docs/spec/runtime/host.yaml, Bounded
const POINTER: u16 = 0x3FFF;

/// docs/spec/runtime/host.yaml, Bounded
type Name = Vec<u8>;

/// docs/spec/runtime/host.yaml, Bounded
struct Instance {
    key: Key,
    target: Option<Name>,
    port: u16,
}

/// docs/spec/runtime/host.yaml, Bounded
enum Data<'p> {
    Ptr(Name),
    Srv { port: u16, target: Name },
    Txt(&'p [u8]),
    Ip(IpAddr),
    Other,
}

struct Record<'p> {
    name: Name,
    ttl: u32,
    data: Data<'p>,
}

/// docs/spec/runtime/host.yaml, Bounded
#[derive(Default)]
struct Carried<'r> {
    srv: Option<(u16, &'r [u8])>,
    txt: Option<&'r [u8]>,
    gone: bool,
}

/// docs/spec/runtime/host.yaml, Bounded
pub struct Responder {
    own: Key,
    /// docs/spec/runtime/host.yaml, Bounded
    service: Name,
    instance: Name,
    host: Name,
    port: u16,
    /// docs/spec/runtime/host.yaml, Bounded
    addresses: Vec<IpAddr>,
    /// docs/spec/runtime/host.yaml, Bounded
    wanted: BTreeSet<Key>,
    /// docs/spec/runtime/host.yaml, Bounded
    instances: BTreeMap<u32, BTreeMap<Name, Instance>>,
    /// docs/spec/runtime/host.yaml, Bounded
    hosts: BTreeMap<Name, Vec<(u32, IpAddr)>>,
    /// docs/spec/sync/peers.yaml, Advertised; docs/spec/runtime/host.yaml, Bounded
    keys: BTreeMap<(Key, u32), Name>,
    /// docs/spec/runtime/host.yaml, Bounded
    targets: BTreeMap<Name, BTreeSet<(u32, Name)>>,
    /// docs/spec/runtime/host.yaml, Bounded
    reported: BTreeMap<Key, Vec<SocketAddr>>,
    seen: Vec<Seen>,
    sent: Vec<Vec<u8>>,
}

impl Responder {
    #[must_use]
    pub fn new(key: Key, port: u16) -> Self {
        let label = key.label();
        let service = format!("{}.local", String::from_utf8_lossy(SERVICE.to_bytes()));
        Self {
            own: key,
            service: encoded(&service),
            instance: encoded(&format!("{label}.{service}")),
            host: encoded(&format!("{label}.local")),
            port,
            addresses: Vec::new(),
            wanted: BTreeSet::new(),
            instances: BTreeMap::new(),
            hosts: BTreeMap::new(),
            keys: BTreeMap::new(),
            targets: BTreeMap::new(),
            reported: BTreeMap::new(),
            seen: Vec::new(),
            sent: Vec::new(),
        }
    }

    /// docs/spec/runtime/host.yaml, Bounded
    pub fn start(&mut self, addresses: Vec<IpAddr>) {
        self.addresses = addresses;
        self.announce(false);
        self.query();
    }

    /// docs/spec/runtime/host.yaml, Bounded
    pub fn browse(&mut self, add: &[Key], drop: &[Key]) {
        let mut dirty = BTreeSet::new();
        for key in drop {
            if !self.wanted.remove(key) {
                continue;
            }
            let held: Vec<(u32, Name)> = self
                .keys
                .range((*key, 0)..=(*key, u32::MAX))
                .map(|((_, interface), instance)| (*interface, instance.clone()))
                .collect();
            for (interface, instance) in held {
                self.remove(interface, &instance, &mut dirty);
            }
            dirty.insert(*key);
        }
        let idle = self.wanted.is_empty();
        let added: Vec<Name> = add
            .iter()
            .filter(|key| **key != self.own && self.wanted.insert(**key))
            .map(|key| {
                encoded(&format!(
                    "{}.{}.local",
                    key.label(),
                    String::from_utf8_lossy(SERVICE.to_bytes())
                ))
            })
            .collect();
        if idle && !self.wanted.is_empty() {
            self.query();
        } else {
            self.ask(&added);
        }
        for key in dirty {
            self.report(key);
        }
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn ask(&mut self, instances: &[Name]) {
        let mut packet = Packet::new(0);
        for instance in instances {
            for kind in [TXT, SRV] {
                if !packet.question(instance, kind) {
                    self.sent
                        .push(std::mem::replace(&mut packet, Packet::new(0)).finish(4));
                    packet.question(instance, kind);
                }
            }
        }
        if packet.count > 0 {
            self.sent.push(packet.finish(4));
        }
    }

    /// docs/spec/runtime/host.yaml, Bounded
    pub fn stop(&mut self) {
        self.announce(true);
        self.forget();
    }

    fn forget(&mut self) {
        self.instances.clear();
        self.hosts.clear();
        self.keys.clear();
        self.targets.clear();
        self.reported.clear();
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn query(&mut self) {
        self.seen.push(Seen::Browsed);
        if self.wanted.is_empty() {
            return;
        }
        let mut packet = Packet::new(0);
        packet.question(&self.service, PTR);
        let packet = packet.finish(4);
        self.sent.push(packet);
    }

    /// docs/spec/runtime/host.yaml, Bounded
    pub fn seen(&mut self) -> std::vec::Drain<'_, Seen> {
        self.seen.drain(..)
    }

    /// docs/spec/runtime/host.yaml, Bounded
    pub fn sent(&mut self) -> std::vec::Drain<'_, Vec<u8>> {
        self.sent.drain(..)
    }

    /// docs/spec/runtime/host.yaml, Bounded
    pub fn packet(&mut self, packet: &[u8], interface: u32) {
        let mut reader = Reader::new(packet);
        self.read(&mut reader, interface);
    }

    fn read(&mut self, reader: &mut Reader<'_>, interface: u32) {
        let Some([_, flags, questions, answers, authorities, additional]) = reader.header() else {
            return;
        };
        if flags & (OPCODE | RCODE) != 0 {
            return;
        }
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
        if self.wanted.is_empty() {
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
        self.learned(&records, interface);
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn ours(&self, name: &[u8], kind: u16) -> bool {
        (*name == *self.service && matches!(kind, PTR | ANY))
            || (*name == *self.instance && matches!(kind, SRV | TXT | ANY))
            || (*name == *self.host && matches!(kind, A | AAAA | ANY))
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn instance_of(&self, name: &[u8]) -> bool {
        name.strip_suffix(self.service.as_slice())
            .is_some_and(|label| {
                label.first().map(|len| usize::from(*len) + 1) == Some(label.len())
            })
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn learned(&mut self, records: &[Record<'_>], interface: u32) {
        let mut dirty = BTreeSet::new();
        let mut asks: Vec<(&[u8], u16)> = Vec::new();
        let mut targeted: BTreeSet<&[u8]> = BTreeSet::new();
        for (instance, seen) in self.carried(records) {
            if seen.gone {
                self.remove(interface, instance, &mut dirty);
                continue;
            }
            if let Some(txt) = seen.txt {
                match key(txt).filter(|key| *key != self.own && self.wanted.contains(key)) {
                    Some(key) => self.key(interface, instance, key, &mut dirty),
                    None => self.remove(interface, instance, &mut dirty),
                }
            }
            let held = self
                .instances
                .get(&interface)
                .and_then(|held| held.get(instance))
                .map(|held| held.target.is_some());
            if held.is_none() && seen.txt.is_none() {
                asks.push((instance, TXT));
            }
            if let Some((port, target)) = seen.srv {
                if held.is_some() {
                    self.target(interface, instance, target, port, &mut dirty);
                    targeted.insert(target);
                }
            } else if held == Some(false) || (held.is_none() && seen.txt.is_none()) {
                asks.push((instance, SRV));
            }
        }
        let addressed = self.addressed(records, interface, &mut dirty);
        for target in targeted {
            let unaddressed = self
                .hosts
                .get(target)
                .is_some_and(|held| held.iter().all(|(on, _)| *on != interface));
            if !addressed.contains(target) && unaddressed {
                asks.push((target, A));
                asks.push((target, AAAA));
            }
        }
        if !asks.is_empty() {
            let mut packet = Packet::new(0);
            for (name, kind) in asks {
                if !packet.question(name, kind) {
                    break;
                }
            }
            let packet = packet.finish(4);
            self.sent.push(packet);
        }
        for key in dirty {
            self.report(key);
        }
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn carried<'r>(&self, records: &'r [Record<'_>]) -> BTreeMap<&'r [u8], Carried<'r>> {
        let mut carried: BTreeMap<&[u8], Carried<'_>> = BTreeMap::new();
        for record in records {
            let instance: &[u8] = match &record.data {
                Data::Ptr(instance) if record.name == self.service => instance,
                Data::Srv { .. } | Data::Txt(_) => &record.name,
                _ => continue,
            };
            if *instance == *self.instance || !self.instance_of(instance) {
                continue;
            }
            let seen = carried.entry(instance).or_default();
            if record.ttl == 0 {
                seen.gone = true;
                continue;
            }
            match &record.data {
                Data::Srv { port, target } => seen.srv = Some((*port, target)),
                Data::Txt(txt) => seen.txt = Some(txt),
                _ => {}
            }
        }
        carried
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn addressed<'r>(
        &mut self,
        records: &'r [Record<'_>],
        interface: u32,
        dirty: &mut BTreeSet<Key>,
    ) -> BTreeSet<&'r [u8]> {
        let mut replaced = BTreeSet::new();
        let mut addressed: BTreeSet<&[u8]> = BTreeSet::new();
        for record in records {
            let Data::Ip(ip) = record.data else {
                continue;
            };
            let Some(held) = self.hosts.get_mut(&record.name) else {
                continue;
            };
            addressed.insert(&record.name);
            if record.ttl == 0 {
                if let Some(ip) = usable(ip) {
                    held.retain(|at| *at != (interface, ip));
                }
                continue;
            }
            if replaced.insert((record.name.as_slice(), ip.is_ipv4())) {
                held.retain(|(on, at)| *on != interface || at.is_ipv4() != ip.is_ipv4());
            }
            if let Some(ip) = usable(ip) {
                held.push((interface, ip));
            }
        }
        for host in &addressed {
            if let Some(held) = self.hosts.get_mut(*host) {
                held.sort_unstable();
                held.dedup();
            }
            for (on, instance) in self.targets.get(*host).into_iter().flatten() {
                if let Some(held) = self.instances.get(on).and_then(|held| held.get(instance)) {
                    dirty.insert(held.key);
                }
            }
        }
        addressed
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn target(
        &mut self,
        interface: u32,
        instance: &[u8],
        target: &[u8],
        port: u16,
        dirty: &mut BTreeSet<Key>,
    ) {
        let Some(held) = self
            .instances
            .get_mut(&interface)
            .and_then(|held| held.get_mut(instance))
        else {
            return;
        };
        held.port = port;
        dirty.insert(held.key);
        if held.target.as_deref() == Some(target) {
            return;
        }
        let old = held.target.replace(target.to_vec());
        if let Some(old) = old {
            self.untarget(&old, interface, instance);
        }
        self.targets
            .entry(target.to_vec())
            .or_default()
            .insert((interface, instance.to_vec()));
        self.hosts.entry(target.to_vec()).or_default();
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn key(&mut self, interface: u32, instance: &[u8], key: Key, dirty: &mut BTreeSet<Key>) {
        let replaced = self.keys.insert((key, interface), instance.to_vec());
        if let Some(replaced) = replaced.filter(|replaced| *replaced != instance) {
            self.remove(interface, &replaced, dirty);
        }
        let held = self
            .instances
            .entry(interface)
            .or_default()
            .entry(instance.to_vec())
            .or_insert(Instance {
                key,
                target: None,
                port: 0,
            });
        let old = std::mem::replace(&mut held.key, key);
        if old != key {
            self.unkey(old, interface, instance);
            dirty.insert(old);
        }
        dirty.insert(key);
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn remove(&mut self, interface: u32, instance: &[u8], dirty: &mut BTreeSet<Key>) {
        let Some(instances) = self.instances.get_mut(&interface) else {
            return;
        };
        let Some(held) = instances.remove(instance) else {
            return;
        };
        if instances.is_empty() {
            self.instances.remove(&interface);
        }
        self.unkey(held.key, interface, instance);
        dirty.insert(held.key);
        if let Some(target) = held.target {
            self.untarget(&target, interface, instance);
        }
    }

    fn unkey(&mut self, key: Key, interface: u32, instance: &[u8]) {
        if self
            .keys
            .get(&(key, interface))
            .is_some_and(|held| *held == instance)
        {
            self.keys.remove(&(key, interface));
        }
    }

    fn untarget(&mut self, target: &[u8], interface: u32, instance: &[u8]) {
        if let Some(instances) = self.targets.get_mut(target) {
            instances.remove(&(interface, instance.to_vec()));
            if instances.is_empty() {
                self.targets.remove(target);
                self.hosts.remove(target);
            }
        }
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn report(&mut self, key: Key) {
        let mut addresses = Vec::new();
        for (&(_, interface), instance) in self.keys.range((key, 0)..=(key, u32::MAX)) {
            let Some(held) = self
                .instances
                .get(&interface)
                .and_then(|held| held.get(instance))
            else {
                continue;
            };
            let ips = held
                .target
                .as_ref()
                .and_then(|target| self.hosts.get(target));
            for (_, ip) in ips.into_iter().flatten().filter(|(on, _)| *on == interface) {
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

    /// docs/spec/runtime/host.yaml, Bounded
    fn announce(&mut self, goodbye: bool) {
        let ttl = |ttl: u32| if goodbye { 0 } else { ttl };
        let mut packet = Packet::new(RESPONSE | AUTHORITATIVE);
        packet.record(&self.service, PTR, false, ttl(OTHER_TTL), |packet| {
            packet.name(&self.instance);
        });
        packet.record(&self.instance, SRV, true, ttl(HOST_TTL), |packet| {
            packet.bytes.extend_from_slice(&[0, 0, 0, 0]);
            packet.bytes.extend_from_slice(&self.port.to_be_bytes());
            packet.name(&self.host);
        });
        packet.record(&self.instance, TXT, true, ttl(OTHER_TTL), |packet| {
            packet.bytes.extend_from_slice(&record(&self.own));
        });
        for ip in &self.addresses {
            let (kind, octets) = match ip {
                IpAddr::V4(v4) => (A, v4.octets().to_vec()),
                IpAddr::V6(v6) => (AAAA, v6.octets().to_vec()),
            };
            packet.record(&self.host, kind, true, ttl(HOST_TTL), |packet| {
                packet.bytes.extend_from_slice(&octets);
            });
        }
        let packet = packet.finish(6);
        self.sent.push(packet);
    }
}

/// docs/spec/runtime/host.yaml, Bounded
fn encoded(dotted: &str) -> Name {
    let mut name = Name::new();
    for label in dotted.split('.') {
        name.push(u8::try_from(label.len()).unwrap_or(0));
        name.extend_from_slice(label.as_bytes());
    }
    name.push(0);
    name
}

/// docs/spec/runtime/host.yaml, Bounded
struct Packet<'n> {
    bytes: Vec<u8>,
    count: u16,
    /// docs/spec/runtime/host.yaml, Bounded
    written: BTreeMap<&'n [u8], u16>,
}

impl<'n> Packet<'n> {
    fn new(flags: u16) -> Self {
        let mut bytes = Vec::with_capacity(512);
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&flags.to_be_bytes());
        bytes.extend_from_slice(&[0; 8]);
        Self {
            bytes,
            count: 0,
            written: BTreeMap::new(),
        }
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn name(&mut self, name: &'n [u8]) {
        let mut at = 0;
        while let Some(&len) = name.get(at) {
            let rest = name.get(at..).unwrap_or_default();
            if len == 0 {
                break;
            }
            if let Some(&offset) = self.written.get(rest) {
                self.bytes
                    .extend_from_slice(&(0xC000 | offset).to_be_bytes());
                return;
            }
            if let Ok(offset) = u16::try_from(self.bytes.len())
                && offset <= POINTER
            {
                self.written.insert(rest, offset);
            }
            let end = at + 1 + usize::from(len);
            self.bytes
                .extend_from_slice(name.get(at..end).unwrap_or_default());
            at = end;
        }
        self.bytes.push(0);
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn question(&mut self, name: &'n [u8], kind: u16) -> bool {
        let before = self.bytes.len();
        self.name(name);
        self.bytes.extend_from_slice(&kind.to_be_bytes());
        self.bytes.extend_from_slice(&IN.to_be_bytes());
        if self.bytes.len() > LARGEST {
            self.bytes.truncate(before);
            return false;
        }
        self.count += 1;
        true
    }

    fn record(
        &mut self,
        owner: &'n [u8],
        kind: u16,
        flush: bool,
        ttl: u32,
        data: impl FnOnce(&mut Self),
    ) {
        self.name(owner);
        self.bytes.extend_from_slice(&kind.to_be_bytes());
        let class = if flush { IN | FLUSH } else { IN };
        self.bytes.extend_from_slice(&class.to_be_bytes());
        self.bytes.extend_from_slice(&ttl.to_be_bytes());
        let at = self.bytes.len();
        self.bytes.extend_from_slice(&[0, 0]);
        data(self);
        let len = u16::try_from(self.bytes.len() - at - 2).unwrap_or(u16::MAX);
        if let Some(slot) = self.bytes.get_mut(at..at + 2) {
            slot.copy_from_slice(&len.to_be_bytes());
        }
        self.count += 1;
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn finish(mut self, at: usize) -> Vec<u8> {
        if let Some(slot) = self.bytes.get_mut(at..at + 2) {
            slot.copy_from_slice(&self.count.to_be_bytes());
        }
        self.bytes
    }
}

/// docs/spec/runtime/host.yaml, Bounded
struct Reader<'p> {
    packet: &'p [u8],
    at: usize,
}

impl<'p> Reader<'p> {
    const fn new(packet: &'p [u8]) -> Self {
        Self { packet, at: 0 }
    }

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

    /// docs/spec/runtime/host.yaml, Bounded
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

    /// docs/spec/runtime/host.yaml, Bounded
    fn name(&mut self) -> Option<Name> {
        let mut name = Name::new();
        let mut at = self.at;
        let mut floor = self.at;
        let mut end = None;
        let mut pointers = 0;
        loop {
            let len = *self.packet.get(at)?;
            match len & 0xC0 {
                0x00 if len == 0 => {
                    name.push(0);
                    at += 1;
                    break;
                }
                0x00 => {
                    let label = self.packet.get(at + 1..at + 1 + usize::from(len))?;
                    name.push(len);
                    name.extend(label.iter().map(u8::to_ascii_lowercase));
                    if name.len() >= NAME {
                        return None;
                    }
                    at += 1 + usize::from(len);
                }
                0xC0 => {
                    pointers += 1;
                    let low = *self.packet.get(at + 1)?;
                    let target = usize::from(len & 0x3F) << 8 | usize::from(low);
                    if target >= floor || pointers > LABELS {
                        return None;
                    }
                    end.get_or_insert(at + 2);
                    floor = target;
                    at = target;
                }
                _ => return None,
            }
        }
        self.at = end.unwrap_or(at);
        Some(name)
    }

    /// docs/spec/runtime/host.yaml, Bounded
    fn record(&mut self) -> Option<Record<'p>> {
        let name = self.name()?;
        let kind = self.u16()?;
        let class = self.u16()?;
        let ttl = self.u32()?;
        let len = usize::from(self.u16()?);
        let start = self.at;
        let data = self.bytes(len)?;
        let mut inner = Self::new(self.packet);
        inner.at = start;
        let data = match kind {
            _ if class & !FLUSH != IN => Some(Data::Other),
            PTR => inner.name().map(Data::Ptr),
            SRV => inner.bytes(4).and_then(|_| inner.u16()).and_then(|port| {
                Some(Data::Srv {
                    port,
                    target: inner.name()?,
                })
            }),
            TXT => Some(Data::Txt(data)),
            A => <[u8; 4]>::try_from(data)
                .ok()
                .map(|octets| Data::Ip(IpAddr::V4(Ipv4Addr::from(octets)))),
            AAAA => <[u8; 16]>::try_from(data)
                .ok()
                .map(|octets| Data::Ip(IpAddr::V6(Ipv6Addr::from(octets)))),
            _ => Some(Data::Other),
        };
        let data = data?;
        if matches!(data, Data::Ptr(_) | Data::Srv { .. }) && inner.at != start + len {
            return None;
        }
        Some(Record { name, ttl, data })
    }
}
