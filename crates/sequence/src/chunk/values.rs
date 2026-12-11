//! docs/spec/fields/log.yaml, Valued, Parted

use std::collections::BTreeMap;
use std::collections::btree_map::Entry as Held;

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::error::Error;

use super::codec::Chunk;
use super::fold::Split;
use super::key::Inc;
use super::{Chosen, ChosenSet};

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: u32,
    pub refs: u32,
    pub value: Value,
}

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

    #[must_use]
    pub fn get(&self, id: u32) -> Option<&Value> {
        self.entries
            .binary_search_by_key(&id, |entry| entry.id)
            .ok()
            .and_then(|at| self.entries.get(at))
            .map(|entry| &entry.value)
    }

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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shelf {
    pub number: Inc,
    pub first: u32,
    pub version: u32,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Valued {
    pub given: u32,
    pub shelves: Vec<Shelf>,
}

#[derive(Clone, Debug, Default)]
pub struct Counts {
    pub counts: BTreeMap<u32, i64>,
    pub given: ChosenSet<u32>,
}

impl Counts {
    pub fn count(&mut self, chunk: &Chunk, by: i64) {
        let mut named = ChosenSet::default();
        for stretch in &chunk.marks.stretches {
            if named.insert(stretch.id) {
                *self.counts.entry(stretch.id).or_default() += by;
            }
        }
    }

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

#[derive(Debug, Default)]
pub struct Applied {
    pub written: Vec<Values>,
    pub dropped: Vec<Inc>,
}

impl Valued {
    pub fn give(&mut self, last: u32) -> u32 {
        self.given = self.given.max(last) + 1;
        self.given
    }

    #[must_use]
    pub fn find(&self, id: u32) -> Option<Inc> {
        let at = self.shelves.partition_point(|shelf| shelf.first <= id);
        self.shelves
            .get(at.saturating_sub(1))
            .map(|shelf| shelf.number)
    }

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
