//! A rich text's mark values, held once a field (docs/spec/fields/log.yaml, Valued): a mark op's
//! value takes the id of an equal value of its key the chars it paints touch or cover, or else is
//! given an id when it is folded, past every id the field gave, and entered in the last value
//! chunk; a chunk's mark section names the id, never the value, so a chunk's bytes are its
//! chars and keys whatever its marks hold. Each value stands in an entry of a value chunk with the
//! number of stored chunks that name it, value chunks in id order beside the router (`Valued`),
//! each found by the least id it may hold, so a fold reads only the value chunks of the ids it
//! touched. A container is born with one value chunk, and its last is never dropped.
//!
//! ```text
//! values = uv(n) (uv(id − previous id) uv(refs) value)*          -- in id order
//! valued = uv(given) uv(n) (u32(chunk) u32(first) u32(version))*  -- the control's, a rich text's
//! ```
//!
//! A fold's finish counts, for each id, the chunks naming it that it wrote less those it read
//! ([`Counts`]), and [`Valued::apply`] adds the counts to the entries: an entry whose count falls
//! to none, a value the fold gave that no chunk it wrote names among them, leaves, and a value
//! chunk left empty leaves the directory and the store, so dropping a value costs the chunks that
//! stopped naming it. A value chunk past the bound splits in halves by id, a value past it alone in its chunk,
//! which Parted cuts as it cuts every document (docs/spec/fields/log.yaml, Parted).
//! `packages/embedded/src/sequence/chunk/values.ts` is the same.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry as Held;

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::error::Error;

use super::codec::Chunk;
use super::fold::Split;
use super::key::Inc;
use super::{Chosen, ChosenSet};

/// One value: its id, the chunks that name it, and the value.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: u32,
    pub refs: u32,
    pub value: Value,
}

/// A value chunk: its entries in id order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Values {
    pub number: Inc,
    pub entries: Vec<Entry>,
}

impl Values {
    #[must_use]
    pub const fn new(number: Inc) -> Self {
        Self {
            number,
            entries: Vec::new(),
        }
    }

    /// The value `id` names, if this chunk holds it.
    #[must_use]
    pub fn get(&self, id: u32) -> Option<&Value> {
        self.entries
            .binary_search_by_key(&id, |entry| entry.id)
            .ok()
            .and_then(|at| self.entries.get(at))
            .map(|entry| &entry.value)
    }

    /// The id it names last, none when it holds none.
    #[must_use]
    pub fn last(&self) -> u32 {
        self.entries.last().map_or_default(|entry| entry.id)
    }

    pub fn write(&self, out: &mut Bytes) {
        out.count(self.entries.len());
        let mut last = 0;
        for entry in &self.entries {
            out.u32(entry.id - last);
            out.u32(entry.refs);
            entry.value.write(out);
            last = entry.id;
        }
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        self.write(&mut out);
        out.finish()
    }

    fn measured(&self) -> usize {
        let mut out = Bytes::measure();
        self.write(&mut out);
        out.size()
    }

    pub fn read(reader: &mut Reader<'_>, number: Inc) -> Result<Self, Refusal> {
        let n = reader.count()?;
        let mut entries = Vec::with_capacity(n.min(reader.rest().len()));
        let mut last = 0u32;
        for _ in 0..n {
            let at = reader.at();
            let gap = reader.u32()?;
            let Some(id) = last.checked_add(gap).filter(|_| gap > 0) else {
                return Err(reader.refusal_at(at, "value ids in order from 1"));
            };
            let refs = reader.u32()?;
            entries.push(Entry {
                id,
                refs,
                value: Value::read(reader)?,
            });
            last = id;
        }
        Ok(Self { number, entries })
    }

    pub fn decode(bytes: &[u8], number: Inc) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let values = Self::read(&mut reader, number)?;
        reader.finish()?;
        Ok(values)
    }
}

/// One value chunk as the directory names it: its number, the least id it may hold and the fold
/// that last wrote it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shelf {
    pub number: Inc,
    pub first: u32,
    pub version: u32,
}

/// A rich text's value chunks in id order, and the ids given.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Valued {
    pub given: u32,
    pub shelves: Vec<Shelf>,
}

/// What a fold's finish changes of a rich text's values: the chunks naming each id that it wrote,
/// less those it read, and the ids its ops gave.
#[derive(Clone, Debug, Default)]
pub struct Counts {
    pub counts: BTreeMap<u32, i64>,
    pub given: ChosenSet<u32>,
}

impl Counts {
    /// Each id `chunk` names, counted `by`.
    pub fn count(&mut self, chunk: &Chunk, by: i64) {
        let mut named = ChosenSet::default();
        for stretch in &chunk.marks.stretches {
            if named.insert(stretch.id) {
                *self.counts.entry(stretch.id).or_default() += by;
            }
        }
    }

    /// The ids whose entries a finish changes: each counted, and each given.
    fn changed(&self) -> impl Iterator<Item = (u32, i64)> + '_ {
        self.counts
            .iter()
            .map(|(id, count)| (*id, *count))
            .filter(|(id, count)| *count != 0 || self.given.contains(id))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changed().next().is_none()
    }
}

/// What [`Valued::apply`] wrote: the value chunks it changed or made, and those it emptied.
#[derive(Debug, Default)]
pub struct Applied {
    pub written: Vec<Values>,
    pub dropped: Vec<Inc>,
}

impl Valued {
    /// An id for a value an op gives, past every id given and `last`, the last value chunk's
    /// last.
    pub fn give(&mut self, last: u32) -> u32 {
        self.given = self.given.max(last) + 1;
        self.given
    }

    /// The value chunk that holds `id` if any does.
    #[must_use]
    pub fn find(&self, id: u32) -> Option<Inc> {
        let at = self.shelves.partition_point(|shelf| shelf.first <= id);
        self.shelves
            .get(at.saturating_sub(1))
            .map(|shelf| shelf.number)
    }

    /// The value chunks `counts` reaches: those of each id whose entry it changes.
    #[must_use]
    pub fn reached(&self, counts: &Counts) -> Vec<Inc> {
        let mut out: Vec<Inc> = counts
            .changed()
            .filter_map(|(id, _)| self.find(id))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// `counts` added to the entries `read` answers the value chunks of, an entry left at none
    /// dropped: a chunk `split` passes split in halves by id, each written at `version`; a chunk
    /// left empty dropped, but the directory's only one.
    pub fn apply(
        &mut self,
        counts: &Counts,
        read: &mut dyn FnMut(Inc) -> Result<Values, Error>,
        split: &mut Split<'_>,
        version: u32,
    ) -> Result<Applied, Error> {
        let mut held: BTreeMap<Inc, Values> = BTreeMap::new();
        for (id, count) in counts.changed() {
            let number = self.find(id).ok_or_else(unvalued)?;
            let values = match held.entry(number) {
                Held::Occupied(occupied) => occupied.into_mut(),
                Held::Vacant(vacant) => vacant.insert(read(number)?),
            };
            let at = values
                .entries
                .binary_search_by_key(&id, |entry| entry.id)
                .map_err(|_| unvalued())?;
            let entry = values.entries.get_mut(at).ok_or_else(unvalued)?;
            entry.refs = u32::try_from(i64::from(entry.refs) + count).map_err(|_| unvalued())?;
        }
        for values in held.values_mut() {
            values.entries.retain(|entry| entry.refs > 0);
        }
        let mut out = Applied::default();
        if held.is_empty() {
            return Ok(out);
        }
        let mut count = self.shelves.len();
        let mut placed: Chosen<Inc, Vec<Shelf>> = Chosen::default();
        for (number, values) in held {
            if values.entries.is_empty() && count > 1 {
                count -= 1;
                placed.insert(number, Vec::new());
                out.dropped.push(number);
                continue;
            }
            let mut pending = vec![values];
            let mut made = Vec::new();
            while let Some(mut values) = pending.pop() {
                let next = if values.entries.len() < 2 {
                    None
                } else {
                    split.past(|| Ok(values.measured()))?
                };
                let Some(next) = next else {
                    made.push(values);
                    continue;
                };
                let half = values.entries.split_off(values.entries.len() / 2);
                *next += 1;
                pending.push(Values {
                    number: *next,
                    entries: half,
                });
                pending.push(values);
            }
            count += made.len() - 1;
            placed.insert(
                number,
                made.iter()
                    .map(|values| Shelf {
                        number: values.number,
                        first: values.entries.first().map_or_default(|entry| entry.id),
                        version,
                    })
                    .collect(),
            );
            out.written.extend(made);
        }
        let mut shelves = Vec::with_capacity(count);
        for shelf in self.shelves.drain(..) {
            let Some(mut parts) = placed.remove(&shelf.number) else {
                shelves.push(shelf);
                continue;
            };
            if let Some(part) = parts.first_mut() {
                part.first = shelf.first;
            }
            shelves.extend(parts);
        }
        self.shelves = shelves;
        if !placed.is_empty() {
            return Err(unvalued());
        }
        Ok(out)
    }

    /// A rich text's first value directory: one empty chunk, numbered `number`.
    #[must_use]
    pub fn empty(number: Inc) -> Self {
        Self {
            given: 0,
            shelves: vec![Shelf {
                number,
                first: 1,
                version: 0,
            }],
        }
    }

    pub fn write(&self, out: &mut Bytes) {
        out.u32(self.given);
        out.count(self.shelves.len());
        for shelf in &self.shelves {
            out.u32(shelf.number);
            out.u32(shelf.first);
            out.u32(shelf.version);
        }
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        self.write(&mut out);
        out.finish()
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let given = reader.u32()?;
        let n = reader.count()?;
        let mut shelves = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            shelves.push(Shelf {
                number: reader.u32()?,
                first: reader.u32()?,
                version: reader.u32()?,
            });
        }
        Ok(Self { given, shelves })
    }
}

/// The value `id` names among `values`, value chunks in id order.
pub fn lookup<'a>(values: &[&'a Values], id: u32) -> Result<&'a Value, Error> {
    let at = values.partition_point(|chunk| chunk.entries.last().is_none_or(|last| last.id < id));
    values
        .get(at)
        .and_then(|chunk| chunk.get(id))
        .ok_or_else(unvalued)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unvalued() -> Error {
    Error::mismatch("a mark's value the field's values hold")
}
