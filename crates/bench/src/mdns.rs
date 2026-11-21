//! `mdns probe`: the Linux endpoint's Multicast DNS responder (`host::endpoint::Responder`) on
//! packets anyone on the link can send (docs/spec/sync/peers.yaml, Advertised and Book). Each case
//! prints what it counted; a case whose count breaks its bound fails the probe.
//!
//! - `chain`: questions each named by a pointer to the one before, the most pointers a packet holds;
//! - `long`, `label`: a name of 256 octets, a label of 64 and of 63;
//! - `empty`: a PTR whose data is empty, the record after it shaped as an instance's name;
//! - `foreign`: a PTR of the service naming an instance outside it;
//! - `flood`: packets of new names with no SRV or TXT, against what the responder sends and holds;
//! - `addresses`: packets of new addresses for one peer's host, against what it holds;
//! - `family`: a cache-flush AAAA, which replaces the host's IPv6 addresses and not its IPv4;
//! - `split`: a host's addresses arriving on two interfaces, each packet that interface's;
//! - `invented`: 10,000 made-up keys, against what is held of keys wanted and not;
//! - `wanted`: a key held nothing for until it is wanted, then found by the question its addition
//!   asks the running browse, which does not start over;
//! - `moved`: D = 100 and 1,000 wanted keys held, then one key added and one dropped: the browse
//!   starts over at neither, every other instance stays held, and what a move sends is the same
//!   at both D;
//! - `instances`: 1 and 100 forged instance names claiming one wanted key on one interface, then
//!   its real announcement: one instance held, the real address reported, a report's cost the same;
//! - `idle`: an empty wanted set, whose browse asks nothing and which asks nothing of what it hears;
//! - `pingpong`: two responders, and a third answering every question with its own key's TXT;
//! - `mutated`: thousands of packets mutated from real ones: no panic, and what one allocates.
#![expect(
    clippy::cast_possible_truncation,
    reason = "offsets and counts of packets the probe writes, each under 9000"
)]
#![expect(clippy::cast_precision_loss, reason = "counts printed as ratios")]

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::process::ExitCode;

use host::endpoint::{Key, Responder, Seen};

use crate::HEAP;

const SERVICE: [&[u8]; 3] = [b"_convex-embedded", b"_udp", b"local"];
const A: u16 = 1;
const PTR: u16 = 12;
const TXT: u16 = 16;
const AAAA: u16 = 28;
const SRV: u16 = 33;
const IN: u16 = 1;
const FLUSH: u16 = 0x8000;
const RESPONSE: u16 = 0x8400;
const MUTATED: u32 = 4000;

pub(crate) fn run(args: &[String]) -> ExitCode {
    match args {
        [what] if what == "probe" => {
            if probe() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        _ => {
            eprintln!("usage: bench mdns probe");
            ExitCode::FAILURE
        }
    }
}

fn key(seed: u8) -> Key {
    let mut key = [seed; 32];
    key[0] = 0x5a;
    Key(key)
}

/// A packet being written by hand: a header, then names, records and raw bytes.
struct Wire(Vec<u8>);

impl Wire {
    fn new(flags: u16, counts: [u16; 4]) -> Self {
        let mut wire = Self(Vec::new());
        wire.u16(0);
        wire.u16(flags);
        for count in counts {
            wire.u16(count);
        }
        wire
    }

    fn at(&self) -> u16 {
        self.0.len() as u16
    }

    fn u16(&mut self, value: u16) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    fn name(&mut self, labels: &[&[u8]]) {
        for label in labels {
            self.0.push(label.len() as u8);
            self.0.extend_from_slice(label);
        }
        self.0.push(0);
    }

    fn pointer(&mut self, to: u16) {
        self.u16(0xC000 | to);
    }

    /// A record's type, class, TTL and data, after its name.
    fn record(&mut self, kind: u16, flush: bool, ttl: u32, data: &[u8]) {
        self.u16(kind);
        self.u16(if flush { IN | FLUSH } else { IN });
        self.0.extend_from_slice(&ttl.to_be_bytes());
        self.u16(data.len() as u16);
        self.0.extend_from_slice(data);
    }

    fn question(&mut self, kind: u16) {
        self.u16(kind);
        self.u16(IN);
    }
}

fn labels<'a>(first: &'a [u8], rest: &[&'a [u8]]) -> Vec<&'a [u8]> {
    [&[first][..], rest].concat()
}

fn wire_name(labels: &[&[u8]]) -> Vec<u8> {
    let mut wire = Wire(Vec::new());
    wire.name(labels);
    wire.0
}

fn srv(port: u16, target: &[&[u8]]) -> Vec<u8> {
    let mut data = vec![0, 0, 0, 0];
    data.extend_from_slice(&port.to_be_bytes());
    data.extend_from_slice(&wire_name(target));
    data
}

fn txt(entry: &str) -> Vec<u8> {
    let mut data = vec![entry.len() as u8];
    data.extend_from_slice(entry.as_bytes());
    data
}

/// A peer's whole advertisement, as `Responder::start` announces it, with `addresses`.
fn announced(peer: &Key, port: u16, addresses: &[IpAddr]) -> Vec<u8> {
    let mut responder = Responder::new(*peer, port);
    responder.start(addresses.to_vec());
    responder.sent().next().unwrap_or_default()
}

/// Every packet `responder` made, and how many and how many bytes.
fn drained(responder: &mut Responder) -> (Vec<Vec<u8>>, usize) {
    let sent: Vec<Vec<u8>> = responder.sent().collect();
    let bytes = sent.iter().map(Vec::len).sum();
    (sent, bytes)
}

fn found(responder: &mut Responder, peer: &Key) -> Option<Vec<SocketAddr>> {
    responder
        .seen()
        .filter_map(|seen| match seen {
            Seen::Found { key, addresses } if key == *peer => Some(addresses),
            _ => None,
        })
        .next_back()
}

/// The responder under probe, wanting `wanted`, its browse started and its own packets drained.
fn fresh(wanted: &[Key]) -> Responder {
    let mut responder = Responder::new(key(1), 4000);
    responder.start(vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))]);
    responder.browse(wanted, &[]);
    responder.sent().for_each(drop);
    responder.seen().for_each(drop);
    responder
}

fn probe() -> bool {
    let mut held = true;
    held &= chain();
    held &= long();
    held &= empty();
    held &= foreign();
    held &= flood();
    held &= addresses();
    held &= family();
    held &= split();
    held &= invented();
    held &= wanted();
    held &= moved();
    held &= instances();
    held &= idle();
    held &= pingpong();
    held &= mutated();
    println!("mdns probe: {}", if held { "pass" } else { "FAIL" });
    held
}

fn verdict(case: &str, held: bool, counted: &str) -> bool {
    println!(
        "gate mdns {case}: {} ({counted})",
        if held { "pass" } else { "FAIL" }
    );
    held
}

/// Questions each named by a pointer to the name of the question before, from `local.` at the
/// first: question `n` walks `n` pointers, so a packet of `q` such questions walks `q²/2`.
fn chain() -> bool {
    let mut wire = Wire::new(0, [0; 4]);
    let mut previous = wire.at();
    wire.name(&[b"local"]);
    wire.question(PTR);
    let mut questions: u16 = 1;
    while wire.0.len() + 6 <= 9000 {
        let at = wire.at();
        wire.pointer(previous);
        wire.question(PTR);
        previous = at;
        questions += 1;
    }
    wire.0[4..6].copy_from_slice(&questions.to_be_bytes());
    let mut responder = fresh(&[]);
    let before = responder.walked();
    responder.packet(&wire.0, 1);
    let after = responder.walked();
    let names = after[0] - before[0];
    let steps = after[1] - before[1];
    let per = steps / names.max(1);
    verdict(
        "chain",
        steps <= 128 * 128 * 2,
        &format!(
            "{} bytes, {questions} questions: {names} names read, {steps} labels and pointers walked, {per} a name",
            wire.0.len()
        ),
    )
}

/// How many names a fresh responder reads of a question about `prefix` under the service.
fn read(prefix: &[&[u8]]) -> u64 {
    let mut wire = Wire::new(0, [1, 0, 0, 0]);
    wire.name(&[prefix, &SERVICE].concat());
    wire.question(PTR);
    let mut responder = fresh(&[]);
    let before = responder.walked()[0];
    responder.packet(&wire.0, 1);
    responder.walked()[0] - before
}

/// A name of 256 octets in a question about the service, then labels of 64 and 63 octets.
fn long() -> bool {
    let a63 = [b'a'; 63];
    let over: [&[u8]; 4] = [&a63, &a63, &a63, &[b'b'; 34]];
    let under: [&[u8]; 4] = [&a63, &a63, &a63, &[b'b'; 33]];
    let octets = |prefix: &[&[u8]]| wire_name(&[prefix, &SERVICE].concat()).len();
    let (over_read, under_read) = (read(&over), read(&under));
    let mut held = verdict(
        "long",
        over_read == 0 && under_read == 1,
        &format!(
            "a {}-octet name read {over_read} times, a {}-octet one {under_read}: RFC 1035's 255",
            octets(&over),
            octets(&under)
        ),
    );
    let label64 = {
        let mut wire = Wire::new(0, [1, 0, 0, 0]);
        wire.0.push(64);
        wire.0.extend_from_slice(&[b'a'; 64]);
        wire.name(&SERVICE);
        wire.question(PTR);
        let mut responder = fresh(&[]);
        responder.packet(&wire.0, 1);
        responder.walked()[0]
    };
    let label63 = read(&[&a63]);
    held &= verdict(
        "label",
        label64 == 0 && label63 == 1,
        &format!("a 64-octet label read {label64} times, a 63-octet one {label63}"),
    );
    held
}

/// A response whose PTR has no data, followed by a record whose name is an instance of the
/// service: read as the PTR's data, it would name that instance.
fn empty() -> bool {
    let mut wire = Wire::new(RESPONSE, [0, 2, 0, 0]);
    wire.name(&SERVICE);
    wire.record(PTR, false, 4500, &[]);
    wire.name(&labels(b"ghost", &SERVICE));
    wire.record(A, true, 120, &[10, 0, 0, 9]);
    let mut responder = fresh(&[key(99)]);
    responder.packet(&wire.0, 1);
    let (sent, bytes) = drained(&mut responder);
    let [instances, _, _] = responder.held();
    verdict(
        "empty",
        sent.is_empty() && instances == 0,
        &format!(
            "an empty PTR: {} packets ({bytes} bytes) asked, {instances} instances held",
            sent.len()
        ),
    )
}

/// A PTR of the service naming `evil.example.com`.
fn foreign() -> bool {
    let mut wire = Wire::new(RESPONSE, [0, 1, 0, 0]);
    wire.name(&SERVICE);
    wire.record(PTR, false, 4500, &wire_name(&[b"evil", b"example", b"com"]));
    let mut responder = fresh(&[key(99)]);
    responder.packet(&wire.0, 1);
    let (sent, bytes) = drained(&mut responder);
    let [instances, _, _] = responder.held();
    verdict(
        "foreign",
        sent.is_empty() && instances == 0,
        &format!(
            "a PTR outside the service: {} packets ({bytes} bytes) asked, {instances} instances held",
            sent.len()
        ),
    )
}

/// 100 packets of 100 new instance names each, their PTRs alone, each name a pointer to the
/// service's, to a responder wanting a key none of them names: what it sends back and holds
/// after.
fn flood() -> bool {
    let mut responder = fresh(&[key(99)]);
    let mut received = 0;
    let mut sent_packets = 0;
    let mut sent_bytes = 0;
    let mut largest = 0;
    for round in 0..100u32 {
        let mut wire = Wire::new(RESPONSE, [0, 100, 0, 0]);
        let service = wire.at();
        for name in 0..100u32 {
            if name == 0 {
                wire.name(&SERVICE);
            } else {
                wire.pointer(service);
            }
            let label = format!("{round}x{name}");
            let mut data = vec![label.len() as u8];
            data.extend_from_slice(label.as_bytes());
            data.extend_from_slice(&(0xC000 | service).to_be_bytes());
            wire.record(PTR, false, 4500, &data);
        }
        received += wire.0.len();
        responder.packet(&wire.0, 1);
        let (sent, bytes) = drained(&mut responder);
        sent_packets += sent.len();
        sent_bytes += bytes;
        largest = largest.max(sent.iter().map(Vec::len).max().unwrap_or(0));
    }
    let [instances, hosts, _] = responder.held();
    verdict(
        "flood",
        sent_packets <= 100 && largest <= 9000 && instances == 0,
        &format!(
            "100 packets, 10000 names, {received} bytes in: {sent_packets} packets sent, {sent_bytes} bytes ({:.2}x), largest {largest}; {instances} instances and {hosts} hosts held",
            sent_bytes as f64 / received as f64
        ),
    )
}

/// One peer held with one address, then 100 packets of 50 new A records each for its host,
/// without the cache-flush bit: what the responder holds and reports after.
fn addresses() -> bool {
    let peer = key(2);
    let mut responder = fresh(&[peer]);
    responder.packet(
        &announced(&peer, 5000, &[IpAddr::V4(Ipv4Addr::new(10, 1, 0, 1))]),
        1,
    );
    responder.seen().for_each(drop);
    let host = peer.label();
    for round in 0..100u8 {
        let mut wire = Wire::new(RESPONSE, [0, 50, 0, 0]);
        for at in 0..50u8 {
            wire.name(&[host.as_bytes(), b"local"]);
            wire.record(A, false, 120, &[10, 2, round, at]);
        }
        responder.packet(&wire.0, 1);
    }
    let reported = found(&mut responder, &peer).map_or_default(|addresses| addresses.len());
    let [_, _, held] = responder.held();
    verdict(
        "addresses",
        held <= 50,
        &format!(
            "100 packets of 50 new A records: {held} addresses held, the last report {reported}"
        ),
    )
}

/// A peer held at an IPv4 and a global IPv6 address, then a cache-flush AAAA naming only a
/// link-local address, which a dial cannot use: its IPv6 address goes, its IPv4 stays.
fn family() -> bool {
    let peer = key(3);
    let mut responder = fresh(&[peer]);
    let v4 = IpAddr::V4(Ipv4Addr::new(10, 3, 0, 1));
    let v6 = IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1));
    responder.packet(&announced(&peer, 5000, &[v4, v6]), 1);
    let before = found(&mut responder, &peer).unwrap_or_default();
    let host = peer.label();
    let mut wire = Wire::new(RESPONSE, [0, 1, 0, 0]);
    wire.name(&[host.as_bytes(), b"local"]);
    wire.record(
        AAAA,
        true,
        120,
        &Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1).octets(),
    );
    responder.packet(&wire.0, 1);
    let after = found(&mut responder, &peer).unwrap_or_else(|| before.clone());
    let kept: Vec<IpAddr> = after.iter().map(SocketAddr::ip).collect();
    verdict(
        "family",
        before.len() == 2 && kept == [v4],
        &format!(
            "{} addresses before a flushing link-local AAAA, {kept:?} after",
            before.len()
        ),
    )
}

/// A peer whose host answers on two interfaces, each packet naming with the cache-flush bit the
/// address valid on its own (RFC 6762 14): both are held, and a later packet on one interface
/// replaces that interface's alone.
fn split() -> bool {
    let peer = key(8);
    let mut responder = fresh(&[peer]);
    let first = IpAddr::V4(Ipv4Addr::new(10, 8, 0, 1));
    let second = IpAddr::V4(Ipv4Addr::new(10, 9, 0, 1));
    let moved = IpAddr::V4(Ipv4Addr::new(10, 8, 0, 2));
    responder.packet(&announced(&peer, 5000, &[first]), 1);
    responder.packet(&announced(&peer, 5000, &[second]), 2);
    let both = found(&mut responder, &peer).unwrap_or_default();
    responder.packet(&announced(&peer, 5000, &[moved]), 1);
    let after = found(&mut responder, &peer).unwrap_or_default();
    let ips = |found: &[SocketAddr]| found.iter().map(SocketAddr::ip).collect::<Vec<_>>();
    verdict(
        "split",
        ips(&both) == [first, second] && ips(&after) == [moved, second],
        &format!(
            "a host on two interfaces, a packet each: {:?} held; a new address on the first: {:?}",
            ips(&both),
            ips(&after)
        ),
    )
}

/// The key a made-up instance names: `n`'s bytes after a prefix no probe key has.
fn made(n: u32) -> Key {
    let mut key = [0x7e; 32];
    key[1..5].copy_from_slice(&n.to_be_bytes());
    Key(key)
}

/// A PTR, SRV and TXT of `peer`, as a responder that leaves its host's addresses for a second
/// packet sends them: the SRV and TXT of an instance under its own label.
fn described(peer: &Key) -> Vec<u8> {
    let label = peer.label();
    let instance = labels(label.as_bytes(), &SERVICE);
    let mut wire = Wire::new(RESPONSE, [0, 2, 0, 0]);
    wire.name(&SERVICE);
    wire.record(PTR, false, 4500, &wire_name(&instance));
    wire.name(&instance);
    wire.record(TXT, true, 4500, &txt(&format!("k={label}")));
    wire.0
}

/// 10,000 made-up keys, half announced whole and half as a PTR and TXT alone, to a responder
/// that wants one key none of them is; then that key's announcement.
fn invented() -> bool {
    let wanted = key(9);
    let mut responder = fresh(&[wanted]);
    let mut received = 0;
    let mut packets = 0;
    let mut sent_bytes = 0;
    for n in 0..10_000u32 {
        let packet = if n % 2 == 0 {
            announced(&made(n), 5000, &[IpAddr::V4(Ipv4Addr::new(10, 10, 0, 1))])
        } else {
            described(&made(n))
        };
        received += packet.len();
        packets += 1;
        responder.packet(&packet, 1);
        sent_bytes += drained(&mut responder).1;
    }
    let reports = responder
        .seen()
        .filter(|seen| matches!(seen, Seen::Found { .. }))
        .count();
    let [unwanted, hosts, addresses] = responder.held();
    responder.packet(
        &announced(&wanted, 5000, &[IpAddr::V4(Ipv4Addr::new(10, 9, 0, 9))]),
        1,
    );
    let [held, _, _] = responder.held();
    let reported = found(&mut responder, &wanted).is_some();
    verdict(
        "invented",
        unwanted == 0 && reports == 0 && held == 1 && reported,
        &format!(
            "{packets} packets of 10000 made-up keys, {received} bytes in: {unwanted} instances, {hosts} hosts and {addresses} addresses held, {reports} reported; {sent_bytes} bytes sent ({:.3} a packet); then the wanted key's announcement: {held} held, reported {reported}",
            sent_bytes as f64 / f64::from(packets)
        ),
    )
}

/// A peer announces itself to a responder that browses for another key and does not want its
/// own, which holds nothing; then the key is wanted, the running browse asks for its instance
/// without starting over, and the peer's answer to that question is held.
fn wanted() -> bool {
    let key = key(10);
    let mut peer = Responder::new(key, 5010);
    peer.start(vec![IpAddr::V4(Ipv4Addr::new(10, 10, 1, 1))]);
    let announcement = peer.sent().next().unwrap_or_default();
    let mut responder = fresh(&[made(0)]);
    responder.packet(&announcement, 1);
    let [before, _, _] = responder.held();
    let unwanted = found(&mut responder, &key).is_some();
    responder.browse(&[key], &[]);
    let browsed = responder.seen().any(|seen| matches!(seen, Seen::Browsed));
    let (asked, _) = drained(&mut responder);
    for question in &asked {
        peer.packet(question, 1);
    }
    let answers: Vec<Vec<u8>> = peer.sent().collect();
    for answer in &answers {
        responder.packet(answer, 1);
    }
    let [after, _, _] = responder.held();
    let addresses = found(&mut responder, &key).map_or_default(|found| found.len());
    verdict(
        "wanted",
        before == 0 && !unwanted && !browsed && after == 1 && addresses == 1,
        &format!(
            "not wanted: {before} instances held, reported {unwanted}; wanted: started over {browsed}, {} questions asked, {} answers, {after} instances held, {addresses} addresses reported",
            asked.len(),
            answers.len()
        ),
    )
}

/// A responder holding `count` wanted keys' instances, each announced, then one more key wanted
/// (its peer answering the question that asks for it) and one dropped: whether either move
/// started the browse over, the instances held after each, and the packets and bytes each sent.
fn move_cost(count: u32) -> (bool, [usize; 2], [usize; 2], [usize; 2]) {
    let keys: Vec<Key> = (0..count).map(made).collect();
    let mut responder = fresh(&keys);
    for (n, key) in keys.iter().enumerate() {
        let [_, _, high, low] = u32::try_from(n).unwrap_or(u32::MAX).to_be_bytes();
        let announcement = announced(key, 6000, &[IpAddr::V4(Ipv4Addr::new(10, 20, high, low))]);
        responder.packet(&announcement, 1);
    }
    responder.seen().for_each(drop);
    let joined = made(count);
    let mut peer = Responder::new(joined, 6001);
    peer.start(vec![IpAddr::V4(Ipv4Addr::new(10, 21, 0, 1))]);
    peer.sent().for_each(drop);
    responder.browse(&[joined], &[]);
    let mut restarted = responder.seen().any(|seen| matches!(seen, Seen::Browsed));
    let (asked, added_bytes) = drained(&mut responder);
    for question in &asked {
        peer.packet(question, 1);
    }
    for answer in peer.sent() {
        responder.packet(&answer, 1);
    }
    let [added, _, _] = responder.held();
    let gone = keys.first().copied().unwrap_or(joined);
    responder.browse(&[], &[gone]);
    restarted |= responder.seen().any(|seen| matches!(seen, Seen::Browsed));
    let (left, dropped_bytes) = drained(&mut responder);
    let [dropped, _, _] = responder.held();
    (
        restarted,
        [added, dropped],
        [asked.len(), left.len()],
        [added_bytes, dropped_bytes],
    )
}

fn moved() -> bool {
    let [small, large] = [100, 1000].map(move_cost);
    let held = !small.0
        && !large.0
        && small.1 == [101, 100]
        && large.1 == [1001, 1000]
        && small.2 == large.2
        && small.3 == large.3;
    verdict(
        "moved",
        held,
        &format!(
            "D=100: started over {}, held {:?} after the add and the drop, packets {:?}, bytes {:?}; D=1000: started over {}, held {:?}, packets {:?}, bytes {:?}",
            small.0, small.1, small.2, small.3, large.0, large.1, large.2, large.3
        ),
    )
}

/// What `claimed` counted: the blocks and bytes a report allocated, the instances held, and the
/// key's last report.
struct Claimed {
    blocks: u64,
    bytes: u64,
    held: usize,
    reported: Vec<SocketAddr>,
}

/// `count` forged instance names claiming one wanted key on one interface, each with its own host
/// and address, then the key's real announcement, then one packet moving the real host's
/// address: what that packet costs, and what is held and reported after.
fn claimed(count: u8) -> Claimed {
    let peer = key(11);
    let mut responder = fresh(&[peer]);
    let label = peer.label();
    for n in 0..count {
        let name = format!("claim{n}");
        let host = format!("host{n}");
        let instance = labels(name.as_bytes(), &SERVICE);
        let mut wire = Wire::new(RESPONSE, [0, 4, 0, 0]);
        wire.name(&SERVICE);
        wire.record(PTR, false, 4500, &wire_name(&instance));
        wire.name(&instance);
        wire.record(SRV, true, 120, &srv(5000, &[host.as_bytes(), b"local"]));
        wire.name(&instance);
        wire.record(TXT, true, 4500, &txt(&format!("k={label}")));
        wire.name(&[host.as_bytes(), b"local"]);
        wire.record(A, true, 120, &[10, 11, 0, n]);
        responder.packet(&wire.0, 1);
    }
    responder.packet(
        &announced(&peer, 5011, &[IpAddr::V4(Ipv4Addr::new(10, 11, 1, 1))]),
        1,
    );
    responder.seen().for_each(drop);
    responder.sent().for_each(drop);
    let mut wire = Wire::new(RESPONSE, [0, 1, 0, 0]);
    wire.name(&[label.as_bytes(), b"local"]);
    wire.record(A, true, 120, &[10, 12, 0, 1]);
    let (usage, ()) = HEAP.measure(|| responder.packet(&wire.0, 1));
    let [held, _, _] = responder.held();
    Claimed {
        blocks: usage.blocks,
        bytes: usage.allocated,
        held,
        reported: found(&mut responder, &peer).unwrap_or_default(),
    }
}

fn instances() -> bool {
    let (one, many) = (claimed(1), claimed(100));
    let real = [SocketAddr::new(
        IpAddr::V4(Ipv4Addr::new(10, 12, 0, 1)),
        5011,
    )];
    verdict(
        "instances",
        one.held == 1
            && many.held == 1
            && one.reported == real
            && many.reported == real
            && many.blocks <= one.blocks
            && many.bytes <= one.bytes,
        &format!(
            "1 forged instance of the key, then its announcement: {} held, a report {} blocks, {} bytes, {} addresses, the real one alone {}; 100 forged: {} held, {} blocks, {} bytes ({:.2}x), {} addresses, the real one alone {}",
            one.held,
            one.blocks,
            one.bytes,
            one.reported.len(),
            one.reported == real,
            many.held,
            many.blocks,
            many.bytes,
            many.bytes as f64 / one.bytes.max(1) as f64,
            many.reported.len(),
            many.reported == real
        ),
    )
}

/// A responder wanting no key: its start sends the advertisement alone, its browse asks
/// nothing, 100 PTRs of new instances alone are asked nothing of, and a question about its own
/// advertisement is still answered.
fn idle() -> bool {
    let mut responder = Responder::new(key(1), 4000);
    responder.start(vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))]);
    let (started, _) = drained(&mut responder);
    responder.browse(&[], &[]);
    let (browsed, _) = drained(&mut responder);
    let mut wire = Wire::new(RESPONSE, [0, 100, 0, 0]);
    let service = wire.at();
    for name in 0..100u32 {
        if name == 0 {
            wire.name(&SERVICE);
        } else {
            wire.pointer(service);
        }
        let label = format!("idle{name}");
        let mut data = vec![label.len() as u8];
        data.extend_from_slice(label.as_bytes());
        data.extend_from_slice(&(0xC000 | service).to_be_bytes());
        wire.record(PTR, false, 4500, &data);
    }
    responder.packet(&wire.0, 1);
    let (asked, asked_bytes) = drained(&mut responder);
    let mut question = Wire::new(0, [1, 0, 0, 0]);
    question.name(&SERVICE);
    question.question(PTR);
    responder.packet(&question.0, 1);
    let (answered, _) = drained(&mut responder);
    verdict(
        "idle",
        started.len() == 1 && browsed.is_empty() && asked.is_empty() && answered.len() == 1,
        &format!(
            "no key wanted: {} packets sent at start, {} at its browse, {} ({asked_bytes} bytes) for 100 PTRs alone; a question about its advertisement answered with {}",
            started.len(),
            browsed.len(),
            asked.len(),
            answered.len()
        ),
    )
}

/// Two responders hearing each other and themselves, as the group loops a packet back, until
/// neither sends; then a third that answers every question with an SRV and the TXT of the
/// prober's own key, as a responder that renamed a stale copy of it would.
fn pingpong() -> bool {
    let mut a = Responder::new(key(4), 4004);
    let mut b = Responder::new(key(5), 4005);
    a.start(vec![IpAddr::V4(Ipv4Addr::new(10, 4, 0, 1))]);
    b.start(vec![IpAddr::V4(Ipv4Addr::new(10, 5, 0, 1))]);
    a.browse(&[key(5)], &[]);
    b.browse(&[key(4)], &[]);
    let mut queue: Vec<Vec<u8>> = a.sent().chain(b.sent()).collect();
    let mut packets = queue.len();
    let mut rounds = 0;
    while !queue.is_empty() && rounds < 1000 {
        rounds += 1;
        let mut next = Vec::new();
        for packet in &queue {
            a.packet(packet, 1);
            b.packet(packet, 1);
            next.extend(a.sent());
            next.extend(b.sent());
        }
        packets += next.len();
        queue = next;
    }
    let met = found(&mut a, &key(5)).is_some() && found(&mut b, &key(4)).is_some();
    let mut held = verdict(
        "pingpong",
        queue.is_empty() && met,
        &format!(
            "two responders: {packets} packets in {rounds} rounds, then quiet; each found the other: {met}"
        ),
    );
    let own = key(6);
    let mut prober = Responder::new(own, 4006);
    prober.start(vec![IpAddr::V4(Ipv4Addr::new(10, 6, 0, 1))]);
    prober.sent().for_each(drop);
    let renamed: &[u8] = b"renamed (2)";
    let answer = {
        let mut wire = Wire::new(RESPONSE, [0, 3, 0, 0]);
        wire.name(&SERVICE);
        wire.record(PTR, false, 4500, &wire_name(&labels(renamed, &SERVICE)));
        wire.name(&labels(renamed, &SERVICE));
        wire.record(SRV, true, 120, &srv(4006, &[b"stale", b"local"]));
        wire.name(&labels(renamed, &SERVICE));
        wire.record(TXT, true, 4500, &txt(&format!("k={}", own.label())));
        wire.0
    };
    let mut asked = 0;
    let mut rounds = 0;
    prober.packet(&answer, 1);
    loop {
        let sent: Vec<Vec<u8>> = prober.sent().collect();
        if sent.is_empty() || rounds == 1000 {
            break;
        }
        rounds += 1;
        asked += sent.len();
        prober.packet(&answer, 1);
    }
    held &= verdict(
        "own",
        asked <= 1 && rounds < 1000,
        &format!(
            "a peer answering with the prober's own key: {asked} questions asked in {rounds} rounds"
        ),
    );
    held
}

/// A deterministic xorshift, so every run mutates the same packets.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % (bound.max(1) as u64)) as usize
    }
}

/// An announcement, a query and a compressed response, the packets `mutated` mutates.
fn seeds() -> [Vec<u8>; 3] {
    let peer = key(7);
    let compressed = {
        let mut wire = Wire::new(RESPONSE, [0, 4, 0, 0]);
        let service = wire.at();
        wire.name(&SERVICE);
        let instance = wire.at() + 10;
        let mut data = vec![4];
        data.extend_from_slice(b"peer");
        data.extend_from_slice(&(0xC000 | service).to_be_bytes());
        wire.record(PTR, false, 4500, &data);
        wire.pointer(instance);
        let mut data = vec![0, 0, 0, 0, 0x13, 0x88, 4];
        data.extend_from_slice(b"host");
        data.extend_from_slice(&(0xC000 | (service + 22)).to_be_bytes());
        wire.record(SRV, true, 120, &data);
        wire.pointer(instance);
        wire.record(TXT, true, 4500, &txt(&format!("k={}", peer.label())));
        wire.name(&[b"host", b"local"]);
        wire.record(A, true, 120, &[10, 7, 0, 1]);
        wire.0
    };
    let query = {
        let mut wire = Wire::new(0, [2, 0, 0, 0]);
        let service = wire.at();
        wire.name(&SERVICE);
        wire.question(PTR);
        wire.0.extend_from_slice(&[4, b'p', b'e', b'e', b'r']);
        wire.pointer(service);
        wire.question(SRV);
        wire.0
    };
    [
        announced(
            &peer,
            5000,
            &[
                IpAddr::V4(Ipv4Addr::new(10, 7, 0, 2)),
                IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 7)),
            ],
        ),
        query,
        compressed,
    ]
}

/// What each seed costs whole, on a fresh responder.
fn whole(seeds: &[Vec<u8>; 3]) {
    let whole: Vec<String> = seeds
        .iter()
        .map(|seed| {
            let mut responder = fresh(&[key(7)]);
            let (usage, ()) = HEAP.measure(|| responder.packet(seed, 1));
            let (sent, _) = drained(&mut responder);
            format!(
                "{} bytes: {} blocks, {} bytes, {} sent",
                seed.len(),
                usage.blocks,
                usage.allocated,
                sent.len()
            )
        })
        .collect();
    println!(
        "mdns seeds: an announcement {}; a query {}; a compressed response {}",
        whole[0], whole[1], whole[2]
    );
}

/// Packets mutated from an announcement, a query and a compressed response: flipped bits,
/// random bytes, counts of 65535, compression pointers written anywhere, labels of 63 and 64,
/// truncation. Every one reaches one responder, so what it holds grows as the packets teach it.
fn mutated() -> bool {
    let seeds = seeds();
    whole(&seeds);
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let mut responder = fresh(&[key(7)]);
    let mut most = (0, 0);
    let mut total = (0, 0);
    let mut largest_sent = 0;
    let mut most_sent = 0;
    let mut crashed = 0;
    for _ in 0..MUTATED {
        let mut packet = seeds[random.below(seeds.len())].clone();
        for _ in 0..=random.below(4) {
            let at = random.below(packet.len());
            match random.below(7) {
                0 => packet[at] ^= 1 << random.below(8),
                1 => packet[at] = random.next() as u8,
                2 => {
                    let count = 4 + 2 * random.below(4);
                    packet[count] = 0xff;
                    packet[count + 1] = 0xff;
                }
                3 if at + 1 < packet.len() => {
                    let to = random.below(packet.len());
                    packet[at] = 0xC0 | ((to >> 8) as u8 & 0x3F);
                    packet[at + 1] = to as u8;
                }
                4 => packet[at] = if random.below(2) == 0 { 63 } else { 64 },
                5 => packet.truncate(at.max(12)),
                _ => packet[at] = 0,
            }
        }
        let (usage, outcome) = HEAP.measure(|| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                responder.packet(&packet, 1);
            }))
        });
        if outcome.is_err() {
            crashed += 1;
        }
        let (sent, _) = drained(&mut responder);
        most_sent = most_sent.max(sent.len());
        largest_sent = largest_sent.max(sent.iter().map(Vec::len).max().unwrap_or(0));
        responder.seen().for_each(drop);
        most = (most.0.max(usage.blocks), most.1.max(usage.allocated));
        total = (total.0 + usage.blocks, total.1 + usage.allocated);
    }
    let [instances, hosts, addresses] = responder.held();
    verdict(
        "mutated",
        crashed == 0 && most_sent <= 1 && largest_sent <= 9000,
        &format!(
            "{MUTATED} packets: {crashed} panics; a packet allocates {:.1} blocks, {:.0} bytes on average, at most {} blocks, {} bytes; at most {most_sent} packet sent a packet, the largest {largest_sent} bytes; {instances} instances, {hosts} hosts, {addresses} addresses held",
            total.0 as f64 / f64::from(MUTATED),
            total.1 as f64 / f64::from(MUTATED),
            most.0,
            most.1
        ),
    )
}
