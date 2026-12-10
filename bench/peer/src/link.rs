//! `link`: what a link costs and refuses beside the rooms' streams (docs/spec/sync/peers.yaml,
//! Dialed, Bounded), the endpoint's and the engine's own.
//!
//! - `socket`: the relay's socket A closes and B is dialed, then A's close and open arrive again
//!   (docs/spec/sync/peers.yaml, Dialed): held when both are dropped as stale and B's own open
//!   opens it.
//! - `idle`: two endpoints linked in process, silent for an hour, then one losing its state and
//!   dialing again (docs/spec/sync/peers.yaml, Connection): held when the silent hour ends no link
//!   and the new link's open ends the old one.
//! - `stream`: the endpoint's relay owing a message of 1 MB and of 10 MB written 64 KB at a time:
//!   the bytes its buffer moved a message byte, held within 2 at both sizes.
//! - `hostile`: bytes that do not decode refuse their link `contract`, and item ids chosen to
//!   collide under `FxHash` cost within 2x an id at 1,000 and 10,000 (docs/spec/sync/peers.yaml,
//!   Bounded).
#![expect(
    clippy::cast_precision_loss,
    reason = "a harness: its shares and ratios are reported, never exact"
)]
#![expect(
    clippy::use_debug,
    reason = "a harness: its report names the faults and clocks it saw"
)]

use std::process::ExitCode;

const MB: usize = 1 << 20;

/// The relay's outgoing buffer owing `length` bytes, its socket taking `write` at a time while
/// the endpoint queues more behind them; the bytes it moved.
fn owe(length: usize, chunk: usize) -> u64 {
    let mut owed = endpoint::Owed::default();
    let mut queued = 0;
    while queued < length {
        let next = chunk.min(length - queued);
        owed.extend(&vec![0x5a; next * 2]);
        queued += next * 2;
        let wrote = chunk.min(owed.owed().len());
        owed.wrote(wrote);
    }
    while !owed.owed().is_empty() {
        let wrote = chunk.min(owed.owed().len());
        owed.wrote(wrote);
    }
    owed.moved
}

/// docs/spec/sync/peers.yaml, Dialed: the relay's socket A opens and closes, socket B is dialed,
/// then A's close and open arrive again. Held when B's wait outlives both and B's own open ends it.
fn socket() -> bool {
    use endpoint::{Config, Endpoint, Held, PROTOCOL, Protocol, Socket, Told, Url};
    let Some(url) = Url::decode("http://127.0.0.1:9/") else {
        return false;
    };
    let config = Config {
        protocol: Protocol {
            contract: "c".to_owned(),
            schema: "s".to_owned(),
        },
        relay: Some((url, None)),
        roots: None,
    };
    let Some(mut at) = Endpoint::new(&[7; 32], config) else {
        return false;
    };
    let now = std::time::Instant::now();
    let mut socket = Socket::new();
    let mut told = Told::default();
    socket.network(&mut at, true, &mut told);
    let Some(a) = told.dial.as_ref().map(|dial| dial.socket) else {
        return false;
    };
    socket.opened(&mut at, now, a, PROTOCOL, &mut told);
    socket.closed(&mut at, now, a, &mut told);
    let mut told = Told::default();
    socket.network(&mut at, true, &mut told);
    let Some(b) = told.dial.as_ref().map(|dial| dial.socket) else {
        return false;
    };
    let dialed = socket.held();
    socket.closed(&mut at, now, a, &mut told);
    let after_close = socket.held();
    socket.opened(&mut at, now, a, PROTOCOL, &mut told);
    let after_open = socket.held();
    socket.opened(&mut at, now, b, PROTOCOL, &mut told);
    let opened = socket.held();
    println!(
        "link socket B {dialed:?}: after A's stale close {after_close:?}, after A's stale open {after_open:?}, after B's open {opened:?}, {} stale dropped",
        socket.stale
    );
    dialed == (Held::Dialed { socket: b })
        && after_close == dialed
        && after_open == dialed
        && opened == (Held::Open { socket: b })
        && socket.stale == 2
}

/// Vendored endpoints in process, each at its address: every datagram one goes to is that
/// endpoint's `datagram`, delivered until none is in flight.
struct Wire {
    ends: Vec<(std::net::SocketAddr, endpoint::Endpoint)>,
    opened: Vec<(usize, endpoint::Link)>,
    ended: Vec<(usize, endpoint::Link, endpoint::Ended)>,
    turns: u64,
}

impl Wire {
    fn settle(&mut self, now: std::time::Instant) {
        let mut flight = Vec::new();
        loop {
            self.turns += 1;
            for (at, (from, end)) in self.ends.iter_mut().enumerate() {
                let from = *from;
                end.drive(now, &mut |to, bytes| {
                    flight.push((from, to, bytes.to_vec()));
                });
                for event in end.events() {
                    match event {
                        endpoint::Event::Opened { link, .. } => self.opened.push((at, link)),
                        endpoint::Event::Ended { link, ended } => {
                            self.ended.push((at, link, ended));
                        }
                        _ => {}
                    }
                }
            }
            if flight.is_empty() || self.turns > 1_000_000 {
                return;
            }
            for (from, to, bytes) in std::mem::take(&mut flight) {
                if let Some((_, end)) = self.ends.iter_mut().find(|(at, _)| *at == to) {
                    end.datagram(now, from, None, bytes::BytesMut::from(&bytes[..]));
                }
            }
        }
    }

    /// Runs every deadline the endpoints ask for up to `until`.
    fn run(&mut self, now: std::time::Instant, until: std::time::Instant) {
        self.settle(now);
        while let Some(due) = self.ends.iter().filter_map(|(_, end)| end.deadline()).min()
            && due <= until
            && self.turns <= 1_000_000
        {
            self.settle(due.max(now));
        }
    }
}

/// docs/spec/sync/peers.yaml, Connection: A dials B in process and the link stays silent for an
/// hour of the endpoints' own deadlines; then B's endpoint loses its state, opens again on the same
/// key and address and dials A. Held when the silent hour ends no link, and the new link's open
/// ends A's old one, whose probe B's new endpoint resets.
fn idle() -> bool {
    use endpoint::{Addr, Config, Endpoint, Protocol};
    let config = || Config {
        protocol: Protocol {
            contract: "c".to_owned(),
            schema: "s".to_owned(),
        },
        relay: None,
        roots: None,
    };
    let (a_at, b_at) = (
        std::net::SocketAddr::from(([10, 0, 0, 1], 1)),
        std::net::SocketAddr::from(([10, 0, 0, 2], 2)),
    );
    let (Some(mut a), Some(b)) = (
        Endpoint::new(&[7; 32], config()),
        Endpoint::new(&[8; 32], config()),
    ) else {
        return false;
    };
    let (a_key, b_key) = (a.key(), b.key());
    let start = std::time::Instant::now();
    let Some(link) = a.dial(
        start,
        &Addr {
            key: b_key,
            direct: vec![b_at],
            relay: false,
        },
    ) else {
        return false;
    };
    let mut wire = Wire {
        ends: vec![(a_at, a), (b_at, b)],
        opened: Vec::new(),
        ended: Vec::new(),
        turns: 0,
    };
    wire.run(start, start + std::time::Duration::from_secs(3_600));
    let opened = wire.opened.len();
    let silent = std::mem::take(&mut wire.ended);
    let restart = start + std::time::Duration::from_secs(3_601);
    let Some(b) = Endpoint::new(&[8; 32], config()) else {
        return false;
    };
    if let Some(end) = wire.ends.get_mut(1) {
        end.1 = b;
    }
    let redialed = wire.ends.get_mut(1).and_then(|(_, b)| {
        b.dial(
            restart,
            &Addr {
                key: a_key,
                direct: vec![a_at],
                relay: false,
            },
        )
    });
    wire.opened.clear();
    wire.run(restart, restart + std::time::Duration::from_secs(60));
    let reopened = wire.opened.len();
    let old = wire
        .ended
        .iter()
        .filter(|(at, ended, _)| *at == 0 && *ended == link)
        .map(|(_, _, why)| *why)
        .collect::<Vec<_>>();
    println!(
        "link idle: {opened} ends opened, an hour silent ended {silent:?}; B restarted and redialed {}: {reopened} ends opened, A's old link ended {old:?}, {} turns ([], 2, [Closed] is the law)",
        redialed.is_some(),
        wire.turns
    );
    opened == 2 && silent.is_empty() && reopened == 2 && old == [endpoint::Ended::Closed]
}

/// docs/spec/sync/peers.yaml, Bounded: bytes that do not decode refuse their link `contract`.
fn undecoded() -> bool {
    let greeted = endpoint::peer::State::Greeted {
        side: endpoint::peer::Side::Dialed,
        peer: endpoint::Key([0; 32]),
        kept: (),
    };
    let (_, effects) = greeted.step(endpoint::peer::Event::Fault(endpoint::peer::Fault::Garbled));
    let effects: Vec<endpoint::peer::Effect> = effects.iter().collect();
    println!(
        "link hostile undecoded: bytes that do not decode give {effects:?} ([Refuse(Contract), Part] is the law)"
    );
    effects
        == [
            endpoint::peer::Effect::Refuse(endpoint::Refusal::Contract),
            endpoint::peer::Effect::Part,
        ]
}

/// An item id that counts each comparison of it with another.
struct Probed(sequence::chunk::items::ItemId);

static PROBES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl std::hash::Hash for Probed {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

impl PartialEq for Probed {
    fn eq(&self, other: &Self) -> bool {
        PROBES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.0 == other.0
    }
}

impl Eq for Probed {}

/// `n` item ids of one writer whose counters, each within 2^53 - 1, give `FxHash`'s finished hash
/// one value in its low 20 bits, hashbrown's bucket, and in its top 7, hashbrown's tag: `FxHash`'s
/// state is `(h + counter) * K`, rotated left 26 as it finishes, so the counter that gives any
/// chosen state is one multiply by K's inverse.
fn colliding(n: usize) -> Vec<sequence::chunk::items::ItemId> {
    use std::hash::BuildHasher as _;
    const K: u64 = 0xf135_7aea_2e62_a9c5;
    let mut inverse = K;
    for _ in 0..5 {
        inverse = inverse.wrapping_mul(2_u64.wrapping_sub(K.wrapping_mul(inverse)));
    }
    let author = sequence::chunk::key::Author::new(
        sequence::chunk::key::Who::Index(1),
        sequence::chunk::key::Minter::Device,
    );
    let id = |counter: i64| sequence::chunk::items::ItemId { author, counter };
    let base = rustc_hash::FxBuildHasher.hash_one(id(0)).rotate_right(26);
    let fixed: u64 = ((1 << 27) - 1) << 31;
    let mut out = Vec::with_capacity(n);
    let mut free = 0_u64;
    while out.len() < n {
        free += 1;
        let state = (free & ((1 << 31) - 1)) | ((free >> 31) << 58) | fixed;
        let counter = state.wrapping_sub(base).wrapping_mul(inverse);
        if let Ok(counter) = i64::try_from(counter)
            && counter > 0
            && counter.cast_unsigned() <= sequence::SAFE
        {
            out.push(id(counter));
        }
    }
    out
}

/// The comparisons the engine's map of item ids makes holding and finding `ids`, each once.
fn probes(ids: &[sequence::chunk::items::ItemId]) -> u64 {
    PROBES.store(0, std::sync::atomic::Ordering::Relaxed);
    let mut map: sequence::chunk::Chosen<Probed, usize> = sequence::chunk::Chosen::default();
    for (at, id) in ids.iter().enumerate() {
        map.insert(Probed(*id), at);
    }
    let missed = ids
        .iter()
        .filter(|id| !map.contains_key(&Probed(**id)))
        .count();
    PROBES.load(std::sync::atomic::Ordering::Relaxed) + missed as u64
}

/// docs/spec/sync/peers.yaml, Bounded: item ids a writer chose to collide under `FxHash`, 1,000
/// and 10,000 of them, in the map a list's and a tree's render and diff hold their ids in: the
/// comparisons an id.
fn collided() -> bool {
    let (small, large) = (colliding(1_000), colliding(10_000));
    let (few, many) = (probes(&small), probes(&large));
    let (each_few, each_many) = (few as f64 / 1_000.0, many as f64 / 10_000.0);
    let ratio = each_many / each_few.max(1.0);
    println!(
        "link hostile collided: chosen ids compared {few} times at 1,000 ({each_few:.1} an id), {many} at 10,000 ({each_many:.1} an id, {ratio:.2}x) (within 2x an id is the law)"
    );
    ratio <= 2.0
}

/// docs/spec/sync/peers.yaml, Bounded: what a hostile end can send a link.
fn hostile() -> bool {
    undecoded() & collided()
}

fn stream() -> bool {
    let mut held = true;
    for length in [MB, 10 * MB] {
        let relayed = owe(length, 64 * 1024);
        let relay = relayed as f64 / length as f64;
        println!(
            "link stream {} MB in 64 KB writes: relay buffer moved {relayed} B ({relay:.3} a byte)",
            length / MB
        );
        held &= relay <= 2.0;
    }
    held
}

const ROWS: [&str; 4] = ["stream", "hostile", "socket", "idle"];

fn row(name: &str) -> Option<bool> {
    Some(match name {
        "stream" => stream(),
        "hostile" => hostile(),
        "socket" => socket(),
        "idle" => idle(),
        _ => return None,
    })
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let name = args.first().map(String::as_str);
    let rows: Vec<(&str, bool)> = match name {
        Some("all") => ROWS
            .into_iter()
            .filter_map(|name| row(name).map(|outcome| (name, outcome)))
            .collect(),
        Some(name) => ROWS
            .into_iter()
            .find(|row| *row == name)
            .and_then(|found| row(found).map(|outcome| (found, outcome)))
            .into_iter()
            .collect(),
        None => Vec::new(),
    };
    if rows.is_empty() {
        eprintln!("usage: bench-peer link stream | hostile | socket | idle | all");
        return ExitCode::FAILURE;
    }
    let mut green = true;
    for (name, outcome) in rows {
        if outcome {
            println!("link {name}: held");
        } else {
            println!("link {name}: RED a gate is not held");
            green = false;
        }
    }
    if green {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
