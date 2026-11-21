//! A session over a list or a tree (arch/p2p-h/spike-ahead.md): its members' rows authored
//! against one shared view, then folded at a deployment that moved on, one author after another.
//! Members are indexed before the session. The oracle is by identity and by intent: an item stands
//! once if it was put and never dropped, at the key (and under the parent) of the move that folded
//! last.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rustc_hash::FxHashSet;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Bound, Content, Fold};
use sequence::chunk::items::{Index, Item, ItemId, Items, Node, Placed};
use sequence::chunk::key::{Author, El, Inc, Key, Run, Who, levels};
use sequence::chunk::list;
use sequence::chunk::map::Maps;
use sequence::chunk::mint::mint;
use sequence::chunk::op::{Op, Row};
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Seg, Span, Text};
use serde_json::json;
use value::{Object, Value};

use super::super::lists::Store;
use super::super::world::{Out, Random, fault, key_bytes, ratio};

const DEPLOYMENT: Author = Author::deployment(Who::Index(0));
const ANCHORS: usize = 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Arrival {
    Commit,
    Authors,
}

struct Config {
    tree: bool,
    /// Drops and moves of another member's session item go unflagged.
    control: bool,
    members: usize,
    rounds: usize,
    away: usize,
    /// The odds a tree's put hangs under a session node, not an anchor.
    deep: f64,
    arrival: Arrival,
    bytes: usize,
    /// The most items one put places, at consecutive keys.
    burst: usize,
    seed: u32,
}

fn valued(identity: usize) -> Value {
    let mut object = Object::new();
    #[expect(clippy::cast_precision_loss, reason = "identities stay far below 2^53")]
    object.insert("n", Value::Float64(identity as f64));
    Value::Object(object)
}

struct Field {
    router: Router,
    store: Store,
    maps: Maps,
    index: Index,
    next: Inc,
    version: u32,
    bound: Bound,
    tree: bool,
    rekeys: usize,
    splits: usize,
    refused: usize,
    kept: usize,
    met: usize,
}

impl Field {
    fn new(seeds: usize, per: usize, bound: Bound, tree: bool) -> Out<Self> {
        let id = |at: usize| ItemId {
            author: DEPLOYMENT,
            counter: i64::try_from(at).unwrap_or(i64::MAX),
        };
        let mut chunks = Vec::new();
        let mut entries = Vec::new();
        let all: Vec<usize> = (0..seeds).collect();
        for (at, group) in all.chunks(per.max(1)).enumerate() {
            let inc = u32::try_from(at + 1).unwrap_or(u32::MAX);
            let run: Run = Rc::from([El::Inc(inc)].as_slice());
            for (off, seed) in group.iter().enumerate() {
                entries.push(Placed {
                    id: id(*seed),
                    run: Run::clone(&run),
                    off: i64::try_from(off).unwrap_or(i64::MAX),
                    node: tree.then(Node::default),
                });
            }
            let items: Vec<Item> = group
                .iter()
                .map(|seed| Item {
                    id: id(*seed),
                    value: valued(*seed),
                })
                .collect();
            let keys = Text::new(vec![Seg {
                run,
                off: 0,
                len: group.len(),
                text: String::new(),
            }]);
            chunks.push(Chunk::list(inc, keys, Items { list: items.into() }));
        }
        let mut next = u32::try_from(chunks.len()).unwrap_or(u32::MAX);
        let (index, ids) = list::index(entries, &bound, &mut next, 0, id(seeds)).map_err(fault)?;
        let router = Router::new(
            chunks
                .iter()
                .map(|chunk| Entry {
                    inc: chunk.inc,
                    version: 0,
                    chars: u32::try_from(chunk.text.chars()).unwrap_or(u32::MAX),
                })
                .collect(),
        );
        let mut store = Store::default();
        for chunk in chunks {
            store.chunks.insert(chunk.inc, chunk);
        }
        for each in ids {
            store.ids.insert(each.number, each);
        }
        Ok(Self {
            router,
            store,
            maps: Maps::default(),
            index,
            next,
            version: 1,
            bound,
            tree,
            rekeys: 0,
            splits: 0,
            refused: 0,
            kept: 0,
            met: 0,
        })
    }

    fn fold(&mut self, records: &[(u32, &[Op])]) -> Out<()> {
        let content = if self.tree {
            Content::Tree
        } else {
            Content::List
        };
        let mut fold = Fold::new(content, self.router.clone(), &self.maps, &mut self.store)
            .indexed(self.index.clone())
            .levels(64);
        for (own, ops) in records {
            if fold.record(ops, &[*own]).map_err(fault)?.is_some() {
                self.refused += 1;
            }
        }
        let folded = fold
            .finish(&self.bound, &mut self.next, self.version)
            .map_err(fault)?;
        self.rekeys += folded.maps.len();
        self.splits += folded.splits;
        self.kept += folded.kept;
        self.met += folded.met;
        for chunk in folded.chunks {
            self.store.chunks.insert(chunk.inc, chunk);
        }
        for map in folded.maps {
            self.store.chunks.remove(&map.inc);
            self.maps.insert(map);
        }
        for ids in folded.ids {
            self.store.ids.insert(ids.number, ids);
        }
        self.index = folded.index;
        self.router = folded.router;
        self.version += 1;
        Ok(())
    }

    fn chunks(&self) -> Vec<&Chunk> {
        self.router
            .entries()
            .iter()
            .filter_map(|entry| self.store.chunks.get(&entry.inc))
            .collect()
    }

    fn head(&self) -> Chunk {
        let mut segs = Vec::new();
        let mut items = Vec::new();
        for chunk in self.chunks() {
            segs.extend(chunk.text.segs.iter().cloned());
            if let Some(held) = &chunk.items {
                items.extend(held.list.iter().cloned());
            }
        }
        Chunk::list(0, Text::new(segs), Items { list: items.into() })
    }

    fn current(&self, span: &Span) -> Out<Span> {
        let mut pieces = self
            .maps
            .current(span, u32::MAX, &mut FxHashSet::default())
            .map_err(fault)?;
        match (pieces.pop(), pieces.is_empty()) {
            (Some(key), true) => Ok(key),
            _ => Err("a key that is not one key".to_owned()),
        }
    }
}

#[derive(Clone)]
struct Slot {
    key: Span,
    parent: Option<ItemId>,
    owner: Option<usize>,
    deep: bool,
}

struct Sent {
    ops: Vec<Op>,
    author: usize,
    /// Whether it drops or moves another member's session item.
    other: bool,
}

fn key_of(span: &Span) -> Key<'_> {
    Key::char(&span.run, span.off)
}

/// What the session's view does with one committed op.
#[derive(Default)]
struct View {
    slots: HashMap<ItemId, Slot>,
    made: Vec<ItemId>,
    children: HashMap<ItemId, Vec<ItemId>>,
    put_under: HashMap<ItemId, Option<ItemId>>,
    dropped: HashSet<ItemId>,
}

impl View {
    fn commit(&mut self, view: &mut Chunk, router: &Router, op: &Op, member: usize) -> Out<()> {
        match op {
            Op::Put { spans, items } | Op::Nest { spans, items, .. } => {
                let parent = match op {
                    Op::Nest { parent, .. } => *parent,
                    _ => None,
                };
                let Some(span) = spans.first() else {
                    return Ok(());
                };
                for item in items {
                    self.put_under.insert(item.id, parent);
                }
                let deep = parent.is_some_and(|parent| parent.author != DEPLOYMENT);
                if deep && !parent.is_some_and(|parent| self.slots.contains_key(&parent)) {
                    return Ok(());
                }
                let keys = Seg {
                    run: Run::clone(&span.run),
                    off: span.off,
                    len: items.len(),
                    text: String::new(),
                };
                view.put(router, keys, items.clone(), None).map_err(fault)?;
                for (at, item) in items.iter().enumerate() {
                    self.slots.insert(
                        item.id,
                        Slot {
                            key: Span {
                                run: Run::clone(&span.run),
                                off: span.off + i64::try_from(at).unwrap_or(0),
                                len: 1,
                            },
                            parent,
                            owner: Some(member),
                            deep,
                        },
                    );
                    self.made.push(item.id);
                    if let Some(parent) = parent.filter(|_| deep) {
                        self.children.entry(parent).or_default().push(item.id);
                    }
                }
            }
            Op::Drop { id } => {
                self.dropped.insert(*id);
                let mut gone = vec![*id];
                gone.extend(self.children.remove(id).unwrap_or_default());
                for id in gone {
                    if let Some(slot) = self.slots.remove(&id) {
                        view.take(router, &slot.key, None).map_err(fault)?;
                    }
                }
            }
            Op::Move { id, span } | Op::Hang { id, span, .. } => {
                let parent = match op {
                    Op::Hang { parent, .. } => *parent,
                    _ => None,
                };
                let Some(slot) = self.slots.get_mut(id) else {
                    return Ok(());
                };
                let Some(item) = view.take(router, &slot.key, None).map_err(fault)? else {
                    return Ok(());
                };
                let keys = Seg {
                    run: Run::clone(&span.run),
                    off: span.off,
                    len: 1,
                    text: String::new(),
                };
                view.put(router, keys, vec![item], None).map_err(fault)?;
                slot.key = span.clone();
                slot.parent = parent;
            }
            _ => {}
        }
        Ok(())
    }
}

#[expect(clippy::too_many_lines, reason = "one run and its counts")]
fn session(config: &Config) -> Out<serde_json::Value> {
    let bound = Bound {
        bytes: config.bytes,
        chars: usize::MAX,
        runs: Bound::RUNS,
    };
    let seeds = 200;
    let mut field = Field::new(seeds, 32, bound, config.tree)?;
    let mut random = Random::new(config.seed.wrapping_mul(7919).wrapping_add(13));
    let seed_id = |at: usize| ItemId {
        author: DEPLOYMENT,
        counter: i64::try_from(at).unwrap_or(i64::MAX),
    };
    let who = |member: usize| u32::try_from(member + 1).unwrap_or(u32::MAX);

    // The fork.
    let mut view = field.head();
    let router = field.router.clone();
    let mut state = View::default();
    for (key, item) in list::keyed(&[&view]) {
        state.slots.insert(
            item.id,
            Slot {
                key,
                parent: None,
                owner: None,
                deep: false,
            },
        );
    }
    let free: Vec<ItemId> = (ANCHORS..seeds).map(seed_id).collect();
    let mut counters: Vec<(i64, i64)> = vec![(1, 1); config.members];
    let mut queues: Vec<Vec<usize>> = vec![Vec::new(); config.members];
    let mut sent: Vec<Sent> = Vec::new();
    let mut identity = seeds;
    let (mut under_other, mut sets_other) = (0usize, 0usize);

    for _ in 0..config.rounds {
        let mut round: Vec<usize> = Vec::new();
        let n = view.text.chars();
        for member in 0..config.members {
            let author = Author::device(Who::Index(who(member)));
            let roll = random.next();
            let made = &state.made;
            let slots = &state.slots;
            let pick = |random: &mut Random| -> Option<ItemId> {
                let from = if random.next() < 0.7 && !made.is_empty() {
                    made
                } else {
                    &free
                };
                from.get(random.below(from.len())).copied()
            };
            let (keys, items) = counters.get_mut(member).ok_or("member")?;
            let mut place = |random: &mut Random, len: usize| -> Out<Span> {
                let p = random.below(n + 1);
                let left = p.checked_sub(1).and_then(|at| view.text.at(at));
                let right = view.text.at(p);
                let minted = mint(
                    left.as_ref().map(key_of).as_ref(),
                    right.as_ref().map(key_of).as_ref(),
                    len,
                    author,
                    keys,
                    &router,
                )
                .map_err(fault)?;
                Ok(Span {
                    run: minted.run,
                    off: minted.off,
                    len,
                })
            };
            let anchor = |random: &mut Random| -> Option<ItemId> {
                (random.next() < 0.8).then(|| seed_id(random.below(ANCHORS)))
            };
            let (op, target) = if roll < 0.15 {
                let Some(id) = pick(&mut random).filter(|id| slots.contains_key(id)) else {
                    continue;
                };
                (Op::Drop { id }, Some(id))
            } else if roll < 0.40 {
                let Some(id) = pick(&mut random).filter(|id| slots.contains_key(id)) else {
                    continue;
                };
                if slots.get(&id).is_some_and(|slot| slot.deep) {
                    continue;
                }
                let span = place(&mut random, 1)?;
                if config.tree {
                    let parent = anchor(&mut random);
                    (Op::Hang { id, parent, span }, Some(id))
                } else {
                    (Op::Move { id, span }, Some(id))
                }
            } else if roll < 0.50 {
                let Some(id) = pick(&mut random).filter(|id| slots.contains_key(id)) else {
                    continue;
                };
                identity += 1;
                if slots
                    .get(&id)
                    .is_some_and(|slot| slot.owner.is_some_and(|owner| owner != member))
                {
                    sets_other += 1;
                }
                #[expect(clippy::cast_precision_loss, reason = "identities stay far below 2^53")]
                let value = Some(Value::Float64(identity as f64));
                (
                    Op::Set {
                        id,
                        key: "v".to_owned(),
                        value,
                    },
                    None,
                )
            } else {
                let len = if config.burst > 1 {
                    1 + random.below(config.burst)
                } else {
                    1
                };
                let mut group = Vec::new();
                for _ in 0..len {
                    identity += 1;
                    group.push(Item {
                        id: ItemId {
                            author,
                            counter: *items,
                        },
                        value: valued(identity),
                    });
                    *items += 1;
                }
                let span = place(&mut random, len)?;
                if config.tree {
                    let under = (random.next() < config.deep && !made.is_empty())
                        .then(|| made.get(random.below(made.len())).copied())
                        .flatten()
                        .filter(|id| slots.get(id).is_some_and(|slot| !slot.deep));
                    let parent = under.or_else(|| anchor(&mut random));
                    if under.is_some_and(|under| {
                        slots
                            .get(&under)
                            .is_some_and(|slot| slot.owner != Some(member))
                    }) {
                        under_other += 1;
                    }
                    (
                        Op::Nest {
                            parent,
                            spans: vec![span],
                            items: group,
                        },
                        None,
                    )
                } else {
                    (
                        Op::Put {
                            spans: vec![span],
                            items: group,
                        },
                        None,
                    )
                }
            };
            let other = target.is_some_and(|id| {
                slots
                    .get(&id)
                    .is_some_and(|slot| slot.owner.is_some_and(|owner| owner != member))
            });
            let op = if other && !config.control {
                Op::Ahead(Box::new(op))
            } else {
                op
            };
            round.push(sent.len());
            sent.push(Sent {
                ops: vec![op],
                author: member,
                other,
            });
        }
        for at in (1..round.len()).rev() {
            round.swap(at, random.below(at + 1));
        }
        for slot in round {
            let Some(entry) = sent.get(slot) else {
                continue;
            };
            if let Some(queue) = queues.get_mut(entry.author) {
                queue.push(slot);
            }
            for op in &entry.ops {
                let op = match op {
                    Op::Ahead(inner) => &**inner,
                    other => other,
                };
                state.commit(&mut view, &router, op, entry.author)?;
            }
        }
    }
    let session_items = view.text.chars();
    let session_deepest = view
        .text
        .segs
        .iter()
        .map(|seg| levels(&seg.run))
        .max()
        .unwrap_or(0);
    let session_keys = key_bytes(&view.text.segs)?;

    // Meanwhile a writer that never joined puts items online, so the fork's incarnations re-key.
    let online = who(config.members);
    let mut online_counters = (1i64, 1i64);
    let mut online_made: Vec<ItemId> = Vec::new();
    for _ in 0..config.away / 8 {
        let head = field.head();
        let n = head.text.chars();
        let mut ops = Vec::new();
        for _ in 0..8 {
            let p = random.below(n + 1);
            let left = p.checked_sub(1).and_then(|at| head.text.at(at));
            let right = head.text.at(p);
            let author = Author::device(Who::Index(online));
            let minted = mint(
                left.as_ref().map(key_of).as_ref(),
                right.as_ref().map(key_of).as_ref(),
                1,
                author,
                &mut online_counters.0,
                &field.router,
            )
            .map_err(fault)?;
            let id = ItemId {
                author,
                counter: online_counters.1,
            };
            online_counters.1 += 1;
            identity += 1;
            online_made.push(id);
            let spans = vec![Span {
                run: minted.run,
                off: minted.off,
                len: 1,
            }];
            let items = vec![Item {
                id,
                value: valued(identity),
            }];
            ops.push(if config.tree {
                Op::Nest {
                    parent: None,
                    spans,
                    items,
                }
            } else {
                Op::Put { spans, items }
            });
        }
        let records: Vec<(u32, &[Op])> = ops
            .iter()
            .map(|op| (online, std::slice::from_ref(op)))
            .collect();
        field.fold(&records)?;
    }
    let rekeys_away = field.rekeys;

    // The return.
    let mut order: Vec<usize> = Vec::new();
    match config.arrival {
        Arrival::Commit => {
            for queue in &queues {
                order.extend(queue.iter().copied());
            }
            order.sort_unstable();
        }
        Arrival::Authors => {
            let mut ids: Vec<usize> = (0..config.members).collect();
            for at in (1..ids.len()).rev() {
                ids.swap(at, random.below(at + 1));
            }
            for member in ids {
                if let Some(queue) = queues.get(member) {
                    order.extend(queue.iter().copied());
                }
            }
        }
    }
    let mut row_bytes = 0usize;
    let mut last_move: HashMap<ItemId, (Span, Option<ItemId>)> = HashMap::new();
    let mut last_set: HashMap<ItemId, Value> = HashMap::new();
    for batch in order.chunks(64) {
        let mut records: Vec<(u32, &[Op])> = Vec::new();
        for slot in batch {
            let Some(entry) = sent.get(*slot) else {
                continue;
            };
            row_bytes += Row {
                ops: entry.ops.clone(),
            }
            .encode(Row::OWN)
            .map_err(fault)?
            .len();
            for op in &entry.ops {
                let op = match op {
                    Op::Ahead(inner) => &**inner,
                    other => other,
                };
                match op {
                    Op::Move { id, span } => {
                        last_move.insert(*id, (span.clone(), None));
                    }
                    Op::Hang { id, parent, span } => {
                        last_move.insert(*id, (span.clone(), *parent));
                    }
                    Op::Set {
                        id,
                        value: Some(value),
                        ..
                    } => {
                        last_set.insert(*id, value.clone());
                    }
                    _ => {}
                }
            }
            records.push((who(entry.author), entry.ops.as_slice()));
        }
        field.fold(&records)?;
    }

    // The oracle, by identity: what every record meant, whatever order the authors came in.
    let mut held: HashMap<ItemId, usize> = HashMap::new();
    let mut values: HashMap<ItemId, Value> = HashMap::new();
    for chunk in field.chunks() {
        if let Some(items) = &chunk.items {
            for item in &items.list {
                *held.entry(item.id).or_insert(0) += 1;
                values.insert(item.id, item.value.clone());
            }
        }
    }
    let mut entries: HashMap<ItemId, Placed> = HashMap::new();
    for shelf in field.index.shelves() {
        if let Some(ids) = field.store.ids.get(&shelf.number) {
            for entry in &ids.entries {
                entries.insert(entry.id, entry.clone());
            }
        }
    }
    let stands = |id: &ItemId| -> bool {
        let mut at = Some(*id);
        let mut first = true;
        while let Some(node) = at {
            let Some(entry) = entries.get(&node) else {
                return false;
            };
            if first && !held.contains_key(&node) {
                return false;
            }
            first = false;
            at = entry.node.as_ref().and_then(|node| node.parent);
        }
        true
    };
    let mut all: Vec<ItemId> = (0..seeds).map(seed_id).collect();
    all.extend(online_made.iter().copied());
    all.extend(state.put_under.keys().copied());
    let dup = held.values().filter(|n| **n > 1).count();
    let (mut lost, mut lost_deep, mut extra, mut misplaced, mut sets_lost) = (0, 0, 0, 0, 0);
    let mut live = 0usize;
    for id in &all {
        let parent = state.put_under.get(id).copied().flatten();
        let deep = parent.is_some_and(|parent| parent.author != DEPLOYMENT);
        let expected = !state.dropped.contains(id)
            && (!deep || !parent.is_some_and(|parent| state.dropped.contains(&parent)));
        let standing = stands(id);
        if expected {
            live += 1;
        }
        if expected && !standing {
            if deep {
                lost_deep += 1;
            } else {
                lost += 1;
            }
            continue;
        }
        if !expected && standing {
            extra += 1;
            continue;
        }
        if !expected {
            continue;
        }
        if let Some((span, parent)) = last_move.get(id) {
            let want = field.current(span)?;
            let entry = entries.get(id).ok_or("entry")?;
            let got = field.current(&Span {
                run: Run::clone(&entry.run),
                off: entry.off,
                len: 1,
            })?;
            let hung = entry.node.as_ref().and_then(|node| node.parent);
            if got != want || (config.tree && hung != *parent) {
                misplaced += 1;
            }
        }
        if let Some(value) = last_set.get(id) {
            let got = match values.get(id) {
                Some(Value::Object(object)) => object.get("v").cloned(),
                _ => None,
            };
            if got.as_ref().map(Value::encode) != Some(value.encode()) {
                sets_lost += 1;
            }
        }
    }
    let deepest = field
        .chunks()
        .iter()
        .flat_map(|chunk| chunk.text.segs.iter())
        .map(|seg| levels(&seg.run))
        .max()
        .unwrap_or(0);
    let keys: usize = field
        .chunks()
        .iter()
        .map(|chunk| key_bytes(&chunk.text.segs))
        .sum::<Out<usize>>()?;
    let items: usize = held.values().sum();
    let records = order.len().max(1);
    let failed = extra > 0 || misplaced > 0 || dup > 0 || lost > 0;
    Ok(json!({
        "run": format!(
            "{} {} members x {} rounds, {} online puts, deep {}, burst {}, bound {} B, {:?}, seed {}",
            if config.tree { "tree" } else { "list" },
            config.members, config.rounds, config.away, config.deep, config.burst, config.bytes,
            config.arrival, config.seed
        ),
        "failed": failed,
        "records": order.len(),
        "records that dropped or moved another member's session item": sent.iter().filter(|entry| entry.other).count(),
        "tree: puts under another member's session node": under_other,
        "sets of another member's session item": sets_other,
        "session: items": session_items,
        "session: deepest": session_deepest,
        "session: keyBytes/item": ratio(session_keys, session_items.max(1)),
        "deployment: rekeys while away": rekeys_away,
        "deployment: rekeys at the return": field.rekeys - rekeys_away,
        "deployment: index splits": field.splits,
        "deployment: records refused by Depth": field.refused,
        "deployment: deepest": deepest,
        "deployment: keyBytes/item": ratio(keys, items.max(1)),
        "return: row bytes/record": ratio(row_bytes, records),
        "ahead: items kept": field.kept,
        "ahead: items met by their put": field.met,
        "oracle: expected live": live,
        "oracle: lost": lost,
        "oracle: lost, a node put under another member's node that came later": lost_deep,
        "oracle: extra (a drop that named nothing)": extra,
        "oracle: misplaced (a move that named nothing)": misplaced,
        "oracle: dup": dup,
        "oracle: sets lost": sets_lost,
    }))
}

/// Lists then trees, each shape under each arrival; one line a run, then the failed runs a tally.
pub(super) fn run(seeds: u32, control: bool) {
    let mut tally: HashMap<String, (usize, usize)> = HashMap::new();
    for tree in [false, true] {
        let mut shapes = vec![
            (10, 200, 0.0, 1024, 1),
            (100, 200, 0.0, 1024, 1),
            (10, 2000, 0.0, 1024, 1),
            (10, 200, 0.0, 256, 1),
            (10, 200, 0.0, 256, 3),
            (10, 2000, 0.0, 1024, 3),
        ];
        if tree {
            shapes.push((10, 200, 0.3, 1024, 1));
        }
        for (members, rounds, deep, bytes, burst) in shapes {
            for arrival in [Arrival::Commit, Arrival::Authors] {
                for seed in 1..=seeds {
                    let config = Config {
                        tree,
                        control,
                        members,
                        rounds,
                        away: 400,
                        deep,
                        arrival,
                        bytes,
                        burst,
                        seed,
                    };
                    let failed = match session(&config) {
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
                                        "{} {members} x {rounds}, deep {deep}, bound {bytes} B, {arrival:?}, seed {seed}",
                                        if tree { "tree" } else { "list" }
                                    ),
                                    "error": error,
                                })
                            );
                            true
                        }
                    };
                    let name = format!("{}, {arrival:?}", if tree { "tree" } else { "list" });
                    let entry = tally.entry(name).or_default();
                    entry.0 += usize::from(failed);
                    entry.1 += 1;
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
