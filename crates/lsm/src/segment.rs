//! An immutable sorted run. Blocks of entries, each `[length u32][checksum u32][size varint]` then
//! the entries compressed by [`Codec`] into `size` bytes, or `size` 0 and the entries as they are
//! when compression would not pay; the checksum covers what follows it. An entry is
//! `[shared varint][suffix length varint][suffix][value varint]` and, when present, the
//! value: the key is the first `shared` bytes of the key before it in the block then the suffix,
//! so keys that share a table, partition and index prefix store it once per block; the value
//! varint is 0 for a deletion and the value's length plus one otherwise. Then
//! an index of every block's size (as a varint: blocks lie end to end from the file's start),
//! first key and last key, so a scan decodes only blocks holding
//! a key in its range, each key as the length it shares with the key before it (the block before's
//! last, or its own first) and the length of the rest as varints, then the rest; followed by the segment's range deletions
//! `[count u32]` then `[lower length u32][lower][upper length u32][upper]` each, and a Bloom filter
//! over every key it holds `[length u32][bits]`, and the work its entries stand for `[work u64]`
//! ([`Segment::work`]); then a footer
//! `[index offset u64][index length u32][index checksum u32][magic u32]`.

use std::ops::Bound;
use std::sync::Arc;

use crate::cache::Cache;
use crate::checksum::Checksum;
use crate::codec::Codec;
use crate::filter::{self, Filter};
use crate::frame::{length, take, varint, Entry, Item, Source};
use crate::pages::Pages;
use crate::range::Ranges;
use crate::{Error, File, Io};

const BLOCK: usize = 4 * 1024;
/// Bytes a scan's first read of uncached blocks takes: one block, so a short scan reads about
/// what it returns. Each later read of the same scan doubles it, up to `READAHEAD_MAX`.
const READAHEAD: usize = BLOCK;
const READAHEAD_MAX: usize = 512 * 1024;
/// Blocks a scan caches like a point read's before it caches the rest cold: a short scan repeats
/// like a point read, and a long one must not evict the working set.
const CACHED: usize = 2;
const FOOTER: usize = 20;
/// Blocks of one input a merge's hot check looks at for one block it writes: an output block
/// holds about one input block's entries, and a few more cover the edges of its range.
const HOT: usize = 8;
const MAGIC: u32 = 0x4c53_4d34;

pub(crate) struct Segment {
    pub(crate) id: u64,
    file: Arc<dyn File>,
    table: Table,
    cache: Arc<Cache>,
    /// The work its entries stand for: each key, value and nine bytes, as folds and merges count
    /// it, whatever its blocks compress to, so which runs merge is a function of the entries.
    pub(crate) work: u64,
}

/// A segment's table: its block index, range deletions and filter.
struct Table {
    index: Pages<Place>,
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
    index: Pages<Place>,
    block: Vec<u8>,
    first: Option<Vec<u8>>,
    /// The key pushed last into the open block, which the next one shares its prefix with.
    last: Vec<u8>,
    hashes: Pages<u64>,
    work: u64,
    codec: Codec,
    /// The open block as it is written: compressed, or whole when compression would not pay.
    packed: Vec<u8>,
    /// Entry bytes the blocks in `out` hold, and those written since the file last synced:
    /// writes and syncs are paced by the entries, so a builder makes the same IO calls whatever
    /// its blocks compress to.
    buffered: usize,
    unsynced: u64,
    /// The index table and footer once every entry is in, and how much of it is written.
    tail: Option<Tail>,
    /// The block closed last, as stored, and whether `closed` has answered it yet: a merge
    /// caches it when the blocks it replaces were hot.
    stored: Vec<u8>,
    fresh: bool,
}

struct Tail {
    stage: Stage,
    ranges: Ranges,
    filter: Filter,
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
    /// A word-at-a-time pass over the filter, from this word or key on.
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
    /// Growing the filter to its size.
    Grow,
    /// Setting the bits of each key.
    Hash,
    /// Writing the filter.
    Write,
}

/// Entry bytes a builder writes between syncs, so the sync that finishes a large segment covers
/// only its tail.
const SYNC_EVERY: u64 = 8 * 1024 * 1024;

impl Builder {
    pub(crate) fn open(io: &dyn Io, base: &str, id: u64) -> Result<Self, Error> {
        let file = io.open(&Segment::name(base, id))?;
        file.truncate(0)?;
        Ok(Self {
            id,
            file,
            at: 0,
            out: Vec::with_capacity(BLOCK * 4),
            index: Pages::default(),
            block: Vec::with_capacity(BLOCK + 1024),
            first: None,
            last: Vec::new(),
            hashes: Pages::default(),
            work: 0,
            codec: Codec::default(),
            packed: Vec::new(),
            buffered: 0,
            unsynced: 0,
            tail: None,
            stored: Vec::new(),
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
        let place = &self.index[number];
        Some((number, &place.first, &place.last))
    }

    /// Caches the block closed last under this segment, as a block reads keep hitting, so the
    /// segment serves them once it is published. Costs the decode of one block.
    pub(crate) fn carry(&self, cache: &Cache) -> Result<(), Error> {
        let Some(number) = self.index.len().checked_sub(1) else {
            return Ok(());
        };
        #[cfg(feature = "testkit")]
        cache.decoded();
        let block = Arc::new(Block::decode(&self.stored)?);
        cache.warm(self.id, number, &block);
        Ok(())
    }

    /// Appends an entry; entries come sorted and unique by key. Answers the bytes it adds.
    pub(crate) fn push(&mut self, key: &[u8], value: Option<&[u8]>) -> Result<usize, Error> {
        self.hashes.push(filter::hash(key));
        self.work += (key.len() + value.map_or(0, <[u8]>::len) + 9) as u64;
        if self.first.is_none() {
            self.first = Some(key.to_vec());
        }
        let before = self.block.len();
        let shared = if before == 0 {
            0
        } else {
            self.last
                .iter()
                .zip(key)
                .take_while(|(held, new)| held == new)
                .count()
        };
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
        let added = self.block.len() - before;
        if self.block.len() >= BLOCK {
            self.close_block()?;
        }
        Ok(added)
    }

    fn close_block(&mut self) -> Result<(), Error> {
        let Some(first) = self.first.take() else {
            return Ok(());
        };
        let packed = &mut self.packed;
        packed.clear();
        varint(packed, self.block.len());
        self.codec.compress(&self.block, packed);
        if packed.len() > self.block.len() {
            packed.clear();
            packed.push(0);
            packed.extend_from_slice(&self.block);
        }
        self.index.push(Place {
            first,
            last: self.last.clone(),
            at: self.at + self.out.len() as u64,
            size: length(packed.len() + 8),
        });
        let start = self.out.len();
        self.out
            .extend_from_slice(&length(packed.len()).to_le_bytes());
        self.out
            .extend_from_slice(&crate::checksum::of(packed).to_le_bytes());
        self.out.extend_from_slice(packed);
        self.stored.clear();
        self.stored.extend_from_slice(&self.out[start..]);
        self.fresh = true;
        self.buffered += self.block.len();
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
            self.file.sync()?;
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
                stage: Stage::Words(Words::Grow, 0),
                ranges: ranges.clone(),
                filter: Filter::default(),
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
                Stage::Words(pass, from) => {
                    let total = match pass {
                        Words::Grow => Filter::lines(self.hashes.len()) * filter::WORDS,
                        Words::Hash => self.hashes.len(),
                        Words::Write => tail.filter.words(),
                    };
                    let end = total.min(from + left.div_ceil(8));
                    for at in from..end {
                        match pass {
                            Words::Grow => tail.filter.grow(),
                            Words::Hash => tail.filter.insert(self.hashes[at]),
                            Words::Write => tail.filter.write_word(at, &mut tail.chunk),
                        }
                    }
                    tail.stage = match pass {
                        _ if end < total => Stage::Words(pass, end),
                        Words::Grow => Stage::Words(Words::Hash, 0),
                        Words::Hash => {
                            self.hashes = Pages::default();
                            let count = length(self.index.len()).to_le_bytes();
                            tail.chunk.extend_from_slice(&count);
                            Stage::Index(0)
                        }
                        Words::Write => Stage::Footer,
                    };
                    (end - from) * 8
                }
                Stage::Index(from) => {
                    let start = tail.chunk.len();
                    let mut at = from;
                    while at < self.index.len() && tail.chunk.len() - start < left {
                        let place = &self.index[at];
                        let previous = at
                            .checked_sub(1)
                            .map_or(&[][..], |before| self.index[before].last.as_slice());
                        varint(&mut tail.chunk, place.size as usize);
                        write_key(&mut tail.chunk, previous, &place.first);
                        write_key(&mut tail.chunk, &place.first, &place.last);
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
                    chunk.extend_from_slice(&length(tail.filter.bytes()).to_le_bytes());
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
                    self.file.sync().map_err(|_| Error::Indeterminate)?;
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
                filter: tail.filter,
            },
            cache: Arc::clone(cache),
        })
    }
}

/// One block's bytes, its keys rebuilt from their shared prefixes, and where each entry's key
/// and value sit.
pub(crate) struct Block {
    bytes: Vec<u8>,
    keys: Vec<u8>,
    slots: Vec<Slot>,
}

struct Slot {
    /// The key's place in `keys`.
    key: (u32, u32),
    /// The value's place in `bytes`; `None` for a deletion.
    value: Option<(u32, u32)>,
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

/// The key [`write_key`] wrote at `at` against `base`, advancing `at` past it.
fn read_key(bytes: &[u8], at: &mut usize, base: &[u8]) -> Option<Vec<u8>> {
    let shared = read_varint(bytes, at)?;
    let suffix = read_varint(bytes, at)?;
    let tail = bytes.get(*at..at.checked_add(suffix)?)?;
    *at += suffix;
    let mut key = base.get(..shared)?.to_vec();
    key.extend_from_slice(tail);
    Some(key)
}

impl Block {
    fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let corrupt = |detail: &str| Error::corrupt("segment block", detail.to_owned());
        let word = |at: usize| -> Result<u32, Error> {
            let field = bytes.get(at..at + 4).ok_or_else(|| corrupt("truncated"))?;
            Ok(u32::from_le_bytes(
                field.try_into().map_err(|_| corrupt("truncated"))?,
            ))
        };
        let size = word(0)? as usize;
        let checksum = word(4)?;
        let end = 8usize.checked_add(size).ok_or_else(|| corrupt("size"))?;
        let body = bytes.get(8..end).ok_or_else(|| corrupt("truncated"))?;
        if crate::checksum::of(body) != checksum {
            return Err(corrupt("checksum"));
        }
        let mut at = 8;
        let raw = read_varint(bytes, &mut at).ok_or_else(|| corrupt("size"))?;
        let bytes = if raw == 0 {
            bytes[..end].to_vec()
        } else {
            let packed = &bytes[at..end];
            at = 0;
            Codec::decompress(packed, raw).ok_or_else(|| corrupt("compressed entries"))?
        };
        let end = bytes.len();
        let body = bytes.as_slice();
        // A row's entry takes hundreds of bytes and an index entry tens: sized for the rows, the
        // slots grow a few times fewer than from empty, and a cached row block wastes little.
        let mut slots = Vec::with_capacity((end - at) / 256 + 1);
        let mut keys = Vec::with_capacity(end - at);
        let mut previous = (0usize, 0usize);
        while at < end {
            let shared = read_varint(body, &mut at).ok_or_else(|| corrupt("entry"))?;
            let suffix = read_varint(body, &mut at).ok_or_else(|| corrupt("entry"))?;
            if shared > previous.1 {
                return Err(corrupt("a prefix longer than the key before it"));
            }
            let start = keys.len();
            keys.extend_from_within(previous.0..previous.0 + shared);
            let tail = body
                .get(at..at.checked_add(suffix).ok_or_else(|| corrupt("entry"))?)
                .ok_or_else(|| corrupt("entry"))?;
            keys.extend_from_slice(tail);
            at += suffix;
            previous = (start, shared + suffix);
            let value = match read_varint(body, &mut at).ok_or_else(|| corrupt("entry"))? {
                0 => None,
                present => {
                    let value = (length(at), length(present - 1));
                    at = at
                        .checked_add(present - 1)
                        .ok_or_else(|| corrupt("entry"))?;
                    Some(value)
                }
            };
            slots.push(Slot {
                key: (length(start), length(shared + suffix)),
                value,
            });
        }
        if at != end {
            return Err(corrupt("entry overruns the block"));
        }
        Ok(Self { bytes, keys, slots })
    }

    fn len(&self) -> usize {
        self.slots.len()
    }

    /// The bytes a decoded block holds, as the cache counts them.
    pub(crate) fn size(&self) -> usize {
        self.bytes.len() + self.keys.len() + self.slots.len() * std::mem::size_of::<Slot>()
    }

    pub(crate) fn key(&self, at: usize) -> &[u8] {
        let (start, size) = self.slots[at].key;
        &self.keys[start as usize..(start + size) as usize]
    }

    pub(crate) fn value(&self, at: usize) -> Option<&[u8]> {
        let (start, size) = self.slots[at].value?;
        Some(&self.bytes[start as usize..(start + size) as usize])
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

    fn find(&self, key: &[u8]) -> Option<usize> {
        let mut low = 0;
        let mut high = self.slots.len();
        while low < high {
            let middle = low + (high - low) / 2;
            match self.key(middle).cmp(key) {
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
                std::cmp::Ordering::Equal => return Some(middle),
            }
        }
        None
    }
}

impl Table {
    /// The first block whose first key, or with `last` its last key, is past `key`, or is `key`
    /// itself unless `inclusive`: the end of the blocks before it.
    fn bound(&self, key: &[u8], last: bool, inclusive: bool) -> usize {
        let (mut low, mut high) = (0, self.index.len());
        while low < high {
            let middle = low + (high - low) / 2;
            let place = &self.index[middle];
            let held = if last { &place.last } else { &place.first };
            if held.as_slice() < key || (inclusive && held.as_slice() == key) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// The last block whose first key is at most `key`, if any is.
    fn preceding(&self, key: &[u8]) -> Option<usize> {
        self.bound(key, false, true).checked_sub(1)
    }

    /// The block whose first and last keys enclose `key`, if any does.
    fn containing(&self, key: &[u8]) -> Option<usize> {
        self.preceding(key)
            .filter(|&number| key <= self.index[number].last.as_slice())
    }

    /// The blocks holding a key within the bounds, `first..=last`, or `None` when none can.
    fn overlapping(&self, lower: Bound<&[u8]>, upper: Bound<&[u8]>) -> Option<(usize, usize)> {
        let first = match lower {
            Bound::Included(key) => self.bound(key, true, false),
            Bound::Excluded(key) => self.bound(key, true, true),
            Bound::Unbounded => 0,
        };
        let end = match upper {
            Bound::Included(key) => self.bound(key, false, true),
            Bound::Excluded(key) => self.bound(key, false, false),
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
        self.index[number].first.as_slice() <= key
            && self
                .index
                .get(number + 1)
                .is_none_or(|next| key < next.first.as_slice())
    }
}

/// How far a batched read reaches past the key it looks up: its last key, and the keys it has
/// left, this one among them.
#[derive(Clone, Copy)]
pub(crate) struct Reach<'a> {
    pub(crate) last: &'a [u8],
    pub(crate) remaining: usize,
}

struct Place {
    first: Vec<u8>,
    last: Vec<u8>,
    at: u64,
    size: u32,
}

impl Segment {
    pub(crate) fn name(base: &str, id: u64) -> String {
        format!("{base}.segment.{id}")
    }

    /// Writes `entries`, which are sorted and unique by key, over `ranges`, and syncs the file
    /// before returning. A write that fails deletes what it wrote, so it holds no pool slot.
    pub(crate) fn write(
        io: &dyn Io,
        base: &str,
        id: u64,
        cache: &Arc<Cache>,
        entries: &mut dyn Iterator<Item = Result<Entry, Error>>,
        ranges: &Ranges,
    ) -> Result<Self, Error> {
        let written = Self::build(io, base, id, cache, entries, ranges);
        if written.is_err() {
            io.delete(&Self::name(base, id)).ok();
        }
        written
    }

    fn build(
        io: &dyn Io,
        base: &str,
        id: u64,
        cache: &Arc<Cache>,
        entries: &mut dyn Iterator<Item = Result<Entry, Error>>,
        ranges: &Ranges,
    ) -> Result<Self, Error> {
        let mut builder = Builder::open(io, base, id)?;
        for entry in entries {
            let (key, value) = entry?;
            builder.push(&key, value.as_deref())?;
        }
        builder.seal(ranges, usize::MAX)?;
        builder.finish(cache)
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
        let mut index: Pages<Place> = Pages::default();
        let mut previous: &[u8] = &[];
        let mut at = 0;
        for _ in 0..count {
            let mut at_key = 0;
            let size = read_varint(rest, &mut at_key)
                .and_then(|size| u32::try_from(size).ok())
                .ok_or_else(|| corrupt("index"))?;
            let first = read_key(rest, &mut at_key, previous).ok_or_else(|| corrupt("index"))?;
            let last = read_key(rest, &mut at_key, &first).ok_or_else(|| corrupt("index"))?;
            let next = &rest[at_key..];
            index.push(Place {
                first,
                last,
                at,
                size,
            });
            at += u64::from(size);
            previous = &index[index.len() - 1].last;
            rest = next;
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
            ranges.insert(lower.to_vec(), upper.to_vec());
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

    /// Adds where this segment's bytes go to `into`, reading every block.
    #[cfg(feature = "testkit")]
    pub(crate) fn stored(&self, into: &mut crate::engine::Stored) -> Result<(), Error> {
        let table = &self.table;
        let size = self.file.size()?;
        into.count += 1;
        into.segments += size;
        into.filter += table.filter.bytes() as u64;
        into.footer += FOOTER as u64;
        let mut blocks = 0u64;
        for place in table.index.iter() {
            let mut bytes = vec![0; place.size as usize];
            self.file.read(place.at, &mut bytes)?;
            blocks += u64::from(place.size);
            into.blocks += 1;
            let block = Block::decode(&bytes)?;
            for at in 0..block.len() {
                into.entries += 1;
                into.keys += block.key(at).len() as u64;
                into.values += block.value(at).map_or(0, |value| value.len() as u64);
            }
            // A block stored whole keeps its header before its entries.
            let whole = block.bytes.len() == place.size as usize;
            into.decoded += (block.bytes.len() - if whole { 9 } else { 0 }) as u64;
        }
        into.block_bytes += blocks;
        into.table += size - blocks - FOOTER as u64;
        Ok(())
    }

    /// Keys deleted in this segment and anything older; its own entries are newer than them.
    /// Whether reads keep hitting a cached block of this segment holding keys from `first` to
    /// `last`. Looks at no more than `HOT` blocks, so a check costs a search of the block index.
    pub(crate) fn hot(&self, first: &[u8], last: &[u8]) -> bool {
        self.table.spanning(first, last).is_some_and(|(low, high)| {
            (low..=high.min(low + HOT)).any(|number| self.cache.hot(self.id, number))
        })
    }

    pub(crate) fn ranges(&self) -> &Ranges {
        &self.table.ranges
    }

    /// The bytes the segment's block index and filter hold in memory.
    pub(crate) fn index_bytes(&self) -> usize {
        let table = &self.table;
        table
            .index
            .iter()
            .map(|place| place.first.len() + place.last.len() + std::mem::size_of::<Place>())
            .sum::<usize>()
            + table.filter.bytes()
    }

    /// Hands what the segment holds for `key` to `visit`, borrowed from its block: the value,
    /// or `None` for its deletion. Answers whether the segment holds the key.
    pub(crate) fn read(
        &self,
        key: &[u8],
        visit: &mut dyn FnMut(Option<&[u8]>),
    ) -> Result<bool, Error> {
        let table = &self.table;
        if !table.filter.may_hold(filter::hash(key)) {
            return Ok(false);
        }
        let Some(block) = table.containing(key) else {
            return Ok(false);
        };
        let block = self.block(table, block)?;
        Ok(block.find(key).is_some_and(|at| {
            visit(block.value(at));
            true
        }))
    }

    /// [`Self::read`] for one key of an ascending batch: a key within `held`, the block the
    /// batch last decoded here, is found there without the filter, the block index or the cache.
    /// A block the batch decodes becomes `held`, and costs one seek.
    pub(crate) fn read_near(
        &self,
        key: &[u8],
        held: &mut Option<(usize, Arc<Block>)>,
        reach: Reach<'_>,
        seeks: &mut usize,
        visit: &mut dyn FnMut(Option<&[u8]>),
    ) -> Result<bool, Error> {
        let table = &self.table;
        let near = held
            .as_ref()
            .is_some_and(|(number, _)| table.covers(*number, key));
        if !near {
            if !table.filter.may_hold(filter::hash(key)) {
                return Ok(false);
            }
            let Some(number) = table.containing(key) else {
                return Ok(false);
            };
            *seeks += 1;
            *held = Some((number, self.ahead(table, number, reach)?));
        }
        let Some((_, block)) = held.as_ref() else {
            return Ok(false);
        };
        Ok(block.find(key).is_some_and(|at| {
            visit(block.value(at));
            true
        }))
    }

    /// Block `number`, read with the uncached blocks after it that the batch will reach when it
    /// has at least one key left for each: a batch of neighbouring keys reads its blocks in one
    /// file read, and a sparse one reads only the blocks it needs.
    fn ahead(&self, table: &Table, number: usize, reach: Reach<'_>) -> Result<Arc<Block>, Error> {
        if let Some(block) = self.cache.read(self.id, number) {
            return Ok(block);
        }
        let end = table.preceding(reach.last).unwrap_or(number).max(number);
        let mut last = number;
        if end - number < reach.remaining {
            let mut bytes = table.index[number].size as usize;
            while last < end
                && bytes + table.index[last + 1].size as usize <= READAHEAD_MAX
                && self.cache.read(self.id, last + 1).is_none()
            {
                last += 1;
                bytes += table.index[last].size as usize;
            }
        }
        if last == number {
            return self.block(table, number);
        }
        let start = table.index[number].at;
        let mut buffer =
            vec![
                0;
                usize::try_from(table.index[last].at + u64::from(table.index[last].size) - start)
                    .unwrap_or(0)
            ];
        self.file.read(start, &mut buffer)?;
        let mut first = None;
        for at in number..=last {
            let place = &table.index[at];
            let from = usize::try_from(place.at - start).unwrap_or(0);
            let bytes = buffer
                .get(from..from + place.size as usize)
                .ok_or_else(|| Error::corrupt("segment", "a block past its read"))?;
            let block = self.decode(bytes)?;
            self.cache.write(self.id, at, &block, false);
            first.get_or_insert(block);
        }
        first.ok_or_else(|| Error::corrupt("segment", "an empty read"))
    }

    fn decode(&self, bytes: &[u8]) -> Result<Arc<Block>, Error> {
        #[cfg(feature = "testkit")]
        self.cache.decoded();
        Block::decode(bytes).map(Arc::new)
    }

    fn block(&self, table: &Table, number: usize) -> Result<Arc<Block>, Error> {
        if let Some(block) = self.cache.read(self.id, number) {
            return Ok(block);
        }
        let place = &table.index[number];
        let mut bytes = vec![0; place.size as usize];
        self.file.read(place.at, &mut bytes)?;
        let block = self.decode(&bytes)?;
        self.cache.write(self.id, number, &block, false);
        Ok(block)
    }

    /// Entries within the bounds, ascending or descending, tombstones included.
    pub(crate) fn range<'a>(
        &'a self,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
    ) -> Source<'a> {
        let table = &self.table;
        self.cache.seeked();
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
            buffer: Vec::new(),
            buffered: 0..0,
            read: 0,
        };
        Box::new(blocks.flat_map(move |block| -> Source<'a> {
            match block {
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
/// growing from `READAHEAD` to `READAHEAD_MAX` bytes; past its first `CACHED` blocks the scan
/// caches what it reads cold.
struct Blocks<'a> {
    segment: &'a Segment,
    index: &'a Pages<Place>,
    /// The blocks still to yield, `low..=high`.
    low: usize,
    high: usize,
    descending: bool,
    window: usize,
    /// Bytes of the blocks `buffered` read ahead.
    buffer: Vec<u8>,
    buffered: std::ops::Range<usize>,
    /// Blocks yielded so far.
    read: usize,
}

impl Blocks<'_> {
    fn fetch(&mut self, number: usize) -> Result<Arc<Block>, Error> {
        let segment = self.segment;
        if let Some(block) = segment.cache.read(segment.id, number) {
            return Ok(block);
        }
        if !self.buffered.contains(&number) {
            let (first, last) = self.run(number);
            let start = self.index[first].at;
            let end = self.index[last].at + u64::from(self.index[last].size);
            self.buffer
                .resize(usize::try_from(end - start).unwrap_or(0), 0);
            segment.file.read(start, &mut self.buffer)?;
            self.buffered = first..last + 1;
            self.window = (self.window * 2).min(READAHEAD_MAX);
        }
        let base = self.index[self.buffered.start].at;
        let place = &self.index[number];
        let from = usize::try_from(place.at - base).unwrap_or(0);
        let bytes = self
            .buffer
            .get(from..from + place.size as usize)
            .ok_or_else(|| Error::corrupt("segment", "a block past its read"))?;
        let block = segment.decode(bytes)?;
        segment
            .cache
            .write(segment.id, number, &block, self.read >= CACHED);
        Ok(block)
    }

    /// The blocks one read takes to reach `number`, in the scan's direction: consecutive blocks
    /// within the window, `number` among them.
    fn run(&self, number: usize) -> (usize, usize) {
        let index = self.index;
        let mut bytes = index[number].size as usize;
        let (mut first, mut last) = (number, number);
        if self.descending {
            while first > self.low && bytes + index[first - 1].size as usize <= self.window {
                first -= 1;
                bytes += index[first].size as usize;
            }
        } else {
            while last < self.high && bytes + index[last + 1].size as usize <= self.window {
                last += 1;
                bytes += index[last].size as usize;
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
