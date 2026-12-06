//! `fingers`: a room's overlay (docs/spec/sync/peers.yaml, Fingers, Tree) at n = 10 and 100 accounts
//! of one device each, built by `remote::link::fingers` as each end builds it.
//!
//! - **degree**: the links an end holds, least, mean and most, against `2·log₂ n`;
//! - **heads**: what one frame costs the room, every end's links counted: its body once to each
//!   end over Tree, and a head on each link that is not the far end's upstream for its author,
//!   sent by every end holding it. Uncoalesced (one frame a round trip) and in a burst of 8 frames
//!   before an acknowledgement returns, through `Heads`. Held against the 1.6x floor: the bytes a
//!   frame costs over its bodies alone, every author averaged. The body is the smallest a room
//!   frame is: its header with two references, its signature, principal, record id and one part
//!   digest, so every larger frame stands below the ratio reported;
//! - **withheld**: a member next to the author on Tree, holding the most of the room behind it,
//!   withholds every frame and every head without equivocating. Tree alone (the principal
//!   session's rule, which rooms had before this overlay) leaves every end behind it without the
//!   frame; with heads, each honest end that hears a head past what it holds moves its upstream
//!   to the link that sent it (`Routes`), so held when no honest end misses the frame.
#![expect(
    clippy::cast_precision_loss,
    reason = "a harness: its shares and ratios are reported, never exact"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::process::ExitCode;

use remote::link::fingers::{HEAD, Head, Heads, Overlay, Routes, Seat};
use sequence::room::{Author, Era, Header, Reference};
use value::Writer;

type Key = [u8; 32];

/// The 1.6x floor: a frame's bytes over its bodies alone (docs/spec/sync/peers.yaml, Fingers).
const FLOOR: f64 = 1.6;
/// A burst of frames written before an acknowledgement returns, for the coalesced column.
const BURST: u32 = 8;

fn key(tag: u8, at: usize) -> Key {
    let mut key = [0; 32];
    key[0] = tag;
    key[1..9].copy_from_slice(&(at as u64).to_le_bytes());
    let mut hasher = value::Hasher::new(value::Domain::AUTHOR);
    hasher.fixed(&key);
    hasher.finish()
}

/// The smallest room frame's bytes: its header with two references, a 64-byte signature, the
/// principal `(writer, counter)`, the record id and one part digest.
fn body() -> usize {
    let author = Author {
        account: 1,
        device: 1,
    };
    let reference = Reference {
        author,
        turn: 1,
        digest: [7; 32],
        era: Era::default(),
        depth: 1,
    };
    let header = Header {
        author,
        turn: 2,
        anchor: 3,
        log: [1; 32],
        era: Era::default(),
        body: [2; 32],
        deletes: Vec::new(),
        references: vec![reference; 2],
        digest: [3; 32],
    };
    let mut out = Writer::new();
    header.encode(&mut out);
    out.finish().len() + 64 + 24 + 32 + 32
}

struct Room {
    devices: Vec<Key>,
    overlay: Overlay,
    /// Each end's upstream for each author: the link its Tree path to the author leaves by.
    upstreams: BTreeMap<Key, BTreeMap<Key, Key>>,
}

impl Room {
    fn new(n: usize) -> Self {
        let room = key(0, n);
        let seats: Vec<Seat> = (0..n)
            .map(|at| Seat {
                root: key(1, at),
                admitted: key(2, at),
                devices: vec![key(3, at)],
            })
            .collect();
        let mut overlay = Overlay::new(room, &seats);
        let devices = overlay.ring().devices().to_vec();
        let upstreams = devices
            .iter()
            .map(|end| (*end, overlay.upstreams(end)))
            .collect();
        Self {
            devices,
            overlay,
            upstreams,
        }
    }

    fn upstream(&self, end: &Key, author: &Key) -> Option<&Key> {
        self.upstreams.get(end).and_then(|hops| hops.get(author))
    }

    /// The heads one frame of `author` sends: one on each link of each end, the author's own
    /// end among them, that is not the far end's upstream for the author.
    fn heads(&self, author: &Key) -> usize {
        self.devices
            .iter()
            .map(|end| {
                self.overlay
                    .links(end)
                    .iter()
                    .filter(|far| *far != author && self.upstream(far, author) != Some(end))
                    .count()
            })
            .sum()
    }

    /// `withholder` sends nothing: the honest ends that end without `author`'s frame, under Tree
    /// alone and with heads moving upstreams; and the moves heads made.
    fn withheld(&self, author: &Key, withholder: &Key) -> (usize, usize, usize) {
        let behind = self
            .devices
            .iter()
            .filter(|end| *end != withholder && self.upstream(author, end) == Some(withholder))
            .count();
        let index: BTreeMap<&Key, usize> = self
            .devices
            .iter()
            .enumerate()
            .map(|(at, key)| (key, at))
            .collect();
        let mut routes: Vec<Routes> = self.devices.iter().map(|_| Routes::default()).collect();
        for (at, end) in self.devices.iter().enumerate() {
            let via = self
                .upstream(end, author)
                .and_then(|hop| index.get(hop))
                .and_then(|hop| u32::try_from(*hop).ok());
            if let Some(routes) = routes.get_mut(at) {
                routes.chose(0, via);
            }
        }
        let mut held: BTreeSet<Key> = BTreeSet::from([*author]);
        let mut next = vec![*author];
        let mut shifted = 0;
        while let Some(holder) = next.pop() {
            if holder == *withholder {
                continue;
            }
            let Some(&from) = index.get(&holder) else {
                continue;
            };
            for far in self.overlay.links(&holder) {
                if held.contains(&far) {
                    continue;
                }
                let takes = self.upstream(&far, author) == Some(&holder);
                let moved = !takes
                    && index
                        .get(&far)
                        .and_then(|at| routes.get_mut(*at))
                        .and_then(|routes| {
                            routes.heard(u32::try_from(from).ok()?, Head { author: 0, turn: 1 })
                        })
                        .is_some();
                shifted += usize::from(moved);
                if takes || moved {
                    held.insert(far);
                    next.push(far);
                }
            }
        }
        let missed = self
            .devices
            .iter()
            .filter(|end| *end != withholder && !held.contains(*end))
            .count();
        (behind, missed, shifted)
    }
}

/// What a burst of `BURST` frames sends on one link through `Heads`: the messages and heads.
fn coalesced() -> (usize, usize) {
    let mut heads = Heads::default();
    let mut messages = 0;
    let mut sent = 0;
    for turn in 1..=BURST {
        if let Some(message) = heads.durable(0, Head { author: 1, turn }) {
            messages += 1;
            sent += message.len();
        }
    }
    while let Some(message) = heads.acked(0) {
        messages += 1;
        sent += message.len();
    }
    (messages, sent)
}

#[expect(clippy::print_stdout, reason = "a harness: its output is its report")]
pub(crate) fn run() -> ExitCode {
    let body = body();
    let (messages, burst_heads) = coalesced();
    println!(
        "fingers: body {body} B, head {HEAD} B; a burst of {BURST} frames sends {burst_heads} head(s) in {messages} message(s) a link"
    );
    let mut held = true;
    for n in [10_usize, 100] {
        let room = Room::new(n);
        let degrees: Vec<usize> = room
            .devices
            .iter()
            .map(|end| room.overlay.links(end).len())
            .collect();
        let least = degrees.iter().copied().min().unwrap_or(0);
        let most = degrees.iter().copied().max().unwrap_or(0);
        let mean = degrees.iter().sum::<usize>() as f64 / n as f64;
        let bound = 2.0 * (n as f64).log2();
        let heads: usize = room.devices.iter().map(|author| room.heads(author)).sum();
        let heads = heads as f64 / n as f64;
        let bodies = ((n - 1) * body) as f64;
        let single = (bodies + heads * HEAD as f64) / bodies;
        let burst = (bodies + heads * HEAD as f64 * burst_heads as f64 / f64::from(BURST)) / bodies;
        let author = room.devices.first().copied().unwrap_or_default();
        let mut sides: BTreeMap<Key, usize> = BTreeMap::new();
        for end in &room.devices {
            if let Some(hop) = room.upstream(&author, end) {
                *sides.entry(*hop).or_default() += 1;
            }
        }
        let withholder = sides
            .iter()
            .max_by_key(|(hop, count)| (**count, **hop))
            .map_or_default(|(hop, _)| *hop);
        let (behind, missed, moves) = room.withheld(&author, &withholder);
        println!(
            "fingers n={n}: degree least {least}, mean {mean:.1}, most {most} (2·log₂ n = {bound:.1}); heads a frame {heads:.1} ({:.0} B) over {} B of bodies: {single:.3}x uncoalesced, {burst:.3}x in a burst of {BURST} (floor {FLOOR}x); withheld: Tree alone leaves {behind} of {} honest end(s) without the frame, heads leave {missed}, after {moves} move(s); Tree walks {}",
            heads * HEAD as f64,
            (n - 1) * body,
            n - 2,
            room.overlay.visits(),
        );
        held &= single <= FLOOR && missed == 0;
    }
    println!("fingers: {}", if held { "held" } else { "RED" });
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
