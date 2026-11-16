//! Keyed values (build2.md §6: an object, a set and a count keep their representation, the last
//! folded standing and a count a sum of differences): a map's keys, a set's members, a count and a
//! cell, at any depth of declared maps, are the entries of one container ordered by their names,
//! in chunks a directory finds by their first name, so an op reads the entries it names, whatever
//! else the container holds.
//!
//! A name spells a path, `lp(key)` a step, so no name of one key is a prefix of another's; a set's
//! member adds its index key (`crate::key`), so a set's members follow its own name in Convex's
//! value order. A declared map's or set's own name holds a null while it stands, so one later rows
//! emptied renders empty (docs/spec/fields/kinds.yaml, Unwritten); a count's holds its sum, a
//! cell's and a plain key's their value.
//!
//! Folded in commit order (docs/spec/fields/conflicts.yaml, Keyed): an assign, an unset, an add and
//! a remove each leave what the last committed one wrote, and a count adds its difference to the
//! sum, as Convex's own `n + d` does in commit order, so it is exact while the sum is an integer
//! within 2^53 (docs/spec/fields/conflicts.yaml, Exact). Every op but an unset reaches the declared
//! maps and the set on its path; an unset takes its name and every name under it.
//!
//! The diff is the object law a list item's set shares (`list.rs`): a plain key assigned when its
//! bytes changed and unset when dropped, a declared key diffed by its kind
//! (docs/spec/fields/kinds.yaml, Diff).
//!
//! ```text
//! slots     = uv(n) (uv(shared) lp(rest) value)*   -- in name order, each against the one before
//! directory = uv(n) (u32(chunk) lp(first) u32(version) u32(entries))*
//! change    = uv(steps) lp(key)* edit
//! edit      = 0 value | 1 | 2 zig(difference) | 3 value | 4 value | 5
//!             -- assign, unset, count, add, remove, reach
//! ```

use std::cmp::Ordering;

use rustc_hash::FxHashMap;
use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::error::Error;
use crate::key::Key;
use crate::schema::Kind;

use super::key::Inc;
use super::op::Op;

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
            2 => Self::Count(reader.i64()?),
            3 => Self::Add(Value::read(reader)?),
            4 => Self::Remove(Value::read(reader)?),
            _ => Self::Reach,
        })
    }
}

/// One entry: its name and its value.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub name: Vec<u8>,
    pub value: Value,
}

/// A chunk of a keyed container: its entries in name order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slots {
    pub number: Inc,
    pub entries: Vec<Slot>,
}

impl Slots {
    #[must_use]
    pub const fn new(number: Inc, entries: Vec<Slot>) -> Self {
        Self { number, entries }
    }

    fn search(&self, name: &[u8]) -> Result<usize, usize> {
        self.entries
            .binary_search_by(|slot| slot.name.as_slice().cmp(name))
    }

    #[must_use]
    pub fn get(&self, name: &[u8]) -> Option<&Value> {
        self.search(name)
            .ok()
            .and_then(|at| self.entries.get(at))
            .map(|slot| &slot.value)
    }

    /// `name` holding `value`; answers whether the entries changed.
    pub fn put(&mut self, name: &[u8], value: Value) -> bool {
        match self.search(name) {
            Ok(at) => match self.entries.get_mut(at) {
                Some(slot) if slot.value.encode() != value.encode() => {
                    slot.value = value;
                    true
                }
                _ => false,
            },
            Err(at) => {
                self.entries.insert(
                    at,
                    Slot {
                        name: name.to_vec(),
                        value,
                    },
                );
                true
            }
        }
    }

    /// Every entry whose name `prefix` opens taken out; answers how many.
    pub fn strip(&mut self, prefix: &[u8]) -> usize {
        let from = self
            .entries
            .partition_point(|slot| slot.name.as_slice() < prefix);
        let to = from
            + self
                .entries
                .get(from..)
                .unwrap_or_default()
                .iter()
                .take_while(|slot| slot.name.starts_with(prefix))
                .count();
        self.entries.drain(from..to);
        to - from
    }

    /// `name` taken out; answers whether it stood.
    pub fn take(&mut self, name: &[u8]) -> bool {
        self.search(name).is_ok_and(|at| {
            self.entries.remove(at);
            true
        })
    }

    pub fn write(&self, out: &mut Bytes) {
        out.count(self.entries.len());
        let mut prev: &[u8] = &[];
        for slot in &self.entries {
            let shared = prev
                .iter()
                .zip(&slot.name)
                .take_while(|(a, b)| a == b)
                .count();
            out.u32(u32::try_from(shared).unwrap_or(u32::MAX));
            out.bytes(slot.name.get(shared..).unwrap_or_default());
            slot.value.write(out);
            prev = &slot.name;
        }
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        self.write(&mut out);
        out.finish()
    }

    pub fn read(reader: &mut Reader<'_>, number: Inc) -> Result<Self, Refusal> {
        let n = reader.count()?;
        let mut entries: Vec<Slot> = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            let at = reader.at();
            let shared = usize::try_from(reader.u32()?).unwrap_or(usize::MAX);
            let rest = reader.slice()?;
            let prev = entries.last().map_or(&[][..], |slot| slot.name.as_slice());
            let Some(head) = prev.get(..shared) else {
                return Err(reader.refusal_at(at, "a name sharing no more than the one before"));
            };
            let mut name = Vec::with_capacity(shared + rest.len());
            name.extend_from_slice(head);
            name.extend_from_slice(rest);
            if name.as_slice() <= prev && !entries.is_empty() {
                return Err(reader.refusal_at(at, "names in order"));
            }
            entries.push(Slot {
                name,
                value: Value::read(reader)?,
            });
        }
        Ok(Self { number, entries })
    }

    pub fn decode(bytes: &[u8], number: Inc) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let slots = Self::read(&mut reader, number)?;
        reader.finish()?;
        Ok(slots)
    }
}

/// One chunk as the directory names it: its number, the least name it may hold, the fold that
/// last wrote it and its entries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Shelf {
    pub number: Inc,
    pub first: Vec<u8>,
    pub version: u32,
    pub entries: u32,
}

/// A keyed container's directory: its chunks in name order, the first holding every name below
/// the second's first, and each chunk's place in that order by its number.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Directory {
    shelves: Vec<Shelf>,
    ranks: FxHashMap<Inc, usize>,
}

impl Directory {
    #[must_use]
    pub fn new(shelves: Vec<Shelf>) -> Self {
        let ranks = shelves
            .iter()
            .enumerate()
            .map(|(rank, shelf)| (shelf.number, rank))
            .collect();
        Self { shelves, ranks }
    }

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

    #[must_use]
    pub fn shelves(&self) -> &[Shelf] {
        &self.shelves
    }

    /// The chunk that holds `name` if any does.
    pub fn find(&self, name: &[u8]) -> Result<Inc, Error> {
        let at = self
            .shelves
            .partition_point(|shelf| shelf.first.as_slice().cmp(name) != Ordering::Greater);
        self.shelves
            .get(at.saturating_sub(1))
            .map(|shelf| shelf.number)
            .ok_or_else(unshelved)
    }

    /// The chunk after `number`, if it holds names `prefix` opens.
    #[must_use]
    pub fn after(&self, number: Inc, prefix: &[u8]) -> Option<Inc> {
        let rank = self.ranks.get(&number)?;
        self.shelves
            .get(rank + 1)
            .filter(|shelf| shelf.first.starts_with(prefix))
            .map(|shelf| shelf.number)
    }

    pub fn shelf(&mut self, number: Inc) -> Result<&mut Shelf, Error> {
        let rank = self.ranks.get(&number).copied().ok_or_else(unshelved)?;
        self.shelves.get_mut(rank).ok_or_else(unshelved)
    }

    /// A chunk split after `number`, the new one holding names from `made`'s first.
    pub fn seat(&mut self, number: Inc, made: Shelf) -> Result<(), Error> {
        let at = self.ranks.get(&number).copied().ok_or_else(unshelved)? + 1;
        self.shelves.insert(at, made);
        for (rank, shelf) in self.shelves.iter().enumerate().skip(at) {
            self.ranks.insert(shelf.number, rank);
        }
        Ok(())
    }

    pub fn write(&self, out: &mut Bytes) {
        out.count(self.shelves.len());
        for shelf in &self.shelves {
            out.u32(shelf.number);
            out.bytes(&shelf.first);
            out.u32(shelf.version);
            out.u32(shelf.entries);
        }
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let n = reader.count()?;
        let mut shelves = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            shelves.push(Shelf {
                number: reader.u32()?,
                first: reader.bytes()?,
                version: reader.u32()?,
                entries: reader.u32()?,
            });
        }
        Ok(Self::new(shelves))
    }
}

#[cold]
#[inline(never)]
fn unshelved() -> Error {
    Error::mismatch("a keyed container's directory holds no chunk")
}

#[cold]
#[inline(never)]
fn unkeyed(what: &str) -> Error {
    Error::mismatch(format!("a keyed container's {what}"))
}

#[cold]
#[inline(never)]
fn unbuilt() -> Error {
    Error::mismatch("a text, list or tree inside a keyed container: the chunk core keys none")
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

/// A set member's name under its set's.
fn member(set: &[u8], value: &Value) -> Vec<u8> {
    let mut out = set.to_vec();
    Key::write(value, &mut out);
    out
}

/// What a fold does at a keyed op's names: put each head where none stands, then its act.
pub(super) struct Plan {
    pub heads: Vec<(Vec<u8>, Value)>,
    pub act: Act,
}

pub(super) enum Act {
    Put(Vec<u8>, Value),
    /// A count's sum moved by its difference.
    Sum(Vec<u8>, i64),
    Take(Vec<u8>),
    /// A name and every name under it.
    Strip(Vec<u8>),
    None,
}

/// A declared map's or set's head: it stands while the key does.
const HEAD: Value = Value::Null;

/// The plan of `edit` at `path` in a container of `kind`: the heads of the declared maps above it
/// and of the map or set it reaches, and what it does there.
pub(super) fn plan(kind: &Kind, path: &[String], edit: &Edit) -> Result<Plan, Error> {
    let mut heads = Vec::new();
    let mut at = Some(kind);
    for (depth, key) in path.iter().enumerate() {
        let Some(map @ Kind::Map(_)) = at else {
            return Err(unkeyed("path through a key that is not a declared map"));
        };
        if depth > 0 {
            heads.push((name(path.get(..depth).unwrap_or_default()), HEAD));
        }
        at = map.field(key);
    }
    let here = name(path);
    let act = match (at, edit) {
        (None | Some(Kind::Cell), Edit::Assign(value)) => Act::Put(here, value.clone()),
        (_, Edit::Unset) if !path.is_empty() => Act::Strip(here),
        (Some(Kind::Count), Edit::Count(difference)) => Act::Sum(here, *difference),
        (Some(Kind::Count), Edit::Reach) if !path.is_empty() => Act::Sum(here, 0),
        (Some(Kind::Set), Edit::Add(value) | Edit::Remove(value)) => {
            let named = member(&here, value);
            if !path.is_empty() {
                heads.push((here, HEAD));
            }
            match edit {
                Edit::Add(_) => Act::Put(named, value.clone()),
                _ => Act::Take(named),
            }
        }
        (Some(Kind::Map(_) | Kind::Set), Edit::Reach) if !path.is_empty() => {
            heads.push((here, HEAD));
            Act::None
        }
        (Some(Kind::Text | Kind::Rich | Kind::List(_) | Kind::Tree(_) | Kind::Value), _) => {
            return Err(unbuilt())
        }
        _ => return Err(unkeyed("edit its key does not take")),
    };
    Ok(Plan { heads, act })
}

/// A container of `kind`'s value, from its chunks in directory order: a key, a member or a map no
/// entry reaches is absent, a root its kind's empty value, a cell's null.
pub fn render(kind: &Kind, slots: &[&Slots]) -> Result<Value, Error> {
    let mut root = kind.empty().unwrap_or(Value::Null);
    for chunk in slots {
        for slot in &chunk.entries {
            place(kind, &mut root, &slot.name, &slot.value)?;
        }
    }
    Ok(root)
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
                None | Some(Kind::Count | Kind::Cell) if rest.is_empty() => {
                    object.insert(key, value.clone());
                    Ok(())
                }
                Some(Kind::Text | Kind::Rich | Kind::List(_) | Kind::Tree(_) | Kind::Value) => {
                    Err(unbuilt())
                }
                _ => Err(unkeyed("name past a plain key")),
            }
        }
        (Kind::Set, Value::Array(members)) => {
            members.push(value.clone());
            Ok(())
        }
        (Kind::Count | Kind::Cell, at) if name.is_empty() => {
            *at = value.clone();
            Ok(())
        }
        _ => Err(unkeyed("entry its kind does not hold")),
    }
}

/// The ops that take `view` to `written`, a container of `kind`, in key order
/// (docs/spec/fields/kinds.yaml, Diff).
pub fn diff(kind: &Kind, view: &Value, written: &Value) -> Result<Vec<Op>, Error> {
    let mut out = Vec::new();
    changes(kind, &mut Vec::new(), Some(view), written, &mut out)?;
    Ok(out
        .into_iter()
        .map(|(path, edit)| Op::Keyed { path, edit })
        .collect())
}

/// The edits that take `base` to `written` at `path`, a value of `kind`: a count its difference,
/// a cell its value, a set its removes then its adds by index key, a map each key in key order, a
/// plain one assigned when its bytes changed and unset when dropped, a declared one diffed by its
/// kind and unset when dropped; a declared key the base lacks that its write changes nothing in
/// is reached (docs/spec/fields/kinds.yaml, Unwritten). A list item's sets are a map's
/// (`list.rs`).
pub(super) fn changes(
    kind: &Kind,
    path: &mut Vec<String>,
    base: Option<&Value>,
    written: &Value,
    out: &mut Vec<(Vec<String>, Edit)>,
) -> Result<(), Error> {
    let before = out.len();
    match kind {
        Kind::Count => {
            let Value::Float64(now) = written else {
                return Err(Error::invalid("a count's value is a number"));
            };
            let held = match base {
                None => 0.0,
                Some(Value::Float64(held)) => *held,
                Some(_) => return Err(unkeyed("count that is not a number")),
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
                out.push((path.clone(), Edit::Count(difference as i64)));
            }
        }
        Kind::Cell => {
            if base.is_none_or(|base| base.encode() != written.encode()) {
                out.push((path.clone(), Edit::Assign(written.clone())));
            }
        }
        Kind::Set => {
            let Value::Array(items) = written else {
                return Err(Error::invalid("a set's value is an array"));
            };
            let held = match base {
                None => &[][..],
                Some(Value::Array(held)) => held.as_slice(),
                Some(_) => return Err(unkeyed("set that is not an array")),
            };
            let wanted = keyed(items);
            let had = keyed(held);
            for (key, value) in &had {
                if wanted
                    .binary_search_by(|(held, _)| held.as_slice().cmp(key))
                    .is_err()
                {
                    out.push((path.clone(), Edit::Remove((*value).clone())));
                }
            }
            for (key, value) in &wanted {
                if had
                    .binary_search_by(|(held, _)| held.as_slice().cmp(key))
                    .is_err()
                {
                    out.push((path.clone(), Edit::Add((*value).clone())));
                }
            }
        }
        Kind::Map(_) => {
            let Value::Object(now) = written else {
                return Err(Error::invalid("a map's value is an object"));
            };
            let was = match base {
                None => None,
                Some(Value::Object(was)) => Some(was),
                Some(_) => return Err(unkeyed("map that is not an object")),
            };
            let mut keys: Vec<&str> = was
                .iter()
                .flat_map(|was| was.keys())
                .chain(now.keys())
                .collect();
            keys.sort_unstable();
            keys.dedup();
            for key in keys {
                let (old, new) = (was.and_then(|was| was.get(key)), now.get(key));
                path.push(key.to_owned());
                match (kind.field(key), old, new) {
                    (Some(inner), _, Some(new)) => changes(inner, path, old, new, out)?,
                    (None, Some(old), Some(new)) if old.encode() == new.encode() => {}
                    (None, _, Some(new)) => out.push((path.clone(), Edit::Assign(new.clone()))),
                    (_, Some(_), None) => out.push((path.clone(), Edit::Unset)),
                    (_, None, None) => {}
                }
                path.pop();
            }
        }
        Kind::Text | Kind::Rich | Kind::List(_) | Kind::Tree(_) | Kind::Value => {
            return Err(unbuilt());
        }
    }
    if base.is_none() && out.len() == before && !path.is_empty() {
        out.push((path.clone(), Edit::Reach));
    }
    Ok(())
}

/// A set's members by index key, in key order, each once.
fn keyed(members: &[Value]) -> Vec<(Vec<u8>, &Value)> {
    let mut out: Vec<(Vec<u8>, &Value)> = members
        .iter()
        .map(|member| (Key::of(member), member))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}
