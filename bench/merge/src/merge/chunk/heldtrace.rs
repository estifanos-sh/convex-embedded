//! `chunk held trace <file> [plain]`: the held domain's Rust port (`lean/Oracle/Held.lean`). It
//! drives a session's real held containers (`storage::held::Field`), one field a member per
//! field of the trace, over the trace's writes, placements and landings, with
//! [`super::heldsession`]'s members, frames and landing, and prints the oracle's line for each op:
//! the views of the members the op changed, a list's, set's or tree's the standing items as
//! `[item, parent]` sorted by item, a count's its sum, a map's its keys' values, a text's its
//! standing chars sorted (docs/spec/sync/peers.yaml, Placed, Released, Waited). A text's char
//! `x` is the code point `0x10000 + x`, and its field the containers a peer's frame places into.
//! A member holds an author's frames out of its view until the trace's `decide` answers the
//! author's status there. A field named with a mix but `plain`
//! holds a list's items as objects, so they move and change. Member `m` writes as the `m`-th
//! writer in writer order, so a rank's writer orders as the model's author does. A put or a move
//! lands its item right after the sibling the trace names, or first among its siblings; a list's
//! move takes its item two places or more, to the front or the end, so the write's diff moves it
//! and no other item. `plain`, the control, pushes every own
//! record without asking whether it waits, so its lines part from the oracle's; it differs from
//! the port in nothing else, and every error is an error in both, but one: once a landing has
//! pushed a record the port would wait on, the views are no longer the oracle's and the trace's
//! later writes name items the control lost, so the first op it cannot take ends its lines
//! there. The port's first error on a field is that field's line from then on, the other fields
//! going on, so one field's error leaves the others' lines and costs whole. A landing's and a
//! placement's line also carries its `cost`, which the oracle has none of and the race compares
//! without: over every member, the records the landing, the own release and the placed release
//! folded again ([`super::heldsession::Released`]), the fold counters a landing moves, and the
//! checks of each view and tree index entry against a fold of every pending record again; and
//! the records a placement folded, folded again from the head, and asked about to tighten a
//! closure; for the race to gate per landed or placed record at n against 10n
//! (docs/spec/principles.yaml, Cost).

use std::collections::BTreeSet;

use sequence::{Kind, Writer};
use serde_json::{Map, Value as Json, json};
use storage::held::{Mutation, Phase, Room, reindexed};
use value::{Object, Value};

use super::heldkinds::Hosted;
use super::heldsession::{
    Member, PRINCIPAL, Pushed, Sent, chained, held, kind_of, land, opened, shaped, without,
    written_as,
};
use super::world::{Out, writer};

/// The fold counters a landing's `cost` carries, as the oracle's race names them; a placement's
/// carries the last three.
const FOLDS: [&str; 14] = [
    "changed",
    "resets",
    "walked",
    "chunks",
    "spread",
    "whole",
    "asked",
    "reads",
    "sharing",
    "records",
    "rebuilt",
    "tightened",
    "named",
    "renamed",
];

/// The fold counters a placement's `cost` carries, by the names the race reads them under.
const PLACED: [(&str, &str); 4] = [
    ("records", "placedRecords"),
    ("rebuilt", "placedRebuilt"),
    ("tightened", "placedTightened"),
    ("named", "placedNamed"),
];

/// The phases whose own bytes are the record as its frame spells it, decoded.
const FRAME_ROWS: [&str; 5] = [
    "rows: edits",
    "rows: address",
    "rows: names",
    "rows: ops",
    "place: frame rows",
];

/// The phases whose own bytes are a page's growth, a split and a node's copy; a page copy is
/// counted by its entries, not its bytes.
const PAGE_BYTES: [&str; 3] = ["pages: grow", "pages: split", "pages: node copy"];

/// What a placement's `cost` carries for `arch/held-floor.md`'s floor: the frame rows' bytes, the
/// reads the record filed, the pages it copied, and the bytes of growth, splits and node copies.
const FLOOR: [&str; 4] = ["floorRows", "floorReads", "floorCopies", "floorPages"];

/// The counts a placement adds for a member's one-time table growth (`arch/held-floor.md`, "wheldcut"
/// and "wfloorgrow"): the bytes its pending tables allocated by growing, and the records the
/// member's pending peak rose by.
const GROWN: [&str; 2] = ["floorGrown", "floorPeak"];

/// The control bytes a hashed table's probe reads at once: a group of 16 under SSE2, 8 elsewhere
/// (NEON on aarch64, a word in the portable groups).
const GROUP: usize = if cfg!(any(target_arch = "x86", target_arch = "x86_64")) {
    16
} else {
    8
};

/// The buckets of a hashed table that holds `capacity` items without growing: a power of two,
/// four or eight below eight items, else the capacity's eight sevenths rounded up. A table's
/// capacity is its buckets' less the slots a removal left as tombstones, so a table read after
/// removals can answer fewer buckets than it holds.
fn buckets(capacity: usize) -> usize {
    match capacity {
        0 => 0,
        1..4 => 4,
        4..8 => 8,
        capacity => (capacity * 8 / 7).next_power_of_two(),
    }
}

/// The bytes a hashed table of `buckets` slots of `slot` bytes allocates: the slots, aligned to
/// the control bytes, a control byte a bucket, and one group more.
const fn table(buckets: usize, slot: usize) -> usize {
    (buckets * slot).next_multiple_of(GROUP) + buckets + GROUP
}

/// The bytes a table `room` allocated growing from `was` buckets, the most it was read at, to
/// the buckets it holds now: a table that grows one insert at a time allocates four buckets
/// first, then twice the buckets at each step, and a step's old table is freed; one read empty
/// was freed, so its growth counts again.
fn grew(room: Room, was: &mut usize) -> usize {
    let now = buckets(room.capacity);
    if now == 0 {
        *was = 0;
        return 0;
    }
    let mut bytes = 0;
    while *was < now {
        *was = if *was == 0 { 4 } else { *was * 2 };
        bytes += table(*was, room.slot);
    }
    bytes
}

/// The bytes of the first leaf an ordered map or set allocates, 11 entries of `entry` bytes, a
/// parent pointer, an index and a length.
fn leaf(entry: usize) -> usize {
    (8 + 11 * entry + 4).next_multiple_of(8)
}

/// One member's pending tables as the trace last read them
/// ([`storage::held::Containers::tables`]): the most buckets the placed records' and the read
/// index's tables were read at, whether the ordered sets' first leaves were counted, and the
/// most records it has held placed at once.
#[derive(Default)]
struct Seen {
    placed: usize,
    reads: usize,
    leaves: bool,
    peak: usize,
}

/// The four counts of [`FLOOR`] out of one placement's phases.
fn floored(phased: &[(&'static str, [u64; 3])]) -> [u64; 4] {
    let sum = |labels: &[&str], at: usize| -> u64 {
        phased
            .iter()
            .filter(|(label, _)| labels.contains(label))
            .map(|(_, counts)| counts[at])
            .sum()
    };
    [
        sum(&FRAME_ROWS, 2),
        sum(&["note: held"], 0),
        sum(&["pages: copy"], 0),
        sum(&PAGE_BYTES, 2),
    ]
}

/// One field's session: its kind, whether its items move, each member and its writer, the
/// deployment, every author's frames and the members the deployment has indexed.
struct Session {
    name: String,
    kind: String,
    moves: bool,
    members: Vec<Member>,
    writers: Vec<Writer>,
    hosted: Hosted,
    sent: Vec<Vec<Sent>>,
    indexed: BTreeSet<u32>,
    landed: BTreeSet<(u32, usize)>,
    /// The first op the port could not take, after which the field's every line is that error
    /// and the trace's other fields go on.
    broken: Option<String>,
    /// With `HELD_PHASES` set, the bytes each named phase of the placements allocated, by label,
    /// beside the placements and every byte they allocated.
    phases: Vec<(&'static str, [u64; 3])>,
    placed: [u64; 2],
    /// With `HELD_PHASES` set, the same of the field's own writes, beside the writes and every
    /// byte they allocated.
    written: Vec<(&'static str, [u64; 3])>,
    writes: [u64; 2],
    tables: Vec<Seen>,
}

fn count(json: &Json, what: &str) -> Out<usize> {
    json.as_u64()
        .and_then(|number| usize::try_from(number).ok())
        .ok_or_else(|| format!("{what}: no count in {json}"))
}

/// A text's char `x` as the trace names it.
fn char_of(json: &Json) -> Out<char> {
    u32::try_from(count(json, "a char")?)
        .ok()
        .and_then(|x| char::from_u32(0x1_0000 + x))
        .ok_or_else(|| format!("a char: none for {json}"))
}

fn item(json: &Json) -> Out<i64> {
    json.as_i64()
        .ok_or_else(|| format!("an item: no integer in {json}"))
}

/// The item a value of a list, set or tree holds.
fn number(value: &Value) -> Option<i64> {
    match value {
        Value::Int64(item) => Some(*item),
        Value::Object(fields) => match fields.get("v") {
            Some(Value::Int64(item)) => Some(*item),
            _ => None,
        },
        Value::String(member) => member.get(1..).and_then(|n| n.parse().ok()),
        _ => None,
    }
}

/// The children of tree node `parent`, at any depth.
fn children(values: &mut [Value], parent: i64) -> Option<&mut Vec<Value>> {
    values.iter_mut().find_map(|node| match node {
        Value::Object(fields) => {
            let here = fields.get("v") == Some(&Value::Int64(parent));
            match fields.get_mut("children") {
                Some(Value::Array(children)) if here => Some(children),
                Some(Value::Array(children)) => self::children(children, parent),
                _ => None,
            }
        }
        _ => None,
    })
}

/// Takes item `taken` out of `values` at any depth, with what hangs under it.
fn taken(values: &mut Vec<Value>, taken: i64) -> Option<Value> {
    if let Some(at) = values.iter().position(|value| number(value) == Some(taken)) {
        return Some(values.remove(at));
    }
    values.iter_mut().find_map(|value| match value {
        Value::Object(fields) => match fields.get_mut("children") {
            Some(Value::Array(children)) => self::taken(children, taken),
            _ => None,
        },
        _ => None,
    })
}

/// The siblings an op puts its item among: the roots, or `parent`'s children.
fn under<'a>(values: &'a mut Vec<Value>, parent: &Json, me: usize) -> Out<&'a mut Vec<Value>> {
    if parent.is_null() {
        return Ok(values);
    }
    let parent = item(parent)?;
    children(values, parent).ok_or_else(|| format!("no node {parent} in member {me}'s view"))
}

/// The place right after sibling `after` among `siblings`, or the first.
fn after(siblings: &[Value], after: &Json, me: usize) -> Out<usize> {
    if after.is_null() {
        return Ok(0);
    }
    let after = item(after)?;
    siblings
        .iter()
        .position(|value| number(value) == Some(after))
        .map(|at| at + 1)
        .ok_or_else(|| format!("no sibling {after} in member {me}'s view"))
}

impl Session {
    fn open(name: &str, members: usize) -> Out<Self> {
        let mut words = name.split(' ');
        let kind = words.next().unwrap_or_default().to_owned();
        let moves = words.next().is_some_and(|mix| mix != "plain");
        let field_kind = if kind == "list" && moves {
            Kind::List(Box::new(Kind::Map(Vec::new())))
        } else {
            kind_of(&kind)
        };
        let mut writers: Vec<Writer> = (0..members).map(writer).collect();
        writers.sort_unstable();
        let mut peers = Vec::with_capacity(members);
        for me in 0..members {
            let mut field = opened(&kind, &field_kind)?;
            field
                .name(Some(u32::try_from(me).map_err(|_| "member")?))
                .map_err(held)?;
            peers.push(Member {
                field,
                writer: *writers.get(me).ok_or("a writer")?,
                stamp: 0,
                placed: vec![0; members],
                inbox: Vec::new(),
                answered: vec![false; members],
            });
        }
        let hosted = Hosted::new(peers.first_mut().ok_or("a member")?.containers()?);
        Ok(Self {
            name: name.to_owned(),
            kind,
            moves,
            members: peers,
            writers,
            hosted,
            sent: (0..members).map(|_| Vec::new()).collect(),
            indexed: BTreeSet::new(),
            landed: BTreeSet::new(),
            broken: None,
            phases: Vec::new(),
            placed: [0, 0],
            written: Vec::new(),
            writes: [0, 0],
            tables: (0..members).map(|_| Seen::default()).collect(),
        })
    }

    /// What member `me`'s pending tables grew by since it was last asked: the bytes of each
    /// hashed table at every capacity it grew to, each read at its own capacity, and the rank and
    /// unsaved sets' first leaves with the first placed record; and the rise of its peak.
    fn grown(&mut self, me: usize) -> Out<[u64; 2]> {
        let member = self.members.get_mut(me).ok_or("a member")?;
        let containers = member.containers()?;
        let (tables, length) = (containers.tables(), containers.foreign.len());
        let seen = self.tables.get_mut(me).ok_or("a member")?;
        let mut bytes = 0;
        for (room, was) in [
            (tables.placed, &mut seen.placed),
            (tables.reads, &mut seen.reads),
        ] {
            bytes += grew(room, was);
        }
        if !seen.leaves && length > 0 {
            bytes += leaf(tables.ranks) + leaf(tables.unsaved);
            seen.leaves = true;
        }
        let rise = length.saturating_sub(seen.peak);
        seen.peak = seen.peak.max(length);
        Ok([bytes as u64, rise as u64])
    }

    fn writer(&self, me: usize) -> Out<Writer> {
        self.writers
            .get(me)
            .copied()
            .ok_or_else(|| "a writer".to_owned())
    }

    /// The item a put adds: a tree's node, a set's member, a list's value or, where items move,
    /// object.
    fn added(&self, item: i64) -> Value {
        match self.kind.as_str() {
            "tree" => {
                let mut node = Object::with_capacity(2);
                node.insert("children", Value::Array(Vec::new()));
                node.insert("v", Value::Int64(item));
                Value::Object(node)
            }
            "set" => Value::String(format!("m{item}")),
            _ if self.moves => {
                let mut object = Object::with_capacity(1);
                object.insert("v", Value::Int64(item));
                Value::Object(object)
            }
            _ => Value::Int64(item),
        }
    }

    /// Member `me`'s view with the write's ops applied as its author wrote them.
    fn written(&self, view: Value, ops: &[Json], me: usize) -> Out<Value> {
        match (self.kind.as_str(), view) {
            ("count", view) => {
                let mut sum = match view {
                    Value::Float64(sum) => sum,
                    _ => 0.0,
                };
                for op in ops {
                    let delta = u32::try_from(count(&op[1], "a sum")?).map_err(|_| "a sum")?;
                    sum += f64::from(delta);
                }
                Ok(Value::Float64(sum))
            }
            ("map", view) => {
                let mut object = match view {
                    Value::Object(object) => object,
                    _ => Object::new(),
                };
                for op in ops {
                    let key = format!("k{}", count(&op[1], "a key")?);
                    object.insert(key.as_str(), Value::Int64(item(&op[2])?));
                }
                Ok(Value::Object(object))
            }
            ("text", view) => {
                let mut chars: Vec<char> = match view {
                    Value::String(text) => text.chars().collect(),
                    _ => Vec::new(),
                };
                for op in ops {
                    let typed = char_of(&op[1])?;
                    let missing = |x: char| format!("no char {x:?} in member {me}'s view");
                    match op[0].as_str() {
                        Some("ins") if op[2].is_null() => chars.insert(0, typed),
                        Some("ins") => {
                            let after = char_of(&op[2])?;
                            let at = chars
                                .iter()
                                .position(|held| *held == after)
                                .ok_or_else(|| missing(after))?;
                            chars.insert(at + 1, typed);
                        }
                        Some("del") => {
                            let at = chars
                                .iter()
                                .position(|held| *held == typed)
                                .ok_or_else(|| missing(typed))?;
                            chars.remove(at);
                        }
                        _ => return Err(format!("no op {op} over a text")),
                    }
                }
                Ok(Value::String(chars.into_iter().collect()))
            }
            (_, Value::Array(mut values)) => {
                for op in ops {
                    self.apply(&mut values, op, me)?;
                }
                Ok(Value::Array(values))
            }
            _ => Err("a view that is no list".to_owned()),
        }
    }

    fn apply(&self, values: &mut Vec<Value>, op: &Json, me: usize) -> Out<()> {
        let item = item(&op[1])?;
        let missing = || format!("no item {item} in member {me}'s view");
        match op[0].as_str() {
            Some("put") => {
                let added = self.added(item);
                let siblings = under(values, &op[2], me)?;
                let at = after(siblings, &op[3], me)?;
                siblings.insert(at, added);
            }
            Some("drop") => {
                let taken = u32::try_from(item).map_err(|_| "an item")?;
                if !without(values, taken, &mut Vec::new()) {
                    return Err(missing());
                }
            }
            Some("move") if self.kind == "list" => {
                let was = values
                    .iter()
                    .position(|value| number(value) == Some(item))
                    .ok_or_else(missing)?;
                let moved = values.remove(was);
                let at = if was >= 2 { 0 } else { values.len() };
                values.insert(at, moved);
            }
            Some("move") => {
                let node = taken(values, item).ok_or_else(missing)?;
                let siblings = under(values, &op[2], me)?;
                let at = after(siblings, &op[3], me)?;
                siblings.insert(at, node);
            }
            Some("mark") => {
                let changed = values
                    .iter_mut()
                    .find(|value| number(value) == Some(item))
                    .ok_or_else(missing)?;
                let Value::Object(fields) = changed else {
                    return Err(format!("item {item} is no object"));
                };
                fields.insert("w", Value::Int64(self::item(&op[2])?));
            }
            _ => return Err(format!("no op {op} over a {}", self.kind)),
        }
        Ok(())
    }

    /// Writes `ops` as member `me`; answers the allocations and bytes the field's own write took,
    /// the floor a peer's placement of the same write is held to (arch/research-1126/floors.md, H1
    /// and H2).
    fn write(&mut self, me: usize, ops: &[Json]) -> Out<(u64, u64)> {
        let writer = self.writer(me)?;
        let view = {
            let member = self.members.get_mut(me).ok_or("a member")?;
            shaped(&self.kind, &member.field.read().map_err(held)?)
        };
        let written = written_as(&self.kind, self.written(view, ops, me)?);
        let member = self.members.get_mut(me).ok_or("a member")?;
        let stamp = member.stamp + 1;
        member.field.frame_as(PRINCIPAL, Some(writer), stamp);
        member.field.write_as(writer).map_err(held)?;
        let version = member.field.sequence();
        bench_trace::phases::clear();
        let (usage, counter) = bench_trace::HEAP.measure(|| {
            member
                .field
                .write(&written, version, (0, Mutation::default()), &mut || {
                    Ok(true)
                })
        });
        let counter = counter
            .map_err(held)?
            .ok_or("a write that wrote no record")?;
        for (label, counts) in bench_trace::phases::peek() {
            match self.written.iter_mut().find(|(each, _)| *each == label) {
                Some((_, held)) => (0..3).for_each(|at| held[at] += counts[at]),
                None => self.written.push((label, counts)),
            }
        }
        self.writes[0] += 1;
        self.writes[1] += usage.allocated;
        let member = self.members.get_mut(me).ok_or("a member")?;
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
        let seen = member.placed.clone();
        if let Some(placed) = member.placed.get_mut(me) {
            *placed += 1;
        }
        self.sent.get_mut(me).ok_or("a member")?.push(Sent {
            stamp,
            counter,
            rows,
            seen,
        });
        Ok((usage.blocks, usage.allocated))
    }

    fn deliver(&mut self, me: usize, author: usize) -> Out<()> {
        let writer = self.writer(author)?;
        let member = self.members.get_mut(me).ok_or("a member")?;
        let seq = *member.placed.get(author).ok_or("an author")?;
        let frame = self
            .sent
            .get(author)
            .and_then(|frames| frames.get(seq))
            .ok_or("no frame to place")?;
        let place = u32::try_from(author).map_err(|_| "member")?;
        if !self.landed.contains(&(place, seq)) {
            member
                .field
                .place(
                    (place, writer),
                    frame.counter,
                    (
                        frame.stamp,
                        u64::try_from(seq + 1).map_err(|_| "a frame number")?,
                        u64::try_from(seq).map_err(|_| "a frame number")?,
                        chained(place, frame.counter),
                    ),
                    &frame.rows,
                    PRINCIPAL,
                )
                .map_err(held)?;
        }
        member.stamp = member.stamp.max(frame.stamp);
        if let Some(at) = member.placed.get_mut(author) {
            *at += 1;
        }
        Ok(())
    }

    /// Member `me` answers `author`'s status: the author's frames it held out enter its view.
    fn decide(&mut self, me: usize, author: usize) -> Out<()> {
        let member = self.members.get_mut(me).ok_or("a member")?;
        let answered = member.answered.get_mut(author).ok_or("an author")?;
        if *answered {
            return Err(format!("member {me} has answered author {author} already"));
        }
        *answered = true;
        let place = u32::try_from(author).map_err(|_| "member")?;
        let writer = self.writer(author)?;
        let member = self.members.get_mut(me).ok_or("a member")?;
        member.field.decide(place, writer, None).map_err(held)
    }

    fn land(
        &mut self,
        order: &[usize],
        skip: &[usize],
        refuse: &BTreeSet<(u32, usize)>,
        cap: usize,
        plain: bool,
    ) -> Out<(bool, Json)> {
        let members = u32::try_from(self.members.len()).map_err(|_| "members")?;
        let mut batch = Vec::new();
        let mut parts = false;
        for &me in order.iter().filter(|me| !skip.contains(me)) {
            let writer = self.writer(me)?;
            let member = self.members.get_mut(me).ok_or("a member")?;
            member
                .field
                .mint(usize::MAX, writer, storage::held::Pair::default())
                .map_err(held)?;
            let unsent: Vec<i64> = member
                .containers()?
                .records
                .iter()
                .filter(|(_, record)| record.stage.phase() != Phase::Sent)
                .map(|(counter, _)| *counter)
                .collect();
            let mut waiting = 0;
            for &counter in &unsent {
                if member.field.rests(counter).map_err(held)? {
                    break;
                }
                waiting += 1;
            }
            parts |= plain && waiting < unsent.len();
            let take = if plain { unsent.len() } else { waiting };
            let pushed = member.containers()?.send(take.min(cap));
            let place = u32::try_from(me).map_err(|_| "member")?;
            let frames = self.sent.get(me).ok_or("a member")?;
            for (counter, mut edits) in pushed {
                let seq = frames
                    .iter()
                    .position(|frame| frame.counter == counter)
                    .ok_or("a framed record")?;
                for other in 0..members {
                    reindexed(&mut edits, other, other);
                }
                let stamp = frames.get(seq).ok_or("a framed record")?.stamp;
                batch.push(Pushed {
                    author: place,
                    counter,
                    seq,
                    framed: Some((stamp, writer)),
                    edits,
                });
            }
        }
        self.landed
            .extend(batch.iter().map(|pushed| (pushed.author, pushed.seq)));
        let (refusing, folding): (Vec<Pushed>, Vec<Pushed>) = batch
            .into_iter()
            .partition(|pushed| refuse.contains(&(pushed.author, pushed.seq)));
        let indexed = self.indexed.len();
        self.indexed
            .extend(folding.iter().map(|pushed| pushed.author));
        let named = (self.indexed.len() - indexed) as u64;
        let folding: Vec<&Pushed> = folding.iter().collect();
        let refusing: Vec<&Pushed> = refusing.iter().collect();
        let released = land(
            &mut self.members,
            &mut self.hosted,
            &folding,
            &self.indexed,
            &refusing,
            true,
        )?;
        let mut cost = Map::new();
        for (name, count) in [
            ("landings", released.landed * u64::from(members)),
            ("landingRefolds", released.landing_refolds),
            ("own", released.own),
            ("ownRefolds", released.own_refolds),
            ("placed", released.placed),
            ("placedRefolds", released.placed_refolds),
            ("checks", released.checks),
            ("diverged", released.diverged),
            ("entriesApart", released.entries_apart),
            ("decoded", released.decoded),
            ("namings", named),
        ] {
            cost.insert(name.to_owned(), json!(count));
        }
        Ok((parts, Json::Object(cost)))
    }

    /// Every member's fold counters [`FOLDS`] names, summed.
    fn folds(&mut self) -> Out<[u64; FOLDS.len()]> {
        let mut sums = [0; FOLDS.len()];
        for member in &mut self.members {
            let folds = &member.containers()?.folds;
            for (sum, each) in sums.iter_mut().zip([
                folds.changed,
                folds.resets,
                folds.walked,
                folds.chunks,
                folds.spread,
                folds.whole,
                folds.asked,
                folds.reads,
                folds.sharing,
                folds.records,
                folds.rebuilt,
                folds.tightened,
                folds.named,
                folds.renamed,
            ]) {
                *sum += each;
            }
        }
        Ok(sums)
    }

    /// Member `me`'s view as the oracle's line shows it.
    fn view(&mut self, me: usize) -> Out<Json> {
        let member = self.members.get_mut(me).ok_or("a member")?;
        let view = shaped(&self.kind, &member.field.read().map_err(held)?);
        Ok(match (self.kind.as_str(), view) {
            ("count", Value::Float64(sum)) => json!(sum),
            ("count", _) => json!(0),
            ("map", Value::Object(object)) => Json::Object(
                object
                    .iter()
                    .filter_map(|(key, value)| match value {
                        Value::Int64(v) => Some((key.to_owned(), json!(v))),
                        _ => None,
                    })
                    .collect(),
            ),
            ("map", _) => json!({}),
            ("text", Value::String(text)) => {
                let mut chars: Vec<u32> = text
                    .chars()
                    .filter_map(|held| u32::from(held).checked_sub(0x1_0000))
                    .collect();
                chars.sort_unstable();
                json!(chars)
            }
            ("text", _) => json!([]),
            (_, view) => {
                let mut items = Vec::new();
                if let Value::Array(values) = &view {
                    standing(values, None, &mut items);
                }
                items.sort_unstable();
                Json::Array(
                    items
                        .into_iter()
                        .map(|(item, parent)| json!([item, parent]))
                        .collect(),
                )
            }
        })
    }
}

fn standing(values: &[Value], parent: Option<i64>, out: &mut Vec<(i64, Option<i64>)>) {
    for value in values {
        let Some(item) = number(value) else {
            continue;
        };
        out.push((item, parent));
        if let Value::Object(fields) = value
            && let Some(Value::Array(children)) = fields.get("children")
        {
            standing(children, Some(item), out);
        }
    }
}

fn numbers(json: &Json, what: &str) -> Out<Vec<usize>> {
    json.as_array()
        .ok_or_else(|| format!("{what}: no list in {json}"))?
        .iter()
        .map(|entry| count(entry, what))
        .collect()
}

/// One op of the trace over its field: the views of the members it changed and, for a landing,
/// its cost and whether `plain` pushed a record the port would wait on.
fn take(
    session: &mut Session,
    op: &Json,
    members: usize,
    plain: bool,
) -> Out<(Json, Option<Json>, bool)> {
    let at = |k: usize| count(&op[k], "a member");
    let before = session.folds()?;
    let (changed, cost, parts): (Vec<usize>, _, _) = match op[0].as_str() {
        Some("write") => {
            let me = at(2)?;
            let (blocks, bytes) = session.write(me, op[3].as_array().ok_or("a write's ops")?)?;
            let mut cost = Map::new();
            cost.insert("localWrites".to_owned(), json!(1));
            cost.insert("localBytes".to_owned(), json!(bytes));
            cost.insert("localBlocks".to_owned(), json!(blocks));
            (vec![me], Some(Json::Object(cost)), false)
        }
        Some("deliver") => {
            let me = at(2)?;
            let author = at(3)?;
            bench_trace::phases::clear();
            let (usage, delivered) = bench_trace::HEAP.measure(|| session.deliver(me, author));
            delivered?;
            let phased = bench_trace::phases::peek();
            let floor = floored(&phased);
            let grown = session.grown(me)?;
            for (label, counts) in phased {
                match session.phases.iter_mut().find(|(each, _)| *each == label) {
                    Some((_, held)) => (0..3).for_each(|at| held[at] += counts[at]),
                    None => session.phases.push((label, counts)),
                }
            }
            session.placed[0] += 1;
            session.placed[1] += usage.allocated;
            let mut cost = Map::new();
            cost.insert("placements".to_owned(), json!(1));
            cost.insert("placedBytes".to_owned(), json!(usage.allocated));
            cost.insert("placedBlocks".to_owned(), json!(usage.blocks));
            cost.insert("placedLive".to_owned(), json!(usage.live));
            for (name, counted) in FLOOR.iter().zip(floor).chain(GROWN.iter().zip(grown)) {
                cost.insert((*name).to_owned(), json!(counted));
            }
            for ((name, after), before) in FOLDS.iter().zip(session.folds()?).zip(before) {
                if let Some((_, placed)) = PLACED.iter().find(|(each, _)| each == name) {
                    cost.insert((*placed).to_owned(), json!(after - before));
                }
            }
            (vec![me], Some(Json::Object(cost)), false)
        }
        Some("decide") => {
            let me = at(2)?;
            session.decide(me, at(3)?)?;
            let mut cost = Map::new();
            cost.insert("releases".to_owned(), json!(1));
            for ((name, after), before) in FOLDS.iter().zip(session.folds()?).zip(before) {
                if let Some((_, placed)) = PLACED.iter().find(|(each, _)| each == name) {
                    cost.insert(format!("released{}", &placed[6..]), json!(after - before));
                }
            }
            (vec![me], Some(Json::Object(cost)), false)
        }
        Some("land") => {
            let refuse = op[4]
                .as_array()
                .ok_or("a land's refusals")?
                .iter()
                .map(|pair| {
                    Ok((
                        u32::try_from(count(&pair[0], "a refused author")?)
                            .map_err(|_| "a refused author")?,
                        count(&pair[1], "a refused frame")?,
                    ))
                })
                .collect::<Out<BTreeSet<(u32, usize)>>>()?;
            let cap = if op[5].is_null() {
                usize::MAX
            } else {
                count(&op[5], "a land's cap")?
            };
            let (parts, mut cost) = session.land(
                &numbers(&op[2], "a land's order")?,
                &numbers(&op[3], "a land's skips")?,
                &refuse,
                cap,
                plain,
            )?;
            if let Json::Object(cost) = &mut cost {
                for ((name, after), before) in FOLDS.iter().zip(session.folds()?).zip(before) {
                    cost.insert((*name).to_owned(), json!(after - before));
                }
            }
            ((0..members).collect(), Some(cost), parts)
        }
        _ => return Err(format!("no op {op}")),
    };
    let mut views = Map::new();
    for me in changed {
        views.insert(me.to_string(), session.view(me)?);
    }
    Ok((Json::Object(views), cost, parts))
}

pub(super) fn run(path: &str, plain: bool) -> Out<()> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let trace: Json = serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
    let members = count(&trace["members"], "members")?;
    bench_trace::phased();
    sequence::PHASES.get_or_init(|| (bench_trace::phases::enter, bench_trace::phases::leave));
    let mut sessions = Vec::new();
    for name in trace["fields"].as_array().ok_or("fields")? {
        sessions.push(Session::open(name.as_str().ok_or("a field")?, members)?);
    }
    let mut diverged = false;
    for (step, op) in trace["ops"].as_array().ok_or("ops")?.iter().enumerate() {
        let field = op[1].as_str().ok_or("a field")?;
        let session = sessions
            .iter_mut()
            .find(|session| session.name == field)
            .ok_or("a field the trace does not declare")?;
        let line = match &session.broken {
            Some(error) => json!({"step": step, "field": field, "error": error}),
            None => match take(session, op, members, plain) {
                Err(_) if plain && diverged => return Ok(()),
                Err(error) if plain => return Err(format!("op {step}: {error}")),
                Err(error) => {
                    let error = format!("op {step}: {error}");
                    eprintln!("{field}: {error}");
                    session.broken = Some(error.clone());
                    json!({"step": step, "field": field, "error": error})
                }
                Ok((views, cost, parts)) => {
                    diverged |= parts;
                    let mut line = json!({"step": step, "field": field, "views": views});
                    if let (Some(cost), Json::Object(line)) = (cost, &mut line) {
                        line.insert("cost".to_owned(), cost);
                    }
                    line
                }
            },
        };
        println!("{line}");
    }
    let report = std::env::var_os("HELD_PHASES").is_some();
    for session in &sessions {
        let [writes, bytes] = session.writes;
        if !report || session.written.is_empty() || writes == 0 {
            continue;
        }
        let each = |n: u64| {
            let hundredths = n * 100 / writes;
            format!("{}.{:02}", hundredths / 100, hundredths % 100)
        };
        let phased: u64 = session.written.iter().map(|(_, [_, _, bytes])| bytes).sum();
        eprintln!(
            "writes {} writes {writes} bytes/write {} unphased {}",
            session.name,
            each(bytes),
            each(bytes - phased)
        );
        for (label, [entries, blocks, bytes]) in &session.written {
            eprintln!(
                "  {label:<22} entries/write {} blocks {} bytes {}",
                each(*entries),
                each(*blocks),
                each(*bytes)
            );
        }
    }
    for session in &sessions {
        let [placements, bytes] = session.placed;
        if !report || session.phases.is_empty() || placements == 0 {
            continue;
        }
        let each = |n: u64| {
            let hundredths = n * 100 / placements;
            format!("{}.{:02}", hundredths / 100, hundredths % 100)
        };
        let phased: u64 = session.phases.iter().map(|(_, [_, _, bytes])| bytes).sum();
        eprintln!(
            "phases {} placements {placements} bytes/placement {} unphased {}",
            session.name,
            each(bytes),
            each(bytes - phased)
        );
        for (label, [entries, blocks, bytes]) in &session.phases {
            eprintln!(
                "  {label:<22} entries/placement {} blocks {} bytes {}",
                each(*entries),
                each(*blocks),
                each(*bytes)
            );
        }
    }
    Ok(())
}
