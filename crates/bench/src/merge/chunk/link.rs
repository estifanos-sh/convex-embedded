//! `chunk link <topology|heal|carry|custody|restart|identity|early|adopt|rank> [seeds]`: arch/p2p-h/lanes-records.md §L,
//! the link machine (`remote::link::Links`) on every member's real store, its links FIFO pipes
//! that carry the bytes it writes one round later, and the deployment one more end that admits
//! each author's records in counter order (docs/spec/sync/peers.yaml, Link, Tree, Chain,
//! Carried, Return). The cases:
//!
//! - `topology`: chain, star, a cycle with chords and a full mesh, 4 and 8 members, N and 10N,
//!   member 0's links down for the middle third: no frame placed before one its author held, one
//!   view, frames and duplicates a record, and no record carried with every lane up;
//! - `heal`: one hot document every member edits, member 0 partitioned: what the heal sends,
//!   frames and bytes, beside the records it lacked, and what coalescing dropped;
//! - `carry`: text, everyone online, 2, 4 and 8 members: the link's bytes a keystroke beside the
//!   push, which no carried record joins;
//! - `custody`: member 0's lane down (one hop carries each of its records), then every lane down
//!   (every member holds each record) until member 1's rises: every record admitted once, in
//!   counter order and after the inserts it read;
//! - `restart`: every lane down, member 0 leaves for good with its records unpushed, then every
//!   other member restarts (its links' memory gone, its store kept) until member 1's lane rises:
//!   every other member's record admitted, though no note names member 0 any more;
//! - `identity`: an author that sends two frames at one counter, and a key the directory does not
//!   name, each refused `identity`;
//! - `early`: a record carried before any note names the author of an insert it read waits for
//!   that note;
//! - `adopt`: an author's later write to a row it inserted, the verdict before the deployment's
//!   answer and the answer first;
//! - `rank`: two members placing one set of frames in opposite orders, then a verdict and
//!   retractions, name one set of ranks.
//!
//! One line a run, then a tally; a run whose check misses fails the gate.

#![expect(
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    reason = "a gate: its counts stay far below 2^52, and one case reads as one function"
)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use remote::link::{Effect, Links};
use serde_json::json;
use storage::push::{Frame, Image, Push, Runtime};
use value::{Object, Value, Writer};

use super::effects::{
    Call, Config, DOCS, DOCUMENTS, Links as Delivery, META, Member, Random, SUMS, Workload, fail,
    id, number,
};
use super::world::Out;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Chain,
    Star,
    Cycle,
    Mesh,
}

impl Shape {
    const fn name(self) -> &'static str {
        match self {
            Self::Chain => "chain",
            Self::Star => "star",
            Self::Cycle => "cycle",
            Self::Mesh => "mesh",
        }
    }

    fn links(self, members: usize) -> BTreeSet<(usize, usize)> {
        let mut out = BTreeSet::new();
        for a in 0..members {
            for b in a + 1..members {
                let joined = match self {
                    Self::Chain => b == a + 1,
                    Self::Star => a == 0,
                    Self::Cycle => {
                        b == a + 1 || (a == 0 && b == members - 1) || b == a + members / 2
                    }
                    Self::Mesh => true,
                };
                if joined {
                    out.insert((a, b));
                }
            }
        }
        out
    }
}

#[derive(Clone, Copy)]
struct Run {
    members: usize,
    records: usize,
    workload: Workload,
    shape: Shape,
    /// Member 0's links are down for the middle third.
    partition: bool,
    /// Lanes down: none, member 0's, or every member's until the last quarter.
    lanes: Lanes,
    /// Member 1 sends a second frame at one of its counters to member 2.
    equivocate: bool,
    /// Member 0 leaves for good a third of the way in, its records unpushed, and every other
    /// member restarts four rounds later: its links' memory goes, its store stays.
    restart: bool,
    seed: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lanes {
    Up,
    AuthorDown,
    AllDown,
}

fn key(member: usize) -> [u8; 32] {
    let mut key = [0_u8; 32];
    key[0] = 0xce;
    key[1] = u8::try_from(member).unwrap_or(u8::MAX);
    key
}

/// The outbox record its frame came from, as the push wire carries it: its args are empty, its
/// inserts, field rows and images the frame's (format (a) carries the record whole).
fn record(frame: &Frame) -> Push {
    Push {
        mutation_id: format!("m{}-{}", frame.author, frame.counter),
        logical_fingerprint: "0".repeat(64),
        commit_seq: i64::try_from(frame.counter).unwrap_or(i64::MAX),
        runtime: Runtime {
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            contract_id: "0".repeat(64),
        },
        runtime_at: 0,
        function_name: "docs:call".to_owned(),
        args: Value::Object(Object::new()),
        id_paths: Vec::new(),
        mutation_time: 0.0,
        local_schedules: Vec::new(),
        inserts: frame.inserts.clone(),
        counter: frame.counter,
        clock: 0,
        minted: 0,
        fields: frame.fields.clone(),
        held: Vec::new(),
        uploads: 0,
        files: Vec::new(),
        after_images: frame.images.clone(),
        unset: frame.unset.clone(),
        revision_checkpoints: Vec::new(),
    }
}

fn encoded(push: &Push) -> u64 {
    let mut out = Writer::new();
    push.encode(&mut out);
    out.finish().len() as u64
}

/// The deployment's end: each author's records admitted in counter order.
#[derive(Default)]
struct Deployment {
    ready: BTreeMap<u32, u64>,
    pushed: u64,
    again: u64,
    gaps: u64,
    early: u64,
}

impl Deployment {
    fn push(&mut self, author: u32, counter: u64, frame: Option<&Frame>) -> bool {
        self.pushed += 1;
        let ready = self.ready.get(&author).copied().unwrap_or_default();
        if counter <= ready {
            self.again += 1;
            return true;
        }
        if counter != ready + 1 {
            self.gaps += 1;
            return false;
        }
        if let Some(frame) = frame {
            for need in &frame.needs {
                if self.ready.get(&need.author).copied().unwrap_or_default() < need.counter {
                    self.early += 1;
                }
            }
        }
        self.ready.insert(author, counter);
        true
    }
}

/// Rounds from a record's queuing to each other member's first holding its frame: live (outside
/// the partition and the eight rounds after its heal), the heal's catch-up (rounds after the heal
/// until every member holds what the partition authored), and the most a record authored in the
/// eight rounds after the heal took.
#[derive(Default)]
struct Latency {
    sum: u64,
    count: u64,
    max: u64,
    catch_up: u64,
    window: u64,
}

/// What one upstream an author a receiver chose would do over the heal, from each member's own
/// spanning tree each round (arch/link-upstream.md): the rounds the members' trees differ, the
/// times a member's next hop toward an author moved to another link (an answered switch), and the
/// member-author pairs whose next hop chose them back (a loop, which hears the author from
/// neither), with the longest run of rounds one pair stayed so.
#[derive(Default)]
struct Upstream {
    disagree: u64,
    switches: u64,
    loops: u64,
    longest: u64,
}

impl Upstream {
    fn tally(
        &mut self,
        trees: &[BTreeSet<([u8; 32], [u8; 32])>],
        ups: &mut BTreeMap<(usize, usize), usize>,
        looping: &mut BTreeMap<(usize, usize), u64>,
    ) {
        if trees.windows(2).any(|pair| pair[0] != pair[1]) {
            self.disagree += 1;
        }
        let mut now = BTreeMap::new();
        for (me, tree) in trees.iter().enumerate() {
            for author in 0..trees.len() {
                if author != me
                    && let Some(next) = hop(tree, key(me), key(author))
                {
                    now.insert((me, author), usize::from(next[1]));
                }
            }
        }
        for (pair, next) in &now {
            if ups.get(pair).is_some_and(|before| before != next) {
                self.switches += 1;
            }
            let back = now.get(&(*next, pair.1)) == Some(&pair.0);
            let run = looping.entry(*pair).or_default();
            if back {
                self.loops += 1;
                *run += 1;
                self.longest = self.longest.max(*run);
            } else {
                *run = 0;
            }
        }
        *ups = now;
    }
}

/// The first member past `from` on the path from `from` to `to` in `tree`.
fn hop(tree: &BTreeSet<([u8; 32], [u8; 32])>, from: [u8; 32], to: [u8; 32]) -> Option<[u8; 32]> {
    let mut first: BTreeMap<[u8; 32], [u8; 32]> = BTreeMap::new();
    let mut next = vec![from];
    let mut seen = BTreeSet::from([from]);
    while let Some(at) = next.pop() {
        for (a, b) in tree {
            let far = if *a == at {
                *b
            } else if *b == at {
                *a
            } else {
                continue;
            };
            if seen.insert(far) {
                first.insert(
                    far,
                    if at == from {
                        far
                    } else {
                        first.get(&at).copied()?
                    },
                );
                next.push(far);
            }
        }
    }
    first.get(&to).copied()
}

/// Pushes of a record the deployment already admitted, by how the pusher came to hold it.
#[derive(Default)]
struct Again {
    own: u64,
    custody: u64,
    need: u64,
    unhanded: u64,
    /// Pushed in the round its first push was admitted, before any pusher heard the admission.
    same_round: u64,
}

#[derive(Default)]
struct Tally {
    records: u64,
    keystrokes: u64,
    push_bytes: u64,
    violations: u64,
    /// Violations whose frame the member first placed from a carried record.
    carried_violations: u64,
    holds: u64,
    refused: u64,
    heal_bytes: u64,
    /// Frames written to a link that closed before they crossed it.
    lost: u64,
}

struct Peer {
    member: Member,
    links: Links,
}

/// The messages of one delivered chunk, each length first.
fn messages(bytes: &[u8]) -> Vec<remote::link::wire::Message> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let mut reader = value::Reader::new(bytes.get(at..).unwrap_or_default());
        let Ok(length) = reader.count() else {
            break;
        };
        let start = at + reader.at();
        let Some(body) = bytes.get(start..start + length) else {
            break;
        };
        if let Ok(message) = remote::link::wire::Message::decode(body) {
            out.push(message);
        }
        at = start + length;
    }
    out
}

fn run(config: &Run) -> Out<serde_json::Value> {
    let dir = std::env::temp_dir().join(format!(
        "bench-link-{}-{}-{}-{}",
        config.shape.name(),
        config.members,
        config.records,
        config.seed
    ));
    let text = config.workload == Workload::Text;
    let effects = Config {
        members: config.members,
        records: config.records,
        workload: config.workload,
        links: Delivery::Ordered,
        authz: false,
        poison: false,
        seed: config.seed,
    };
    let mut peers = Vec::new();
    for me in 0..config.members {
        let member = Member::open(&dir, u32::try_from(me).map_err(fail)?, &effects)?;
        member.base(config.members, false, text)?;
        member.store.session().open(member.me).map_err(fail)?;
        let lane = match config.lanes {
            Lanes::Up => true,
            Lanes::AuthorDown => me != 0,
            Lanes::AllDown => false,
        };
        let links = Links::open(&member.store, member.me, key(me), lane).map_err(fail)?;
        peers.push(Peer { member, links });
    }
    let mut ids: BTreeSet<(&'static str, u64)> = BTreeSet::new();
    for doc in 1..=DOCUMENTS {
        ids.insert((DOCS, doc));
        ids.insert((META, doc));
    }
    ids.insert((SUMS, 1));
    let wanted = config.shape.links(config.members);
    let mut open: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut pipes: BTreeMap<(usize, usize), VecDeque<Vec<u8>>> = BTreeMap::new();
    let mut deployment = Deployment::default();
    let mut deps: BTreeMap<(u32, u64), Vec<(u32, u64)>> = BTreeMap::new();
    let mut frames_of: BTreeMap<(u32, u64), Frame> = BTreeMap::new();
    let mut tally = Tally::default();
    let mut random = Random(0x6c69_6e6b ^ (config.seed * 0x1000_0001 + config.members as u64));
    let third = config.records / config.members.max(1) * 2 / 3;
    let healed = third * 2;
    let rises = config.records / config.members.max(1) * 3 / 2;
    let mut round = 0_usize;
    let mut refused_links = BTreeSet::new();
    let mut equivocated = false;
    let mut quiet = 0;
    let mut seen: Vec<BTreeMap<u32, u64>> = vec![BTreeMap::new(); config.members];
    let mut by_carry: Vec<BTreeSet<(u32, u64)>> = vec![BTreeSet::new(); config.members];
    let mut handed: Vec<BTreeMap<(u32, u64), bool>> = vec![BTreeMap::new(); config.members];
    let mut admitted_in: BTreeMap<(u32, u64), usize> = BTreeMap::new();
    let mut again = Again::default();
    let mut authored_at: BTreeMap<(u32, u64), usize> = BTreeMap::new();
    let mut latency = Latency::default();
    let mut upstream = Upstream::default();
    let mut ups: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut looping: BTreeMap<(usize, usize), u64> = BTreeMap::new();
    loop {
        let down = config.partition && round >= third && round < healed;
        let gone = config.restart && round >= third;
        if config.restart && round == third + 4 {
            open.clear();
            pipes.clear();
            for (me, peer) in peers.iter_mut().enumerate().skip(1) {
                let store = &peer.member.store;
                peer.links = Links::open(store, peer.member.me, key(me), false).map_err(fail)?;
                let ready = deployment
                    .ready
                    .get(&peer.member.me)
                    .copied()
                    .unwrap_or_default();
                for (frame, _) in store
                    .session()
                    .frames(peer.member.me, ready)
                    .map_err(fail)?
                {
                    let push = record(&frame);
                    peer.links
                        .queued(store, frame.counter, push)
                        .map_err(fail)?;
                }
            }
        }
        let mut opening = Vec::new();
        let mut closing = Vec::new();
        for pair in &wanted {
            let up = !(refused_links.contains(pair) || (down || gone) && pair.0 == 0);
            match (up, open.contains(pair)) {
                (true, false) => opening.push(*pair),
                (false, true) => closing.push(*pair),
                _ => {}
            }
        }
        for (a, b) in closing {
            open.remove(&(a, b));
            for pipe in [(a, b), (b, a)] {
                for bytes in pipes.remove(&pipe).into_iter().flatten() {
                    tally.lost += messages(&bytes)
                        .iter()
                        .filter(|message| {
                            matches!(message, remote::link::wire::Message::Frame { .. })
                        })
                        .count() as u64;
                }
            }
            for (me, far) in [(a, b), (b, a)] {
                let peer = peers.get_mut(me).ok_or("a peer")?;
                peer.links
                    .ended(&peer.member.store, u32::try_from(far).map_err(fail)?)
                    .map_err(fail)?;
            }
        }
        for (a, b) in opening {
            open.insert((a, b));
            for (me, far) in [(a, b), (b, a)] {
                let peer = peers.get_mut(me).ok_or("a peer")?;
                peer.links
                    .opened(
                        &peer.member.store,
                        u32::try_from(far).map_err(fail)?,
                        key(far),
                        true,
                    )
                    .map_err(fail)?;
            }
        }
        if config.lanes == Lanes::AllDown && round == rises {
            peers.get_mut(1).ok_or("a peer")?.links.lane(true);
        }
        let mut delivered = 0_u64;
        for ((from, to), chunks) in std::mem::take(&mut pipes) {
            let peer = peers.get_mut(to).ok_or("a peer")?;
            peer.member.time(round)?;
            let to_member = to;
            let link = u32::try_from(from).map_err(fail)?;
            for bytes in chunks {
                delivered += bytes.len() as u64;
                for message in messages(&bytes) {
                    if let remote::link::wire::Message::Carried { to, frame, .. } = &message
                        && let Some(handed) = handed.get_mut(to_member)
                    {
                        handed
                            .entry((frame.author, frame.counter))
                            .or_insert_with(|| to.is_some());
                    }
                    if let remote::link::wire::Message::Carried { frame, .. } = message
                        && peer
                            .member
                            .store
                            .session()
                            .frame(frame.author, frame.counter)
                            .map_err(fail)?
                            .is_none()
                        && let Some(carried) = by_carry.get_mut(to)
                    {
                        carried.insert((frame.author, frame.counter));
                    }
                }
                if config.partition && round >= healed && round < healed + 4 {
                    tally.heal_bytes += bytes.len() as u64;
                }
                peer.links
                    .received(&peer.member.store, link, &bytes)
                    .map_err(fail)?;
            }
        }
        for (a, b) in &open {
            for (me, far) in [(*a, *b), (*b, *a)] {
                let peer = peers.get_mut(me).ok_or("a peer")?;
                peer.links
                    .writable(&peer.member.store, u32::try_from(far).map_err(fail)?)
                    .map_err(fail)?;
            }
        }
        let authoring = tally.records < config.records as u64;
        if authoring {
            for from in 0..config.members {
                if tally.records >= config.records as u64 || !random.chance(50) || gone && from == 0
                {
                    continue;
                }
                let peer = peers.get_mut(from).ok_or("a peer")?;
                let counter = tally.records + 1;
                let call = peer.member.pick(config.workload, counter);
                if let Call::Create { doc, .. } = call {
                    ids.insert((DOCS, doc));
                    ids.insert((META, doc));
                }
                let vector = peer.member.store.session().vector().map_err(fail)?;
                peer.member.call(call, round, counter, false)?;
                tally.records += 1;
                tally.keystrokes += u64::from(matches!(call, Call::Key));
                let queued = peer.member.queued()?;
                let frame = peer
                    .member
                    .store
                    .session()
                    .frame(peer.member.me, queued)
                    .map_err(fail)?
                    .ok_or("a queued frame")?;
                let push = record(&frame);
                tally.push_bytes += encoded(&push);
                deps.insert(
                    (peer.member.me, queued),
                    vector
                        .into_iter()
                        .filter(|(author, _)| *author != peer.member.me)
                        .collect(),
                );
                peer.links
                    .queued(&peer.member.store, queued, push)
                    .map_err(fail)?;
                if let Some(sent) = peer
                    .member
                    .store
                    .session()
                    .frame(peer.member.me, queued)
                    .map_err(fail)?
                {
                    frames_of.insert((peer.member.me, queued), sent);
                }
                authored_at.insert((peer.member.me, queued), round);
            }
        }
        if config.equivocate && !equivocated && round == third {
            let author = peers.get(1).ok_or("a peer")?;
            let vector = author.member.store.session().vector().map_err(fail)?;
            let last = vector
                .iter()
                .find(|(of, _)| *of == 1)
                .map_or_default(|(_, counter)| *counter);
            if let Some(mut forged) = author.member.store.session().frame(1, last).map_err(fail)? {
                forged.images.push(Image::Deleted {
                    table: DOCS.to_owned(),
                    row_id: id(DOCS, 2),
                });
                let bytes = remote::link::wire::Message::Frame {
                    prior: None,
                    frame: forged,
                    past: Vec::new(),
                }
                .encode();
                for to in 2..config.members {
                    if open.contains(&(1, to)) {
                        pipes.entry((1, to)).or_default().push_back(bytes);
                        equivocated = true;
                        break;
                    }
                }
            }
        }
        let mut admitted = Vec::new();
        let mut ending = Vec::new();
        for me in 0..config.members {
            let peer = peers.get_mut(me).ok_or("a peer")?;
            let effects: Vec<Effect> = peer.links.effects().collect();
            for effect in effects {
                match effect {
                    Effect::Send { link, bytes } => {
                        let far = usize::try_from(link).map_err(fail)?;
                        let pair = (me.min(far), me.max(far));
                        if open.contains(&pair) {
                            pipes.entry((me, far)).or_default().push_back(bytes);
                        }
                    }
                    Effect::Refuse { link, .. } | Effect::Close { link } => {
                        let far = usize::try_from(link).map_err(fail)?;
                        tally.refused += 1;
                        refused_links.insert((me.min(far), me.max(far)));
                        ending.push((far, me));
                    }
                    Effect::Push { author, counter } => {
                        let frame = frames_of.get(&(author, counter));
                        let before = deployment.again;
                        let took = deployment.push(author, counter, frame);
                        if took {
                            admitted.push((author, counter));
                        }
                        if deployment.again > before {
                            let how = handed
                                .get(me)
                                .and_then(|handed| handed.get(&(author, counter)));
                            match how {
                                _ if author == peer.member.me => again.own += 1,
                                Some(true) => again.need += 1,
                                Some(false) => again.custody += 1,
                                None => again.unhanded += 1,
                            }
                            if admitted_in.get(&(author, counter)) == Some(&round) {
                                again.same_round += 1;
                            }
                        } else if took {
                            admitted_in.entry((author, counter)).or_insert(round);
                        }
                    }
                    Effect::Held { rows } => {
                        tally.holds += 1;
                        for (table, row) in rows {
                            if table != DOCS {
                                continue;
                            }
                            let Some(doc) = number(&row) else {
                                continue;
                            };
                            if peer
                                .member
                                .store
                                .doc()
                                .image(DOCS, &row)
                                .map_err(fail)?
                                .is_some()
                            {
                                peer.member.docs.insert(doc);
                            } else {
                                peer.member.docs.remove(&doc);
                            }
                        }
                    }
                }
            }
        }
        for (author, counter) in admitted {
            for (me, peer) in peers.iter_mut().enumerate() {
                let up = match config.lanes {
                    Lanes::Up => true,
                    Lanes::AuthorDown => me != 0,
                    Lanes::AllDown => me == 1 && round >= rises,
                };
                if up {
                    peer.links.admitted(author, counter);
                }
            }
        }
        for (me, far) in ending {
            let pair = (me.min(far), me.max(far));
            if open.remove(&pair) {
                pipes.remove(&(me, far));
                pipes.remove(&(far, me));
                let peer = peers.get_mut(me).ok_or("a peer")?;
                peer.links
                    .ended(&peer.member.store, u32::try_from(far).map_err(fail)?)
                    .map_err(fail)?;
            }
        }
        if config.partition && round >= healed {
            upstream.tally(
                &peers
                    .iter()
                    .map(|peer| peer.links.spanning())
                    .collect::<Vec<_>>(),
                &mut ups,
                &mut looping,
            );
        }
        for (me, peer) in peers.iter().enumerate() {
            let vector = peer.member.store.session().vector().map_err(fail)?;
            let now: BTreeMap<u32, u64> = vector.iter().copied().collect();
            let before = seen.get_mut(me).ok_or("a member's vector")?;
            for (author, through) in &vector {
                let was = before.get(author).copied().unwrap_or_default();
                if *author == peer.member.me || *through <= was {
                    continue;
                }
                for (frame, _) in peer
                    .member
                    .store
                    .session()
                    .frames(*author, was)
                    .map_err(fail)?
                {
                    if let Some(at) = authored_at.get(&(frame.author, frame.counter)) {
                        let rounds = (round - at) as u64;
                        if !config.partition || *at < third || *at >= healed + 8 {
                            latency.sum += rounds;
                            latency.count += 1;
                            latency.max = latency.max.max(rounds);
                        } else if *at < healed {
                            latency.catch_up =
                                latency.catch_up.max(round.saturating_sub(healed) as u64);
                        } else {
                            latency.window = latency.window.max(rounds);
                        }
                    }
                    for (of, at) in deps
                        .get(&(frame.author, frame.counter))
                        .into_iter()
                        .flatten()
                    {
                        if *of != peer.member.me && now.get(of).copied().unwrap_or_default() < *at {
                            tally.violations += 1;
                            if by_carry.get(me).is_some_and(|carried| {
                                carried.contains(&(frame.author, frame.counter))
                            }) {
                                tally.carried_violations += 1;
                            }
                        }
                    }
                }
            }
            *before = now;
        }
        round += 1;
        quiet = if delivered == 0 && !authoring {
            quiet + 1
        } else {
            0
        };
        let settled = config.lanes != Lanes::AllDown || round > rises;
        if quiet > 2 && settled && pipes.values().all(VecDeque::is_empty) {
            break;
        }
        if round > config.records * 4 + 64 {
            return Err("chunk link: the session never went quiet".to_owned());
        }
    }
    let mut views = BTreeSet::new();
    let mut frames = 0_u64;
    let mut duplicates = 0_u64;
    let mut carried = 0_u64;
    let mut carried_bytes = 0_u64;
    let mut link_bytes = 0_u64;
    let mut frame_bytes = 0_u64;
    let mut coalesced = 0_u64;
    let mut hellos = 0_u64;
    let mut hello_bytes = 0_u64;
    let mut held_records = 0_u64;
    let mut off_tree = 0_u64;
    let mut trees: BTreeSet<(u32, [u8; 32])> = BTreeSet::new();
    for peer in &peers {
        if !(config.restart && peer.member.me == 0) {
            views.insert(peer.member.view(&ids)?);
        }
        let counts = peer.links.counts;
        frames += counts.frames;
        carried += counts.carried;
        carried_bytes += counts.carried_bytes;
        link_bytes += counts.bytes;
        frame_bytes += counts.frame_bytes;
        coalesced += counts.coalesced;
        hellos += counts.hellos;
        hello_bytes += counts.hello_bytes;
        duplicates += counts.duplicates;
        off_tree += counts.off_tree;
        for far in peer.links.tree() {
            let edge = (peer.member.me, far);
            trees.insert(edge);
        }
        let vector: BTreeMap<u32, u64> = peer
            .member
            .store
            .session()
            .vector()
            .map_err(fail)?
            .into_iter()
            .collect();
        for (author, counter) in deps.keys() {
            if *author != peer.member.me
                && !(config.restart && peer.member.me == 0)
                && vector.get(author).copied().unwrap_or_default() < *counter
            {
                held_records += 1;
            }
        }
    }
    let one_sided = trees
        .iter()
        .filter(|(me, far)| {
            let back = (u32::from(far[1]), key(*me as usize));
            !trees.contains(&back)
        })
        .count();
    let records = tally.records.max(1) as f64;
    let admitted: u64 = deployment.ready.values().sum();
    let unadmitted = tally.records.saturating_sub(admitted);
    let mut authored: BTreeMap<u32, u64> = BTreeMap::new();
    for (author, _) in deps.keys() {
        *authored.entry(*author).or_default() += 1;
    }
    let unpushed = |gone: bool| -> u64 {
        authored
            .iter()
            .filter(|(author, _)| (**author == 0) == gone)
            .map(|(author, count)| {
                count.saturating_sub(deployment.ready.get(author).copied().unwrap_or_default())
            })
            .sum()
    };
    std::fs::remove_dir_all(&dir).ok();
    let pushes = json!({
            "pushed": deployment.pushed,
        "again": deployment.again,
        "gaps": deployment.gaps,
        "early": deployment.early,
        "unadmitted": unadmitted,
        "neverPushed": unpushed(false),
        "againOwn": again.own,
        "againCustody": again.custody,
        "againNeed": again.need,
        "againUnhanded": again.unhanded,
        "againSameRound": again.same_round,
        "goneUnpushed": unpushed(true),
    });
    let rounds = json!({
        "liveMean": latency.sum as f64 / latency.count.max(1) as f64,
        "liveMax": latency.max,
        "catchUp": latency.catch_up,
        "windowMax": latency.window,
    });
    Ok(json!({
        "shape": config.shape.name(),
        "members": config.members,
        "records": tally.records,
        "partition": config.partition,
        "lanes": match config.lanes { Lanes::Up => "up", Lanes::AuthorDown => "authorDown", Lanes::AllDown => "allDown" },
        "restart": config.restart,
        "views": views.len(),
        "unheld": held_records,
        "causalViolations": tally.violations,
        "carriedViolations": tally.carried_violations,
        "framesPerRecord": frames as f64 / records,
        "lostFrames": tally.lost,
        "framesFloor": config.members - 1,
        "duplicatesPerRecord": duplicates as f64 / records,
        "offTree": off_tree,
        "treeEdges": trees.len() / 2,
        "treeOneSided": one_sided,
        "coalesced": coalesced,
        "frameBytesPerRecord": frame_bytes as f64 / records,
        "linkBytesPerRecord": link_bytes as f64 / records,
        "hellos": hellos,
        "helloBytes": hello_bytes,
        "carried": carried,
        "carriedBytes": carried_bytes,
        "pushBytesPerRecord": tally.push_bytes as f64 / records,
        "keystrokes": tally.keystrokes,
        "healBytes": tally.heal_bytes,
        "rounds": rounds,
        "upstream": json!({
            "disagreeRounds": upstream.disagree,
            "switches": upstream.switches,
            "loops": upstream.loops,
            "loopRoundsMax": upstream.longest,
        }),
        "holds": tally.holds,
        "refused": tally.refused,
        "deployment": pushes,
    }))
}

pub(super) fn run_case(arguments: &[String]) -> Out<()> {
    let case = arguments.first().map_or("topology", String::as_str);
    let probe = match case {
        "early" => Some(early()?),
        "adopt" => Some(adopt()?),
        "rank" => Some(ranks()?),
        _ => None,
    };
    if let Some(line) = probe {
        println!("{line}");
        return if line["held"] == true {
            Ok(())
        } else {
            Err(format!("chunk link {case}: a check failed"))
        };
    }
    let seeds: u64 = arguments
        .get(1)
        .and_then(|seeds| seeds.parse().ok())
        .unwrap_or(1);
    let base = Run {
        members: 4,
        records: 1000,
        workload: Workload::Plain,
        shape: Shape::Mesh,
        partition: false,
        lanes: Lanes::Up,
        equivocate: false,
        restart: false,
        seed: 1,
    };
    let mut runs = Vec::new();
    for seed in 1..=seeds {
        let base = Run { seed, ..base };
        match case {
            "topology" => {
                for shape in [Shape::Chain, Shape::Star, Shape::Cycle, Shape::Mesh] {
                    for members in [4, 8] {
                        for records in [1000, 10_000] {
                            runs.push(Run {
                                shape,
                                members,
                                records,
                                partition: true,
                                ..base
                            });
                        }
                    }
                }
            }
            "heal" => {
                for records in [1000, 10_000] {
                    runs.push(Run {
                        members: 8,
                        records,
                        workload: Workload::Hot,
                        partition: true,
                        ..base
                    });
                }
            }
            "carry" => {
                for members in [2, 4, 8] {
                    for records in [1000, 10_000] {
                        runs.push(Run {
                            members,
                            records,
                            workload: Workload::Text,
                            ..base
                        });
                    }
                }
            }
            "custody" => {
                for lanes in [Lanes::AuthorDown, Lanes::AllDown] {
                    for records in [1000, 10_000] {
                        runs.push(Run {
                            members: 8,
                            records,
                            shape: Shape::Cycle,
                            lanes,
                            ..base
                        });
                    }
                }
            }
            "restart" => {
                for records in [1000, 10_000] {
                    runs.push(Run {
                        members: 8,
                        records,
                        shape: Shape::Cycle,
                        lanes: Lanes::AllDown,
                        restart: true,
                        ..base
                    });
                }
            }
            "identity" => runs.push(Run {
                members: 4,
                equivocate: true,
                ..base
            }),
            other => return Err(format!("chunk link: no case {other}")),
        }
    }
    let mut failed = 0_usize;
    for config in &runs {
        let line = run(config)?;
        let red = match case {
            "identity" => line["refused"].as_u64().unwrap_or_default() == 0,
            "restart" => {
                line["deployment"]["neverPushed"] != 0
                    || line["deployment"]["gaps"] != 0
                    || line["views"] != 1
                    || line["causalViolations"] != 0
            }
            "custody" => {
                line["deployment"]["unadmitted"] != 0
                    || line["deployment"]["gaps"] != 0
                    || line["deployment"]["early"] != 0
                    || line["views"] != 1
                    || line["causalViolations"] != 0
            }
            _ => {
                line["views"] != 1
                    || line["causalViolations"] != 0
                    || line["unheld"] != 0
                    || line["carried"] != 0
                    || line["deployment"]["early"] != 0
                    || line["duplicatesPerRecord"] != 0.0
                    || line["offTree"] != 0
                    || line["treeOneSided"] != 0
            }
        };
        failed += usize::from(red);
        println!("{line}");
    }
    let refused = if case == "identity" {
        non_member()?
    } else {
        json!(null)
    };
    if !refused.is_null() {
        println!("{refused}");
        failed += usize::from(refused["refused"] != 1);
    }
    println!(
        "{}",
        json!({ "case": case, "runs": runs.len(), "failed": failed })
    );
    if failed == 0 {
        Ok(())
    } else {
        Err(format!("chunk link {case}: {failed} failing runs"))
    }
}

/// A link to a key the session's directory does not name is refused before `hello`.
fn non_member() -> Out<serde_json::Value> {
    let dir = std::env::temp_dir().join("bench-link-member");
    let effects = Config {
        members: 1,
        records: 0,
        workload: Workload::Plain,
        links: Delivery::Ordered,
        authz: false,
        poison: false,
        seed: 1,
    };
    let member = Member::open(&dir, 0, &effects)?;
    member.store.session().open(0).map_err(fail)?;
    let mut links = Links::open(&member.store, 0, key(0), true).map_err(fail)?;
    links
        .opened(&member.store, 9, key(9), false)
        .map_err(fail)?;
    let effects: Vec<Effect> = links.effects().collect();
    let refused = effects
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                Effect::Refuse {
                    refusal: remote::link::Refusal::Identity,
                    ..
                }
            )
        })
        .count();
    let sent = effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Send { .. }))
        .count();
    std::fs::remove_dir_all(&dir).ok();
    Ok(json!({ "case": "nonMember", "refused": refused, "sent": sent }))
}

/// A cell, `(table, row, field)`, and the ranks it names, in order.
type Cell = ((String, String, String), Vec<(u64, u32, u64)>);

fn one(name: &str) -> Out<(std::path::PathBuf, Member)> {
    let dir = std::env::temp_dir().join(format!("bench-link-{name}"));
    let config = Config {
        members: 1,
        records: 0,
        workload: Workload::Plain,
        links: Delivery::Ordered,
        authz: false,
        poison: false,
        seed: 1,
    };
    let member = Member::open(&dir, 0, &config)?;
    member.store.session().open(0).map_err(fail)?;
    Ok((dir, member))
}

fn pushed(links: &mut Links, key: (u32, u64)) -> u64 {
    links
        .effects()
        .filter(|effect| {
            matches!(effect, Effect::Push { author, counter } if (*author, *counter) == key)
        })
        .count() as u64
}

/// docs/spec/sync/peers.yaml, Return: member 1 carries its record, which read a row member 2
/// inserted, to member 0 before any note names member 2. Member 0 holds it while member 2 is
/// unknown, and pushes it once a note names member 2 and its links leave it unreached.
fn early() -> Out<serde_json::Value> {
    let (dir, member) = one("early")?;
    let store = &member.store;
    let mut links = Links::open(store, 0, key(0), true).map_err(fail)?;
    links.opened(store, 1, key(1), true).map_err(fail)?;
    links.effects().for_each(drop);
    let frame = Frame {
        author: 1,
        counter: 1,
        stamp: 1,
        needs: vec![storage::push::Need {
            author: 2,
            counter: 1,
        }],
        inserts: Vec::new(),
        fields: Vec::new(),
        held: Vec::new(),
        images: Vec::new(),
        unset: Vec::new(),
    };
    let carried = [
        remote::link::wire::Message::Hello { vector: Vec::new() },
        remote::link::wire::Message::Carried {
            to: None,
            frame: frame.clone(),
            push: Box::new(record(&frame)),
        },
    ]
    .iter()
    .flat_map(remote::link::wire::Message::encode)
    .collect::<Vec<u8>>();
    links.received(store, 1, &carried).map_err(fail)?;
    let unknown = pushed(&mut links, (1, 1));
    let note = remote::link::wire::Message::Note(remote::link::wire::Note {
        from: key(2),
        author: 2,
        to: key(1),
        generation: 1,
        open: false,
    })
    .encode();
    links.received(store, 1, &note).map_err(fail)?;
    let left = pushed(&mut links, (1, 1));
    std::fs::remove_dir_all(&dir).ok();
    Ok(json!({
        "case": "early",
        "held": unknown == 0 && left == 1,
        "pushedWhileUnknown": unknown,
        "pushedOnceLeft": left,
    }))
}

/// docs/spec/sync/peers.yaml, Placed: author 1's later frame writes to two rows it inserted,
/// one whose verdict came before the deployment's answer and one whose answer came first. The
/// first shows the write; the second's placed row went, and the write holds no cell.
fn adopt() -> Out<serde_json::Value> {
    let (dir, member) = one("adopt")?;
    let store = &member.store;
    let (answered, verdicted) = (super::effects::hosted(1), super::effects::hosted(2));
    let (first, later) = (id(DOCS, 6), id(DOCS, 7));
    store
        .session()
        .place(
            &[
                super::effects::authored((1, 1, 1), &[], &[], Some((&first, 1.0))),
                super::effects::authored((1, 2, 2), &[], &[], Some((&later, 2.0))),
            ],
            &[],
        )
        .map_err(fail)?;
    store
        .session()
        .adopt(&[(DOCS.to_owned(), later.clone(), verdicted.clone())])
        .map_err(fail)?;
    store
        .remote()
        .page()
        .write(super::effects::answer(
            "docs",
            1,
            &[(answered.clone(), 1.0), (verdicted, 2.0)],
        ))
        .map_err(fail)?;
    store
        .session()
        .adopt(&[(DOCS.to_owned(), first.clone(), answered.clone())])
        .map_err(fail)?;
    store
        .session()
        .place(
            &[super::effects::authored(
                (1, 3, 3),
                &[(&first, 3.0), (&later, 4.0)],
                &[],
                None,
            )],
            &[],
        )
        .map_err(fail)?;
    let slug = |id: &str| -> Out<Option<f64>> {
        Ok(match store.doc().image(DOCS, id).map_err(fail)? {
            Some(Value::Object(row)) => match row.get("slug") {
                Some(Value::Float64(slug)) => Some(*slug),
                _ => Some(f64::NAN),
            },
            _ => None,
        })
    };
    let unplaced = store.session().unplaced().map_err(fail)?;
    let shown = json!({
        "answeredFirstMinted": slug(&first)?,
        "answeredFirstHosted": slug(&answered)?,
        "verdictFirst": slug(&later)?,
    });
    let cells = store
        .session()
        .ranks()
        .map_err(fail)?
        .iter()
        .filter(|((_, row, _), _)| *row == first)
        .count();
    std::fs::remove_dir_all(&dir).ok();
    Ok(json!({
        "case": "adopt",
        "held": unplaced == 0
            && shown["answeredFirstMinted"].is_null()
            && shown["answeredFirstHosted"] == 1.0
            && shown["verdictFirst"] == 4.0,
        "unplaced": unplaced,
        "mintedCells": cells,
        "shown": shown,
    }))
}

/// docs/spec/sync/peers.yaml, Placed and Released: two members place one set of frames in
/// opposite orders, then each takes author 1's verdict on its insert and retracts author 2's
/// rejected records. Their cells name one set of ranks, none of a retracted record, each cell's
/// ranks distinct.
fn ranks() -> Out<serde_json::Value> {
    let (dir, member) = one("rank")?;
    let (other_dir, other) = one("rank-other")?;
    let hosted = super::effects::hosted(3);
    let [deleted, written] = [1, 2].map(super::effects::hosted);
    let minted = id(DOCS, 8);
    let frames = [
        super::effects::authored((1, 1, 1), &[], &[&deleted], None),
        super::effects::authored((2, 1, 2), &[], &[&deleted], None),
        super::effects::authored((1, 2, 3), &[(&written, 1.0)], &[], None),
        super::effects::authored((2, 2, 4), &[(&written, 2.0)], &[], None),
        super::effects::authored((1, 3, 5), &[], &[], Some((&minted, 5.0))),
        super::effects::authored((2, 3, 6), &[(&minted, 6.0)], &[], None),
    ];
    let mut reversed = frames.clone();
    reversed.reverse();
    let mut lines = Vec::new();
    for (store, frames) in [(&member.store, &frames), (&other.store, &reversed)] {
        store
            .remote()
            .page()
            .write(super::effects::answer(
                "docs",
                1,
                &[(deleted.clone(), 0.0), (written.clone(), 0.0)],
            ))
            .map_err(fail)?;
        for frame in frames {
            store
                .session()
                .place(std::slice::from_ref(frame), &[])
                .map_err(fail)?;
        }
        store
            .session()
            .adopt(&[(DOCS.to_owned(), minted.clone(), hosted.clone())])
            .map_err(fail)?;
        for counter in 1..=3 {
            store.session().retract(2, counter).map_err(fail)?;
        }
        let mut cells: Vec<Cell> = store
            .session()
            .ranks()
            .map_err(fail)?
            .into_iter()
            .map(|(cell, ranks)| {
                let mut ranks: Vec<_> = ranks
                    .iter()
                    .map(|rank| (rank.stamp, rank.author, rank.counter))
                    .collect();
                ranks.sort_unstable();
                (cell, ranks)
            })
            .collect();
        cells.sort_unstable();
        lines.push(cells);
    }
    let [mine, theirs] = [&lines[0], &lines[1]];
    let retracted = mine
        .iter()
        .chain(theirs)
        .flat_map(|(_, ranks)| ranks)
        .filter(|(_, author, _)| *author == 2)
        .count();
    let repeated = mine
        .iter()
        .chain(theirs)
        .filter(|(_, ranks)| ranks.windows(2).any(|pair| pair[0] == pair[1]))
        .count();
    let deleted_shows = member.store.doc().image(DOCS, &deleted).map_err(fail)?;
    let shown = |store: &storage::EmbeddedStore, id: &str| -> Out<Option<f64>> {
        Ok(match store.doc().image(DOCS, id).map_err(fail)? {
            Some(Value::Object(row)) => match row.get("slug") {
                Some(Value::Float64(slug)) => Some(*slug),
                _ => Some(f64::NAN),
            },
            _ => None,
        })
    };
    let written_shows = [
        shown(&member.store, &written)?,
        shown(&other.store, &written)?,
    ];
    let minted_shows = [
        shown(&member.store, &minted)?,
        shown(&other.store, &minted)?,
    ];
    std::fs::remove_dir_all(&dir).ok();
    std::fs::remove_dir_all(&other_dir).ok();
    let cells: Vec<String> = mine
        .iter()
        .map(|((table, row, field), ranks)| format!("{table}/{row}/{field}: {ranks:?}"))
        .collect();
    Ok(json!({
        "case": "rank",
        "held": mine == theirs
            && retracted == 0
            && repeated == 0
            && deleted_shows.is_none()
            && written_shows[0] == written_shows[1]
            && minted_shows[0] == minted_shows[1],
        "sameCells": mine == theirs,
        "retractedRanks": retracted,
        "repeatedRanks": repeated,
        "deletedShows": deleted_shows.is_some(),
        "writtenShows": written_shows,
        "mintedShows": minted_shows,
        "cells": cells,
    }))
}
