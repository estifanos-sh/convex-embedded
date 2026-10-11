//! An immutable sorted run. Blocks of entries, each `[length u32][checksum u32]` then the entries
//! as they are and the block's restarts, all of which the checksum covers: nothing is compressed,
//! since a fold and every merge level would search each block again, and the bytes a store keeps
//! most of (file chunks, images) do not compress. An entry is
//! `[shared varint][suffix length varint][suffix][value varint]` and, when present, the
//! value: the key is the first `shared` bytes of the key before it in the block then the suffix,
//! so keys that share a table, partition and index prefix store it once per run of entries; the
//! value varint is 0 for a deletion and the value's length plus one otherwise. Every
//! `RESTART`th entry, from the first, shares nothing and so holds its whole key: a restart. The
//! entries are followed by each restart's offset `[u32]` and their count `[u32]`, so a read finds
//! a key in a block as it lies in the file, by a search of its restarts and a walk of one run,
//! and the cache keeps blocks as they lie. Then
//! an index of every block's size (as a varint: blocks lie end to end from the file's start),
//! first key and last key, so a scan decodes only blocks holding
//! a key in its range, each key as the length it shares with the key before it (the block before's
//! last, or its own first) and the length of the rest as varints, then the rest; followed by the segment's range deletions
//! `[count u32]` then `[lower length u32][lower][upper length u32][upper]` each, and a Bloom filter
//! over every key it holds `[length u32][bits]`, and the work its entries stand for `[work u64]`
//! ([`Segment::work`]); then a footer
//! `[index offset u64][index length u32][index checksum u32][magic u32]`.

use std::cmp::Ordering;
use std::ops::Bound;
use std::sync::Arc;

use crate::cache::Cache;
use crate::checksum::Checksum;
use crate::engine::Admit;
use crate::filter::{self, Filter};
use crate::frame::{length, take, varint, Item, Source};
use crate::index::{Index, Keys};
use crate::range::Ranges;
use crate::{Error, File, Io};

const BLOCK: usize = 4 * 1024;
/// Bytes a scan's first read of uncached blocks takes: one block, so a short scan reads about
/// what it returns. Each later read of the same scan doubles it, up to `READAHEAD_MAX`.
const READAHEAD: usize = BLOCK;
/// The readahead of every segment a scan or merge reads together: each one's share is its most.
const READAHEAD_MAX: usize = 512 * 1024;
/// Blocks a scan caches like a point read's before it caches the rest cold: a short scan repeats
/// like a point read, and a long one must not evict the working set.
const CACHED: usize = 2;
const FOOTER: usize = 20;
/// Blocks of one input a merge's hot check looks at for one block it writes: an output block
/// holds about one input block's entries, and a few more cover the edges of its range.
const HOT: usize = 8;
const MAGIC: u32 = 0x4c53_4d36;
/// Entries from one restart to the next: a read of a key walks at most this many.
const RESTART: usize = 16;

pub(crate) struct Segment {
    pub(crate) id: u64,
    file: Arc<dyn File>,
    table: Table,
    cache: Arc<Cache>,
    /// The work its entries stand for: each key, value and nine bytes, as folds and merges count
    /// it, so which runs merge is a function of the entries.
    pub(crate) work: u64,
}

/// A segment's table: its block index, range deletions and filter.
struct Table {
    index: Index,
    /// Keys deleted in this segment and anything older; its own entries are newer than them.
    ranges: Ranges,
    /// Which keys the segment may hold, so a read of one it cannot skips its blocks.
    filter: Filter,
}

/// A segment being written, one entry at a time, so a merge can write it across many calls. Its
/// file becomes a segment only when `finish` syncs it.
pub(crate) struct Builder {
    id: u64,
    file: Arc<dyn File>,
    at: u64,
    out: Vec<u8>,
    index: Index,
    /// Each block's last key, which the file's index holds beside its first.
    lasts: Keys,
    block: Vec<u8>,
    /// The open block's first key, while it holds an entry.
    first: Vec<u8>,
    /// The key pushed last into the open block, which the next one shares its prefix with.
    last: Vec<u8>,
    /// The open block's restarts: where each lies in it.
    restarts: Vec<u32>,
    /// Entries in the open block.
    entries: usize,
    /// Every key's bits, set as it is pushed into a filter sized for the most keys the builder
    /// was opened for, and folded to the keys pushed once they are all in.
    filter: Filter,
    /// Keys pushed.
    count: usize,
    work: u64,
    /// Entry bytes the blocks in `out` hold, and those written since the file last synced:
    /// writes and syncs are paced by the entries.
    buffered: usize,
    unsynced: u64,
    /// The index table and footer once every entry is in, and how much of it is written.
    tail: Option<Tail>,
    /// The entries of the block closed last, and whether `closed` has answered it yet: a merge
    /// caches it when the blocks it replaces were hot.
    last_block: Vec<u8>,
    fresh: bool,
}

struct Tail {
    stage: Stage,
    ranges: Ranges,
    /// The lines the filter folds to.
    lines: usize,
    checksum: Checksum,
    /// Table bytes written so far.
    written: u64,
    /// Table bytes encoded and not yet written.
    chunk: Vec<u8>,
}

/// What a seal writes next. Each stage advances by a bounded share of the budget, so a step
/// spends on a segment's table what it spends on its entries, however large the segment.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// A pass over the filter, from this line or word on.
    Words(Words, usize),
    /// Encoding the block index from this block on.
    Index(usize),
    /// The range deletions and the filter's length.
    Ranges,
    /// The work and the footer, then the sync.
    Footer,
    Whole,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Words {
    /// Folding the filter's lines to the size its keys call for, a line at a time.
    Fold,
    /// Writing the filter, a word at a time.
    Write,
}

/// Entry bytes a builder writes between syncs, so the sync that finishes a large segment covers
/// only its tail.
const SYNC_EVERY: u64 = 8 * 1024 * 1024;

impl Builder {
    /// A builder of segment `id`, which will hold at most `keys` keys.
    pub(crate) fn open(io: &dyn Io, base: &str, id: u64, keys: usize) -> Result<Self, Error> {
        let file = io.open(&Segment::name(base, id))?;
        file.truncate(0)?;
        Ok(Self {
            id,
            file,
            at: 0,
            out: Vec::with_capacity(BLOCK * 4),
            index: Index::default(),
            lasts: Keys::default(),
            block: Vec::with_capacity(BLOCK + 1024),
            first: Vec::new(),
            last: Vec::new(),
            restarts: Vec::new(),
            entries: 0,
            filter: Filter::sized(keys),
            count: 0,
            work: 0,
            buffered: 0,
            unsynced: 0,
            tail: None,
            last_block: Vec::new(),
            fresh: false,
        })
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// The block closed since the last call, once: its number and its first and last keys.
    pub(crate) fn closed(&mut self) -> Option<(usize, &[u8], &[u8])> {
        if !std::mem::take(&mut self.fresh) {
            return None;
        }
        let number = self.index.len().checked_sub(1)?;
        Some((number, self.index.first(number), self.lasts.get(number)))
    }

    /// Caches the block closed last under this segment, as a block reads keep hitting, so the
    /// segment serves them once it is published. Costs a copy and a parse of one block.
    pub(crate) fn carry(&self, cache: &Cache) -> Result<(), Error> {
        let Some(number) = self.index.len().checked_sub(1) else {
            return Ok(());
        };
        let block = Arc::new(Block::open(self.last_block.clone(), 0)?);
        cache.warm(self.id, number, &block);
        Ok(())
    }

    /// Appends an entry; entries come sorted and unique by key.
    pub(crate) fn push(&mut self, key: &[u8], value: Option<&[u8]>) -> Result<(), Error> {
        self.filter.insert(filter::hash(key));
        self.count += 1;
        self.work += (key.len() + value.map_or(0, <[u8]>::len) + 9) as u64;
        let before = self.block.len();
        if before == 0 {
            self.first.clear();
            self.first.extend_from_slice(key);
        }
        let shared = if self.entries.is_multiple_of(RESTART) {
            self.restarts.push(length(before));
            0
        } else {
            self.last
                .iter()
                .zip(key)
                .take_while(|(held, new)| held == new)
                .count()
        };
        self.entries += 1;
        varint(&mut self.block, shared);
        varint(&mut self.block, key.len() - shared);
        self.block.extend_from_slice(&key[shared..]);
        self.last.clear();
        self.last.extend_from_slice(key);
        match value {
            Some(value) => {
                varint(&mut self.block, value.len() + 1);
                self.block.extend_from_slice(value);
            }
            None => varint(&mut self.block, 0),
        }
        if self.block.len() >= BLOCK {
            self.close_block()?;
        }
        Ok(())
    }

    fn close_block(&mut self) -> Result<(), Error> {
        if self.block.is_empty() {
            return Ok(());
        }
        for restart in &self.restarts {
            self.block.extend_from_slice(&restart.to_le_bytes());
        }
        self.block
            .extend_from_slice(&length(self.restarts.len()).to_le_bytes());
        self.restarts.clear();
        self.entries = 0;
        let entries = &self.block;
        self.index.push(
            &self.first,
            self.at + self.out.len() as u64,
            length(entries.len() + 8),
        );
        self.lasts.push(&self.last);
        self.out
            .extend_from_slice(&length(entries.len()).to_le_bytes());
        self.out
            .extend_from_slice(&crate::checksum::of(entries).to_le_bytes());
        self.out.extend_from_slice(entries);
        self.fresh = true;
        self.buffered += self.block.len();
        std::mem::swap(&mut self.block, &mut self.last_block);
        self.block.clear();
        if self.buffered >= BLOCK * 4 {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Error> {
        self.file.write(self.at, &self.out)?;
        self.at += self.out.len() as u64;
        self.out.clear();
        self.unsynced += self.buffered as u64;
        self.buffered = 0;
        if self.unsynced >= SYNC_EVERY {
            self.file.order()?;
            self.unsynced = 0;
        }
        Ok(())
    }

    /// Writes up to about `budget` bytes of the index table, range deletions, filter and footer
    /// that follow the last entry, syncing the file once all are written; answers the work done
    /// and whether the segment is whole. A large segment's table is built and written across
    /// many calls, each allocating about what it writes.
    pub(crate) fn seal(&mut self, ranges: &Ranges, budget: usize) -> Result<(usize, bool), Error> {
        if self.tail.is_none() {
            self.close_block()?;
            self.flush()?;
            self.tail = Some(Tail {
                stage: Stage::Words(Words::Fold, 0),
                ranges: ranges.clone(),
                lines: self.filter.folded(self.count),
                checksum: Checksum::new(),
                written: 0,
                chunk: Vec::new(),
            });
        }
        let Some(mut tail) = self.tail.take() else {
            return Ok((0, false));
        };
        let done = self.sealed(&mut tail, budget.max(1));
        self.tail = Some(tail);
        done
    }

    fn sealed(&mut self, tail: &mut Tail, budget: usize) -> Result<(usize, bool), Error> {
        let mut spent = 0;
        while spent < budget && tail.stage != Stage::Whole {
            let left = budget - spent;
            spent += match tail.stage {
                Stage::Words(Words::Fold, from) => {
                    let read = self.filter.gather(tail.lines) * filter::LINE;
                    let end = if read > filter::LINE {
                        tail.lines.min(from + left.div_ceil(read))
                    } else {
                        tail.lines
                    };
                    if read > filter::LINE {
                        self.filter.fold(tail.lines, from, end);
                    }
                    tail.stage = if end < tail.lines {
                        Stage::Words(Words::Fold, end)
                    } else {
                        self.filter.truncate(tail.lines);
                        let count = length(self.index.len()).to_le_bytes();
                        tail.chunk.extend_from_slice(&count);
                        Stage::Index(0)
                    };
                    if read > filter::LINE {
                        (end - from) * read
                    } else {
                        1
                    }
                }
                Stage::Words(Words::Write, from) => {
                    let total = self.filter.words();
                    let end = total.min(from + left.div_ceil(8));
                    for at in from..end {
                        self.filter.write_word(at, &mut tail.chunk);
                    }
                    tail.stage = if end < total {
                        Stage::Words(Words::Write, end)
                    } else {
                        Stage::Footer
                    };
                    (end - from) * 8
                }
                Stage::Index(from) => {
                    let start = tail.chunk.len();
                    let mut at = from;
                    while at < self.index.len() && tail.chunk.len() - start < left {
                        self.index.seal(at);
                        let (index, lasts) = (&self.index, &self.lasts);
                        let previous = at
                            .checked_sub(1)
                            .map_or(&[][..], |before| lasts.get(before));
                        varint(&mut tail.chunk, index.size(at) as usize);
                        write_key(&mut tail.chunk, previous, index.first(at));
                        write_key(&mut tail.chunk, index.first(at), lasts.get(at));
                        at += 1;
                    }
                    tail.stage = if at == self.index.len() {
                        Stage::Ranges
                    } else {
                        Stage::Index(at)
                    };
                    (tail.chunk.len() - start).max(1)
                }
                Stage::Ranges => {
                    let start = tail.chunk.len();
                    let chunk = &mut tail.chunk;
                    chunk.extend_from_slice(&length(tail.ranges.iter().count()).to_le_bytes());
                    for (lower, upper) in tail.ranges.iter() {
                        for bound in [lower, upper] {
                            chunk.extend_from_slice(&length(bound.len()).to_le_bytes());
                            chunk.extend_from_slice(bound);
                        }
                    }
                    chunk.extend_from_slice(&length(self.filter.bytes()).to_le_bytes());
                    tail.stage = Stage::Words(Words::Write, 0);
                    chunk.len() - start
                }
                Stage::Footer => {
                    tail.chunk.extend_from_slice(&self.work.to_le_bytes());
                    self.table(tail)?;
                    let chunk = &mut tail.chunk;
                    let table = tail.written + chunk.len() as u64;
                    let size = length(usize::try_from(table).unwrap_or(usize::MAX));
                    let checksum = tail.checksum.finish(chunk);
                    chunk.extend_from_slice(&self.at.to_le_bytes());
                    chunk.extend_from_slice(&size.to_le_bytes());
                    chunk.extend_from_slice(&checksum.to_le_bytes());
                    chunk.extend_from_slice(&MAGIC.to_le_bytes());
                    self.file.write(self.at + tail.written, chunk)?;
                    chunk.clear();
                    self.file.order().map_err(|_| Error::Indeterminate)?;
                    tail.stage = Stage::Whole;
                    FOOTER
                }
                Stage::Whole => 0,
            };
        }
        self.table(tail)?;
        Ok((spent, tail.stage == Stage::Whole))
    }

    /// Writes the whole checksum stripes of the table bytes encoded so far after those already
    /// written, keeping the rest for the next call or the footer.
    fn table(&self, tail: &mut Tail) -> Result<(), Error> {
        let whole = tail.chunk.len() / 32 * 32;
        if whole == 0 {
            return Ok(());
        }
        let stripes = &tail.chunk[..whole];
        self.file.write(self.at + tail.written, stripes)?;
        tail.checksum.update(stripes);
        tail.written += whole as u64;
        let held = tail.chunk.len() - whole;
        tail.chunk.copy_within(whole.., 0);
        tail.chunk.truncate(held);
        Ok(())
    }

    /// The segment a sealed builder wrote.
    pub(crate) fn finish(self, cache: &Arc<Cache>) -> Result<Segment, Error> {
        let tail = self
            .tail
            .filter(|tail| tail.stage == Stage::Whole)
            .ok_or_else(|| Error::corrupt("segment", "finished before it was sealed"))?;
        Ok(Segment {
            id: self.id,
            work: self.work,
            file: self.file,
            table: Table {
                index: self.index,
                ranges: tail.ranges,
                filter: self.filter,
            },
            cache: Arc::clone(cache),
        })
    }
}

/// One block as the segment stores it: its entries and restarts, read in place.
pub(crate) struct Block {
    bytes: Vec<u8>,
    /// Where its entries start in `bytes`, past the header they were read with.
    start: usize,
    /// Where its entries end in `bytes`: its restarts follow.
    end: usize,
    restarts: usize,
}

/// One entry as it lies in a block's entries: the length its key shares with the key before it,
/// the rest of the key, and where its value lies, `None` for a deletion.
struct Entry<'a> {
    shared: usize,
    suffix: &'a [u8],
    value: Option<std::ops::Range<usize>>,
}

fn read_varint(bytes: &[u8], at: &mut usize) -> Option<usize> {
    let mut value = 0usize;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value |= usize::from(byte & 0x7f).checked_shl(shift)?;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// Writes `key` as the length it shares with `base`, then the length and bytes of the rest.
fn write_key(out: &mut Vec<u8>, base: &[u8], key: &[u8]) {
    let shared = base
        .iter()
        .zip(key)
        .take_while(|(held, new)| held == new)
        .count();
    varint(out, shared);
    varint(out, key.len() - shared);
    out.extend_from_slice(&key[shared..]);
}

/// Reads into `key` the key [`write_key`] wrote at `at` against `base`, advancing `at` past it.
fn read_key(bytes: &[u8], at: &mut usize, base: &[u8], key: &mut Vec<u8>) -> Option<()> {
    let shared = read_varint(bytes, at)?;
    let suffix = read_varint(bytes, at)?;
    let tail = bytes.get(*at..at.checked_add(suffix)?)?;
    *at += suffix;
    key.clear();
    key.extend_from_slice(base.get(..shared)?);
    key.extend_from_slice(tail);
    Some(())
}

#[cold]
#[inline(never)]
fn malformed(detail: &str) -> Error {
    Error::corrupt("segment block", detail.to_owned())
}

/// How many leading bytes `a` and `b` share.
fn common(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

impl Block {
    /// The block a segment stores in `bytes`: its header, entries and restarts.
    fn decode(bytes: Vec<u8>) -> Result<Self, Error> {
        let word = |at: usize| -> Result<u32, Error> {
            let field = bytes
                .get(at..at + 4)
                .and_then(|field| field.try_into().ok())
                .ok_or_else(|| malformed("truncated"))?;
            Ok(u32::from_le_bytes(field))
        };
        let size = word(0)? as usize;
        let checksum = word(4)?;
        let end = 8usize.checked_add(size).ok_or_else(|| malformed("size"))?;
        let body = bytes.get(8..end).ok_or_else(|| malformed("truncated"))?;
        if crate::checksum::of(body) != checksum {
            return Err(malformed("checksum"));
        }
        let mut bytes = bytes;
        bytes.truncate(end);
        Self::open(bytes, 8)
    }

    /// The block whose body starts at `start` of `bytes` and runs to their end: its entries,
    /// then its restarts, which must each lie within the entries, in order, the first at their
    /// start.
    fn open(bytes: Vec<u8>, start: usize) -> Result<Self, Error> {
        let body = bytes.get(start..).ok_or_else(|| malformed("truncated"))?;
        let count = body
            .len()
            .checked_sub(4)
            .and_then(|at| body.get(at..))
            .and_then(|field| field.try_into().ok())
            .map(u32::from_le_bytes)
            .ok_or_else(|| malformed("no restart count"))? as usize;
        let end = count
            .checked_mul(4)
            .and_then(|table| body.len().checked_sub(table + 4))
            .ok_or_else(|| malformed("restarts overrun the block"))?;
        let block = Self {
            start,
            end: start + end,
            restarts: count,
            bytes,
        };
        let mut before = None;
        for number in 0..count {
            let at = block.restart(number);
            let ordered = before.map_or(at == 0, |before| at > before);
            if !ordered || at >= end {
                return Err(malformed("restarts out of order"));
            }
            before = Some(at);
        }
        if count == 0 && end > 0 {
            return Err(malformed("entries without a restart"));
        }
        Ok(block)
    }

    /// The entries' bytes.
    fn entries(&self) -> &[u8] {
        &self.bytes[self.start..self.end]
    }

    /// Where restart `number` lies among the entries; `open` checked each.
    fn restart(&self, number: usize) -> usize {
        let at = self.end + number * 4;
        let mut word = [0; 4];
        word.copy_from_slice(&self.bytes[at..at + 4]);
        u32::from_le_bytes(word) as usize
    }

    /// The entry at `at` among the entries, and where the next starts.
    fn entry(&self, at: usize) -> Result<(Entry<'_>, usize), Error> {
        let entries = self.entries();
        let mut at = at;
        let parsed = (|| {
            let shared = read_varint(entries, &mut at)?;
            let suffix = read_varint(entries, &mut at)?;
            let key = entries.get(at..at.checked_add(suffix)?)?;
            at += suffix;
            let value = match read_varint(entries, &mut at)? {
                0 => None,
                present => {
                    let value = at..at.checked_add(present - 1)?;
                    entries.get(value.clone())?;
                    at = value.end;
                    Some(value)
                }
            };
            Some(Entry {
                shared,
                suffix: key,
                value,
            })
        })();
        let entry = parsed.ok_or_else(|| malformed("entry overruns the block"))?;
        Ok((entry, at))
    }

    /// The whole key restart `number` holds.
    fn restart_key(&self, number: usize) -> Result<&[u8], Error> {
        let (entry, _) = self.entry(self.restart(number))?;
        if entry.shared != 0 {
            return Err(malformed("a restart shares a prefix"));
        }
        Ok(entry.suffix)
    }

    /// The bytes it holds, as the cache counts them: what it allocated.
    pub(crate) fn size(&self) -> usize {
        std::mem::size_of::<Self>() + self.bytes.capacity()
    }

    /// Hands what the block holds for `key` to `visit`: its value, or `None` for its deletion;
    /// answers whether it holds the key. A search of the restarts, then a walk of one run that
    /// compares each key as it lies, never rebuilding one.
    fn find(&self, key: &[u8], visit: &mut dyn FnMut(Option<&[u8]>)) -> Result<bool, Error> {
        let (mut low, mut high) = (0, self.restarts);
        while low < high {
            let middle = low + (high - low) / 2;
            if self.restart_key(middle)? <= key {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let Some(run) = low.checked_sub(1) else {
            return Ok(false);
        };
        let mut at = self.restart(run);
        let stop = if low < self.restarts {
            self.restart(low)
        } else {
            self.end - self.start
        };
        // The bytes the key before shares with `key`, and that key's length: a key sharing more
        // with the key before than that key shares with `key` orders as that key did, below.
        let (mut matched, mut previous) = (0, 0);
        while at < stop {
            let (entry, next) = self.entry(at)?;
            if entry.shared > previous {
                return Err(malformed("a prefix longer than the key before it"));
            }
            previous = entry.shared + entry.suffix.len();
            if entry.shared <= matched {
                let rest = key.get(entry.shared..).unwrap_or_default();
                match entry.suffix.cmp(rest) {
                    Ordering::Equal => {
                        visit(entry.value.map(|value| &self.entries()[value]));
                        return Ok(true);
                    }
                    Ordering::Greater => return Ok(false),
                    Ordering::Less => matched = entry.shared + common(entry.suffix, rest),
                }
            }
            at = next;
        }
        Ok(false)
    }
}

/// A block's entries with their keys rebuilt, which a scan hands out by slot. The values stay
/// where they lie in the block.
pub(crate) struct Keyed {
    block: Arc<Block>,
    keys: Vec<u8>,
    slots: Vec<Slot>,
}

struct Slot {
    /// Where the key ends in `keys`: it starts where the slot before's ends.
    key: u32,
    /// The value's place among the block's entries; `None` for a deletion.
    value: Option<(u32, u32)>,
}

impl Keyed {
    fn new(block: Arc<Block>) -> Result<Self, Error> {
        let entries = block.end - block.start;
        let mut keys: Vec<u8> = Vec::with_capacity(entries);
        let mut slots = Vec::with_capacity(block.restarts * RESTART);
        let (mut at, mut before) = (0, 0);
        while at < entries {
            let (entry, next) = block.entry(at)?;
            let start = keys.len();
            if entry.shared > start - before {
                return Err(malformed("a prefix longer than the key before it"));
            }
            keys.extend_from_within(before..before + entry.shared);
            keys.extend_from_slice(entry.suffix);
            before = start;
            let value = entry
                .value
                .map(|value| (length(value.start), length(value.len())));
            slots.push(Slot {
                key: length(keys.len()),
                value,
            });
            at = next;
        }
        Ok(Self { block, keys, slots })
    }

    fn len(&self) -> usize {
        self.slots.len()
    }

    pub(crate) fn key(&self, at: usize) -> &[u8] {
        let start = at
            .checked_sub(1)
            .map_or(0, |before| self.slots[before].key as usize);
        &self.keys[start..self.slots[at].key as usize]
    }

    pub(crate) fn value(&self, at: usize) -> Option<&[u8]> {
        let (start, size) = self.slots[at].value?;
        let start = start as usize;
        Some(&self.block.entries()[start..start + size as usize])
    }

    /// The first slot whose key `before` rejects; `before` holds for a prefix of the slots.
    fn partition(&self, before: &dyn Fn(&[u8]) -> bool) -> usize {
        let (mut low, mut high) = (0, self.slots.len());
        while low < high {
            let middle = low + (high - low) / 2;
            if before(self.key(middle)) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }
}

impl Table {
    fn bound(&self, key: &[u8], inclusive: bool) -> usize {
        self.index.bound(key, inclusive)
    }

    /// The block that would hold `key`: the last whose first key is at most `key`, if any is.
    fn containing(&self, key: &[u8]) -> Option<usize> {
        self.bound(key, true).checked_sub(1)
    }

    /// The blocks that may hold a key within the bounds, `first..=last`, or `None` when none can.
    fn overlapping(&self, lower: Bound<&[u8]>, upper: Bound<&[u8]>) -> Option<(usize, usize)> {
        let first = match lower {
            Bound::Included(key) | Bound::Excluded(key) => self.containing(key).unwrap_or(0),
            Bound::Unbounded => 0,
        };
        let end = match upper {
            Bound::Included(key) => self.bound(key, true),
            Bound::Excluded(key) => self.bound(key, false),
            Bound::Unbounded => self.index.len(),
        };
        (first < end).then(|| (first, end - 1))
    }

    /// The blocks holding keys from `first` to `last`, found by the block index alone.
    fn spanning(&self, first: &[u8], last: &[u8]) -> Option<(usize, usize)> {
        self.overlapping(Bound::Included(first), Bound::Included(last))
    }

    /// Whether block `number`'s range holds `key`.
    fn covers(&self, number: usize, key: &[u8]) -> bool {
        self.index.first(number) <= key
            && (number + 1 == self.index.len() || key < self.index.first(number + 1))
    }
}

/// Consecutive blocks of one segment a batched read decoded together, from block `first`, and
/// the one its keys, which ascend, have reached.
pub(crate) struct Run {
    first: usize,
    blocks: Vec<Arc<Block>>,
    at: usize,
}

impl Run {
    fn new(first: usize, blocks: Vec<Arc<Block>>) -> Self {
        Self {
            first,
            blocks,
            at: 0,
        }
    }

    /// The block of the run whose range holds `key`, moving on past the blocks before it; `None`
    /// when `key` lies before the block reached or past the run.
    fn reach(&mut self, table: &Table, key: &[u8]) -> Option<&Arc<Block>> {
        while self.at < self.blocks.len() {
            let number = self.first + self.at;
            if !table.covers(number, key) {
                if table.index.first(number) > key {
                    return None;
                }
                self.at += 1;
                continue;
            }
            return self.blocks.get(self.at);
        }
        None
    }
}

/// How far a batched read reaches past the key it looks up: its last key, and the keys it has
/// left, this one among them.
#[derive(Clone, Copy)]
pub(crate) struct Reach<'a> {
    pub(crate) last: &'a [u8],
    pub(crate) remaining: usize,
}

impl Segment {
    pub(crate) fn name(base: &str, id: u64) -> String {
        format!("{base}.segment.{id}")
    }

    pub(crate) fn open(
        io: &dyn Io,
        base: &str,
        id: u64,
        cache: &Arc<Cache>,
    ) -> Result<Self, Error> {
        let name = Self::name(base, id);
        if !io.has(&name)? {
            return Err(Error::corrupt("segment", format!("{name} is missing")));
        }
        let file = io.open(&name)?;
        let size = file.size()?;
        let corrupt = |detail: &str| Error::corrupt("segment", format!("{name}: {detail}"));
        if size < FOOTER as u64 {
            return Err(corrupt("shorter than its footer"));
        }
        let mut footer = [0u8; FOOTER];
        file.read(size - FOOTER as u64, &mut footer)?;
        let word =
            |at: usize| u32::from_le_bytes(footer[at..at + 4].try_into().unwrap_or_default());
        if word(16) != MAGIC {
            return Err(corrupt("no footer"));
        }
        let table_at = u64::from_le_bytes(footer[0..8].try_into().unwrap_or_default());
        let mut table = vec![0; usize::try_from(word(8)).map_err(|_| corrupt("index size"))?];
        file.read(table_at, &mut table)?;
        if crate::checksum::of(&table) != word(12) {
            return Err(corrupt("index checksum"));
        }
        let count = u32::from_le_bytes(
            table
                .get(..4)
                .ok_or_else(|| corrupt("index"))?
                .try_into()
                .unwrap_or_default(),
        );
        let mut rest = &table[4..];
        let mut index = Index::default();
        let (mut first, mut last) = (Vec::new(), Vec::new());
        let mut at = 0;
        for _ in 0..count {
            let mut at_key = 0;
            let size = read_varint(rest, &mut at_key)
                .and_then(|size| u32::try_from(size).ok())
                .ok_or_else(|| corrupt("index"))?;
            read_key(rest, &mut at_key, &last, &mut first).ok_or_else(|| corrupt("index"))?;
            read_key(rest, &mut at_key, &first, &mut last).ok_or_else(|| corrupt("index"))?;
            index.push(&first, at, size);
            at += u64::from(size);
            rest = &rest[at_key..];
        }
        for number in 0..index.len() {
            index.seal(number);
        }
        let count = u32::from_le_bytes(
            rest.get(..4)
                .ok_or_else(|| corrupt("range table"))?
                .try_into()
                .unwrap_or_default(),
        );
        rest = &rest[4..];
        let mut ranges = Ranges::default();
        for _ in 0..count {
            let (lower, next) = take(rest)?;
            let (upper, next) = take(next)?;
            ranges.insert(lower.into(), upper.into());
            rest = next;
        }
        let (bits, rest) = take(rest)?;
        let entries = u64::from_le_bytes(
            rest.get(..8)
                .ok_or_else(|| corrupt("work"))?
                .try_into()
                .unwrap_or_default(),
        );
        Ok(Self {
            id,
            work: entries,
            file,
            table: Table {
                index,
                ranges,
                filter: Filter::decode(bits),
            },
            cache: Arc::clone(cache),
        })
    }

    /// Keys deleted in this segment and anything older; its own entries are newer than them.
    /// Whether reads keep hitting a cached block of this segment holding keys from `first` to
    /// `last`. Looks at no more than `HOT` blocks, so a check costs a search of the block index.
    pub(crate) fn hot(&self, first: &[u8], last: &[u8]) -> bool {
        self.table.spanning(first, last).is_some_and(|(low, high)| {
            (low..=high.min(low + HOT)).any(|number| self.cache.hot(self.id, number))
        })
    }

    /// The most keys it holds, as its filter's size bounds them.
    pub(crate) fn keys(&self) -> usize {
        self.table.filter.keys()
    }

    pub(crate) fn ranges(&self) -> &Ranges {
        &self.table.ranges
    }

    /// Hands what the segment holds for `key`, whose filter hash is `hash`, to `visit`, borrowed
    /// from its block: the value, or `None` for its deletion. Answers whether the segment holds
    /// the key.
    pub(crate) fn read(
        &self,
        key: &[u8],
        hash: u64,
        admit: Admit,
        visit: &mut dyn FnMut(Option<&[u8]>),
    ) -> Result<bool, Error> {
        let table = &self.table;
        if !table.filter.may_hold(hash) {
            return Ok(false);
        }
        let Some(block) = table.containing(key) else {
            return Ok(false);
        };
        let block = self.block(table, block, admit)?;
        block.find(key, visit)
    }

    /// [`Self::read`] for one key of an ascending batch: a key within `held`, the blocks the
    /// batch last read here, is found there without the filter, the block index or the cache.
    /// The blocks the batch reads become `held`, and cost one seek.
    pub(crate) fn read_near(
        &self,
        key: &[u8],
        hash: u64,
        held: &mut Option<Run>,
        reach: Reach<'_>,
        seeks: &mut usize,
        visit: &mut dyn FnMut(Option<&[u8]>),
    ) -> Result<bool, Error> {
        let table = &self.table;
        let near = held
            .as_mut()
            .is_some_and(|run| run.reach(table, key).is_some());
        if !near {
            if !table.filter.may_hold(hash) {
                return Ok(false);
            }
            let Some(number) = table.containing(key) else {
                return Ok(false);
            };
            *seeks += 1;
            *held = Some(self.ahead(table, number, reach)?);
        }
        let Some(block) = held.as_mut().and_then(|run| run.reach(table, key)) else {
            return Ok(false);
        };
        block.find(key, visit)
    }

    /// Block `number`, read with the uncached blocks after it that the batch will reach when it
    /// has at least one key left for each: a batch of neighbouring keys reads its blocks in one
    /// file read, and a sparse one reads only the blocks it needs. The batch holds the run, so a
    /// block the cache does not keep is still decoded once.
    fn ahead(&self, table: &Table, number: usize, reach: Reach<'_>) -> Result<Run, Error> {
        if let Some(block) = self.cache.read(self.id, number) {
            return Ok(Run::new(number, vec![block]));
        }
        let end = table.containing(reach.last).unwrap_or(number).max(number);
        let mut last = number;
        let index = &table.index;
        if end - number < reach.remaining {
            let mut bytes = index.size(number) as usize;
            while last < end
                && bytes + index.size(last + 1) as usize <= READAHEAD_MAX
                && self.cache.read(self.id, last + 1).is_none()
            {
                last += 1;
                bytes += index.size(last) as usize;
            }
        }
        if last == number {
            return Ok(Run::new(
                number,
                vec![self.block(table, number, Admit::Cache)?],
            ));
        }
        let start = index.at(number);
        let mut buffer = vec![
            0;
            usize::try_from(index.at(last) + u64::from(index.size(last)) - start)
                .unwrap_or(0)
        ];
        self.file.read(start, &mut buffer)?;
        let mut blocks = Vec::with_capacity(last - number + 1);
        for at in number..=last {
            let from = usize::try_from(index.at(at) - start).unwrap_or(0);
            let bytes = buffer
                .get(from..from + index.size(at) as usize)
                .ok_or_else(|| Error::corrupt("segment", "a block past its read"))?;
            let block = Block::decode(bytes.to_vec()).map(Arc::new)?;
            self.cache.write(self.id, at, &block, false);
            blocks.push(block);
        }
        Ok(Run::new(number, blocks))
    }

    fn block(&self, table: &Table, number: usize, admit: Admit) -> Result<Arc<Block>, Error> {
        if let Some(block) = self.cache.read(self.id, number) {
            return Ok(block);
        }
        let mut bytes = vec![0; table.index.size(number) as usize];
        self.file.read(table.index.at(number), &mut bytes)?;
        let block = Block::decode(bytes).map(Arc::new)?;
        if admit == Admit::Cache {
            self.cache.write(self.id, number, &block, false);
        }
        Ok(block)
    }

    /// The most one of `sources` segments read together reads ahead: their shares of one
    /// readahead, so a scan or merge holds about one however many segments it reads.
    pub(crate) fn readahead(sources: usize) -> usize {
        (READAHEAD_MAX / sources.max(1)).max(READAHEAD)
    }

    /// Entries within the bounds, ascending or descending, tombstones included, reading ahead
    /// at most `readahead` bytes at a time.
    pub(crate) fn range<'a>(
        &'a self,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
        readahead: usize,
        admit: Admit,
    ) -> Source<'a> {
        let table = &self.table;
        let Some((first, last)) = table.overlapping(lower, upper) else {
            return Box::new(std::iter::empty());
        };
        let blocks = Blocks {
            segment: self,
            index: &table.index,
            low: first,
            high: last,
            descending,
            window: READAHEAD,
            most: readahead,
            buffer: Vec::new(),
            buffered: 0..0,
            read: 0,
            admit,
        };
        Box::new(blocks.flat_map(move |block| -> Source<'a> {
            match block.and_then(|block| Keyed::new(block).map(Arc::new)) {
                Err(error) => Box::new(std::iter::once(Err(error))),
                Ok(block) => {
                    let start = match lower {
                        Bound::Included(key) => block.partition(&|held| held < key),
                        Bound::Excluded(key) => block.partition(&|held| held <= key),
                        Bound::Unbounded => 0,
                    };
                    let end = match upper {
                        Bound::Included(key) => block.partition(&|held| held <= key),
                        Bound::Excluded(key) => block.partition(&|held| held < key),
                        Bound::Unbounded => block.len(),
                    };
                    let slots = start..end.max(start);
                    let item = move |at| Ok(Item::Block(Arc::clone(&block), at));
                    if descending {
                        Box::new(slots.rev().map(item))
                    } else {
                        Box::new(slots.map(item))
                    }
                }
            }
        }))
    }
}

/// The blocks a scan reads, in its order. A run of uncached blocks comes in one file read, the run
/// growing from `READAHEAD` to `most` bytes; past its first `CACHED` blocks the scan caches what
/// it reads cold.
struct Blocks<'a> {
    segment: &'a Segment,
    index: &'a Index,
    /// The blocks still to yield, `low..=high`.
    low: usize,
    high: usize,
    descending: bool,
    window: usize,
    most: usize,
    /// Bytes of the blocks `buffered` read ahead.
    buffer: Vec<u8>,
    buffered: std::ops::Range<usize>,
    /// Blocks yielded so far.
    read: usize,
    admit: Admit,
}

impl Blocks<'_> {
    fn fetch(&mut self, number: usize) -> Result<Arc<Block>, Error> {
        let segment = self.segment;
        if let Some(block) = segment.cache.read(segment.id, number) {
            return Ok(block);
        }
        if !self.buffered.contains(&number) {
            let (first, last) = self.run(number);
            let start = self.index.at(first);
            let end = self.index.at(last) + u64::from(self.index.size(last));
            self.buffer
                .resize(usize::try_from(end - start).unwrap_or(0), 0);
            segment.file.read(start, &mut self.buffer)?;
            self.buffered = first..last + 1;
            self.window = (self.window * 2).min(self.most);
        }
        let base = self.index.at(self.buffered.start);
        let from = usize::try_from(self.index.at(number) - base).unwrap_or(0);
        let bytes = self
            .buffer
            .get(from..from + self.index.size(number) as usize)
            .ok_or_else(|| Error::corrupt("segment", "a block past its read"))?;
        let block = Block::decode(bytes.to_vec()).map(Arc::new)?;
        if self.admit == Admit::Cache {
            segment
                .cache
                .write(segment.id, number, &block, self.read >= CACHED);
        }
        Ok(block)
    }

    /// The blocks one read takes to reach `number`, in the scan's direction: consecutive blocks
    /// within the window, `number` among them.
    fn run(&self, number: usize) -> (usize, usize) {
        let index = self.index;
        let mut bytes = index.size(number) as usize;
        let (mut first, mut last) = (number, number);
        if self.descending {
            while first > self.low && bytes + index.size(first - 1) as usize <= self.window {
                first -= 1;
                bytes += index.size(first) as usize;
            }
        } else {
            while last < self.high && bytes + index.size(last + 1) as usize <= self.window {
                last += 1;
                bytes += index.size(last) as usize;
            }
        }
        (first, last)
    }
}

impl Iterator for Blocks<'_> {
    type Item = Result<Arc<Block>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.low > self.high {
            return None;
        }
        let number = if self.descending {
            let number = self.high;
            if number == 0 {
                self.low = 1;
                self.high = 0;
            } else {
                self.high -= 1;
            }
            number
        } else {
            let number = self.low;
            self.low += 1;
            number
        };
        let block = self.fetch(number);
        self.read += 1;
        Some(block)
    }
}
