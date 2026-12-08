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

/// A counter's slot: its record, or the path link of one that left or never came. A held
/// record keeps its slot's link itself (`Record::link`), so a slot takes a record's 40 bytes.
///
/// A link is the distance back from the slot to the record holding inserts it answers to: none
/// while its own record holds inserts, else to a lower counter with none holding inserts between
/// (through records that left since, which answer to the one before them). A link past the first
/// page's first slot answers to no record.
#[derive(Clone, Debug)]
enum Slot {
    Held(Record),
    Left(Cell<u32>),
}

const _: () = assert!(size_of::<Slot>() <= 40);

impl Slot {
    const fn link(&self) -> &Cell<u32> {
        match self {
            Self::Held(record) => &record.link,
            Self::Left(link) => link,
        }
    }

    const fn record(&self) -> Option<&Record> {
        match self {
            Self::Held(record) => Some(record),
            Self::Left(_) => None,
        }
    }

    const fn record_mut(&mut self) -> Option<&mut Record> {
        match self {
            Self::Held(record) => Some(record),
            Self::Left(_) => None,
        }
    }
}

/// The distance back from `counter` to `to`, saturated: a link that long passes every slot held.
fn distance(counter: i64, to: i64) -> u32 {
    u32::try_from(counter.saturating_sub(to)).unwrap_or(u32::MAX)
}

/// The counter of the slot `at` past `base`.
fn counter(base: i64, at: usize) -> i64 {
    base.saturating_add(i64::try_from(at).unwrap_or(i64::MAX))
}

/// Records by counter, from the first page a held one stands in to the last record pushed.
///
/// Every record is pushed above every record held, and a view's handles are minted in commit
/// order, so the first handle of a record's inserts rises with its counter: the record whose
/// insert holds a cell is the last record holding inserts whose first handle is at or below it,
/// a binary search over the slots. A reopen breaks the rise only for a minted row whose chars
/// the head or a gap already holds (`View::place` keeps that cell's handle, minted at install, in
/// the head's order): its chars are keyed, which this search never answers for, and are local
/// again only once a realign unkeys a sent row, where a search that misses is the typed fault
/// [`Records::local`] reports.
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
        self.slot(*counter)?.record()
    }

    pub fn get_mut(&mut self, counter: &i64) -> Option<&mut Record> {
        self.slot_mut(*counter)?.record_mut()
    }

    /// Holds `record` at `counter`, which stands above every record held.
    pub fn push(&mut self, counter: i64, record: Record) -> Result<(), StorageError> {
        if self.pages.is_empty() {
            (self.base, self.end) = (counter, counter);
        }
        let end = self.end;
        if counter < end {
            return Err(lost("record above every record held"));
        }
        let mut last = self.find(end - 1);
        for each in end..counter {
            self.append(Slot::Left(Cell::new(distance(each, last))));
        }
        if !record.inserts().is_empty() {
            last = counter;
        }
        record.link.set(distance(counter, last));
        self.append(Slot::Held(record));
        self.held += 1;
        Ok(())
    }

    fn append(&mut self, slot: Slot) {
        let at = usize::try_from(self.end - self.base).unwrap_or(usize::MAX) % PAGE;
        if at == 0 {
            self.pages.push_back(Box::new(std::array::from_fn(|_| {
                Slot::Left(Cell::new(u32::MAX))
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
        let link = match slot {
            Slot::Held(record) if record.link.get() == 0 => distance(*counter, before),
            Slot::Held(record) => record.link.get(),
            Slot::Left(_) => return None,
        };
        let Slot::Held(record) = std::mem::replace(slot, Slot::Left(Cell::new(link))) else {
            return None;
        };
        self.held -= 1;
        while self.base + i64::try_from(PAGE).unwrap_or(i64::MAX) <= self.end
            && self
                .pages
                .front()
                .is_some_and(|page| page.iter().all(|slot| slot.record().is_none()))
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

    /// The counter `counter`'s slot answers to through its link, or [`NONE`].
    fn target(&self, counter: i64) -> i64 {
        self.slot(counter)
            .map_or(NONE, |slot| counter - i64::from(slot.link().get()))
    }

    /// The greatest counter at or below `counter` whose record is held and holds inserts, or
    /// [`NONE`]. Each slot it passes through answers to that record from then on.
    fn find(&self, counter: i64) -> i64 {
        let from = counter.min(self.end - 1);
        if self.slot(from).is_none() {
            return NONE;
        }
        let mut at = self.target(from);
        loop {
            if self.slot(at).is_none() {
                at = NONE;
                break;
            }
            let next = self.target(at);
            if next == at {
                break;
            }
            at = next;
        }
        let mut each = from;
        while each > at {
            let Some(passed) = self.slot(each) else {
                break;
            };
            let next = each - i64::from(passed.link().get());
            passed.link().set(distance(each, at));
            each = next;
        }
        at
    }

    fn first(&self, counter: i64) -> Option<Handle> {
        let record = self.slot(counter)?.record()?;
        record.inserts().first().map(|insert| insert.handle)
    }

    /// The record whose insert holds `handle`, when one may: the last holding inserts whose first
    /// handle is at or below it.
    #[must_use]
    pub fn owner(&self, handle: Handle) -> Option<i64> {
        let (mut low, mut high) = (self.base, self.end);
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

    /// The slots from `from` on, each with its counter.
    fn slots(&self, from: i64) -> impl DoubleEndedIterator<Item = (i64, &Slot)> {
        let at = usize::try_from(from.saturating_sub(self.base)).unwrap_or(0);
        let (page, within) = (at / PAGE, at % PAGE);
        let base = self.base;
        self.pages
            .range(page.min(self.pages.len())..)
            .enumerate()
            .flat_map(move |(k, slots)| {
                let skip = if k == 0 { within } else { 0 };
                let first = (page + k) * PAGE + skip;
                slots
                    .get(skip..)
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                    .map(move |(j, slot)| (counter(base, first + j), slot))
            })
    }

    /// The records from `from.start` on, in counter order, each with its counter.
    pub fn range(&self, from: RangeFrom<i64>) -> impl DoubleEndedIterator<Item = (i64, &Record)> {
        self.slots(from.start)
            .filter_map(|(counter, slot)| Some((counter, slot.record()?)))
    }

    pub fn range_mut(
        &mut self,
        from: RangeFrom<i64>,
    ) -> impl DoubleEndedIterator<Item = (i64, &mut Record)> {
        let at = usize::try_from(from.start.saturating_sub(self.base)).unwrap_or(0);
        let (page, within) = (at / PAGE, at % PAGE);
        let (base, pages) = (self.base, self.pages.len());
        self.pages
            .range_mut(page.min(pages)..)
            .enumerate()
            .flat_map(move |(k, slots)| {
                let skip = if k == 0 { within } else { 0 };
                let first = (page + k) * PAGE + skip;
                slots
                    .get_mut(skip..)
                    .unwrap_or_default()
                    .iter_mut()
                    .enumerate()
                    .map(move |(j, slot)| (counter(base, first + j), slot))
            })
            .filter_map(|(counter, slot)| Some((counter, slot.record_mut()?)))
    }

    /// Every record, in counter order, each with its counter.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (i64, &Record)> {
        self.range(self.base..)
    }

    pub fn iter_mut(&mut self) -> impl DoubleEndedIterator<Item = (i64, &mut Record)> {
        let base = self.base;
        self.range_mut(base..)
    }

    pub fn values(&self) -> impl DoubleEndedIterator<Item = &Record> {
        self.iter().map(|(_, record)| record)
    }

    pub fn values_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut Record> {
        self.iter_mut().map(|(_, record)| record)
    }
}
