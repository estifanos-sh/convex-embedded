use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use crate::segment::Block;

/// Decoded segment blocks shared by every segment of one engine, bounded by the bytes they hold,
/// evicted by CLOCK: the ring's front is next to go, a block hit since it was last passed goes to
/// the back instead, and a block a long scan read goes in at the front. With room, a scan's blocks
/// stay for a scan that repeats; when full, a scan evicts only what it read itself, never the
/// blocks that point reads keep hitting.
pub(crate) struct Cache {
    budget: usize,
    state: Mutex<Held>,
    #[cfg(feature = "testkit")]
    decoded: std::sync::atomic::AtomicUsize,
    #[cfg(feature = "testkit")]
    compared: std::sync::atomic::AtomicUsize,
    #[cfg(feature = "testkit")]
    seeks: std::sync::atomic::AtomicUsize,
}

struct Entry {
    block: Arc<Block>,
    referenced: bool,
}

#[derive(Default)]
struct Held {
    /// By segment, then block, so a segment's blocks leave together.
    blocks: HashMap<u64, HashMap<usize, Entry>>,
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
            #[cfg(feature = "testkit")]
            decoded: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(feature = "testkit")]
            compared: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(feature = "testkit")]
            seeks: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Counts a block decoded from its bytes, cached or not.
    #[cfg(feature = "testkit")]
    pub(crate) fn decoded(&self) {
        self.decoded
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Counts one comparison of two keys a merge made to order its sources.
    #[cfg_attr(
        not(feature = "testkit"),
        expect(clippy::unused_self, reason = "a testkit counter")
    )]
    pub(crate) fn compared(&self) {
        #[cfg(feature = "testkit")]
        self.compared
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Counts one search of a segment's block index for where a range starts.
    #[cfg_attr(
        not(feature = "testkit"),
        expect(clippy::unused_self, reason = "a testkit counter")
    )]
    pub(crate) fn seeked(&self) {
        #[cfg(feature = "testkit")]
        self.seeks
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Comparisons and block index searches since the engine opened.
    #[cfg(feature = "testkit")]
    pub(crate) fn work(&self) -> (usize, usize) {
        (
            self.compared.load(std::sync::atomic::Ordering::Relaxed),
            self.seeks.load(std::sync::atomic::Ordering::Relaxed),
        )
    }

    /// Blocks decoded since the engine opened.
    #[cfg(feature = "testkit")]
    pub(crate) fn blocks(&self) -> usize {
        self.decoded.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn read(&self, segment: u64, block: usize) -> Option<Arc<Block>> {
        let mut held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = held.entry((segment, block))?;
        entry.referenced = true;
        Some(Arc::clone(&entry.block))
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

    /// Caches a decoded block: `cold` when a long scan read it, so it is the first to go.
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
        while held.bytes > self.budget {
            let Some(oldest) = held.ring.pop_front() else {
                break;
            };
            let Some(entry) = held.entry(oldest) else {
                held.stale -= 1;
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

    #[cfg(feature = "testkit")]
    pub(crate) fn bytes(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bytes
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
