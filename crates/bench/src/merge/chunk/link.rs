//! `chunk link <topology|heal|carry|custody|identity> [seeds]`: arch/p2p-h/lanes-records.md §L,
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
//! - `identity`: an author that sends two frames at one counter, and a key the directory does not
//!   name, each refused `identity`.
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
    number,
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

#[derive(Default)]
struct Tally {
    records: u64,
    keystrokes: u64,
    push_bytes: u64,
    violations: u64,
    holds: u64,
    refused: u64,
    heal_bytes: u64,
}

struct Peer {
    member: Member,
    links: Links,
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
        let links = Links::new(member.me, key(me), lane);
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
    loop {
        let down = config.partition && round >= third && round < healed;
        let mut opening = Vec::new();
        let mut closing = Vec::new();
        for pair in &wanted {
            let up = !(refused_links.contains(pair) || down && pair.0 == 0);
            match (up, open.contains(pair)) {
                (true, false) => opening.push(*pair),
                (false, true) => closing.push(*pair),
                _ => {}
            }
        }
        for (a, b) in closing {
            open.remove(&(a, b));
            pipes.remove(&(a, b));
            pipes.remove(&(b, a));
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
            let link = u32::try_from(from).map_err(fail)?;
            for bytes in chunks {
                delivered += bytes.len() as u64;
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
                if tally.records >= config.records as u64 || !random.chance(50) {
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
                    row_id: super::effects::id(DOCS, 2),
                });
                let bytes = remote::link::wire::Message::Frame {
                    prior: None,
                    frame: forged,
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
                        if deployment.push(author, counter, frame) {
                            admitted.push((author, counter));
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
                    for (of, at) in deps
                        .get(&(frame.author, frame.counter))
                        .into_iter()
                        .flatten()
                    {
                        if *of != peer.member.me && now.get(of).copied().unwrap_or_default() < *at {
                            tally.violations += 1;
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
        views.insert(peer.member.view(&ids)?);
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
    std::fs::remove_dir_all(&dir).ok();
    Ok(json!({
        "shape": config.shape.name(),
        "members": config.members,
        "records": tally.records,
        "partition": config.partition,
        "lanes": match config.lanes { Lanes::Up => "up", Lanes::AuthorDown => "authorDown", Lanes::AllDown => "allDown" },
        "views": views.len(),
        "unheld": held_records,
        "causalViolations": tally.violations,
        "framesPerRecord": frames as f64 / records,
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
        "holds": tally.holds,
        "refused": tally.refused,
        "deployment": {
            "pushed": deployment.pushed,
            "again": deployment.again,
            "gaps": deployment.gaps,
            "early": deployment.early,
            "unadmitted": unadmitted,
        },
    }))
}

pub(super) fn run_case(arguments: &[String]) -> Out<()> {
    let case = arguments.first().map_or("topology", String::as_str);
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
            "custody" => {
                line["deployment"]["unadmitted"] != 0
                    || line["deployment"]["gaps"] != 0
                    || line["deployment"]["early"] != 0
                    || line["views"] != 1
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
    let mut links = Links::new(0, key(0), true);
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
