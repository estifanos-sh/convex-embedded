use std::cmp::Ordering;
use std::collections::BTreeSet;

use rustc_hash::FxHashMap;

use crate::id::{Writer, SAFE};

use super::row::Frontier;

pub(super) const NONE: u32 = u32::MAX;

/// docs/spec/fields/merge.yaml, Pending
pub const PENDING: u64 = SAFE;

#[derive(Clone, Copy)]
pub(super) struct Meta {
    pub(super) writer: u32,
    pub(super) counter: u64,
    pub(super) stamp: u64,
    pub(super) sum: u64,
}

#[derive(Default)]
pub(super) struct Rows {
    writers: Vec<Writer>,
    slots: FxHashMap<Writer, u32>,
    pub(super) metas: Vec<Meta>,
    dots: FxHashMap<(u32, u64), u32>,
    counters: Vec<BTreeSet<u64>>,
    spent: FxHashMap<Writer, u64>,
    free: Vec<u32>,
}

/// docs/spec/fields/merge.yaml, Filter
pub(super) struct Seen {
    through: Option<Vec<u64>>,
    pub(super) own: u32,
    pub(super) unknown: Vec<u32>,
    pub(super) low: u32,
}

impl Rows {
    fn slot(&mut self, writer: &Writer) -> u32 {
        if let Some(slot) = self.slots.get(writer) {
            return *slot;
        }
        let slot = u32::try_from(self.writers.len()).unwrap_or(NONE);
        self.writers.push(*writer);
        self.slots.insert(*writer, slot);
        self.counters.push(BTreeSet::new());
        slot
    }

    pub(super) fn find(&self, writer: &Writer, counter: u64) -> Option<u32> {
        let slot = self.slots.get(writer)?;
        self.dots.get(&(*slot, counter)).copied()
    }

    pub(super) fn highest(&self, writer: &Writer) -> u64 {
        let held = self
            .slots
            .get(writer)
            .and_then(|slot| self.counters[*slot as usize].last().copied());
        held.unwrap_or(0)
            .max(self.spent.get(writer).copied().unwrap_or(0))
    }

    pub(super) fn spend(&mut self, writer: &Writer, counter: u64) {
        let spent = self.spent.entry(*writer).or_insert(0);
        *spent = (*spent).max(counter);
    }

    pub(super) fn add(&mut self, writer: &Writer, counter: u64, stamp: u64) -> u32 {
        let slot = self.slot(writer);
        let meta = Meta {
            writer: slot,
            counter,
            stamp,
            sum: 0,
        };
        let row = if let Some(row) = self.free.pop() {
            self.metas[row as usize] = meta;
            row
        } else {
            self.metas.push(meta);
            u32::try_from(self.metas.len() - 1).unwrap_or(NONE)
        };
        self.dots.insert((slot, counter), row);
        self.counters[slot as usize].insert(counter);
        row
    }

    pub(super) fn forget(&mut self, row: u32) {
        let meta = self.metas[row as usize];
        self.dots.remove(&(meta.writer, meta.counter));
        self.counters[meta.writer as usize].remove(&meta.counter);
        self.free.push(row);
    }

    /// docs/spec/fields/merge.yaml, Purged
    pub(super) fn covered(&self, row: u32, floor: &Frontier) -> bool {
        let meta = &self.metas[row as usize];
        meta.stamp != PENDING && meta.counter <= floor.get(&self.writers[meta.writer as usize])
    }

    #[cfg(feature = "bench")]
    pub(super) fn slots(&self) -> (usize, usize) {
        (self.metas.len(), self.metas.len() - self.free.len())
    }

    /// docs/spec/fields/merge.yaml, Frontier
    pub(super) fn frontier(&self) -> Frontier {
        Frontier::new(
            self.writers
                .iter()
                .zip(&self.counters)
                .filter_map(|(writer, held)| held.last().map(|counter| (*writer, *counter)))
                .collect(),
        )
    }

    pub(super) fn writer(&self, row: u32) -> &Writer {
        &self.writers[self.metas[row as usize].writer as usize]
    }

    #[cfg(feature = "bench")]
    pub(super) fn dot(&self, row: u32) -> (Writer, u64) {
        (*self.writer(row), self.metas[row as usize].counter)
    }

    pub(super) fn order(&self, (a, at): (u32, u32), (b, bt): (u32, u32)) -> Ordering {
        let (left, right) = (&self.metas[a as usize], &self.metas[b as usize]);
        left.stamp
            .cmp(&right.stamp)
            .then_with(|| self.writer(a).cmp(self.writer(b)))
            .then(left.counter.cmp(&right.counter))
            .then(at.cmp(&bt))
    }

    pub(super) fn knows(&self, frontier: &Frontier, own: u32) -> Seen {
        Seen {
            through: Some(
                self.writers
                    .iter()
                    .map(|writer| frontier.get(writer))
                    .collect(),
            ),
            own,
            unknown: Vec::new(),
            low: NONE,
        }
    }

    /// docs/spec/fields/merge.yaml, Filter
    pub(super) fn seen(&self, frontier: Option<&Frontier>, own: u32) -> Seen {
        let Some(frontier) = frontier else {
            return Seen::all();
        };
        let through: Vec<u64> = self
            .writers
            .iter()
            .map(|writer| frontier.get(writer))
            .collect();
        let mut unknown = Vec::new();
        let mut low = NONE;
        for (slot, (held, known)) in self.counters.iter().zip(&through).enumerate() {
            let slot = u32::try_from(slot).unwrap_or(NONE);
            for counter in held.range(known + 1..) {
                let Some(row) = self.dots.get(&(slot, *counter)).copied() else {
                    continue;
                };
                if row == own {
                    continue;
                }
                if low == NONE || self.order((row, 0), (low, 0)) == Ordering::Less {
                    low = row;
                }
                unknown.push(row);
            }
        }
        Seen {
            through: (!unknown.is_empty()).then_some(through),
            own,
            unknown,
            low,
        }
    }
}

impl Seen {
    pub(super) const fn all() -> Self {
        Self {
            through: None,
            own: NONE,
            unknown: Vec::new(),
            low: NONE,
        }
    }

    pub(super) const fn whole(&self) -> bool {
        self.through.is_none()
    }

    pub(super) fn knows(&self, rows: &Rows, row: u32) -> bool {
        if row == self.own {
            return true;
        }
        let Some(through) = &self.through else {
            return true;
        };
        let meta = &rows.metas[row as usize];
        through
            .get(meta.writer as usize)
            .is_some_and(|known| meta.counter <= *known)
    }
}
