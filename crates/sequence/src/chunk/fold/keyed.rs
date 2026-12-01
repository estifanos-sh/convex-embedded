//! A keyed container's fold (`../keyed.rs`): each op in commit order on the entries it names,
//! each chunk read through the directory once a fold.

use std::sync::Arc;

use value::Value;

use crate::error::Error;
use crate::schema::Kind;

use super::super::directory::Seats;
use super::super::keyed::{Act, Plan, Shelf, Slots, least, plan};
use super::super::op::Op;
use super::super::rank::Rank;
use super::{Bound, Doc, Fold, Inc, Touch, Touched, unkinded};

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
    /// (docs/spec/fields/conflicts.yaml, Framed).
    pub(super) fn entry_op(&mut self, op: &Op) -> Result<(), Error> {
        let Op::Keyed {
            item: None,
            path,
            edit,
        } = op
        else {
            return Err(unkinded(self.content));
        };
        let plan = plan(self.kind, path, edit)?;
        let rank = self.rank.map(|rank| rank.at(self.op));
        let mut docs = std::mem::take(&mut self.docs);
        let admitted = match &rank {
            Some(rank) => self.admitted(&plan, rank, &mut docs)?,
            None => true,
        };
        if admitted {
            self.act(plan, rank, &mut docs)?;
        }
        self.tally(&mut docs);
        self.docs = docs;
        Ok(())
    }

    /// Whether an op of `rank` stands over every floor its plan meets: a strip's above each name
    /// it reaches, and the one at the name it writes.
    fn admitted(
        &mut self,
        plan: &Plan<'_>,
        rank: &Rank,
        docs: &mut Touched,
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

    fn act(&mut self, plan: Plan<'_>, rank: Option<Rank>, docs: &mut Touched) -> Result<(), Error> {
        for (name, head) in plan.heads {
            self.trace_name(&name, Touch::Read);
            let number = self.directory.find(&name)?;
            let slots = self.load_slots(number, docs)?;
            if slots.get(&name).is_none() && slots.reach(name, head) {
                self.restocked.insert(number);
            }
        }
        match plan.act {
            Act::Put(name, value) => {
                self.trace_name(&name, Touch::Put);
                let number = self.directory.find(&name)?;
                let slots = self.load_slots(number, docs)?;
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
                if slots.sum(name, sum) {
                    self.restocked.insert(number);
                }
            }
            Act::Take(name) => {
                self.trace_name(&name, Touch::Put);
                let number = self.directory.find(&name)?;
                let slots = self.load_slots(number, docs)?;
                if slots.take(&name, rank) {
                    self.restocked.insert(number);
                }
            }
            Act::Strip(prefix) => self.strip(prefix, rank, docs)?,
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
        docs: &mut Touched,
    ) -> Result<(), Error> {
        self.trace(Doc::Scan);
        let first = self.directory.find(&prefix)?;
        let head = self.load_slots(first, docs)?.get(&prefix).cloned();
        let mut standing = 0;
        let mut above = Vec::new();
        let mut number = first;
        loop {
            let slots = self.load_slots(number, docs)?;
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

    /// The item kind of a list's or tree's fold, whose object items declare keys of it.
    pub(super) fn item_kind(&self) -> Result<&Kind, Error> {
        match self.kind {
            Kind::List(item) | Kind::Tree(item) => Ok(item),
            _ => Err(unkinded(self.content)),
        }
    }

    /// The chunk that holds `name`, read once a fold.
    fn file(&mut self, name: &[u8], docs: &mut Touched) -> Result<&mut Slots, Error> {
        let number = self.directory.find(name)?;
        self.load_slots(number, docs)
    }

    fn load_slots(&mut self, number: Inc, docs: &mut Touched) -> Result<&mut Slots, Error> {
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

    /// Every chunk an op changed into `out`, one past `bound`'s bytes split in two by name, new
    /// numbers counted from `next`.
    pub(super) fn restock(
        &mut self,
        bound: &Bound,
        next: &mut Inc,
        version: u32,
        splits: &mut usize,
        out: &mut Vec<Slots>,
    ) -> Result<(), Error> {
        let mut queue = std::mem::take(&mut self.filed);
        queue.retain(|number| self.restocked.contains(number));
        let mut seats = Seats::default();
        while let Some(number) = queue.pop() {
            let Some(mut slots) = self.slots.remove(&number) else {
                continue;
            };
            slots.collect(&self.fronts);
            if slots.entries.len() >= 2 && bound.passed(|| Ok(slots.measured()))? {
                let half = slots.entries.split_off(slots.entries.len() / 2);
                let low = slots.entries.last().ok_or_else(unfiled)?;
                let high = half.first().ok_or_else(unfiled)?;
                let first = least(&low.name, &high.name);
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
                self.slots.insert(
                    *next,
                    Slots {
                        number: *next,
                        entries: half,
                        marks: slots.marks.clone(),
                    },
                );
                self.slots.insert(number, slots);
                continue;
            }
            let entries = u32::try_from(slots.entries.len()).unwrap_or(u32::MAX);
            seats.shelf(&mut self.directory, number, |held| {
                held.version = version;
                held.entries = entries;
            })?;
            out.push(slots);
        }
        self.directory.seat(seats)?;
        self.filed = queue;
        Ok(())
    }
}

/// `plan` at `rank` on the entries of one object item's declared keys, as [`Fold::entry_op`] does
/// on a keyed container's: none where a floor it meets outranks it
/// (docs/spec/fields/conflicts.yaml, Framed). Answers whether an entry changed.
pub(super) fn apply(slots: &mut Slots, plan: Plan<'_>, rank: Option<Rank>) -> Result<bool, Error> {
    if let Some(rank) = &rank {
        let outranked = |name: &[u8], strip: bool| {
            slots
                .slot(name)
                .is_some_and(|slot| (slot.strip || !strip) && !rank.admits(slot.floor.as_ref()))
        };
        if plan.heads.iter().any(|(name, _)| outranked(name, true)) {
            return Ok(false);
        }
        match &plan.act {
            Act::Put(name, _) | Act::Sum(name, _) | Act::Take(name) | Act::Strip(name)
                if outranked(name, false) =>
            {
                return Ok(false);
            }
            _ => {}
        }
    }
    let mut changed = false;
    for (name, head) in plan.heads {
        if slots.get(&name).is_none() {
            changed |= slots.reach(name, head);
        }
    }
    changed |= match plan.act {
        Act::Put(name, value) => slots.put(name, value.clone(), rank),
        Act::Sum(name, difference) => {
            let held = match slots.get(&name) {
                None => 0,
                Some(Value::Int64(held)) => *held,
                Some(_) => return Err(unsummed()),
            };
            let sum = held.checked_add(difference).ok_or_else(unsummed)?;
            slots.sum(name, sum)
        }
        Act::Take(name) => slots.take(&name, rank),
        Act::Strip(prefix) => {
            let head = slots.get(&prefix).cloned();
            let (taken, left) = slots.strip(&prefix, rank.as_ref(), &mut Vec::new());
            let marked = rank.is_some_and(|rank| {
                slots.marked(
                    prefix,
                    rank,
                    true,
                    if left > 0 { head.as_ref() } else { None },
                )
            });
            taken > 0 || marked
        }
        Act::None => false,
    };
    Ok(changed)
}
