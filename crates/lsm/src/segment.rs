//! An immutable sorted run. Blocks of entries, each `[length u32][crc32c u32][entries]` with an
//! entry `[key length u32][key][present u8]` and, when present, `[value length u32][value]`; then
//! an index of every block's first key and place, followed by the segment's range deletions
//! `[count u32]` then `[lower length u32][lower][upper length u32][upper]` each, and a Bloom filter
//! over every key it holds `[length u32][bits]`; then a footer
//! `[index offset u64][index length u32][index crc32c u32][magic u32]`.

use std::ops::Bound;
use std::sync::Arc;

use crate::cache::Cache;
use crate::filter::{self, Filter};
use crate::frame::{length, take, Entry, Source};
use crate::range::Ranges;
use crate::{Error, File, Io};

const BLOCK: usize = 4 * 1024;
/// Bytes a scan's first read of uncached blocks takes; each later read doubles it, up to
/// `READAHEAD_MAX`.
const READAHEAD: usize = 64 * 1024;
const READAHEAD_MAX: usize = 512 * 1024;
/// Blocks a scan caches like a point read's before it caches the rest cold: a short scan repeats
/// like a point read, and a long one must not evict the working set.
const CACHED: usize = 2;
const FOOTER: usize = 20;
const MAGIC: u32 = 0x4c53_4d31;

/// A key a segment holds: its value, or its deletion.
pub(crate) enum Hit {
    Value(Vec<u8>),
    Deleted,
}

pub(crate) struct Segment {
    pub(crate) id: u64,
    file: Arc<dyn File>,
    index: Vec<Place>,
    /// Keys deleted in this segment and anything older; its own entries are newer than them.
    pub(crate) ranges: Ranges,
    /// Which keys the segment may hold, so a read of one it cannot skips its blocks.
    filter: Filter,
    cache: Arc<Cache>,
    /// Bytes the file holds.
    pub(crate) size: u64,
}

struct Writer<'a> {
    file: &'a dyn File,
    at: u64,
    out: Vec<u8>,
    index: Vec<Place>,
}

impl Writer<'_> {
    fn seal(&mut self, block: &mut Vec<u8>, first: Option<Vec<u8>>) -> Result<(), Error> {
        let Some(first) = first else {
            return Ok(());
        };
        self.index.push(Place {
            first,
            at: self.at + self.out.len() as u64,
            size: length(block.len() + 8),
        });
        self.out
            .extend_from_slice(&length(block.len()).to_le_bytes());
        self.out
            .extend_from_slice(&crc32c::crc32c(block).to_le_bytes());
        self.out.extend_from_slice(block);
        block.clear();
        if self.out.len() >= BLOCK * 4 {
            self.file.write(self.at, &self.out)?;
            self.at += self.out.len() as u64;
            self.out.clear();
        }
        Ok(())
    }

    fn finish(mut self, ranges: &Ranges, filter: &Filter) -> Result<Vec<Place>, Error> {
        let mut table = Vec::new();
        table.extend_from_slice(&length(self.index.len()).to_le_bytes());
        for place in &self.index {
            table.extend_from_slice(&place.at.to_le_bytes());
            table.extend_from_slice(&place.size.to_le_bytes());
            table.extend_from_slice(&length(place.first.len()).to_le_bytes());
            table.extend_from_slice(&place.first);
        }
        table.extend_from_slice(&length(ranges.iter().count()).to_le_bytes());
        for (lower, upper) in ranges.iter() {
            for bound in [lower, upper] {
                table.extend_from_slice(&length(bound.len()).to_le_bytes());
                table.extend_from_slice(bound);
            }
        }
        table.extend_from_slice(&length(filter.as_bytes().len()).to_le_bytes());
        table.extend_from_slice(filter.as_bytes());
        let table_at = self.at + self.out.len() as u64;
        self.out.extend_from_slice(&table);
        self.out.extend_from_slice(&table_at.to_le_bytes());
        self.out
            .extend_from_slice(&length(table.len()).to_le_bytes());
        self.out
            .extend_from_slice(&crc32c::crc32c(&table).to_le_bytes());
        self.out.extend_from_slice(&MAGIC.to_le_bytes());
        self.file.write(self.at, &self.out)?;
        Ok(self.index)
    }
}

/// One block's bytes and where each entry's key and value sit in them.
pub(crate) struct Block {
    bytes: Vec<u8>,
    slots: Vec<Slot>,
}

struct Slot {
    key: (u32, u32),
    /// `None` for a deletion.
    value: Option<(u32, u32)>,
}

impl Block {
    fn decode(bytes: Vec<u8>) -> Result<Self, Error> {
        let corrupt = |detail: &str| Error::corrupt("segment block", detail.to_owned());
        let word = |at: usize| -> Result<u32, Error> {
            let field = bytes.get(at..at + 4).ok_or_else(|| corrupt("truncated"))?;
            Ok(u32::from_le_bytes(
                field.try_into().map_err(|_| corrupt("truncated"))?,
            ))
        };
        let size = word(0)? as usize;
        let crc = word(4)?;
        let end = 8usize.checked_add(size).ok_or_else(|| corrupt("size"))?;
        if crc32c::crc32c(bytes.get(8..end).ok_or_else(|| corrupt("truncated"))?) != crc {
            return Err(corrupt("checksum"));
        }
        let mut slots = Vec::new();
        let mut at = 8;
        while at < end {
            let key_length = word(at)?;
            let key = (length(at + 4), key_length);
            at += 4 + key_length as usize;
            let present = *bytes.get(at).ok_or_else(|| corrupt("entry"))?;
            at += 1;
            let value = if present == 1 {
                let value_length = word(at)?;
                let value = (length(at + 4), value_length);
                at += 4 + value_length as usize;
                Some(value)
            } else {
                None
            };
            slots.push(Slot { key, value });
        }
        if at != end {
            return Err(corrupt("entry overruns the block"));
        }
        Ok(Self { bytes, slots })
    }

    fn len(&self) -> usize {
        self.slots.len()
    }

    /// The bytes a decoded block holds, as the cache counts them.
    pub(crate) fn size(&self) -> usize {
        self.bytes.len() + self.slots.len() * std::mem::size_of::<Slot>()
    }

    fn key(&self, at: usize) -> &[u8] {
        let (start, size) = self.slots[at].key;
        &self.bytes[start as usize..(start + size) as usize]
    }

    fn value(&self, at: usize) -> Option<&[u8]> {
        let (start, size) = self.slots[at].value?;
        Some(&self.bytes[start as usize..(start + size) as usize])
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

struct Place {
    first: Vec<u8>,
    at: u64,
    size: u32,
}

impl Segment {
    pub(crate) fn name(base: &str, id: u64) -> String {
        format!("{base}.segment.{id}")
    }

    /// Writes `entries`, which are sorted and unique by key, over `ranges`, and syncs the file
    /// before returning.
    pub(crate) fn write(
        io: &dyn Io,
        base: &str,
        id: u64,
        cache: &Arc<Cache>,
        entries: &mut dyn Iterator<Item = Result<Entry, Error>>,
        ranges: Ranges,
    ) -> Result<Self, Error> {
        let file = io.open(&Self::name(base, id))?;
        file.truncate(0)?;
        let mut writer = Writer {
            file: file.as_ref(),
            at: 0,
            out: Vec::with_capacity(BLOCK * 4),
            index: Vec::new(),
        };
        let mut block = Vec::with_capacity(BLOCK + 1024);
        let mut first: Option<Vec<u8>> = None;
        let mut hashes = Vec::new();
        for entry in entries {
            let (key, value) = entry?;
            hashes.push(filter::hash(&key));
            if first.is_none() {
                first = Some(key.clone());
            }
            block.extend_from_slice(&length(key.len()).to_le_bytes());
            block.extend_from_slice(&key);
            match value {
                Some(value) => {
                    block.push(1);
                    block.extend_from_slice(&length(value.len()).to_le_bytes());
                    block.extend_from_slice(&value);
                }
                None => block.push(0),
            }
            if block.len() >= BLOCK {
                writer.seal(&mut block, first.take())?;
            }
        }
        writer.seal(&mut block, first.take())?;
        let filter = Filter::new(&hashes);
        drop(hashes);
        let index = writer.finish(&ranges, &filter)?;
        file.sync().map_err(|_| Error::Indeterminate)?;
        Ok(Self {
            id,
            size: file.size()?,
            file,
            index,
            ranges,
            filter,
            cache: Arc::clone(cache),
        })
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
        if crc32c::crc32c(&table) != word(12) {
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
        let mut index = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let at = u64::from_le_bytes(
                rest.get(..8)
                    .ok_or_else(|| corrupt("index"))?
                    .try_into()
                    .unwrap_or_default(),
            );
            let size = u32::from_le_bytes(
                rest.get(8..12)
                    .ok_or_else(|| corrupt("index"))?
                    .try_into()
                    .unwrap_or_default(),
            );
            let (first, next) = take(&rest[12..])?;
            index.push(Place {
                first: first.to_vec(),
                at,
                size,
            });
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
        let (bits, _) = take(rest)?;
        Ok(Self {
            id,
            size,
            file,
            index,
            ranges,
            filter: Filter::decode(bits),
            cache: Arc::clone(cache),
        })
    }

    /// The bytes the segment's block index and filter hold in memory.
    pub(crate) fn index_bytes(&self) -> usize {
        self.index
            .iter()
            .map(|place| place.first.len() + std::mem::size_of::<Place>())
            .sum::<usize>()
            + self.filter.bytes()
    }

    /// What the segment holds for `key`, if anything.
    pub(crate) fn read(&self, key: &[u8]) -> Result<Option<Hit>, Error> {
        if !self.filter.may_hold(filter::hash(key)) {
            return Ok(None);
        }
        let Some(block) = self.containing(key) else {
            return Ok(None);
        };
        let block = self.block(block)?;
        Ok(block.find(key).map(|at| match block.value(at) {
            Some(value) => Hit::Value(value.to_vec()),
            None => Hit::Deleted,
        }))
    }

    /// The block whose range holds `key`, if any does.
    fn containing(&self, key: &[u8]) -> Option<usize> {
        let after = self
            .index
            .partition_point(|place| place.first.as_slice() <= key);
        after.checked_sub(1)
    }

    fn block(&self, number: usize) -> Result<Arc<Block>, Error> {
        if let Some(block) = self.cache.read(self.id, number) {
            return Ok(block);
        }
        let place = &self.index[number];
        let mut bytes = vec![0; place.size as usize];
        self.file.read(place.at, &mut bytes)?;
        let block = Arc::new(Block::decode(bytes)?);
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
        let inside = move |key: &[u8]| {
            (match lower {
                Bound::Included(bound) => key >= bound,
                Bound::Excluded(bound) => key > bound,
                Bound::Unbounded => true,
            }) && (match upper {
                Bound::Included(bound) => key <= bound,
                Bound::Excluded(bound) => key < bound,
                Bound::Unbounded => true,
            })
        };
        let first = match lower {
            Bound::Included(key) | Bound::Excluded(key) => self.containing(key).unwrap_or(0),
            Bound::Unbounded => 0,
        };
        let last = match upper {
            Bound::Included(key) | Bound::Excluded(key) => self.containing(key),
            Bound::Unbounded => self.index.len().checked_sub(1),
        };
        let Some(last) = last else {
            return Box::new(std::iter::empty());
        };
        if self.index.is_empty() || first > last {
            return Box::new(std::iter::empty());
        }
        let blocks = Blocks {
            segment: self,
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
                    let mut entries: Vec<Entry> = (0..block.len())
                        .filter(|&at| inside(block.key(at)))
                        .map(|at| (block.key(at).to_vec(), block.value(at).map(<[u8]>::to_vec)))
                        .collect();
                    if descending {
                        entries.reverse();
                    }
                    Box::new(entries.into_iter().map(Ok))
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
            let start = segment.index[first].at;
            let end = segment.index[last].at + u64::from(segment.index[last].size);
            self.buffer
                .resize(usize::try_from(end - start).unwrap_or(0), 0);
            segment.file.read(start, &mut self.buffer)?;
            self.buffered = first..last + 1;
            self.window = (self.window * 2).min(READAHEAD_MAX);
        }
        let base = segment.index[self.buffered.start].at;
        let place = &segment.index[number];
        let from = usize::try_from(place.at - base).unwrap_or(0);
        let bytes = self
            .buffer
            .get(from..from + place.size as usize)
            .ok_or_else(|| Error::corrupt("segment", "a block past its read"))?
            .to_vec();
        let block = Arc::new(Block::decode(bytes)?);
        segment
            .cache
            .write(segment.id, number, &block, self.read >= CACHED);
        Ok(block)
    }

    /// The blocks one read takes to reach `number`, in the scan's direction: consecutive blocks
    /// within the window, `number` among them.
    fn run(&self, number: usize) -> (usize, usize) {
        let index = &self.segment.index;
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
