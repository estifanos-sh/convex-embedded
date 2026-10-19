use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::segment::Block;

/// Segment blocks as they lie in their files, and what the engine's owner derives from them and
/// keeps resident (`charge`), shared by every segment of one engine, bounded together by the bytes
/// they hold, evicted by CLOCK: the ring's front is next to go, a block hit since it was
/// last passed goes to the back instead, and a block a long scan read goes in at the front. With room, a scan's blocks
/// stay for a scan that repeats; when full, a scan evicts only what it read itself, never the
/// blocks that point reads keep hitting. A read of bytes read once and in sequence passes the cache by
/// ([`crate::Admit::Pass`]).
pub(crate) struct Cache {
    budget: usize,
    state: Mutex<Held>,
    hits: AtomicU64,
    misses: AtomicU64,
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

/// The segment id the ring names a charge under: segment ids count up from 1 and never reach it.
const CHARGED: u64 = u64::MAX;

/// Bytes the owner holds resident beside the blocks, under its own key.
struct Charge {
    bytes: usize,
    referenced: bool,
    /// Held until released: in the budget, never evicted.
    pinned: bool,
    /// Whether the ring names it.
    ringed: bool,
}

#[derive(Default)]
struct Held {
    /// By segment, then block, so a segment's blocks leave together.
    blocks: Numbered<u64, Numbered<usize, Entry>>,
    charges: Numbered<usize, Charge>,
    /// Charges the ring evicted, until the owner takes them (`evicted`).
    evicted: Vec<usize>,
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

    /// The blocks reads found cached and the blocks they decoded from files.
    pub(crate) fn counts(&self) -> (u64, u64) {
        (
            self.hits.load(Ordering::Relaxed),
            self.misses.load(Ordering::Relaxed),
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
        self.room(&mut held, None);
    }

    /// Evicts by CLOCK until the bytes held fit the budget: a block, or a charge the owner then
    /// drops (`evicted`). A pinned charge leaves the ring and stays held. The charge `using` is
    /// what the owner is using now, so it goes last: alone past the budget it stays, and the next
    /// thing held pushes it out.
    fn room(&self, held: &mut Held, using: Option<usize>) {
        while held.bytes > self.budget {
            let Some(oldest) = held.ring.pop_front() else {
                break;
            };
            if oldest.0 == CHARGED && Some(oldest.1) == using {
                let alone = held.ring.is_empty();
                held.ring.push_back(oldest);
                if alone {
                    break;
                }
                continue;
            }
            if oldest.0 == CHARGED {
                let Some(charge) = held.charges.get_mut(&oldest.1) else {
                    held.stale = held.stale.saturating_sub(1);
                    continue;
                };
                if charge.pinned {
                    charge.ringed = false;
                    continue;
                }
                if charge.referenced {
                    charge.referenced = false;
                    held.ring.push_back(oldest);
                } else if let Some(dropped) = held.charges.remove(&oldest.1) {
                    held.bytes -= dropped.bytes;
                    held.evicted.push(oldest.1);
                }
                continue;
            }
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

    /// Holds `bytes` of the owner's under `key`, in place of what it held there, as just used:
    /// `pinned` while the owner cannot let them go. What the charge pushes past the budget is
    /// evicted, other charges included; the owner takes their keys from `evicted`.
    pub(crate) fn charge(&self, key: usize, bytes: usize, pinned: bool) {
        let mut held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let before = held.charges.get(&key).map(|charge| charge.bytes);
        let charge = held.charges.entry(key).or_insert(Charge {
            bytes: 0,
            referenced: false,
            pinned,
            ringed: false,
        });
        charge.referenced = before.is_some();
        charge.bytes = bytes;
        charge.pinned = pinned;
        let ring = !pinned && !charge.ringed;
        if ring {
            charge.ringed = true;
            held.ring.push_back((CHARGED, key));
        }
        held.bytes = held.bytes - before.unwrap_or(0) + bytes;
        self.room(&mut held, Some(key));
    }

    /// Drops the charge under `key`, which the owner no longer holds.
    pub(crate) fn release(&self, key: usize) {
        let mut held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(charge) = held.charges.remove(&key) {
            held.bytes -= charge.bytes;
            if charge.ringed {
                held.stale += 1;
            }
        }
    }

    /// The keys of the charges evicted since the last call.
    pub(crate) fn evicted(&self) -> Vec<usize> {
        std::mem::take(
            &mut self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .evicted,
        )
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
            let Held {
                blocks,
                charges,
                ring,
                ..
            } = &mut *held;
            ring.retain(|(segment, block)| {
                if *segment == CHARGED {
                    return charges.get(block).is_some_and(|charge| charge.ringed);
                }
                blocks
                    .get(segment)
                    .is_some_and(|blocks| blocks.contains_key(block))
            });
            held.stale = 0;
        }
    }
}
