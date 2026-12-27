//! docs/engineering/shape.yaml, Engines

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, btree_map};

use value::Value;
#[cfg(feature = "component")]
use value::{Reader, Refusal, Writer as Bytes};

use super::{Bound, Fold, Folded, Split, inc_of, length, sized, unkeyed};
use crate::chunk::codec::Chunk;
use crate::chunk::items::{Ids, ItemId, Placed};
use crate::chunk::key::{Inc, Tie, Who};
use crate::chunk::keyed::{Edit, Slots};
use crate::chunk::op::Op;
use crate::chunk::text::Span;
use crate::chunk::values::{Applied, Counts, Valued, Values};
use crate::chunk::{Chosen, ChosenSet};
use crate::error::Error;

/// docs/spec/fields/log.yaml, Valued
#[derive(Clone, Debug, Default)]
pub(crate) struct Residue {
    pub(crate) chunks: Vec<Inc>,
    pub(crate) ids: Vec<Inc>,
    pub(crate) changed: BTreeSet<Inc>,
    pub(crate) slots: Vec<Inc>,
    pub(crate) restocked: BTreeSet<Inc>,
    pub(crate) values: BTreeSet<Inc>,
    pub(crate) counts: BTreeMap<u32, i64>,
    pub(crate) given: BTreeSet<u32>,
}

#[cfg(feature = "component")]
impl Residue {
    pub(crate) fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let chunks = numbers(reader)?;
        let ids = numbers(reader)?;
        let changed = numbers(reader)?.into_iter().collect();
        let slots = numbers(reader)?;
        let restocked = numbers(reader)?.into_iter().collect();
        let values = numbers(reader)?.into_iter().collect();
        let mut counts = BTreeMap::new();
        for _ in 0..reader.count()? {
            counts.insert(reader.u32()?, reader.i64()?);
        }
        let given = numbers(reader)?.into_iter().collect();
        Ok(Self {
            chunks,
            ids,
            changed,
            slots,
            restocked,
            values,
            counts,
            given,
        })
    }

    pub(crate) fn write(&self, out: &mut Bytes) {
        number(out, self.chunks.iter());
        number(out, self.ids.iter());
        number(out, self.changed.iter());
        number(out, self.slots.iter());
        number(out, self.restocked.iter());
        number(out, self.values.iter());
        out.count(self.counts.len());
        for (id, count) in &self.counts {
            out.u32(*id);
            out.i64(*count);
        }
        number(out, self.given.iter());
    }
}

impl Residue {
    /// docs/spec/fields/log.yaml, Paged
    pub(crate) fn untouched(&self) -> bool {
        self.chunks.is_empty()
            && self.ids.is_empty()
            && self.changed.is_empty()
            && self.slots.is_empty()
            && self.restocked.is_empty()
            && self.values.is_empty()
            && self.counts.is_empty()
    }

    fn counted(&self) -> Counts {
        Counts {
            counts: self.counts.clone(),
            given: self.given.iter().copied().collect(),
        }
    }
}

#[cfg(feature = "component")]
pub(crate) fn numbers(reader: &mut Reader<'_>) -> Result<Vec<u32>, Refusal> {
    let count = reader.count()?;
    let mut out = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        out.push(reader.u32()?);
    }
    Ok(out)
}

#[cfg(feature = "component")]
pub(crate) fn number<'a>(out: &mut Bytes, numbers: impl ExactSizeIterator<Item = &'a u32>) {
    out.count(numbers.len());
    for each in numbers {
        out.u32(*each);
    }
}

/// docs/engineering/shape.yaml, Engines
pub(crate) enum Kept<'a> {
    Chunk(&'a Chunk),
    Ids(&'a Ids),
    Slots(&'a Slots),
    Values(&'a Values),
}

struct Taken {
    value: Value,
    dropped: bool,
    keys: BTreeSet<String>,
}

fn added(op: &Op) -> i64 {
    match op {
        Op::Insert { text, .. } => length(text.len()),
        Op::Put { items, .. } | Op::Nest { items, .. } => {
            items.iter().map(|item| sized(&item.value)).sum()
        }
        Op::Mark { value, .. } | Op::Set { value, .. } => value.as_ref().map_or_default(sized),
        Op::Keyed {
            edit: Edit::Assign(value) | Edit::Add(value),
            ..
        } => sized(value),
        _ => 0,
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn unlent() -> Error {
    Error::missing("a document the call did not lend")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn absent() -> Error {
    Error::mismatch("a part or document the call names")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unrouted(inc: Inc) -> Error {
    Error::mismatch(format!("sequence: the router holds no incarnation {inc}"))
}

impl Fold<'_> {
    /// docs/engineering/shape.yaml, Engines; docs/spec/fields/log.yaml, Valued
    pub(crate) fn resume(&mut self, residue: &Residue) {
        self.resumed = residue.chunks.iter().copied().collect();
        self.changed = residue.changed.iter().copied().collect();
        self.restocked = residue.restocked.iter().copied().collect();
        self.counts = residue.counted();
    }

    pub(crate) fn reload(&mut self, residue: &Residue) -> Result<(), Error> {
        self.resume(residue);
        for &inc in &residue.chunks {
            self.load(inc)?;
        }
        for &number in &residue.ids {
            self.ids
                .take(number, &mut self.reads, &mut || self.reader.ids(number))?;
        }
        for &number in &residue.slots {
            self.slots
                .take(number, &mut self.reads, &mut || self.reader.slots(number))?;
        }
        for &number in &residue.values {
            self.values
                .take(number, &mut self.reads, &mut || self.reader.values(number))?;
        }
        Ok(())
    }

    /// docs/engineering/shape.yaml, Engines
    pub(crate) fn residue(&self, before: &Residue) -> Residue {
        let appended = |before: &[Inc], taken: &[Inc]| {
            let known: ChosenSet<Inc> = before.iter().copied().collect();
            let mut out = before.to_vec();
            out.extend(taken.iter().copied().filter(|each| !known.contains(each)));
            out
        };
        Residue {
            chunks: appended(&before.chunks, &self.held.order),
            ids: appended(&before.ids, &self.ids.order),
            changed: self.changed.iter().copied().collect(),
            slots: appended(&before.slots, &self.slots.order),
            restocked: self.restocked.iter().copied().collect(),
            values: before
                .values
                .iter()
                .chain(self.values.held.keys())
                .copied()
                .collect(),
            counts: self.counts.counts.clone(),
            given: self.counts.given.iter().copied().collect(),
        }
    }

    /// docs/spec/fields/log.yaml, Valued
    pub(crate) const fn shelved(&self) -> &Valued {
        &self.valued
    }

    /// docs/engineering/shape.yaml, Engines
    pub(crate) fn kept(&self) -> Result<Vec<Kept<'_>>, Error> {
        let mut out = Vec::with_capacity(
            self.held.order.len()
                + self.ids.order.len()
                + self.slots.order.len()
                + self.values.held.len(),
        );
        for &inc in &self.held.order {
            out.push(Kept::Chunk(self.held.get(inc).ok_or_else(absent)?));
        }
        for &number in &self.ids.order {
            out.push(Kept::Ids(self.ids.get(number).ok_or_else(absent)?));
        }
        for &number in &self.slots.order {
            out.push(Kept::Slots(self.slots.get(number).ok_or_else(absent)?));
        }
        for values in self.values.held.values() {
            out.push(Kept::Values(values));
        }
        Ok(out)
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub(crate) fn beside(
        &mut self,
        span: &Span,
        names: &[u32],
        tables: &mut BTreeMap<Inc, BTreeMap<u32, Tie>>,
    ) -> Result<Vec<Inc>, Error> {
        let mut pieces = Vec::new();
        self.current(span, names, &mut pieces)?;
        let mut incs = Vec::with_capacity(pieces.len());
        for piece in &pieces {
            let inc = inc_of(&piece.run)?;
            if !self.router.holds(inc) {
                return Err(unrouted(inc));
            }
            if let btree_map::Entry::Vacant(vacant) = tables.entry(inc) {
                let table = vacant.insert(BTreeMap::new());
                for seg in &self.held(&piece.run)?.text.segs {
                    for element in seg.run.iter() {
                        if let (Some(author), Some(tie)) = (element.author(), element.tie())
                            && let Who::Index(index) = author.who()
                        {
                            table.insert(index, tie);
                        }
                    }
                }
            }
            incs.push(inc);
        }
        Ok(incs)
    }

    /// docs/spec/fields/log.yaml, Bounded
    pub(crate) fn judge(
        &mut self,
        ops: &[Op],
        names: &[u32],
        text: bool,
    ) -> Result<(bool, i64), Error> {
        let mut held = false;
        let mut bytes = 0;
        let mut pieces: Vec<Span> = Vec::new();
        let mut taken: Chosen<ItemId, Taken> = Chosen::default();
        for op in ops {
            let (spans, places) = match op {
                Op::Insert { spans, .. } | Op::Put { spans, .. } | Op::Nest { spans, .. } => {
                    (spans.as_slice(), true)
                }
                Op::Delete { spans } if text => (spans.as_slice(), false),
                _ => (&[][..], false),
            };
            for span in spans {
                pieces.clear();
                self.current(span, names, &mut pieces)?;
                for piece in &pieces {
                    let inc = self.held(&piece.run)?.inc;
                    let chunk = self.held.get(inc).ok_or_else(absent)?;
                    let found = chunk.text.held(&self.router, piece)?;
                    if places {
                        held |= !found.pieces.is_empty();
                        continue;
                    }
                    for each in found.pieces.iter() {
                        let seg = chunk.text.segs.get(each.index).ok_or_else(absent)?;
                        bytes -= length(seg.part(each.from, each.from + each.len).text.len());
                    }
                }
            }
            match op {
                Op::Drop { items } => {
                    for id in items.ids() {
                        self.taking(id.resolved(names)?, None, &mut taken)?;
                    }
                }
                Op::Set { id, key, .. } => {
                    self.taking(id.resolved(names)?, Some(key), &mut taken)?;
                }
                _ => {}
            }
            bytes += added(op);
        }
        for each in taken.into_values() {
            if each.dropped {
                bytes -= sized(&each.value);
                continue;
            }
            let Value::Object(fields) = &each.value else {
                continue;
            };
            for key in &each.keys {
                bytes -= fields.get(key).map_or_default(sized);
            }
        }
        Ok((held, bytes))
    }

    fn taking(
        &mut self,
        id: ItemId,
        key: Option<&String>,
        taken: &mut Chosen<ItemId, Taken>,
    ) -> Result<(), Error> {
        let noted = match taken.entry(id) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(free) => {
                let Some(value) = self.item(id)? else {
                    return Ok(());
                };
                free.insert(Taken {
                    value,
                    dropped: false,
                    keys: BTreeSet::new(),
                })
            }
        };
        match key {
            None => noted.dropped = true,
            Some(key) => {
                noted.keys.insert(key.clone());
            }
        }
        Ok(())
    }

    fn indexed_entry(&mut self, id: ItemId) -> Result<Option<Placed>, Error> {
        let number = self.index.find(&id)?;
        let ids = self
            .ids
            .peek(number, &mut self.reads, &mut || self.reader.ids(number))?;
        Ok(ids.get(&id).cloned())
    }

    fn item(&mut self, id: ItemId) -> Result<Option<Value>, Error> {
        let Some(placed) = self.indexed_entry(id)? else {
            return Ok(None);
        };
        let span = Span {
            run: placed.run,
            off: placed.off,
            len: 1,
        };
        let mut pieces = Vec::new();
        self.current(&span, &[], &mut pieces)?;
        let (Some(key), true) = (pieces.pop(), pieces.is_empty()) else {
            return Err(unkeyed());
        };
        let inc = inc_of(&key.run)?;
        let mut chunk = self
            .held
            .peek(inc, &mut self.reads, &mut || self.reader.read(inc))?
            .clone();
        chunk.item(&self.router, &key, |item| item.value.clone())
    }

    /// docs/spec/fields/log.yaml, Keeps
    pub(crate) fn stands(&mut self, id: ItemId) -> Result<bool, Error> {
        Ok(self.indexed_entry(id)?.is_some())
    }
}

/// docs/spec/fields/log.yaml, Valued
pub(crate) fn valued(
    folded: &mut Folded,
    read: &mut dyn FnMut(Inc) -> Result<Values, Error>,
    bound: &Bound,
    version: u32,
    next: &mut Inc,
) -> Result<Applied, Error> {
    if folded.counts.is_empty() {
        return Ok(Applied::default());
    }
    let held = &folded.values;
    folded.valued.apply(
        &folded.counts,
        &mut |number| {
            held.iter()
                .find(|values| values.number == number)
                .cloned()
                .map_or_else(|| read(number), Ok)
        },
        &mut Split::Past { bound, next },
        version,
    )
}

/// docs/spec/fields/log.yaml, Bounded
pub(crate) fn unjudged<'o>(
    ops: impl Iterator<Item = &'o Op>,
    names: &[u32],
    under: &[(ItemId, i64)],
) -> Result<i64, Error> {
    if under.is_empty() {
        return Ok(0);
    }
    let mut dropped = ChosenSet::default();
    for op in ops {
        if let Op::Drop { items } = op {
            for id in items.ids() {
                dropped.insert(id.resolved(names)?);
            }
        }
    }
    Ok(under
        .iter()
        .filter(|(id, _)| !dropped.contains(id))
        .map(|(_, bytes)| bytes)
        .sum())
}
