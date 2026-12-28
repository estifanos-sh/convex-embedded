//! docs/spec/fields/kinds.yaml, Unwritten, Composed, Diff; docs/spec/fields/conflicts.yaml, Keyed, Exact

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
use super::rank::Rank;

/// docs/spec/fields/conflicts.yaml, Exact
const EXACT: u64 = 1 << 53;

#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Assign(Value),
    Unset,
    /// docs/spec/fields/conflicts.yaml, Keyed
    Count(i64),
    Add(Value),
    Remove(Value),
    Reach,
    /// docs/spec/fields/conflicts.yaml, Framed
    Over(i64, Option<Rank>),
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
            Self::Over(difference, floor) => {
                out.u32(6);
                out.i64(*difference);
                out.option(floor.as_ref(), &mut |out, floor| floor.write(out));
            }
        }
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(match reader.tag(7)? {
            0 => Self::Assign(Value::read(reader)?),
            1 => Self::Unset,
            2 => Self::Count(Self::difference(reader)?),
            3 => Self::Add(Value::read(reader)?),
            4 => Self::Remove(Value::read(reader)?),
            5 => Self::Reach,
            _ => Self::Over(Self::difference(reader)?, reader.option(&mut Rank::read)?),
        })
    }

    /// docs/spec/fields/conflicts.yaml, Exact
    fn difference(reader: &mut Reader<'_>) -> Result<i64, Refusal> {
        let at = reader.at();
        let difference = reader.i64()?;
        if difference.unsigned_abs() >= EXACT {
            return Err(reader.refusal_at(at, "a count's difference within 2^53 - 1"));
        }
        Ok(difference)
    }
}

/// docs/spec/fields/conflicts.yaml, Framed
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub name: Arc<[u8]>,
    pub value: Option<Value>,
    pub floor: Option<Rank>,
    pub strip: bool,
}

impl Slot {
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

/// docs/spec/fields/conflicts.yaml, Framed
fn floored(held: &Slot, rank: Option<Rank>, strip: bool) -> (Option<Rank>, bool) {
    match rank {
        Some(rank) if rank.moves(held.floor.as_ref()) => (Some(rank), strip),
        _ => (held.floor, held.strip),
    }
}

const VALUED: u32 = 1;
const FLOORED: u32 = 2;
const STRIPPED: u32 = 4;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slots {
    pub number: Inc,
    pub entries: Pages<Slot>,
}

impl Weighed for Slot {
    fn bytes(&self, prev: Option<&Self>) -> usize {
        let mut out = Bytes::measure();
        self.write(&mut out, prev.map_or(&[][..], |prev| &*prev.name));
        out.size()
    }
}

impl Slot {
    fn outranks(&self, prefix: &[u8], rank: Option<Rank>) -> bool {
        *self.name != *prefix && rank.is_some_and(|rank| !rank.admits(self.floor.as_ref()))
    }

    fn write(&self, out: &mut Bytes, prev: &[u8]) {
        let shared = prev
            .iter()
            .zip(self.name.iter())
            .take_while(|(a, b)| a == b)
            .count();
        out.u32(u32::try_from(shared).unwrap_or(u32::MAX));
        out.bytes(self.name.get(shared..).unwrap_or_default());
        let tag = if self.value.is_some() { VALUED } else { 0 }
            | if self.floor.is_some() { FLOORED } else { 0 }
            | if self.strip { STRIPPED } else { 0 };
        out.u32(tag);
        if let Some(value) = &self.value {
            value.write(out);
        }
        if let Some(floor) = &self.floor {
            floor.write(out);
        }
    }
}

impl Slots {
    #[must_use]
    pub fn new(number: Inc, entries: Vec<Slot>) -> Self {
        Self {
            number,
            entries: Pages::from(entries),
        }
    }

    fn search(&self, name: &[u8]) -> Result<usize, usize> {
        self.entries.binary_search_by(|slot| (*slot.name).cmp(name))
    }

    #[must_use]
    pub fn get(&self, name: &[u8]) -> Option<&Value> {
        self.slot(name).and_then(|slot| slot.value.as_ref())
    }

    #[must_use]
    pub fn slot(&self, name: &[u8]) -> Option<&Slot> {
        self.search(name).ok().and_then(|at| self.entries.get(at))
    }

    pub fn live(&self) -> impl Iterator<Item = &Slot> {
        self.entries.iter().filter(|slot| slot.value.is_some())
    }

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

    pub fn mark(&mut self, name: Arc<[u8]>, rank: Rank, strip: bool) -> bool {
        match self.search(&name) {
            Ok(at) => {
                self.entries.update(at, |slot| {
                    let (floor, strip) = floored(slot, Some(rank), strip);
                    let same = slot.floor == floor && slot.strip == strip;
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
                        value: None,
                        floor: Some(rank),
                        strip,
                    },
                );
                true
            }
        }
    }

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
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        self.write(&mut out);
        out.finish()
    }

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
            if tag > VALUED | FLOORED | STRIPPED
                || tag & (VALUED | FLOORED) == 0
                || (tag & STRIPPED != 0 && tag & FLOORED == 0)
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
        Ok(Self {
            number,
            entries: entries.finish(),
        })
    }

    pub fn decode(bytes: &[u8], number: Inc) -> Result<Self, Refusal> {
        Reader::whole(bytes, |reader| Self::read(reader, number))
    }
}

/// docs/spec/fields/conflicts.yaml, Framed
pub(super) struct Unset<'a> {
    kind: &'a Kind,
    prefix: &'a [u8],
    rank: Option<Rank>,
    standing: Vec<Arc<[u8]>>,
    over: Option<Arc<[u8]>>,
}

impl<'a> Unset<'a> {
    pub(super) const fn new(kind: &'a Kind, prefix: &'a [u8], rank: Option<Rank>) -> Self {
        Self {
            kind,
            prefix,
            rank,
            standing: Vec::new(),
            over: None,
        }
    }

    fn start(&self, slots: &Slots) -> usize {
        slots
            .entries
            .partition_point(|slot| *slot.name < *self.prefix)
    }

    /// docs/engineering/size.yaml, Resident
    pub(super) fn survey(&mut self, slots: &Slots) {
        let from = self.start(slots);
        self.standing.extend(
            slots
                .entries
                .range(from..slots.entries.len())
                .take_while(|slot| slot.name.starts_with(self.prefix))
                .filter(|slot| slot.outranks(self.prefix, self.rank))
                .map(|slot| Arc::clone(&slot.name)),
        );
    }

    /// docs/engineering/size.yaml, Resident
    pub(super) fn sweep(&mut self, slots: &mut Slots) -> bool {
        let mut taken = false;
        let mut at = self.start(slots);
        while let Some(slot) = slots.entries.get(at) {
            if !slot.name.starts_with(self.prefix) {
                break;
            }
            let under = self
                .over
                .as_ref()
                .is_some_and(|over| slot.name.starts_with(over));
            let outranks = slot.outranks(self.prefix, self.rank);
            if outranks && slot.strip && !under {
                self.over = Some(Arc::clone(&slot.name));
            }
            let kept = outranks || under || self.holds(&slot.name);
            let floored = slot
                .floor
                .is_some_and(|floor| self.rank.is_none_or(|rank| !rank.moves(Some(&floor))));
            if kept {
                at += 1;
            } else if floored {
                if slot.value.is_some() {
                    slots.entries.update(at, |slot| slot.value = None);
                    taken = true;
                }
                at += 1;
            } else {
                slots.entries.remove(at);
                taken = true;
            }
        }
        taken
    }

    /// docs/spec/fields/conflicts.yaml, Framed
    fn holds(&self, head: &[u8]) -> bool {
        let next = self.standing.partition_point(|name| **name < *head);
        self.standing
            .get(next)
            .is_some_and(|name| heads(self.kind, name).any(|held| held == head))
    }
}

/// docs/spec/fields/kinds.yaml, Composed
fn heads<'n>(kind: &Kind, name: &'n [u8]) -> impl Iterator<Item = &'n [u8]> {
    let mut reader = Reader::new(name);
    let mut at = Some(kind);
    std::iter::from_fn(move || {
        let Some(map @ Kind::Map(_)) = at else {
            return None;
        };
        at = map.field(reader.text().ok()?);
        name.get(..reader.at())
            .filter(|head| head.len() < name.len())
    })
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

pub type Directory = directory::Directory<Vec<u8>>;

impl Directory {
    #[must_use]
    pub fn empty(number: Inc) -> Self {
        Self::new(vec![Shelf {
            number,
            first: Vec::new(),
            version: 0,
            entries: 0,
        }])
    }

    #[must_use]
    pub fn after(&self, number: Inc, prefix: &[u8]) -> Option<Inc> {
        self.next(number)
            .filter(|shelf| shelf.first.starts_with(prefix))
            .map(|shelf| shelf.number)
    }
}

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

#[must_use]
pub fn name(path: &[String]) -> Vec<u8> {
    let mut out = Bytes::new();
    for key in path {
        out.str(key);
    }
    out.finish()
}

pub(crate) fn named(path: &[String], value: Option<&Value>) -> Arc<[u8]> {
    let (set, member) = measured(path, value);
    let mut out: Arc<[u8]> = std::iter::repeat_n(0, set + member).collect();
    if let Some(room) = Arc::get_mut(&mut out) {
        fill(path, value, room, set);
    }
    out
}

fn spell(path: &[String], value: Option<&Value>, out: &mut Vec<u8>) {
    let (set, member) = measured(path, value);
    out.clear();
    out.resize(set + member, 0);
    fill(path, value, out, set);
}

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

pub(super) struct Plan<'a> {
    pub heads: Vec<(Arc<[u8]>, &'a Value)>,
    pub act: Act<'a>,
}

impl Plan<'_> {
    pub(super) fn aim(&self) -> Option<&Arc<[u8]>> {
        self.act
            .name()
            .or_else(|| self.heads.last().map(|(name, _)| name))
    }
}

pub(super) enum Act<'a, N = Arc<[u8]>> {
    Put(N, &'a Value),
    Sum(N, i64),
    Over(N, i64, Option<Rank>),
    Take(N),
    Strip(N),
    None,
}

impl<N> Act<'_, N> {
    pub(super) const fn name(&self) -> Option<&N> {
        match self {
            Self::Put(name, _)
            | Self::Sum(name, _)
            | Self::Over(name, ..)
            | Self::Take(name)
            | Self::Strip(name) => Some(name),
            Self::None => None,
        }
    }
}

struct Spots<'a> {
    whole: bool,
    act: Act<'a, Option<&'a Value>>,
}

static HEAD: Value = Value::Null;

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
        Act::Over(member, difference, floor) => Act::Over(named(path, member), difference, floor),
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
        (Some(Kind::Count), Edit::Over(difference, floor)) => {
            (false, Act::Over(None, *difference, *floor))
        }
        (Some(Kind::Set), Edit::Add(value)) => (!path.is_empty(), Act::Put(Some(value), &HEAD)),
        (Some(Kind::Set), Edit::Remove(value)) => (!path.is_empty(), Act::Take(Some(value))),
        (Some(Kind::Map(_) | Kind::Set), Edit::Reach) if !path.is_empty() => (true, Act::None),
        _ => return Err(unkeyed("edit its key does not take")),
    };
    Ok(Spots { whole, act })
}

pub type Reached = (Arc<[u8]>, Option<i64>);

pub fn reaches(kind: &Kind, path: &[String], edit: &Edit) -> Result<Option<Reached>, Error> {
    Ok(match plan(kind, path, edit)?.act {
        Act::Put(name, _) => Some((name, None)),
        Act::Sum(name, difference) | Act::Over(name, difference, _) => {
            Some((name, Some(difference)))
        }
        Act::Take(_) | Act::Strip(_) | Act::None => None,
    })
}

pub type Reset = (Arc<[u8]>, bool);

pub fn resets(kind: &Kind, path: &[String], edit: &Edit) -> Result<Option<Reset>, Error> {
    Ok(match plan(kind, path, edit)?.act {
        Act::Put(name, _) | Act::Take(name) => Some((name, false)),
        Act::Strip(prefix) => Some((prefix, true)),
        Act::Sum(..) | Act::Over(..) | Act::None => None,
    })
}

/// docs/spec/fields/held.yaml, Reranked
pub fn resets_one(kind: &Kind, path: &[String], edit: &Edit) -> Result<bool, Error> {
    let spots = spots(kind, path, edit)?;
    if spots.whole {
        return Ok(false);
    }
    Ok(match spots.act {
        Act::Put(..) | Act::Take(_) => true,
        Act::Strip(None) => {
            let mut at = Some(kind);
            for key in path {
                at = at.and_then(|kind| kind.field(key));
            }
            matches!(at, None | Some(Kind::Cell | Kind::Count))
        }
        Act::Strip(Some(_)) | Act::Sum(..) | Act::Over(..) | Act::None => false,
    })
}

pub fn names(kind: &Kind, path: &[String], edit: &Edit) -> Result<Option<Vec<Arc<[u8]>>>, Error> {
    let plan = plan(kind, path, edit)?;
    let mut out: Vec<Arc<[u8]>> = plan.heads.into_iter().map(|(name, _)| name).collect();
    match plan.act {
        Act::Put(name, _) | Act::Sum(name, _) | Act::Over(name, ..) | Act::Take(name) => {
            out.push(name);
        }
        Act::Strip(_) => return Ok(None),
        Act::None => {}
    }
    Ok(Some(out))
}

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
    let (Act::Put(member, _) | Act::Sum(member, _) | Act::Over(member, ..) | Act::Take(member)) =
        spots.act
    else {
        return Ok(false);
    };
    spell(path, member, spelling);
    Ok(each(spelling))
}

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

/// docs/spec/fields/conflicts.yaml, Exact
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

/// docs/spec/fields/kinds.yaml, Diff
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

static NULL: Value = Value::Null;

struct Entries<'a> {
    slots: &'a [&'a Slots],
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

#[derive(Clone, Copy)]
struct Held<'h, 'a> {
    entries: &'h Entries<'a>,
    lo: u32,
    hi: u32,
    prefix: u32,
}

fn narrow(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

fn wide(at: u32) -> usize {
    usize::try_from(at).unwrap_or(usize::MAX)
}

impl<'h, 'a> Held<'h, 'a> {
    fn live(self) -> impl Iterator<Item = (usize, &'a Slot)> + 'h {
        (wide(self.lo)..wide(self.hi)).filter_map(move |at| {
            self.entries
                .get(at)
                .filter(|slot| slot.value.is_some())
                .map(|slot| (at, slot))
        })
    }

    fn own(self) -> Option<(usize, &'a Slot)> {
        self.live()
            .next()
            .filter(|(_, slot)| slot.name.len() == wide(self.prefix))
    }

    fn under(self) -> Self {
        Self {
            lo: self.own().map_or(self.lo, |(at, _)| narrow(at + 1)),
            ..self
        }
    }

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

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Head<'a> {
    key: &'a str,
    lo: u32,
    end: u32,
    prefix: u32,
}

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

    /// docs/spec/fields/kinds.yaml, Unwritten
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
        // docs/spec/fields/conflicts.yaml, Framed
        if difference != 0.0 || (base.is_none() && !self.path.is_empty()) {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "an integer below 2^53, checked above"
            )]
            self.edit(Edit::Count(difference as i64));
        }
        Ok(())
    }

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
