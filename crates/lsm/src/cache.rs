use std::any::Any;
use std::cell::{Cell, RefCell, RefMut};
use std::collections::HashMap;
use std::collections::hash_map::Entry::Occupied;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

use crate::engine::Admit;
use crate::filter::Filter;
use crate::index::Part;
use crate::probe::Probe;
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
    pub(crate) probe: Probe,
}

/// docs/spec/storage/lsm.yaml, Clock
trait Unit: Any + Send + Sync {
    fn size(&self) -> usize;
}

impl Unit for Block {
    fn size(&self) -> usize {
        Block::size(self)
    }
}

impl Unit for Part {
    fn size(&self) -> usize {
        self.held()
    }
}

impl Unit for Filter {
    fn size(&self) -> usize {
        self.held()
    }
}

fn typed<T: Unit>(unit: Arc<dyn Unit>) -> Option<Arc<T>> {
    let unit: Arc<dyn Any + Send + Sync> = unit;
    unit.downcast().ok()
}

type Key = (u64, usize);

/// An end of a list, and the side of an entry that faces it.
const FRONT: usize = 0;
const BACK: usize = 1;

struct Entry {
    unit: Arc<dyn Unit>,
    mark: Mark,
    stamp: u64,
    /// The entries toward the list's front and back.
    near: [Option<Key>; 2],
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

type Units = Numbered<Key, Arc<dyn Unit>>;

/// docs/spec/storage/segments.md, Admission
#[derive(Default)]
struct Step {
    units: Units,
    bytes: usize,
}

/// docs/spec/storage/segments.md, Admission
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Until {
    #[default]
    Wrote,
    Closed,
}

/// The units a write, or a close, holds until it ends.
#[derive(Default)]
struct Used {
    until: Until,
    units: Units,
}

/// docs/spec/storage/lsm.yaml, Clock
struct Clock {
    segments: Numbered<u64, Numbered<usize, Entry>>,
    /// The cold list's ends, then the warm list's.
    lists: [[Option<Key>; 2]; 2],
    /// The last stamp taken at each end.
    stamps: [u64; 2],
    bytes: usize,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            segments: Numbered::default(),
            lists: [[None; 2]; 2],
            stamps: [u64::MAX / 2, u64::MAX / 2 + 1],
            bytes: 0,
        }
    }
}

impl Clock {
    fn entry(&self, (segment, block): Key) -> Option<&Entry> {
        self.segments.get(&segment)?.get(&block)
    }

    fn entry_mut(&mut self, (segment, block): Key) -> Option<&mut Entry> {
        self.segments.get_mut(&segment)?.get_mut(&block)
    }

    /// The pointer that names what lies past `near` toward `side`: the neighbor's own, or, with no
    /// neighbor, the list's other end.
    fn pointer(&mut self, list: usize, near: Option<Key>, side: usize) -> &mut Option<Key> {
        match near.and_then(|(segment, block)| self.segments.get_mut(&segment)?.get_mut(&block)) {
            Some(entry) => &mut entry.near[side],
            None => &mut self.lists[list][1 - side],
        }
    }

    /// docs/spec/storage/lsm.yaml, Clock
    fn unlink(&mut self, list: usize, [before, after]: [Option<Key>; 2]) {
        *self.pointer(list, before, BACK) = after;
        *self.pointer(list, after, FRONT) = before;
    }

    /// docs/spec/storage/lsm.yaml, Clock
    fn link(&mut self, key: Key, mark: Mark, end: usize) {
        let list = mark.list();
        let near = self.lists[list][end].replace(key);
        *self.pointer(list, near, end) = Some(key);
        let stamp = self.stamps[end].wrapping_add_signed([-1, 1][end]);
        self.stamps[end] = stamp;
        if let Some(entry) = self.entry_mut(key) {
            entry.mark = mark;
            entry.stamp = stamp;
            entry.near = [near; 2];
            entry.near[end] = None;
        }
    }

    fn add(&mut self, key @ (segment, block): Key, unit: Arc<dyn Unit>, mark: Mark, end: usize) {
        self.bytes += unit.size();
        let entry = Entry {
            unit,
            mark,
            stamp: 0,
            near: [None; 2],
        };
        self.segments
            .entry(segment)
            .or_default()
            .insert(block, entry);
        self.link(key, mark, end);
    }

    /// docs/spec/storage/lsm.yaml, Clock
    fn place(&mut self, key: Key, mark: Mark, end: usize) {
        let Some(entry) = self.entry(key) else {
            return;
        };
        let (old, near) = (entry.mark, entry.near);
        self.unlink(old.list(), near);
        self.link(key, mark, end);
    }

    fn evict(&mut self, (segment, block): Key) {
        let Occupied(mut units) = self.segments.entry(segment) else {
            return;
        };
        let Some(entry) = units.get_mut().remove(&block) else {
            return;
        };
        if units.get().is_empty() {
            units.remove();
        }
        self.bytes -= entry.unit.size();
        self.unlink(entry.mark.list(), entry.near);
    }

    /// docs/spec/storage/lsm.yaml, Clock
    fn age(&mut self) {
        let [cold, warm] = self.lists.map(|ends| ends[FRONT]);
        let stamp = |key: Option<Key>| Some(self.entry(key?)?.stamp);
        let cold = stamp(cold).unwrap_or(u64::MAX);
        if let Some(warm) = warm
            && stamp(Some(warm)) < Some(cold)
        {
            self.place(warm, Mark::Cold, BACK);
        }
    }

    /// docs/spec/storage/lsm.yaml, Clock
    fn room(&mut self, budget: usize) {
        while self.bytes > budget {
            self.age();
            let Some(oldest) = self.lists[0][FRONT] else {
                break;
            };
            self.evict(oldest);
        }
    }
}

#[derive(Default)]
struct Held {
    clock: Clock,
    /// docs/spec/storage/segments.md, Admission
    step: Option<Step>,
    /// docs/spec/storage/segments.md, Admission
    used: Option<Used>,
}

impl Held {
    fn stepped(&self, key: Key) -> Option<Arc<dyn Unit>> {
        self.step.as_ref()?.units.get(&key).map(Arc::clone)
    }

    fn lent(&self, key: Key) -> Option<Arc<dyn Unit>> {
        self.used.as_ref()?.units.get(&key).map(Arc::clone)
    }

    /// docs/spec/storage/segments.md, Admission
    ///
    /// A pass takes a unit a close holds into its step.
    fn passed(&mut self, key: Key) -> Option<Arc<dyn Unit>> {
        let used = self.used.as_mut()?;
        match used.until {
            Until::Wrote => used.units.get(&key).map(Arc::clone),
            Until::Closed => {
                let unit = used.units.remove(&key)?;
                self.keep(key, Arc::clone(&unit));
                Some(unit)
            }
        }
    }

    /// docs/spec/storage/segments.md, Admission
    fn keep(&mut self, key: Key, unit: Arc<dyn Unit>) {
        let Some(step) = &mut self.step else {
            return;
        };
        step.bytes += unit.size();
        Probe::held(step.bytes);
        step.units.insert(key, unit);
    }
}

/// docs/spec/storage/segments.md, Admission
pub(crate) struct Hold<'c>(&'c Cache);

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        self.0.held().step = None;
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
            probe: Probe::of_cache(),
        }
    }

    fn held(&self) -> RefMut<'_, Held> {
        self.held.borrow_mut()
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn fetched(&self, segment: u64, blocks: std::ops::Range<usize>, pass: bool) {
        self.probe.fetch(pass, || self.stepping(), segment, blocks);
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn holding(&self, segment: u64, block: usize, scanned: usize) {
        self.probe
            .holding(|| self.stepping(), segment, block, scanned);
    }

    fn stepping(&self) -> bool {
        self.held().step.is_some()
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn read(&self, segment: u64, block: usize, touch: bool) -> Option<Arc<Block>> {
        let block = typed(self.find((segment, block), touch)?)?;
        self.hits.set(self.hits.get() + 1);
        Some(block)
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn peek(&self, segment: u64, block: usize) -> bool {
        self.find((segment, block), false).is_some()
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn part(&self, segment: u64, part: usize, touch: bool) -> Option<Arc<Part>> {
        self.looked((segment, PART | part), touch)
    }

    pub(crate) fn filter(&self, segment: u64, part: usize, touch: bool) -> Option<Arc<Filter>> {
        self.looked((segment, FILTER | part), touch)
    }

    /// A partition or filter counts as a hit only where the read touches it.
    fn looked<T: Unit>(&self, key: Key, touch: bool) -> Option<Arc<T>> {
        let unit = typed(self.find(key, touch)?)?;
        self.hits.set(self.hits.get() + u64::from(touch));
        Some(unit)
    }

    fn find(&self, key: Key, touch: bool) -> Option<Arc<dyn Unit>> {
        let mut held = self.held();
        let entry = held.clock.entry(key)?;
        let (unit, mark) = (Arc::clone(&entry.unit), entry.mark);
        // docs/spec/storage/lsm.yaml, Clock
        if touch && mark < Mark::Hit {
            held.clock.place(key, Mark::Hit, BACK);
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
        self.held().clock.bytes
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn holds(&self, segment: u64) -> bool {
        self.held().clock.segments.contains_key(&segment)
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn hot(&self, segment: u64, block: usize) -> Option<usize> {
        self.held()
            .clock
            .entry((segment, block))
            .filter(|entry| entry.mark == Mark::Hit)
            .map(|entry| entry.unit.size())
    }

    /// docs/spec/storage/segments.md, Hot
    pub(crate) fn warm(&self, segment: u64, block: usize, decoded: &Arc<Block>) {
        let unit = Arc::clone(decoded);
        self.insert((segment, block), unit, Mark::Carried, BACK);
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn write(&self, segment: u64, block: usize, decoded: &Arc<Block>, cold: bool) {
        let unit = Arc::clone(decoded);
        let end = if cold { FRONT } else { BACK };
        self.insert((segment, block), unit, Mark::Cold, end);
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn write_part(&self, segment: u64, part: usize, decoded: &Arc<Part>) {
        let unit = Arc::clone(decoded);
        self.insert((segment, PART | part), unit, Mark::Cold, BACK);
    }

    pub(crate) fn write_filter(&self, segment: u64, part: usize, decoded: &Arc<Filter>) {
        let unit = Arc::clone(decoded);
        self.insert((segment, FILTER | part), unit, Mark::Cold, BACK);
    }

    fn insert(&self, key: Key, unit: Arc<dyn Unit>, mark: Mark, end: usize) {
        let mut held = self.held();
        let Some(old) = held.clock.entry(key).map(|entry| entry.mark) else {
            // A unit a write holds is shared, not held twice.
            let unit = held.lent(key).unwrap_or(unit);
            held.clock.add(key, unit, mark, end);
            held.clock.room(self.budget);
            return;
        };
        if old < mark {
            held.clock.place(key, mark, BACK);
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn hold(&self) -> Hold<'_> {
        self.held().step = Some(Step::default());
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
            Admit::Index => held.lent(key),
            Admit::Pass => held.stepped(key).or_else(|| held.passed(key)),
        };
        typed(unit?)
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keeps(&self, segment: u64, block: usize, admit: Admit) -> bool {
        let key = (segment, block);
        let held = self.held();
        match admit {
            Admit::Cache => false,
            Admit::Index => held.lent(key).is_some(),
            Admit::Pass => held.stepped(key).or_else(|| held.lent(key)).is_some(),
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn writing(&self) {
        self.held().used.get_or_insert_with(Used::default);
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn wrote(&self) {
        self.held().used.take_if(|used| used.until == Until::Wrote);
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn closing(&self) {
        self.held().used.get_or_insert_with(Used::default).until = Until::Closed;
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn closed(&self) {
        self.held().used = None;
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn hit(&self, segment: u64, block: usize, admit: Admit, decoded: &Arc<Block>) {
        let key = (segment, block);
        let mut held = self.held();
        let Some(Used {
            until: Until::Closed,
            units,
        }) = &mut held.used
        else {
            return;
        };
        match admit {
            Admit::Index => {
                let unit = Arc::clone(decoded);
                units.insert(key, unit);
            }
            Admit::Pass => {
                units.remove(&key);
            }
            Admit::Cache => {}
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keep_used(&self, segment: u64, block: usize, decoded: &Arc<Block>, long: bool) {
        if let Some(used) = &mut self.held().used
            && !(long && used.until == Until::Wrote)
        {
            let unit = Arc::clone(decoded);
            used.units.insert((segment, block), unit);
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn held_part(&self, segment: u64, part: usize) -> Option<Arc<Part>> {
        typed(self.held().stepped((segment, PART | part))?)
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn held_filter(&self, segment: u64, part: usize) -> Option<Arc<Filter>> {
        typed(self.held().stepped((segment, FILTER | part))?)
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keep_block(&self, segment: u64, block: usize, decoded: &Arc<Block>) {
        let unit = Arc::clone(decoded);
        self.held().keep((segment, block), unit);
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keep_part(&self, segment: u64, part: usize, decoded: &Arc<Part>) {
        let unit = Arc::clone(decoded);
        self.held().keep((segment, PART | part), unit);
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keep_filter(&self, segment: u64, part: usize, decoded: &Arc<Filter>) {
        let unit = Arc::clone(decoded);
        self.held().keep((segment, FILTER | part), unit);
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn clear(&self) {
        self.held().clock = Clock::default();
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn delete(&self, segment: u64) {
        let mut held = self.held();
        let numbers: Vec<usize> = held
            .clock
            .segments
            .get(&segment)
            .map_or_default(|units| units.keys().copied().collect());
        for number in numbers {
            held.clock.evict((segment, number));
        }
    }
}
