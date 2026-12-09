use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::filter::Filter;
use crate::index::Part;
use crate::segment::Block;

/// Where a partition is cached among its segment's blocks: past every block number.
const PART: usize = 1 << (usize::BITS - 1);
const FILTER: usize = 1 << (usize::BITS - 2);

/// Segment blocks as they lie in their files, and the partitions of their block indexes and their
/// filters (docs/spec/storage/segments.md, Partitions), shared by every segment of one engine,
/// bounded together by the bytes they hold, evicted by CLOCK: the ring's front is next to go, a block hit since it was
/// last passed goes to the back instead, and a block a long scan read goes in at the front. With room, a scan's blocks
/// stay for a scan that repeats; when full, a scan evicts only what it read itself, never the
/// blocks that point reads keep hitting. Only a query's reads admit blocks: a write's admit only
/// partitions ([`crate::Admit::Index`]), and a merge's and a read of bytes read once and in
/// sequence nothing ([`crate::Admit::Pass`]), a hit of theirs leaving the reference bit as it
/// was (docs/spec/storage/segments.md, Admission).
pub(crate) struct Cache {
    budget: usize,
    state: Mutex<Held>,
    hits: AtomicU64,
    misses: AtomicU64,
    /// Entries scans and merges parsed from blocks (`Counters::decoded`).
    decoded: AtomicU64,
}

/// What the cache holds for one key: a block, a partition or a partition's filter.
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

/// What the ring knows of an entry since it last passed it; any mark but `Cold` keeps it one pass.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Mark {
    Cold,
    /// Carried through a merge from blocks reads were hitting, and not hit since. Not hot: were it,
    /// every later merge would carry its keys again, and one read would cache a whole table
    /// (docs/spec/storage/segments.md, Hot).
    Carried,
    Hit,
}

/// Hashes the cache's keys, segment ids and block numbers the engine itself assigns, by one
/// multiply: no caller chooses them, so nothing needs `SipHash`'s resistance to chosen keys.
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
    /// By segment, then block, so a segment's blocks leave together.
    blocks: Numbered<u64, Numbered<usize, Entry>>,
    /// Holds the key of every cached block once, and the keys of deleted segments' blocks until
    /// the ring passes them or they outnumber the live ones; segment ids are never reused, so
    /// such a key never names a block again.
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

    /// The block, if cached, counted as a hit; `touch` marks it hit for the ring.
    pub(crate) fn read(&self, segment: u64, block: usize, touch: bool) -> Option<Arc<Block>> {
        let Unit::Block(block) = self.find((segment, block), touch)? else {
            return None;
        };
        self.hits.fetch_add(1, Ordering::Relaxed);
        Some(block)
    }

    /// Whether the block is cached, neither counted nor marked: a look at what a read need not
    /// fetch.
    pub(crate) fn peek(&self, segment: u64, block: usize) -> bool {
        self.find((segment, block), false).is_some()
    }

    /// Partition `part` of `segment`, if cached, counted as a hit; `touch` marks it hit.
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

    /// Counts a block, partition or filter a read decoded from its file.
    pub(crate) fn missed(&self) {
        self.misses.fetch_add(1, Ordering::Relaxed);
    }

    /// Counts `entries` a scan or merge parsed from a block.
    pub(crate) fn decoded(&self, entries: usize) {
        self.decoded.fetch_add(entries as u64, Ordering::Relaxed);
    }

    /// The blocks reads found cached, the blocks they decoded from files, and the entries scans
    /// and merges parsed from blocks.
    pub(crate) fn counts(&self) -> (u64, u64, u64) {
        (
            self.hits.load(Ordering::Relaxed),
            self.misses.load(Ordering::Relaxed),
            self.decoded.load(Ordering::Relaxed),
        )
    }

    /// The bytes of the blocks it holds.
    #[cfg(feature = "counters")]
    pub(crate) fn bytes(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bytes
    }

    /// Whether any block of `segment` is cached.
    pub(crate) fn holds(&self, segment: u64) -> bool {
        let held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        held.blocks.contains_key(&segment)
    }

    /// The bytes block `block` of `segment` holds, if it is cached and a read hit it since the
    /// ring last passed it.
    pub(crate) fn hot(&self, segment: u64, block: usize) -> Option<usize> {
        let held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        held.blocks
            .get(&segment)
            .and_then(|blocks| blocks.get(&block))
            .filter(|entry| entry.mark == Mark::Hit)
            .map(|entry| entry.unit.size())
    }

    /// Caches a block a merge carries forward from hot blocks it replaces: it outlasts one pass of
    /// the ring as they would have, and is hot once a read hits it.
    pub(crate) fn warm(&self, segment: u64, block: usize, decoded: &Arc<Block>) {
        self.insert(
            (segment, block),
            Unit::Block(Arc::clone(decoded)),
            false,
            Mark::Carried,
        );
    }

    /// Caches a block: `cold` when a long scan read it, so it is the first to go.
    pub(crate) fn write(&self, segment: u64, block: usize, decoded: &Arc<Block>, cold: bool) {
        self.insert(
            (segment, block),
            Unit::Block(Arc::clone(decoded)),
            cold,
            Mark::Cold,
        );
    }

    /// Caches partition `part` of `segment`.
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

    /// Evicts blocks by CLOCK until the bytes held fit the budget.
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

    /// Drops every block, for an engine that closed.
    pub(crate) fn clear(&self) {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = Held::default();
    }

    /// Drops every block of a segment the engine no longer keeps.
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
