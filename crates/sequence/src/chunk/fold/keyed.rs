//! A keyed container's fold (`../keyed.rs`): each op in commit order on the entries it names,
//! each chunk read through the directory once a fold.

use rustc_hash::FxHashSet;
use value::Value;

use crate::error::Error;

use super::super::directory::Seats;
use super::super::keyed::{Act, Shelf, Slots, Stood, plan};
use super::super::op::Op;
use super::{Bound, Doc, Fold, Inc, Touch, labeled, unkinded};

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
    /// One keyed op in commit order. While a record is journaled, the entries the op replaces or
    /// removes are kept as they stood: what takes a keyed container back over the op, beside the
    /// heads it put, and the name it adds is [`reaches`]'s.
    pub(super) fn entry_op(&mut self, op: &Op) -> Result<(), Error> {
        let Op::Keyed { path, edit } = op else {
            return Err(unkinded(self.content));
        };
        let plan = plan(&self.kind, path, edit)?;
        let keeping = self.journal.is_some();
        let mut stood: Vec<Stood> = Vec::new();
        let mut docs = FxHashSet::default();
        for (name, head) in plan.heads {
            self.trace(Doc::Name(labeled(&name), Touch::Read));
            let number = self.directory.find(&name)?;
            let slots = self.load_slots(number, &mut docs)?;
            if slots.get(&name).is_none() {
                if keeping {
                    stood.push((name.clone(), None));
                }
                if slots.put(name, head.clone()) {
                    self.restocked.insert(number);
                }
            }
        }
        match plan.act {
            Act::Put(name, value) => {
                self.trace(Doc::Name(labeled(&name), Touch::Put));
                let number = self.directory.find(&name)?;
                let slots = self.load_slots(number, &mut docs)?;
                if keeping && let Some(prior) = slots.get(&name) {
                    stood.push((name.clone(), Some(prior.clone())));
                }
                if slots.put(name, value.clone()) {
                    self.restocked.insert(number);
                }
            }
            Act::Sum(name, difference) => {
                self.trace(Doc::Name(labeled(&name), Touch::Sum));
                let number = self.directory.find(&name)?;
                let slots = self.load_slots(number, &mut docs)?;
                let held = match slots.get(&name) {
                    None => 0,
                    Some(Value::Int64(held)) => *held,
                    Some(_) => return Err(unsummed()),
                };
                let sum = held.checked_add(difference).ok_or_else(unsummed)?;
                if keeping && let Some(prior) = slots.get(&name) {
                    stood.push((name.clone(), Some(prior.clone())));
                }
                if slots.put(name, Value::Int64(sum)) {
                    self.restocked.insert(number);
                }
            }
            Act::Take(name) => {
                self.trace(Doc::Name(labeled(&name), Touch::Put));
                let slots = self.file(&name, &mut docs)?;
                if keeping && let Some(prior) = slots.get(&name) {
                    stood.push((name.clone(), Some(prior.clone())));
                }
                if slots.take(&name) {
                    self.restock_at(&name)?;
                }
            }
            Act::Strip(prefix) => {
                self.trace(Doc::Scan);
                let mut number = self.directory.find(&prefix)?;
                loop {
                    let slots = self.load_slots(number, &mut docs)?;
                    if keeping {
                        let from = slots
                            .entries
                            .partition_point(|slot| slot.name.as_slice() < prefix.as_slice());
                        stood.extend(
                            slots
                                .entries
                                .get(from..)
                                .unwrap_or_default()
                                .iter()
                                .take_while(|slot| slot.name.starts_with(&prefix))
                                .map(|slot| (slot.name.clone(), Some(slot.value.clone()))),
                        );
                    }
                    if slots.strip(&prefix) > 0 {
                        self.restocked.insert(number);
                    }
                    let Some(after) = self.directory.after(number, &prefix) else {
                        break;
                    };
                    number = after;
                }
            }
            Act::None => {}
        }
        if let Some(journal) = self.journal.as_mut() {
            journal.stood.push(stood);
        }
        self.tally(docs);
        Ok(())
    }

    /// The chunk that holds `name`, read once a fold.
    fn file(&mut self, name: &[u8], docs: &mut FxHashSet<Doc>) -> Result<&mut Slots, Error> {
        let number = self.directory.find(name)?;
        self.load_slots(number, docs)
    }

    fn restock_at(&mut self, name: &[u8]) -> Result<(), Error> {
        self.restocked.insert(self.directory.find(name)?);
        Ok(())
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
                    .map(|slot| slot.name.clone())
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
