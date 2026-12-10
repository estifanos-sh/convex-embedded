//! `chunk held session` (docs/spec/sync/peers.yaml, Placed, Released): a session's members each
//! hold one field of a kind, a member's place naming its writer. A member writes a record over its
//! own view, keyed as it is written, and every other member places the record's rows as its frame
//! carries them. Frames reach each member causally (an author's in order, each after every frame
//! its author had placed) but in a random order among authors, a tenth held back a while, so many
//! are placed below a record already folded. Then the deployment lands round by round, each member
//! pushing its own records up to the first that waits, member 1's records no other member's saw
//! refused. What each member's view shows at each step is the held trace's
//! (`chunk held trace`, `lean/Oracle/Held.lean`, every kind and mix), which also counts its
//! landings' cost at four members; these rows count it at eight, or at the members named.
//!
//! Counted: the bytes of a record's rows as a frame carries them, the bytes a placement
//! allocates, and the records a release or a landing folds again, an own record's beside a placed
//! one's, at N and 10N records. A release folds again only the pending records that read what it
//! replaced, and a landing only those that read what it changed, so each count per record at 10N
//! is within [`GROWTH`] of its count at N (docs/spec/principles.yaml, Cost). Beside the counts, a
//! row holds that every frame was placed and every record landed, that a reopen reads the view and
//! the placed records it stored, and that a list's and a tree's views, after every landing at N
//! and every fourth at 10N (after the jump, the own release and the placed release), are a fold of
//! every pending record again over the head, and their trees' index entries (parents, heights)
//! that fold's (docs/spec/fields/log.yaml, Itemized).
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

use remote::held::{Admission, Chunks, Fields, Held, Named, Next, Page, Status, Transition};
use sequence::chunk::fold::Edited;
use sequence::chunk::key::Tie;
use sequence::chunk::rank::Rank;
use sequence::{Kind, Writer};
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

/// A harness frame's session chain: the one its author's place and record counter name, which
/// every end ranks it by, whatever writer a rotation pushes it under
/// (docs/spec/sync/peers.yaml, Chain).
pub(super) fn chained(place: u32, counter: i64) -> [u8; sequence::chunk::rank::CHAIN] {
    let mut chain = [0; sequence::chunk::rank::CHAIN];
    let bytes = place
        .to_be_bytes()
        .into_iter()
        .chain(counter.to_be_bytes().into_iter().skip(4));
    for (into, byte) in chain.iter_mut().zip(bytes) {
        *into = byte;
    }
    chain
}

/// What a count per release may grow by from N to 10N records: a linear total is flat per
/// release, a quadratic one grows tenfold.
const GROWTH: f64 = 1.5;

/// How much a first send's count may grow from 100 records pending to 1,000.
const SENT: f64 = 2.0;

const KINDS: [&str; 6] = ["set", "count", "map", "list", "tree", "text"];

#[expect(
    clippy::needless_pass_by_value,
    reason = "a harness: every store error becomes its report"
)]
pub(super) fn held(error: storage::StorageError) -> String {
    error.to_string()
}

pub(super) fn kind_of(name: &str) -> Kind {
    match name {
        "list" => Kind::List(Box::new(Kind::Value)),
        "tree" => Kind::Tree(Box::new(Kind::Map(Vec::new()))),
        "map" => Kind::Map(Vec::new()),
        "set" => Kind::Set,
        "text" => Kind::Text,
        _ => Kind::Count,
    }
}

/// A member's field of the kind `name`: a text's is the containers a peer's keystroke frame
/// places into, which the deployment's chunks fold, not the device's own keyed chars.
pub(super) fn opened(name: &str, kind: &Kind) -> Out<Field> {
    if name == "text" {
        return Ok(Field::Kinds(Box::new(
            Containers::empty(kind.clone()).map_err(held)?,
        )));
    }
    Field::seed(kind, None, "").map_err(held)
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
    /// The writer this member writes as, whose tie its frames and its held index name.
    pub(super) writer: Writer,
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
fn author(name: &str, field: &mut Field, random: &mut Random, unique: u32) -> Out<Option<i64>> {
    let view = shaped(name, &field.read().map_err(held)?);
    let written = match (name, view) {
        ("text", Value::String(text)) => {
            let mut chars: Vec<char> = text.chars().collect();
            if !chars.is_empty() && random.below(5) == 0 {
                chars.remove(random.below(chars.len()));
            } else {
                let typed = char::from_u32(0x1_0000 + unique).ok_or("a char")?;
                chars.insert(random.below(chars.len() + 1), typed);
            }
            Value::String(chars.into_iter().collect())
        }
        ("text", _) => Value::String(
            char::from_u32(0x1_0000 + unique)
                .ok_or("a char")?
                .to_string(),
        ),
        ("count", Value::Float64(sum)) => {
            let delta = i64::try_from(random.below(5) + 1).unwrap_or(1);
            Value::Float64(sum + delta as f64)
        }
        ("count", _) => Value::Float64(1.0),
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
        ("tree", Value::Array(mut roots)) => {
            if !roots.is_empty() && random.below(5) == 0 {
                let at = random.below(roots.len());
                if let Some(Value::Object(fields)) = roots.get_mut(at)
                    && let Some(Value::Array(children)) = fields.get_mut("children")
                    && !children.is_empty()
                {
                    children.remove(random.below(children.len()));
                } else {
                    roots.remove(at);
                }
            } else {
                let mut node = Object::with_capacity(2);
                node.insert("children", Value::Array(Vec::new()));
                node.insert("v", Value::Int64(i64::from(unique)));
                let place = random.below(roots.len() + 1);
                let nested = random.below(2) == 0;
                match roots.get_mut(place) {
                    Some(Value::Object(fields)) if nested => {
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
                values.remove(random.below(values.len()));
            } else {
                let value = if name == "set" {
                    Value::String(format!("m{unique}"))
                } else {
                    Value::Int64(i64::from(unique))
                };
                let at = random.below(values.len() + 1);
                values.insert(at, value);
            }
            Value::Array(values)
        }
        (_, _) => {
            if name == "set" {
                Value::Array(vec![Value::String(format!("m{unique}"))])
            } else {
                Value::Array(vec![Value::Int64(i64::from(unique))])
            }
        }
    };
    let version = field.sequence();
    field
        .write(
            &written_as(name, written),
            version,
            (0, Mutation::default()),
            &mut || Ok(true),
        )
        .map_err(held)
}

/// The placed records `containers` holds as a reopen must read them back, ordered by dot: the
/// map is hashed, so its own order depends on what it held before.
fn placed(containers: &Containers) -> Vec<(Dot, u64, bool, u64, &[Edited])> {
    let mut placed: Vec<_> = containers
        .foreign
        .iter()
        .map(|(dot, record)| {
            (
                *dot,
                record.sequence,
                record.hidden,
                record.stamp,
                record.edits.as_slice(),
            )
        })
        .collect();
    placed.sort_unstable_by_key(|(dot, ..)| *dot);
    placed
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
    let mut opened = Containers::open(kind, &stored, PRINCIPAL).map_err(held)?;
    opened.name(session).map_err(held)?;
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
        let mut opened = Containers::open(kind.clone(), &stored, PRINCIPAL).map_err(held)?;
        opened.name(session).map_err(held)?;
        store.close().map_err(held)?;
        both.push(opened);
    }
    std::fs::remove_dir_all(&dir).ok();
    let after = both.pop().ok_or("a reopen")?;
    let before = both.pop().ok_or("a reopen")?;
    Ok((before, after))
}

/// Every member's view, and how many distinct views they hold.
/// Places every frame in each member's inbox that is ready: its author's next, after every
/// frame its author had placed; `drain` holds none back.
fn deliver(
    peers: &mut [Member],
    sent: &[Vec<Sent>],
    held_back: &mut BTreeMap<(usize, usize, usize), usize>,
    random: &mut Random,
    drain: bool,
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
                            (
                                frame.stamp,
                                u64::try_from(seq + 1).unwrap_or(0),
                                u64::try_from(seq).unwrap_or(0),
                                chained(author_place, frame.counter),
                            ),
                            &frame.rows,
                            PRINCIPAL,
                        )
                        .map_err(held)
                });
                if placed?.is_none() {
                    counts.unplaced += 1;
                }
                if let Some(answered) = member.answered.get_mut(author)
                    && !*answered
                {
                    counts.held_out += 1;
                    if drain || random.below(3) == 0 {
                        member
                            .field
                            .decide(author_place, writer(author), None)
                            .map_err(held)?;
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
    /// The stamp and writer of the frame that carried it, none for a record no frame did.
    pub(super) framed: Option<(u64, Writer)>,
    pub(super) edits: Vec<Edited>,
}

/// What one landing did on each member: the records the landing itself folded again (the jump,
/// and every record a newly indexed member's records name), then those an own release, a placed
/// release and an own refusal folded again, by the records each released or refused.
#[derive(Default)]
pub(super) struct Released {
    pub(super) landed: u64,
    pub(super) own: u64,
    pub(super) placed: u64,
    pub(super) landing_refolds: u64,
    pub(super) own_refolds: u64,
    pub(super) placed_refolds: u64,
    pub(super) refusals: u64,
    pub(super) refusal_refolds: u64,
    pub(super) checks: u64,
    pub(super) diverged: u64,
    pub(super) entries_apart: u64,
    pub(super) decoded: u64,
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
/// and every other member retracts unfolded.
pub(super) fn land(
    peers: &mut [Member],
    hosted: &mut Hosted,
    batch: &[&Pushed],
    indexed: &BTreeSet<u32>,
    refused: &[&Pushed],
    check: bool,
) -> Out<Released> {
    let records: Vec<(u32, i64, Vec<Edited>)> = batch
        .iter()
        .map(|pushed| (pushed.author, pushed.counter, pushed.edits.clone()))
        .collect();
    let ranks: Vec<Option<Rank>> = batch
        .iter()
        .map(|pushed| {
            let (stamp, _) = pushed.framed?;
            Some(Rank::new(
                PRINCIPAL,
                stamp,
                chained(pushed.author, pushed.counter),
            ))
        })
        .collect();
    let answered = hosted.answered;
    let heads = hosted.framed(&records, &ranks)?;
    let mut released = Released {
        decoded: (hosted.answered - answered) * peers.len() as u64,
        ..Released::default()
    };
    let ties: Vec<Tie> = peers.iter().map(|member| member.writer.tie()).collect();
    for (me, member) in peers.iter_mut().enumerate() {
        let me = u32::try_from(me).map_err(|_| "member")?;
        let containers = member.containers()?;
        containers.freshen().map_err(held)?;
        let before = containers.folds.records;
        for place in indexed.iter().filter(|place| **place != me) {
            let tie = ties
                .get(usize::try_from(*place).map_err(|_| "member")?)
                .ok_or("a member")?;
            containers.index(*place, *tie, *place).map_err(held)?;
        }
        containers
            .jump(
                super::heldkinds::decoded(&heads)?,
                indexed.contains(&me).then_some(me),
            )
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
        for pushed in refused.iter().filter(|pushed| pushed.author != me) {
            containers.forget(Dot::member(pushed.author, pushed.counter));
            released.placed += 1;
        }
        containers.freshen().map_err(held)?;
        released.placed_refolds += containers.folds.records - before;
        if check {
            checked(containers, "placed release", me, &mut released)?;
        }
        let before = containers.folds.records;
        for pushed in refused.iter().filter(|pushed| pushed.author == me) {
            member.field.refuse(&[pushed.counter]).map_err(held)?;
            released.refusals += 1;
        }
        let containers = member.containers()?;
        containers.freshen().map_err(held)?;
        released.refusal_refolds += containers.folds.records - before;
        if check && refused.iter().any(|pushed| pushed.author == me) {
            checked(containers, "refusal", me, &mut released)?;
        }
    }
    released.landed = batch.len() as u64;
    Ok(released)
}

fn row(name: &str, members: usize, records: usize, start: u32) -> Out<Json> {
    let mut random = Random::new(start);
    let checked_every = match (name, records) {
        ("text", _) => 0,
        (_, ..=1000) => 1,
        _ => 4,
    };
    let kind = kind_of(name);
    let mut peers = Vec::with_capacity(members);
    for me in 0..members {
        let mut field = opened(name, &kind)?;
        field
            .name(Some(u32::try_from(me).map_err(|_| "member")?))
            .map_err(held)?;
        peers.push(Member {
            field,
            writer: writer(me),
            stamp: 0,
            placed: vec![0; members],
            inbox: Vec::new(),
            answered: vec![false; members],
        });
    }
    let mut hosted = Hosted::new(peers.first_mut().ok_or("a member")?.containers()?);
    let mut sent: Vec<Vec<Sent>> = (0..members).map(|_| Vec::new()).collect();
    let mut held_back = BTreeMap::new();
    let (mut row_bytes, mut ops) = (0usize, 0usize);
    let mut counts = Counts::default();
    for index in 0..records {
        let me = random.below(members);
        let unique = u32::try_from(index + 1).map_err(|_| "records")?;
        let member = peers.get_mut(me).ok_or("a member")?;
        let stamp = member.stamp + 1;
        member.field.frame_as(PRINCIPAL, Some(writer(me)), stamp);
        member.field.write_as(writer(me)).map_err(held)?;
        let counter = author(name, &mut member.field, &mut random, unique)?;
        if let Some(counter) = counter {
            member.stamp = stamp;
            let place = u32::try_from(me).map_err(|_| "member")?;
            let rows = member
                .field
                .framed(counter, place)
                .map_err(held)?
                .ok_or("a written record is not keyed")?;
            member
                .field
                .chained(&[counter], chained(place, counter))
                .map_err(held)?;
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
            &mut counts,
        )?;
    }
    deliver(
        &mut peers,
        &sent,
        &mut held_back,
        &mut random,
        true,
        &mut counts,
    )?;
    for (me, member) in peers.iter_mut().enumerate() {
        for (author, answered) in member.answered.iter_mut().enumerate() {
            if author != me && !*answered {
                *answered = true;
                let place = u32::try_from(author).map_err(|_| "member")?;
                member
                    .field
                    .decide(place, writer(author), None)
                    .map_err(held)?;
            }
        }
    }
    let mut placing_checks = Released::default();
    if checked_every > 0 {
        for (me, member) in peers.iter_mut().enumerate() {
            let me = u32::try_from(me).map_err(|_| "member")?;
            checked(member.containers()?, "placed", me, &mut placing_checks)?;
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
    let witness = peers.get_mut(1).ok_or("a member")?.containers()?;
    let (mut opened, stored_bytes) = reopened(
        witness,
        kind_of(name),
        &format!("{name}-{members}-{records}"),
    )?;
    let reopened_same = [
        opened.read().map_err(held)? == witness.read().map_err(held)?,
        placed(&opened) == placed(witness),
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
                .filter(|(_, record)| record.stage.phase() != Phase::Sent)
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
            let pushed = member.containers()?.send(take);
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
                    framed: frames.get(seq).map(|frame| (frame.stamp, writer(me))),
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
        let folding: Vec<&Pushed> = folding.iter().collect();
        let refusing_refs: Vec<&Pushed> = refusing.iter().collect();
        let landed = land(
            &mut peers,
            &mut hosted,
            &folding,
            &indexed,
            &refusing_refs,
            checked_every > 0 && round % checked_every == 0,
        )?;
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
    let (kept_drops, kept_bytes) = hosted.kept()?;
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
    let landed_work = json!({
        "checks": sum(&|each| each.checks) + placing_checks.checks,
        "diverged": sum(&|each| each.diverged) + placing_checks.diverged,
        "entriesApart": sum(&|each| each.entries_apart) + placing_checks.entries_apart,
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
        "rounds": landings.len(),
        "roundsWaited": waited,
        "stuck": stuck,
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
        "refolds/refusal": per(sum(&|each| each.refusal_refolds), sum(&|each| each.refusals)),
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
    /// record to the fresh writer under another counter: the retired writer's status names the
    /// fresh one once it is admitted, before the fold (docs/spec/sync/peers.yaml, Moved).
    RotatedAfterFrame,
    /// As `RotatedAfterFrame`, the fresh writer's push folded before any status named it: the
    /// first answer naming the fresh writer comes with the chunks carrying its fold.
    MovedLate,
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
    const ALL: [Self; 8] = [
        Self::Folded,
        Self::Refused,
        Self::RotatedBeforeFrame,
        Self::RotatedAfterFrame,
        Self::MovedLate,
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
            Self::MovedLate => "rotated after the frame, its push folded before the move",
            Self::FoldedBeforeFrame => "folded before the frame, status answered",
            Self::FoldedBeforeFrameUnanswered => "folded before the frame, status unanswered",
            Self::NamedByChunks => "folded, its writer's index named by the chunks",
        }
    }

    const fn moved(self) -> bool {
        matches!(self, Self::RotatedAfterFrame | Self::MovedLate)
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
    let mut author = Field::seed(&kind, None, "").map_err(held)?;
    author.name(Some(0)).map_err(held)?;
    author.frame_as(PRINCIPAL, Some(writer(0)), 1);
    author.write_as(writer(0)).map_err(held)?;
    let mut random = Random::new(7);
    let counter = self::author(name, &mut author, &mut random, 1)?;
    let counter = counter.ok_or("a record")?;
    let rows = author
        .framed(counter, 0)
        .map_err(held)?
        .ok_or("a framed record")?;
    author
        .chained(&[counter], chained(0, counter))
        .map_err(held)?;
    let shown_by_author = author.read().map_err(held)?;
    let (retired, fresh) = (writer(0), writer(2));
    let (framed, record) = if case == Case::RotatedBeforeFrame {
        (fresh, 0)
    } else {
        (retired, 5)
    };
    let (pusher, pushed_record) = match case {
        Case::RotatedBeforeFrame | Case::RotatedAfterFrame | Case::MovedLate => (fresh, 0),
        _ => (retired, 5),
    };
    let mut scratch = Field::seed(&kind, None, "").map_err(held)?;
    scratch.name(Some(1)).map_err(held)?;
    scratch.decide(0, framed, None).map_err(held)?;
    scratch
        .place(
            (0, framed),
            counter,
            (1, record + 1, record, chained(0, counter)),
            &rows,
            PRINCIPAL,
        )
        .map_err(held)?;
    let placed_record = scratch
        .containers_mut()
        .ok_or("a kind")?
        .foreign
        .values()
        .next()
        .map(|record| record.edits.clone())
        .ok_or("a placed record")?;
    let mut field = Field::seed(&kind, None, "").map_err(held)?;
    field.name(Some(1)).map_err(held)?;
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
                own: None,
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
            field.index(0, framed, pusher_index).map_err(held)?;
            field.decide(0, framed, Some(pushed_record)).map_err(held)?;
        }
        shown.push(read(&mut fields)?);
    }
    let placed = fields
        .get_mut(NAME)
        .ok_or("a field")?
        .place(
            (0, framed),
            counter,
            (1, record + 1, record, chained(0, counter)),
            &rows,
            PRINCIPAL,
        )
        .map_err(held)?;
    if let Some(dot) = placed {
        device.placed(vec![PlacedHeld {
            field: NAME.to_owned(),
            author: 0,
            dot,
            writer: framed,
            record,
            frame: record + 1,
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
                            sealed: false,
                            ready: Some(pushed_record),
                            index: Some(pusher_index),
                            next: None,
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
    let placed = placed.is_some();
    if case.folded_first() {
        if placed {
            answer(
                &mut fields,
                &mut device,
                &hosted,
                None,
                Admission {
                    sealed: false,
                    ready: Some(pushed_record),
                    index: Some(pusher_index),
                    next: None,
                },
                false,
            )?;
            shown.push(read(&mut fields)?);
        }
    } else {
        let retired_ready = case.moved().then_some(record - 1);
        let next = |status: Option<Status>, ready: u64, index: Option<u32>| Next {
            writer: fresh,
            from: record,
            status,
            ready: Some(ready),
            index,
        };
        answer(
            &mut fields,
            &mut device,
            &hosted,
            None,
            Admission {
                sealed: false,
                ready: retired_ready,
                index: None,
                next: None,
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
            Admission {
                sealed: false,
                ready: retired_ready,
                index: None,
                next: (case == Case::RotatedAfterFrame).then(|| {
                    next(
                        Some(Status {
                            counter,
                            through: None,
                        }),
                        pushed_record,
                        None,
                    )
                }),
            },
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
            sealed: false,
            ready: decided.or(Some(4)),
            index,
            next: case
                .moved()
                .then(|| next(None, pushed_record, Some(pusher_index))),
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

/// docs/spec/sync/peers.yaml, Indexed, Released: member 1 holds member 0's placed `+1` of a
/// count, its writer already indexed by a status that showed it unfolded, then pushes its own
/// `+1`, and the deployment folds both in that push. The call names member 0's writer, so its
/// answer's chunks carry that writer's status and land the fold in the transition that releases
/// the placed record: the member shows 1 then 2, never 3, and nothing stays pending. Naming only
/// unindexed writers left the placed record over the chunks that hold it, 3 until a later status.
fn pushed(indexed: bool) -> Out<Json> {
    const NAME: &str = "f";
    const OWN: u32 = 1;
    let kind = Kind::Count;
    let mut author = Field::seed(&kind, None, "").map_err(held)?;
    author.name(Some(0)).map_err(held)?;
    author.frame_as(PRINCIPAL, Some(writer(0)), 1);
    author.write_as(writer(0)).map_err(held)?;
    let mut random = Random::new(7);
    let counter = self::author("count", &mut author, &mut random, 1)?.ok_or("a record")?;
    let rows = author
        .framed(counter, 0)
        .map_err(held)?
        .ok_or("a framed record")?;
    let mut scratch = Field::seed(&kind, None, "").map_err(held)?;
    scratch.name(Some(1)).map_err(held)?;
    scratch.decide(0, writer(0), None).map_err(held)?;
    scratch
        .place(
            (0, writer(0)),
            counter,
            (1, 6, 5, chained(0, counter)),
            &rows,
            PRINCIPAL,
        )
        .map_err(held)?;
    let placed_record = scratch
        .containers_mut()
        .ok_or("a kind")?
        .foreign
        .values()
        .next()
        .map(|record| record.edits.clone())
        .ok_or("a placed record")?;
    let mut field = Field::seed(&kind, None, "").map_err(held)?;
    field.name(Some(1)).map_err(held)?;
    let mut hosted = Hosted::new(field.containers_mut().ok_or("a kind")?);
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
                own: None,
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
    let placed = fields
        .get_mut(NAME)
        .ok_or("a field")?
        .place(
            (0, writer(0)),
            counter,
            (1, 6, 5, chained(0, counter)),
            &rows,
            PRINCIPAL,
        )
        .map_err(held)?;
    if let Some(dot) = placed {
        device.placed(vec![PlacedHeld {
            field: NAME.to_owned(),
            author: 0,
            dot,
            writer: writer(0),
            record: 5,
            frame: 6,
        }]);
    }
    let unfolded = Transition {
        ts: 2,
        status: vec![(
            writer(0),
            NAME.to_owned(),
            Some(Status {
                counter,
                through: None,
            }),
            Admission {
                sealed: false,
                ready: Some(4),
                index: indexed.then_some(0),
                next: None,
            },
        )],
        ..Transition::default()
    };
    device
        .transition(&mut fields, unfolded)
        .map_err(|e| e.to_string())?;
    let mut shown = vec![read(&mut fields)?];
    let containers = fields
        .get_mut(NAME)
        .and_then(Field::containers_mut)
        .ok_or("a count")?;
    let version = containers.sequence;
    let own = containers
        .write(&Value::Float64(2.0), version, 0, Mutation::default())
        .map_err(held)?
        .ok_or("an own record")?;
    device.author(NAME, own, 1);
    let call = device
        .send(&mut fields)
        .map_err(|e| e.to_string())?
        .ok_or("a call")?;
    shown.push(read(&mut fields)?);
    let mut records = vec![(0, counter, placed_record)];
    records.extend(
        call.records
            .iter()
            .map(|(_, counter, edits)| (OWN, *counter, edits.clone())),
    );
    hosted.fold(&records)?;
    let mut chunks = answered(&hosted, None, 3)?;
    if let Chunks::Started {
        writer: asked,
        members,
        ..
    } = &mut chunks
    {
        *asked = writer(1);
        members.extend(call.members.iter().map(|member| Named {
            writer: value::Hex::encode(&member.0),
            status: None,
            admission: Admission {
                sealed: false,
                ready: Some(5),
                index: Some(0),
                next: None,
            },
        }));
    }
    device
        .answer(
            &mut fields,
            remote::held::Answer::Ran {
                ts: 3,
                verdicts: vec![remote::held::Verdict::Applied],
                chunks: vec![(NAME.to_owned(), chunks)],
            },
        )
        .map_err(|e| e.to_string())?;
    shown.push(read(&mut fields)?);
    let pending = fields.get(NAME).is_some_and(Field::pending)
        || fields
            .get_mut(NAME)
            .and_then(Field::containers_mut)
            .is_some_and(|containers| !containers.foreign.is_empty());
    let doubled = shown
        .iter()
        .filter(|view| **view != Value::Float64(1.0) && **view != Value::Float64(2.0))
        .count();
    Ok(json!({
        "held": "pushed release",
        "kind": "count",
        "indexed": indexed,
        "named": call.members.contains(&writer(0)),
        "shown": shown.iter().map(|view| format!("{view:?}")).collect::<Vec<_>>(),
        "doubleRenders": doubled,
        "wrongAfter": usize::from(shown.last() != Some(&Value::Float64(2.0))),
        "pendingAfter": pending,
    }))
}

/// What a session row got wrong: work left over, a reopen that reads another view, and a view
/// or an index entry apart from a fold of every record again.
fn wrongs(line: &Json) -> Vec<String> {
    let mut wrong = Vec::new();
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
    if line["reopenedSame"] != json!([true, true, true]) {
        wrong.push("a reopen reads another view or other placed records".to_owned());
    }
    if line["refolds/placedRelease"].as_f64() > line["refolds/ownRelease"].as_f64() {
        wrong.push("a placed release folds more than an own one".to_owned());
    }
    wrong
}

/// docs/spec/sync/peers.yaml, Chain, Stamp: `records` own records written offline into one
/// field, each under its queuing commit's stamp, then sent in counter order, each first send
/// giving the record its chain and a stamp past every commit's: the records each first send folds
/// again and what it allocates, at the records pending above it.
pub(super) fn sends(name: &str, records: usize) -> Out<Json> {
    let kind = kind_of(name);
    let mut field = opened(name, &kind)?;
    field.name(Some(0)).map_err(held)?;
    let mut random = Random::new(23);
    let mut counters = Vec::with_capacity(records);
    for index in 0..records {
        let unique = u32::try_from(index + 1).map_err(|_| "records")?;
        field.frame_as(PRINCIPAL, Some(writer(0)), u64::from(unique));
        field.write_as(writer(0)).map_err(held)?;
        if let Some(counter) = author(name, &mut field, &mut random, unique)? {
            counters.push(counter);
        }
    }
    let folds = |field: &mut Field| -> Out<u64> {
        Ok(field.containers_mut().ok_or("a kind")?.folds.records)
    };
    let (mut chain_folds, mut chain_bytes, mut stamp_folds, mut stamp_bytes) = (0, 0, 0, 0);
    let late = u64::try_from(records).map_err(|_| "records")?;
    for (at, &counter) in counters.iter().enumerate() {
        let before = folds(&mut field)?;
        let (usage, done) = HEAP.measure(|| field.chained(&[counter], chained(0, counter)));
        done.map_err(held)?;
        let between = folds(&mut field)?;
        chain_folds += between - before;
        chain_bytes += usage.allocated;
        let stamp = late + 1 + u64::try_from(at).map_err(|_| "records")?;
        let (usage, done) = HEAP.measure(|| field.restamp(&[counter], stamp));
        done.map_err(held)?;
        stamp_folds += folds(&mut field)? - between;
        stamp_bytes += usage.allocated;
    }
    let sent = counters.len().max(1) as f64;
    let containers = field.containers_mut().ok_or("a kind")?;
    let (again, apart) = containers.refolded().map_err(held)?;
    let diverged = containers.read().map_err(held)? != again;
    Ok(json!({
        "table": "first sends",
        "kind": name,
        "records": counters.len(),
        "diverged": diverged,
        "entriesApart": apart,
        "chainFolds/send": chain_folds as f64 / sent,
        "chainBytes/send": chain_bytes as f64 / sent,
        "stampFolds/send": stamp_folds as f64 / sent,
        "stampBytes/send": stamp_bytes as f64 / sent,
    }))
}

/// The first-send gate over [`sends`]: each kind's sends at 100 and at 1,000 records pending, each
/// one's view a fold of every record again, and the records a send folds again and the bytes it
/// allocates at 1,000 within [`SENT`] of their count at 100 (docs/spec/principles.yaml, Cost): a
/// send folds again only the records that touched what the sent one touched.
pub(super) fn sent(only: Option<&str>, red: &mut Vec<String>) -> Out<()> {
    for name in KINDS {
        if only.is_some_and(|only| only != name) {
            continue;
        }
        let small = sends(name, 100)?;
        let large = sends(name, 1000)?;
        println!("{small}");
        println!("{large}");
        for line in [&small, &large] {
            if line["diverged"] != json!(false) || line["entriesApart"] != json!(0) {
                red.push(format!(
                    "{name} {}: the view is apart from a fold of every record again",
                    line["records"]
                ));
            }
        }
        for key in [
            "chainFolds/send",
            "stampFolds/send",
            "chainBytes/send",
            "stampBytes/send",
        ] {
            let (at_small, at_large) = (
                small[key].as_f64().unwrap_or(f64::NAN),
                large[key].as_f64().unwrap_or(f64::NAN),
            );
            if at_large.is_nan() || at_large > at_small.max(1.0) * SENT {
                red.push(format!(
                    "{name}: {key} {at_large} at 1,000 records against {at_small} at 100"
                ));
            }
        }
    }
    Ok(())
}

/// The refusal gate over [`frozen`]: a text of 1,000 chars with 100 and with 1,000 records
/// pending, each later refusal allocating at 1,000 within [`SENT`] of what it does at 100: the
/// records after it kept their images at the first, so it walks none of them again. The first
/// keeps one image of the text for each record after it, which grows with both, and is reported.
pub(super) fn froze(red: &mut Vec<String>) -> Out<()> {
    let small = frozen(100, 1000)?;
    let large = frozen(1000, 1000)?;
    println!("{small}");
    println!("{large}");
    let key = "laterBytes/refusal";
    let (at_small, at_large) = (
        small[key].as_f64().unwrap_or(f64::NAN),
        large[key].as_f64().unwrap_or(f64::NAN),
    );
    if at_large.is_nan() || at_large > at_small.max(1.0) * SENT {
        red.push(format!(
            "{key} {at_large} at 1,000 records against {at_small} at 100"
        ));
    }
    Ok(())
}

/// docs/spec/mutations/revisions.yaml, Shown: a text seeded `seed` chars long, then `records`
/// own one-char inserts at random places left pending, then the ten oldest refused in order, each
/// refusal keeping the image of every record after it: what the first refusal and each later one
/// allocate, at the records pending above them.
pub(super) fn frozen(records: usize, seed: usize) -> Out<Json> {
    let mut chars = storage::held::Chars::seed(&"a".repeat(seed)).map_err(held)?;
    let mut random = Random::new(31);
    let mut counters = Vec::with_capacity(records);
    for at in 0..records {
        let place = u64::try_from(random.below(seed + at + 1)).map_err(|_| "place")?;
        counters.push(chars.insert(place, "x").map_err(held)?);
    }
    let mut refusals = Vec::new();
    for &counter in counters.iter().take(10) {
        let (usage, refused) = HEAP.measure(|| chars.refuse(&[counter]));
        refused.map_err(held)?;
        refusals.push(usage.allocated);
    }
    let later = refusals.get(1..).unwrap_or_default();
    Ok(json!({
        "table": "text refusals",
        "records": records,
        "seed": seed,
        "firstBytes": refusals.first(),
        "laterBytes/refusal": later.iter().sum::<u64>() as f64 / later.len().max(1) as f64,
    }))
}

pub(super) fn run(
    red: &mut Vec<String>,
    only: Option<&str>,
    size: Option<usize>,
    count: Option<usize>,
    seed: Option<usize>,
) {
    let seed = seed.and_then(|seed| u32::try_from(seed).ok()).unwrap_or(17);
    for name in KINDS {
        if only.is_some_and(|only| only != name) {
            continue;
        }
        for members in size.map_or_else(|| vec![8], |size| vec![size]) {
            let mut first: Option<[(&str, f64); 8]> = None;
            for records in count.map_or_else(|| vec![1000, 10_000], |count| vec![count]) {
                let line = match row(name, members, records, seed) {
                    Ok(line) => line,
                    Err(error) => {
                        red.push(format!("session {name} {members}x{records}: {error}"));
                        continue;
                    }
                };
                println!("{line}");
                let mut wrong = wrongs(&line);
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
                if name == "text" && line["placeBytes/placement"].as_f64() > Some(1040.0) {
                    wrong.push(format!(
                        "H3: a peer's keystroke frame allocates {} bytes a placement, over 1.6 x 650",
                        line["placeBytes/placement"]
                    ));
                }
                if !wrong.is_empty() {
                    red.push(format!(
                        "session {name} {members}x{records}: {}",
                        wrong.join(", ")
                    ));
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
    let mut author = Field::seed(&kind, None, "").map_err(held)?;
    author.name(Some(0)).map_err(held)?;
    author.frame_as(PRINCIPAL, Some(writer(0)), 1);
    author.write_as(writer(0)).map_err(held)?;
    let mut random = Random::new(11);
    let counter = self::author(name, &mut author, &mut random, 1)?;
    let counter = counter.ok_or("a record")?;
    let rows = author
        .framed(counter, 0)
        .map_err(held)?
        .ok_or("a framed record")?;
    author
        .chained(&[counter], chained(0, counter))
        .map_err(held)?;
    let mut field = Field::seed(&kind, None, "").map_err(held)?;
    field.name(Some(1)).map_err(held)?;
    field.decide(0, writer(0), None).map_err(held)?;
    field
        .place(
            (0, writer(0)),
            counter,
            (1, 1, 0, chained(0, counter)),
            &rows,
            PRINCIPAL,
        )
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
        .write(
            &written_as(name, written),
            version,
            (0, Mutation::default()),
            &mut || Ok(true),
        )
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
        Field::seed(&kind, None, "")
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
                let mut observer = Field::seed(&kind, None, "").map_err(held)?;
                observer.name(Some(2)).map_err(held)?;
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
/// whole value, written against the version it saw, diffs against that base and must re-author
/// nothing of the record. The field
/// starts with a value, so every landing replaces chunks the head held.
fn written(name: &str, left: Left) -> Out<Json> {
    let kind = kind_of(name);
    let start = if name == "count" {
        Value::Float64(5.0)
    } else {
        Value::Array(vec![Value::Int64(9)])
    };
    let mut field = Field::seed(&kind, Some(&start), "").map_err(held)?;
    field.name(Some(1)).map_err(held)?;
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
            .write(&written, version, (0, Mutation::default()), &mut || {
                Ok(true)
            })
            .map_err(held)?
            .ok_or_else(|| "a record".to_owned())
    };
    let dot = if left == Left::OwnRefused {
        Dot::own(add(&mut field)?)
    } else {
        let mut by = Field::seed(&kind, Some(&start), "").map_err(held)?;
        by.name(Some(0)).map_err(held)?;
        by.frame_as(PRINCIPAL, Some(writer(0)), 1);
        by.write_as(writer(0)).map_err(held)?;
        let counter = add(&mut by)?;
        let rows = by
            .framed(counter, 0)
            .map_err(held)?
            .ok_or("a framed record")?;
        by.chained(&[counter], chained(0, counter)).map_err(held)?;
        field.decide(0, writer(0), None).map_err(held)?;
        field
            .place(
                (0, writer(0)),
                counter,
                (1, 6, 5, chained(0, counter)),
                &rows,
                PRINCIPAL,
            )
            .map_err(held)?;
        Dot::member(0, counter)
    };
    let version = field.sequence();
    let seen = field.read().map_err(held)?;
    field.ack(0, version).map_err(held)?;
    match left {
        Left::OwnRefused => field.refuse(&[dot.counter]).map_err(held)?,
        Left::PlacedRefused => field.forget(dot).map_err(held)?,
        Left::PlacedFolded => {
            // The seed's adopter holds the dictionary's first index (`Containers::seed`).
            field.index(0, writer(0), 1).map_err(held)?;
            let containers = field.containers_mut().ok_or("a kind")?;
            let edits = containers
                .foreign
                .get(&dot)
                .map(|record| record.edits.clone())
                .ok_or("a placed record")?;
            let heads = Hosted::new(containers).fold(&[(1, dot.counter, edits)])?;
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
    field
        .write(&written, version, (0, Mutation::default()), &mut || {
            Ok(true)
        })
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
            let line = written(name, left)?;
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
    for indexed in [false, true] {
        let line = pushed(indexed)?;
        println!("{line}");
        for key in ["doubleRenders", "wrongAfter"] {
            if line[key] != json!(0) {
                red.push(format!(
                    "pushed release indexed {indexed}: {key} {}",
                    line[key]
                ));
            }
        }
        if line["pendingAfter"] != json!(false) {
            red.push(format!("pushed release indexed {indexed}: still pending"));
        }
    }
    for name in ["count", "set", "map"] {
        for case in Case::ALL {
            let line = release(name, case)?;
            println!("{line}");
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
        let mut field = opened(name, &kind)?;
        field
            .name(Some(u32::try_from(me).map_err(|_| "member")?))
            .map_err(held)?;
        peers.push(Member {
            field,
            writer: writer(me),
            stamp: 0,
            placed: vec![0; members],
            inbox: Vec::new(),
            answered: vec![false; members],
        });
    }
    let mut hosted = Hosted::new(peers.first_mut().ok_or("a member")?.containers()?);
    let mut random = Random::new(3);
    let mut frames: BTreeMap<usize, (i64, u64, Vec<u8>)> = BTreeMap::new();
    for (who, stamp, unique) in [(0usize, 1u64, 1u32), (3, 2, 2), (2, 3, 3)] {
        let member = peers.get_mut(who).ok_or("a member")?;
        member.field.frame_as(PRINCIPAL, Some(writer(who)), stamp);
        member.field.write_as(writer(who)).map_err(held)?;
        let counter = author(name, &mut member.field, &mut random, unique)?.ok_or("a record")?;
        let rows = member
            .field
            .framed(counter, u32::try_from(who).map_err(|_| "member")?)
            .map_err(held)?
            .ok_or("rows")?;
        member
            .field
            .chained(
                &[counter],
                chained(u32::try_from(who).map_err(|_| "member")?, counter),
            )
            .map_err(held)?;
        frames.insert(who, (counter, stamp, rows));
    }
    let place = |peers: &mut Vec<Member>, who: usize| -> Out<()> {
        let (counter, stamp, rows) = frames.get(&who).ok_or("a frame")?.clone();
        let member = peers.get_mut(1).ok_or("a member")?;
        let at = u32::try_from(who).map_err(|_| "member")?;
        member
            .field
            .place(
                (at, writer(who)),
                counter,
                (stamp, 1, 0, chained(at, counter)),
                &rows,
                PRINCIPAL,
            )
            .map_err(held)?;
        member.field.decide(at, writer(who), None).map_err(held)?;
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
        framed: None,
        edits,
    };
    let indexed: BTreeSet<u32> = BTreeSet::from([0]);
    land(&mut peers, &mut hosted, &[&pushed], &indexed, &[], false)?;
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
    Ok(json!({
        "held": "late",
        "kind": name,
        "before": format!("{shown_before:?}"),
        "landed": format!("{landed:?}"),
        "shown": format!("{shown:?}"),
        "refolded": format!("{refolded:?}"),
        "sameAsRefold": shown == refolded,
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
    let mut field = Field::seed(&kind, None, "").map_err(held)?;
    field.name(Some(0)).map_err(held)?;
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
            .write(
                &written_as(name, value),
                version,
                (0, Mutation::default()),
                &mut || Ok(true),
            )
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
        let mut field = opened(name, &kind)?;
        field
            .name(Some(u32::try_from(me).map_err(|_| "member")?))
            .map_err(held)?;
        peers.push(Member {
            field,
            writer: writer(me),
            stamp: 0,
            placed: vec![0; members],
            inbox: Vec::new(),
            answered: vec![false; members],
        });
    }
    let mut hosted = Hosted::new(peers.first_mut().ok_or("a member")?.containers()?);
    let mut random = Random::new(5);
    let mut frames: BTreeMap<usize, (i64, u64, Vec<u8>)> = BTreeMap::new();
    for (who, stamp, unique) in [(0usize, 1u64, 1u32), (2, 2, 2)] {
        let member = peers.get_mut(who).ok_or("a member")?;
        member.field.frame_as(PRINCIPAL, Some(writer(who)), stamp);
        member.field.write_as(writer(who)).map_err(held)?;
        let counter = author(name, &mut member.field, &mut random, unique)?.ok_or("a record")?;
        let rows = member
            .field
            .framed(counter, u32::try_from(who).map_err(|_| "member")?)
            .map_err(held)?
            .ok_or("rows")?;
        member
            .field
            .chained(
                &[counter],
                chained(u32::try_from(who).map_err(|_| "member")?, counter),
            )
            .map_err(held)?;
        frames.insert(who, (counter, stamp, rows));
    }
    let (counter, stamp, rows) = frames.get(&0).ok_or("a frame")?.clone();
    let member = peers.get_mut(1).ok_or("a member")?;
    member
        .field
        .place(
            (0, writer(0)),
            counter,
            (stamp, 1, 0, chained(0, counter)),
            &rows,
            PRINCIPAL,
        )
        .map_err(held)?;
    member.field.decide(0, writer(0), None).map_err(held)?;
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
    Ok(json!({
        "held": "offline",
        "kind": name,
        "shown": format!("{shown:?}"),
        "refolded": format!("{refolded:?}"),
        "sameAsRefold": shown == refolded,
    }))
}

/// [`late_row`] and [`window_row`] for each kind.
pub(super) fn late(red: &mut Vec<String>) -> Out<()> {
    for name in KINDS {
        let line = late_row(name)?;
        println!("{line}");
        if line["sameAsRefold"] != json!(true) {
            red.push(format!(
                "late {name}: {} against {}",
                line["shown"], line["refolded"]
            ));
        }
    }
    for name in KINDS {
        let line = offline_row(name)?;
        println!("{line}");
        if line["sameAsRefold"] != json!(true) {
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
        let mut field = Field::seed(&kind, None, "").map_err(held)?;
        field
            .name(Some(u32::try_from(me).map_err(|_| "member")?))
            .map_err(held)?;
        peers.push(Member {
            field,
            writer: writer(me),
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
            .write(
                &Value::Object(object),
                version,
                (0, Mutation::default()),
                &mut || Ok(true),
            )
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
        member.field.write_as(writer(who)).map_err(held)?;
        let counter = put(member, other, i64::from(at) + 1)?;
        let rows = member
            .field
            .framed(counter, at)
            .map_err(held)?
            .ok_or("rows")?;
        member
            .field
            .chained(&[counter], chained(at, counter))
            .map_err(held)?;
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
            framed: None,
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
            .place(
                (at, writer(*who)),
                *counter,
                (*stamp, 1, 0, chained(at, *counter)),
                rows,
                PRINCIPAL,
            )
            .map_err(held)?;
        witness.field.decide(at, writer(*who), None).map_err(held)?;
    }
    let indexed: BTreeSet<u32> = BTreeSet::from([0, 2]);
    let batch: Vec<&Pushed> = pushed.iter().collect();
    land(&mut peers, &mut hosted, &batch, &indexed, &[], false)?;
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
    let mut field = Field::seed(&kind, None, "").map_err(held)?;
    field.name(Some(0)).map_err(held)?;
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
                (0, Mutation::default()),
                &mut || Ok(true),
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
        writer: writer(0),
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
            framed: None,
            edits,
        };
        land(&mut peers, &mut hosted, &[&pushed], &indexed, &[], false)?;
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
