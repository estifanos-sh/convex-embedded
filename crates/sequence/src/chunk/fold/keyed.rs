//! A keyed container's fold (`../keyed.rs`): each op in commit order on the entries it names,
//! each chunk read through the directory once a fold.

use rustc_hash::FxHashSet;
use value::Value;

use crate::error::Error;

use super::super::directory::Seats;
use super::super::keyed::{Act, Shelf, Slots, Stood, plan};
use super::super::op::Op;
use super::{Bound, Doc, Fold, Inc, unkinded};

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
    /// One keyed op in commit order.
    pub(super) fn entry_op(&mut self, op: &Op) -> Result<(), Error> {
        let Op::Keyed { path, edit } = op else {
            return Err(unkinded(self.content));
        };
        let plan = plan(&self.kind, path, edit)?;
        let mut docs = FxHashSet::default();
        for (name, head) in plan.heads {
            let number = self.directory.find(&name)?;
            let slots = self.load_slots(number, &mut docs)?;
            if slots.get(&name).is_none() && slots.put(name, head) {
                self.restocked.insert(number);
            }
        }
        match plan.act {
            Act::Put(name, value) => {
                let number = self.directory.find(&name)?;
                if self.load_slots(number, &mut docs)?.put(name, value) {
                    self.restocked.insert(number);
                }
            }
            Act::Sum(name, difference) => {
                let number = self.directory.find(&name)?;
                let slots = self.load_slots(number, &mut docs)?;
                let held = match slots.get(&name) {
                    None => 0,
                    Some(Value::Int64(held)) => *held,
                    Some(_) => return Err(unsummed()),
                };
                let sum = held.checked_add(difference).ok_or_else(unsummed)?;
                if slots.put(name, Value::Int64(sum)) {
                    self.restocked.insert(number);
                }
            }
            Act::Take(name) => {
                if self.file(&name, &mut docs)?.take(&name) {
                    self.restock_at(&name)?;
                }
            }
            Act::Strip(prefix) => {
                let mut number = self.directory.find(&prefix)?;
                loop {
                    let slots = self.load_slots(number, &mut docs)?;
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
        self.tally(docs);
        Ok(())
    }

    /// The entries `op` names as the fold holds them now, by name: what takes a keyed container
    /// back over it.
    pub fn entries(&mut self, op: &Op) -> Result<Vec<Stood>, Error> {
        let Op::Keyed { path, edit } = op else {
            return Err(unkinded(self.content));
        };
        let plan = plan(&self.kind, path, edit)?;
        let mut docs = FxHashSet::default();
        let mut names: Vec<Vec<u8>> = plan.heads.into_iter().map(|(name, _)| name).collect();
        let mut out = Vec::new();
        match plan.act {
            Act::Put(name, _) | Act::Sum(name, _) | Act::Take(name) => names.push(name),
            Act::Strip(prefix) => {
                let mut number = self.directory.find(&prefix)?;
                loop {
                    let slots = self.load_slots(number, &mut docs)?;
                    let from = slots
                        .entries
                        .partition_point(|slot| slot.name.as_slice() < prefix.as_slice());
                    out.extend(
                        slots
                            .entries
                            .get(from..)
                            .unwrap_or_default()
                            .iter()
                            .take_while(|slot| slot.name.starts_with(&prefix))
                            .map(|slot| (slot.name.clone(), Some(slot.value.clone()))),
                    );
                    let Some(after) = self.directory.after(number, &prefix) else {
                        break;
                    };
                    number = after;
                }
            }
            Act::None => {}
        }
        for name in names {
            let value = self.file(&name, &mut docs)?.get(&name).cloned();
            out.push((name, value));
        }
        Ok(out)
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
