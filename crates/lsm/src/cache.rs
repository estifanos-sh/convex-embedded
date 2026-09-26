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
}

struct Entry {
    block: Arc<Block>,
    referenced: bool,
}

#[derive(Default)]
struct Held {
    blocks: HashMap<(u64, usize), Entry>,
    ring: VecDeque<(u64, usize)>,
    bytes: usize,
}

impl Cache {
    pub(crate) fn new(budget: usize) -> Self {
        Self {
            budget,
            state: Mutex::default(),
            #[cfg(feature = "testkit")]
            decoded: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Counts a block decoded from its bytes, cached or not.
    #[cfg(feature = "testkit")]
    pub(crate) fn decoded(&self) {
        self.decoded
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Blocks decoded since the engine opened.
    #[cfg(feature = "testkit")]
    pub(crate) fn blocks(&self) -> usize {
        self.decoded.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn read(&self, segment: u64, block: usize) -> Option<Arc<Block>> {
        let mut held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = held.blocks.get_mut(&(segment, block))?;
        entry.referenced = true;
        Some(Arc::clone(&entry.block))
    }

    /// Caches a decoded block: `cold` when a long scan read it, so it is the first to go.
    pub(crate) fn write(&self, segment: u64, block: usize, decoded: &Arc<Block>, cold: bool) {
        let mut held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (segment, block);
        if held.blocks.contains_key(&key) {
            return;
        }
        held.blocks.insert(
            key,
            Entry {
                block: Arc::clone(decoded),
                referenced: false,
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
            let Some(entry) = held.blocks.get_mut(&oldest) else {
                continue;
            };
            if entry.referenced {
                entry.referenced = false;
                held.ring.push_back(oldest);
            } else if let Some(dropped) = held.blocks.remove(&oldest) {
                held.bytes -= dropped.block.size();
            }
        }
    }

    pub(crate) fn bytes(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bytes
    }

    /// Drops every block of a segment the engine no longer keeps.
    pub(crate) fn delete(&self, segment: u64) {
        let mut held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let Held {
            blocks,
            ring,
            bytes,
        } = &mut *held;
        blocks.retain(|(owner, _), entry| {
            if *owner == segment {
                *bytes -= entry.block.size();
            }
            *owner != segment
        });
        ring.retain(|(owner, _)| *owner != segment);
    }
}
