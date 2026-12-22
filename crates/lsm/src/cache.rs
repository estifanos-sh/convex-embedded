use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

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
    state: Mutex<Held>,
    /// docs/spec/storage/segments.md, Admission
    step: Mutex<Option<Step>>,
    /// docs/spec/storage/segments.md, Admission
    used: Mutex<Use>,
    hits: AtomicU64,
    misses: AtomicU64,
    /// docs/spec/storage/reads.md, Counts
    decoded: AtomicU64,
    /// docs/spec/storage/lsm.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) reach: u64,
    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    write: AtomicU64,
}

/// docs/spec/storage/segments.md, Admission
struct Step {
    owner: std::thread::ThreadId,
    units: HashMap<(u64, usize), Unit>,
    bytes: usize,
}

/// docs/spec/storage/segments.md, Admission
type Blocks = Numbered<Key, Arc<Block>>;

/// docs/spec/storage/segments.md, Admission
#[derive(Default)]
enum Use {
    #[default]
    Idle,
    Write(Blocks),
    Close(Blocks),
}

impl Use {
    const fn close(&mut self) -> Option<&mut Blocks> {
        match self {
            Self::Close(held) => Some(held),
            Self::Idle | Self::Write(_) => None,
        }
    }

    const fn held(&mut self) -> Option<&mut Blocks> {
        match self {
            Self::Write(held) | Self::Close(held) => Some(held),
            Self::Idle => None,
        }
    }
}

/// docs/spec/storage/segments.md, Admission
pub(crate) struct Hold<'c>(&'c Cache);

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        *self.0.slot() = None;
    }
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
    mark: Mark,
    /// docs/spec/storage/lsm.yaml, Clock
    before: Option<Key>,
    after: Option<Key>,
    /// docs/spec/storage/lsm.yaml, Clock
    ticket: u64,
}

/// docs/spec/storage/lsm.yaml, Clock
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Mark {
    Cold,
    /// docs/spec/storage/segments.md, Hot
    Carried,
    Hit,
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

/// docs/spec/storage/lsm.yaml, Clock
#[derive(Default, Clone, Copy)]
struct Ends {
    front: Option<Key>,
    back: Option<Key>,
}

struct Held {
    /// docs/spec/storage/lsm.yaml, Clock
    blocks: Numbered<u64, Numbered<usize, Entry>>,
    /// docs/spec/storage/lsm.yaml, Clock
    lists: [Ends; 2],
    /// docs/spec/storage/lsm.yaml, Clock
    tickets: [u64; 2],
    bytes: usize,
}

impl Default for Held {
    fn default() -> Self {
        Self {
            blocks: Numbered::default(),
            lists: [Ends::default(); 2],
            tickets: [u64::MAX / 2, u64::MAX / 2 + 1],
            bytes: 0,
        }
    }
}

impl Held {
    fn ticket(&mut self, key: Key) -> u64 {
        self.entry(key).map_or(u64::MAX, |entry| entry.ticket)
    }

    fn entry(&mut self, (segment, block): Key) -> Option<&mut Entry> {
        self.blocks.get_mut(&segment)?.get_mut(&block)
    }

    /// docs/spec/storage/lsm.yaml, Clock
    fn unlink(&mut self, key: Key) {
        let Some(entry) = self.entry(key) else {
            return;
        };
        let list = usize::from(entry.mark != Mark::Cold);
        let (before, after) = (entry.before.take(), entry.after.take());
        match before.and_then(|before| self.entry(before)) {
            Some(entry) => entry.after = after,
            None => self.lists[list].front = after,
        }
        match after.and_then(|after| self.entry(after)) {
            Some(entry) => entry.before = before,
            None => self.lists[list].back = before,
        }
    }

    /// docs/spec/storage/lsm.yaml, Clock
    fn link(&mut self, key: Key, first: bool) {
        let Some(entry) = self.entry(key) else {
            return;
        };
        let list = usize::from(entry.mark != Mark::Cold);
        let ends = self.lists[list];
        let ticket = if first {
            self.tickets[0] -= 1;
            self.tickets[0]
        } else {
            self.tickets[1] += 1;
            self.tickets[1]
        };
        let (near, far) = if first {
            (ends.front, None)
        } else {
            (None, ends.back)
        };
        let Some(entry) = self.entry(key) else {
            return;
        };
        entry.before = far;
        entry.after = near;
        entry.ticket = ticket;
        if let Some(entry) = far.and_then(|far| self.entry(far)) {
            entry.after = Some(key);
        }
        if let Some(entry) = near.and_then(|near| self.entry(near)) {
            entry.before = Some(key);
        }
        let ends = &mut self.lists[list];
        if first || ends.front.is_none() {
            ends.front = Some(key);
        }
        if !first || ends.back.is_none() {
            ends.back = Some(key);
        }
    }

    /// docs/spec/storage/lsm.yaml, Clock
    fn mark(&mut self, key: Key, mark: Mark) {
        if self.entry(key).is_none() {
            return;
        }
        self.unlink(key);
        if let Some(entry) = self.entry(key) {
            entry.mark = mark;
        }
        self.link(key, false);
    }

    fn remove(&mut self, key: Key) -> Option<Entry> {
        self.unlink(key);
        let (segment, block) = key;
        let blocks = self.blocks.get_mut(&segment)?;
        let entry = blocks.remove(&block);
        if blocks.is_empty() {
            self.blocks.remove(&segment);
        }
        entry
    }
}

impl Cache {
    pub(crate) fn new(budget: usize) -> Self {
        Self {
            budget,
            state: Mutex::default(),
            step: Mutex::new(None),
            used: Mutex::default(),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            decoded: AtomicU64::new(0),
            #[cfg(feature = "counters")]
            reach: crate::counted::SPANS.cache(),
            #[cfg(feature = "counters")]
            write: AtomicU64::new(0),
        }
    }

    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    pub(crate) fn begun(&self) {
        self.write
            .store(crate::counted::SPANS.write(), Ordering::Relaxed);
    }

    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    pub(crate) fn ended(&self) {
        self.write.store(0, Ordering::Relaxed);
    }

    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    fn open_write(&self) -> Option<(u64, u64)> {
        let write = self.write.load(Ordering::Relaxed);
        let stepping = self
            .slot()
            .as_ref()
            .is_some_and(|step| step.owner == std::thread::current().id());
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
        self.hits.fetch_add(1, Ordering::Relaxed);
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
            self.hits.fetch_add(1, Ordering::Relaxed);
        }
        Some(part)
    }

    pub(crate) fn filter(&self, segment: u64, part: usize, touch: bool) -> Option<Arc<Filter>> {
        let Unit::Filter(filter) = self.find((segment, FILTER | part), touch)? else {
            return None;
        };
        if touch {
            self.hits.fetch_add(1, Ordering::Relaxed);
        }
        Some(filter)
    }

    fn find(&self, key: (u64, usize), touch: bool) -> Option<Unit> {
        let mut held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = held.entry(key)?;
        let warm = entry.mark == Mark::Hit;
        let unit = entry.unit.share();
        // docs/spec/storage/lsm.yaml, Clock
        if touch && !warm {
            held.mark(key, Mark::Hit);
        }
        Some(unit)
    }

    /// docs/spec/storage/reads.md, Counts
    pub(crate) fn missed(&self) {
        self.misses.fetch_add(1, Ordering::Relaxed);
    }

    /// docs/spec/storage/reads.md, Counts
    pub(crate) fn decoded(&self, entries: usize) {
        self.decoded.fetch_add(entries as u64, Ordering::Relaxed);
    }

    /// docs/spec/storage/reads.md, Counts
    pub(crate) fn counts(&self) -> (u64, u64, u64) {
        (
            self.hits.load(Ordering::Relaxed),
            self.misses.load(Ordering::Relaxed),
            self.decoded.load(Ordering::Relaxed),
        )
    }

    /// docs/spec/storage/lsm.yaml, Clock
    #[cfg(feature = "counters")]
    pub(crate) fn entries(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .blocks
            .values()
            .map(HashMap::len)
            .sum()
    }

    /// docs/spec/storage/lsm.yaml, Clock
    #[cfg(feature = "counters")]
    pub(crate) fn bytes(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bytes
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn holds(&self, segment: u64) -> bool {
        let held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        held.blocks.contains_key(&segment)
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn hot(&self, segment: u64, block: usize) -> Option<usize> {
        let held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        held.blocks
            .get(&segment)
            .and_then(|blocks| blocks.get(&block))
            .filter(|entry| entry.mark == Mark::Hit)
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

    fn insert(&self, key: (u64, usize), unit: Unit, cold: bool, mark: Mark) {
        let mut held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = held.entry(key) {
            if mark > entry.mark {
                held.mark(key, mark);
            }
            return;
        }
        let size = unit.size();
        held.blocks.entry(key.0).or_default().insert(
            key.1,
            Entry {
                unit,
                mark,
                before: None,
                after: None,
                ticket: 0,
            },
        );
        held.link(key, cold);
        held.bytes += size;
        self.room(&mut held);
    }

    /// docs/spec/storage/lsm.yaml, Clock
    fn room(&self, held: &mut Held) {
        while held.bytes > self.budget {
            if let Some(oldest) = held.lists[1].front {
                let cold = held.lists[0]
                    .front
                    .map_or(u64::MAX, |cold| held.ticket(cold));
                if held.ticket(oldest) < cold {
                    #[cfg(feature = "counters")]
                    crate::counted::CACHE.fetch_add(1, Ordering::Relaxed);
                    held.mark(oldest, Mark::Cold);
                }
            }
            #[cfg(feature = "counters")]
            crate::counted::CACHE.fetch_add(1, Ordering::Relaxed);
            let Some(dropped) = held.lists[0].front.and_then(|oldest| held.remove(oldest)) else {
                break;
            };
            held.bytes -= dropped.unit.size();
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn hold(&self) -> Hold<'_> {
        *self.slot() = Some(Step {
            owner: std::thread::current().id(),
            units: HashMap::default(),
            bytes: 0,
        });
        Hold(self)
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Step>> {
        self.step.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// docs/spec/storage/segments.md, Admission
    fn held(&self, key: (u64, usize)) -> Option<Unit> {
        let step = self.slot();
        let step = step
            .as_ref()
            .filter(|step| step.owner == std::thread::current().id())?;
        step.units.get(&key).map(Unit::share)
    }

    /// docs/spec/storage/segments.md, Admission
    fn keep(&self, key: (u64, usize), unit: Unit) {
        let mut step = self.slot();
        if let Some(step) = step
            .as_mut()
            .filter(|step| step.owner == std::thread::current().id())
        {
            step.bytes += unit.size();
            #[cfg(feature = "counters")]
            crate::counted::HELD.fetch_max(step.bytes as u64, Ordering::Relaxed);
            step.units.insert(key, unit);
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn held_block(
        &self,
        segment: u64,
        block: usize,
        admit: Admit,
    ) -> Option<Arc<Block>> {
        match admit {
            Admit::Cache => return None,
            Admit::Index => return self.used().held()?.get(&(segment, block)).map(Arc::clone),
            Admit::Pass => {}
        }
        if let Some(Unit::Block(block)) = self.held((segment, block)) {
            return Some(block);
        }
        let taken = match &mut *self.used() {
            Use::Idle => return None,
            Use::Write(held) => return held.get(&(segment, block)).map(Arc::clone),
            Use::Close(held) => held.remove(&(segment, block))?,
        };
        self.keep_block(segment, block, &taken);
        Some(taken)
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keeps(&self, segment: u64, block: usize, admit: Admit) -> bool {
        match admit {
            Admit::Cache => return false,
            Admit::Index => {
                return self
                    .used()
                    .held()
                    .is_some_and(|held| held.contains_key(&(segment, block)));
            }
            Admit::Pass => {}
        }
        let step = self.slot();
        step.as_ref()
            .filter(|step| step.owner == std::thread::current().id())
            .is_some_and(|step| step.units.contains_key(&(segment, block)))
            || self
                .used()
                .held()
                .is_some_and(|held| held.contains_key(&(segment, block)))
    }

    fn used(&self) -> std::sync::MutexGuard<'_, Use> {
        self.used.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn writing(&self) {
        let mut used = self.used();
        if matches!(*used, Use::Idle) {
            *used = Use::Write(Blocks::default());
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn wrote(&self) {
        let mut used = self.used();
        if matches!(*used, Use::Write(_)) {
            *used = Use::Idle;
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn closing(&self) {
        let mut used = self.used();
        let held = used.held().map(std::mem::take);
        *used = Use::Close(held.unwrap_or_default());
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn closed(&self) {
        *self.used() = Use::Idle;
    }

    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    pub(crate) fn held_blocks(&self) -> usize {
        self.used().held().map_or_default(|held| held.len())
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn hit(&self, segment: u64, block: usize, admit: Admit, decoded: &Arc<Block>) {
        match admit {
            Admit::Index => {
                if let Use::Close(held) = &mut *self.used() {
                    held.insert((segment, block), Arc::clone(decoded));
                }
            }
            Admit::Pass => {
                if let Some(held) = self.used().close() {
                    held.remove(&(segment, block));
                }
            }
            Admit::Cache => {}
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keep_used(&self, segment: u64, block: usize, decoded: &Arc<Block>, long: bool) {
        match &mut *self.used() {
            Use::Write(held) if !long => {
                held.insert((segment, block), Arc::clone(decoded));
            }
            Use::Close(held) => {
                held.insert((segment, block), Arc::clone(decoded));
            }
            Use::Idle | Use::Write(_) => {}
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn held_part(&self, segment: u64, part: usize) -> Option<Arc<Part>> {
        match self.held((segment, PART | part))? {
            Unit::Part(part) => Some(part),
            _ => None,
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn held_filter(&self, segment: u64, part: usize) -> Option<Arc<Filter>> {
        match self.held((segment, FILTER | part))? {
            Unit::Filter(filter) => Some(filter),
            _ => None,
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keep_block(&self, segment: u64, block: usize, decoded: &Arc<Block>) {
        self.keep((segment, block), Unit::Block(Arc::clone(decoded)));
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keep_part(&self, segment: u64, part: usize, decoded: &Arc<Part>) {
        self.keep((segment, PART | part), Unit::Part(Arc::clone(decoded)));
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn keep_filter(&self, segment: u64, part: usize, decoded: &Arc<Filter>) {
        self.keep((segment, FILTER | part), Unit::Filter(Arc::clone(decoded)));
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn clear(&self) {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = Held::default();
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn delete(&self, segment: u64) {
        let mut held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let numbers: Vec<usize> = held
            .blocks
            .get(&segment)
            .map_or_default(|blocks| blocks.keys().copied().collect());
        for number in numbers {
            if let Some(dropped) = held.remove((segment, number)) {
                held.bytes -= dropped.unit.size();
            }
        }
    }
}
