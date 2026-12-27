//! docs/spec/fields/kinds.yaml, Diff, Commands

use value::{Limits, Reader, Refusal, Writer as Bytes};

use super::codec::{Names, read_safe, read_slot, slot};
use super::items::ItemId;
use crate::SAFE;
use crate::error::Error;

/// docs/spec/fields/kinds.yaml, Diff
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dropped(Vec<Counted>);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Counted {
    first: ItemId,
    len: u32,
}

impl Counted {
    fn id(self, at: u32) -> Option<ItemId> {
        Some(ItemId {
            author: self.first.author,
            counter: self.first.counter.checked_add(i64::from(at))?,
        })
    }
}

impl FromIterator<ItemId> for Dropped {
    fn from_iter<I: IntoIterator<Item = ItemId>>(ids: I) -> Self {
        let mut runs: Vec<Counted> = Vec::new();
        for id in ids {
            match runs.last_mut() {
                Some(run) if run.id(run.len) == Some(id) => run.len += 1,
                _ => runs.push(Counted { first: id, len: 1 }),
            }
        }
        Self(runs)
    }
}

impl Dropped {
    pub fn ids(&self) -> impl Iterator<Item = ItemId> + '_ {
        self.0
            .iter()
            .flat_map(|run| (0..run.len).filter_map(|at| run.id(at)))
    }

    pub fn each(&mut self, change: &mut dyn FnMut(&mut ItemId)) {
        *self = self
            .ids()
            .map(|mut id| {
                change(&mut id);
                id
            })
            .collect();
    }

    pub(super) fn write(&self, out: &mut Bytes, names: &Names) -> Result<(), Error> {
        out.count(self.0.len());
        for run in &self.0 {
            slot(out, run.first.author, names)?;
            out.i64(run.first.counter);
            out.u32(run.len);
        }
        Ok(())
    }

    /// docs/spec/fields/kinds.yaml, Diff
    pub(super) fn read(reader: &mut Reader<'_>, names: &Names) -> Result<Self, Refusal> {
        let n = reader.count()?;
        let mut runs = Vec::with_capacity(n.min(reader.rest().len()));
        let mut left = Limits::ARRAY_ITEMS;
        for _ in 0..n {
            let at = reader.at();
            let run = Counted {
                first: ItemId {
                    author: read_slot(reader, names)?,
                    counter: read_safe(reader)?,
                },
                len: reader.u32()?,
            };
            let within = usize::try_from(run.len)
                .ok()
                .and_then(|len| left.checked_sub(len));
            let last = run.len.checked_sub(1).and_then(|at| run.id(at));
            let (Some(rest), Some(_)) =
                (within, last.filter(|id| id.counter.unsigned_abs() <= SAFE))
            else {
                return Err(reader.refusal_at(at, "a drop's runs of an array's items"));
            };
            left = rest;
            runs.push(run);
        }
        let read = Self(runs);
        Ok(read.ids().collect())
    }
}
