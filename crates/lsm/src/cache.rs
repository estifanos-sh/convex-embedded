use std::cell::{Cell, RefCell, RefMut};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;
#[cfg(feature = "counters")]
use std::sync::atomic::Ordering;

use crate::engine::Admit;
use crate::filter::Filter;
use crate::index::Part;
use crate::segment::Block;

/// docs/spec/storage/lsm.yaml, Clock
const PART: usize = 1 << (usize::BITS - 1);
const FILTER: usize = 1 << (usize::BITS - 2);

/// docs/spec/storage/lsm.yaml, Clock; docs/spec/storage/segments.md, Admission;
/// docs/spec/storage/fields/cost.md, Blocks
pub(crate) struct Cache {
    budget: usize,
    held: RefCell<Held>,
    hits: Cell<u64>,
    misses: Cell<u64>,
    /// docs/spec/storage/reads.md, Counts
    decoded: Cell<u64>,
    /// docs/spec/storage/lsm.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) reach: u64,
    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    write: Cell<u64>,
}

/// docs/spec/storage/lsm.yaml, Clock
enum Unit {
    Block(Arc<Block>),
    Part(Arc<Part>),
    Filter(Arc<Filter>),
}

impl Unit {
    fn share(&self) -> Self {
        match self {
            Self::Block(block) => Self::Block(Arc::clone(block)),
            Self::Part(part) => Self::Part(Arc::clone(part)),
            Self::Filter(filter) => Self::Filter(Arc::clone(filter)),
        }
    }

    fn size(&self) -> usize {
        match self {
            Self::Block(block) => block.size(),
            Self::Part(part) => part.held(),
            Self::Filter(filter) => filter.held(),
        }
    }
}

type Key = (u64, usize);

struct Entry {
    unit: Unit,
    cached: Option<Cached>,
}

/// docs/spec/storage/lsm.yaml, Clock
#[derive(Clone, Copy)]
struct Cached {
    mark: Mark,
    stamp: u64,
    before: Option<Key>,
    after: Option<Key>,
}

/// docs/spec/storage/lsm.yaml, Clock
#[derive(Default, Clone, Copy)]
struct Ends {
    front: Option<Key>,
    back: Option<Key>,
}

/// docs/spec/storage/lsm.yaml, Clock
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Mark {
    Cold,
    /// docs/spec/storage/segments.md, Hot
    Carried,
    Hit,
}

impl Mark {
    fn list(self) -> usize {
        usize::from(self != Self::Cold)
    }
}

/// docs/spec/storage/lsm.yaml, Clock
#[derive(Default)]
pub(crate) struct Numbers(u64);

impl Hasher for Numbers {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(u64::from(byte));
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }
}

pub(crate) type Numbered<K, V> = HashMap<K, V, BuildHasherDefault<Numbers>>;

type Keys = HashSet<Key, BuildHasherDefault<Numbers>>;

/// docs/spec/storage/segments.md, Admission
struct Step {
    keys: Keys,
    bytes: usize,
}

/// docs/spec/storage/segments.md, Admission
#[derive(Default)]
enum Use {
    #[default]
    Idle,
    Write(Keys),
    Close(Keys),
}

impl Use {
    const fn keys(&mut self) -> Option<&mut Keys> {
        match self {
            Self::Write(keys) | Self::Close(keys) => Some(keys),
            Self::Idle => None,
        }
    }

    fn holds(&self, key: Key) -> bool {
        match self {
            Self::Write(keys) | Self::Close(keys) => keys.contains(&key),
            Self::Idle => false,
        }
    }
}

struct Held {
    /// docs/spec/storage/lsm.yaml, Clock
    segments: Numbered<u64, Numbered<usize, Entry>>,
    /// docs/spec/storage/lsm.yaml, Clock
    lists: [Ends; 2],
    stamps: [u64; 2],
    bytes: usize,
    /// docs/spec/storage/segments.md, Admission
    step: Option<Step>,
    /// docs/spec/storage/segments.md, Admission
    used: Use,
}

impl Default for Held {
    fn default() -> Self {
        Self {
            segments: Numbered::default(),
            lists: [Ends::default(); 2],
            stamps: [u64::MAX / 2, u64::MAX / 2 + 1],
            bytes: 0,
            step: None,
            used: Use::Idle,
        }
    }
}

impl Held {
    fn entry(&self, (segment, block): Key) -> Option<&Entry> {
        self.segments.get(&segment)?.get(&block)
    }

    fn entry_mut(&mut self, (segment, block): Key) -> Option<&mut Entry> {
        self.segments.get_mut(&segment)?.get_mut(&block)
    }

    fn cached(&mut self, key: Key) -> Option<&mut Cached> {
        self.entry_mut(key)?.cached.as_mut()
    }

    fn stamp(&self, key: Key) -> Option<u64> {
        Some(self.entry(key)?.cached?.stamp)
    }

    fn stepped(&self, key: Key) -> bool {
        self.step
            .as_ref()
            .is_some_and(|step| step.keys.contains(&key))
    }

    fn unit(&self, key: Key) -> Option<Unit> {
        self.entry(key).map(|entry| entry.unit.share())
    }

    fn stepped_unit(&self, key: Key) -> Option<Unit> {
        self.stepped(key).then(|| self.unit(key)).flatten()
    }

    fn lent_unit(&self, key: Key) -> Option<Unit> {
        self.used.holds(key).then(|| self.unit(key)).flatten()
    }

    fn add(&mut self, (segment, block): Key, unit: Unit) -> &mut Entry {
        self.segments
            .entry(segment)
            .or_default()
            .entry(block)
            .or_insert_with(|| Entry { unit, cached: None })
    }

    fn unlend(&mut self, key: Key) {
        if let Some(keys) = self.used.keys() {
            keys.remove(&key);
        }
        self.forget(key);
    }

    fn release(&mut self, keys: Keys) {
        for key in keys {
            self.forget(key);
        }
    }

    fn forget(&mut self, key @ (segment, block): Key) {
        if self.stepped(key) || self.used.holds(key) {
            return;
        }
        let Some(units) = self.segments.get_mut(&segment) else {
            return;
        };
        if units
            .get(&block)
            .is_some_and(|entry| entry.cached.is_none())
        {
            units.remove(&block);
            if units.is_empty() {
                self.segments.remove(&segment);
            }
        }
    }

    /// docs/spec/storage/lsm.yaml, Clock
    fn unlink(&mut self, list: usize, old: Cached) {
        match old.before.and_then(|before| self.cached(before)) {
            Some(before) => before.after = old.after,
            None => self.lists[list].front = old.after,
        }
        match old.after.and_then(|after| self.cached(after)) {
            Some(after) => after.before = old.before,
            None => self.lists[list].back = old.before,
        }
    }

    /// docs/spec/storage/lsm.yaml, Clock
    fn link(&mut self, list: usize, key: Key, first: bool) -> (Option<Key>, Option<Key>) {
        let ends = &mut self.lists[list];
        let near = if first {
            ends.front.replace(key)
        } else {
            ends.back.replace(key)
        };
        match near.and_then(|near| self.cached(near)) {
            Some(near) if first => near.before = Some(key),
            Some(near) => near.after = Some(key),
            None if first => self.lists[list].back = Some(key),
            None => self.lists[list].front = Some(key),
        }
        if first { (None, near) } else { (near, None) }
    }

    /// docs/spec/storage/lsm.yaml, Clock
    fn place(&mut self, key: Key, mark: Mark, first: bool) {
        let Some(entry) = self.entry_mut(key) else {
            return;
        };
        let size = entry.unit.size();
        match entry.cached.take() {
            Some(old) => self.unlink(old.mark.list(), old),
            None => self.bytes += size,
        }
        let stamp = if first {
            self.stamps[0] -= 1;
            self.stamps[0]
        } else {
            self.stamps[1] += 1;
            self.stamps[1]
        };
        let (before, after) = self.link(mark.list(), key, first);
        if let Some(entry) = self.entry_mut(key) {
            entry.cached = Some(Cached {
                mark,
                stamp,
                before,
                after,
            });
        }
    }

    fn evict(&mut self, key: Key) {
        let Some(entry) = self.entry_mut(key) else {
            return;
        };
        if let Some(old) = entry.cached.take() {
            let size = entry.unit.size();
            self.bytes -= size;
            self.unlink(old.mark.list(), old);
        }
        self.forget(key);
    }

    /// docs/spec/storage/lsm.yaml, Clock
    fn room(&mut self, budget: usize) {
        while self.bytes > budget {
            if let Some(oldest) = self.lists[1].front {
                let cold = self.lists[0].front.and_then(|cold| self.stamp(cold));
                if self.stamp(oldest) < Some(cold.unwrap_or(u64::MAX)) {
                    self.place(oldest, Mark::Cold, false);
                }
            }
            let Some(oldest) = self.lists[0].front else {
                break;
            };
            self.evict(oldest);
        }
    }

    /// docs/spec/storage/segments.md, Admission
    fn keep(&mut self, key: Key, unit: Unit) {
        let Some(step) = &mut self.step else {
            return;
        };
        step.bytes += unit.size();
        #[cfg(feature = "counters")]
        crate::counted::HELD.fetch_max(step.bytes as u64, Ordering::Relaxed);
        step.keys.insert(key);
        self.add(key, unit);
    }

    /// docs/spec/storage/segments.md, Admission
    fn lend(&mut self, key: Key, unit: Unit) {
        let Some(keys) = self.used.keys() else {
            return;
        };
        keys.insert(key);
        self.add(key, unit);
    }

    fn unstep(&mut self) {
        if let Some(step) = self.step.take() {
            self.release(step.keys);
        }
    }
}

/// docs/spec/storage/segments.md, Admission
pub(crate) struct Hold<'c>(&'c Cache);

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        self.0.held().unstep();
    }
}

impl Cache {
    pub(crate) fn new(budget: usize) -> Self {
        Self {
            budget,
            held: RefCell::default(),
            hits: Cell::new(0),
            misses: Cell::new(0),
            decoded: Cell::new(0),
            #[cfg(feature = "counters")]
            reach: crate::counted::SPANS.cache(),
            #[cfg(feature = "counters")]
            write: Cell::new(0),
        }
    }

    fn held(&self) -> RefMut<'_, Held> {
        self.held.borrow_mut()
    }

    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    pub(crate) fn begun(&self) {
        self.write.set(crate::counted::SPANS.write());
    }

    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    pub(crate) fn ended(&self) {
        self.write.set(0);
    }

    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    fn open_write(&self) -> Option<(u64, u64)> {
        let write = self.write.get();
        let stepping = self.held().step.is_some();
        (write > 0 && !stepping).then_some((self.reach, write))
    }

    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    pub(crate) fn fetched(&self, segment: u64, blocks: std::ops::Range<usize>) {
        if let Some(write) = self.open_write() {
            for block in blocks {
                crate::counted::SPANS.hold_fetched(write, (segment, block as u64));
            }
        }
    }

    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    pub(crate) fn holding(&self, segment: u64, block: usize, scanned: usize) {
        if scanned < crate::counted::SCANNED
            && let Some(write) = self.open_write()
        {
            crate::counted::SPANS.hold(write, (segment, block as u64));
        }
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn read(&self, segment: u64, block: usize, touch: bool) -> Option<Arc<Block>> {
        let Unit::Block(block) = self.find((segment, block), touch)? else {
            return None;
        };
        self.hits.set(self.hits.get() + 1);
        Some(block)
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn peek(&self, segment: u64, block: usize) -> bool {
        self.find((segment, block), false).is_some()
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn part(&self, segment: u64, part: usize, touch: bool) -> Option<Arc<Part>> {
        let Unit::Part(part) = self.find((segment, PART | part), touch)? else {
            return None;
        };
        if touch {
            self.hits.set(self.hits.get() + 1);
        }
        Some(part)
    }

    pub(crate) fn filter(&self, segment: u64, part: usize, touch: bool) -> Option<Arc<Filter>> {
        let Unit::Filter(filter) = self.find((segment, FILTER | part), touch)? else {
            return None;
        };
        if touch {
            self.hits.set(self.hits.get() + 1);
        }
        Some(filter)
    }

    fn find(&self, key: Key, touch: bool) -> Option<Unit> {
        let mut held = self.held();
        let entry = held.entry(key)?;
        let warm = entry.cached?.mark == Mark::Hit;
        let unit = entry.unit.share();
        // docs/spec/storage/lsm.yaml, Clock
        if touch && !warm {
            held.place(key, Mark::Hit, false);
        }
        Some(unit)
    }

    /// docs/spec/storage/reads.md, Counts
    pub(crate) fn missed(&self) {
        self.misses.set(self.misses.get() + 1);
    }

    /// docs/spec/storage/reads.md, Counts
    pub(crate) fn decoded(&self, entries: usize) {
        self.decoded.set(self.decoded.get() + entries as u64);
    }

    /// docs/spec/storage/reads.md, Counts
    pub(crate) fn counts(&self) -> (u64, u64, u64) {
        (self.hits.get(), self.misses.get(), self.decoded.get())
    }

    /// docs/spec/storage/lsm.yaml, Clock
    #[cfg(feature = "counters")]
    pub(crate) fn bytes(&self) -> usize {
        self.held().bytes
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn holds(&self, segment: u64) -> bool {
        self.held()
            .segments
            .get(&segment)
            .is_some_and(|units| units.values().any(|entry| entry.cached.is_some()))
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn hot(&self, segment: u64, block: usize) -> Option<usize> {
        self.held()
            .entry((segment, block))
            .filter(|entry| entry.cached.is_some_and(|cached| cached.mark == Mark::Hit))
            .map(|entry| entry.unit.size())
    }

    /// docs/spec/storage/segments.md, Hot
    pub(crate) fn warm(&self, segment: u64, block: usize, decoded: &Arc<Block>) {
        self.insert(
            (segment, block),
            Unit::Block(Arc::clone(decoded)),
            false,
            Mark::Carried,
        );
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn write(&self, segment: u64, block: usize, decoded: &Arc<Block>, cold: bool) {
        self.insert(
            (segment, block),
            Unit::Block(Arc::clone(decoded)),
            cold,
            Mark::Cold,
        );
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn write_part(&self, segment: u64, part: usize, decoded: &Arc<Part>) {
        self.insert(
            (segment, PART | part),
            Unit::Part(Arc::clone(decoded)),
            false,
            Mark::Cold,
        );
    }

    pub(crate) fn write_filter(&self, segment: u64, part: usize, decoded: &Arc<Filter>) {
        self.insert(
            (segment, FILTER | part),
            Unit::Filter(Arc::clone(decoded)),
            false,
            Mark::Cold,
        );
    }

    fn insert(&self, key: Key, unit: Unit, cold: bool, mark: Mark) {
        let mut held = self.held();
        if let Some(cached) = held.add(key, unit).cached {
            if mark > cached.mark {
                held.place(key, mark, false);
            }
            return;
        }
        held.place(key, mark, cold);
        held.room(self.budget);
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn hold(&self) -> Hold<'_> {
        let mut held = self.held();
        held.unstep();
        held.step = Some(Step {
            keys: Keys::default(),
            bytes: 0,
        });
        Hold(self)
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn held_block(
        &self,
        segment: u64,
        block: usize,
        admit: Admit,
    ) -> Option<Arc<Block>> {
        let key = (segment, block);
        let mut held = self.held();
        let unit = match admit {
            Admit::Cache => return None,
            Admit::Index => held.lent_unit(key)?,
            Admit::Pass => {
                if let Some(unit) = held.stepped_unit(key) {
                    unit
                } else {
                    let unit = held.lent_unit(key)?;
                    if matches!(held.used, Use::Close(_)) {
                        held.keep(key, unit.share());
                        held.unlend(key);
                    }
                    unit
                }
            }
        };
        match unit {
            Unit::Block(block) => Some(block),
            Unit::Part(_) | Unit::Filter(_) => None,
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keeps(&self, segment: u64, block: usize, admit: Admit) -> bool {
        let key = (segment, block);
        let held = self.held();
        match admit {
            Admit::Cache => false,
            Admit::Index => held.used.holds(key),
            Admit::Pass => held.stepped(key) || held.used.holds(key),
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn writing(&self) {
        let mut held = self.held();
        if matches!(held.used, Use::Idle) {
            held.used = Use::Write(Keys::default());
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn wrote(&self) {
        let mut held = self.held();
        match std::mem::take(&mut held.used) {
            Use::Write(keys) => held.release(keys),
            used @ (Use::Idle | Use::Close(_)) => held.used = used,
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn closing(&self) {
        let mut held = self.held();
        held.used = Use::Close(match std::mem::take(&mut held.used) {
            Use::Idle => Keys::default(),
            Use::Write(keys) | Use::Close(keys) => keys,
        });
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn closed(&self) {
        let mut held = self.held();
        if let Use::Write(keys) | Use::Close(keys) = std::mem::take(&mut held.used) {
            held.release(keys);
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn hit(&self, segment: u64, block: usize, admit: Admit, decoded: &Arc<Block>) {
        let mut held = self.held();
        if !matches!(held.used, Use::Close(_)) {
            return;
        }
        match admit {
            Admit::Index => held.lend((segment, block), Unit::Block(Arc::clone(decoded))),
            Admit::Pass => held.unlend((segment, block)),
            Admit::Cache => {}
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keep_used(&self, segment: u64, block: usize, decoded: &Arc<Block>, long: bool) {
        let mut held = self.held();
        if long && matches!(held.used, Use::Write(_)) {
            return;
        }
        held.lend((segment, block), Unit::Block(Arc::clone(decoded)));
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn held_part(&self, segment: u64, part: usize) -> Option<Arc<Part>> {
        match self.held().stepped_unit((segment, PART | part))? {
            Unit::Part(part) => Some(part),
            Unit::Block(_) | Unit::Filter(_) => None,
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn held_filter(&self, segment: u64, part: usize) -> Option<Arc<Filter>> {
        match self.held().stepped_unit((segment, FILTER | part))? {
            Unit::Filter(filter) => Some(filter),
            Unit::Block(_) | Unit::Part(_) => None,
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keep_block(&self, segment: u64, block: usize, decoded: &Arc<Block>) {
        self.held()
            .keep((segment, block), Unit::Block(Arc::clone(decoded)));
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keep_part(&self, segment: u64, part: usize, decoded: &Arc<Part>) {
        self.held()
            .keep((segment, PART | part), Unit::Part(Arc::clone(decoded)));
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keep_filter(&self, segment: u64, part: usize, decoded: &Arc<Filter>) {
        self.held()
            .keep((segment, FILTER | part), Unit::Filter(Arc::clone(decoded)));
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn clear(&self) {
        let mut held = self.held();
        let Held {
            segments,
            step,
            used,
            ..
        } = &mut *held;
        segments.retain(|&segment, units| {
            units.retain(|&block, entry| {
                entry.cached = None;
                let key = (segment, block);
                step.as_ref().is_some_and(|step| step.keys.contains(&key)) || used.holds(key)
            });
            !units.is_empty()
        });
        held.lists = [Ends::default(); 2];
        held.bytes = 0;
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn delete(&self, segment: u64) {
        let mut held = self.held();
        let numbers: Vec<usize> = held
            .segments
            .get(&segment)
            .map_or_default(|units| units.keys().copied().collect());
        for number in numbers {
            held.evict((segment, number));
        }
    }
}
