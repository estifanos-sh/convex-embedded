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
use value::{Object, Reader, Refusal, Value, Writer as Bytes};

use crate::error::Error;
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

    pub fn write(&self, out: &mut Bytes) {
        out.count(self.entries.len());
        let mut prev: &[u8] = &[];
        for slot in &self.entries {
            let shared = prev
                .iter()
                .zip(&slot.name)
                .take_while(|(a, b)| a == b)
                .count();
            out.count(shared);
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
            let shared = reader.count()?;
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
fn unbuilt() -> Error {
    Error::mismatch("the chunk core does not fold keyed values yet")
}

/// A container of `kind`'s value, from its chunks in directory order.
pub fn render(kind: &Kind, slots: &[&Slots]) -> Result<Value, Error> {
    let _ = (kind, slots);
    Err(unbuilt())
}

/// The ops that take `view` to `written`, a container of `kind`.
pub fn diff(kind: &Kind, view: &Value, written: &Value) -> Result<Vec<Op>, Error> {
    let _ = (kind, view, written);
    Err(unbuilt())
}

/// The plain keys of an object written from `was` to `now`: each a changed key's value, none for
/// one `now` drops, in key order.
pub(super) fn object(was: &Object, now: &Object) -> Vec<(String, Option<Value>)> {
    let _ = (was, now);
    Vec::new()
}
