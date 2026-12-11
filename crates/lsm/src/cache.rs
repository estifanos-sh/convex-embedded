use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::filter::Filter;
use crate::index::Part;
use crate::segment::Block;

/// docs/spec/storage/lsm.yaml, Clock
const PART: usize = 1 << (usize::BITS - 1);
const FILTER: usize = 1 << (usize::BITS - 2);

/// docs/spec/storage/lsm.yaml, Clock; docs/spec/storage/segments.md, Admission
pub(crate) struct Cache {
    budget: usize,
    state: Mutex<Held>,
    hits: AtomicU64,
    misses: AtomicU64,
    /// docs/spec/storage/reads.md, Counts
    decoded: AtomicU64,
}

/// docs/spec/storage/lsm.yaml, Clock
enum Unit {
    Block(Arc<Block>),
    Part(Arc<Part>),
    Filter(Arc<Filter>),
}

impl Unit {
    fn size(&self) -> usize {
        match self {
            Self::Block(block) => block.size(),
            Self::Part(part) => part.held(),
            Self::Filter(filter) => filter.held(),
        }
    }
}

struct Entry {
    unit: Unit,
    mark: Mark,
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
struct Numbers(u64);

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

type Numbered<K, V> = HashMap<K, V, BuildHasherDefault<Numbers>>;

#[derive(Default)]
struct Held {
    /// docs/spec/storage/lsm.yaml, Clock
    blocks: Numbered<u64, Numbered<usize, Entry>>,
    /// docs/spec/storage/lsm.yaml, Clock
    ring: VecDeque<(u64, usize)>,
    stale: usize,
    bytes: usize,
}

impl Held {
    fn entry(&mut self, (segment, block): (u64, usize)) -> Option<&mut Entry> {
        self.blocks.get_mut(&segment)?.get_mut(&block)
    }

    fn remove(&mut self, (segment, block): (u64, usize)) -> Option<Entry> {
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
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            decoded: AtomicU64::new(0),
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
        if touch {
            entry.mark = Mark::Hit;
        }
        Some(match &entry.unit {
            Unit::Block(block) => Unit::Block(Arc::clone(block)),
            Unit::Part(part) => Unit::Part(Arc::clone(part)),
            Unit::Filter(filter) => Unit::Filter(Arc::clone(filter)),
        })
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
            entry.mark = entry.mark.max(mark);
            return;
        }
        let size = unit.size();
        held.blocks
            .entry(key.0)
            .or_default()
            .insert(key.1, Entry { unit, mark });
        if cold {
            held.ring.push_front(key);
        } else {
            held.ring.push_back(key);
        }
        held.bytes += size;
        self.room(&mut held);
    }

    /// docs/spec/storage/lsm.yaml, Clock
    fn room(&self, held: &mut Held) {
        while held.bytes > self.budget {
            let Some(oldest) = held.ring.pop_front() else {
                break;
            };
            let Some(entry) = held.entry(oldest) else {
                held.stale = held.stale.saturating_sub(1);
                continue;
            };
            if entry.mark != Mark::Cold {
                entry.mark = Mark::Cold;
                held.ring.push_back(oldest);
            } else if let Some(dropped) = held.remove(oldest) {
                held.bytes -= dropped.unit.size();
            }
        }
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn clear(&self) {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = Held::default();
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn delete(&self, segment: u64) {
        let mut held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(blocks) = held.blocks.remove(&segment) else {
            return;
        };
        held.bytes -= blocks
            .values()
            .map(|entry| entry.unit.size())
            .sum::<usize>();
        held.stale += blocks.len();
        if held.stale * 2 > held.ring.len() {
            let Held { blocks, ring, .. } = &mut *held;
            ring.retain(|(segment, block)| {
                blocks
                    .get(segment)
                    .is_some_and(|blocks| blocks.contains_key(block))
            });
            held.stale = 0;
        }
    }
}
