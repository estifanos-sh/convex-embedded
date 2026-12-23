use std::cell::Cell;
use std::collections::{BTreeSet, VecDeque};
use std::ops::RangeFrom;

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::chunk::key::{Run, Tie, Who};

use super::owners::owned;
use super::record::{Phase, Record, Target};
use super::view::{Handle, lost};
use crate::error::StorageError;

const PAGE: usize = 4;

const NONE: i64 = i64::MIN;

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

fn distance(counter: i64, to: i64) -> u32 {
    u32::try_from(counter.saturating_sub(to)).unwrap_or(u32::MAX)
}

fn counter(base: i64, at: usize) -> i64 {
    base.saturating_add(i64::try_from(at).unwrap_or(i64::MAX))
}

/// docs/spec/sync/peers.yaml, Indexed
#[derive(Clone, Debug, Default)]
struct Filed {
    ties: Vec<Tie>,
    anchors: Vec<Handle>,
}

impl Filed {
    fn of(record: &Record) -> Self {
        let mut ties: Vec<Tie> = Vec::new();
        let mut name = |run: &Run| {
            ties.extend(
                run.iter()
                    .filter(|element| {
                        element
                            .author()
                            .is_some_and(|author| author.who() == Who::OWN)
                    })
                    .filter_map(sequence::chunk::key::El::tie),
            );
        };
        for delete in record.deletes() {
            if let Target::Key(run, _, _) = &delete.target {
                name(run);
            }
        }
        for op in record.row() {
            for span in op.spans() {
                name(&span.run);
            }
        }
        ties.sort_unstable();
        ties.dedup();
        let anchors = if record.stage.phase() == Phase::Local {
            record
                .inserts()
                .iter()
                .filter_map(super::record::Insert::after)
                .collect()
        } else {
            Vec::new()
        };
        Self { ties, anchors }
    }
}

/// docs/spec/sync/peers.yaml, Indexed
#[derive(Clone, Debug, Default)]
struct Tied {
    touched: FxHashSet<i64>,
    /// docs/spec/sync/peers.yaml, Indexed
    appended: Option<i64>,
    filed: FxHashMap<i64, Filed>,
    ties: FxHashMap<Tie, BTreeSet<i64>>,
    anchors: BTreeSet<(Handle, i64)>,
}

impl Tied {
    fn unfile(&mut self, counter: i64) {
        let Some(filed) = self.filed.remove(&counter) else {
            return;
        };
        for tie in filed.ties {
            if let Some(counters) = self.ties.get_mut(&tie) {
                counters.remove(&counter);
                if counters.is_empty() {
                    self.ties.remove(&tie);
                }
            }
        }
        for anchor in filed.anchors {
            self.anchors.remove(&(anchor, counter));
        }
    }

    fn file(&mut self, counter: i64, filed: Filed) {
        if filed.ties.is_empty() && filed.anchors.is_empty() {
            return;
        }
        for tie in &filed.ties {
            self.ties.entry(*tie).or_default().insert(counter);
        }
        for anchor in &filed.anchors {
            self.anchors.insert((*anchor, counter));
        }
        self.filed.insert(counter, filed);
    }
}

/// docs/spec/fields/held.yaml, Handles
#[derive(Clone, Debug, Default)]
pub struct Records {
    base: i64,
    end: i64,
    pages: VecDeque<Box<[Slot; PAGE]>>,
    held: usize,
    tied: Tied,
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
        self.get(counter)?;
        self.tied.touched.insert(*counter);
        self.slot_mut(*counter)?.record_mut()
    }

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
        self.tied.appended.get_or_insert(counter);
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
        self.tied.unfile(*counter);
        self.tied.touched.remove(counter);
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

    fn target(&self, counter: i64) -> i64 {
        self.slot(counter)
            .map_or(NONE, |slot| counter - i64::from(slot.link().get()))
    }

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

    /// docs/spec/fields/held.yaml, Handles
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

    /// docs/spec/fields/held.yaml, Handles
    pub fn local(&self, handle: Handle) -> Result<(i64, u32, u32), StorageError> {
        self.owner(handle)
            .and_then(|counter| {
                let (index, rest) = self.get(&counter)?.index(handle)?;
                Some((counter, index, rest))
            })
            .ok_or_else(|| lost("record of a local cell"))
    }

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
        let touched = &mut self.tied.touched;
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
            .inspect(move |(counter, _)| {
                touched.insert(*counter);
            })
    }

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

    /// docs/spec/sync/peers.yaml, Indexed
    pub fn naming(&mut self, ties: &FxHashMap<Tie, u32>, renamed: &[(Handle, u32)]) -> Vec<i64> {
        let touched = std::mem::take(&mut self.tied.touched);
        let appended = self
            .tied
            .appended
            .take()
            .map_or(self.end..self.end, |first| first.max(self.base)..self.end);
        owned(touched.len() + usize::try_from(appended.end - appended.start).unwrap_or(0));
        for counter in touched.into_iter().chain(appended) {
            self.tied.unfile(counter);
            if let Some(record) = self.slot(counter).and_then(Slot::record) {
                let filed = Filed::of(record);
                self.tied.file(counter, filed);
            }
        }
        let mut counters: Vec<i64> = ties
            .keys()
            .filter_map(|tie| self.tied.ties.get(tie))
            .flatten()
            .copied()
            .collect();
        for (first, len) in renamed {
            let last = first.saturating_add(len.saturating_sub(1));
            counters.extend(
                self.tied
                    .anchors
                    .range((*first, i64::MIN)..=(last, i64::MAX))
                    .map(|(_, counter)| *counter),
            );
        }
        owned(counters.len());
        counters.sort_unstable();
        counters.dedup();
        counters
    }
}
