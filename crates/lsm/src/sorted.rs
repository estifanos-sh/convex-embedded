//! A memtable's writes sorted into one run, one entry a key
//! (docs/spec/storage/segments.md, Sorted): its blocks laid in slabs, each as a segment's block lies unpacked ([`View`]), keys
//! sharing their prefixes within restart runs and each value after its key. Only a key's newest
//! version is kept, and one a range deletion of its memtable hides is left out, so every entry
//! stands at the stamp the run was made at. A point read searches every restart's key where it
//! lies, and walks one restart run; a scan rebuilds keys as it walks.
//!
//! A slab is made once at its size and filled by whole blocks, so a run is written without
//! growing or shrinking a buffer, either of which copies what it held beside the copy: a run is
//! never twice resident while it is made.

use std::cmp::Ordering;
use std::ops::Bound;

use crate::Error;
use crate::frame::{length, varint};
use crate::memtable::Memtable;
use crate::ranged::Ranged;
use crate::segment::{RESTART, View, common, rebuild};

/// Bytes of entries a block holds before it closes: a segment's block.
const BLOCK: usize = 4 * 1024;
/// The most bytes a slab is made with, unless one block needs more: four 64 KiB spans less the 64
/// bytes a page allocator keeps before a block that size (`value::region`'s `HEAD`). A slab is made
/// at what the sort may still write, up to this, and the block that does not fit a slab's rest
/// starts the next, so a slab leaves less than a block unused.
const SLAB: usize = 4 * 64 * 1024 - 64;

pub(crate) struct Sorted {
    slabs: Box<[Vec<u8>]>,
    /// Each block's slab and where it starts there: it ends where the next in its slab starts, the
    /// last at the slab's end.
    blocks: Box<[(u32, u32)]>,
    /// Every restart, in key order, so a point read compares whole keys where they lie rather
    /// than parsing an entry at each step of its search.
    restarts: Box<[Restart]>,
    /// The stamp of the last operation it holds: a range deletion stamped later hides its entries.
    pub(crate) stamp: u64,
    tally: Tally,
}

#[derive(Clone, Copy, Default)]
struct Tally {
    len: u64,
    work: u64,
    deleted: u64,
    deleted_work: u64,
}

impl Tally {
    fn add(&mut self, other: Self) {
        self.len += other.len;
        self.work += other.work;
        self.deleted += other.deleted;
        self.deleted_work += other.deleted_work;
    }
}

/// A restart: its block, and where its entry starts there, a shared length of 0 and then its key
/// as a field.
#[derive(Clone, Copy)]
struct Restart {
    block: u32,
    at: u32,
}

/// A run being written, one entry at a time, in key order.
struct Writer {
    slabs: Vec<Vec<u8>>,
    blocks: Vec<(u32, u32)>,
    index: Vec<Restart>,
    /// The most the sort still writes: what it may write less the blocks laid.
    left: usize,
    /// The open block.
    block: Vec<u8>,
    /// The open block's restarts.
    restarts: Vec<u32>,
    /// The key pushed last into the open block, which the next one shares its prefix with.
    last: Vec<u8>,
    /// Entries in the open block.
    entries: usize,
    open: Tally,
    tally: Tally,
}

impl Writer {
    /// A writer for at most `entries` entries whose keys, values and nine bytes each come to at
    /// most `work`, nine bytes being three varints of up to 21 bits. Each block adds its restarts
    /// and their count, so it writes at most `room` bytes: its first slab is made at that, at most
    /// a slab's, and its restarts once at what those need.
    fn new(work: u64, entries: usize) -> Self {
        let work = usize::try_from(work).unwrap_or(usize::MAX);
        let blocks = work.div_ceil(BLOCK) + 1;
        let restarts = entries.div_ceil(RESTART) + blocks;
        let room = work.saturating_add(4 * restarts).saturating_add(4 * blocks);
        Self {
            slabs: vec![Vec::with_capacity(room.min(SLAB))],
            blocks: Vec::new(),
            index: Vec::with_capacity(restarts),
            left: room,
            block: Vec::with_capacity(2 * BLOCK),
            restarts: Vec::with_capacity(BLOCK / RESTART),
            last: Vec::new(),
            entries: 0,
            open: Tally::default(),
            tally: Tally::default(),
        }
    }

    fn push(&mut self, key: &[u8], value: Option<&[u8]>) {
        let shared = if self.entries.is_multiple_of(RESTART) {
            self.restarts.push(length(self.block.len()));
            self.index.push(Restart {
                block: length(self.blocks.len()),
                at: length(self.block.len()),
            });
            0
        } else {
            common(&self.last, key)
        };
        self.entries += 1;
        let suffix = key.get(shared..).unwrap_or_default();
        varint(&mut self.block, shared);
        varint(&mut self.block, suffix.len());
        self.block.extend_from_slice(suffix);
        self.last.truncate(shared);
        self.last.extend_from_slice(suffix);
        let own = key.len() as u64 + 9;
        self.open.len += 1;
        if let Some(value) = value {
            varint(&mut self.block, value.len() + 1);
            self.block.extend_from_slice(value);
            self.open.work += own + value.len() as u64;
        } else {
            varint(&mut self.block, 0);
            self.open.work += own;
            self.open.deleted += 1;
            self.open.deleted_work += own;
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
        let block = std::mem::take(&mut self.block);
        let tally = std::mem::take(&mut self.open);
        self.lay(&block, tally);
        self.block = block;
        self.block.clear();
        self.restarts.clear();
        self.entries = 0;
    }

    /// docs/spec/storage/segments.md, Sorted
    fn carry(&mut self, older: &Sorted, number: usize) -> Result<(), Error> {
        self.close();
        let view = older.view(number);
        let mut tally = Tally::default();
        let mut at = 0;
        while at < view.end() {
            let (entry, next) = view.entry(at)?;
            let own = (entry.shared + entry.suffix.len()) as u64 + 9;
            tally.len += 1;
            if let Some(value) = entry.value {
                tally.work += own + value.len() as u64;
            } else {
                tally.work += own;
                tally.deleted += 1;
                tally.deleted_work += own;
            }
            at = next;
        }
        let block = length(self.blocks.len());
        for restart in 0..view.restarts() {
            self.index.push(Restart {
                block,
                at: length(view.restart(restart)),
            });
        }
        self.lay(older.laid(number), tally);
        Ok(())
    }

    fn lay(&mut self, bytes: &[u8], tally: Tally) {
        let fits = self
            .slabs
            .last()
            .is_some_and(|slab| slab.capacity() - slab.len() >= bytes.len());
        if !fits {
            let made = Vec::with_capacity(self.left.min(SLAB).max(bytes.len()));
            match self.slabs.last_mut() {
                Some(slab) if slab.is_empty() => *slab = made,
                _ => self.slabs.push(made),
            }
        }
        let slab = self.slabs.len() - 1;
        if let Some(laid) = self.slabs.last_mut() {
            self.blocks.push((length(slab), length(laid.len())));
            laid.extend_from_slice(bytes);
        }
        self.tally.add(tally);
        self.left = self.left.saturating_sub(bytes.len());
    }

    fn finish(mut self, stamp: u64) -> Sorted {
        self.close();
        if let Some(last) = self.slabs.last_mut() {
            last.shrink_to_fit();
        }
        Sorted {
            slabs: self.slabs.into_boxed_slice(),
            blocks: self.blocks.into_boxed_slice(),
            restarts: self.index.into_boxed_slice(),
            stamp,
            tally: self.tally,
        }
    }
}

impl Sorted {
    /// The newest version of each key `memtable` holds over the entries of `older`, the run its
    /// memtable was sorted into before, less what `ranges` hides of either: made at `stamp`, the
    /// last operation either holds. One pass over both in key order, each key compared once and
    /// each old entry's key rebuilt where it is read, never copied out.
    pub(crate) fn new(
        memtable: &Memtable,
        older: Option<&Self>,
        ranges: &Ranged,
        stamp: u64,
    ) -> Result<Self, Error> {
        let mut writer = Writer::new(
            older.map_or_default(Self::work) + memtable.work(),
            older.map_or_default(Self::len) + memtable.len(),
        );
        let mut walk = Walk::default();
        let mut old_head = match older {
            Some(older) => walk.next(older)?,
            None => None,
        };
        let older_stamp = older.map_or_default(|older| older.stamp);
        memtable.newest(&mut |key, at, value| {
            while let (Some(held), Some(older)) = (old_head, older) {
                match walk.key.as_slice().cmp(key) {
                    Ordering::Less if walk.first && older.carries(&walk, Some(key), ranges)? => {
                        writer.carry(older, walk.block)?;
                        old_head = walk.skip(older)?;
                    }
                    Ordering::Less => {
                        if !ranges.hides(&walk.key, older_stamp) {
                            writer.push(&walk.key, held.value());
                        }
                        old_head = walk.next(older)?;
                    }
                    Ordering::Equal => {
                        old_head = walk.next(older)?;
                        break;
                    }
                    Ordering::Greater => break,
                }
            }
            if !ranges.hides(key, at) {
                writer.push(key, value);
            }
            Ok(())
        })?;
        while let (Some(held), Some(older)) = (old_head, older) {
            if walk.first && older.carries(&walk, None, ranges)? {
                writer.carry(older, walk.block)?;
                old_head = walk.skip(older)?;
                continue;
            }
            if !ranges.hides(&walk.key, older_stamp) {
                writer.push(&walk.key, held.value());
            }
            old_head = walk.next(older)?;
        }
        Ok(writer.finish(stamp))
    }

    /// docs/spec/storage/segments.md, Sorted
    fn carries(&self, walk: &Walk, bound: Option<&[u8]>, ranges: &Ranged) -> Result<bool, Error> {
        let next = match self.blocks.get(walk.block + 1) {
            Some(_) => Some(self.view(walk.block + 1).restart_key(0)?),
            None => None,
        };
        let below = match (next, bound) {
            (Some(next), Some(bound)) => next <= bound,
            (_, None) => true,
            (None, Some(_)) => false,
        };
        Ok(below && !ranges.touches(&walk.key, next, self.stamp))
    }

    fn blocks(&self) -> usize {
        self.blocks.len()
    }

    fn view(&self, block: usize) -> View<'_> {
        View::new(self.laid(block))
    }

    fn laid(&self, block: usize) -> &[u8] {
        let Some(&(slab, start)) = self.blocks.get(block) else {
            return &[];
        };
        let laid = self.slabs.get(slab as usize).map_or_default(Vec::as_slice);
        let end = match self.blocks.get(block + 1) {
            Some(&(next, end)) if next == slab => end as usize,
            _ => laid.len(),
        };
        laid.get(start as usize..end).unwrap_or_default()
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

    /// The whole key `restart` holds, where it lies in its block.
    fn restart_key(&self, restart: Restart) -> &[u8] {
        let Some(&(slab, start)) = self.blocks.get(restart.block as usize) else {
            return &[];
        };
        let from = start as usize + restart.at as usize + 1;
        let laid = self.slabs.get(slab as usize).map_or_default(Vec::as_slice);
        value::Lax::new(laid.get(from..).unwrap_or_default())
            .field()
            .unwrap_or_default()
    }

    /// What it holds for `key`, `None` for nothing: a search of every restart's key, then a walk
    /// of one restart run.
    pub(crate) fn get(&self, key: &[u8]) -> Result<Option<Kept<'_>>, Error> {
        let restarts = &*self.restarts;
        let (mut low, mut high) = (0, restarts.len());
        while low < high {
            let middle = low + (high - low) / 2;
            let below = restarts
                .get(middle)
                .is_some_and(|&restart| self.restart_key(restart) <= key);
            if below {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let Some(&restart) = low.checked_sub(1).and_then(|run| restarts.get(run)) else {
            return Ok(None);
        };
        let view = self.view(restart.block as usize);
        let stop = match restarts.get(low) {
            Some(next) if next.block == restart.block => next.at as usize,
            _ => view.end(),
        };
        let mut found = None;
        view.walk(key, (restart.at as usize, stop), &mut |value| {
            found = Some(Kept::new(value));
        })?;
        Ok(found)
    }

    /// Its entries within the bounds, ascending or descending, deletions among them, walked in
    /// `buffers`, which [`Entries::buffers`] hands back.
    pub(crate) fn entries<'a>(
        &'a self,
        (lower, upper): (Bound<&'a [u8]>, Bound<&'a [u8]>),
        descending: bool,
        buffers: Buffers,
    ) -> Entries<'a> {
        let Buffers { key, run, keys } = buffers;
        Entries {
            sorted: self,
            lower,
            upper,
            descending,
            pass: Pass::Fresh,
            walk: Walk {
                block: 0,
                at: 0,
                key,
                first: false,
            },
            run,
            keys,
        }
    }

    /// Keys it holds, deletions among them.
    pub(crate) fn len(&self) -> usize {
        usize::try_from(self.tally.len).unwrap_or(usize::MAX)
    }

    /// The work a fold of it stands for: each key, value and nine bytes.
    pub(crate) const fn work(&self) -> u64 {
        self.tally.work
    }

    pub(crate) const fn deleted(&self) -> u64 {
        self.tally.deleted
    }

    pub(crate) const fn deleted_work(&self) -> u64 {
        self.tally.deleted_work
    }

    /// The bytes it holds: its slabs as made, where its blocks start and its restarts.
    pub(crate) fn held(&self) -> usize {
        self.slabs.iter().map(Vec::capacity).sum::<usize>()
            + self.blocks.len() * size_of::<(u32, u32)>()
            + self.restarts.len() * size_of::<Restart>()
    }

    /// Bytes of the values it holds, for the bench's resident count.
    #[cfg(feature = "counters")]
    pub(crate) fn values(&self) -> Result<u64, Error> {
        let mut entries = self.entries(
            (Bound::Unbounded, Bound::Unbounded),
            false,
            Buffers::default(),
        );
        let (mut key, mut values) = (Vec::new(), 0);
        while let Some(value) = entries.next_into(&mut key)? {
            values += value.value().map_or_default(<[u8]>::len) as u64;
            key.clear();
        }
        Ok(values)
    }
}

/// A run's entries from a place in one of its blocks to its end, each key rebuilt in [`Self::key`]
/// over the one before, as the block shares its prefix.
#[derive(Default)]
struct Walk {
    block: usize,
    /// The next entry's offset in the block.
    at: usize,
    key: Vec<u8>,
    first: bool,
}

impl Walk {
    /// Rebuilds the next key of `sorted` in [`Self::key`] and answers what the run holds for it,
    /// or `None` once the walk ends.
    fn next<'a>(&mut self, sorted: &'a Sorted) -> Result<Option<Kept<'a>>, Error> {
        let mut view = sorted.view(self.block);
        while self.at >= view.end() {
            if self.block + 1 >= sorted.blocks() {
                return Ok(None);
            }
            self.block += 1;
            self.at = 0;
            view = sorted.view(self.block);
        }
        self.first = self.at == 0;
        let (entry, next) = view.entry(self.at)?;
        rebuild(&mut self.key, &entry)?;
        self.at = next;
        let value = entry
            .value
            .map(|value| view.entries().get(value).ok_or_else(overrun))
            .transpose()?;
        Ok(Some(Kept::new(value)))
    }

    fn skip<'a>(&mut self, sorted: &'a Sorted) -> Result<Option<Kept<'a>>, Error> {
        self.block += 1;
        self.at = 0;
        self.next(sorted)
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

#[cold]
#[optimize(size)]
#[inline(never)]
fn overrun() -> Error {
    Error::corrupt("a sorted run", "an entry overruns its block")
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

/// The buffers a walk of a run rebuilds its keys in, kept from one scan to the next.
#[derive(Default)]
pub(crate) struct Buffers {
    key: Vec<u8>,
    run: Vec<Held>,
    keys: Vec<u8>,
}

/// A run's entries within bounds, in one direction. Ascending, it walks each block from the
/// restart run the lower bound falls in; descending, it reads one restart run at a time from the
/// one the upper bound falls in and hands its entries out last first.
/// docs/spec/storage/reads.md
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Fresh,
    Begun,
    Ended,
}

pub(crate) struct Entries<'a> {
    sorted: &'a Sorted,
    lower: Bound<&'a [u8]>,
    upper: Bound<&'a [u8]>,
    descending: bool,
    pass: Pass,
    /// Ascending: the walk itself. Descending: its block, the restart runs of the block still to
    /// read (the last one first) as its offset, and its key the one read last.
    walk: Walk,
    /// Descending: the run read last, its entries still to hand out.
    run: Vec<Held>,
    keys: Vec<u8>,
}

impl<'a> Entries<'a> {
    /// Its buffers, emptied, for the next walk.
    pub(crate) fn buffers(self) -> Buffers {
        let (mut key, mut run, mut keys) = (self.walk.key, self.run, self.keys);
        key.clear();
        run.clear();
        keys.clear();
        Buffers { key, run, keys }
    }

    /// Places the walk at its first entry.
    fn start(&mut self) -> Result<(), Error> {
        self.pass = Pass::Begun;
        let sorted = self.sorted;
        if sorted.blocks() == 0 {
            self.pass = Pass::Ended;
            return Ok(());
        }
        if self.descending {
            let block = match self.upper {
                Bound::Included(bound) | Bound::Excluded(bound) => sorted.block(bound)?,
                Bound::Unbounded => sorted.blocks().checked_sub(1),
            };
            let Some(block) = block else {
                self.pass = Pass::Ended;
                return Ok(());
            };
            let view = sorted.view(block);
            let run = match self.upper {
                Bound::Included(bound) | Bound::Excluded(bound) => view.run(bound)?,
                Bound::Unbounded => view.restarts().checked_sub(1),
            };
            self.walk.block = block;
            self.walk.at = run.map_or_default(|run| run + 1);
        } else {
            let block = match self.lower {
                Bound::Included(bound) | Bound::Excluded(bound) => sorted.block(bound)?,
                Bound::Unbounded => None,
            };
            let view = sorted.view(block.unwrap_or(0));
            let run = match (self.lower, block) {
                (Bound::Included(bound) | Bound::Excluded(bound), Some(_)) => view.run(bound)?,
                _ => None,
            };
            self.walk.block = block.unwrap_or(0);
            self.walk.at = run.map_or_default(|run| view.restart(run));
        }
        Ok(())
    }

    /// Appends the next key to `out` and answers what the run holds for it, or leaves `out` as it
    /// was once the walk ends.
    pub(crate) fn next_into(&mut self, out: &mut Vec<u8>) -> Result<Option<Kept<'a>>, Error> {
        if self.pass == Pass::Fresh {
            self.start()?;
        }
        if self.descending {
            self.back(out)
        } else {
            self.forth(out)
        }
    }

    fn forth(&mut self, out: &mut Vec<u8>) -> Result<Option<Kept<'a>>, Error> {
        while self.pass != Pass::Ended {
            let Some(kept) = self.walk.next(self.sorted)? else {
                self.pass = Pass::Ended;
                break;
            };
            if past(&self.walk.key, self.upper) {
                self.pass = Pass::Ended;
                break;
            }
            if short(&self.walk.key, self.lower) {
                continue;
            }
            out.extend_from_slice(&self.walk.key);
            return Ok(Some(kept));
        }
        Ok(None)
    }

    fn back(&mut self, out: &mut Vec<u8>) -> Result<Option<Kept<'a>>, Error> {
        let sorted = self.sorted;
        loop {
            if let Some(held) = self.run.pop() {
                let (start, end) = (held.key.0 as usize, held.key.1 as usize);
                out.extend_from_slice(self.keys.get(start..end).ok_or_else(overrun)?);
                self.keys.truncate(start);
                let entries = sorted.view(self.walk.block).entries();
                let value = held
                    .value
                    .map(|(start, end)| {
                        entries
                            .get(start as usize..end as usize)
                            .ok_or_else(overrun)
                    })
                    .transpose()?;
                return Ok(Some(Kept::new(value)));
            }
            if self.pass == Pass::Ended {
                return Ok(None);
            }
            if self.walk.at == 0 {
                if self.walk.block == 0 {
                    self.pass = Pass::Ended;
                    return Ok(None);
                }
                self.walk.block -= 1;
                self.walk.at = sorted.view(self.walk.block).restarts();
                continue;
            }
            self.walk.at -= 1;
            let view = sorted.view(self.walk.block);
            let (mut at, stop) = (view.restart(self.walk.at), view.run_end(self.walk.at));
            self.walk.key.clear();
            self.keys.clear();
            while at < stop {
                let (entry, next) = view.entry(at)?;
                rebuild(&mut self.walk.key, &entry)?;
                at = next;
                if past(&self.walk.key, self.upper) {
                    break;
                }
                if short(&self.walk.key, self.lower) {
                    self.pass = Pass::Ended;
                    continue;
                }
                let start = length(self.keys.len());
                self.keys.extend_from_slice(&self.walk.key);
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
