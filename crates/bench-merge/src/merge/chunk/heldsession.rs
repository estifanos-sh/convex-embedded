//! `chunk held session` (docs/spec/sync/peers.yaml, Placed, Released): a session's members each
//! hold one field of a kind, a member's place naming its writer. A member writes a record over its
//! own view, keyed as it is written, and every other member places the record's rows as its frame
//! carries them. Frames reach each member causally (an author's in order, each after every frame
//! its author had placed) but in a random order among authors, a tenth held back a while, so many
//! are placed below a record already folded. Then the deployment lands twice: first member 0's
//! records, which member 0 forgets as its own and every other member releases as placed, then the
//! rest but member 1's, which it refuses and every other member releases unfolded. Every member
//! must hold one view at each step: each item a kept write added shows once, none a kept write
//! removed shows (nor a tree node under one), and a count is the sum of the kept increments.
//!
//! Counted beside it: the bytes of a record's rows as a frame carries them, the bytes a
//! placement allocates, and the records a release or a landing folds again, an own record's
//! beside a placed one's, at N and 10N records. A release folds again only the pending records
//! that read what it replaced, and a landing only those that read what it changed, so each count
//! per record at 10N is within [`GROWTH`] of its count at N (docs/spec/principles.yaml, Cost).
//! The `moves` mix also moves and changes items, and is held to correctness alone, not to the
//! counts (docs/spec/sync/peers.yaml, Once): a landed put folded
//! again over a head where a landed move has taken its item places nothing. The oracle replays the
//! kept records in commit order: a tree node stands where its last move that closes no cycle left
//! it, and a node under a retracted one, however it came there, is retracted with it.
//!
//! A list's and a tree's rows also hold each member's view, after every landing at N and every
//! fourth at 10N (after the jump, the own release and the placed release), to a fold of every
//! pending record again over the head, and its trees' index entries (parents, heights) to that
//! fold's (docs/spec/fields/log.yaml, Itemized). Each is run as the plain mix and as [`Mix`]es
//! that move items (a tree's with cycle attempts), leave a writer's records known to no member
//! (`blind`), and send two records a round (`capped`).
//!
//! `chunk held release` drives the held state (`remote::held::Held`) of a member holding another
//! member's placed record of a count, a set and a map through its author's status: logged and
//! unfolded, then folded with the chunks that carry it, or refused with chunks that never will,
//! and its author's writer rotated before the push.

#![expect(
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    reason = "a gate: its counts stay far below 2^52, and one row reads as one function"
)]

use std::collections::{BTreeMap, BTreeSet};

use remote::held::{Admission, Chunks, Fields, Held, Named, Page, Status, Transition};
use sequence::Kind;
use sequence::chunk::fold::Edited;
use sequence::chunk::rank::Rank;
use serde_json::{Value as Json, json};
use storage::held::{Containers, Dot, Field, Mutation, Phase, reindexed};
use storage::{FieldAt, PlacedHeld};
use value::{Object, Value};

use super::heldkinds::{Hosted, answered};
use super::world::{Out, Random, writer};
use crate::HEAP;

/// The one principal every session of the harness signs in as.
pub(super) const PRINCIPAL: [u8; sequence::chunk::rank::PRINCIPAL] =
    [7; sequence::chunk::rank::PRINCIPAL];

/// What a count per release may grow by from N to 10N records: a linear total is flat per
/// release, a quadratic one grows tenfold.
const GROWTH: f64 = 1.5;

const KINDS: [&str; 5] = ["set", "count", "map", "list", "tree"];

#[expect(
    clippy::needless_pass_by_value,
    reason = "a harness: every store error becomes its report"
)]
pub(super) fn held(error: storage::StorageError) -> String {
    error.to_string()
}

/// What a row's writers and frames do beyond the plain mix. `moves`: a list's items are objects
/// that move and change, a tree's nodes move under one another (concurrent moves attempt
/// cycles). `blind`: no member places member 0's frames, so its records reach the others only as
/// the chunks that fold them, a landing by a writer the device holds no record of. `undo`: a
/// writer's next write after an add takes the added item back, half the time. `cap`: the
/// most records a member sends a round.
#[derive(Clone, Copy)]
struct Mix {
    moves: bool,
    blind: bool,
    undo: bool,
    cap: usize,
}

impl Mix {
    const PLAIN: Self = Self {
        moves: false,
        blind: false,
        undo: false,
        cap: usize::MAX,
    };

    const fn name(self) -> &'static str {
        match (self.moves, self.blind, self.undo, self.cap) {
            (_, _, true, _) => "undo",
            (false, ..) => "plain",
            (true, true, ..) => "blind",
            (true, false, _, usize::MAX) => "moves",
            (true, false, ..) => "capped",
        }
    }

    fn kind(self, name: &str) -> Kind {
        match name {
            "list" if self.moves => Kind::List(Box::new(Kind::Map(Vec::new()))),
            _ => kind_of(name),
        }
    }
}

pub(super) fn kind_of(name: &str) -> Kind {
    match name {
        "list" => Kind::List(Box::new(Kind::Value)),
        "tree" => Kind::Tree(Box::new(Kind::Map(Vec::new()))),
        "map" => Kind::Map(Vec::new()),
        "set" => Kind::Set,
        _ => Kind::Count,
    }
}

/// One record on its way: the stamp it went with, the field's counter, its rows as the frame
/// carries them, and its author's vector at send.
pub(super) struct Sent {
    pub(super) stamp: u64,
    pub(super) counter: i64,
    pub(super) rows: Vec<u8>,
    pub(super) seen: Vec<usize>,
}

pub(super) struct Member {
    pub(super) field: Field,
    pub(super) stamp: u64,
    pub(super) placed: Vec<usize>,
    pub(super) inbox: Vec<(usize, usize)>,
    /// The authors whose status this member has answered, before which their records are held
    /// out (docs/spec/sync/peers.yaml, Released).
    pub(super) answered: Vec<bool>,
}

impl Member {
    pub(super) fn containers(&mut self) -> Out<&mut Containers> {
        self.field
            .containers_mut()
            .ok_or_else(|| "a kind".to_owned())
    }
}

/// What each record did to the oracle: the item it added, the node it went under, the items it
/// removed (a tree node alone, never what hung under it as its author saw it), a count's increment.
#[derive(Default)]
struct Effect {
    added: Option<u32>,
    under: Option<u32>,
    removed: Vec<u32>,
    moved: Option<(u32, Option<u32>)>,
    stamp: u64,
    delta: i64,
}

/// Removes the item `taken` from `values` at any depth, naming it alone in `gone`: what hangs
/// under it when the record commits goes with it there (docs/spec/fields/conflicts.yaml,
/// Retracted).
pub(super) fn without(values: &mut Vec<Value>, taken: u32, gone: &mut Vec<u32>) -> bool {
    let at = values.iter().position(|value| match value {
        Value::Object(fields) => {
            matches!(fields.get("v"), Some(Value::Int64(v)) if u32::try_from(*v) == Ok(taken))
        }
        Value::Int64(v) => u32::try_from(*v) == Ok(taken),
        Value::String(member) => member.get(1..).and_then(|n| n.parse::<u32>().ok()) == Some(taken),
        _ => false,
    });
    if let Some(at) = at {
        let removed = values.remove(at);
        gone.extend(item_of(&removed));
        return true;
    }
    values.iter_mut().any(|value| match value {
        Value::Object(fields) => match fields.get_mut("children") {
            Some(Value::Array(children)) => without(children, taken, gone),
            _ => false,
        },
        _ => false,
    })
}

fn item_of(value: &Value) -> Option<u32> {
    match value {
        Value::Object(fields) => match fields.get("v") {
            Some(Value::Int64(v)) => u32::try_from(*v).ok(),
            _ => None,
        },
        Value::Int64(v) => u32::try_from(*v).ok(),
        Value::String(member) => member.get(1..).and_then(|n| n.parse::<u32>().ok()),
        _ => None,
    }
}

/// A tree's nodes as a view shows them, in pre-order.
fn tree_items(nodes: &[Value], out: &mut Vec<u32>) {
    for node in nodes {
        if let Value::Object(fields) = node
            && let Some(Value::Int64(v)) = fields.get("v")
        {
            out.push(u32::try_from(*v).unwrap_or(0));
        }
    }
}

/// A view as the gates edit it: a tree's nodes each holding its children.
pub(super) fn shaped(name: &str, view: &Value) -> Value {
    if name == "tree" {
        crate::nested::nested(view)
    } else {
        view.clone()
    }
}

/// An edited view as the engines take it: a tree's nodes each naming its parent.
pub(super) fn written_as(name: &str, written: Value) -> Value {
    if name == "tree" {
        crate::nested::flat(&written)
    } else {
        written
    }
}

/// The items a view shows, by the unique number each add wrote.
fn items(name: &str, view: &Value) -> Vec<u32> {
    let mut out = Vec::new();
    match (name, view) {
        ("list", Value::Array(values)) => {
            out.extend(values.iter().filter_map(|value| match value {
                Value::Int64(v) => u32::try_from(*v).ok(),
                Value::Object(fields) => match fields.get("v") {
                    Some(Value::Int64(v)) => u32::try_from(*v).ok(),
                    _ => None,
                },
                _ => None,
            }));
        }
        ("set", Value::Array(values)) => {
            out.extend(values.iter().filter_map(|value| match value {
                Value::String(member) => member.get(1..).and_then(|n| n.parse::<u32>().ok()),
                _ => None,
            }));
        }
        ("tree", Value::Array(nodes)) => tree_items(nodes, &mut out),
        _ => {}
    }
    out
}

/// One write over the member's own view: an item added at a random place or one removed, a
/// count moved, a map key's count moved.
fn author(
    name: &str,
    field: &mut Field,
    random: &mut Random,
    unique: u32,
    mix: Mix,
    taking: Option<u32>,
) -> Out<(Option<i64>, Effect)> {
    let mut effect = Effect::default();
    let view = shaped(name, &field.read().map_err(held)?);
    let undoing = mix.undo && taking.is_some() && random.below(2) == 0;
    let written = match (name, view) {
        ("list" | "tree" | "set", Value::Array(mut values)) if undoing => {
            if let Some(taken) = taking {
                without(&mut values, taken, &mut effect.removed);
            }
            Value::Array(values)
        }
        ("count", Value::Float64(sum)) => {
            let delta = i64::try_from(random.below(5) + 1).unwrap_or(1);
            effect.delta = delta;
            Value::Float64(sum + delta as f64)
        }
        ("count", _) => {
            effect.delta = 1;
            Value::Float64(1.0)
        }
        ("map", view) => {
            let mut object = match view {
                Value::Object(object) => object,
                _ => Object::new(),
            };
            let key = format!("k{}", random.below(8));
            let count = match object.get(&key) {
                Some(Value::Int64(n)) => *n,
                _ => 0,
            };
            object.insert(key.as_str(), Value::Int64(count + 1));
            Value::Object(object)
        }
        ("tree", Value::Array(mut roots))
            if mix.moves && roots.len() > 1 && random.below(3) == 0 =>
        {
            let at = random.below(roots.len());
            let lifted = match roots.get_mut(at) {
                Some(Value::Object(fields)) if random.below(3) == 0 => {
                    match fields.get_mut("children") {
                        Some(Value::Array(children)) if !children.is_empty() => {
                            Some(children.remove(random.below(children.len())))
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            let leaf = |node: Option<&Value>| {
                matches!(node, Some(Value::Object(fields))
                    if matches!(fields.get("children"), Some(Value::Array(children)) if children.is_empty()))
            };
            let number = |node: &Value| match node {
                Value::Object(fields) => match fields.get("v") {
                    Some(Value::Int64(v)) => u32::try_from(*v).ok(),
                    _ => None,
                },
                _ => None,
            };
            if let Some(node) = lifted {
                effect.moved = number(&node).map(|item| (item, None));
                roots.insert(random.below(roots.len() + 1), node);
            } else if leaf(roots.get(at)) {
                let to = random.below(roots.len() - 1);
                let to = if to >= at { to + 1 } else { to };
                if leaf(roots.get(to)) {
                    let node = roots.remove(at);
                    let to = if to > at { to - 1 } else { to };
                    effect.moved = number(&node).map(|item| (item, roots.get(to).and_then(number)));
                    if let Some(Value::Object(fields)) = roots.get_mut(to)
                        && let Some(Value::Array(children)) = fields.get_mut("children")
                    {
                        children.push(node);
                    }
                }
            }
            Value::Array(roots)
        }
        ("list", Value::Array(mut values))
            if mix.moves && values.len() > 1 && random.below(3) == 0 =>
        {
            let at = random.below(values.len());
            if random.below(2) == 0 {
                let item = values.remove(at);
                values.insert(random.below(values.len() + 1), item);
            } else if let Some(Value::Object(fields)) = values.get_mut(at) {
                fields.insert("w", Value::Int64(i64::from(unique)));
            }
            Value::Array(values)
        }
        ("tree", Value::Array(mut roots)) => {
            if !roots.is_empty() && random.below(5) == 0 {
                let at = random.below(roots.len());
                let mut taken = Vec::new();
                if let Some(Value::Object(fields)) = roots.get_mut(at)
                    && let Some(Value::Array(children)) = fields.get_mut("children")
                    && !children.is_empty()
                {
                    let child = random.below(children.len());
                    taken.push(children.remove(child));
                } else {
                    taken.push(roots.remove(at));
                }
                effect.removed.extend(taken.iter().filter_map(item_of));
            } else {
                let mut node = Object::with_capacity(2);
                node.insert("children", Value::Array(Vec::new()));
                node.insert("v", Value::Int64(i64::from(unique)));
                effect.added = Some(unique);
                let place = random.below(roots.len() + 1);
                let nested = random.below(2) == 0;
                match roots.get_mut(place) {
                    Some(Value::Object(fields)) if nested => {
                        if let Some(Value::Int64(v)) = fields.get("v") {
                            effect.under = u32::try_from(*v).ok();
                        }
                        if let Some(Value::Array(children)) = fields.get_mut("children") {
                            let at = random.below(children.len() + 1);
                            children.insert(at, Value::Object(node));
                        }
                    }
                    _ => roots.insert(place, Value::Object(node)),
                }
            }
            Value::Array(roots)
        }
        (_, Value::Array(mut values)) => {
            if !values.is_empty() && random.below(5) == 0 {
                let at = random.below(values.len());
                let gone = values.remove(at);
                effect.removed = items(name, &Value::Array(vec![gone]));
            } else {
                effect.added = Some(unique);
                let value = if name == "set" {
                    Value::String(format!("m{unique}"))
                } else if mix.moves {
                    let mut item = Object::with_capacity(1);
                    item.insert("v", Value::Int64(i64::from(unique)));
                    Value::Object(item)
                } else {
                    Value::Int64(i64::from(unique))
                };
                let at = random.below(values.len() + 1);
                values.insert(at, value);
            }
            Value::Array(values)
        }
        (_, _) => {
            effect.added = Some(unique);
            if name == "set" {
                Value::Array(vec![Value::String(format!("m{unique}"))])
            } else if mix.moves {
                let mut item = Object::with_capacity(1);
                item.insert("v", Value::Int64(i64::from(unique)));
                Value::Array(vec![Value::Object(item)])
            } else {
                Value::Array(vec![Value::Int64(i64::from(unique))])
            }
        }
    };
    let version = field.sequence();
    let counter = field
        .write(&written_as(name, written), version, 0, Mutation::default())
        .map_err(held)?;
    Ok((counter, effect))
}

/// Each view's items written twice, shown though no kept write left them, and missing though a
/// kept write added them; and the views whose count is not the kept sum. A tree's node stands
/// where the kept writes, in commit order, left it: `landing` is that order where the deployment
/// has landed them, else their stamps' (docs/spec/fields/merge.yaml, Last); a move closing a
/// cycle is reverted (docs/spec/fields/conflicts.yaml, Cycle), and a node under a retracted one
/// is retracted with it, whether it was added there or moved there
/// (docs/spec/fields/conflicts.yaml, Retracted).
fn audit(
    name: &str,
    shown: &[Value],
    effects: &BTreeMap<(usize, i64), Effect>,
    refused: &dyn Fn(usize, i64) -> bool,
    landing: Option<&BTreeMap<(usize, i64), usize>>,
) -> [usize; 4] {
    let mut kept: Vec<(&(usize, i64), &Effect)> = effects
        .iter()
        .filter(|((author, counter), _)| !refused(*author, *counter))
        .collect();
    kept.sort_by_key(|(key, effect)| {
        (
            landing.and_then(|landing| landing.get(*key)).copied(),
            effect.stamp,
            **key,
        )
    });
    let mut parents: BTreeMap<u32, Option<u32>> = BTreeMap::new();
    let mut children: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    let mut dead = BTreeSet::new();
    let hang = |parents: &mut BTreeMap<u32, Option<u32>>,
                children: &mut BTreeMap<u32, BTreeSet<u32>>,
                item: u32,
                parent: Option<u32>| {
        if let Some(Some(was)) = parents.insert(item, parent)
            && let Some(siblings) = children.get_mut(&was)
        {
            siblings.remove(&item);
        }
        if let Some(parent) = parent {
            children.entry(parent).or_default().insert(item);
        }
    };
    let mut sum = 0i64;
    let under = |parents: &BTreeMap<u32, Option<u32>>, dead: &BTreeSet<u32>, from: Option<u32>| {
        let mut at = from;
        while let Some(node) = at {
            if dead.contains(&node) {
                return true;
            }
            at = parents.get(&node).copied().flatten();
        }
        false
    };
    for (_, effect) in kept {
        if let Some(item) = effect.added {
            hang(&mut parents, &mut children, item, effect.under);
            if under(&parents, &dead, Some(item)) {
                dead.insert(item);
            }
        }
        if let Some((item, parent)) = effect.moved
            && parents.contains_key(&item)
            && !dead.contains(&item)
        {
            let stands = parent.is_none_or(|parent| {
                parents.contains_key(&parent) && !under(&parents, &dead, Some(parent))
            });
            let mut above = parent;
            let mut closes = false;
            while let Some(node) = above {
                if node == item {
                    closes = true;
                    break;
                }
                above = parents.get(&node).copied().flatten();
            }
            if stands && !closes {
                hang(&mut parents, &mut children, item, parent);
            }
        }
        // No live item ever stands under a dead one (an add under one is dead at once, a dead item
        // never moves, a move under one does not stand), so a removal kills exactly the removed
        // items' subtrees.
        let mut dying: Vec<u32> = effect.removed.clone();
        dead.extend(dying.iter().copied());
        while let Some(node) = dying.pop() {
            for child in children.get(&node).into_iter().flatten() {
                if dead.insert(*child) {
                    dying.push(*child);
                }
            }
        }
        sum += effect.delta;
    }
    let expected: BTreeSet<u32> = parents
        .keys()
        .filter(|item| !dead.contains(*item))
        .copied()
        .collect();
    let mut counts = [0; 4];
    for view in shown {
        let mut seen = BTreeMap::new();
        for item in items(name, view) {
            *seen.entry(item).or_insert(0usize) += 1;
        }
        counts[0] += seen.values().filter(|n| **n > 1).count();
        counts[1] += seen.keys().filter(|item| !expected.contains(*item)).count();
        counts[2] += expected
            .iter()
            .filter(|item| !seen.contains_key(*item))
            .count();
        if name == "count" && *view != Value::Float64(sum as f64) {
            counts[3] += 1;
        }
    }
    counts
}

/// `containers` flushed to a store, closed, and opened again from what it stored
/// (docs/spec/sync/peers.yaml, Placed): its view, its placed records and the bytes they took.
fn reopened(containers: &mut Containers, kind: Kind, name: &str) -> Out<(Containers, usize)> {
    let session = containers.session;
    let dir = std::env::temp_dir().join(format!("bench-held-session-{name}"));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let at = FieldAt::new("notes", "notes|row", name);
    let store = super::held::opened(&db)?;
    let flush = containers.flush().map_err(held)?;
    store.held().write(at, &flush).map_err(held)?;
    store.close().map_err(held)?;
    drop(store);
    let store = super::held::opened(&db)?;
    let stored = store
        .held()
        .read(at)
        .map_err(held)?
        .ok_or("no held field stored")?;
    let bytes = stored.records.iter().map(|(_, bytes)| bytes.len()).sum();
    let mut opened = Containers::open(kind, &stored).map_err(held)?;
    opened.name(session);
    store.close().map_err(held)?;
    std::fs::remove_dir_all(&dir).ok();
    Ok((opened, bytes))
}

/// `containers` stored and opened again, then `change`d and stored again into the same store
/// (a flush writes only what changed since the last) and opened once more.
fn reopened_twice(
    containers: &mut Containers,
    kind: &Kind,
    name: &str,
    change: &mut dyn FnMut(&mut Containers),
) -> Out<(Containers, Containers)> {
    let session = containers.session;
    let dir = std::env::temp_dir().join(format!("bench-held-session-{name}"));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let at = FieldAt::new("notes", "notes|row", name);
    let mut both = Vec::with_capacity(2);
    for round in 0..2 {
        if round == 1 {
            change(containers);
        }
        let store = super::held::opened(&db)?;
        let flush = containers.flush().map_err(held)?;
        store.held().write(at, &flush).map_err(held)?;
        store.close().map_err(held)?;
        drop(store);
        let store = super::held::opened(&db)?;
        let stored = store
            .held()
            .read(at)
            .map_err(held)?
            .ok_or("no held field stored")?;
        let mut opened = Containers::open(kind.clone(), &stored).map_err(held)?;
        opened.name(session);
        store.close().map_err(held)?;
        both.push(opened);
    }
    std::fs::remove_dir_all(&dir).ok();
    let after = both.pop().ok_or("a reopen")?;
    let before = both.pop().ok_or("a reopen")?;
    Ok((before, after))
}

/// Every member's view, and how many distinct views they hold.
fn views(peers: &mut [Member]) -> Out<(Vec<Value>, usize)> {
    let mut shown = Vec::with_capacity(peers.len());
    let mut distinct = BTreeSet::new();
    for member in peers {
        let view = member.field.read().map_err(held)?;
        distinct.insert(format!("{view:?}"));
        shown.push(view);
    }
    Ok((shown, distinct.len()))
}

/// Places every frame in each member's inbox that is ready: its author's next, after every
/// frame its author had placed; `drain` holds none back.
fn deliver(
    peers: &mut [Member],
    sent: &[Vec<Sent>],
    held_back: &mut BTreeMap<(usize, usize, usize), usize>,
    random: &mut Random,
    drain: bool,
    blind: bool,
    counts: &mut Counts,
) -> Out<()> {
    for (me, member) in peers.iter_mut().enumerate() {
        loop {
            let mut progressed = false;
            let mut order: Vec<usize> = (0..member.inbox.len()).collect();
            for k in (1..order.len()).rev() {
                order.swap(k, random.below(k + 1));
            }
            let mut taken = BTreeSet::new();
            for k in order {
                let Some(&(author, seq)) = member.inbox.get(k) else {
                    continue;
                };
                let Some(frame) = sent.get(author).and_then(|frames| frames.get(seq)) else {
                    continue;
                };
                let ready = member.placed.get(author) == Some(&seq)
                    && frame.seen.iter().enumerate().all(|(other, seen)| {
                        other == me || member.placed.get(other).is_some_and(|at| at >= seen)
                    });
                if !ready {
                    continue;
                }
                if !drain {
                    let hold = held_back.entry((me, author, seq)).or_insert_with(|| {
                        if random.below(10) == 0 {
                            random.below(6) + 1
                        } else {
                            0
                        }
                    });
                    if *hold > 0 {
                        *hold -= 1;
                        continue;
                    }
                }
                if blind && author == 0 {
                    member.stamp = member.stamp.max(frame.stamp);
                    if let Some(at) = member.placed.get_mut(author) {
                        *at += 1;
                    }
                    taken.insert(k);
                    progressed = true;
                    continue;
                }
                if member.stamp > frame.stamp {
                    counts.late += 1;
                }
                let author_place = u32::try_from(author).map_err(|_| "member")?;
                let (usage, placed) = HEAP.measure(|| {
                    member
                        .field
                        .place(
                            (author_place, writer(author)),
                            frame.counter,
                            frame.stamp,
                            u64::try_from(seq + 1).unwrap_or(0),
                            &frame.rows,
                            PRINCIPAL,
                        )
                        .map_err(held)
                });
                if !placed? {
                    counts.unplaced += 1;
                }
                if let Some(answered) = member.answered.get_mut(author)
                    && !*answered
                {
                    counts.held_out += 1;
                    if drain || random.below(3) == 0 {
                        member.field.decide(author_place, None).map_err(held)?;
                        *answered = true;
                    }
                }
                counts.allocated += usage.allocated;
                counts.blocks += usage.blocks;
                member.stamp = member.stamp.max(frame.stamp);
                if let Some(at) = member.placed.get_mut(author) {
                    *at += 1;
                }
                taken.insert(k);
                progressed = true;
            }
            let mut k = 0;
            member.inbox.retain(|_| {
                let keep = !taken.contains(&k);
                k += 1;
                keep
            });
            if !progressed {
                break;
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Default)]
struct Counts {
    allocated: u64,
    blocks: u64,
    late: usize,
    unplaced: usize,
    /// Placements whose author no status had answered yet, held out until one did.
    held_out: usize,
}

/// A record as its author's send let it go: its author's place, its counter, its frame's place
/// among its author's frames and its edits, each member named by its place, its index in the
/// deployment's dictionary (docs/spec/sync/peers.yaml, Indexed).
pub(super) struct Pushed {
    pub(super) author: u32,
    pub(super) counter: i64,
    pub(super) seq: usize,
    /// The stamp of the frame that carried it, 0 for a record no frame did.
    pub(super) stamp: u64,
    pub(super) edits: Vec<Edited>,
}

/// What one landing did on each member: the records the landing itself folded again (the jump,
/// and every record a newly indexed member's records name), then those an own release and a
/// placed release folded again, by the records each released.
#[derive(Default)]
pub(super) struct Released {
    window: Vec<Value>,
    landed: u64,
    own: u64,
    placed: u64,
    landing_refolds: u64,
    own_refolds: u64,
    placed_refolds: u64,
    checks: u64,
    diverged: u64,
    entries_apart: u64,
}

/// Holds `containers`' view to a fold of every pending record again over the head, and its
/// trees' index entries (parents and heights) to that fold's; `step` names the first that
/// differs in the report.
fn checked(containers: &mut Containers, step: &str, me: u32, released: &mut Released) -> Out<()> {
    let shown = containers.read().map_err(held)?;
    let (again, apart) = containers.refolded().map_err(held)?;
    released.checks += 1;
    if shown != again {
        if released.diverged == 0 {
            let report = format!("shown  {shown:?}\n  refold {again:?}");
            eprintln!("DIVERGED {step} member {me}\n  {report}");
        }
        released.diverged += 1;
    }
    let apart = apart as u64;
    if apart > 0 && released.entries_apart == 0 {
        eprintln!("ENTRIES APART {step} member {me}: {apart}");
    }
    released.entries_apart += apart;
    Ok(())
}

/// The deployment folds `batch` and every member lands it as one transition does: the chunks name
/// each landed author's index, the chunks land, its own records leave and its placed ones
/// are retracted; then `refused`'s records the deployment refused, which their author refuses
/// and every other member retracts unfolded. `late`: the view the landing leaves a member whose
/// placed records of the landed authors were indexed by the chunks alone, kept in `window`.
pub(super) fn land(
    peers: &mut [Member],
    hosted: &mut Hosted,
    batch: &[&Pushed],
    indexed: &BTreeSet<u32>,
    refused: &[&Pushed],
    late: bool,
    check: bool,
) -> Out<Released> {
    let records: Vec<(u32, i64, Vec<Edited>)> = batch
        .iter()
        .map(|pushed| (pushed.author, pushed.counter, pushed.edits.clone()))
        .collect();
    let ranks: Vec<Option<Rank>> = batch
        .iter()
        .map(|pushed| {
            let counter = u64::try_from(pushed.counter).ok()?;
            (pushed.stamp > 0).then(|| {
                Rank::new(
                    PRINCIPAL,
                    pushed.stamp,
                    writer(pushed.author as usize),
                    counter,
                )
            })
        })
        .collect();
    let heads = hosted.framed(&records, &ranks)?;
    let mut released = Released::default();
    for (me, member) in peers.iter_mut().enumerate() {
        let me = u32::try_from(me).map_err(|_| "member")?;
        let containers = member.containers()?;
        containers.freshen().map_err(held)?;
        let before = containers.folds.records;
        for place in indexed.iter().filter(|place| **place != me) {
            containers.index(*place, *place);
        }
        containers
            .jump(heads.clone(), indexed.contains(&me).then_some(me))
            .map_err(held)?;
        containers.freshen().map_err(held)?;
        released.landing_refolds += containers.folds.records - before;
        if check {
            checked(containers, "jump", me, &mut released)?;
        }
        let before = containers.folds.records;
        for pushed in batch.iter().filter(|pushed| pushed.author == me) {
            if containers.forget(Dot::own(pushed.counter)) {
                released.own += 1;
            }
        }
        containers.freshen().map_err(held)?;
        released.own_refolds += containers.folds.records - before;
        if check {
            checked(containers, "own release", me, &mut released)?;
        }
        let before = containers.folds.records;
        for pushed in batch.iter().filter(|pushed| pushed.author != me) {
            containers.forget(Dot::member(pushed.author, pushed.counter));
            released.placed += 1;
        }
        for pushed in refused {
            if pushed.author == me {
                member.field.refuse(pushed.counter).map_err(held)?;
            } else {
                member
                    .containers()?
                    .forget(Dot::member(pushed.author, pushed.counter));
                released.placed += 1;
            }
        }
        let containers = member.containers()?;
        containers.freshen().map_err(held)?;
        released.placed_refolds += containers.folds.records - before;
        if late {
            released.window.push(containers.read().map_err(held)?);
        }
        if check {
            checked(containers, "placed release", me, &mut released)?;
        }
    }
    released.landed = batch.len() as u64;
    Ok(released)
}

fn row(name: &str, members: usize, records: usize, start: u32, mix: Mix) -> Out<Json> {
    let mut random = Random::new(start);
    let checked_every = match (name, records) {
        ("list" | "tree", ..=1000) => 1,
        ("list" | "tree", _) => 4,
        _ => 0,
    };
    let kind = mix.kind(name);
    let mut peers = Vec::with_capacity(members);
    for me in 0..members {
        let mut field = Field::seed(&kind, None).map_err(held)?;
        field.name(Some(u32::try_from(me).map_err(|_| "member")?));
        peers.push(Member {
            field,
            stamp: 0,
            placed: vec![0; members],
            inbox: Vec::new(),
            answered: vec![false; members],
        });
    }
    let mut hosted = Hosted::new(peers.first_mut().ok_or("a member")?.containers()?);
    let mut sent: Vec<Vec<Sent>> = (0..members).map(|_| Vec::new()).collect();
    let mut effects: BTreeMap<(usize, i64), Effect> = BTreeMap::new();
    let mut held_back = BTreeMap::new();
    let (mut row_bytes, mut ops) = (0usize, 0usize);
    let mut counts = Counts::default();
    let mut added: Vec<Option<u32>> = vec![None; members];
    for index in 0..records {
        let me = random.below(members);
        let unique = u32::try_from(index + 1).map_err(|_| "records")?;
        let member = peers.get_mut(me).ok_or("a member")?;
        let stamp = member.stamp + 1;
        member.field.frame_as(PRINCIPAL, Some(writer(me)), stamp);
        let (counter, effect) = author(
            name,
            &mut member.field,
            &mut random,
            unique,
            mix,
            added.get(me).copied().flatten(),
        )?;
        if let Some(slot) = added.get_mut(me) {
            *slot = effect.added;
        }
        if let Some(counter) = counter {
            member.stamp = stamp;
            let place = u32::try_from(me).map_err(|_| "member")?;
            let rows = member
                .field
                .framed(counter, place)
                .map_err(held)?
                .ok_or("a written record is not keyed")?;
            row_bytes += rows.len();
            ops += member
                .containers()?
                .records
                .get(&counter)
                .map_or_default(|record| {
                    record
                        .edits
                        .iter()
                        .map(|edited| edited.ops.len())
                        .sum::<usize>()
                });
            let seen = member.placed.clone();
            let frames = sent.get_mut(me).ok_or("a member")?;
            let seq = frames.len();
            frames.push(Sent {
                stamp,
                counter,
                rows,
                seen,
            });
            if let Some(placed) = member.placed.get_mut(me) {
                *placed += 1;
            }
            effects.insert((me, counter), Effect { stamp, ..effect });
            for (other, peer) in peers.iter_mut().enumerate() {
                if other != me {
                    peer.inbox.push((me, seq));
                }
            }
        }
        deliver(
            &mut peers,
            &sent,
            &mut held_back,
            &mut random,
            false,
            mix.blind,
            &mut counts,
        )?;
    }
    deliver(
        &mut peers,
        &sent,
        &mut held_back,
        &mut random,
        true,
        mix.blind,
        &mut counts,
    )?;
    for (me, member) in peers.iter_mut().enumerate() {
        for (author, answered) in member.answered.iter_mut().enumerate() {
            if author != me && !*answered {
                *answered = true;
                let place = u32::try_from(author).map_err(|_| "member")?;
                member.field.decide(place, None).map_err(held)?;
            }
        }
    }
    let undelivered: usize = peers.iter().map(|member| member.inbox.len()).sum();
    let mut hidden = 0;
    for member in &mut peers {
        hidden += member
            .containers()?
            .foreign
            .values()
            .filter(|record| record.hidden)
            .count();
    }
    let mut folded = 0u64;
    let mut placing = [0u64; 11];
    for member in &mut peers {
        let folds = &member.containers()?.folds;
        folded += folds.records;
        for (sum, each) in placing.iter_mut().zip([
            folds.changed,
            folds.resets,
            folds.walked,
            folds.chunks,
            folds.moved,
            folds.spread,
            folds.whole,
            folds.tightened,
            folds.named,
            folds.recut,
            folds.across,
        ]) {
            *sum += each;
        }
    }
    let (shown, placed_views) = views(&mut peers)?;
    let placed_audit = audit(name, &shown, &effects, &|_, _| false, None);
    let witness = peers.get_mut(1).ok_or("a member")?.containers()?;
    let (mut opened, stored_bytes) = reopened(
        witness,
        mix.kind(name),
        &format!("{name}-{members}-{records}"),
    )?;
    let reopened_same = [
        opened.read().map_err(held)? == witness.read().map_err(held)?,
        opened.foreign.keys().eq(witness.foreign.keys()),
        opened.records.keys().eq(witness.records.keys()),
    ];
    let stored_placed = opened.foreign.len();
    let refused = u32::try_from(1 % members).map_err(|_| "member")?;
    let seen = sent
        .iter()
        .enumerate()
        .filter(|(author, _)| u32::try_from(*author).ok() != Some(refused))
        .flat_map(|(_, frames)| frames.iter())
        .filter_map(|frame| frame.seen.get(refused as usize).copied())
        .max()
        .unwrap_or(0);
    let late = members - 1;
    let mut indexed: BTreeSet<u32> = BTreeSet::new();
    let mut landings = Vec::new();
    let mut landing: BTreeMap<(usize, i64), usize> = BTreeMap::new();
    let mut window = [0; 4];
    let mut tail = Vec::new();
    let mut waited = 0;
    let mut stuck = 0;
    for round in 0..records {
        let mut order: Vec<usize> = (0..members).collect();
        for k in (1..order.len()).rev() {
            order.swap(k, random.below(k + 1));
        }
        let mut batch = Vec::new();
        let mut unsent = 0;
        for &me in &order {
            let member = peers.get_mut(me).ok_or("a member")?;
            member
                .field
                .mint(usize::MAX, writer(me), storage::held::Pair::default())
                .map_err(held)?;
            let unsent_here: Vec<i64> = member
                .containers()?
                .records
                .iter()
                .filter(|(_, record)| record.phase != Phase::Sent)
                .map(|(counter, _)| *counter)
                .collect();
            let left = unsent_here.len();
            if round == 0 && me == late {
                unsent += left;
                continue;
            }
            let mut take = 0;
            for counter in unsent_here {
                if member.field.rests(counter).map_err(held)? {
                    break;
                }
                take += 1;
            }
            let pushed = member.containers()?.send(take.min(mix.cap));
            waited += usize::from(pushed.len() < left);
            unsent += left - pushed.len();
            let place = u32::try_from(me).map_err(|_| "member")?;
            let frames = sent.get(me).ok_or("a member")?;
            for (counter, mut edits) in pushed {
                let seq = frames
                    .iter()
                    .position(|frame| frame.counter == counter)
                    .ok_or("a framed record")?;
                for other in 0..u32::try_from(members).map_err(|_| "members")? {
                    reindexed(&mut edits, other, other);
                }
                batch.push(Pushed {
                    author: place,
                    counter,
                    seq,
                    stamp: frames.get(seq).map_or_default(|frame| frame.stamp),
                    edits,
                });
            }
        }
        if batch.is_empty() && round > 0 {
            stuck = unsent;
            break;
        }
        let (refusing, folding): (Vec<Pushed>, Vec<Pushed>) = batch
            .into_iter()
            .partition(|pushed| pushed.author == refused && pushed.seq >= seen);
        indexed.extend(folding.iter().map(|pushed| pushed.author));
        for pushed in &folding {
            let next = landing.len();
            landing.insert((pushed.author as usize, pushed.counter), next);
        }
        let folding: Vec<&Pushed> = folding.iter().collect();
        let refusing_refs: Vec<&Pushed> = refusing.iter().collect();
        let landed = land(
            &mut peers,
            &mut hosted,
            &folding,
            &indexed,
            &refusing_refs,
            round == 1,
            checked_every > 0 && round % checked_every == 0,
        )?;
        if !landed.window.is_empty() {
            for (sum, each) in
                window
                    .iter_mut()
                    .zip(audit(name, &landed.window, &effects, &|_, _| false, None))
            {
                *sum += each;
            }
        }
        tail.extend(
            refusing
                .iter()
                .map(|pushed| (pushed.author as usize, pushed.counter)),
        );
        landings.push(landed);
        if unsent == 0 {
            break;
        }
    }
    let (shown, landed_views) = views(&mut peers)?;
    let (kept_drops, kept_bytes) = hosted.kept()?;
    let refusals: BTreeSet<(usize, i64)> = tail.iter().copied().collect();
    let landed_audit = audit(
        name,
        &shown,
        &effects,
        &|author, counter| refusals.contains(&(author, counter)),
        Some(&landing),
    );
    let sum = |each: &dyn Fn(&Released) -> u64| landings.iter().map(each).sum::<u64>();
    let mut pending = 0;
    for member in &mut peers {
        let containers = member.containers()?;
        pending += containers.records.len() + containers.foreign.len();
    }
    let mut landing = [0u64; 11];
    for member in &mut peers {
        let folds = &member.containers()?.folds;
        for (sum, each) in landing.iter_mut().zip([
            folds.changed,
            folds.resets,
            folds.walked,
            folds.chunks,
            folds.moved,
            folds.spread,
            folds.whole,
            folds.tightened,
            folds.named,
            folds.recut,
            folds.across,
        ]) {
            *sum += each;
        }
    }
    for (sum, before) in landing.iter_mut().zip(placing) {
        *sum -= before;
    }
    let [
        changed,
        resets,
        walked,
        chunks,
        moved,
        spread,
        whole,
        tightened,
        named,
        recut,
        across,
    ] = landing;
    let (mut asked, mut reads, mut sharing) = (0, 0, 0);
    for member in &mut peers {
        let folds = &member.containers()?.folds;
        asked += folds.asked;
        reads += folds.reads;
        sharing += folds.sharing;
    }
    let landings_each = sum(&|each| each.landed) * members as u64;
    let placements = (records * (members - 1)) as u64;
    let per = |n: u64, d: u64| ((n as f64 / d.max(1) as f64) * 100.0).round() / 100.0;
    let audited = |[duplicated, resurrected, lost, miscounted]: [usize; 4]| {
        json!({
            "duplicated": duplicated,
            "resurrected": resurrected,
            "lost": lost,
            "miscounted": miscounted,
        })
    };
    let landed_work = json!({
        "checks": sum(&|each| each.checks),
        "diverged": sum(&|each| each.diverged),
        "entriesApart": sum(&|each| each.entries_apart),
        "changed/landed": per(changed, landings_each),
        "resets/landed": per(resets, landings_each),
        "walked/landed": per(walked, landings_each),
        "chunks/landed": per(chunks, landings_each),
        "walked/chunk": per(walked, chunks * 2),
        "moved/landed": per(moved, landings_each),
        "spread/landed": per(spread, landings_each),
        "whole/landed": per(whole, landings_each),
        "tightened/landed": per(tightened, landings_each),
        "recut": recut,
        "rekeys": hosted.rekeys,
        "named/landed": per(named, landings_each),
        "recut/landed": per(recut, landings_each),
        "across/landed": per(across, landings_each),
        "asked": asked,
        "reads/asked": per(reads, asked),
        "sharing/read": per(sharing, reads),
        "sharing/asked": per(sharing, asked),
    });
    Ok(json!({
        "held": "session",
        "kind": name,
        "members": members,
        "records": records,
        "seed": start,
        "placed": audited(placed_audit),
        "placedViews": placed_views,
        "rounds": landings.len(),
        "roundsWaited": waited,
        "stuck": stuck,
        "lateStatusWindow": audited(window),
        "landed": audited(landed_audit),
        "landedViews": landed_views,
        "pendingAfter": pending,
        "undelivered": undelivered,
        "unplaced": counts.unplaced,
        "heldOut": counts.held_out,
        "hiddenAfter": hidden,
        "keptDrops": kept_drops,
        "keptBytes": kept_bytes,
        "placedBelow": counts.late,
        "folds/placement": per(folded, placements),
        "placeBytes/placement": per(counts.allocated, placements),
        "placeBlocks/placement": per(counts.blocks, placements),
        "reopenedSame": reopened_same,
        "storedPlaced": stored_placed,
        "storedBytes/record": per(stored_bytes as u64, (stored_placed + opened.records.len()) as u64),
        "rowBytes/record": per(row_bytes as u64, records as u64),
        "rowBytes/op": per(row_bytes as u64, ops as u64),
        "refolds/landed": per(sum(&|each| each.landing_refolds), sum(&|each| each.landed) * members as u64),
        "ownReleased": sum(&|each| each.own),
        "refolds/ownRelease": per(sum(&|each| each.own_refolds), sum(&|each| each.own)),
        "placedReleased": sum(&|each| each.placed),
        "refolds/placedRelease": per(sum(&|each| each.placed_refolds), sum(&|each| each.placed)),
        "refused": tail.len(),
        "mix": mix.name(),
        "work": landed_work,
    }))
}

/// How member 0's record reaches member 1 in the release row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    /// The frame is placed, then the deployment folds the record.
    Folded,
    /// The frame is placed, then the deployment refuses the record's push.
    Refused,
    /// Member 0's writer rotated before it wrote the record: its frame names the fresh writer
    /// and the record under it, and the retired writer's status still stands.
    RotatedBeforeFrame,
    /// Member 0's writer rotated after the frame went and before the push, which moved the
    /// record to the fresh writer under another counter.
    RotatedAfterFrame,
    /// The deployment folded the record and member 1 landed the chunks before the frame
    /// arrived, member 1 having answered member 0's status at those chunks.
    FoldedBeforeFrame,
    /// As `FoldedBeforeFrame`, with no status of member 0 answered at member 1 yet.
    FoldedBeforeFrameUnanswered,
    /// As `Folded`, the chunks landing a transition before the status, as a push's answer does:
    /// they carry the status of the record's writer, its index among it (docs/spec/sync/peers.yaml,
    /// Indexed).
    NamedByChunks,
}

impl Case {
    const ALL: [Self; 7] = [
        Self::Folded,
        Self::Refused,
        Self::RotatedBeforeFrame,
        Self::RotatedAfterFrame,
        Self::FoldedBeforeFrame,
        Self::FoldedBeforeFrameUnanswered,
        Self::NamedByChunks,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Folded => "folded",
            Self::Refused => "refused",
            Self::RotatedBeforeFrame => "rotated before the frame",
            Self::RotatedAfterFrame => "rotated after the frame, before the push",
            Self::FoldedBeforeFrame => "folded before the frame, status answered",
            Self::FoldedBeforeFrameUnanswered => "folded before the frame, status unanswered",
            Self::NamedByChunks => "folded, its writer's index named by the chunks",
        }
    }

    const fn folded_first(self) -> bool {
        matches!(
            self,
            Self::FoldedBeforeFrame | Self::FoldedBeforeFrameUnanswered
        )
    }
}

/// docs/spec/sync/peers.yaml, Released: member 1 holds member 0's one record of `name`, pending
/// on the status of the writer and record its frame named, held out of the view until member 0's
/// status is answered here. Every view member 1 shows is counted against the record's: a view
/// that is neither the record's nor the one without it is a double render (a count 2), and one
/// without it after one with it, other than a refusal's last, a gap. The live view at the end is
/// compared with a reopen's refold.
fn release(name: &str, case: Case) -> Out<Json> {
    const NAME: &str = "f";
    let kind = kind_of(name);
    let mut author = Field::seed(&kind, None).map_err(held)?;
    author.name(Some(0));
    author.frame_as(PRINCIPAL, Some(writer(0)), 1);
    let mut random = Random::new(7);
    let (counter, _) = self::author(name, &mut author, &mut random, 1, Mix::PLAIN, None)?;
    let counter = counter.ok_or("a record")?;
    let rows = author
        .framed(counter, 0)
        .map_err(held)?
        .ok_or("a framed record")?;
    let shown_by_author = author.read().map_err(held)?;
    let (retired, fresh) = (writer(0), writer(2));
    let (framed, record) = if case == Case::RotatedBeforeFrame {
        (fresh, 0)
    } else {
        (retired, 5)
    };
    let (pusher, pushed_record) = match case {
        Case::RotatedBeforeFrame | Case::RotatedAfterFrame => (fresh, 0),
        _ => (retired, 5),
    };
    let mut scratch = Field::seed(&kind, None).map_err(held)?;
    scratch.name(Some(1));
    scratch.decide(0, None).map_err(held)?;
    scratch
        .place((0, framed), counter, 1, record + 1, &rows, PRINCIPAL)
        .map_err(held)?;
    let placed_record = scratch
        .containers_mut()
        .ok_or("a kind")?
        .foreign
        .values()
        .next()
        .map(|record| record.edits.clone())
        .ok_or("a placed record")?;
    let mut field = Field::seed(&kind, None).map_err(held)?;
    field.name(Some(1));
    let mut hosted = Hosted::new(field.containers_mut().ok_or("a kind")?);
    let empty = field.read().map_err(held)?;
    let pusher_index = u32::from(pusher == fresh);
    let mut fields = Fields::new();
    fields.insert(NAME.to_owned(), field);
    let mut device = Held::new(writer(1));
    device.hold(NAME);
    let unstarted = Transition {
        ts: 1,
        chunks: vec![(
            NAME.to_owned(),
            Chunks::Unstarted {
                page: Page {
                    row: None,
                    digest: 0,
                },
            },
        )],
        ..Transition::default()
    };
    device
        .transition(&mut fields, unstarted)
        .map_err(|e| e.to_string())?;
    let read = |fields: &mut Fields| -> Out<Value> {
        fields.get_mut(NAME).ok_or("a field")?.read().map_err(held)
    };
    let mut shown = vec![read(&mut fields)?];
    let mut ts = 1;
    if case.folded_first() {
        hosted.fold(&[(pusher_index, counter, placed_record.clone())])?;
        ts += 1;
        let landed = Transition {
            ts,
            chunks: vec![(NAME.to_owned(), answered(&hosted, None, 2)?)],
            ..Transition::default()
        };
        device
            .transition(&mut fields, landed)
            .map_err(|e| e.to_string())?;
        if case == Case::FoldedBeforeFrame {
            let field = fields.get_mut(NAME).ok_or("a field")?;
            field.index(0, pusher_index);
            field.decide(0, Some(pushed_record)).map_err(held)?;
        }
        shown.push(read(&mut fields)?);
    }
    let placed = fields
        .get_mut(NAME)
        .ok_or("a field")?
        .place((0, framed), counter, 1, record + 1, &rows, PRINCIPAL)
        .map_err(held)?;
    if placed {
        device.placed(vec![PlacedHeld {
            field: NAME.to_owned(),
            author: 0,
            counter,
            writer: framed,
            record,
        }]);
    }
    shown.push(read(&mut fields)?);
    let asked: Vec<bool> = device
        .wanted()
        .status
        .iter()
        .map(|(writer, _, _)| *writer == framed)
        .collect();
    let mut answer = |fields: &mut Fields,
                      device: &mut Held,
                      hosted: &Hosted,
                      status: Option<Status>,
                      admission: Admission,
                      chunks: bool|
     -> Out<()> {
        ts += 1;
        let transition = Transition {
            ts,
            chunks: if chunks {
                let mut landed = answered(hosted, None, 2)?;
                if case == Case::NamedByChunks
                    && let Chunks::Started { members, .. } = &mut landed
                {
                    members.push(Named {
                        writer: value::Hex::encode(&framed.0),
                        status: None,
                        admission: Admission {
                            ready: Some(pushed_record),
                            index: Some(pusher_index),
                        },
                    });
                }
                vec![(NAME.to_owned(), landed)]
            } else {
                Vec::new()
            },
            status: if chunks && case == Case::NamedByChunks {
                Vec::new()
            } else {
                vec![(framed, NAME.to_owned(), status, admission)]
            },
            current: if chunks {
                Vec::new()
            } else {
                vec![NAME.to_owned()]
            },
            ..Transition::default()
        };
        device
            .transition(fields, transition)
            .map(drop)
            .map_err(|e| e.to_string())
    };
    let framed_pushes = framed == pusher;
    if case.folded_first() {
        if placed {
            answer(
                &mut fields,
                &mut device,
                &hosted,
                None,
                Admission {
                    ready: Some(pushed_record),
                    index: Some(pusher_index),
                },
                false,
            )?;
            shown.push(read(&mut fields)?);
        }
    } else {
        let before = (case == Case::RotatedBeforeFrame).then_some(4);
        answer(
            &mut fields,
            &mut device,
            &hosted,
            None,
            Admission {
                ready: before.filter(|_| !framed_pushes),
                index: None,
            },
            false,
        )?;
        shown.push(read(&mut fields)?);
        answer(
            &mut fields,
            &mut device,
            &hosted,
            framed_pushes.then_some(Status {
                counter,
                through: None,
            }),
            Admission::default(),
            false,
        )?;
        shown.push(read(&mut fields)?);
        if case != Case::Refused {
            hosted.fold(&[(pusher_index, counter, placed_record)])?;
        }
        let decided = framed_pushes.then_some(pushed_record);
        let index = (framed_pushes && !matches!(case, Case::Refused | Case::NamedByChunks))
            .then_some(pusher_index);
        let admission = Admission {
            ready: decided.or(Some(4)),
            index,
        };
        answer(
            &mut fields,
            &mut device,
            &hosted,
            None,
            admission,
            case != Case::Refused,
        )?;
        shown.push(read(&mut fields)?);
        if case == Case::NamedByChunks {
            answer(&mut fields, &mut device, &hosted, None, admission, false)?;
            shown.push(read(&mut fields)?);
        }
    }
    let after = read(&mut fields)?;
    let containers = fields
        .get_mut(NAME)
        .and_then(Field::containers_mut)
        .ok_or("a kind")?;
    let (mut opened, _) = reopened(containers, kind_of(name), &format!("release-{name}"))?;
    let refolded = opened.read().map_err(held)?;
    let pending = fields.get(NAME).is_some_and(Field::pending)
        || fields
            .get_mut(NAME)
            .and_then(Field::containers_mut)
            .is_some_and(|containers| !containers.foreign.is_empty());
    let expected = if case == Case::Refused {
        &empty
    } else {
        &shown_by_author
    };
    let doubled = shown
        .iter()
        .filter(|view| **view != empty && **view != shown_by_author)
        .count();
    let first = shown.iter().position(|view| *view == shown_by_author);
    let gaps = first.map_or_default(|first| {
        shown
            .iter()
            .enumerate()
            .skip(first)
            .filter(|(at, view)| {
                **view == empty && !(case == Case::Refused && *at + 1 == shown.len())
            })
            .count()
    });
    Ok(json!({
        "held": "release",
        "kind": name,
        "case": case.name(),
        "placed": placed,
        "askedFramedWriter": asked,
        "shown": shown.iter().map(|view| format!("{view:?}")).collect::<Vec<_>>(),
        "doubleRenders": doubled,
        "gaps": gaps,
        "wrongAfter": usize::from(after != *expected),
        "pendingAfter": pending,
        "refoldedSame": after == refolded,
        "refolded": format!("{refolded:?}"),
    }))
}

/// What a session row got wrong: a view or a count that is not one, work left over, and a view
/// or an index entry apart from a fold of every record again. A row with a blind member holds
/// none before the landing, when it has not seen member 0.
fn wrongs(line: &Json, mix: Mix) -> Vec<String> {
    let mut wrong = Vec::new();
    let phases: &[&str] = if mix.blind {
        &["landed"]
    } else {
        &["placed", "lateStatusWindow", "landed"]
    };
    let keys = ["duplicated", "resurrected", "lost", "miscounted"];
    for phase in phases {
        for key in keys {
            if line[phase][key] != json!(0) {
                wrong.push(format!("{phase} {key} {}", line[phase][key]));
            }
        }
    }
    if mix.blind {
        for key in ["duplicated", "miscounted"] {
            if line["lateStatusWindow"][key] != json!(0) {
                wrong.push(format!(
                    "lateStatusWindow {key} {}",
                    line["lateStatusWindow"][key]
                ));
            }
        }
    }
    let views: &[&str] = if mix.blind {
        &["landedViews"]
    } else {
        &["placedViews", "landedViews"]
    };
    for key in views {
        if line[key] != json!(1) {
            wrong.push(format!("{key} {}", line[key]));
        }
    }
    for key in [
        "undelivered",
        "unplaced",
        "hiddenAfter",
        "pendingAfter",
        "stuck",
    ] {
        if line[key] != json!(0) {
            wrong.push(format!("{key} {}", line[key]));
        }
    }
    if line["work"]["whole/landed"] != json!(0.0) {
        wrong.push(format!(
            "a landing folds every record again: whole/landed {}",
            line["work"]["whole/landed"]
        ));
    }
    for key in ["diverged", "entriesApart"] {
        if line["work"][key] != json!(0) {
            wrong.push(format!(
                "{key} {} of {} checks",
                line["work"][key], line["work"]["checks"]
            ));
        }
    }
    if mix.blind {
        return wrong;
    }
    if line["reopenedSame"] != json!([true, true, true]) {
        wrong.push("a reopen reads another view or other placed records".to_owned());
    }
    if !mix.moves && line["refolds/placedRelease"].as_f64() > line["refolds/ownRelease"].as_f64() {
        wrong.push("a placed release folds more than an own one".to_owned());
    }
    wrong
}

pub(super) fn run(
    red: &mut Vec<String>,
    only: Option<&str>,
    size: Option<usize>,
    count: Option<usize>,
    chosen: Option<&str>,
    seed: Option<usize>,
) {
    let seed = seed.and_then(|seed| u32::try_from(seed).ok()).unwrap_or(17);
    for name in KINDS {
        if only.is_some_and(|only| only != name) {
            continue;
        }
        let mixes: &[Mix] = if matches!(name, "list" | "tree") {
            &[
                Mix::PLAIN,
                Mix {
                    moves: true,
                    ..Mix::PLAIN
                },
                Mix {
                    moves: true,
                    blind: true,
                    undo: false,
                    cap: 2,
                },
                Mix {
                    moves: true,
                    undo: true,
                    ..Mix::PLAIN
                },
                Mix {
                    moves: true,
                    cap: 2,
                    ..Mix::PLAIN
                },
            ]
        } else {
            &[Mix::PLAIN]
        };
        for mix in mixes
            .iter()
            .copied()
            .filter(|each| chosen.is_none_or(|chosen| chosen == each.name()))
        {
            for members in [2, 8] {
                if size.is_some_and(|size| size != members) {
                    continue;
                }
                let mut first: Option<[(&str, f64); 8]> = None;
                for records in count.map_or_else(|| vec![1000, 10_000], |count| vec![count]) {
                    if records > 1000 && members > 2 && mix.moves {
                        continue;
                    }
                    let line = match row(name, members, records, seed, mix) {
                        Ok(line) => line,
                        Err(error) => {
                            red.push(format!(
                                "session {name} {} {members}x{records}: {error}",
                                mix.name()
                            ));
                            continue;
                        }
                    };
                    println!("{line}");
                    let mut wrong = wrongs(&line, mix);
                    let figures = |line: &Json| {
                        let at = |key: &str| line[key].as_f64().unwrap_or(f64::NAN);
                        let work = |key: &str| line["work"][key].as_f64().unwrap_or(f64::NAN);
                        [
                            ("own release", at("refolds/ownRelease")),
                            ("placed release", at("refolds/placedRelease")),
                            (
                                "landed record, with the records asked about",
                                at("refolds/landed") + work("spread/landed"),
                            ),
                            ("item changed by a landing", work("changed/landed")),
                            ("item put back by a landing", work("resets/landed")),
                            ("chunk compared by a landing", work("chunks/landed")),
                            ("item walked in a chunk compared", work("walked/chunk")),
                            (
                                "placed record looked at for a document read",
                                work("sharing/read"),
                            ),
                        ]
                    };
                    let figures = figures(&line);
                    match &first {
                        None => first = Some(figures),
                        Some(small) => {
                            for ((what, small), (_, large)) in small.iter().zip(figures) {
                                if large.is_nan() || large > small * GROWTH + 0.05 {
                                    wrong.push(format!(
                                        "a {what} counts {large} per landing against {small} at a tenth of the records"
                                    ));
                                }
                            }
                        }
                    }
                    if !wrong.is_empty() {
                        red.push(format!(
                            "session {name} {} {members}x{records}: {}",
                            mix.name(),
                            wrong.join(", ")
                        ));
                    }
                }
            }
        }
    }
}

/// docs/spec/sync/peers.yaml, Indexed: member 1's own record stands on member 0's placed
/// record (a list item after it, a set element of it removed, a tree child under it), and the
/// deployment then refuses member 0's push, so member 1 retracts it with no index of member 0
/// known and no placed record of it left. Whether member 1's record then waits, and what the
/// deployment's fold of it does when it goes: applied (the deployment shows the items member 1
/// shows), refused with its typed refusal, or dropped with no refusal, the items differing.
fn dangling(name: &str) -> Out<Json> {
    let kind = kind_of(name);
    let mut author = Field::seed(&kind, None).map_err(held)?;
    author.name(Some(0));
    author.frame_as(PRINCIPAL, Some(writer(0)), 1);
    let mut random = Random::new(11);
    let (counter, _) = self::author(name, &mut author, &mut random, 1, Mix::PLAIN, None)?;
    let counter = counter.ok_or("a record")?;
    let rows = author
        .framed(counter, 0)
        .map_err(held)?
        .ok_or("a framed record")?;
    let mut field = Field::seed(&kind, None).map_err(held)?;
    field.name(Some(1));
    field.decide(0, None).map_err(held)?;
    field
        .place((0, writer(0)), counter, 1, 1, &rows, PRINCIPAL)
        .map_err(held)?;
    let placed = shaped(name, &field.read().map_err(held)?);
    let leaf = |v: i64| {
        let mut node = Object::with_capacity(2);
        node.insert("children", Value::Array(Vec::new()));
        node.insert("v", Value::Int64(v));
        node
    };
    let written = match (name, &placed) {
        ("set", _) => Value::Array(Vec::new()),
        ("tree", Value::Array(roots)) => {
            let mut roots = roots.clone();
            if let Some(Value::Object(root)) = roots.first_mut() {
                root.insert("children", Value::Array(vec![Value::Object(leaf(2))]));
            }
            Value::Array(roots)
        }
        (_, Value::Array(values)) => {
            let mut values = values.clone();
            values.push(Value::Int64(2));
            Value::Array(values)
        }
        _ => return Err("a list view".to_owned()),
    };
    let version = field.sequence();
    let own = field
        .write(&written_as(name, written), version, 0, Mutation::default())
        .map_err(held)?
        .ok_or("an own record")?;
    let shown = field.read().map_err(held)?;
    let stood = field.rests(own).map_err(held)?;
    field.forget(Dot::member(0, counter)).map_err(held)?;
    let retracted = field.read().map_err(held)?;
    field
        .mint(8, writer(1), storage::held::Pair::default())
        .map_err(held)?;
    let containers = field.containers_mut().ok_or("a kind")?;
    let waits = containers.rests(own).map_err(held)?;
    let sent = if waits {
        Vec::new()
    } else {
        containers.send(8)
    };
    let unindexed = format!("{sent:?}").contains(&format!("Index({})", 1_u32 << 31));
    let mut hosted = Hosted::new(
        Field::seed(&kind, None)
            .map_err(held)?
            .containers_mut()
            .ok_or("a kind")?,
    );
    let records: Vec<(u32, i64, Vec<Edited>)> = sent
        .into_iter()
        .map(|(counter, mut edits)| {
            reindexed(&mut edits, 1, 1);
            (1, counter, edits)
        })
        .collect();
    let (outcome, deployed) = if waits {
        ("waits", None)
    } else {
        match hosted.fold(&records) {
            Err(error) if error.contains("refused") => ("refused", None),
            Err(error) => return Err(error),
            Ok(heads) => {
                let mut observer = Field::seed(&kind, None).map_err(held)?;
                observer.name(Some(2));
                let containers = observer.containers_mut().ok_or("a kind")?;
                containers.jump(heads, None).map_err(held)?;
                let view = containers.read().map_err(held)?;
                let same = items(name, &view) == items(name, &retracted);
                (if same { "applied" } else { "dropped" }, Some(view))
            }
        }
    };
    Ok(json!({
        "held": "dangling",
        "kind": name,
        "own": own,
        "placed": format!("{placed:?}"),
        "shown": format!("{shown:?}"),
        "retracted": format!("{retracted:?}"),
        "stoodWhilePlaced": stood,
        "namesUnindexedMember": unindexed,
        "outcome": outcome,
        "deployed": deployed.map(|view| format!("{view:?}")),
    }))
}

/// How the record a live client saw leaves pending.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Left {
    OwnRefused,
    PlacedRefused,
    PlacedFolded,
}

impl Left {
    const ALL: [Self; 3] = [Self::OwnRefused, Self::PlacedRefused, Self::PlacedFolded];

    const fn name(self) -> &'static str {
        match self {
            Self::OwnRefused => "own refused",
            Self::PlacedRefused => "placed refused",
            Self::PlacedFolded => "placed folded",
        }
    }
}

/// docs/spec/fields/base.yaml, Device; docs/spec/sync/peers.yaml, Released: a live client saw a
/// record, its own or another member's, which then leaves pending, refused or folded. Its next
/// whole value, written against the version it saw, runs as the kernel runs it, on the rebased
/// argument when the window is not empty, and must re-author nothing of the record. The field
/// starts with a value, so every landing replaces chunks the head held.
fn rebased(name: &str, left: Left) -> Out<Json> {
    let kind = kind_of(name);
    let start = if name == "count" {
        Value::Float64(5.0)
    } else {
        Value::Array(vec![Value::Int64(9)])
    };
    let mut field = Field::seed(&kind, Some(&start)).map_err(held)?;
    field.name(Some(1));
    let add = |field: &mut Field| -> Out<i64> {
        let written = match field.read().map_err(held)? {
            Value::Float64(sum) => Value::Float64(sum + 3.0),
            Value::Array(mut values) => {
                values.push(Value::Int64(1));
                Value::Array(values)
            }
            other => return Err(format!("rebase {name}: an unexpected view {other:?}")),
        };
        let version = field.sequence();
        field
            .write(&written, version, 0, Mutation::default())
            .map_err(held)?
            .ok_or_else(|| "a record".to_owned())
    };
    let dot = if left == Left::OwnRefused {
        Dot::own(add(&mut field)?)
    } else {
        let mut by = Field::seed(&kind, Some(&start)).map_err(held)?;
        by.name(Some(0));
        by.frame_as(PRINCIPAL, Some(writer(0)), 1);
        let counter = add(&mut by)?;
        let rows = by
            .framed(counter, 0)
            .map_err(held)?
            .ok_or("a framed record")?;
        field.decide(0, None).map_err(held)?;
        field
            .place((0, writer(0)), counter, 1, 6, &rows, PRINCIPAL)
            .map_err(held)?;
        Dot::member(0, counter)
    };
    let version = field.sequence();
    let seen = field.read().map_err(held)?;
    field.ack(0, version).map_err(held)?;
    match left {
        Left::OwnRefused => field.refuse(dot.counter).map_err(held)?,
        Left::PlacedRefused => field.forget(dot).map_err(held)?,
        Left::PlacedFolded => {
            field.index(0, 0);
            let containers = field.containers_mut().ok_or("a kind")?;
            let edits = containers
                .foreign
                .get(&dot)
                .map(|record| record.edits.clone())
                .ok_or("a placed record")?;
            let heads = Hosted::new(containers).fold(&[(0, dot.counter, edits)])?;
            containers.jump(heads, None).map_err(held)?;
            field.forget(dot).map_err(held)?;
        }
    }
    let (written, kept, expected) = match (name, &seen) {
        ("count", Value::Float64(sum)) => {
            let kept = if left == Left::PlacedFolded {
                *sum
            } else {
                5.0
            };
            (
                Value::Float64(sum + 1.0),
                Value::Float64(kept),
                Value::Float64(kept + 1.0),
            )
        }
        (_, Value::Array(values)) => {
            let mut written = values.clone();
            written.push(Value::Int64(2));
            let mut expected = if left == Left::PlacedFolded {
                values.clone()
            } else {
                vec![Value::Int64(9)]
            };
            let kept = Value::Array(expected.clone());
            expected.push(Value::Int64(2));
            (Value::Array(written), kept, Value::Array(expected))
        }
        _ => return Err(format!("rebase {name}: an unexpected view {seen:?}")),
    };
    let after_left = field.read().map_err(held)?;
    let window = field.window(version, 0);
    let (argument, at) = if window > 0 {
        let rebased = field.rebase(&written, version, 0).map_err(held)?;
        (rebased, field.sequence())
    } else {
        (written, version)
    };
    field
        .write(&argument, at, 0, Mutation::default())
        .map_err(held)?;
    let after = field.read().map_err(held)?;
    Ok(json!({
        "held": "rebase",
        "kind": name,
        "case": left.name(),
        "seen": format!("{seen:?}"),
        "leftShows": format!("{after_left:?}"),
        "window": window,
        "after": format!("{after:?}"),
        "expected": format!("{expected:?}"),
        "wrongLeft": usize::from(after_left != kept),
        "wrongAfter": usize::from(after != expected),
    }))
}

pub(super) fn released(red: &mut Vec<String>) -> Out<()> {
    for name in ["count", "list"] {
        for left in Left::ALL {
            let line = rebased(name, left)?;
            println!("{line}");
            for key in ["wrongLeft", "wrongAfter"] {
                if line[key] != json!(0) {
                    red.push(format!("rebase {name} {}: {key}", left.name()));
                }
            }
        }
    }
    for name in ["list", "set", "tree"] {
        let line = dangling(name)?;
        println!("{line}");
        if line["outcome"] == json!("dropped") {
            red.push(format!(
                "dangling {name}: the deployment dropped the own record"
            ));
        }
    }
    for name in ["count", "set", "map"] {
        for case in Case::ALL {
            let line = release(name, case)?;
            println!("{line}");
            if case == Case::RotatedAfterFrame {
                continue;
            }
            let label = case.name();
            for key in ["doubleRenders", "gaps", "wrongAfter"] {
                if line[key] != json!(0) {
                    red.push(format!("release {name} {label}: {key} {}", line[key]));
                }
            }
            if line["pendingAfter"] != json!(false) {
                red.push(format!("release {name} {label}: still pending"));
            }
            if line["refoldedSame"] != json!(true) {
                red.push(format!(
                    "release {name} {label}: the live view is not the refold"
                ));
            }
        }
    }
    Ok(())
}

/// docs/spec/sync/peers.yaml, Placed, Released: a record placed late, below one folded already,
/// after a record under it landed and left. Three records of three members, the lowest and the
/// highest placed at one member, the lowest pushed and landed, then the middle one placed: the
/// member's view must be the one a fold of every record again shows (a sum that took a record
/// back by a prior the head no longer held counted it twice).
fn late_row(name: &str) -> Out<Json> {
    let members = 4usize;
    let kind = kind_of(name);
    let mut peers = Vec::with_capacity(members);
    for me in 0..members {
        let mut field = Field::seed(&kind, None).map_err(held)?;
        field.name(Some(u32::try_from(me).map_err(|_| "member")?));
        peers.push(Member {
            field,
            stamp: 0,
            placed: vec![0; members],
            inbox: Vec::new(),
            answered: vec![false; members],
        });
    }
    let mut hosted = Hosted::new(peers.first_mut().ok_or("a member")?.containers()?);
    let mut random = Random::new(3);
    let mut effects: BTreeMap<(usize, i64), Effect> = BTreeMap::new();
    let mut frames: BTreeMap<usize, (i64, u64, Vec<u8>)> = BTreeMap::new();
    for (who, stamp, unique) in [(0usize, 1u64, 1u32), (3, 2, 2), (2, 3, 3)] {
        let member = peers.get_mut(who).ok_or("a member")?;
        member.field.frame_as(PRINCIPAL, Some(writer(who)), stamp);
        let (counter, effect) = author(
            name,
            &mut member.field,
            &mut random,
            unique,
            Mix::PLAIN,
            None,
        )?;
        let counter = counter.ok_or("a record")?;
        let rows = member
            .field
            .framed(counter, u32::try_from(who).map_err(|_| "member")?)
            .map_err(held)?
            .ok_or("rows")?;
        effects.insert((who, counter), effect);
        frames.insert(who, (counter, stamp, rows));
    }
    let place = |peers: &mut Vec<Member>, who: usize| -> Out<()> {
        let (counter, stamp, rows) = frames.get(&who).ok_or("a frame")?.clone();
        let member = peers.get_mut(1).ok_or("a member")?;
        let at = u32::try_from(who).map_err(|_| "member")?;
        member
            .field
            .place((at, writer(who)), counter, stamp, 1, &rows, PRINCIPAL)
            .map_err(held)?;
        member.field.decide(at, None).map_err(held)?;
        Ok(())
    };
    place(&mut peers, 0)?;
    place(&mut peers, 2)?;
    let shown_before = peers
        .get_mut(1)
        .ok_or("a member")?
        .field
        .read()
        .map_err(held)?;
    let sender = peers.get_mut(0).ok_or("a member")?;
    sender
        .field
        .mint(usize::MAX, writer(0), storage::held::Pair::default())
        .map_err(held)?;
    let sent = sender.containers()?.send(1);
    let (counter, mut edits) = sent.into_iter().next().ok_or("a sent record")?;
    for other in 0..u32::try_from(members).map_err(|_| "members")? {
        reindexed(&mut edits, other, other);
    }
    let pushed = Pushed {
        author: 0,
        counter,
        seq: 0,
        stamp: 0,
        edits,
    };
    let indexed: BTreeSet<u32> = BTreeSet::from([0]);
    land(
        &mut peers,
        &mut hosted,
        &[&pushed],
        &indexed,
        &[],
        false,
        false,
    )?;
    let landed = peers
        .get_mut(1)
        .ok_or("a member")?
        .field
        .read()
        .map_err(held)?;
    place(&mut peers, 3)?;
    let shown = peers
        .get_mut(1)
        .ok_or("a member")?
        .field
        .read()
        .map_err(held)?;
    let witness = peers.get_mut(1).ok_or("a member")?.containers()?;
    let (mut opened, _) = reopened(witness, kind_of(name), &format!("late-{name}"))?;
    let refolded = opened.read().map_err(held)?;
    let counts = audit(
        name,
        std::slice::from_ref(&shown),
        &effects,
        &|_, _| false,
        None,
    );
    Ok(json!({
        "held": "late",
        "kind": name,
        "before": format!("{shown_before:?}"),
        "landed": format!("{landed:?}"),
        "shown": format!("{shown:?}"),
        "refolded": format!("{refolded:?}"),
        "sameAsRefold": shown == refolded,
        "audit": counts,
    }))
}

/// The window between a landing's chunks and its status, over a moved item: one member puts two
/// items, moves the first (a tree's under the second) and drops it; the deployment folds the
/// puts and the move, and the member reads before those records leave, then after.
fn window_row(name: &str) -> Out<Json> {
    let tree = name == "tree";
    let kind = if tree {
        Kind::Tree(Box::new(Kind::Map(Vec::new())))
    } else {
        Kind::List(Box::new(Kind::Map(Vec::new())))
    };
    let mut field = Field::seed(&kind, None).map_err(held)?;
    field.name(Some(0));
    let mut hosted = Hosted::new(field.containers_mut().ok_or("a kind")?);
    let item = |v: i64| {
        let mut object = Object::with_capacity(2);
        object.insert("v", Value::Int64(v));
        if tree {
            object.insert("children", Value::Array(Vec::new()));
        }
        Value::Object(object)
    };
    let write = |field: &mut Field, value: Value| -> Out<i64> {
        let version = field.sequence();
        field
            .write(&written_as(name, value), version, 0, Mutation::default())
            .map_err(held)?
            .ok_or_else(|| "a record".to_owned())
    };
    let shown = |field: &mut Field| -> Out<Vec<Value>> {
        match shaped(name, &field.read().map_err(held)?) {
            Value::Array(items) => Ok(items),
            _ => Err("an array".to_owned()),
        }
    };
    write(&mut field, Value::Array(vec![item(1)]))?;
    let mut items = shown(&mut field)?;
    items.push(item(2));
    write(&mut field, Value::Array(items))?;
    let items = shown(&mut field)?;
    let (Some(first), Some(second)) = (items.first().cloned(), items.get(1).cloned()) else {
        return Err("two items".to_owned());
    };
    let moved = if tree {
        let mut parent = second.clone();
        if let Value::Object(fields) = &mut parent {
            fields.insert("children", Value::Array(vec![first]));
        }
        vec![parent]
    } else {
        vec![second.clone(), first]
    };
    write(&mut field, Value::Array(moved))?;
    let left = if tree { vec![second] } else { Vec::new() };
    write(&mut field, Value::Array(left.clone()))?;
    let before = field.read().map_err(held)?;
    field
        .mint(usize::MAX, writer(0), storage::held::Pair::default())
        .map_err(held)?;
    let containers = field.containers_mut().ok_or("a kind")?;
    let mut records = Vec::new();
    for (counter, mut edits) in containers.send(3) {
        reindexed(&mut edits, 0, 0);
        records.push((0u32, counter, edits));
    }
    let ops: Vec<String> = containers
        .records
        .values()
        .map(|record| {
            format!(
                "{:?}",
                record
                    .edits
                    .iter()
                    .flat_map(|edited| edited.ops.iter())
                    .collect::<Vec<_>>()
            )
        })
        .collect();
    let heads = hosted.fold(&records)?;
    containers.jump(heads, Some(0)).map_err(held)?;
    let window = containers.read().map_err(held);
    let mut after = Err(String::new());
    let (mut before_forget, mut after_forget) = reopened_twice(
        containers,
        &kind,
        &format!("window-{name}"),
        &mut |containers| {
            for (_, counter, _) in &records {
                containers.forget(Dot::own(*counter));
            }
            after = containers.read().map_err(held);
        },
    )?;
    let window_refold = before_forget.read().map_err(held);
    let after_refold = after_forget.read().map_err(held);
    let bare = |read: &Result<Value, String>| -> Option<Value> {
        let Ok(Value::Array(nodes)) = read else {
            return None;
        };
        Some(Value::Array(
            nodes
                .iter()
                .map(|node| match node {
                    Value::Object(fields) => {
                        let mut fields = fields.clone();
                        fields.remove("_id");
                        Value::Object(fields)
                    }
                    other => other.clone(),
                })
                .collect(),
        ))
    };
    let expected = bare(&Ok(written_as(name, Value::Array(left))));
    Ok(json!({
        "held": "window",
        "kind": name,
        "ops": ops,
        "before": format!("{before:?}"),
        "window": format!("{window:?}"),
        "windowRefold": format!("{window_refold:?}"),
        "expected": format!("{expected:?}"),
        "windowAsWritten": bare(&window) == expected,
        "windowSameAsRefold": window == window_refold,
        "after": format!("{after:?}"),
        "afterRefold": format!("{after_refold:?}"),
        "afterAsWritten": bare(&after) == expected,
        "afterSameAsRefold": after == after_refold,
    }))
}

/// docs/spec/sync/peers.yaml, Indexed: member 1 holds the placed record of member 0, whose status
/// named no index (no dictionary holds its writer), and member 0 stays offline, pushing nothing.
/// Member 2 pushes a record member 1 never placed, which lands: the head names member 2 by an
/// index no status of member 1 named, and nothing waits on member 0, so member 1's view is the
/// fold of every record it holds over that head at once.
fn offline_row(name: &str) -> Out<Json> {
    let members = 3usize;
    let kind = kind_of(name);
    let mut peers = Vec::with_capacity(members);
    for me in 0..members {
        let mut field = Field::seed(&kind, None).map_err(held)?;
        field.name(Some(u32::try_from(me).map_err(|_| "member")?));
        peers.push(Member {
            field,
            stamp: 0,
            placed: vec![0; members],
            inbox: Vec::new(),
            answered: vec![false; members],
        });
    }
    let mut hosted = Hosted::new(peers.first_mut().ok_or("a member")?.containers()?);
    let mut random = Random::new(5);
    let mut effects: BTreeMap<(usize, i64), Effect> = BTreeMap::new();
    let mut frames: BTreeMap<usize, (i64, u64, Vec<u8>)> = BTreeMap::new();
    for (who, stamp, unique) in [(0usize, 1u64, 1u32), (2, 2, 2)] {
        let member = peers.get_mut(who).ok_or("a member")?;
        member.field.frame_as(PRINCIPAL, Some(writer(who)), stamp);
        let (counter, effect) = author(
            name,
            &mut member.field,
            &mut random,
            unique,
            Mix::PLAIN,
            None,
        )?;
        let counter = counter.ok_or("a record")?;
        let rows = member
            .field
            .framed(counter, u32::try_from(who).map_err(|_| "member")?)
            .map_err(held)?
            .ok_or("rows")?;
        effects.insert((who, counter), Effect { stamp, ..effect });
        frames.insert(who, (counter, stamp, rows));
    }
    let (counter, stamp, rows) = frames.get(&0).ok_or("a frame")?.clone();
    let member = peers.get_mut(1).ok_or("a member")?;
    member
        .field
        .place((0, writer(0)), counter, stamp, 1, &rows, PRINCIPAL)
        .map_err(held)?;
    member.field.decide(0, None).map_err(held)?;
    let sender = peers.get_mut(2).ok_or("a member")?;
    sender
        .field
        .mint(usize::MAX, writer(2), storage::held::Pair::default())
        .map_err(held)?;
    let sent = sender.containers()?.send(1);
    let (counter, mut edits) = sent.into_iter().next().ok_or("a sent record")?;
    for other in 0..u32::try_from(members).map_err(|_| "members")? {
        reindexed(&mut edits, other, other);
    }
    let heads = hosted.fold(&[(2, counter, edits)])?;
    for me in [1usize, 2] {
        let containers = peers.get_mut(me).ok_or("a member")?.containers()?;
        containers
            .jump(heads.clone(), (me == 2).then_some(2))
            .map_err(held)?;
        containers.forget(Dot::own(counter));
    }
    let witness = peers.get_mut(1).ok_or("a member")?.containers()?;
    let shown = witness.read().map_err(held)?;
    let (refolded, _) = witness.refolded().map_err(held)?;
    let counts = audit(
        name,
        std::slice::from_ref(&shown),
        &effects,
        &|_, _| false,
        None,
    );
    Ok(json!({
        "held": "offline",
        "kind": name,
        "shown": format!("{shown:?}"),
        "refolded": format!("{refolded:?}"),
        "sameAsRefold": shown == refolded,
        "audit": counts,
    }))
}

/// [`late_row`] and [`window_row`] for each kind.
pub(super) fn late(red: &mut Vec<String>) -> Out<()> {
    for name in KINDS {
        let line = late_row(name)?;
        println!("{line}");
        if line["sameAsRefold"] != json!(true) || line["audit"] != json!([0, 0, 0, 0]) {
            red.push(format!(
                "late {name}: {} against {}",
                line["shown"], line["refolded"]
            ));
        }
    }
    for name in KINDS {
        let line = offline_row(name)?;
        println!("{line}");
        if line["sameAsRefold"] != json!(true) || line["audit"] != json!([0, 0, 0, 0]) {
            red.push(format!(
                "offline {name}: {} against {}",
                line["shown"], line["refolded"]
            ));
        }
    }
    for name in ["list", "tree"] {
        let line = window_row(name)?;
        println!("{line}");
        for key in [
            "windowAsWritten",
            "windowSameAsRefold",
            "afterAsWritten",
            "afterSameAsRefold",
        ] {
            if line[key] != json!(true) {
                red.push(format!(
                    "window {name}: {key}: the read after the jump showed {}, after the forget {}; written {}",
                    line["window"], line["after"], line["expected"]
                ));
            }
        }
    }
    Ok(())
}

/// Two names the retired key joined: `labeled` hashed a name's bytes, its length first, to 64 bits,
/// and these two hash alike.
const JOINED: [&str; 2] = ["WGd0qZkqysH", "WHp8ZPHBeYE"];

/// The key a name had before [`sequence::chunk::fold::Doc::Name`] held the name itself.
fn retired(name: &str) -> u64 {
    use std::hash::Hasher;
    let mut hasher = rustc_hash::FxHasher::default();
    let mut bytes = vec![u8::try_from(name.len()).unwrap_or(u8::MAX)];
    bytes.extend_from_slice(name.as_bytes());
    hasher.write(&bytes);
    hasher.finish()
}

/// docs/spec/sync/peers.yaml, Released: member 1 holds an own record that puts one name of a map
/// and member 0's record, placed, that puts a second name which the retired key joined to the
/// first; member 2's record, which member 1 never placed, puts that second name after it. The
/// deployment lands both, so the head holds member 2's entry there and no pending record of
/// member 1's touched the name, so its view must show the head's entry, as a fold of every record
/// does.
fn collided(name: &str) -> Out<Json> {
    let kind = kind_of("map");
    let members = 3usize;
    let mut peers = Vec::with_capacity(members);
    for me in 0..members {
        let mut field = Field::seed(&kind, None).map_err(held)?;
        field.name(Some(u32::try_from(me).map_err(|_| "member")?));
        peers.push(Member {
            field,
            stamp: 0,
            placed: vec![0; members],
            inbox: Vec::new(),
            answered: vec![false; members],
        });
    }
    let mut hosted = Hosted::new(peers.first_mut().ok_or("a member")?.containers()?);
    let put = |member: &mut Member, key: &str, value: i64| -> Out<i64> {
        let mut object = Object::new();
        object.insert(key, Value::Int64(value));
        let version = member.field.sequence();
        member
            .field
            .write(&Value::Object(object), version, 0, Mutation::default())
            .map_err(held)?
            .ok_or_else(|| "a record".to_owned())
    };
    let (own, other) = if name == "first" {
        (JOINED[0], JOINED[1])
    } else {
        (JOINED[1], JOINED[0])
    };
    let mut pushed = Vec::new();
    let mut frames = Vec::new();
    for (who, stamp) in [(0usize, 1u64), (2, 2)] {
        let member = peers.get_mut(who).ok_or("a member")?;
        let at = u32::try_from(who).map_err(|_| "member")?;
        member.field.frame_as(PRINCIPAL, Some(writer(who)), stamp);
        let counter = put(member, other, i64::from(at) + 1)?;
        let rows = member
            .field
            .framed(counter, at)
            .map_err(held)?
            .ok_or("rows")?;
        member
            .field
            .mint(usize::MAX, writer(who), storage::held::Pair::default())
            .map_err(held)?;
        let sent = member.containers()?.send(1);
        let (counter, mut edits) = sent.into_iter().next().ok_or("a sent record")?;
        for place in 0..3u32 {
            reindexed(&mut edits, place, place);
        }
        pushed.push(Pushed {
            author: at,
            counter,
            seq: 0,
            stamp: 0,
            edits,
        });
        frames.push((who, counter, stamp, rows));
    }
    let witness = peers.get_mut(1).ok_or("a member")?;
    put(witness, own, 1)?;
    if let Some((who, counter, stamp, rows)) = frames.first() {
        let at = u32::try_from(*who).map_err(|_| "member")?;
        witness
            .field
            .place((at, writer(*who)), *counter, *stamp, 1, rows, PRINCIPAL)
            .map_err(held)?;
        witness.field.decide(at, None).map_err(held)?;
    }
    let indexed: BTreeSet<u32> = BTreeSet::from([0, 2]);
    let batch: Vec<&Pushed> = pushed.iter().collect();
    land(&mut peers, &mut hosted, &batch, &indexed, &[], false, false)?;
    let witness = peers.get_mut(1).ok_or("a member")?;
    let shown = witness.field.read().map_err(held)?;
    let (mut opened, _) = reopened(
        witness.containers()?,
        kind_of("map"),
        &format!("collided-{name}"),
    )?;
    let refolded = opened.read().map_err(held)?;
    Ok(json!({
        "held": "collided",
        "own": own,
        "landed": other,
        "joined": retired(own) == retired(other),
        "shown": format!("{shown:?}"),
        "refolded": format!("{refolded:?}"),
        "sameAsRefold": shown == refolded,
    }))
}

/// [`collided`] with each of the two names the member's own.
pub(super) fn collide(red: &mut Vec<String>) -> Out<()> {
    for name in ["first", "second"] {
        let line = collided(name)?;
        println!("{line}");
        if line["joined"] != json!(true) {
            red.push(format!(
                "collide {name}: the names are not joined by the retired key"
            ));
        }
        if line["sameAsRefold"] != json!(true) {
            red.push(format!(
                "collide {name}: {} against {}",
                line["shown"], line["refolded"]
            ));
        }
    }
    Ok(())
}

/// docs/spec/principles.yaml, Cost: one parent node of a tree, and `records` own records that each
/// add a child under it, so each reads the parent's entry. The deployment lands them one by one,
/// and a landing looks for the first pending reader of what it touched: the most readers one such
/// lookup looks at must not grow with the pending records that read the parent.
fn hot(records: usize) -> Out<Json> {
    let kind = kind_of("tree");
    let mut field = Field::seed(&kind, None).map_err(held)?;
    field.name(Some(0));
    let mut hosted = Hosted::new(field.containers_mut().ok_or("a kind")?);
    let node = |v: i64, children: Vec<Value>| {
        let mut node = Object::with_capacity(2);
        node.insert("children", Value::Array(children));
        node.insert("v", Value::Int64(v));
        Value::Object(node)
    };
    let write = |field: &mut Field, children: &[Value]| -> Out<()> {
        let version = field.sequence();
        field
            .write(
                &written_as("tree", Value::Array(vec![node(0, children.to_vec())])),
                version,
                0,
                Mutation::default(),
            )
            .map_err(held)?
            .ok_or("a record")?;
        Ok(())
    };
    let mut children = Vec::with_capacity(records);
    write(&mut field, &children)?;
    for v in 1..=i64::try_from(records).map_err(|_| "records")? {
        children.push(node(v, Vec::new()));
        write(&mut field, &children)?;
    }
    field
        .mint(usize::MAX, writer(0), storage::held::Pair::default())
        .map_err(held)?;
    let mut peers = vec![Member {
        field,
        stamp: 0,
        placed: vec![0],
        inbox: Vec::new(),
        answered: vec![false],
    }];
    let indexed: BTreeSet<u32> = BTreeSet::from([0]);
    let mut landings = 0u64;
    loop {
        let mut sent = peers.first_mut().ok_or("a member")?.containers()?.send(1);
        let Some((counter, mut edits)) = sent.pop() else {
            break;
        };
        reindexed(&mut edits, 0, 0);
        let pushed = Pushed {
            author: 0,
            counter,
            seq: 0,
            stamp: 0,
            edits,
        };
        land(
            &mut peers,
            &mut hosted,
            &[&pushed],
            &indexed,
            &[],
            false,
            false,
        )?;
        landings += 1;
    }
    let member = peers.first_mut().ok_or("a member")?;
    let widest = member.containers()?.folds.widest;
    let view = shaped("tree", &member.field.read().map_err(held)?);
    let shown = match &view {
        Value::Array(roots) => match roots.first() {
            Some(Value::Object(root)) => match root.get("children") {
                Some(Value::Array(children)) => children.len(),
                _ => 0,
            },
            _ => 0,
        },
        _ => 0,
    };
    Ok(json!({
        "held": "hot",
        "records": records,
        "landings": landings,
        "widest": widest,
        "children": shown,
    }))
}

/// [`hot`] at N and 10N records: the most readers one lookup looks at a check within [`GROWTH`] of
/// N's at 10N.
pub(super) fn hotted(red: &mut Vec<String>) -> Out<()> {
    let mut first: Option<f64> = None;
    for records in [20, 200] {
        let line = hot(records)?;
        println!("{line}");
        if line["children"] != json!(records) {
            red.push(format!(
                "hot {records}: {} children shown",
                line["children"]
            ));
        }
        let widest = line["widest"].as_f64().unwrap_or(f64::NAN);
        match first {
            None => first = Some(widest),
            Some(small) if widest.is_nan() || widest > small * GROWTH => red.push(format!(
                "hot {records}: one lookup looked at {widest} readers against {small} at a tenth of the records"
            )),
            Some(_) => {}
        }
    }
    Ok(())
}
