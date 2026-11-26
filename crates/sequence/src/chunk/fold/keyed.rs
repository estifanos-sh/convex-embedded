//! A keyed container's fold (`../keyed.rs`): each op in commit order on the entries it names,
//! each chunk read through the directory once a fold.

use std::sync::Arc;

use rustc_hash::FxHashSet;
use value::Value;

use crate::error::Error;

use super::super::directory::Seats;
use super::super::keyed::{Act, Plan, Shelf, Slots, Stood, plan};
use super::super::op::Op;
use super::super::rank::Rank;
use super::{Bound, Doc, Fold, Inc, Touch, unkinded};

#[cold]
#[optimize(size)]
#[inline(never)]
fn unfiled() -> Error {
    Error::mismatch("a keyed chunk the fold read")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unsummed() -> Error {
    Error::mismatch("a count's entry that is not an integer sum within 64 bits")
}

impl Fold<'_> {
    /// One keyed op in commit order, a framed one where its rank stands over the floors it meets
    /// (docs/spec/fields/conflicts.yaml, Framed). While a record is journaled, the entries the op
    /// changes are kept as they stood: what takes a keyed container back over the op.
    pub(super) fn entry_op(&mut self, op: &Op) -> Result<(), Error> {
        let Op::Keyed { path, edit } = op else {
            return Err(unkinded(self.content));
        };
        let plan = plan(&self.kind, path, edit)?;
        let rank = self.rank.map(|rank| rank.at(self.op));
        let keeping = self.journal.is_some();
        let mut stood: Vec<Stood> = Vec::new();
        let mut docs = FxHashSet::default();
        let admitted = match &rank {
            Some(rank) => self.admitted(&plan, rank, &mut docs)?,
            None => true,
        };
        if admitted {
            self.act(plan, rank, keeping.then_some(&mut stood), &mut docs)?;
        }
        if let Some(journal) = self.journal.as_mut() {
            journal.stood.push(stood);
        }
        self.tally(docs);
        Ok(())
    }

    /// Whether an op of `rank` stands over every floor its plan meets: a strip's above each name
    /// it reaches, and the one at the name it writes.
    fn admitted(
        &mut self,
        plan: &Plan<'_>,
        rank: &Rank,
        docs: &mut FxHashSet<Doc>,
    ) -> Result<bool, Error> {
        for (name, _) in &plan.heads {
            let slots = self.file(name, docs)?;
            if slots
                .slot(name)
                .is_some_and(|slot| slot.strip && !rank.admits(slot.floor.as_ref()))
            {
                return Ok(false);
            }
        }
        let name = match &plan.act {
            Act::Put(name, _) | Act::Sum(name, _) | Act::Take(name) | Act::Strip(name) => name,
            Act::None => return Ok(true),
        };
        let slots = self.file(name, docs)?;
        Ok(slots
            .slot(name)
            .is_none_or(|slot| rank.admits(slot.floor.as_ref())))
    }

    fn act(
        &mut self,
        plan: Plan<'_>,
        rank: Option<Rank>,
        mut stood: Option<&mut Vec<Stood>>,
        docs: &mut FxHashSet<Doc>,
    ) -> Result<(), Error> {
        for (name, head) in plan.heads {
            self.trace_name(&name, Touch::Read);
            let number = self.directory.find(&name)?;
            let slots = self.load_slots(number, docs)?;
            if slots.get(&name).is_none() {
                if let Some(stood) = stood.as_deref_mut() {
                    stood.push((Arc::clone(&name), slots.slot(&name).cloned()));
                }
                if slots.reach(name, head) {
                    self.restocked.insert(number);
                }
            }
        }
        match plan.act {
            Act::Put(name, value) => {
                self.trace_name(&name, Touch::Put);
                let number = self.directory.find(&name)?;
                let slots = self.load_slots(number, docs)?;
                if let Some(stood) = stood.as_deref_mut() {
                    stood.push((Arc::clone(&name), slots.slot(&name).cloned()));
                }
                if slots.put(name, value.clone(), rank) {
                    self.restocked.insert(number);
                }
            }
            Act::Sum(name, difference) => {
                self.trace_name(&name, Touch::Sum);
                let number = self.directory.find(&name)?;
                let slots = self.load_slots(number, docs)?;
                let held = match slots.get(&name) {
                    None => 0,
                    Some(Value::Int64(held)) => *held,
                    Some(_) => return Err(unsummed()),
                };
                let sum = held.checked_add(difference).ok_or_else(unsummed)?;
                if let Some(stood) = stood.as_deref_mut() {
                    stood.push((Arc::clone(&name), slots.slot(&name).cloned()));
                }
                if slots.sum(name, sum) {
                    self.restocked.insert(number);
                }
            }
            Act::Take(name) => {
                self.trace_name(&name, Touch::Put);
                let number = self.directory.find(&name)?;
                let slots = self.load_slots(number, docs)?;
                if let Some(stood) = stood.as_deref_mut() {
                    stood.push((Arc::clone(&name), slots.slot(&name).cloned()));
                }
                if slots.take(&name, rank) {
                    self.restocked.insert(number);
                }
            }
            Act::Strip(prefix) => self.strip(prefix, rank, stood, docs)?,
            Act::None => {}
        }
        Ok(())
    }

    /// Every entry under `prefix` taken out, but one a later framed reset of the same principal
    /// left at it or at a name above it (docs/spec/fields/conflicts.yaml, Framed); a framed strip
    /// marks `prefix` with its rank, which covers every name under it, and
    /// keeps the head it held while entries stand under it.
    fn strip(
        &mut self,
        prefix: Arc<[u8]>,
        rank: Option<Rank>,
        mut stood: Option<&mut Vec<Stood>>,
        docs: &mut FxHashSet<Doc>,
    ) -> Result<(), Error> {
        self.trace(Doc::Scan);
        let first = self.directory.find(&prefix)?;
        let head = self.load_slots(first, docs)?.get(&prefix).cloned();
        if let Some(stood) = stood.as_deref_mut()
            && self.load_slots(first, docs)?.slot(&prefix).is_none()
        {
            stood.push((Arc::clone(&prefix), None));
        }
        let mut standing = 0;
        let mut above = Vec::new();
        let mut number = first;
        loop {
            let slots = self.load_slots(number, docs)?;
            if let Some(stood) = stood.as_deref_mut() {
                let from = slots.entries.partition_point(|slot| *slot.name < *prefix);
                stood.extend(
                    slots
                        .entries
                        .get(from..)
                        .unwrap_or_default()
                        .iter()
                        .take_while(|slot| slot.name.starts_with(&prefix))
                        .map(|slot| (Arc::clone(&slot.name), Some(slot.clone()))),
                );
            }
            let (taken, left) = slots.strip(&prefix, rank.as_ref(), &mut above);
            if taken > 0 {
                self.restocked.insert(number);
            }
            standing += left;
            let Some(after) = self.directory.after(number, &prefix) else {
                break;
            };
            number = after;
        }
        if let Some(rank) = rank {
            let kept = if standing > 0 { head.as_ref() } else { None };
            if self
                .load_slots(first, docs)?
                .marked(prefix, rank, true, kept)
            {
                self.restocked.insert(first);
            }
        }
        Ok(())
    }

    /// The chunk that holds `name`, read once a fold.
    fn file(&mut self, name: &[u8], docs: &mut FxHashSet<Doc>) -> Result<&mut Slots, Error> {
        let number = self.directory.find(name)?;
        self.load_slots(number, docs)
    }

    fn load_slots(&mut self, number: Inc, docs: &mut FxHashSet<Doc>) -> Result<&mut Slots, Error> {
        docs.insert(Doc::Slots(number));
        self.trace(Doc::Slots(number));
        if !self.slots.contains_key(&number) {
            let slots = if let Some(slots) = self.seen_slots.remove(&number) {
                slots
            } else {
                self.reads += 1;
                self.reader.slots(number)?
            };
            self.slots.insert(number, slots);
            self.filed.push(number);
        }
        self.slots.get_mut(&number).ok_or_else(unfiled)
    }

    /// Every chunk an op changed, one past `bound`'s bytes split in two by name, new numbers
    /// counted from `next`.
    pub(super) fn restock(
        &mut self,
        bound: &Bound,
        next: &mut Inc,
        version: u32,
        splits: &mut usize,
    ) -> Result<Vec<Slots>, Error> {
        let mut queue = std::mem::take(&mut self.filed);
        queue.retain(|number| self.restocked.contains(number));
        let mut out = Vec::new();
        let mut seats = Seats::default();
        while let Some(number) = queue.pop() {
            let Some(mut slots) = self.slots.remove(&number) else {
                continue;
            };
            if slots.entries.len() >= 2 && bound.passed(|| Ok(slots.encode().len()))? {
                let half = slots.entries.split_off(slots.entries.len() / 2);
                let first = half
                    .first()
                    .map(|slot| slot.name.to_vec())
                    .ok_or_else(unfiled)?;
                *next += 1;
                seats.split(
                    number,
                    Shelf {
                        number: *next,
                        first,
                        version,
                        entries: 0,
                    },
                );
                *splits += 1;
                queue.push(number);
                queue.push(*next);
                self.slots.insert(*next, Slots::new(*next, half));
                self.slots.insert(number, slots);
                continue;
            }
            let held = seats.shelf(&mut self.directory, number)?;
            held.version = version;
            held.entries = u32::try_from(slots.entries.len()).unwrap_or(u32::MAX);
            out.push(slots);
        }
        self.directory.seat(seats)?;
        Ok(out)
    }
}
