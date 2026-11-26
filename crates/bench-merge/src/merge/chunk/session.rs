//! A session's return (arch/p2p-h/spike-ahead.md, S1 in spikes.md): members with no deployment in
//! reach author against one shared view, the fork's head plus every committed row, and then each
//! author's rows reach the deployment, which moved on meanwhile, one author after another. The
//! oracle is the text's own: a delete that names nothing leaves a char that should be gone, and
//! every device converges.
//!
//! A writer the field never indexed is named in the session by a number past every index. On the
//! return its record names it as the call's own writer (`Who::Named(0)`), and another unindexed
//! member by its place in the call's name table (docs/spec/fields/ids.yaml, Named). A delete of
//! another member's session text is flagged ahead (docs/spec/sync/peers.yaml, Ahead); `control`
//! sends it unflagged.

mod items;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::Bound;
use sequence::chunk::key::{Author, El, Key, Minter, Run, Who, levels};
use sequence::chunk::mint::mint;
use sequence::chunk::op::{Op, Row};
use sequence::chunk::router::Router;
use sequence::chunk::text::{Seg, Span};
use sequence::{WRITER, Writer};
use serde_json::json;

use super::world::{
    Control, Dev, Out, Random, Rec, World, char_id, check, fault, id_char, key_bytes, ratio, writer,
};

/// The session's numbers for writers the field never indexed: past every index a field gives.
const BASE: u32 = 1 << 24;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Arrival {
    /// The session's commit order.
    Commit,
    /// One author's rows after another's, in a seeded order.
    Authors,
    /// An author drains while its next record's dependencies are decided.
    Gated,
}

struct Member {
    writer: Writer,
    who: u32,
    chars: i64,
    caret: usize,
    queue: Vec<usize>,
}

struct Sent {
    rec: Rec,
    author: usize,
    deps: Vec<usize>,
    named: BTreeSet<u32>,
}

struct Config {
    members: usize,
    indexed: usize,
    rounds: usize,
    online: usize,
    deletes: f64,
    hot: f64,
    arrival: Arrival,
    seed: u32,
    /// The most chars one record inserts or deletes.
    burst: usize,
    bytes: usize,
    /// Members that never return.
    absent: usize,
    /// Deletes of another member's session text go unflagged.
    control: bool,
}

fn joined(spans: &mut Vec<Span>, char: Span) {
    match spans.last_mut() {
        Some(last)
            if last.run == char.run
                && last.off + i64::try_from(last.len).unwrap_or(i64::MAX) == char.off =>
        {
            last.len += 1;
        }
        _ => spans.push(Span { len: 1, ..char }),
    }
}

fn key_of(span: &Span) -> Key<'_> {
    Key::char(&span.run, span.off)
}

fn rename(run: &Run, map: &mut dyn FnMut(u32) -> Who) -> Run {
    run.iter()
        .map(|element| match element {
            El::At(position, author) => match author.who {
                Who::Index(index) if index >= BASE => El::At(
                    *position,
                    Author {
                        who: map(index),
                        minter: author.minter,
                    },
                ),
                _ => element.clone(),
            },
            other => other.clone(),
        })
        .collect()
}

fn renamed(op: &Op, map: &mut dyn FnMut(u32) -> Who) -> Op {
    let mut spans = |spans: &[Span]| -> Vec<Span> {
        spans
            .iter()
            .map(|span| Span {
                run: rename(&span.run, map),
                off: span.off,
                len: span.len,
            })
            .collect()
    };
    match op {
        Op::Insert { spans: at, text } => Op::Insert {
            spans: spans(at),
            text: text.clone(),
        },
        Op::Delete { spans: at } => Op::Delete { spans: spans(at) },
        Op::Ahead(inner) => Op::Ahead(Box::new(renamed(inner, map))),
        other => other.clone(),
    }
}

fn keystroke(d: &mut Dev, world: &mut World, caret: &mut usize, deletes: f64) -> Out<()> {
    let n = d.len(world)?;
    let roll = world.random.next();
    if roll < 0.03 || *caret > n {
        *caret = world.random.below(n + 1);
    }
    if roll > 1.0 - deletes && *caret > 0 {
        d.erase(world, *caret - 1, 1)?;
        *caret -= 1;
        return Ok(());
    }
    d.kind(world, *caret, 1)?;
    *caret += 1;
    Ok(())
}

/// The order the authors' rows reach the deployment, the members that never return, and how
/// often a gated author waited.
fn arrival(
    config: &Config,
    members: &[Member],
    sent: &[Sent],
    random: &mut Random,
) -> Out<(Vec<usize>, HashSet<usize>, usize)> {
    let mut order: Vec<usize> = Vec::new();
    let mut gone: HashSet<usize> = HashSet::new();
    let mut waits = 0usize;
    if config.arrival == Arrival::Commit {
        // Slots are numbered round by round and a round's ops saw none of their own round, so
        // slot order is a commit order.
        for member in members {
            order.extend(member.queue.iter().copied());
        }
        order.sort_unstable();
        return Ok((order, gone, waits));
    }
    let mut ids: Vec<usize> = (0..members.len()).collect();
    for at in (1..ids.len()).rev() {
        ids.swap(at, random.below(at + 1));
    }
    gone.extend(ids.iter().take(config.absent).copied());
    if config.arrival == Arrival::Authors {
        for index in ids.into_iter().skip(config.absent) {
            if let Some(member) = members.get(index) {
                order.extend(member.queue.iter().copied());
            }
        }
        return Ok((order, gone, waits));
    }
    let mut at: Vec<usize> = vec![0; members.len()];
    let mut decided: HashSet<usize> = HashSet::new();
    let total: usize = members.iter().map(|member| member.queue.len()).sum();
    let mut turn = 0usize;
    let mut stalled = 0usize;
    while order.len() < total {
        let index = ids.get(turn % ids.len()).copied().unwrap_or(0);
        turn += 1;
        let Some(member) = members.get(index) else {
            continue;
        };
        let mut moved = false;
        loop {
            let position = at.get(index).copied().unwrap_or(0);
            let Some(slot) = member.queue.get(position).copied() else {
                break;
            };
            let ready = sent
                .get(slot)
                .is_some_and(|entry| entry.deps.iter().all(|dep| decided.contains(dep)));
            if !ready {
                waits += 1;
                break;
            }
            decided.insert(slot);
            order.push(slot);
            if let Some(position) = at.get_mut(index) {
                *position += 1;
            }
            moved = true;
        }
        stalled = if moved { 0 } else { stalled + 1 };
        if stalled > ids.len() {
            return Err("gated return: every author waits".to_owned());
        }
    }
    Ok((order, gone, waits))
}

#[expect(clippy::too_many_lines, reason = "one run and its counts")]
fn session(config: &Config) -> Out<serde_json::Value> {
    let bound = Bound {
        bytes: config.bytes,
        chars: usize::MAX,
        runs: Bound::RUNS,
    };
    let mut world = World::new(2000, bound, Random::new(config.seed), 0.0, Control::None)?;
    let mut random = Random::new(config.seed.wrapping_mul(7919).wrapping_add(13));

    // Before the session: the indexed members typed online, so the field's dictionary holds them.
    let mut early: Vec<Dev> = (0..config.indexed)
        .map(|index| Dev::new(index + 1, &world))
        .collect();
    let mut carets: Vec<usize> = (0..config.indexed).map(|index| index * 37 % 2000).collect();
    for _ in 0..5 {
        for (index, d) in early.iter_mut().enumerate() {
            let caret = carets.get_mut(index).ok_or("caret")?;
            keystroke(d, &mut world, caret, 0.0)?;
            d.send(&mut world, 64)?;
        }
        world.fold()?;
        for d in &mut early {
            d.sync(&mut world)?;
        }
    }

    // The fork: the head the session starts from.
    let mut view: Chunk = world.field.head();
    let router: Router = world.field.router.clone();
    let mut interned: HashMap<u32, Writer> = HashMap::new();
    let mut members: Vec<Member> = Vec::new();
    let hot = 1000;
    for index in 0..config.members {
        let writer = writer(index + 1);
        let who = if let Some(real) = world.writers.get(&writer) {
            real
        } else {
            let who = BASE + u32::try_from(interned.len()).unwrap_or(u32::MAX);
            interned.insert(who, writer);
            who
        };
        let chars = early.get(index).map_or(1, |d| d.chars);
        let caret = if random.next() < config.hot {
            hot
        } else {
            random.below(2000)
        };
        members.push(Member {
            writer,
            who,
            chars,
            caret,
            queue: Vec::new(),
        });
    }

    // The session: every member authors one op a round against the round's view, committed in a
    // seeded order.
    let mut sent: Vec<Sent> = Vec::new();
    let mut owner: HashMap<u32, usize> = HashMap::new();
    let mut commits = 0usize;
    let mut struck = 0usize;
    for _ in 0..config.rounds {
        let snapshot = view.clone();
        let rendered: Vec<char> = snapshot.text.render().chars().collect();
        let n = rendered.len();
        let mut round: Vec<usize> = Vec::new();
        for (index, member) in members.iter_mut().enumerate() {
            let roll = random.next();
            if roll < 0.03 || member.caret > n {
                member.caret = random.below(n + 1);
            }
            let author = Author {
                who: Who::Index(member.who),
                minter: Minter::Device,
            };
            let id = world.next_rec;
            world.next_rec += 1;
            let mut deps = Vec::new();
            let burst = if config.burst > 1 {
                1 + random.below(config.burst)
            } else {
                1
            };
            let rec = if roll > 1.0 - config.deletes && member.caret > 0 {
                let from = member.caret - burst.min(member.caret);
                let (mut plain, mut flagged, mut del) = (Vec::new(), Vec::new(), Vec::new());
                for at in from..member.caret {
                    let Some(span) = snapshot.text.at(at) else {
                        continue;
                    };
                    let char = char_id(rendered.get(at).copied().ok_or("rendered")?);
                    del.push(char);
                    let other = owner
                        .get(&char)
                        .filter(|by| sent.get(**by).is_some_and(|other| other.author != index))
                        .copied();
                    if let Some(by) = other {
                        deps.push(by);
                        struck += 1;
                    }
                    if other.is_some() && !config.control {
                        joined(&mut flagged, span);
                    } else {
                        joined(&mut plain, span);
                    }
                }
                if del.is_empty() {
                    continue;
                }
                member.caret = from;
                let mut ops = Vec::new();
                if !plain.is_empty() {
                    ops.push(Op::Delete { spans: plain });
                }
                if !flagged.is_empty() {
                    ops.push(Op::Ahead(Box::new(Op::Delete { spans: flagged })));
                }
                Rec {
                    id,
                    writer: member.writer,
                    names: Vec::new(),
                    ops,
                    ins: Vec::new(),
                    del,
                    mark: None,
                    sent: true,
                }
            } else {
                let p = member.caret.min(n);
                let left = p.checked_sub(1).and_then(|at| snapshot.text.at(at));
                let right = snapshot.text.at(p);
                let made = mint(
                    left.as_ref().map(key_of).as_ref(),
                    right.as_ref().map(key_of).as_ref(),
                    burst,
                    author,
                    &mut member.chars,
                    &router,
                )
                .map_err(fault)?;
                let mut ins = Vec::new();
                let mut text = String::new();
                for _ in 0..burst {
                    ins.push(world.next_id);
                    text.push(id_char(world.next_id));
                    world.next_id += 1;
                }
                member.caret += burst;
                Rec {
                    id,
                    writer: member.writer,
                    names: Vec::new(),
                    ops: vec![Op::Insert {
                        spans: vec![Span {
                            run: made.run,
                            off: made.off,
                            len: burst,
                        }],
                        text,
                    }],
                    ins,
                    del: Vec::new(),
                    mark: None,
                    sent: true,
                }
            };
            let mut named = BTreeSet::new();
            for op in &rec.ops {
                for span in op.spans() {
                    for element in span.run.iter() {
                        if let El::At(
                            _,
                            Author {
                                who: Who::Index(other),
                                ..
                            },
                        ) = element
                            && *other != member.who
                            && interned.contains_key(other)
                        {
                            named.insert(*other);
                        }
                    }
                }
            }
            let slot = sent.len();
            for char in &rec.ins {
                owner.insert(*char, slot);
            }
            sent.push(Sent {
                rec,
                author: index,
                deps,
                named,
            });
            round.push(slot);
        }
        for at in (1..round.len()).rev() {
            round.swap(at, random.below(at + 1));
        }
        for slot in round {
            let Some(entry) = sent.get(slot) else {
                continue;
            };
            for op in &entry.rec.ops {
                let op = match op {
                    Op::Ahead(inner) => &**inner,
                    other => other,
                };
                match op {
                    Op::Delete { spans } => {
                        for span in spans {
                            view.strike(&router, span).map_err(fault)?;
                        }
                    }
                    Op::Insert { spans, text } => {
                        for span in spans {
                            view.place(
                                &router,
                                Seg::new(Rc::clone(&span.run), span.off, text.clone()),
                            )
                            .map_err(fault)?;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(member) = members.get_mut(entry.author) {
                member.queue.push(slot);
            }
            commits += 1;
        }
        world.snapshots.push(view.text.render());
    }
    let session_text = view.text.render();
    let session_deepest = view
        .text
        .segs
        .iter()
        .map(|seg| levels(&seg.run))
        .max()
        .unwrap_or(0);
    let session_keys = key_bytes(&view.text.segs)?;
    let session_live = view.text.chars().max(1);

    // Meanwhile the deployment moved: writers that never joined typed online.
    let mut online: Vec<Dev> = (0..config.online)
        .map(|index| Dev::new(config.members + index + 1, &world))
        .collect();
    let mut carets: Vec<usize> = (0..config.online).map(|index| index * 211 % 2000).collect();
    for _ in 0..config.rounds {
        for (index, d) in online.iter_mut().enumerate() {
            let caret = carets.get_mut(index).ok_or("caret")?;
            keystroke(d, &mut world, caret, config.deletes)?;
            d.send(&mut world, 64)?;
        }
        world.fold()?;
        for d in &mut online {
            if world.random.next() >= 0.3 {
                d.sync(&mut world)?;
            }
        }
    }
    let rekeys_before = world.field.rekeys;

    // The return: each author pushes its own rows, its own writer as the call's place 0 and the
    // other unindexed members its rows name after it, in its call's name table.
    let (order, gone, waits) = arrival(config, &members, &sent, &mut random)?;
    let (mut rows_naming, mut naming, mut row_bytes, mut table_bytes) = (0usize, 0, 0, 0);
    let mut folds = 0usize;
    let mut batch = 0usize;
    for slot in &order {
        let Some(entry) = sent.get(*slot) else {
            continue;
        };
        let own = entry.rec.writer;
        let mut rec = entry.rec.clone();
        rec.names = entry
            .named
            .iter()
            .filter_map(|index| interned.get(index).copied())
            .collect();
        let places: Vec<Writer> = std::iter::once(own)
            .chain(rec.names.iter().copied())
            .collect();
        rec.ops = entry
            .rec
            .ops
            .iter()
            .map(|op| {
                renamed(op, &mut |index| match interned
                    .get(&index)
                    .and_then(|named| places.iter().position(|place| place == named))
                {
                    Some(place) => Who::Named(u32::try_from(place).unwrap_or(u32::MAX)),
                    None => Who::Index(index),
                })
            })
            .collect();
        let table = u32::try_from(places.len()).unwrap_or(u32::MAX);
        row_bytes += Row {
            ops: rec.ops.clone(),
        }
        .encode(table)
        .map_err(fault)?
        .len();
        table_bytes += 1 + rec.names.len() * WRITER;
        if !entry.named.is_empty() {
            rows_naming += 1;
            naming += entry.named.len();
        }
        world.rows.push(rec);
        batch += 1;
        if batch == 64 {
            world.fold()?;
            folds += 1;
            batch = 0;
        }
    }
    world.fold()?;
    folds += 1;
    for d in &mut online {
        d.sync(&mut world)?;
    }
    for d in &mut early {
        d.sync(&mut world)?;
    }
    let mut devices: Vec<Dev> = online;
    let checked = check(&world, &mut devices)?;

    // The session's text against the deployment's: session chars that moved against each other.
    let head = world.field.head();
    let final_text = head.text.render();
    let position: HashMap<char, usize> = final_text
        .chars()
        .enumerate()
        .map(|(at, c)| (c, at))
        .collect();
    let mut flips = 0usize;
    let mut previous = None;
    for c in session_text.chars() {
        let Some(at) = position.get(&c) else {
            continue;
        };
        if previous.is_some_and(|previous| *at < previous) {
            flips += 1;
        }
        previous = Some(*at);
    }
    let live = head.text.chars().max(1);
    let mut keys = 0usize;
    let mut deepest = 0usize;
    for entry in world.field.router.entries() {
        if let Some(chunk) = world.field.store.chunks.get(&entry.inc) {
            keys += key_bytes(&chunk.text.segs)?;
            deepest = chunk
                .text
                .segs
                .iter()
                .map(|seg| levels(&seg.run))
                .fold(deepest, usize::max);
        }
    }
    let mut orphaned: HashSet<u32> = HashSet::new();
    for entry in &sent {
        if gone.contains(&entry.author) {
            continue;
        }
        for char in &entry.rec.del {
            let by = owner.get(char).and_then(|by| sent.get(*by));
            if by.is_some_and(|other| gone.contains(&other.author)) {
                orphaned.insert(*char);
            }
        }
    }
    let records = order.len().max(1);
    let failed = !checked.converged || checked.lost > 0 || checked.extra > 0 || checked.dup > 0;
    Ok(json!({
        "run": format!(
            "text {} members ({} indexed, {} never return) x {} rounds, {} online, deletes {}, hot {}, burst {}, bound {} B, {:?}, seed {}",
            config.members, config.indexed, config.absent, config.rounds, config.online,
            config.deletes, config.hot, config.burst, config.bytes, config.arrival, config.seed
        ),
        "failed": failed,
        "session: commits": commits,
        "session: deepest": session_deepest,
        "session: keyBytes/liveChar": ratio(session_keys, session_live),
        "deployment: rekeys while away": rekeys_before,
        "deployment: rekeys at the return": world.field.rekeys - rekeys_before,
        "deployment: deepest": deepest,
        "deployment: keyBytes/liveChar": ratio(keys, live),
        "return: records": order.len(),
        "return: folds": folds,
        "return: waits (gated)": waits,
        "return: records with a dependency": sent.iter().filter(|entry| !entry.deps.is_empty()).count(),
        "return: chars of another member's session text deleted": struck,
        "return: chars deleted whose author never returned": orphaned.len(),
        "return: rows naming another unindexed writer": rows_naming,
        "return: names/record": ratio(naming, records),
        "return: row bytes/record": ratio(row_bytes, records),
        "return: name table bytes/record": ratio(table_bytes, records),
        "return: records flagged ahead": sent.iter().filter(|entry| entry.rec.ops.iter().any(|op| matches!(op, Op::Ahead(_)))).count(),
        "ahead: chars kept": world.field.kept,
        "ahead: chars met by their insert": world.field.met,
        "oracle: converged": checked.converged,
        "oracle: lost": checked.lost,
        "oracle: extra (a delete that named nothing)": checked.extra,
        "oracle: dup": checked.dup,
        "oracle: session pairs out of order at the deployment": flips,
    }))
}

fn line(config: &Config) -> bool {
    match session(config) {
        Ok(line) => {
            let failed = line["failed"].as_bool().unwrap_or(true);
            println!("{line}");
            failed
        }
        Err(error) => {
            println!(
                "{}",
                json!({
                    "run": format!(
                        "text {} members ({} indexed) x {}, burst {}, bound {} B, {:?}, seed {}",
                        config.members, config.indexed, config.rounds, config.burst,
                        config.bytes, config.arrival, config.seed
                    ),
                    "error": error,
                })
            );
            true
        }
    }
}

/// `session text <seeds> [search <seeds>] [control]`: S1's four shapes under each arrival, then
/// the search's shapes (spike-ahead.md): small chunks and bursts, so re-keys fall between a delete
/// and its insert, and three members that never return. `session items <seeds> [control]`: lists
/// and trees. `control` sends what Ahead flags unflagged. Each prints one line a run, then a tally
/// of the runs that failed the oracle.
pub(super) fn run(arguments: &[String]) -> Out<()> {
    let control = arguments.last().is_some_and(|flag| flag == "control");
    let arguments = arguments
        .get(..arguments.len() - usize::from(control))
        .unwrap_or_default();
    match arguments {
        [kind, seeds, rest @ ..] if kind == "text" => {
            let seeds: u32 = seeds.parse().map_err(|_| "seeds")?;
            let search: u32 = match rest {
                [flag, searched] if flag == "search" => searched.parse().map_err(|_| "seeds")?,
                _ => 0,
            };
            text(seeds, search, control);
            Ok(())
        }
        [kind, seeds] if kind == "items" => {
            items::run(seeds.parse().map_err(|_| "seeds")?, control);
            Ok(())
        }
        _ => Err(
            "session text <seeds> [search <seeds>] [control] | session items <seeds> [control]"
                .to_owned(),
        ),
    }
}

fn text(seeds: u32, search: u32, control: bool) {
    let mut tally: HashMap<String, (usize, usize)> = HashMap::new();
    let mut count = |name: String, failed: bool| {
        let entry = tally.entry(name).or_default();
        entry.0 += usize::from(failed);
        entry.1 += 1;
    };
    let shapes: [(usize, usize, usize, f64, f64); 4] = [
        (10, 5, 200, 0.15, 0.5),
        (10, 0, 200, 0.15, 0.5),
        (100, 10, 200, 0.15, 0.2),
        (10, 5, 2000, 0.15, 0.5),
    ];
    for (members, indexed, rounds, deletes, hot) in shapes {
        for arrival in [Arrival::Commit, Arrival::Authors, Arrival::Gated] {
            for seed in 1..=seeds {
                let failed = line(&Config {
                    members,
                    indexed,
                    rounds,
                    online: 5,
                    deletes,
                    hot,
                    arrival,
                    seed,
                    burst: 1,
                    bytes: 4096,
                    absent: 0,
                    control,
                });
                count(format!("S1 shapes, {arrival:?}"), failed);
            }
        }
    }
    if search > 0 {
        for (members, indexed, rounds, deletes, hot, burst, bytes, absent) in [
            (10, 5, 200, 0.3, 0.8, 3, 256, 0),
            (10, 0, 200, 0.3, 0.8, 4, 128, 0),
            (30, 5, 100, 0.4, 1.0, 2, 512, 0),
            (10, 5, 200, 0.3, 0.8, 1, 256, 0),
            (10, 5, 200, 0.3, 0.8, 3, 256, 3),
            (100, 10, 200, 0.15, 0.2, 3, 4096, 0),
            (10, 5, 2000, 0.15, 0.5, 3, 4096, 0),
        ] {
            let seeds = if members * rounds > 5000 {
                search.min(3)
            } else {
                search
            };
            for arrival in [Arrival::Commit, Arrival::Authors] {
                for seed in 1..=seeds {
                    let failed = line(&Config {
                        members,
                        indexed,
                        rounds,
                        online: 5,
                        deletes,
                        hot,
                        arrival,
                        seed,
                        burst,
                        bytes,
                        absent,
                        control,
                    });
                    count(format!("search, {arrival:?}"), failed);
                }
            }
        }
    }
    let mut names: Vec<&String> = tally.keys().collect();
    names.sort();
    for name in names {
        let (failed, runs) = tally.get(name).copied().unwrap_or_default();
        println!(
            "{}",
            json!({ "tally": name, "failed": failed, "runs": runs })
        );
    }
}
