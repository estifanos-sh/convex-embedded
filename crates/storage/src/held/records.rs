//! The held field's pending records, dense by counter: a keystroke's record takes a slot of a
//! page, not a share of a search tree's node.

use std::cell::Cell;
use std::collections::VecDeque;
use std::ops::RangeFrom;

use super::record::Record;
use super::view::{Handle, lost};
use crate::error::StorageError;

/// Slots a page holds. A page is allocated whole and never grown, so a record costs its slot and
/// no copy of the records before it; a small page leaves few slots unheld past the last record.
const PAGE: usize = 4;

/// No record: below every counter.
const NONE: i64 = i64::MIN;

#[derive(Clone, Debug)]
struct Slot {
    record: Option<Record>,
    /// The record holding inserts this slot answers to: its own counter while its record holds
    /// inserts, else a lower counter with none holding inserts between it and this slot (through
    /// records that left since, which answer to the one before them).
    last: Cell<i64>,
}

/// Records by counter, from the first page a held one stands in to the last record pushed.
///
/// Every record is pushed above every record held, and a view's handles are minted in commit
/// order, so the first handle of a record's inserts rises with its counter: the record whose
/// insert holds a cell is the last record holding inserts whose first handle is at or below it,
/// a binary search over the slots.
#[derive(Clone, Debug, Default)]
pub struct Records {
    /// The counter of the first page's first slot.
    base: i64,
    /// The counter past the last slot.
    end: i64,
    pages: VecDeque<Box<[Slot; PAGE]>>,
    held: usize,
}

impl Records {
    #[must_use]
    pub const fn len(&self) -> usize {
        self.held
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.held == 0
    }

    /// The counter past the last slot.
    const fn end(&self) -> i64 {
        self.end
    }

    fn slot(&self, counter: i64) -> Option<&Slot> {
        if counter >= self.end {
            return None;
        }
        let at = usize::try_from(counter.checked_sub(self.base)?).ok()?;
        self.pages.get(at / PAGE)?.get(at % PAGE)
    }

    fn slot_mut(&mut self, counter: i64) -> Option<&mut Slot> {
        if counter >= self.end {
            return None;
        }
        let at = usize::try_from(counter.checked_sub(self.base)?).ok()?;
        self.pages.get_mut(at / PAGE)?.get_mut(at % PAGE)
    }

    #[must_use]
    pub fn get(&self, counter: &i64) -> Option<&Record> {
        self.slot(*counter)?.record.as_ref()
    }

    pub fn get_mut(&mut self, counter: &i64) -> Option<&mut Record> {
        self.slot_mut(*counter)?.record.as_mut()
    }

    /// Holds `record`, whose counter stands above every record held.
    pub fn push(&mut self, record: Record) -> Result<(), StorageError> {
        let counter = record.counter;
        if self.pages.is_empty() {
            (self.base, self.end) = (counter, counter);
        }
        let end = self.end();
        if counter < end {
            return Err(lost("record above every record held"));
        }
        let mut last = self.find(end - 1);
        for _ in end..counter {
            self.append(Slot {
                record: None,
                last: Cell::new(last),
            });
        }
        if !record.inserts.as_slice().is_empty() {
            last = counter;
        }
        self.append(Slot {
            record: Some(record),
            last: Cell::new(last),
        });
        self.held += 1;
        Ok(())
    }

    fn append(&mut self, slot: Slot) {
        let at = usize::try_from(self.end - self.base).unwrap_or(usize::MAX) % PAGE;
        if at == 0 {
            self.pages.push_back(Box::new(std::array::from_fn(|_| Slot {
                record: None,
                last: Cell::new(NONE),
            })));
        }
        if let Some(into) = self.pages.back_mut().and_then(|page| page.get_mut(at)) {
            *into = slot;
        }
        self.end += 1;
    }

    /// Takes the record `counter` out; a first page none of whose slots holds a record goes.
    pub fn remove(&mut self, counter: &i64) -> Option<Record> {
        let before = self.find(counter - 1);
        let slot = self.slot_mut(*counter)?;
        let record = slot.record.take()?;
        if slot.last.get() == *counter {
            slot.last.set(before);
        }
        self.held -= 1;
        while self.base + i64::try_from(PAGE).unwrap_or(i64::MAX) <= self.end
            && self
                .pages
                .front()
                .is_some_and(|page| page.iter().all(|slot| slot.record.is_none()))
        {
            self.pages.pop_front();
            self.base += i64::try_from(PAGE).unwrap_or(i64::MAX);
        }
        if self.held == 0 && self.pages.len() == 1 {
            self.pages.clear();
            self.base = self.end;
        }
        Some(record)
    }

    /// The greatest counter at or below `counter` whose record is held and holds inserts, or
    /// [`NONE`]. Each slot it passes through answers to that record from then on.
    fn find(&self, counter: i64) -> i64 {
        let Some(slot) = self.slot(counter.min(self.end() - 1)) else {
            return NONE;
        };
        let mut at = slot.last.get();
        loop {
            let Some(target) = self.slot(at) else {
                return NONE;
            };
            let next = target.last.get();
            if next == at {
                break;
            }
            at = next;
        }
        let mut each = slot.last.replace(at);
        while each > at {
            let Some(passed) = self.slot(each) else {
                break;
            };
            each = passed.last.replace(at);
        }
        at
    }

    fn first(&self, counter: i64) -> Option<Handle> {
        let record = self.slot(counter)?.record.as_ref()?;
        record
            .inserts
            .as_slice()
            .first()
            .map(|insert| insert.handle)
    }

    /// The record whose insert holds `handle`, when one may: the last holding inserts whose first
    /// handle is at or below it.
    #[must_use]
    pub fn owner(&self, handle: Handle) -> Option<i64> {
        let (mut low, mut high) = (self.base, self.end());
        while low < high {
            let mid = low + (high - low) / 2;
            let at = self.find(mid);
            if at == NONE || self.first(at).is_some_and(|first| first <= handle) {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        let at = self.find(low - 1);
        (at != NONE).then_some(at)
    }

    /// The record whose insert holds the local cell `handle`, the index of its char there, and
    /// the cells from it to that insert's end. A local cell outlives no record: one whose record
    /// left is an invariant fault, never the char of the record before it.
    pub fn local(&self, handle: Handle) -> Result<(i64, u32, u32), StorageError> {
        self.owner(handle)
            .and_then(|counter| {
                let (index, rest) = self.get(&counter)?.index(handle)?;
                Some((counter, index, rest))
            })
            .ok_or_else(|| lost("record of a local cell"))
    }

    fn slots(&self, from: i64) -> impl DoubleEndedIterator<Item = &Slot> {
        let at = usize::try_from(from.saturating_sub(self.base)).unwrap_or(0);
        let (page, within) = (at / PAGE, at % PAGE);
        self.pages
            .range(page.min(self.pages.len())..)
            .enumerate()
            .flat_map(move |(k, slots)| {
                slots
                    .get(if k == 0 { within } else { 0 }..)
                    .unwrap_or_default()
                    .iter()
            })
    }

    /// The records from `from.start` on, in counter order.
    pub fn range(&self, from: RangeFrom<i64>) -> impl DoubleEndedIterator<Item = (&i64, &Record)> {
        self.slots(from.start)
            .filter_map(|slot| slot.record.as_ref())
            .map(|record| (&record.counter, record))
    }

    pub fn range_mut(
        &mut self,
        from: RangeFrom<i64>,
    ) -> impl DoubleEndedIterator<Item = (i64, &mut Record)> {
        let at = usize::try_from(from.start.saturating_sub(self.base)).unwrap_or(0);
        let (page, within) = (at / PAGE, at % PAGE);
        let pages = self.pages.len();
        self.pages
            .range_mut(page.min(pages)..)
            .enumerate()
            .flat_map(move |(k, slots)| {
                slots
                    .get_mut(if k == 0 { within } else { 0 }..)
                    .unwrap_or_default()
                    .iter_mut()
            })
            .filter_map(|slot| slot.record.as_mut())
            .map(|record| (record.counter, record))
    }

    pub fn values(&self) -> impl DoubleEndedIterator<Item = &Record> {
        self.range(self.base..).map(|(_, record)| record)
    }

    pub fn values_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut Record> {
        let base = self.base;
        self.range_mut(base..).map(|(_, record)| record)
    }
}
