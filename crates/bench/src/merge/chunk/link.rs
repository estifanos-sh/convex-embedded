//! `chunk link <topology|heal|carry|alone|lanes|restart|partial|removed|identity|early|adopt|rank|reject|verdicts|stranded|shared> [seeds]`: arch/p2p-h/lanes-records.md §L,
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
//!   push, which no carried record joins; and member 0's lane down: its neighbour pushes its
//!   records, the bytes each carried record costs; then `alone`;
//! - `alone`: member 0's lane down, its mark on a title standing on member 1's unanswered row is
//!   never handed, nor the record behind it, a record before it handed;
//! - `lanes`: a cycle of 8 with member 0's lane down throughout, down until a third of the way
//!   in (mid-carry), and every lane down until they rise: every record admitted once, none
//!   pushed twice, in counter order and after the inserts it read;
//! - `restart`: every lane down, member 0 leaves for good with its records unpushed, then every
//!   other member restarts (its links' memory gone, its store kept) until the lanes rise: every
//!   other member's record admitted, though no note names member 0 any more;
//! - `partial`: a cycle of 8, member 0 partitioned for the middle third, member 4 restarting
//!   inside the partition, member 0 at its heal and member 6 eight rounds after (each its links'
//!   memory gone, its store kept), lanes up and every lane down: no link note hidden by one its end
//!   made before restarting, every frame placed and every record pushed;
//! - `removed`: a mesh of 4 whose account removes member 3's device a third of the way in, the
//!   deployment refusing its records from then: no other member places a frame of it after, or
//!   holds it in its link set, and every other member's record is pushed;
//! - `identity`: an author that sends two frames at one counter, and a key the directory does not
//!   name, each refused `identity`;
//! - `early`: a record carried before any note names the author of an insert it read waits for
//!   that note;
//! - `adopt`: an author's later write to a row it inserted, the verdict before the deployment's
//!   answer and the answer first;
//! - `reject`: an author's own record and its frame on another member, over a cell a third member
//!   wrote, both rejected, then a frame below it: the two rows, and the trace each keeps;
//! - `stranded`: two frames waiting on a link for another author's frame when their author's
//!   switch off that link is answered and the link closes: both still place;
//! - `rank`: two members placing one set of frames in opposite orders, then a verdict and
//!   retractions, name one set of ranks;
//! - `shared`: the `shared` product check's two members, one offline and then back: the round
//!   trips each one's records take to land and the messages each end sends a record.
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
    equivocate: Equivocate,
    churn: Churn,
    seed: u64,
}

/// docs/spec/sync/peers.yaml, Signed: the second frame member 1 sends at one of its counters.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Equivocate {
    No,
    /// Its bytes changed under the first frame's signature: forged, its link refused.
    Forged,
    /// Signed by member 1's key, as a copy of its device would: both frames refused, the link
    /// kept.
    Signed,
}

/// What happens to the members beside their links.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Churn {
    None,
    /// Member 0 leaves for good a third of the way in, its records unpushed, and every other
    /// member restarts four rounds later: its links' memory goes, its store stays.
    Restart,
    /// Members 4, 0 and 6 restart in turn: inside the partition, at its heal and after it.
    Partial,
    /// The account removes member `REMOVED`'s device a third of the way in.
    Remove,
}

/// The member whose device `Churn::Remove` removes.
const REMOVED: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lanes {
    Up,
    /// Member 0's lane stays down: its neighbours push its records.
    AuthorDown,
    /// Member 0's lane falls at the start and rises a third of the way in, mid-carry.
    AuthorBack,
    AllDown,
}

/// Member `member`'s seed, whose key its frames are signed under.
fn seed(member: usize) -> Out<seal::Seed> {
    let mut seed = vec![0_u8; 32];
    seed[0] = 0xce;
    seed[1] = u8::try_from(member).unwrap_or(u8::MAX);
    seal::Seed::take(seed).ok_or_else(|| "a seed".to_owned())
}

static KEYS: std::sync::LazyLock<Vec<[u8; 32]>> = std::sync::LazyLock::new(|| {
    (0..=usize::from(u8::MAX))
        .map(|member| seed(member).map_or([0; 32], |seed| seed.key()))
        .collect()
});

fn key(member: usize) -> [u8; 32] {
    KEYS.get(member).copied().unwrap_or_default()
}

/// The links of member `member`, author `me`, the directory naming every member's key.
fn member_links(store: &storage::EmbeddedStore, me: u32, member: usize, lane: bool) -> Out<Links> {
    let mut links = Links::open(store, me, seed(member)?, lane).map_err(fail)?;
    links.listed(
        (0..=u8::MAX)
            .map(|member| (u32::from(member), key(usize::from(member))))
            .collect(),
    );
    Ok(links)
}

/// The outbox record its frame came from, as the push wire carries it: its args are empty, its
/// inserts, field rows and images the frame's (format (a) carries the record whole).
/// Each member's base record, the one before its first frame, decided: a frame is its record's
/// dot, so the base's is 1.
fn floors(links: &mut Links, members: usize) {
    for author in 0..members {
        links.admitted(u32::try_from(author).unwrap_or(u32::MAX), 1);
    }
}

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

/// The deployment's end: each author's records admitted in counter order, from the one after its
/// base record, which [`floors`] counts decided.
#[derive(Default)]
struct Deployment {
    ready: BTreeMap<u32, u64>,
    /// An author whose replica is retired, its records refused.
    retired: Option<u32>,
    refused: u64,
    pushed: u64,
    again: u64,
    gaps: u64,
    early: u64,
}

impl Deployment {
    fn push(&mut self, author: u32, counter: u64, frame: Option<&Frame>) -> bool {
        self.pushed += 1;
        if self.retired == Some(author) {
            self.refused += 1;
            return false;
        }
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
    need: u64,
    custody: u64,
    unhanded: u64,
    /// Pushed in the round its first push was admitted, before any pusher heard the admission.
    same_round: u64,
}

#[derive(Default)]
struct Tally {
    records: u64,
    keystrokes: u64,
    push_bytes: u64,
    /// Records queued standing on another member's unanswered field-log row, handed by custody.
    alone_handed: u64,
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
            Lanes::AuthorDown | Lanes::AuthorBack => me != 0,
            Lanes::AllDown => false,
        };
        let mut links = member_links(&member.store, member.me, me, lane)?;
        links.carries();
        floors(&mut links, config.members);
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
    let mut deployment = Deployment {
        ready: (0..config.members)
            .map(|author| (u32::try_from(author).unwrap_or(u32::MAX), 1))
            .collect(),
        ..Deployment::default()
    };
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
    let mut equivocated_at = None;
    let mut equivocated_rows: BTreeSet<String> = BTreeSet::new();
    let mut quiet = 0;
    let mut seen: Vec<BTreeMap<u32, u64>> = vec![BTreeMap::new(); config.members];
    let mut by_carry: Vec<BTreeSet<(u32, u64)>> = vec![BTreeSet::new(); config.members];
    let mut handed: Vec<BTreeSet<(u32, u64)>> = vec![BTreeSet::new(); config.members];
    let mut kept: Vec<BTreeSet<(u32, u64)>> = vec![BTreeSet::new(); config.members];
    let mut alone: BTreeSet<(u32, u64)> = BTreeSet::new();
    let mut admitted_in: BTreeMap<(u32, u64), usize> = BTreeMap::new();
    let mut again = Again::default();
    let mut authored_at: BTreeMap<(u32, u64), usize> = BTreeMap::new();
    let mut latency = Latency::default();
    let mut upstream = Upstream::default();
    let mut ups: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut looping: BTreeMap<(usize, usize), u64> = BTreeMap::new();
    let lane = |me: usize, round: usize| match config.lanes {
        Lanes::Up => true,
        Lanes::AuthorDown => me != 0,
        Lanes::AuthorBack => me != 0 || round >= third,
        Lanes::AllDown => round >= rises,
    };
    let mut removed_at: BTreeMap<usize, u64> = BTreeMap::new();
    let restarts = [
        (4, third + (healed - third) / 2),
        (0, healed),
        (6, healed + 8),
    ];
    loop {
        let down = config.partition && round >= third && round < healed;
        let gone = (config.churn == Churn::Restart) && round >= third;
        for (who, _) in restarts
            .iter()
            .filter(|(_, at)| (config.churn == Churn::Partial) && *at == round)
        {
            for pair in open.clone() {
                if pair.0 != *who && pair.1 != *who {
                    continue;
                }
                open.remove(&pair);
                for pipe in [pair, (pair.1, pair.0)] {
                    for bytes in pipes.remove(&pipe).into_iter().flatten() {
                        tally.lost += messages(&bytes)
                            .iter()
                            .filter(|message| {
                                matches!(message, remote::link::wire::Message::Frame { .. })
                            })
                            .count() as u64;
                    }
                }
                let far = if pair.0 == *who { pair.1 } else { pair.0 };
                let peer = peers.get_mut(far).ok_or("a peer")?;
                peer.links
                    .ended(&peer.member.store, u32::try_from(*who).map_err(fail)?)
                    .map_err(fail)?;
            }
            let peer = peers.get_mut(*who).ok_or("a peer")?;
            let store = &peer.member.store;
            peer.links = member_links(store, peer.member.me, *who, lane(*who, round))?;
            peer.links.carries();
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
        if (config.churn == Churn::Restart) && round == third + 4 {
            open.clear();
            pipes.clear();
            for (me, peer) in peers.iter_mut().enumerate().skip(1) {
                let store = &peer.member.store;
                peer.links = member_links(store, peer.member.me, me, false)?;
                peer.links.carries();
                floors(&mut peer.links, config.members);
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
        if (config.churn == Churn::Remove) && round == third {
            deployment.retired = Some(u32::try_from(REMOVED).map_err(fail)?);
            for (me, peer) in peers.iter_mut().enumerate() {
                if me == REMOVED {
                    continue;
                }
                peer.links
                    .removed(&peer.member.store, key(REMOVED))
                    .map_err(fail)?;
                let vector = peer.member.store.session().vector().map_err(fail)?;
                removed_at.insert(
                    me,
                    vector
                        .iter()
                        .find(|(author, _)| *author as usize == REMOVED)
                        .map_or_default(|(_, counter)| *counter),
                );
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
        for (me, peer) in peers.iter_mut().enumerate() {
            let rose = match config.lanes {
                Lanes::AuthorBack => me == 0 && round == third,
                Lanes::AllDown => round == rises,
                Lanes::Up | Lanes::AuthorDown => false,
            };
            if rose {
                peer.links.lane(&peer.member.store, true).map_err(fail)?;
            }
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
                    if let remote::link::wire::Message::Carried { frame, to, .. } = &message
                        && let Some(handed) = handed.get_mut(to_member)
                    {
                        let key = (frame.author, frame.counter);
                        handed.insert(key);
                        if to.is_none() {
                            if let Some(kept) = kept.get_mut(to_member) {
                                kept.insert(key);
                            }
                            tally.alone_handed += u64::from(alone.contains(&key));
                        }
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
                if peer
                    .member
                    .store
                    .fields()
                    .needs(&push.fields)
                    .map_err(fail)?
                    .is_some()
                {
                    alone.insert((peer.member.me, queued));
                }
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
        if config.equivocate != Equivocate::No && !equivocated && round == third {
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
                for image in &forged.images {
                    let (Image::Value { row_id, .. } | Image::Deleted { row_id, .. }) = image;
                    equivocated_rows.insert(row_id.clone());
                }
                let signature = match config.equivocate {
                    Equivocate::Signed => {
                        let mut bytes = Writer::new();
                        forged.encode(&mut bytes);
                        seed(1)?.framed(&bytes.finish())
                    }
                    _ => author
                        .member
                        .store
                        .session()
                        .signature(1, last)
                        .map_err(fail)?
                        .ok_or("a signed frame")?,
                };
                let bytes = remote::link::wire::Message::Frame {
                    prior: None,
                    signature,
                    frame: forged,
                    past: Vec::new(),
                }
                .encode();
                for to in 2..config.members {
                    if open.contains(&(1, to)) {
                        let pipe = pipes.entry((1, to)).or_default();
                        pipe.push_back(bytes.clone());
                        if config.equivocate == Equivocate::Signed {
                            pipe.push_back(bytes);
                        }
                        equivocated = true;
                        equivocated_at = Some(last);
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
                            let key = (author, counter);
                            if author == peer.member.me {
                                again.own += 1;
                            } else if kept.get(me).is_some_and(|kept| kept.contains(&key)) {
                                again.custody += 1;
                            } else if handed.get(me).is_some_and(|handed| handed.contains(&key)) {
                                again.need += 1;
                            } else {
                                again.unhanded += 1;
                            }
                            if admitted_in.get(&(author, counter)) == Some(&round) {
                                again.same_round += 1;
                            }
                        } else if took {
                            admitted_in.entry((author, counter)).or_insert(round);
                        }
                    }
                    Effect::Resolve { .. } | Effect::Pending { .. } => {}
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
                if lane(me, round) {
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
                        if *of != peer.member.me
                            && !((config.churn == Churn::Remove) && *of as usize == REMOVED)
                            && now.get(of).copied().unwrap_or_default() < *at
                        {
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
        let settled = match config.lanes {
            Lanes::Up | Lanes::AuthorDown => true,
            Lanes::AuthorBack => round > third,
            Lanes::AllDown => round > rises,
        };
        if quiet > 2 && settled && pipes.values().all(VecDeque::is_empty) {
            break;
        }
        if round > config.records * 4 + 64 {
            return Err("chunk link: the session never went quiet".to_owned());
        }
    }
    let mut views = BTreeSet::new();
    let mut elsewhere = BTreeSet::new();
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
    let mut forged = 0_u64;
    let mut equivocated = 0_u64;
    let mut equivocated_shown = 0_usize;
    let mut visits = [0_u64; 6];
    let mut trees: BTreeSet<(u32, [u8; 32])> = BTreeSet::new();
    let linked: BTreeSet<([u8; 32], [u8; 32])> = open
        .iter()
        .map(|(a, b)| (key(*a).min(key(*b)), key(*a).max(key(*b))))
        .collect();
    let mut hidden = 0_usize;
    let mut removed_placed = 0_u64;
    let mut removed_linked = 0_usize;
    for peer in &peers {
        let me = peer.member.me as usize;
        if config.equivocate == Equivocate::Signed
            && me != 1
            && let Some(at) = equivocated_at
            && let Some(frame) = peer.member.store.session().frame(1, at).map_err(fail)?
        {
            let decided = peer.member.store.session().verdict(&frame).map_err(fail)?;
            equivocated_shown += usize::from(decided.is_none_or(|(rejected, _)| !rejected));
        }
        hidden += linked.difference(&peer.links.linked()).count();
        if (config.churn == Churn::Remove) && me != REMOVED {
            let vector = peer.member.store.session().vector().map_err(fail)?;
            let now = vector
                .iter()
                .find(|(author, _)| *author as usize == REMOVED)
                .map_or_default(|(_, counter)| *counter);
            removed_placed += now.saturating_sub(removed_at.get(&me).copied().unwrap_or_default());
            removed_linked += peer
                .links
                .linked()
                .iter()
                .filter(|(a, b)| *a == key(REMOVED) || *b == key(REMOVED))
                .count();
            removed_linked += usize::from(peer.links.tree().contains(&key(REMOVED)));
        }
        let left = match config.churn {
            Churn::Restart => me == 0,
            Churn::Remove => me == REMOVED,
            Churn::None | Churn::Partial => false,
        };
        if !left {
            views.insert(peer.member.view(&ids)?);
            let unequivocated: BTreeSet<(&'static str, u64)> = ids
                .iter()
                .filter(|(table, number)| !equivocated_rows.contains(&id(table, *number)))
                .copied()
                .collect();
            elsewhere.insert(peer.member.view(&unequivocated)?);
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
        forged += counts.forged;
        equivocated += counts.equivocated;
        for (sum, visit) in visits.iter_mut().zip([
            counts.custody_visits,
            counts.push_visits,
            counts.admit_visits,
            counts.reask_visits,
            counts.answer_reads,
            counts.answer_visits,
        ]) {
            *sum += visit;
        }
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
                && !((config.churn == Churn::Restart) && peer.member.me == 0)
                && !((config.churn == Churn::Remove)
                    && (me == REMOVED || *author as usize == REMOVED))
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
    let admitted: u64 = deployment
        .ready
        .values()
        .map(|ready| ready.saturating_sub(1))
        .sum();
    let unadmitted = tally.records.saturating_sub(admitted);
    let mut authored: BTreeMap<u32, u64> = BTreeMap::new();
    for (author, _) in deps.keys() {
        *authored.entry(*author).or_default() += 1;
    }
    let unpushed = |gone: bool| -> u64 {
        authored
            .iter()
            .filter(|(author, _)| {
                !((config.churn == Churn::Remove) && **author as usize == REMOVED)
            })
            .filter(|(author, _)| (**author == 0) == gone)
            .map(|(author, count)| {
                count.saturating_sub(
                    deployment
                        .ready
                        .get(author)
                        .map_or_default(|ready| ready.saturating_sub(1)),
                )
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
        "againNeed": again.need,
        "againCustody": again.custody,
        "againUnhanded": again.unhanded,
        "againSameRound": again.same_round,
        "goneUnpushed": unpushed(true),
        "refused": deployment.refused,
    });
    let visited = json!({
        "custody": visits[0],
        "push": visits[1],
        "admit": visits[2],
        "reask": visits[3],
        "answerReads": visits[4],
        "answered": visits[5],
    });
    let rounds = json!({
        "liveMean": latency.sum as f64 / latency.count.max(1) as f64,
        "liveMax": latency.max,
        "catchUp": latency.catch_up,
        "windowMax": latency.window,
    });
    let signed = json!({
        "forged": forged,
        "equivocated": equivocated,
        "shown": equivocated_shown,
        "rows": equivocated_rows.len(),
        "viewsElsewhere": elsewhere.len(),
    });
    Ok(json!({
        "shape": config.shape.name(),
        "members": config.members,
        "records": tally.records,
        "partition": config.partition,
        "lanes": match config.lanes {
            Lanes::Up => "up",
            Lanes::AuthorDown => "authorDown",
            Lanes::AuthorBack => "authorBack",
            Lanes::AllDown => "allDown",
        },
        "churn": match config.churn {
            Churn::None => "none",
            Churn::Restart => "restart",
            Churn::Partial => "partial",
            Churn::Remove => "remove",
        },
        "hiddenLinks": hidden,
        "removedPlaced": removed_placed,
        "removedLinked": removed_linked,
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
        "alone": alone.len(),
        "aloneHanded": tally.alone_handed,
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
        "signed": signed,
        "visits": visited,
        "deployment": pushes,
    }))
}

pub(super) fn run_case(arguments: &[String]) -> Out<()> {
    let case = arguments.first().map_or("topology", String::as_str);
    let probe = match case {
        "early" => Some(early()?),
        "adopt" => Some(adopt()?),
        "rank" => Some(ranks()?),
        "reject" => Some(reject()?),
        "forged" => Some(forged()?),
        "verdicts" => Some(verdicts()?),
        "unfiled" => Some(unfiled()?),
        "stranded" => Some(stranded()?),
        "shared" => Some(shared()?),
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
        equivocate: Equivocate::No,
        churn: Churn::None,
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
                for lanes in [Lanes::Up, Lanes::AuthorDown] {
                    for members in [2, 4, 8] {
                        for records in [1000, 10_000] {
                            runs.push(Run {
                                members,
                                records,
                                workload: Workload::Text,
                                lanes,
                                ..base
                            });
                        }
                    }
                }
            }
            "lanes" => {
                for lanes in [Lanes::AuthorDown, Lanes::AuthorBack, Lanes::AllDown] {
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
                        churn: Churn::Restart,
                        ..base
                    });
                }
            }
            "partial" => {
                for lanes in [Lanes::Up, Lanes::AllDown] {
                    for records in [1000, 10_000] {
                        runs.push(Run {
                            members: 8,
                            records,
                            shape: Shape::Cycle,
                            partition: true,
                            lanes,
                            churn: Churn::Partial,
                            ..base
                        });
                    }
                }
            }
            "removed" => {
                for records in [1000, 10_000] {
                    runs.push(Run {
                        records,
                        churn: Churn::Remove,
                        ..base
                    });
                }
            }
            "identity" => {
                for equivocate in [Equivocate::Forged, Equivocate::Signed] {
                    runs.push(Run {
                        members: 4,
                        equivocate,
                        ..base
                    });
                }
            }
            "alone" => {}
            other => return Err(format!("chunk link: no case {other}")),
        }
    }
    let mut failed = 0_usize;
    let mut visited: Vec<(usize, serde_json::Value)> = Vec::new();
    for config in &runs {
        let line = run(config)?;
        visited.push((config.records, line["visits"].clone()));
        let red = match case {
            "identity" if config.equivocate == Equivocate::Forged => {
                line["signed"]["forged"] == 0 || line["refused"].as_u64().unwrap_or_default() == 0
            }
            "identity" => {
                line["signed"]["equivocated"] != 1
                    || line["refused"] != 0
                    || line["signed"]["shown"] != 0
                    || line["signed"]["viewsElsewhere"] != 1
            }
            "removed" => {
                line["removedPlaced"] != 0
                    || line["removedLinked"] != 0
                    || line["unheld"] != 0
                    || line["deployment"]["neverPushed"] != 0
                    || line["causalViolations"] != 0
            }
            "partial" => {
                line["hiddenLinks"] != 0
                    || line["unheld"] != 0
                    || line["deployment"]["neverPushed"] != 0
                    || line["deployment"]["unadmitted"] != 0
                    || line["deployment"]["gaps"] != 0
                    || line["views"] != 1
                    || line["causalViolations"] != 0
            }
            "restart" => {
                line["deployment"]["againOwn"] != 0
                    || line["deployment"]["againCustody"] != 0
                    || line["deployment"]["againUnhanded"] != 0
                    || line["aloneHanded"] != 0
                    || line["deployment"]["neverPushed"] != 0
                    || line["deployment"]["gaps"] != 0
                    || line["views"] != 1
                    || line["causalViolations"] != 0
            }
            _ if line["lanes"] != "up" => {
                line["deployment"]["unadmitted"] != 0
                    || line["aloneHanded"] != 0
                    || line["deployment"]["again"] != 0
                    || line["deployment"]["gaps"] != 0
                    || line["deployment"]["early"] != 0
                    || line["lostFrames"] != 0
                    || line["views"] != 1
                    || line["causalViolations"] != 0
                    || (line["lanes"] != "allDown" && line["carried"] == 0)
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
    // Principle 7: each walk of the link machine costs what it touches, so 10x the records
    // visits about 10x as often, more where a run hands or returns more than 10x the records (its
    // lanes rising a third of the way in, its members restarting); a walk repeated per record
    // would visit 100x.
    for pair in visited.windows(2) {
        let [(small, at), (large, at_ten)] = pair else {
            continue;
        };
        if *large != 10 * *small {
            continue;
        }
        let mut rows = Vec::new();
        for kind in [
            "custody",
            "push",
            "admit",
            "reask",
            "answerReads",
            "answered",
        ] {
            let (one, ten) = (
                at[kind].as_u64().unwrap_or_default(),
                at_ten[kind].as_u64().unwrap_or_default(),
            );
            let ratio = ten as f64 / one.max(1) as f64;
            failed += usize::from(ratio > 15.0);
            rows.push(json!({ "visits": kind, "at": one, "atTen": ten, "ratio": ratio }));
        }
        println!(
            "{}",
            json!({ "case": case, "records": [small, large], "visits": rows })
        );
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
    if case == "carry" || case == "alone" {
        let standing = alone()?;
        println!("{standing}");
        failed += usize::from(
            standing["alone"] != 1
                || standing["handedBefore"] != true
                || standing["aloneHanded"] != 0
                || standing["behindHanded"] != 0
                || standing["custodyRewrite"] != "EMBEDDED_INVARIANT"
                || standing["custodyRewrites"] != 0,
        );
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
    let mut links = member_links(&member.store, 0, 0, true)?;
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
    let mut links = member_links(store, 0, 0, true)?;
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
        writer: None,
        images: Vec::new(),
        unset: Vec::new(),
    };
    let carried = [
        remote::link::wire::Message::Hello { vector: Vec::new() },
        remote::link::wire::Message::Carried {
            to: None,
            replica: remote::link::wire::Replica {
                id: [1; 16],
                root: [1; 16],
            },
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
                .place(std::slice::from_ref(frame), &[], &[])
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

/// A frame of `author` writing `fields` to the row `id`.
fn wrote((author, counter, stamp): (u32, u64, u64), id: &str, fields: &[(&str, Value)]) -> Frame {
    let mut value = Object::new();
    for (name, field) in fields {
        value.insert(*name, field.clone());
    }
    Frame {
        author,
        counter,
        stamp,
        needs: Vec::new(),
        inserts: Vec::new(),
        fields: Vec::new(),
        held: Vec::new(),
        writer: None,
        images: vec![Image::Value {
            table: DOCS.to_owned(),
            row_id: id.to_owned(),
            value: Value::Object(value),
            collaborative: Vec::new(),
            creation_time: 1.0,
        }],
        unset: Vec::new(),
    }
}

/// The row `id` as `store` shows it, its fields in name order.
fn shows(store: &storage::EmbeddedStore, id: &str) -> Out<serde_json::Value> {
    Ok(match store.doc().image(DOCS, id).map_err(fail)? {
        Some(Value::Object(row)) => {
            let mut out = serde_json::Map::new();
            for (name, value) in row.entries().filter(|(name, _)| !name.starts_with('_')) {
                let shown = match value {
                    Value::Float64(number) => json!(number),
                    Value::String(text) => json!(text),
                    _ => json!("?"),
                };
                out.insert(name.to_string(), shown);
            }
            serde_json::Value::Object(out)
        }
        _ => serde_json::Value::Null,
    })
}

const REVISIONS: &str = "__e_revisions";

/// The revisions `store` keeps.
fn revisions(store: &storage::EmbeddedStore) -> Out<i64> {
    store.doc().count().read(REVISIONS).map_err(fail)
}

/// A member `me` whose schema keeps revisions, its session open.
fn kept(name: &str, me: u32) -> Out<(std::path::PathBuf, storage::EmbeddedStore)> {
    let dir = std::env::temp_dir().join(format!("bench-link-{name}"));
    let path = crate::fixture::fresh(&dir, "member");
    let mut seed = [0_u8; 32];
    seed[..4].copy_from_slice(&me.to_le_bytes());
    let store = storage::EmbeddedStore::open(
        &path,
        "",
        "unauthenticated",
        seed,
        crate::KEY,
        value::Time::ZERO,
    )
    .map_err(fail)?;
    let mut schema = super::effects::schema(false);
    schema.tables.push(std::sync::Arc::new(storage::TableDef {
        name: REVISIONS.to_owned(),
        placement: storage::TablePlacement::Replicated,
        columns: vec![storage::ColumnDef {
            name: "revId".to_owned(),
            field: Some("revId".to_owned()),
        }],
        merge_fields: Vec::new(),
        document: None,
        indexes: vec![storage::IndexDef {
            name: "by_revid".to_owned(),
            fields: vec!["revId".to_owned()],
            columns: None,
        }],
        search_indexes: Vec::new(),
    }));
    store.migration().prepare(&schema).map_err(fail)?;
    store
        .deployment()
        .epoch_write(&storage::Epoch::Before)
        .map_err(fail)?;
    store.session().open(me).map_err(fail)?;
    Ok((dir, store))
}

/// docs/spec/sync/peers.yaml, Released and Placed: a link's word decides nothing the deployment
/// did not say. `own`: a link sends member 0 a rejected verdict on member 0's own record; its
/// row, its cells, its rejected flag and its links stay as they were, and the verdict goes on to
/// no other link. `mapping`: a link names a forged hosted id for the row member 1 placed from
/// member 2's insert; no pair is filed, the row stays shown under its minted id, the row is asked
/// of the deployment once, and the deployment's answer files the true pair, its row landing on
/// the placed one.
fn forged() -> Out<serde_json::Value> {
    use remote::link::wire::{Message, Verdict};
    let (own_dir, store) = kept("forged-own", 0)?;
    let row = super::effects::hosted(1);
    store
        .remote()
        .page()
        .write(super::effects::answer("docs", 1, &[(row.clone(), 0.0)]))
        .map_err(fail)?;
    let (_, counter) = own(&store, &row)?;
    let frame = store
        .session()
        .send(counter, None, &mut |_| [0; 64])
        .map_err(fail)?
        .ok_or("the own frame")?;
    let mut links = member_links(&store, 0, 0, true)?;
    for (link, far) in [(9, [9; 32]), (1, [4; 32])] {
        links.opened(&store, link, far, true).map_err(fail)?;
    }
    links.effects().for_each(drop);
    let state = |store: &storage::EmbeddedStore| -> Out<serde_json::Value> {
        Ok(json!({
            "row": shows(store, &row)?,
            "cells": store.session().held(0).map_err(fail)?,
            "rejected": store.session().verdict(&frame).map_err(fail)?.is_some_and(|(rejected, _)| rejected),
        }))
    };
    let before = state(&store)?;
    links
        .received(
            &store,
            9,
            &Message::Verdict(Verdict {
                author: 0,
                counter,
                rejected: true,
                inserts: Vec::new(),
            })
            .encode(),
        )
        .map_err(fail)?;
    let mut forwarded = 0;
    let mut held_rows = 0;
    for effect in links.effects() {
        match effect {
            Effect::Send { bytes, .. } => {
                forwarded += messages(&bytes)
                    .iter()
                    .filter(|message| matches!(message, Message::Verdict(_)))
                    .count();
            }
            Effect::Held { rows } => held_rows += rows.len(),
            _ => {}
        }
    }
    let after = state(&store)?;
    let kept_own = links.kept();
    drop((links, store));
    std::fs::remove_dir_all(&own_dir).ok();

    let (dir, store) = kept("forged-mapping", 1)?;
    let minted = id(DOCS, 6);
    let (hosted, forged) = (super::effects::hosted(1), super::effects::hosted(2));
    let insert = super::effects::authored((2, 1, 1), &[], &[], Some((&minted, 1.0)));
    store
        .session()
        .place(std::slice::from_ref(&insert), &[], &[])
        .map_err(fail)?;
    let mut links = member_links(&store, 1, 1, true)?;
    links.opened(&store, 9, [9; 32], true).map_err(fail)?;
    links.effects().for_each(drop);
    let mut asked = Vec::new();
    for _ in 0..3 {
        asked.extend(heard(
            &mut links,
            &store,
            Verdict {
                author: 2,
                counter: 1,
                rejected: false,
                inserts: vec![(DOCS.to_owned(), minted.clone(), forged.clone())],
            },
        )?);
    }
    asked.sort_unstable();
    asked.dedup();
    let filed = |store: &storage::EmbeddedStore, id: &str| -> Out<bool> {
        let id = value::RowId::decode(id).ok_or("a hosted id")?;
        Ok(store.id().mapping(DOCS, id).map_err(fail)?.is_some())
    };
    let interim = json!({
        "forgedFiled": filed(&store, &forged)?,
        "served": store.session().verdict(&insert).map_err(fail)?.is_some(),
        "minted": shows(&store, &minted)?,
        "asked": asked.len(),
    });
    resolved(&store, &asked, &hosted)?;
    store
        .remote()
        .page()
        .write(super::effects::answer("docs", 1, &[(hosted.clone(), 1.0)]))
        .map_err(fail)?;
    let answered = json!({
        "forgedFiled": filed(&store, &forged)?,
        "trueFiled": filed(&store, &hosted)?,
        "minted": shows(&store, &minted)?,
        "hosted": shows(&store, &hosted)?,
    });
    drop((links, store));
    std::fs::remove_dir_all(&dir).ok();
    let own_held = before == after && forwarded == 0 && held_rows == 0 && kept_own == 0;
    let mapping_held = interim["forgedFiled"] == false
        && interim["served"] == false
        && interim["minted"]["slug"] == 1.0
        && interim["asked"] == 1
        && answered["forgedFiled"] == false
        && answered["trueFiled"] == true
        && answered["minted"]["slug"] == 1.0
        && answered["hosted"].is_null();
    Ok(json!({
        "case": "forged",
        "held": own_held && mapping_held,
        "own": {
            "before": before,
            "after": after,
            "forwarded": forwarded,
            "heldRows": held_rows,
            "kept": kept_own,
        },
        "mapping": { "interim": interim, "answered": answered },
    }))
}

/// docs/spec/sync/pages.yaml, Echo: the lookup of a table's placed foreign inserts no pair files
/// yet costs those rows alone. At `n` and `10n` rows member 1 placed from member 2's inserts, the
/// entries `unfiled_in` visits per call while all are unfiled (what a resolve names), and after
/// the deployment's answer filed every one (none).
fn unfiled() -> Out<serde_json::Value> {
    const CALLS: u64 = 4;
    let mut sizes = Vec::new();
    for n in [200_u64, 2000] {
        let (dir, store) = kept(&format!("unfiled-{n}"), 1)?;
        let inserts: Vec<_> = (1..=n)
            .map(|at| {
                let minted = id(DOCS, 1000 + at);
                super::effects::authored((2, at, at), &[], &[], Some((&minted, 1.0)))
            })
            .collect();
        store.session().place(&inserts, &[], &[]).map_err(fail)?;
        let visits = |store: &storage::EmbeddedStore| -> Out<(u64, usize)> {
            let before = storage::UNFILED.load(std::sync::atomic::Ordering::Relaxed);
            let mut named = 0;
            for _ in 0..CALLS {
                named = store.session().unfiled_in(DOCS).map_err(fail)?.len();
            }
            let after = storage::UNFILED.load(std::sync::atomic::Ordering::Relaxed);
            Ok(((after - before) / CALLS, named))
        };
        let open = visits(&store)?;
        let pairs: Vec<(String, String, String)> = (1..=n)
            .map(|at| {
                (
                    DOCS.to_owned(),
                    id(DOCS, 1000 + at),
                    super::effects::hosted(5000 + at),
                )
            })
            .collect();
        store.session().adopt(&pairs).map_err(fail)?;
        let filed = visits(&store)?;
        drop(store);
        std::fs::remove_dir_all(&dir).ok();
        sizes.push(json!({
            "n": n,
            "visitsUnfiled": open.0,
            "named": open.1,
            "visitsFiled": filed.0,
            "namedFiled": filed.1,
        }));
    }
    let owned = own_deletes(100)?;
    let held = owned == 0
        && sizes.iter().all(|size| {
            size["visitsUnfiled"] == size["n"]
                && size["named"] == size["n"]
                && size["visitsFiled"] == 0
                && size["namedFiled"] == 0
        });
    Ok(json!({ "case": "unfiled", "held": held, "sizes": sizes, "ownDeleteWrites": owned }))
}

/// `m` of member 0's own deletes of rows the deployment answered: the unfiled-row entries they
/// delete, none, since no such row was ever a foreign insert.
fn own_deletes(m: u64) -> Out<u64> {
    let (dir, store) = kept("unfiled-own", 0)?;
    let rows: Vec<(String, f64)> = (1..=m)
        .map(|at| (super::effects::hosted(8000 + at), 1.0))
        .collect();
    store
        .remote()
        .page()
        .write(super::effects::answer("docs", 1, &rows))
        .map_err(fail)?;
    let before = storage::UNFILED_DELETES.load(std::sync::atomic::Ordering::Relaxed);
    for (at, (row, _)) in rows.iter().enumerate() {
        store
            .run()
            .start(storage::RunStart {
                device: false,
                args: Some(Value::Object(Object::new())),
                call: None,
                push: Some(storage::RunPush {
                    mutation_id: format!("own-delete-{at}"),
                    function: "docs:remove".to_owned(),
                    id_paths: Vec::new(),
                    schema_hash: "0".repeat(64),
                    module_graph_hash: "0".repeat(64),
                    handed: None,
                    declared: Vec::new(),
                }),
            })
            .map_err(fail)?;
        store
            .run()
            .write(
                &storage::RunWrite::Delete {
                    table: DOCS.to_owned(),
                    id: row.clone(),
                    root: true,
                },
                storage::RunRoom {
                    read: usize::MAX,
                    written: usize::MAX,
                },
                &[],
            )
            .map_err(fail)?;
        store
            .run()
            .finish(storage::RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: storage::RunEffects::default(),
                changes: false,
            })
            .map_err(fail)?;
    }
    let deletes = storage::UNFILED_DELETES.load(std::sync::atomic::Ordering::Relaxed) - before;
    let held = store.session().held(0).map_err(fail)?;
    drop(store);
    std::fs::remove_dir_all(&dir).ok();
    if held == 0 {
        return Err("the own deletes placed no cell".to_owned());
    }
    Ok(deletes)
}

/// Member `store`'s own record writing `row`'s slug 5, as `(commit_seq, counter)`.
fn own(store: &storage::EmbeddedStore, row: &str) -> Out<(i64, u64)> {
    store
        .run()
        .start(storage::RunStart {
            device: false,
            args: Some(Value::Object(Object::new())),
            call: None,
            push: Some(storage::RunPush {
                mutation_id: "own".to_owned(),
                function: "docs:call".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed: None,
                declared: Vec::new(),
            }),
        })
        .map_err(fail)?;
    let mut slug = Object::new();
    slug.insert("slug", Value::Float64(5.0));
    store
        .run()
        .write(
            &storage::RunWrite::Patch {
                table: DOCS.to_owned(),
                id: row.to_owned(),
                unset: Vec::new(),
                time: None,
                root: true,
            },
            storage::RunRoom {
                read: usize::MAX,
                written: usize::MAX,
            },
            &Value::Object(slug).encode(),
        )
        .map_err(fail)?;
    let seq = store
        .run()
        .finish(storage::RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: storage::RunEffects::default(),
            changes: false,
        })
        .map_err(fail)?
        .commit_seq;
    let counter = store
        .session()
        .vector()
        .map_err(fail)?
        .iter()
        .find(|(author, _)| *author == 0)
        .map(|(_, counter)| *counter)
        .ok_or("the own record's frame")?;
    Ok((seq, counter))
}

/// docs/spec/sync/peers.yaml, Released: member 0 writes a row's slug over the title member 2
/// wrote, then member 2 writes its body; the deployment rejects member 0's record. Member 0 takes
/// its own rejection, member 1 the verdict on the frame it placed; then member 3's frame, ranked
/// below the rejected one, writes the slug. Both show one row, member 2's title and body and
/// member 3's slug over the deployment's answer, no cell of the rejected record, and only member
/// 0, the author, keeps the rejected write's revision.
fn reject() -> Out<serde_json::Value> {
    let (dir, store) = kept("reject", 0)?;
    let (other_dir, other) = kept("reject-other", 1)?;
    let row = super::effects::hosted(1);
    let peer = wrote(
        (2, 1, 1),
        &row,
        &[("title", Value::String("peer".to_owned()))],
    );
    let after = wrote(
        (2, 2, 3),
        &row,
        &[("body", Value::String("later".to_owned()))],
    );
    let below = wrote((3, 1, 1), &row, &[("slug", Value::Float64(7.0))]);
    for member in [&store, &other] {
        member
            .remote()
            .page()
            .write(super::effects::answer("docs", 1, &[(row.clone(), 0.0)]))
            .map_err(fail)?;
        member
            .session()
            .place(std::slice::from_ref(&peer), &[], &[])
            .map_err(fail)?;
    }
    let (seq, counter) = own(&store, &row)?;
    let frame = store
        .session()
        .send(counter, None, &mut |_| [0; 64])
        .map_err(fail)?
        .ok_or("the own frame")?;
    other
        .session()
        .place(std::slice::from_ref(&frame), &[], &[])
        .map_err(fail)?;
    for member in [&store, &other] {
        member
            .session()
            .place(std::slice::from_ref(&after), &[], &[])
            .map_err(fail)?;
    }
    let pending = [shows(&store, &row)?, shows(&other, &row)?];
    store
        .remote()
        .settlement()
        .write(&storage::RemoteSettlementWrite {
            rows: None,
            mutation_id: "own".to_owned(),
            expected_commit_seq: seq,
            now_ms: 2,
            outcome: storage::RemoteSettlementOutcome::Rejected {
                rejection: storage::Rejection::Rejected,
                schedules: Vec::new(),
                targets: vec![storage::RemoteRowTarget {
                    table: DOCS.to_owned(),
                    local_document_id: row.clone(),
                    retain: true,
                }],
                projections: Vec::new(),
            },
            observed: None,
        })
        .map_err(fail)?;
    let mut links = member_links(&store, 0, 0, true)?;
    links
        .settled(&store, counter, true, Vec::new())
        .map_err(fail)?;
    other.session().retract(0, counter).map_err(fail)?;
    let rejected = [shows(&store, &row)?, shows(&other, &row)?];
    let cells = [
        store.session().held(0).map_err(fail)?,
        other.session().held(0).map_err(fail)?,
    ];
    for member in [&store, &other] {
        member
            .session()
            .place(std::slice::from_ref(&below), &[], &[])
            .map_err(fail)?;
    }
    let shown = [shows(&store, &row)?, shows(&other, &row)?];
    let kept = [revisions(&store)?, revisions(&other)?];
    let expected = json!({ "body": "later", "slug": 7.0, "title": "peer" });
    drop((store, other));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::remove_dir_all(&other_dir).ok();
    Ok(json!({
        "case": "reject",
        "held": rejected[0] == rejected[1]
            && shown[0] == expected
            && shown[1] == expected
            && kept == [1, 0]
            && cells == [0, 0],
        "pending": pending,
        "rejected": rejected,
        "shown": shown,
        "revisions": kept,
        "rejectedCells": cells,
    }))
}

/// The bytes `links` sends over `link`, its other effects dropped.
fn over(links: &mut Links, link: u32) -> Vec<u8> {
    links
        .effects()
        .filter_map(|effect| match effect {
            Effect::Send { link: to, bytes } if to == link => Some(bytes),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Two ends linked over link 1, their bytes carried until neither sends any.
fn linked(
    (one, one_store): (&mut Links, &storage::EmbeddedStore),
    (two, two_store): (&mut Links, &storage::EmbeddedStore),
    keys: ([u8; 32], [u8; 32]),
) -> Out<()> {
    one.opened(one_store, 1, keys.1, true).map_err(fail)?;
    two.opened(two_store, 1, keys.0, true).map_err(fail)?;
    loop {
        let (to_two, to_one) = (over(one, 1), over(two, 1));
        if to_two.is_empty() && to_one.is_empty() {
            return Ok(());
        }
        two.received(two_store, 1, &to_two).map_err(fail)?;
        one.received(one_store, 1, &to_one).map_err(fail)?;
    }
}

/// An end's link 1 ends, its effects dropped.
fn unlinked(links: &mut Links, store: &storage::EmbeddedStore) -> Out<()> {
    links.ended(store, 1).map_err(fail)?;
    links.effects().for_each(drop);
    Ok(())
}

/// `verdict` heard by `links` over link 9: the rows it names this member asks the deployment of
/// (docs/spec/sync/pages.yaml, Echo), its other effects dropped.
fn heard(
    links: &mut Links,
    store: &storage::EmbeddedStore,
    verdict: remote::link::wire::Verdict,
) -> Out<Vec<(String, String)>> {
    links
        .received(
            store,
            9,
            &remote::link::wire::Message::Verdict(verdict).encode(),
        )
        .map_err(fail)?;
    Ok(links
        .effects()
        .filter_map(|effect| match effect {
            Effect::Resolve { inserts } => Some(inserts),
            _ => None,
        })
        .flatten()
        .collect())
}

/// The deployment's answer to a resolve of `asked`, each row filed under `hosted`.
fn resolved(store: &storage::EmbeddedStore, asked: &[(String, String)], hosted: &str) -> Out<()> {
    let pairs: Vec<(String, String, String)> = asked
        .iter()
        .map(|(table, minted)| (table.clone(), minted.clone(), hosted.to_owned()))
        .collect();
    store.session().adopt(&pairs).map_err(fail)?;
    Ok(())
}

/// docs/spec/sync/peers.yaml, Released: verdicts are kept by no end at rest, and a member away
/// while they went round learns them as it links. At `k` rejected records of author 2 placed at
/// members 0 and 1: both hear every verdict, then relink (the replay bytes); member 1 hears none,
/// then links to member 0 (its `Undecided`, member 0's answers, its cells after); and a record
/// whose run inserted a row, adopted at member 4 from the author's verdict and at member 5 from
/// member 0's answer.
fn verdicts() -> Out<serde_json::Value> {
    use remote::link::wire::Verdict;
    let keys = (key(0), key(1));
    let mut rows = Vec::new();
    let mut held = true;
    for k in [100_u64, 1000] {
        let rejected = |counter: u64| Verdict {
            author: 2,
            counter,
            rejected: true,
            inserts: Vec::new(),
        };
        let open = |name: &str, me: u32| -> Out<(std::path::PathBuf, storage::EmbeddedStore)> {
            let (dir, store) = kept(&format!("verdicts-{name}-{k}"), me)?;
            let ids: Vec<(String, f64)> = (1..=k)
                .map(|row| (super::effects::hosted(row), 0.0))
                .collect();
            store
                .remote()
                .page()
                .write(super::effects::answer("docs", 1, &ids))
                .map_err(fail)?;
            let frames: Vec<Frame> = (1..=k)
                .map(|counter| {
                    wrote(
                        (2, counter, counter),
                        &super::effects::hosted(counter),
                        &[("title", Value::String("peer".to_owned()))],
                    )
                })
                .collect();
            store.session().place(&frames, &[], &[]).map_err(fail)?;
            Ok((dir, store))
        };
        let (one_dir, one) = open("one", 0)?;
        let (two_dir, two) = open("two", 1)?;
        let mut first = member_links(&one, 0, 0, true)?;
        let mut second = member_links(&two, 1, 1, true)?;
        for (links, store) in [(&mut first, &one), (&mut second, &two)] {
            links.opened(store, 9, [9; 32], true).map_err(fail)?;
            links.effects().for_each(drop);
        }
        for counter in 1..=k {
            heard(&mut first, &one, rejected(counter))?;
            heard(&mut second, &two, rejected(counter))?;
        }
        let before = (first.counts.replayed, second.counts.replayed);
        linked((&mut first, &one), (&mut second, &two), keys)?;
        let replay = first.counts.replayed + second.counts.replayed - before.0 - before.1;
        let rest = (first.kept(), second.kept());
        let shown = (
            one.session().undecided().map_err(fail)?.len(),
            two.session().undecided().map_err(fail)?.len(),
        );
        drop((first, second, one, two));
        std::fs::remove_dir_all(&one_dir).ok();
        std::fs::remove_dir_all(&two_dir).ok();

        let (one_dir, one) = open("away-one", 0)?;
        let (two_dir, two) = open("away-two", 1)?;
        let mut first = member_links(&one, 0, 0, true)?;
        let mut second = member_links(&two, 1, 1, true)?;
        first.opened(&one, 9, [9; 32], true).map_err(fail)?;
        first.effects().for_each(drop);
        for counter in 1..=k {
            heard(&mut first, &one, rejected(counter))?;
        }
        let away = two.session().undecided().map_err(fail)?.len();
        let asked = second.counts.replayed;
        linked((&mut first, &one), (&mut second, &two), keys)?;
        let asked = second.counts.replayed - asked;
        let answered = first.counts.answered;
        let after = two.session().undecided().map_err(fail)?.len();
        let titled = (1..=k)
            .filter(|row| {
                shows(&two, &super::effects::hosted(*row))
                    .is_ok_and(|shown| shown.get("title").is_some())
            })
            .count();
        unlinked(&mut first, &one)?;
        unlinked(&mut second, &two)?;
        let again = (first.counts.replayed, second.counts.replayed);
        linked((&mut first, &one), (&mut second, &two), keys)?;
        let relinked = first.counts.replayed + second.counts.replayed - again.0 - again.1;
        let kept_after = first.kept() + second.kept();
        drop((first, second, one, two));
        std::fs::remove_dir_all(&one_dir).ok();
        std::fs::remove_dir_all(&two_dir).ok();
        let row = json!({
            "k": k,
            "replayBytes": replay,
            "keptAtRest": [rest.0, rest.1],
            "undecidedAtRest": [shown.0, shown.1],
            "away": away,
            "askedBytes": asked,
            "answered": answered,
            "awayAfter": after,
            "awayTitled": titled,
            "relinkBytes": relinked,
            "keptAfter": kept_after,
        });
        held &= replay == 0
            && rest == (0, 0)
            && shown == (0, 0)
            && away == usize::try_from(k).unwrap_or(usize::MAX)
            && answered == k
            && after == 0
            && titled == 0
            && relinked == 0
            && kept_after == 0;
        rows.push(row);
    }

    let minted = id(DOCS, 6);
    let hosted = super::effects::hosted(1);
    let insert = super::effects::authored((2, 1, 1), &[], &[], Some((&minted, 1.0)));
    let original = Verdict {
        author: 2,
        counter: 1,
        rejected: false,
        inserts: vec![(DOCS.to_owned(), minted.clone(), hosted.clone())],
    };
    let mut ends = Vec::new();
    for (name, me) in [("insert-one", 0), ("insert-heard", 4), ("insert-asked", 5)] {
        let (dir, store) = kept(&format!("verdicts-{name}"), me)?;
        store
            .session()
            .place(std::slice::from_ref(&insert), &[], &[])
            .map_err(fail)?;
        let mut links = member_links(&store, me, usize::try_from(me).map_err(fail)?, true)?;
        links.opened(&store, 9, [9; 32], true).map_err(fail)?;
        links.effects().for_each(drop);
        ends.push((dir, store, links));
    }
    let [
        (one_dir, one, mut first),
        (heard_dir, heard_store, mut heard_links),
        (asked_dir, asked, mut asking),
    ] = <[_; 3]>::try_from(ends).map_err(|_| "three ends".to_owned())?;
    let one_resolve = heard(&mut first, &one, original.clone())?;
    resolved(&one, &one_resolve, &hosted)?;
    let heard_resolve = heard(&mut heard_links, &heard_store, original.clone())?;
    resolved(&heard_store, &heard_resolve, &hosted)?;
    let one_asked =
        one_resolve == [(DOCS.to_owned(), minted.clone())] && one_resolve == heard_resolve;
    let mut answers = Vec::new();
    first.opened(&one, 1, [4; 32], true).map_err(fail)?;
    asking.opened(&asked, 1, [1; 32], true).map_err(fail)?;
    let mut asked_resolve = Vec::new();
    loop {
        let to_asking = over(&mut first, 1);
        let mut to_first = Vec::new();
        for effect in asking.effects() {
            match effect {
                Effect::Send { link: 1, bytes } => to_first.extend(bytes),
                Effect::Resolve { inserts } => asked_resolve.extend(inserts),
                _ => {}
            }
        }
        if to_asking.is_empty() && to_first.is_empty() {
            break;
        }
        answers.extend_from_slice(&to_asking);
        asking.received(&asked, 1, &to_asking).map_err(fail)?;
        first.received(&one, 1, &to_first).map_err(fail)?;
    }
    let one_asked = one_asked && asked_resolve == one_resolve;
    resolved(&asked, &asked_resolve, &hosted)?;
    let original_bytes = remote::link::wire::Message::Verdict(original).encode();
    let rebuilt = answers
        .windows(original_bytes.len())
        .any(|window| window == original_bytes.as_slice());
    let state = |store: &storage::EmbeddedStore| -> Out<serde_json::Value> {
        Ok(json!({
            "minted": shows(store, &minted)?,
            "hosted": shows(store, &hosted)?,
            "undecided": store.session().undecided().map_err(fail)?.len(),
        }))
    };
    let (heard_state, asked_state) = (state(&heard_store)?, state(&asked)?);
    let same = heard_state == asked_state;
    let answered = first.counts.answered;
    held &= one_asked && rebuilt && same && asking.counts.answered == 0 && answered == 1;
    drop((first, heard_links, asking, one, heard_store, asked));
    for dir in [one_dir, heard_dir, asked_dir] {
        std::fs::remove_dir_all(&dir).ok();
    }
    Ok(json!({
        "case": "verdicts",
        "held": held,
        "rows": rows,
        "insert": {
            "resolvedOnce": one_asked,
            "rebuiltEqualsOriginal": rebuilt,
            "answered": answered,
            "heard": heard_state,
            "asked": asked_state,
            "same": same,
        },
    }))
}

/// docs/spec/sync/peers.yaml, Link: member 0 takes author 5's frames over its link to member 1,
/// two of them waiting there on author 6's first frame; author 5 moves to member 2's side, the
/// switch's `left` names both, and the link to member 1 closes before author 6's frame arrives
/// over member 2's link, then author 5's next. Every frame of author 5 below the vector places.
fn stranded() -> Out<serde_json::Value> {
    use remote::link::wire::{Message, Note};
    let (dir, member) = one("stranded")?;
    let store = &member.store;
    let row = super::effects::hosted(1);
    let mut links = member_links(store, 0, 0, true)?;
    for far in [1, 2] {
        links
            .opened(store, far, key(far as usize), true)
            .map_err(fail)?;
    }
    let note = |from: usize, to: usize, generation: u64, open: bool| {
        Message::Note(Note {
            from: key(from),
            author: u32::try_from(from).unwrap_or_default(),
            to: key(to),
            generation,
            open,
        })
    };
    let frame = |(author, counter, stamp): (u32, u64, u64), past: Vec<(u32, u64)>| {
        let frame = wrote(
            (author, counter, stamp),
            &row,
            &[("slug", Value::Float64(counter as f64))],
        );
        let mut bytes = Writer::new();
        frame.encode(&mut bytes);
        let signature = seed(author as usize).map_or([0; 64], |seed| seed.framed(&bytes.finish()));
        Message::Frame {
            prior: (counter == 1).then_some(storage::Prior::First),
            signature,
            frame,
            past,
        }
    };
    let feed = |links: &mut Links, link: u32, messages: Vec<Message>| -> Out<()> {
        let bytes: Vec<u8> = messages.iter().flat_map(Message::encode).collect();
        links.received(store, link, &bytes).map_err(fail)
    };
    feed(
        &mut links,
        1,
        vec![
            Message::Hello { vector: Vec::new() },
            note(1, 0, 1, true),
            note(1, 5, 1, true),
            note(5, 1, 1, true),
        ],
    )?;
    feed(
        &mut links,
        2,
        vec![
            Message::Hello { vector: Vec::new() },
            note(2, 0, 1, true),
            note(2, 6, 1, true),
            note(6, 2, 1, true),
        ],
    )?;
    let took = links
        .effects()
        .filter_map(|effect| match effect {
            Effect::Send { link, bytes } => Some((link, messages(&bytes))),
            _ => None,
        })
        .any(|(link, sent)| {
            link == 1
                && sent.iter().any(
                    |message| matches!(message, Message::Take(take) if take.iter().any(|(author, _)| *author == 5)),
                )
        });
    feed(
        &mut links,
        1,
        vec![
            frame((5, 1, 2), vec![(6, 1)]),
            frame((5, 2, 3), vec![(6, 1)]),
        ],
    )?;
    feed(
        &mut links,
        2,
        vec![note(2, 5, 1, true), note(5, 2, 2, true)],
    )?;
    feed(&mut links, 1, vec![note(1, 5, 2, false)])?;
    feed(&mut links, 1, vec![Message::Left(vec![(5, 2)])])?;
    links.ended(store, 1).map_err(fail)?;
    feed(
        &mut links,
        2,
        vec![frame((6, 1, 1), Vec::new()), frame((5, 3, 4), Vec::new())],
    )?;
    let through = store
        .session()
        .vector()
        .map_err(fail)?
        .iter()
        .find(|(author, _)| *author == 5)
        .map_or_default(|(_, counter)| *counter);
    let placed = store.session().frames(5, 0).map_err(fail)?.len();
    drop(member);
    std::fs::remove_dir_all(&dir).ok();
    Ok(json!({
        "case": "stranded",
        "held": took && through == 3 && placed == 3,
        "tookOverFirst": took,
        "vector": through,
        "placed": placed,
    }))
}

/// docs/spec/sync/peers.yaml, Carried: two linked members, both lanes up and taking records to
/// carry. Member 1 inserts a row holding a title, which member 0 places as member 1's field-log
/// row the deployment has not answered. Member 0's lane falls and it writes a slug of another row,
/// a mark on that title, standing on member 1's row, and another slug: the first is handed to
/// member 1, the mark is not, since only its author holds what the deployment re-derives it from,
/// and neither is the slug behind it, which waits in its author's counter order.
fn alone() -> Out<serde_json::Value> {
    const TITLED: u64 = 500;
    let dir = std::env::temp_dir().join("bench-link-alone");
    let config = Config {
        members: 2,
        records: 0,
        workload: Workload::Text,
        links: Delivery::Ordered,
        authz: false,
        poison: false,
        seed: 1,
    };
    let mut peers = Vec::new();
    for me in 0..2_usize {
        let member = Member::open(&dir, u32::try_from(me).map_err(fail)?, &config)?;
        member.base(2, false, true)?;
        member.store.session().open(member.me).map_err(fail)?;
        let mut links = member_links(&member.store, member.me, me, true)?;
        links.carries();
        floors(&mut links, 2);
        peers.push(Peer { member, links });
    }
    for (me, far) in [(0_usize, 1_usize), (1, 0)] {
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
    let mut pipes: [VecDeque<Vec<u8>>; 2] = [VecDeque::new(), VecDeque::new()];
    let mut handed = BTreeSet::new();
    let mut round = 0_usize;
    let pump = |peers: &mut Vec<Peer>,
                pipes: &mut [VecDeque<Vec<u8>>; 2],
                handed: &mut BTreeSet<(u32, u64)>,
                round: &mut usize|
     -> Out<()> {
        let mut quiet = 0;
        while quiet < 2 && *round < 1_000 {
            *round += 1;
            let mut moved = false;
            for (to, pipe) in pipes.iter_mut().enumerate() {
                let peer = peers.get_mut(to).ok_or("a peer")?;
                peer.member.time(*round)?;
                let far = u32::try_from(1 - to).map_err(fail)?;
                for bytes in std::mem::take(pipe) {
                    moved = true;
                    for message in messages(&bytes) {
                        if let remote::link::wire::Message::Carried {
                            to: None, frame, ..
                        } = message
                        {
                            handed.insert((frame.author, frame.counter));
                        }
                    }
                    peer.links
                        .received(&peer.member.store, far, &bytes)
                        .map_err(fail)?;
                }
                peer.links.writable(&peer.member.store, far).map_err(fail)?;
            }
            for (me, peer) in peers.iter_mut().enumerate() {
                let effects: Vec<Effect> = peer.links.effects().collect();
                for effect in effects {
                    if let Effect::Send { bytes, .. } = effect
                        && let Some(pipe) = pipes.get_mut(1 - me)
                    {
                        moved = true;
                        pipe.push_back(bytes);
                    }
                }
            }
            quiet = if moved { 0 } else { quiet + 1 };
        }
        Ok(())
    };
    let mut next = 1_u64;
    let mut write =
        |peer: &mut Peer, call: Call, round: usize, uploads: u32| -> Out<(u64, bool, usize)> {
            next += 1;
            let counter = next;
            peer.member.call(call, round, counter, false)?;
            let queued = peer.member.queued()?;
            let frame = peer
                .member
                .store
                .session()
                .frame(peer.member.me, queued)
                .map_err(fail)?
                .ok_or("a queued frame")?;
            let rows = frame.fields.len();
            let mut push = record(&frame);
            let stands = peer
                .member
                .store
                .fields()
                .needs(&push.fields)
                .map_err(fail)?
                .is_some();
            push.uploads = uploads;
            peer.links
                .queued(&peer.member.store, queued, push)
                .map_err(fail)?;
            Ok((queued, stands, rows))
        };
    let mut rows = 0;
    for call in [Call::Titled { doc: TITLED }, Call::Retitle { doc: TITLED }] {
        let (_, _, field_rows) = write(peers.get_mut(1).ok_or("a peer")?, call, round, 0)?;
        rows += field_rows;
        pump(&mut peers, &mut pipes, &mut handed, &mut round)?;
    }
    let placed = peers
        .first()
        .ok_or("a peer")?
        .member
        .store
        .doc()
        .image(DOCS, &id(DOCS, TITLED))
        .map_err(fail)?
        .is_some();
    let author = peers.get_mut(0).ok_or("a peer")?;
    author
        .links
        .lane(&author.member.store, false)
        .map_err(fail)?;
    let mut written = Vec::new();
    for (call, uploads) in [
        (Call::Slug { doc: 2, slug: 7 }, 0),
        (Call::Retitle { doc: TITLED }, 1),
        (Call::Slug { doc: 3, slug: 8 }, 0),
    ] {
        let author = peers.get_mut(0).ok_or("a peer")?;
        let (counter, stands, _) = write(author, call, round, uploads)?;
        written.push((counter, stands, uploads > 0));
        pump(&mut peers, &mut pipes, &mut handed, &mut round)?;
    }
    // docs/spec/mutations/admission.yaml, Asked: a record in custody is never rewritten: Close
    // touches none, and a reclock of the one handed is refused.
    let store = &peers.first().ok_or("a peer")?.member.store;
    let queue = |store: &storage::EmbeddedStore| -> Out<Vec<storage::push::Push>> {
        let pushes = store.remote().envelope();
        let mut out = Vec::new();
        let mut at = pushes.after(None).map_err(fail)?;
        while let Some(queued) = at.take() {
            at = pushes
                .after(Some((
                    queued.push.commit_seq,
                    queued.push.mutation_id.as_str(),
                )))
                .map_err(fail)?;
            out.push(queued.push);
        }
        Ok(out)
    };
    let before = queue(store)?;
    store.session().close().map_err(fail)?;
    let first = written.first().map_or_default(|(counter, ..)| *counter);
    let refused = store
        .fields()
        .reclock(first.saturating_sub(1), 9)
        .err()
        .map(|error| error.code().to_owned());
    let rewrites = before
        .iter()
        .zip(queue(store)?)
        .filter(|(was, now)| **was != *now)
        .count();
    drop(peers);
    std::fs::remove_dir_all(&dir).ok();
    let was = |at: usize| {
        written
            .get(at)
            .is_some_and(|(counter, ..)| handed.contains(&(0, *counter)))
    };
    let alone: Vec<u64> = written
        .iter()
        .filter(|(_, stands, uploads)| *stands || *uploads)
        .map(|(counter, ..)| *counter)
        .collect();
    Ok(json!({
        "case": "alone",
        "placed": placed,
        "fieldRows": rows,
        "standing": written.iter().filter(|(_, stands, _)| *stands).count(),
        "alone": alone.len(),
        "handedBefore": was(0),
        "aloneHanded": alone.iter().filter(|counter| handed.contains(&(0, **counter))).count(),
        "behindHanded": usize::from(was(2)),
        "custodyRewrite": refused,
        "custodyRewrites": rewrites,
    }))
}

/// One wire message's name, for the counts.
const fn kind(message: &remote::link::wire::Message) -> &'static str {
    use remote::link::wire::Message;
    match message {
        Message::Hello { .. } => "hello",
        Message::Frame { .. } => "frame",
        Message::Verdict(_) => "verdict",
        Message::Lane(_) => "lane",
        Message::Note(_) => "note",
        Message::Carried { .. } => "carried",
        Message::Admitted(_) => "admitted",
        Message::Take(_) => "take",
        Message::Leave(_) => "leave",
        Message::Left(_) => "left",
        Message::Holds(_) => "holds",
        Message::Undecided(_) => "undecided",
    }
}

/// docs/spec/sync/peers.yaml, Return, Carried: the `shared` product check's shape on two members
/// linked to each other, the deployment answering each round's pushes one round later as one
/// call, its verdicts going to each record's author as the core hands them (`settled`) and to no
/// one else. `peer`: member 0, its lane up, queues `RECORDS` records of one row's plain field;
/// `both`: member 1, its lane down, queues as many; `land`: member 1's lane rises; `relink`: the
/// link ends and opens again with nothing new on either end. Counted for
/// each phase: the rounds (round trips to the deployment) until every record of it is admitted,
/// the most records one round pushed, the messages and bytes each end sent by kind, and the
/// records a member released to push that are another's, none while neither takes any. Without a
/// session the driver pushes every queued record in its batches, so a phase lands in one round.
fn shared() -> Out<serde_json::Value> {
    const RECORDS: u64 = 200;
    let dir = std::env::temp_dir().join("bench-link-shared");
    let config = Config {
        members: 2,
        records: 0,
        workload: Workload::Plain,
        links: Delivery::Ordered,
        authz: false,
        poison: false,
        seed: 1,
    };
    let mut peers = Vec::new();
    let mut lanes = [true, false];
    for (me, up) in lanes.into_iter().enumerate() {
        let member = Member::open(&dir, u32::try_from(me).map_err(fail)?, &config)?;
        member.base(2, false, false)?;
        member.store.session().open(member.me).map_err(fail)?;
        let mut links = member_links(&member.store, member.me, me, up)?;
        floors(&mut links, 2);
        peers.push(Peer { member, links });
    }
    for (me, far) in [(0_usize, 1_usize), (1, 0)] {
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
    let mut pipes: [VecDeque<Vec<u8>>; 2] = [VecDeque::new(), VecDeque::new()];
    let mut deployment = Deployment {
        ready: BTreeMap::from([(0, 1), (1, 1)]),
        ..Deployment::default()
    };
    let mut answering: Vec<(u32, u64)> = Vec::new();
    let mut round = 0_usize;
    let mut phases = Vec::new();
    for (phase, author) in [
        ("peer", Some(0_usize)),
        ("both", Some(1)),
        ("land", None),
        ("relink", None),
    ] {
        if author.is_none() {
            lanes[1] = true;
            let peer = peers.get_mut(1).ok_or("a peer")?;
            peer.links.lane(&peer.member.store, true).map_err(fail)?;
        }
        if phase == "relink" {
            for (me, far) in [(0_usize, 1_usize), (1, 0)] {
                let peer = peers.get_mut(me).ok_or("a peer")?;
                let link = u32::try_from(far).map_err(fail)?;
                peer.links.ended(&peer.member.store, link).map_err(fail)?;
                peer.links
                    .opened(&peer.member.store, link, key(far), true)
                    .map_err(fail)?;
            }
        }
        let mut sent: [BTreeMap<&'static str, (u64, u64)>; 2] = [BTreeMap::new(), BTreeMap::new()];
        let mut uncarried = 0_u64;
        let mut widest = 0_usize;
        if let Some(author) = author {
            let peer = peers.get_mut(author).ok_or("a peer")?;
            for at in 0..RECORDS {
                let counter = 2 + at;
                let slug = i64::try_from(counter).map_err(fail)?;
                peer.member
                    .call(Call::Slug { doc: 1, slug }, round, counter, false)?;
                let queued = peer.member.queued()?;
                let frame = peer
                    .member
                    .store
                    .session()
                    .frame(peer.member.me, queued)
                    .map_err(fail)?
                    .ok_or("a queued frame")?;
                peer.links
                    .queued(&peer.member.store, queued, record(&frame))
                    .map_err(fail)?;
            }
        }
        let goal = author.map_or(2 * RECORDS, |_| RECORDS);
        let began = deployment.pushed;
        let start = round;
        let mut landed = round;
        let mut quiet = 0;
        while quiet < 4 && round < start + 10_000 {
            round += 1;
            let mut moved = false;
            for (me, answered) in std::mem::take(&mut answering)
                .into_iter()
                .fold([Vec::new(), Vec::new()], |mut by, (author, counter)| {
                    if let Some(of) = by.get_mut(author as usize) {
                        of.push(counter);
                    }
                    by
                })
                .into_iter()
                .enumerate()
            {
                let peer = peers.get_mut(me).ok_or("a peer")?;
                for counter in answered {
                    moved = true;
                    peer.links
                        .settled(&peer.member.store, counter, false, Vec::new())
                        .map_err(fail)?;
                }
            }
            for (to, pipe) in pipes.iter_mut().enumerate() {
                let peer = peers.get_mut(to).ok_or("a peer")?;
                peer.member.time(round)?;
                let far = u32::try_from(1 - to).map_err(fail)?;
                for bytes in std::mem::take(pipe) {
                    moved = true;
                    peer.links
                        .received(&peer.member.store, far, &bytes)
                        .map_err(fail)?;
                }
                peer.links.writable(&peer.member.store, far).map_err(fail)?;
            }
            let mut pushed = 0;
            for (me, up) in lanes.into_iter().enumerate() {
                let peer = peers.get_mut(me).ok_or("a peer")?;
                for effect in peer.links.effects() {
                    match effect {
                        Effect::Send { bytes, .. } => {
                            moved = true;
                            for message in messages(&bytes) {
                                let counted = sent
                                    .get_mut(me)
                                    .ok_or("a count")?
                                    .entry(kind(&message))
                                    .or_default();
                                counted.0 += 1;
                                counted.1 += message.encode().len() as u64;
                            }
                            pipes.get_mut(1 - me).ok_or("a pipe")?.push_back(bytes);
                        }
                        Effect::Push { author, counter } if author == peer.member.me && up => {
                            moved = true;
                            pushed += 1;
                            if deployment.push(author, counter, None) {
                                answering.push((author, counter));
                            }
                        }
                        Effect::Push { .. } => uncarried += 1,
                        Effect::Refuse { .. }
                        | Effect::Close { .. }
                        | Effect::Held { .. }
                        | Effect::Resolve { .. }
                        | Effect::Pending { .. } => {}
                    }
                }
            }
            widest = widest.max(pushed);
            if pushed > 0 {
                landed = round;
            }
            quiet = if moved { 0 } else { quiet + 1 };
        }
        let admitted = deployment.pushed - began;
        let per = |count: u64| count as f64 / RECORDS as f64;
        let ends: Vec<serde_json::Value> = sent
            .iter()
            .map(|kinds| {
                let messages: u64 = kinds.values().map(|(count, _)| count).sum();
                let bytes: u64 = kinds.values().map(|(_, bytes)| bytes).sum();
                json!({
                    "messagesPerRecord": per(messages),
                    "bytesPerRecord": per(bytes),
                    "kinds": kinds
                        .iter()
                        .map(|(name, (count, bytes))| (name.to_string(), json!([count, bytes])))
                        .collect::<serde_json::Map<_, _>>(),
                })
            })
            .collect();
        phases.push(json!({
            "phase": phase,
            "roundTrips": landed.saturating_sub(start),
            "widestPush": widest,
            "admitted": admitted,
            "goal": goal,
            "uncarried": uncarried,
            "a": ends.first(),
            "b": ends.get(1),
        }));
    }
    let landed = deployment.ready.get(&0).copied().unwrap_or_default() == RECORDS + 1
        && deployment.ready.get(&1).copied().unwrap_or_default() == RECORDS + 1;
    drop(peers);
    std::fs::remove_dir_all(&dir).ok();
    Ok(json!({
        "case": "shared",
        "held": landed,
        "phases": phases,
        "gaps": deployment.gaps,
        "again": deployment.again,
    }))
}
