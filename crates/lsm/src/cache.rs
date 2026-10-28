use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::segment::Block;

/// Segment blocks as they lie in their files, shared by every segment of one engine, bounded
/// together by the bytes they hold, evicted by CLOCK: the ring's front is next to go, a block hit since it was
/// last passed goes to the back instead, and a block a long scan read goes in at the front. With room, a scan's blocks
/// stay for a scan that repeats; when full, a scan evicts only what it read itself, never the
/// blocks that point reads keep hitting. A read of bytes read once and in sequence passes the cache by
/// ([`crate::Admit::Pass`]).
pub(crate) struct Cache {
    budget: usize,
    state: Mutex<Held>,
    hits: AtomicU64,
    misses: AtomicU64,
    /// Entries scans and merges parsed from blocks (`Counters::decoded`).
    decoded: AtomicU64,
}

struct Entry {
    block: Arc<Block>,
    referenced: bool,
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

/// The counts an `Arc` keeps beside the block it shares.
const SHARED: usize = 2 * size_of::<usize>();

/// Bytes a table's allocation spans: a slot and a control byte per bucket, a bucket for each
/// seven of eight entries it has room for, and one group of control bytes past them
/// (`hashbrown`'s layout).
fn table<K, V>(map: &Numbered<K, V>) -> usize {
    let room = map.capacity();
    if room == 0 {
        return 0;
    }
    let buckets = (room * 8 / 7).next_power_of_two();
    buckets * (size_of::<(K, V)>() + 1) + 16
}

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

    /// The block, if cached, counted as a hit.
    pub(crate) fn read(&self, segment: u64, block: usize) -> Option<Arc<Block>> {
        let block = self.peek(segment, block)?;
        self.hits.fetch_add(1, Ordering::Relaxed);
        Some(block)
    }

    /// The block, if cached, without counting a hit: a look at what a read need not fetch.
    pub(crate) fn peek(&self, segment: u64, block: usize) -> Option<Arc<Block>> {
        let mut held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = held.entry((segment, block))?;
        entry.referenced = true;
        Some(Arc::clone(&entry.block))
    }

    /// Counts a block a read decoded from its file.
    pub(crate) fn missed(&self) {
        self.misses.fetch_add(1, Ordering::Relaxed);
    }

    /// Counts `entries` a scan or merge parsed from a block.
    pub(crate) fn decoded(&self, entries: usize) {
        self.decoded.fetch_add(entries as u64, Ordering::Relaxed);
    }

    /// Bytes it holds: its blocks, each in its shared allocation, and the tables and ring that
    /// find and order them.
    pub(crate) fn bytes(&self) -> usize {
        let held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let entries: usize = held
            .blocks
            .values()
            .map(|blocks| table(blocks) + blocks.len() * SHARED)
            .sum();
        held.bytes
            + entries
            + table(&held.blocks)
            + held.ring.capacity() * size_of::<(u64, usize)>()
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

    /// Whether any block of `segment` is cached.
    pub(crate) fn holds(&self, segment: u64) -> bool {
        let held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        held.blocks.contains_key(&segment)
    }

    /// Whether block `block` of `segment` is cached and was hit since the ring last passed it.
    pub(crate) fn hot(&self, segment: u64, block: usize) -> bool {
        let held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        held.blocks
            .get(&segment)
            .and_then(|blocks| blocks.get(&block))
            .is_some_and(|entry| entry.referenced)
    }

    /// Caches a block a merge carries forward from hot blocks it replaces: hit already, so it
    /// outlasts one pass of the ring as they would have.
    pub(crate) fn warm(&self, segment: u64, block: usize, decoded: &Arc<Block>) {
        self.insert((segment, block), decoded, false, true);
    }

    /// Caches a block: `cold` when a long scan read it, so it is the first to go.
    pub(crate) fn write(&self, segment: u64, block: usize, decoded: &Arc<Block>, cold: bool) {
        self.insert((segment, block), decoded, cold, false);
    }

    fn insert(&self, key: (u64, usize), decoded: &Arc<Block>, cold: bool, referenced: bool) {
        let mut held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = held.entry(key) {
            entry.referenced |= referenced;
            return;
        }
        held.blocks.entry(key.0).or_default().insert(
            key.1,
            Entry {
                block: Arc::clone(decoded),
                referenced,
            },
        );
        if cold {
            held.ring.push_front(key);
        } else {
            held.ring.push_back(key);
        }
        held.bytes += decoded.size();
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
            if entry.referenced {
                entry.referenced = false;
                held.ring.push_back(oldest);
            } else if let Some(dropped) = held.remove(oldest) {
                held.bytes -= dropped.block.size();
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
            .map(|entry| entry.block.size())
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
