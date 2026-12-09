//! Keyed values (build2.md §6: an object, a set and a count keep their representation, the last
//! folded standing and a count a sum of differences): a map's keys, a set's members, a count and a
//! cell, at any depth of declared maps, are the entries of one container ordered by their names,
//! in chunks a directory finds by the least name each may hold, the shortest that parts it from the
//! chunk below ([`least`]), so an op reads the entries it names, whatever else the container holds.
//!
//! A name spells a path, `lp(key)` a step, so no name of one key is a prefix of another's; a set's
//! member adds its index key (`crate::key`), so a set's members follow its own name in Convex's
//! value order, and its entry holds a null: the member is the value its index key spells
//! (`Key::decode`). A declared map's or set's own name holds a null while it stands, so one later
//! rows emptied renders empty (docs/spec/fields/kinds.yaml, Unwritten); a count's holds its integer
//! sum, a cell's and a plain key's their value.
//!
//! Folded in commit order (docs/spec/fields/conflicts.yaml, Keyed): an assign, an unset, an add and
//! a remove each leave what the last committed one wrote, and a count adds its difference to an
//! integer sum, made a float once when rendered, so it is exact whatever the order of its
//! differences, each within 2^53 - 1 of zero (docs/spec/fields/conflicts.yaml, Exact). Every op
//! reaches the declared maps above its key, and an add, a remove or a reach the set or map it
//! names; an unset takes its name and every name under it.
//!
//! A text, rich text, list or tree a declared map holds is a container of its own
//! (docs/spec/fields/kinds.yaml, Composed): its key's entry holds a null while a write reached it,
//! as a declared map's does, and its content folds and diffs in its own container.
//!
//! The diff is the object law a list item's set shares (`list.rs`): a plain key assigned when its
//! bytes changed and unset when dropped, a declared key diffed by its kind
//! (docs/spec/fields/kinds.yaml, Diff).
//!
//! ```text
//! slots     = uv(n) (uv(shared) lp(rest) uv(tag) value? (rank | principal)?)* uv(m) (principal uv(stamp))*
//!             -- in name order, each against the one before; tag 1 a value, 2 a floor, 4 a strip's,
//!             -- 8 a collected floor, its principal alone
//! directory = uv(n) (u32(chunk) lp(first) u32(version) u32(entries))*
//! change    = uv(steps) lp(key)* edit
//! edit      = 0 value | 1 | 2 zig(difference) | 3 value | 4 value | 5
//!             -- assign, unset, count, add, remove, reach
//! ```

use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;
use std::sync::Arc;

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::Values;

use crate::error::Error;
use crate::key::Key;
use crate::schema::Kind;

use super::bits::Bits;
use super::directory::{self, Edge, Shelf as Chunk};
use super::key::Inc;
use super::op::Op;
use super::pages::{Fill, Pages, Sink, Weighed};
use super::rank::{PRINCIPAL, Rank};

/// The least magnitude a count's difference may not reach (docs/spec/fields/conflicts.yaml, Exact).
const EXACT: u64 = 1 << 53;

/// What an op does at its path.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// A plain key's or a cell's value.
    Assign(Value),
    /// The key and everything under it.
    Unset,
    /// A count's difference.
    Count(i64),
    Add(Value),
    Remove(Value),
    /// A declared key written with its kind's empty value where the view had none.
    Reach,
}

impl Edit {
    pub fn write(&self, out: &mut Bytes) {
        match self {
            Self::Assign(value) => {
                out.u32(0);
                value.write(out);
            }
            Self::Unset => out.u32(1),
            Self::Count(difference) => {
                out.u32(2);
                out.i64(*difference);
            }
            Self::Add(member) => {
                out.u32(3);
                member.write(out);
            }
            Self::Remove(member) => {
                out.u32(4);
                member.write(out);
            }
            Self::Reach => out.u32(5),
        }
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(match reader.tag(6)? {
            0 => Self::Assign(Value::read(reader)?),
            1 => Self::Unset,
            2 => {
                let at = reader.at();
                let difference = reader.i64()?;
                if difference.unsigned_abs() >= EXACT {
                    return Err(reader.refusal_at(at, "a count's difference within 2^53 - 1"));
                }
                Self::Count(difference)
            }
            3 => Self::Add(Value::read(reader)?),
            4 => Self::Remove(Value::read(reader)?),
            _ => Self::Reach,
        })
    }
}

/// One entry: its name, its value, none once a framed reset cleared it, and the floor the last
/// framed reset at it left (docs/spec/fields/conflicts.yaml, Framed). A strip's floor covers every
/// name under the entry's too.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub name: Arc<[u8]>,
    pub value: Option<Value>,
    pub floor: Option<Rank>,
    pub strip: bool,
}

impl Slot {
    /// An entry an unframed write left: a value and no floor.
    #[must_use]
    pub const fn plain(name: Arc<[u8]>, value: Value) -> Self {
        Self {
            name,
            value: Some(value),
            floor: None,
            strip: false,
        }
    }
}

/// The floor and strip mark `held` keeps after a write of `rank` (docs/spec/fields/conflicts.yaml,
/// Framed).
fn floored(held: &Slot, rank: Option<Rank>, strip: bool) -> (Option<Rank>, bool) {
    match rank {
        Some(rank) if rank.moves(held.floor.as_ref()) => (Some(rank), strip),
        _ => (held.floor, held.strip),
    }
}

/// The tag of an entry's encoding: whether it holds a value, a floor, whether the floor is a
/// strip's, and whether it is a collected one, written as its principal alone.
const VALUED: u32 = 1;
const FLOORED: u32 = 2;
const STRIPPED: u32 = 4;
const COLLECTED: u32 = 8;

/// A chunk of a keyed container: its entries in name order, as pages a copy shares, and each
/// principal's mark, the greatest front its floors here were collected at
/// (docs/spec/fields/conflicts.yaml, Front).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slots {
    pub number: Inc,
    pub entries: Pages<Slot>,
    pub marks: Vec<([u8; PRINCIPAL], u64)>,
}

impl Weighed for Slot {
    fn bytes(&self, prev: Option<&Self>) -> usize {
        let mut out = Bytes::measure();
        self.write(&mut out, prev.map_or(&[][..], |prev| &*prev.name));
        out.size()
    }
}

impl Slot {
    /// The entry spelled against `prev`, the name of the one before it.
    fn write(&self, out: &mut Bytes, prev: &[u8]) {
        let shared = prev
            .iter()
            .zip(self.name.iter())
            .take_while(|(a, b)| a == b)
            .count();
        out.u32(u32::try_from(shared).unwrap_or(u32::MAX));
        out.bytes(self.name.get(shared..).unwrap_or_default());
        let held = self
            .floor
            .is_some_and(|floor| floor == Rank::held(floor.principal));
        let tag = if self.value.is_some() { VALUED } else { 0 }
            | if self.floor.is_some() { FLOORED } else { 0 }
            | if self.strip { STRIPPED } else { 0 }
            | if held { COLLECTED } else { 0 };
        out.u32(tag);
        if let Some(value) = &self.value {
            value.write(out);
        }
        match &self.floor {
            Some(floor) if held => out.raw(&floor.principal),
            Some(floor) => floor.write(out),
            None => {}
        }
    }
}

impl Slots {
    #[must_use]
    pub fn new(number: Inc, entries: Vec<Slot>) -> Self {
        Self {
            number,
            entries: Pages::from(entries),
            marks: Vec::new(),
        }
    }

    /// The greatest mark the chunk holds, 0 for none: a device's clock passes it
    /// (docs/spec/sync/peers.yaml, Stamp).
    #[must_use]
    pub fn collected(&self) -> u64 {
        self.marks.iter().map(|(_, mark)| *mark).max().unwrap_or(0)
    }

    fn search(&self, name: &[u8]) -> Result<usize, usize> {
        self.entries.binary_search_by(|slot| (*slot.name).cmp(name))
    }

    /// The value `name` holds, none where it holds none or a reset cleared it.
    #[must_use]
    pub fn get(&self, name: &[u8]) -> Option<&Value> {
        self.slot(name).and_then(|slot| slot.value.as_ref())
    }

    #[must_use]
    pub fn slot(&self, name: &[u8]) -> Option<&Slot> {
        self.search(name).ok().and_then(|at| self.entries.get(at))
    }

    /// The entries that hold a value, in name order.
    pub fn live(&self) -> impl Iterator<Item = &Slot> {
        self.entries.iter().filter(|slot| slot.value.is_some())
    }

    /// `name` holding `value`, written at `rank`: a framed reset's, none for any other write.
    /// Answers whether the entry changed.
    pub fn put(&mut self, name: Arc<[u8]>, value: Value, rank: Option<Rank>) -> bool {
        match self.search(&name) {
            Ok(at) => {
                self.entries.update(at, |slot| {
                    let (floor, strip) = floored(slot, rank, false);
                    let same = slot.floor == floor
                        && slot.strip == strip
                        && slot
                            .value
                            .as_ref()
                            .is_some_and(|held| Values::same(held, &value));
                    slot.value = Some(value);
                    slot.floor = floor;
                    slot.strip = strip;
                    !same
                }) == Some(true)
            }
            Err(at) => {
                self.entries.insert(
                    at,
                    Slot {
                        name,
                        value: Some(value),
                        floor: rank,
                        strip: false,
                    },
                );
                true
            }
        }
    }

    /// A declared map's or set's head at `name` where it holds no value, its floor as it stood.
    /// Answers whether the entry changed.
    pub fn reach(&mut self, name: Arc<[u8]>, head: &Value) -> bool {
        match self.search(&name) {
            Ok(at) => {
                self.entries.update(at, |slot| {
                    let empty = slot.value.is_none();
                    if empty {
                        slot.value = Some(head.clone());
                    }
                    empty
                }) == Some(true)
            }
            Err(at) => {
                self.entries.insert(at, Slot::plain(name, head.clone()));
                true
            }
        }
    }

    /// A count's sum at `name` moved to `sum`, its floor as it stood: a sum is no reset.
    pub fn sum(&mut self, name: Arc<[u8]>, sum: i64) -> bool {
        match self.search(&name) {
            Ok(at) => {
                self.entries.update(at, |slot| {
                    let same = slot.value == Some(Value::Int64(sum));
                    slot.value = Some(Value::Int64(sum));
                    !same
                }) == Some(true)
            }
            Err(at) => {
                self.entries
                    .insert(at, Slot::plain(name, Value::Int64(sum)));
                true
            }
        }
    }

    /// docs/spec/fields/conflicts.yaml, Front: every floor stamped at or below its principal's
    /// front in `fronts`, an entry's or a strip's, collected to its principal at the least rank
    /// (`lean/Embedded/Front.lean`, `retire_fold`), the principal's mark raised to the front where
    /// one was. Answers how many entries changed.
    pub fn collect(&mut self, fronts: &[([u8; PRINCIPAL], u64)]) -> usize {
        let mut changed = 0;
        for (principal, front) in fronts {
            let held = Rank::held(*principal);
            let below: Vec<usize> = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, slot)| {
                    slot.floor.is_some_and(|floor| {
                        floor.principal == *principal && floor.stamp <= *front && floor != held
                    })
                })
                .map(|(at, _)| at)
                .collect();
            if below.is_empty() {
                continue;
            }
            for &at in &below {
                self.entries.update(at, |slot| slot.floor = Some(held));
            }
            changed += below.len();
            match self.marks.iter_mut().find(|(at, _)| at == principal) {
                Some((_, mark)) => *mark = (*mark).max(*front),
                None => self.marks.push((*principal, *front)),
            }
        }
        self.marks.sort_unstable();
        changed
    }

    /// `name` taken out, written at `rank`: kept cleared where a floor stands after it, removed
    /// where none does. Answers whether the entry changed.
    pub fn take(&mut self, name: &[u8], rank: Option<Rank>) -> bool {
        let Ok(at) = self.search(name) else {
            return rank.is_some_and(|rank| {
                self.mark(name.into(), rank, false);
                true
            });
        };
        let Some((floor, strip)) = self.entries.get(at).map(|slot| floored(slot, rank, false))
        else {
            return false;
        };
        if floor.is_none() {
            self.entries.remove(at);
            return true;
        }
        self.entries.update(at, |slot| {
            let same = slot.value.is_none() && slot.floor == floor && slot.strip == strip;
            slot.value = None;
            slot.floor = floor;
            slot.strip = strip;
            !same
        }) == Some(true)
    }

    /// Every entry whose name `prefix` opens taken out, but one a later framed reset of the same
    /// principal left, at it or at a strip's name between `prefix` and it, which stands where it
    /// is: in session order it was written after the strip. An entry under a floor the strip does
    /// not move is kept cleared under it. `above` holds the names of the strips under `prefix`
    /// that outrank `rank`, carried from the chunks before in name order. Answers how many entries
    /// changed and how many stood.
    pub fn strip(
        &mut self,
        prefix: &[u8],
        rank: Option<&Rank>,
        above: &mut Vec<Arc<[u8]>>,
    ) -> (usize, usize) {
        let from = self.entries.partition_point(|slot| *slot.name < *prefix);
        let mut taken = 0;
        let mut stood = 0;
        let mut at = from;
        while let Some(slot) = self.entries.get(at) {
            if !slot.name.starts_with(prefix) {
                break;
            }
            while above
                .last()
                .is_some_and(|mark| !slot.name.starts_with(mark))
            {
                above.pop();
            }
            let outranks =
                *slot.name != *prefix && rank.is_some_and(|rank| !rank.admits(slot.floor.as_ref()));
            if outranks && slot.strip {
                above.push(Arc::clone(&slot.name));
            }
            let outranked = outranks || !above.is_empty();
            let floored = slot
                .floor
                .is_some_and(|floor| rank.is_none_or(|rank| !rank.moves(Some(&floor))));
            if outranked {
                stood += 1;
                at += 1;
            } else if floored {
                if slot.value.is_some() {
                    self.entries.update(at, |slot| slot.value = None);
                    taken += 1;
                }
                at += 1;
            } else {
                self.entries.remove(at);
                taken += 1;
            }
        }
        (taken, stood)
    }

    /// `name` marked by a framed reset of `rank`, a strip's covering the names under it:
    /// cleared, unless `head` is the head it keeps for the entries a strip left under it.
    pub fn mark(&mut self, name: Arc<[u8]>, rank: Rank, strip: bool) -> bool {
        self.marked(name, rank, strip, None)
    }

    /// [`Slots::mark`], `name` keeping `head` as its value.
    pub fn marked(
        &mut self,
        name: Arc<[u8]>,
        rank: Rank,
        strip: bool,
        head: Option<&Value>,
    ) -> bool {
        let (floor, strip) = self
            .slot(&name)
            .map_or((Some(rank), strip), |held| floored(held, Some(rank), strip));
        let slot = Slot {
            name,
            value: head.cloned(),
            floor,
            strip,
        };
        match self.search(&slot.name) {
            Ok(at) => {
                self.entries.update(at, |held| {
                    let same = *held == slot;
                    *held = slot;
                    !same
                }) == Some(true)
            }
            Err(at) => {
                self.entries.insert(at, slot);
                true
            }
        }
    }

    /// `slot` put back as it stood, or `name` taken out where none stood.
    pub fn restore(&mut self, name: &[u8], slot: Option<Slot>) {
        match (self.search(name), slot) {
            (Ok(at), Some(slot)) => {
                self.entries.update(at, |held| *held = slot);
            }
            (Ok(at), None) => drop(self.entries.remove(at)),
            (Err(at), Some(slot)) => self.entries.insert(at, slot),
            (Err(_), None) => {}
        }
    }

    pub fn write(&self, out: &mut Bytes) {
        out.count(self.entries.len());
        let mut prev: &[u8] = &[];
        for slot in &self.entries {
            slot.write(out, prev);
            prev = &*slot.name;
        }
        out.count(self.marks.len());
        for (principal, mark) in &self.marks {
            out.raw(principal);
            out.u64(*mark);
        }
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        self.write(&mut out);
        out.finish()
    }

    /// The length [`Self::encode`] answers, counted with nothing written.
    #[must_use]
    pub fn measured(&self) -> usize {
        let mut out = Bytes::measure();
        self.write(&mut out);
        out.size()
    }

    pub fn read(reader: &mut Reader<'_>, number: Inc) -> Result<Self, Refusal> {
        let n = reader.count()?;
        let mut entries: Fill<Slot> = Fill::new(n.min(reader.rest().len()));
        let mut fields = value::Names::default();
        for _ in 0..n {
            let at = reader.at();
            let shared = usize::try_from(reader.u32()?).unwrap_or(usize::MAX);
            let rest = reader.slice()?;
            let prev = entries.last().map_or(&[][..], |slot| &*slot.name);
            let Some(head) = prev.get(..shared) else {
                return Err(reader.refusal_at(at, "a name sharing no more than the one before"));
            };
            let name: Arc<[u8]> = head.iter().chain(rest).copied().collect();
            if *name <= *prev && entries.last().is_some() {
                return Err(reader.refusal_at(at, "names in order"));
            }
            let at = reader.at();
            let tag = reader.u32()?;
            if tag > VALUED | FLOORED | STRIPPED | COLLECTED
                || tag & (VALUED | FLOORED) == 0
                || (tag & (STRIPPED | COLLECTED) != 0 && tag & FLOORED == 0)
            {
                return Err(reader.refusal_at(at, "an entry holding a value or a floor"));
            }
            let value = if tag & VALUED == 0 {
                None
            } else {
                Some(Value::read_with(reader, &mut fields)?)
            };
            let floor = if tag & FLOORED == 0 {
                None
            } else if tag & COLLECTED != 0 {
                Some(Rank::held(reader.array::<PRINCIPAL>()?))
            } else {
                Some(Rank::read(reader)?)
            };
            entries.put(Slot {
                name,
                value,
                floor,
                strip: tag & STRIPPED != 0,
            });
        }
        let m = reader.count()?;
        let mut marks: Vec<([u8; PRINCIPAL], u64)> = Vec::with_capacity(m.min(reader.rest().len()));
        for _ in 0..m {
            let principal = reader.array::<PRINCIPAL>()?;
            let at = reader.at();
            let mark = reader.u64()?;
            if marks.last().is_some_and(|(last, _)| *last >= principal) {
                return Err(reader.refusal_at(at, "marks in principal order"));
            }
            marks.push((principal, mark));
        }
        Ok(Self {
            number,
            entries: entries.finish(),
            marks,
        })
    }

    pub fn decode(bytes: &[u8], number: Inc) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let slots = Self::read(&mut reader, number)?;
        reader.finish()?;
        Ok(slots)
    }
}

impl Edge for Vec<u8> {
    type Name = [u8];

    fn order(&self, name: &[u8]) -> Ordering {
        self.as_slice().cmp(name)
    }

    fn write(&self, out: &mut Bytes) -> Result<(), Error> {
        out.bytes(self);
        Ok(())
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        reader.bytes()
    }
}

pub type Shelf = Chunk<Vec<u8>>;

/// A keyed container's directory: its chunks in name order, the first holding every name below the
/// second's first.
pub type Directory = directory::Directory<Vec<u8>>;

impl Directory {
    /// An empty container's: one chunk, numbered `number`.
    #[must_use]
    pub fn empty(number: Inc) -> Self {
        Self::new(vec![Shelf {
            number,
            first: Vec::new(),
            version: 0,
            entries: 0,
        }])
    }

    /// The chunk after `number`, if it holds names `prefix` opens.
    #[must_use]
    pub fn after(&self, number: Inc, prefix: &[u8]) -> Option<Inc> {
        self.next(number)
            .filter(|shelf| shelf.first.starts_with(prefix))
            .map(|shelf| shelf.number)
    }
}

/// The least name above `low` that `high`, the least name above it, opens: its shortest prefix
/// past where the two part, which names a split's upper chunk, so a directory holds no entry's
/// name whole.
#[must_use]
pub fn least(low: &[u8], high: &[u8]) -> Vec<u8> {
    let shared = low.iter().zip(high).take_while(|(a, b)| a == b).count();
    high.iter().take(shared + 1).copied().collect()
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unkeyed(what: &str) -> Error {
    Error::mismatch(format!("a keyed container's {what}"))
}

/// A path's name: `lp(key)` a step.
#[must_use]
pub fn name(path: &[String]) -> Vec<u8> {
    let mut out = Bytes::new();
    for key in path {
        out.str(key);
    }
    out.finish()
}

/// A path's name as [`name`] spells it, then the member key of `value` when one is given, in one
/// allocation of their length: an op's plan makes one for each head and entry it reaches, and a
/// placement for each name it resets.
fn named(path: &[String], value: Option<&Value>) -> Arc<[u8]> {
    let (set, member) = measured(path, value);
    let mut out: Arc<[u8]> = std::iter::repeat_n(0, set + member).collect();
    if let Some(room) = Arc::get_mut(&mut out) {
        fill(path, value, room, set);
    }
    out
}

/// [`named`]'s bytes spelled into `out`, which keeps its capacity from one name to the next.
fn spell(path: &[String], value: Option<&Value>, out: &mut Vec<u8>) {
    let (set, member) = measured(path, value);
    out.clear();
    out.resize(set + member, 0);
    fill(path, value, out, set);
}

/// The lengths of a path's name and of its member's key.
fn measured(path: &[String], value: Option<&Value>) -> (usize, usize) {
    let mut measured = Bytes::measure();
    for key in path {
        measured.str(key);
    }
    (measured.size(), value.map_or_default(Key::len))
}

fn fill(path: &[String], value: Option<&Value>, room: &mut [u8], set: usize) {
    let (head, tail) = room.split_at_mut(set);
    let mut filling = Bytes::filling(head);
    for key in path {
        filling.str(key);
    }
    if let Some(value) = value {
        Key::fill(value, tail);
    }
}

/// What a fold does at a keyed op's names: put each head where none stands, then its act.
pub(super) struct Plan<'a> {
    pub heads: Vec<(Arc<[u8]>, &'a Value)>,
    pub act: Act<'a>,
}

/// What an op does at the name it acts on: that name, or before it is spelled the member key a
/// set's entry adds to its path's name, none for the path's alone ([`Spots`]).
pub(super) enum Act<'a, N = Arc<[u8]>> {
    Put(N, &'a Value),
    /// A count's sum moved by its difference.
    Sum(N, i64),
    Take(N),
    /// A name and every name under it.
    Strip(N),
    None,
}

/// A plan before any name is spelled: its heads are the names of the path's first steps, from one
/// up to all but the last, and the whole path's where `whole`, and its act's name is the path's
/// with the member its act names. Every name is the path's or one of its prefixes, so a reader
/// that wants only to compare them spells each into one buffer ([`touches`]).
struct Spots<'a> {
    whole: bool,
    act: Act<'a, Option<&'a Value>>,
}

/// A declared map's or set's head: it stands while the key does.
static HEAD: Value = Value::Null;

/// The plan of `edit` at `path` in a container of `kind`: the heads of the declared maps above it
/// and of the map or set it reaches, and what it does there.
pub(super) fn plan<'a>(kind: &Kind, path: &[String], edit: &'a Edit) -> Result<Plan<'a>, Error> {
    let spots = spots(kind, path, edit)?;
    let above = path.len().saturating_sub(1);
    let mut heads = Vec::with_capacity(above + usize::from(spots.whole));
    for depth in 1..=above {
        heads.push((named(path.get(..depth).unwrap_or_default(), None), &HEAD));
    }
    let act = match spots.act {
        Act::Put(member, value) => Act::Put(named(path, member), value),
        Act::Sum(member, difference) => Act::Sum(named(path, member), difference),
        Act::Take(member) => Act::Take(named(path, member)),
        Act::Strip(member) => Act::Strip(named(path, member)),
        Act::None => Act::None,
    };
    if spots.whole {
        heads.push((named(path, None), &HEAD));
    }
    Ok(Plan { heads, act })
}

fn spots<'a>(kind: &Kind, path: &[String], edit: &'a Edit) -> Result<Spots<'a>, Error> {
    let mut at = Some(kind);
    for key in path {
        let Some(map @ Kind::Map(_)) = at else {
            return Err(unkeyed("path through a key that is not a declared map"));
        };
        at = map.field(key);
    }
    let (whole, act) = match (at, edit) {
        (Some(Kind::Value), _) => return Err(unkeyed("plain value declared under a map")),
        (Some(Kind::Text | Kind::Rich | Kind::List(_) | Kind::Tree(_)), edit) => match edit {
            Edit::Unset if !path.is_empty() => (false, Act::Strip(None)),
            Edit::Reach if !path.is_empty() => (true, Act::None),
            _ => return Err(unkeyed("edit a nested container's key does not take")),
        },
        (None | Some(Kind::Cell), Edit::Assign(value)) => (false, Act::Put(None, value)),
        (_, Edit::Unset) if !path.is_empty() => (false, Act::Strip(None)),
        (Some(Kind::Count), Edit::Count(difference)) => (false, Act::Sum(None, *difference)),
        (Some(Kind::Count), Edit::Reach) if !path.is_empty() => (false, Act::Sum(None, 0)),
        (Some(Kind::Set), Edit::Add(value)) => (!path.is_empty(), Act::Put(Some(value), &HEAD)),
        (Some(Kind::Set), Edit::Remove(value)) => (!path.is_empty(), Act::Take(Some(value))),
        (Some(Kind::Map(_) | Kind::Set), Edit::Reach) if !path.is_empty() => (true, Act::None),
        _ => return Err(unkeyed("edit its key does not take")),
    };
    Ok(Spots { whole, act })
}

/// A name an op puts or sums, and the difference it sums.
pub type Reached = (Arc<[u8]>, Option<i64>);

/// The name `edit` at `path` in a container of `kind` puts or sums, which an op that finds none
/// there adds, and what it sums.
pub fn reaches(kind: &Kind, path: &[String], edit: &Edit) -> Result<Option<Reached>, Error> {
    Ok(match plan(kind, path, edit)?.act {
        Act::Put(name, _) => Some((name, None)),
        Act::Sum(name, difference) => Some((name, Some(difference))),
        Act::Take(_) | Act::Strip(_) | Act::None => None,
    })
}

/// A name a keyed op resets, and whether the reset covers the names under it, a strip's.
pub type Reset = (Arc<[u8]>, bool);

/// The name `edit` at `path` in a container of `kind` resets: none for a sum or a reach.
pub fn resets(kind: &Kind, path: &[String], edit: &Edit) -> Result<Option<Reset>, Error> {
    Ok(match plan(kind, path, edit)?.act {
        Act::Put(name, _) | Act::Take(name) => Some((name, false)),
        Act::Strip(prefix) => Some((prefix, true)),
        Act::Sum(..) | Act::None => None,
    })
}

/// Every name `edit` at `path` reads or writes: the heads it defaults and the entry it puts, sums
/// or takes. A strip names none, its prefix being a range.
pub fn names(kind: &Kind, path: &[String], edit: &Edit) -> Result<Option<Vec<Arc<[u8]>>>, Error> {
    let plan = plan(kind, path, edit)?;
    let mut out: Vec<Arc<[u8]>> = plan.heads.into_iter().map(|(name, _)| name).collect();
    match plan.act {
        Act::Put(name, _) | Act::Sum(name, _) | Act::Take(name) => out.push(name),
        Act::Strip(_) => return Ok(None),
        Act::None => {}
    }
    Ok(Some(out))
}

/// Whether `edit` at `path` strips a name and every name under it, for which [`names`] answers
/// none.
pub fn strips(kind: &Kind, path: &[String], edit: &Edit) -> Result<bool, Error> {
    Ok(matches!(spots(kind, path, edit)?.act, Act::Strip(_)))
}

/// Whether `each` finds one of the names [`names`] answers for `edit` at `path`, each spelled in
/// turn into `spelling` rather than allocated: a placement asks this of every op it folds.
pub fn touches(
    kind: &Kind,
    path: &[String],
    edit: &Edit,
    spelling: &mut Vec<u8>,
    each: &mut dyn FnMut(&[u8]) -> bool,
) -> Result<bool, Error> {
    let spots = spots(kind, path, edit)?;
    if matches!(spots.act, Act::Strip(_)) {
        return Ok(false);
    }
    for depth in 1..path.len() {
        spell(path.get(..depth).unwrap_or_default(), None, spelling);
        if each(spelling) {
            return Ok(true);
        }
    }
    if spots.whole {
        spell(path, None, spelling);
        if each(spelling) {
            return Ok(true);
        }
    }
    let (Act::Put(member, _) | Act::Sum(member, _) | Act::Take(member)) = spots.act else {
        return Ok(false);
    };
    spell(path, member, spelling);
    Ok(each(spelling))
}

/// A container of `kind`'s value, from its chunks in directory order: a key, a member or a map no
/// entry reaches is absent, a root its kind's empty value, a cell's null, and a nested container's
/// key its kind's empty value while its entry stands, which the field's render replaces with the
/// container's own (`fold.rs`).
pub fn render(kind: &Kind, slots: &[&Slots]) -> Result<Value, Error> {
    let mut root = kind.empty().unwrap_or(Value::Null);
    for chunk in slots {
        for slot in chunk.live() {
            if let Some(value) = &slot.value {
                place(kind, &mut root, &slot.name, value)?;
            }
        }
    }
    Ok(root)
}

/// A count's entry as the container renders it: the exact integer sum, made a float once
/// (docs/spec/fields/conflicts.yaml, Exact).
fn counted(entry: &Value) -> Result<Value, Error> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "docs/spec/fields/conflicts.yaml, Exact: the sum made a float once, when read"
    )]
    match entry {
        Value::Int64(sum) => Ok(Value::Float64(*sum as f64)),
        _ => Err(unkeyed("count entry that is not an integer sum")),
    }
}

/// The entry `name` holding `value` placed in `at`, a value of `kind`.
fn place(kind: &Kind, at: &mut Value, name: &[u8], value: &Value) -> Result<(), Error> {
    if name.is_empty() && matches!(kind, Kind::Map(_) | Kind::Set) {
        return Ok(());
    }
    match (kind, at) {
        (Kind::Map(_), Value::Object(object)) => {
            let mut reader = Reader::new(name);
            let key = reader
                .text()
                .map_err(|_| unkeyed("name that spells no key"))?;
            let rest = reader.rest();
            match kind.field(key) {
                Some(inner @ (Kind::Map(_) | Kind::Set)) => {
                    if !object.contains_key(key) {
                        object.insert(key, inner.empty().unwrap_or(Value::Null));
                    }
                    let child = object
                        .get_mut(key)
                        .ok_or_else(|| unkeyed("key it placed"))?;
                    place(inner, child, rest, value)
                }
                Some(Kind::Count) if rest.is_empty() => {
                    object.insert(key, counted(value)?);
                    Ok(())
                }
                None | Some(Kind::Cell) if rest.is_empty() => {
                    object.insert(key, value.clone());
                    Ok(())
                }
                Some(inner @ (Kind::Text | Kind::Rich | Kind::List(_) | Kind::Tree(_)))
                    if rest.is_empty() =>
                {
                    object.insert(key, inner.empty().unwrap_or(Value::Null));
                    Ok(())
                }
                _ => Err(unkeyed("name past a plain key")),
            }
        }
        (Kind::Set, Value::Array(members)) => {
            members
                .push(Key::decode(name).ok_or_else(|| unkeyed("set member that spells no value"))?);
            Ok(())
        }
        (Kind::Count, at) if name.is_empty() => {
            *at = counted(value)?;
            Ok(())
        }
        (Kind::Cell, at) if name.is_empty() => {
            *at = value.clone();
            Ok(())
        }
        _ => Err(unkeyed("entry its kind does not hold")),
    }
}

/// The ops that take a container of `kind`, its entries as `slots` holds them in directory order,
/// to `written`, in key order (docs/spec/fields/kinds.yaml, Diff). The entries are read where they
/// stand, found by name through the chunks' pages: no value is rendered or encoded to compare, and
/// no entry collected, so a write costs the keys it walks and the edits it authors.
pub fn diff(kind: &Kind, slots: &[&Slots], written: &Value) -> Result<Vec<Op>, Error> {
    Ok(edits(kind, slots, written)?
        .into_iter()
        .map(|(path, edit)| Op::Keyed {
            item: None,
            path,
            edit,
        })
        .collect())
}

/// [`diff`]'s edits, each with its path: an object item's declared keys take them as ops naming
/// the item (`list.rs`, `nested`).
pub(super) fn edits(
    kind: &Kind,
    slots: &[&Slots],
    written: &Value,
) -> Result<Vec<(Vec<String>, Edit)>, Error> {
    let entries = Entries::new(slots);
    let mut walk = Walk::default();
    walk.at(
        kind,
        Some(Held {
            entries: &entries,
            lo: 0,
            hi: narrow(entries.len()),
            prefix: 0,
        }),
        written,
    )?;
    Ok(walk.out)
}

/// A cell's value where the root holds no entry: its render's null.
static NULL: Value = Value::Null;

/// A container's entries in name order across its chunks, live and dead, numbered from the first.
struct Entries<'a> {
    slots: &'a [&'a Slots],
    /// The entries before each chunk.
    starts: Vec<usize>,
}

impl<'a> Entries<'a> {
    fn new(slots: &'a [&'a Slots]) -> Self {
        let mut starts = Vec::with_capacity(slots.len() + 1);
        let mut total = 0;
        for chunk in slots {
            starts.push(total);
            total += chunk.entries.len();
        }
        starts.push(total);
        Self { slots, starts }
    }

    fn len(&self) -> usize {
        self.starts.last().copied().unwrap_or(0)
    }

    fn get(&self, at: usize) -> Option<&'a Slot> {
        let chunk = self
            .starts
            .partition_point(|start| *start <= at)
            .checked_sub(1)?;
        let first = self.starts.get(chunk).copied()?;
        self.slots.get(chunk)?.entries.get(at - first)
    }

    /// The first of `lo..hi` at which `low` no longer holds, `low` holding for a prefix of them.
    fn partition_point(&self, lo: usize, hi: usize, low: &dyn Fn(&Slot) -> bool) -> usize {
        let (mut lo, mut hi) = (lo, hi);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.get(mid).is_some_and(low) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }
}

/// The entries under one name, in name order: every entry of `lo..hi`, which its first `prefix`
/// bytes open; a dead one is passed over.
#[derive(Clone, Copy)]
struct Held<'h, 'a> {
    entries: &'h Entries<'a>,
    lo: u32,
    hi: u32,
    prefix: u32,
}

/// A place or a length a [`Held`] keeps narrowed, so a map's keys hold half the words each: a
/// container holds far fewer entries than `u32::MAX`.
fn narrow(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

fn wide(at: u32) -> usize {
    usize::try_from(at).unwrap_or(usize::MAX)
}

impl<'h, 'a> Held<'h, 'a> {
    /// Its live entries, each with its number.
    fn live(self) -> impl Iterator<Item = (usize, &'a Slot)> + 'h {
        (wide(self.lo)..wide(self.hi)).filter_map(move |at| {
            self.entries
                .get(at)
                .filter(|slot| slot.value.is_some())
                .map(|slot| (at, slot))
        })
    }

    /// The entry named the prefix itself: a declared map's or set's head, a count's sum, a
    /// cell's or a plain key's value.
    fn own(self) -> Option<(usize, &'a Slot)> {
        self.live()
            .next()
            .filter(|(_, slot)| slot.name.len() == wide(self.prefix))
    }

    /// The entries past the own one: a map's keys, a set's members.
    fn under(self) -> Self {
        Self {
            lo: self.own().map_or(self.lo, |(at, _)| narrow(at + 1)),
            ..self
        }
    }

    /// A plain key's, a cell's or a count's entry, none where the root holds none.
    fn value(self) -> Result<Option<&'a Value>, Error> {
        let mut live = self.live();
        match (live.next(), live.next()) {
            (None, _) => Ok(None),
            (Some((_, slot)), None) if slot.name.len() == wide(self.prefix) => {
                Ok(slot.value.as_ref())
            }
            _ => Err(unkeyed("name past a plain key")),
        }
    }

    /// The live entry at or past `from` below `hi` that opens a key, the key it spells and the
    /// end of the entries under it, which stand together since no key's name is a prefix of
    /// another's; and the end of the entries whose names spell a key of its length.
    fn head(self, from: u32, hi: u32) -> Result<Option<(Head<'a>, u32)>, Error> {
        let Some((first_at, first)) = (Self {
            lo: from,
            hi,
            ..self
        })
        .live()
        .next() else {
            return Ok(None);
        };
        let spelled = first.name.get(wide(self.prefix)..).unwrap_or_default();
        let mut reader = Reader::new(spelled);
        reader
            .u64()
            .map_err(|_| unkeyed("name that spells no key"))?;
        let width = reader.at();
        let mut reader = Reader::new(spelled);
        let key = reader
            .text()
            .map_err(|_| unkeyed("name that spells no key"))?;
        let prefix = wide(self.prefix) + reader.at();
        let named = first.name.get(..prefix).unwrap_or_default();
        let end = self
            .entries
            .partition_point(first_at, wide(hi), &|slot| slot.name.starts_with(named));
        let run = first
            .name
            .get(..wide(self.prefix) + width)
            .unwrap_or_default();
        let run_end = self
            .entries
            .partition_point(first_at, wide(hi), &|slot| slot.name.starts_with(run));
        Ok(Some((
            Head {
                key,
                lo: narrow(first_at),
                end: narrow(end),
                prefix: narrow(prefix),
            },
            narrow(run_end),
        )))
    }
}

/// A key's entries as [`Keyed`] holds them: the key, its entries `lo..end`, and the bytes of
/// their names it spans.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Head<'a> {
    key: &'a str,
    lo: u32,
    end: u32,
    prefix: u32,
}

/// A map's keys in UTF-8 order, each with the entries under it. A name spells its key behind
/// its length, so the entries stand by length, then by bytes: each length's run is in UTF-8
/// order already, and the runs merge through a heap of one head a run, so a walk holds one
/// entry a key length, never one a key.
struct Keyed<'h, 'a> {
    held: Held<'h, 'a>,
    heads: BinaryHeap<Reverse<(Head<'a>, u32)>>,
}

impl<'h, 'a> Keyed<'h, 'a> {
    fn new(held: Held<'h, 'a>) -> Result<Self, Error> {
        let under = held.under();
        let mut heads = BinaryHeap::new();
        let mut at = under.lo;
        while let Some((head, run_end)) = under.head(at, under.hi)? {
            heads.push(Reverse((head, run_end)));
            at = run_end;
        }
        Ok(Self { held: under, heads })
    }

    fn peek(&self) -> Option<(&'a str, Held<'h, 'a>)> {
        self.heads.peek().map(|Reverse((head, _))| {
            (
                head.key,
                Held {
                    entries: self.held.entries,
                    lo: head.lo,
                    hi: head.end,
                    prefix: head.prefix,
                },
            )
        })
    }

    fn advance(&mut self) -> Result<(), Error> {
        if let Some(Reverse((head, run_end))) = self.heads.pop()
            && let Some(next) = self.held.head(head.end, run_end)?
        {
            self.heads.push(Reverse(next));
        }
        Ok(())
    }
}

/// A keyed diff as it walks: the path it stands at and the edits so far.
#[derive(Default)]
struct Walk<'a> {
    path: Vec<&'a str>,
    keys: Vec<u8>,
    out: Vec<(Vec<String>, Edit)>,
}

impl<'a> Walk<'a> {
    fn edit(&mut self, edit: Edit) {
        let path = self.path.iter().map(|key| (*key).to_owned()).collect();
        self.out.push((path, edit));
    }

    /// The edits that take `base` to `written` at the path, a value of `kind`: a count its
    /// difference, a cell its value, a set its removes then its adds by index key, a map each key
    /// in key order, a plain one assigned when its bytes changed and unset when dropped, a
    /// declared one diffed by its kind and unset when dropped; a declared key the base lacks that
    /// its write changes nothing in is reached (docs/spec/fields/kinds.yaml, Unwritten).
    fn at(
        &mut self,
        kind: &Kind,
        base: Option<Held<'_, 'a>>,
        written: &'a Value,
    ) -> Result<(), Error> {
        let before = self.out.len();
        match kind {
            Kind::Count => self.count(base, written)?,
            Kind::Cell => {
                let held = base.map(Held::value).transpose()?.flatten();
                let held = if self.path.is_empty() {
                    Some(held.unwrap_or(&NULL))
                } else {
                    held
                };
                if held.is_none_or(|held| !Values::same(held, written)) {
                    self.edit(Edit::Assign(written.clone()));
                }
            }
            Kind::Set => self.set(base, written)?,
            Kind::Map(_) => self.map(kind, base, written)?,
            Kind::Text | Kind::Rich | Kind::List(_) | Kind::Tree(_) => {}
            Kind::Value => return Err(unkeyed("plain value declared under a map")),
        }
        if base.is_none() && self.out.len() == before && !self.path.is_empty() {
            self.edit(Edit::Reach);
        }
        Ok(())
    }

    fn count(&mut self, base: Option<Held<'_, 'a>>, written: &Value) -> Result<(), Error> {
        let Value::Float64(now) = written else {
            return Err(Error::invalid("a count's value is a number"));
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "docs/spec/fields/conflicts.yaml, Exact: the sum made a float once, when read"
        )]
        let held = match base.map(Held::value).transpose()?.flatten() {
            None => 0.0,
            Some(Value::Int64(sum)) => *sum as f64,
            Some(_) => return Err(unkeyed("count entry that is not an integer sum")),
        };
        let difference = now - held;
        if difference.fract() != 0.0 || difference.abs() >= 9_007_199_254_740_992.0 {
            return Err(Error::invalid(
                "a count changes by an integer: the written value less the base",
            ));
        }
        if difference != 0.0 {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "an integer below 2^53, checked above"
            )]
            self.edit(Edit::Count(difference as i64));
        }
        Ok(())
    }

    /// A set's members against the entries under its name: each written member's index key is
    /// spelled once and found among the held names, and a member is read back from its name. A
    /// member holding a commit timestamp is refused: its key would spell a null, not the stamped
    /// value ([`Values::pending`]).
    fn set(&mut self, base: Option<Held<'_, 'a>>, written: &'a Value) -> Result<(), Error> {
        let Value::Array(items) = written else {
            return Err(Error::invalid("a set's value is an array"));
        };
        let held = base.map(Held::under);
        let (lo, hi, prefix) = held.map_or((0, 0, 0), |held| {
            (wide(held.lo), wide(held.hi), wide(held.prefix))
        });
        let mut kept = Bits::new(hi - lo);
        let mut added: Vec<(usize, usize, &Value)> = Vec::new();
        for item in items {
            if Values::pending(item) {
                return Err(Error::invalid("a set member is never a commit timestamp"));
            }
            let start = self.keys.len();
            Key::write(item, &mut self.keys);
            let spelled = self.keys.get(start..).unwrap_or_default();
            let at = held.map_or(lo, |held| {
                held.entries.partition_point(lo, hi, &|slot| {
                    slot.name.get(prefix..).unwrap_or_default() < spelled
                })
            });
            let found = held.and_then(|held| held.entries.get(at)).filter(|slot| {
                at < hi
                    && slot.value.is_some()
                    && slot.name.get(prefix..).unwrap_or_default() == spelled
            });
            if found.is_some() {
                kept.set(at - lo);
                self.keys.truncate(start);
            } else {
                added.push((start, self.keys.len(), item));
            }
        }
        for (at, slot) in held.into_iter().flat_map(Held::live) {
            if !kept.get(at - lo) {
                let member = Key::decode(slot.name.get(prefix..).unwrap_or_default())
                    .ok_or_else(|| unkeyed("set member that spells no value"))?;
                self.edit(Edit::Remove(member));
            }
        }
        let keys = std::mem::take(&mut self.keys);
        let key = |(start, end, _): &(usize, usize, &Value)| keys.get(*start..*end);
        added.sort_by(|a, b| key(a).cmp(&key(b)));
        added.dedup_by(|a, b| key(a) == key(b));
        for (.., value) in added {
            self.edit(Edit::Add(value.clone()));
        }
        self.keys = keys;
        self.keys.clear();
        Ok(())
    }

    /// A map's held keys and written keys, joined in key order.
    fn map(
        &mut self,
        kind: &Kind,
        base: Option<Held<'_, 'a>>,
        written: &'a Value,
    ) -> Result<(), Error> {
        let Value::Object(now) = written else {
            return Err(Error::invalid("a map's value is an object"));
        };
        let mut was = base.map(Keyed::new).transpose()?;
        let mut now = now.iter().peekable();
        loop {
            let held = was.as_ref().and_then(Keyed::peek);
            let (key, old, new) = match (held, now.peek().copied()) {
                (None, None) => break,
                (Some((held, old)), Some((key, new))) if held == key => {
                    was.as_mut().map(Keyed::advance).transpose()?;
                    now.next();
                    (key, Some(old), Some(new))
                }
                (Some((held, old)), Some((key, _))) if held < key => {
                    was.as_mut().map(Keyed::advance).transpose()?;
                    (held, Some(old), None)
                }
                (Some((held, old)), None) => {
                    was.as_mut().map(Keyed::advance).transpose()?;
                    (held, Some(old), None)
                }
                (_, Some((key, new))) => {
                    now.next();
                    (key, None, Some(new))
                }
            };
            self.path.push(key);
            match (kind.field(key), old, new) {
                (Some(inner), _, Some(new)) => self.at(inner, old, new)?,
                (None, Some(old), Some(new)) => {
                    if !old.value()?.is_some_and(|held| Values::same(held, new)) {
                        self.edit(Edit::Assign(new.clone()));
                    }
                }
                (None, None, Some(new)) => self.edit(Edit::Assign(new.clone())),
                (_, Some(_), None) => self.edit(Edit::Unset),
                (_, None, None) => {}
            }
            self.path.pop();
        }
        Ok(())
    }
}
