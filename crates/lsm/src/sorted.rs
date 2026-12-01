//! A memtable's writes sorted into one run, one entry a key
//! (docs/spec/storage/segments.md, Sorted): its blocks laid in slabs, each as a segment's block lies unpacked ([`View`]), keys
//! sharing their prefixes within restart runs and each value after its key. Only a key's newest
//! version is kept, and one a range deletion of its memtable hides is left out, so every entry
//! stands at the stamp the run was made at. A point read searches the blocks' first keys, then one
//! block's restarts, and walks one restart run; a scan rebuilds keys as it walks.
//!
//! A slab is made once at its size and filled by whole blocks, so a run is written without
//! growing or shrinking a buffer, either of which copies what it held beside the copy: a run is
//! never twice resident while it is made.

use std::ops::Bound;

use crate::Error;
use crate::frame::{length, varint};
use crate::memtable::Memtable;
use crate::ranged::Ranged;
use crate::segment::{RESTART, View, common, rebuild};

/// Bytes of entries a block holds before it closes: a segment's block.
const BLOCK: usize = 4 * 1024;
/// Bytes a slab is made with, unless one block needs more: four 64 KiB spans less the 64 bytes a
/// page allocator keeps before a block that size (`value::region`'s `HEAD`). The block that does
/// not fit a slab's rest starts the next, so a slab leaves less than a block unused.
const SLAB: usize = 4 * 64 * 1024 - 64;

pub(crate) struct Sorted {
    slabs: Box<[Vec<u8>]>,
    /// Each block's slab and where it starts there: it ends where the next in its slab starts, the
    /// last at the slab's end.
    blocks: Box<[(u32, u32)]>,
    /// The stamp of the last operation it holds: a range deletion stamped later hides its entries.
    pub(crate) stamp: u64,
    len: usize,
    work: u64,
    deleted: u64,
    deleted_work: u64,
}

/// A run being written, one entry at a time, in key order.
struct Writer {
    slabs: Vec<Vec<u8>>,
    blocks: Vec<(u32, u32)>,
    /// The open block.
    block: Vec<u8>,
    /// The open block's restarts.
    restarts: Vec<u32>,
    /// The key pushed last into the open block, which the next one shares its prefix with.
    last: Vec<u8>,
    /// Entries in the open block.
    entries: usize,
    len: usize,
    work: u64,
    deleted: u64,
    deleted_work: u64,
}

impl Writer {
    /// A writer whose first slab is made with `room` bytes, at most a slab's.
    fn new(room: usize) -> Self {
        Self {
            slabs: vec![Vec::with_capacity(room.min(SLAB))],
            blocks: Vec::new(),
            block: Vec::with_capacity(2 * BLOCK),
            restarts: Vec::with_capacity(BLOCK / RESTART),
            last: Vec::new(),
            entries: 0,
            len: 0,
            work: 0,
            deleted: 0,
            deleted_work: 0,
        }
    }

    fn push(&mut self, key: &[u8], value: Option<&[u8]>) {
        let shared = if self.entries.is_multiple_of(RESTART) {
            self.restarts.push(length(self.block.len()));
            0
        } else {
            common(&self.last, key)
        };
        self.entries += 1;
        varint(&mut self.block, shared);
        varint(&mut self.block, key.len() - shared);
        self.block.extend_from_slice(&key[shared..]);
        self.last.clear();
        self.last.extend_from_slice(key);
        let own = key.len() as u64 + 9;
        self.len += 1;
        if let Some(value) = value {
            varint(&mut self.block, value.len() + 1);
            self.block.extend_from_slice(value);
            self.work += own + value.len() as u64;
        } else {
            varint(&mut self.block, 0);
            self.work += own;
            self.deleted += 1;
            self.deleted_work += own;
        }
        if self.block.len() >= BLOCK {
            self.close();
        }
    }

    /// Ends the open block with its restarts and their count, and lays it in a slab.
    fn close(&mut self) {
        if self.entries == 0 {
            return;
        }
        for restart in &self.restarts {
            self.block.extend_from_slice(&restart.to_le_bytes());
        }
        self.block
            .extend_from_slice(&length(self.restarts.len()).to_le_bytes());
        let fits = self
            .slabs
            .last()
            .is_some_and(|slab| slab.capacity() - slab.len() >= self.block.len());
        if !fits {
            let made = Vec::with_capacity(SLAB.max(self.block.len()));
            match self.slabs.last_mut() {
                Some(slab) if slab.is_empty() => *slab = made,
                _ => self.slabs.push(made),
            }
        }
        let slab = self.slabs.len() - 1;
        if let Some(laid) = self.slabs.last_mut() {
            self.blocks.push((length(slab), length(laid.len())));
            laid.extend_from_slice(&self.block);
        }
        self.block.clear();
        self.restarts.clear();
        self.entries = 0;
    }

    fn finish(mut self, stamp: u64) -> Sorted {
        self.close();
        if let Some(last) = self.slabs.last_mut() {
            last.shrink_to_fit();
        }
        Sorted {
            slabs: self.slabs.into_boxed_slice(),
            blocks: self.blocks.into_boxed_slice(),
            stamp,
            len: self.len,
            work: self.work,
            deleted: self.deleted,
            deleted_work: self.deleted_work,
        }
    }
}

impl Sorted {
    /// The newest version of each key `memtable` holds over the entries of `older`, the run its
    /// memtable was sorted into before, less what `ranges` hides of either: made at `stamp`, the
    /// last operation either holds.
    pub(crate) fn new(
        memtable: &Memtable,
        older: Option<&Self>,
        ranges: &Ranged,
        stamp: u64,
    ) -> Result<Self, Error> {
        let mut writer = Writer::new(older.map_or_default(Self::held) + memtable.held());
        let mut fresh = memtable.range(Bound::Unbounded, Bound::Unbounded, false, u64::MAX);
        let mut fresh_key = Vec::new();
        let mut fresh_head = fresh.next_into(&mut fresh_key);
        let mut old = older.map(|older| older.entries(Bound::Unbounded, Bound::Unbounded, false));
        let mut old_key = Vec::new();
        let mut old_head = match old.as_mut() {
            Some(entries) => entries.next_into(&mut old_key)?,
            None => None,
        };
        let older_stamp = older.map_or_default(|older| older.stamp);
        loop {
            let take_fresh = match (fresh_head, &old_head) {
                (None, None) => break,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (Some(_), Some(_)) => fresh_key <= old_key,
            };
            if take_fresh {
                if let Some(spot) = fresh_head {
                    let (at, write) = memtable.stamp(spot);
                    if !ranges.hides(&fresh_key, at) {
                        writer.push(&fresh_key, write.then(|| memtable.value(spot)));
                    }
                }
                if old_head.is_some() && fresh_key == old_key {
                    old_key.clear();
                    old_head = match old.as_mut() {
                        Some(entries) => entries.next_into(&mut old_key)?,
                        None => None,
                    };
                }
                fresh_key.clear();
                fresh_head = fresh.next_into(&mut fresh_key);
            } else {
                if let Some(value) = old_head
                    && !ranges.hides(&old_key, older_stamp)
                {
                    writer.push(&old_key, value.value());
                }
                old_key.clear();
                old_head = match old.as_mut() {
                    Some(entries) => entries.next_into(&mut old_key)?,
                    None => None,
                };
            }
        }
        Ok(writer.finish(stamp))
    }

    fn blocks(&self) -> usize {
        self.blocks.len()
    }

    fn view(&self, block: usize) -> View<'_> {
        let Some(&(slab, start)) = self.blocks.get(block) else {
            return View::new(&[]);
        };
        let laid = self.slabs.get(slab as usize).map_or_default(Vec::as_slice);
        let end = match self.blocks.get(block + 1) {
            Some(&(next, end)) if next == slab => end as usize,
            _ => laid.len(),
        };
        View::new(laid.get(start as usize..end).unwrap_or_default())
    }

    /// The last block whose first key is at most `key`, if any is.
    fn block(&self, key: &[u8]) -> Result<Option<usize>, Error> {
        let (mut low, mut high) = (0, self.blocks());
        while low < high {
            let middle = low + (high - low) / 2;
            if self.view(middle).restart_key(0)? <= key {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        Ok(low.checked_sub(1))
    }

    /// What it holds for `key`, `None` for nothing.
    pub(crate) fn get(&self, key: &[u8]) -> Result<Option<Kept<'_>>, Error> {
        let Some(block) = self.block(key)? else {
            return Ok(None);
        };
        let mut found = None;
        self.view(block)
            .find(key, &mut |value| found = Some(Kept::new(value)))?;
        Ok(found)
    }

    /// Its entries within the bounds, ascending or descending, deletions among them.
    pub(crate) fn entries<'a>(
        &'a self,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
    ) -> Entries<'a> {
        Entries {
            sorted: self,
            lower,
            upper,
            descending,
            started: false,
            ended: false,
            block: 0,
            at: 0,
            key: Vec::new(),
            run: Vec::new(),
            keys: Vec::new(),
        }
    }

    /// Keys it holds, deletions among them.
    pub(crate) const fn len(&self) -> usize {
        self.len
    }

    /// The work a fold of it stands for: each key, value and nine bytes.
    pub(crate) const fn work(&self) -> u64 {
        self.work
    }

    pub(crate) const fn deleted(&self) -> u64 {
        self.deleted
    }

    pub(crate) const fn deleted_work(&self) -> u64 {
        self.deleted_work
    }

    /// The bytes it holds: its slabs as made and where its blocks start.
    pub(crate) fn held(&self) -> usize {
        self.slabs.iter().map(Vec::capacity).sum::<usize>()
            + self.blocks.len() * size_of::<(u32, u32)>()
    }

    /// Bytes of the values it holds, for the bench's resident count.
    #[cfg(feature = "counters")]
    pub(crate) fn values(&self) -> Result<u64, Error> {
        let mut entries = self.entries(Bound::Unbounded, Bound::Unbounded, false);
        let (mut key, mut values) = (Vec::new(), 0);
        while let Some(value) = entries.next_into(&mut key)? {
            values += value.value().map_or_default(<[u8]>::len) as u64;
            key.clear();
        }
        Ok(values)
    }
}

fn past(key: &[u8], upper: Bound<&[u8]>) -> bool {
    match upper {
        Bound::Included(bound) => key > bound,
        Bound::Excluded(bound) => key >= bound,
        Bound::Unbounded => false,
    }
}

fn short(key: &[u8], lower: Bound<&[u8]>) -> bool {
    match lower {
        Bound::Included(bound) => key < bound,
        Bound::Excluded(bound) => key <= bound,
        Bound::Unbounded => false,
    }
}

/// What the run holds for a key: its value, borrowed from the run, or its deletion.
#[derive(Clone, Copy)]
pub(crate) enum Kept<'a> {
    Value(&'a [u8]),
    Deleted,
}

impl<'a> Kept<'a> {
    const fn new(value: Option<&'a [u8]>) -> Self {
        match value {
            Some(value) => Self::Value(value),
            None => Self::Deleted,
        }
    }

    /// Its value, `None` for a deletion.
    pub(crate) const fn value(self) -> Option<&'a [u8]> {
        match self {
            Self::Value(value) => Some(value),
            Self::Deleted => None,
        }
    }
}

/// One entry of a restart run a descending walk read: where its key lies in `keys`, and where its
/// value lies in the run's bytes, `None` for a deletion.
struct Held {
    key: (u32, u32),
    value: Option<(u32, u32)>,
}

/// A run's entries within bounds, in one direction. Ascending, it walks each block from the
/// restart run the lower bound falls in; descending, it reads one restart run at a time from the
/// one the upper bound falls in and hands its entries out last first.
pub(crate) struct Entries<'a> {
    sorted: &'a Sorted,
    lower: Bound<&'a [u8]>,
    upper: Bound<&'a [u8]>,
    descending: bool,
    started: bool,
    ended: bool,
    block: usize,
    /// Ascending: the next entry's offset in the block. Descending: the restart runs of the block
    /// still to read, the last one first.
    at: usize,
    /// Ascending: the key read last, the next one's prefix.
    key: Vec<u8>,
    /// Descending: the run read last, its entries still to hand out.
    run: Vec<Held>,
    keys: Vec<u8>,
}

impl<'a> Entries<'a> {
    /// Places the walk at its first entry.
    fn start(&mut self) -> Result<(), Error> {
        self.started = true;
        let sorted = self.sorted;
        if sorted.blocks() == 0 {
            self.ended = true;
            return Ok(());
        }
        if self.descending {
            let block = match self.upper {
                Bound::Included(bound) | Bound::Excluded(bound) => sorted.block(bound)?,
                Bound::Unbounded => sorted.blocks().checked_sub(1),
            };
            let Some(block) = block else {
                self.ended = true;
                return Ok(());
            };
            let view = sorted.view(block);
            let run = match self.upper {
                Bound::Included(bound) | Bound::Excluded(bound) => view.run(bound)?,
                Bound::Unbounded => view.restarts().checked_sub(1),
            };
            self.block = block;
            self.at = run.map_or_default(|run| run + 1);
        } else {
            let block = match self.lower {
                Bound::Included(bound) | Bound::Excluded(bound) => sorted.block(bound)?,
                Bound::Unbounded => None,
            };
            self.block = block.unwrap_or(0);
            let view = sorted.view(self.block);
            let run = match (self.lower, block) {
                (Bound::Included(bound) | Bound::Excluded(bound), Some(_)) => view.run(bound)?,
                _ => None,
            };
            self.at = run.map_or_default(|run| view.restart(run));
        }
        Ok(())
    }

    /// Appends the next key to `out` and answers what the run holds for it, or leaves `out` as it
    /// was once the walk ends.
    pub(crate) fn next_into(&mut self, out: &mut Vec<u8>) -> Result<Option<Kept<'a>>, Error> {
        if !self.started {
            self.start()?;
        }
        if self.descending {
            self.back(out)
        } else {
            self.forth(out)
        }
    }

    fn forth(&mut self, out: &mut Vec<u8>) -> Result<Option<Kept<'a>>, Error> {
        let sorted = self.sorted;
        while !self.ended {
            if self.block >= sorted.blocks() {
                self.ended = true;
                break;
            }
            let view = sorted.view(self.block);
            if self.at >= view.end() {
                self.block += 1;
                self.at = 0;
                self.key.clear();
                continue;
            }
            let (entry, next) = view.entry(self.at)?;
            rebuild(&mut self.key, &entry)?;
            self.at = next;
            if past(&self.key, self.upper) {
                self.ended = true;
                break;
            }
            if short(&self.key, self.lower) {
                continue;
            }
            out.extend_from_slice(&self.key);
            let entries = view.entries();
            return Ok(Some(Kept::new(entry.value.map(|value| &entries[value]))));
        }
        Ok(None)
    }

    fn back(&mut self, out: &mut Vec<u8>) -> Result<Option<Kept<'a>>, Error> {
        let sorted = self.sorted;
        loop {
            if let Some(held) = self.run.pop() {
                let (start, end) = (held.key.0 as usize, held.key.1 as usize);
                out.extend_from_slice(&self.keys[start..end]);
                self.keys.truncate(start);
                let entries = sorted.view(self.block).entries();
                return Ok(Some(Kept::new(
                    held.value
                        .map(|(start, end)| &entries[start as usize..end as usize]),
                )));
            }
            if self.ended {
                return Ok(None);
            }
            if self.at == 0 {
                if self.block == 0 {
                    self.ended = true;
                    return Ok(None);
                }
                self.block -= 1;
                self.at = sorted.view(self.block).restarts();
                continue;
            }
            self.at -= 1;
            let view = sorted.view(self.block);
            let (mut at, stop) = (view.restart(self.at), view.run_end(self.at));
            self.key.clear();
            self.keys.clear();
            while at < stop {
                let (entry, next) = view.entry(at)?;
                rebuild(&mut self.key, &entry)?;
                at = next;
                if past(&self.key, self.upper) {
                    break;
                }
                if short(&self.key, self.lower) {
                    self.ended = true;
                    continue;
                }
                let start = length(self.keys.len());
                self.keys.extend_from_slice(&self.key);
                self.run.push(Held {
                    key: (start, length(self.keys.len())),
                    value: entry
                        .value
                        .map(|value| (length(value.start), length(value.end))),
                });
            }
        }
    }
}
