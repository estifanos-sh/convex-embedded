//! A segment's block index and Bloom filter, partitioned (`RocksDB`'s partitioned index and
//! filters, wiki "Partitioned Index/Filters"): the blocks are cut into runs, each run's index one
//! partition and its filter ([`crate::filter::Filter`]) another unit, both right after the run's
//! blocks, which reads go through the block cache for: a point read probes the filter, then the
//! partition, and a scan reads the partition alone. A segment keeps resident only its table
//! ([`Table`]): the first key and places of each partition, its range deletions and its counts,
//! some 24 bytes and a key a partition. A builder writes each partition and filter as they fill
//! ([`PART`]), so it holds one partition's index and key hashes, never a whole segment's.
//!
//! Both levels search first keys alike ([`Firsts`]): `[count u32][prefix length u32][prefix]`, a
//! `[word u64]` each, a `[key end u32]` each (where its first key's bytes past the prefix end in
//! the heap), then the heap. The prefix is the one every first key shares, and a word the eight
//! bytes of a first key past it, big-endian and zero-padded. Words order as their keys do
//! wherever they differ, so a search compares words, branch-free, and compares whole keys only
//! among those whose words tie with the key's (Graefe's "poor man's normalized keys").
//!
//! A partition ([`Part`]): `[number u64]` (its first block's number in the segment), `[start
//! u64]` (where that block starts in the file), `[before u64]` (the work of the entries before
//! it), its blocks' [`Firsts`], `[end u64]` a block (where it ends in the file), then `[work u64]`
//! a block (the work of its entries and those before it). Its filter, right after it, holds the
//! keys of its blocks that `Options::filtered` admits. A key past a block's last reads that block
//! and finds nothing there, which its filter makes rare.
//!
//! The table: its partitions' [`Firsts`], `[at u64]`, `[size u32]`, `[filter u32]` (its filter's
//! size, right after it) and `[number u32]` a partition, the segment's block count `[u32]`, its
//! largest key `[length u32][last]`, its range deletions `[count u32]` and `[lower length
//! u32][lower][upper length u32][upper]` each, the work its entries stand for `[work u64]`, the
//! entries it holds that are values `[values u64]`, the bytes its deletions hide in older segments
//! `[hidden u64]`, and the segment's own id `[id u64]`.

use std::cmp::Ordering;
use std::ops::Bound;
use std::range::Range;

use crate::Error;
use crate::frame::length;
use crate::pages::Pages;
use crate::range::Ranges;

/// Bytes of index and filter a partition closes at, once a block closes past them: `RocksDB`'s
/// `metadata_block_size`, so a point read's partition and filter cost about a block's.
pub(crate) const PART: usize = 4 * 1024;

/// Bytes a page of keys holds; a key longer gets a page of its own.
const KEY_PAGE: usize = 16_384;

/// Keys end to end in pages that never grow past what they were made with, so the keys already
/// held never move.
#[derive(Default)]
pub(crate) struct Keys {
    places: Pages<Key>,
    pages: Vec<Vec<u8>>,
}

struct Key {
    page: u32,
    start: u32,
    len: u32,
}

impl Keys {
    pub(crate) fn push(&mut self, key: &[u8]) {
        let fits = self
            .pages
            .last()
            .is_some_and(|page| page.capacity() - page.len() >= key.len());
        if !fits {
            self.pages.push(Vec::with_capacity(key.len().max(KEY_PAGE)));
        }
        let page = self.pages.len() - 1;
        let keys = &mut self.pages[page];
        let start = keys.len();
        keys.extend_from_slice(key);
        self.places.push(Key {
            page: length(page),
            start: length(start),
            len: length(key.len()),
        });
    }

    pub(crate) fn get(&self, number: usize) -> &[u8] {
        let place = &self.places[number];
        let start = place.start as usize;
        &self.pages[place.page as usize][start..start + place.len as usize]
    }

    /// Empties it, keeping its first page.
    fn clear(&mut self) {
        self.places.clear();
        self.pages.truncate(1);
        if let Some(page) = self.pages.first_mut() {
            page.clear();
        }
    }
}

/// Units a builder has closed, in order: each one's first key and place.
pub(crate) struct Closed<P> {
    places: Pages<P>,
    firsts: Keys,
    /// The first keys' bytes.
    bytes: usize,
}

impl<P> Default for Closed<P> {
    fn default() -> Self {
        Self {
            places: Pages::default(),
            firsts: Keys::default(),
            bytes: 0,
        }
    }
}

impl<P> Closed<P> {
    pub(crate) fn push(&mut self, first: &[u8], place: P) {
        self.firsts.push(first);
        self.bytes += first.len();
        self.places.push(place);
    }

    pub(crate) fn len(&self) -> usize {
        self.places.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.places.len() == 0
    }

    pub(crate) fn place(&self, number: usize) -> &P {
        &self.places[number]
    }

    pub(crate) fn first(&self, number: usize) -> &[u8] {
        self.firsts.get(number)
    }

    /// Empties it, keeping what it allocated.
    pub(crate) fn clear(&mut self) {
        self.places.clear();
        self.firsts.clear();
        self.bytes = 0;
    }

    /// The prefix every first key shares: the first's and the last's.
    fn prefix(&self) -> &[u8] {
        let Some(last) = self.len().checked_sub(1) else {
            return &[];
        };
        let (first, last) = (self.first(0), self.first(last));
        &first[..common(first, last)]
    }

    /// The bytes its [`Firsts`] take, encoded.
    pub(crate) fn encoded(&self) -> usize {
        let (count, prefix) = (self.len(), self.prefix().len());
        8 + prefix + count * 12 + self.bytes - count * prefix
    }

    /// Appends its [`Firsts`] to `out`.
    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        let prefix = self.prefix();
        let count = self.len();
        out.extend_from_slice(&length(count).to_le_bytes());
        out.extend_from_slice(&length(prefix.len()).to_le_bytes());
        out.extend_from_slice(prefix);
        let suffixes = (0..count).map(|number| &self.first(number)[prefix.len()..]);
        for suffix in suffixes.clone() {
            out.extend_from_slice(&word(suffix).to_le_bytes());
        }
        let mut heap = 0;
        for suffix in suffixes.clone() {
            heap += suffix.len();
            out.extend_from_slice(&length(heap).to_le_bytes());
        }
        for suffix in suffixes {
            out.extend_from_slice(suffix);
        }
    }
}

/// How many leading bytes `a` and `b` share.
pub(crate) fn common(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

/// The first eight bytes of `key`, big-endian and zero-padded: a key orders below another
/// whenever its word does.
pub(crate) fn word(key: &[u8]) -> u64 {
    let mut bytes = [0; 8];
    let take = key.len().min(8);
    bytes[..take].copy_from_slice(&key[..take]);
    u64::from_be_bytes(bytes)
}

/// A little-endian word of `bytes` at `at`, which a decode checked lies within them.
fn u64_at(bytes: &[u8], at: usize) -> u64 {
    bytes
        .get(at..)
        .and_then(<[u8]>::first_chunk)
        .map_or_default(|word| u64::from_le_bytes(*word))
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    bytes
        .get(at..)
        .and_then(<[u8]>::first_chunk)
        .map_or_default(|word| u32::from_le_bytes(*word))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn malformed(detail: &str) -> Error {
    Error::corrupt("segment table", detail.to_owned())
}

/// Reads a unit's fields in order, each checked to lie within it.
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    /// The next `size` bytes and their place, past which it moves.
    fn take(&mut self, size: usize) -> Result<(Range<usize>, &'a [u8]), Error> {
        let taken = self
            .bytes
            .get(self.at..)
            .and_then(|rest| rest.get(..size))
            .ok_or_else(|| malformed("truncated"))?;
        let place = Range {
            start: self.at,
            end: self.at + size,
        };
        self.at = place.end;
        Ok((place, taken))
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let word = *self
            .bytes
            .get(self.at..)
            .and_then(<[u8]>::first_chunk)
            .ok_or_else(|| malformed("truncated"))?;
        self.at += N;
        Ok(word)
    }

    fn u32(&mut self) -> Result<usize, Error> {
        Ok(u32::from_le_bytes(self.array()?) as usize)
    }

    fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// A `[length u32][bytes]` field.
    fn field(&mut self) -> Result<&'a [u8], Error> {
        let size = self.u32()?;
        Ok(self.take(size)?.1)
    }

    /// Where `count` little-endian words of `N` bytes start, each at least `floor` and the one
    /// before, and past them with `strict`.
    fn ascending<const N: usize>(
        &mut self,
        count: usize,
        floor: u64,
        strict: bool,
    ) -> Result<usize, Error> {
        let (place, words) = self.take(count.saturating_mul(N))?;
        let mut before = None;
        for word in words.as_chunks::<N>().0 {
            let mut wide = [0; 8];
            wide[..N].copy_from_slice(word);
            let value = u64::from_le_bytes(wide);
            let ordered = match before {
                Some(before) if strict => value > before,
                Some(before) => value >= before,
                None => value >= floor,
            };
            if !ordered {
                return Err(malformed("out of order"));
            }
            before = Some(value);
        }
        Ok(place.start)
    }
}

/// The first keys of a level's units, laid out in its owner's bytes as a search reads them.
#[derive(Clone, Copy)]
struct Firsts {
    count: usize,
    prefix: Range<usize>,
    words: usize,
    keys: usize,
    heap: usize,
}

impl Firsts {
    fn decode(cursor: &mut Cursor<'_>) -> Result<Self, Error> {
        let count = cursor.u32()?;
        let size = cursor.u32()?;
        let (prefix, _) = cursor.take(size)?;
        let (words, _) = cursor.take(count.saturating_mul(8))?;
        let keys = cursor.ascending::<4>(count, 0, false)?;
        let heap = count
            .checked_sub(1)
            .map_or_default(|last| u32_at(cursor.bytes, keys + last * 4) as usize);
        let (heap, _) = cursor.take(heap)?;
        Ok(Self {
            count,
            prefix,
            words: words.start,
            keys,
            heap: heap.start,
        })
    }

    fn prefix<'b>(&self, bytes: &'b [u8]) -> &'b [u8] {
        &bytes[self.prefix]
    }

    /// Unit `number`'s first key past the prefix.
    fn suffix<'b>(&self, bytes: &'b [u8], number: usize) -> &'b [u8] {
        let end = |number: usize| u32_at(bytes, self.keys + number * 4) as usize;
        let start = number.checked_sub(1).map_or_default(end);
        &bytes[self.heap + start..self.heap + end(number)]
    }

    /// How unit `number`'s first key orders against `key`.
    fn order(&self, bytes: &[u8], number: usize, key: &[u8]) -> Ordering {
        let prefix = self.prefix(bytes);
        let lead = key.get(..prefix.len()).unwrap_or(key);
        match prefix[..lead.len()].cmp(lead) {
            Ordering::Equal if lead.len() < prefix.len() => Ordering::Greater,
            Ordering::Equal => self.suffix(bytes, number).cmp(&key[prefix.len()..]),
            other => other,
        }
    }

    /// The first unit whose first key is past `key`, or is `key` itself unless `inclusive`.
    fn bound(&self, bytes: &[u8], key: &[u8], inclusive: bool) -> usize {
        let prefix = self.prefix(bytes);
        let lead = key.get(..prefix.len()).unwrap_or(key);
        match lead.cmp(&prefix[..lead.len()]) {
            Ordering::Less => return 0,
            Ordering::Greater => return self.count,
            Ordering::Equal if lead.len() < prefix.len() => return 0,
            Ordering::Equal => {}
        }
        let rest = &key[prefix.len()..];
        let word = word(rest);
        let mut high = word
            .checked_add(1)
            .map_or(self.count, |past| self.rank(bytes, past));
        let mut low = self.rank(bytes, word);
        while low < high {
            let middle = low + (high - low) / 2;
            let held = self.suffix(bytes, middle);
            if held < rest || (inclusive && held == rest) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// How many words lie below `word`, found without a branch on the words.
    fn rank(&self, bytes: &[u8], word: u64) -> usize {
        let words = bytes[self.words..self.words + self.count * 8]
            .as_chunks::<8>()
            .0;
        let mut size = words.len();
        if size == 0 {
            return 0;
        }
        let mut base = 0;
        while size > 1 {
            let half = size / 2;
            let middle = base + half;
            base = if u64::from_le_bytes(words[middle]) < word {
                middle
            } else {
                base
            };
            size -= half;
        }
        base + usize::from(u64::from_le_bytes(words[base]) < word)
    }
}

/// Where a partition lies, as a builder records it: its place in the file, its filter's size
/// right after it, and its first block.
pub(crate) struct Placed {
    pub(crate) at: u64,
    pub(crate) size: u32,
    pub(crate) filter: u32,
    pub(crate) number: u32,
}

/// Where a block ends, as a builder records it, and the work through its entries.
pub(crate) struct Ended {
    pub(crate) end: u64,
    pub(crate) work: u64,
}

/// One partition of a segment's block index, read in place: in the buffer its file was
/// read into, its tag past its end, since a shrink to its length would copy it whole.
pub(crate) struct Part {
    bytes: Vec<u8>,
    /// The segment it belongs to.
    pub(crate) segment: u64,
    /// The segment's number of its first block.
    pub(crate) number: usize,
    start: u64,
    before: u64,
    firsts: Firsts,
    ends: usize,
    works: usize,
}

impl Part {
    /// Appends the partition of `blocks`, the first numbered `number` in the segment and
    /// starting at `start` after entries of `before` work.
    pub(crate) fn encode(
        (number, start, before): (usize, u64, u64),
        blocks: &Closed<Ended>,
        out: &mut Vec<u8>,
    ) {
        out.extend_from_slice(&(number as u64).to_le_bytes());
        out.extend_from_slice(&start.to_le_bytes());
        out.extend_from_slice(&before.to_le_bytes());
        blocks.encode(out);
        for at in 0..blocks.len() {
            out.extend_from_slice(&blocks.place(at).end.to_le_bytes());
        }
        for at in 0..blocks.len() {
            out.extend_from_slice(&blocks.place(at).work.to_le_bytes());
        }
    }

    /// The bytes the partition of `blocks` takes.
    pub(crate) fn encoded(blocks: &Closed<Ended>) -> usize {
        24 + blocks.encoded() + blocks.len() * 16
    }

    /// The partition in `bytes`, of segment `segment`, its offsets checked so every read of it
    /// stays within it.
    pub(crate) fn decode(bytes: Vec<u8>, segment: u64) -> Result<Self, Error> {
        let mut cursor = Cursor {
            bytes: &bytes,
            at: 0,
        };
        let number = usize::try_from(cursor.u64()?).map_err(|_| malformed("block number"))?;
        let start = cursor.u64()?;
        let before = cursor.u64()?;
        let firsts = Firsts::decode(&mut cursor)?;
        if firsts.count == 0 {
            return Err(malformed("a partition of no blocks"));
        }
        let ends = cursor.ascending::<8>(firsts.count, start.saturating_add(1), true)?;
        let works = cursor.ascending::<8>(firsts.count, before, false)?;
        if cursor.at != bytes.len() {
            return Err(malformed("bytes past its works"));
        }
        Ok(Self {
            bytes,
            segment,
            number,
            start,
            before,
            firsts,
            ends,
            works,
        })
    }

    /// The bytes it holds, as the cache counts them: what it allocated.
    pub(crate) fn held(&self) -> usize {
        std::mem::size_of::<Self>() + self.bytes.capacity()
    }

    /// Whether it indexes the segment's block `number`.
    pub(crate) fn has(&self, number: usize) -> bool {
        number >= self.number && number - self.number < self.firsts.count
    }

    /// The segment's number of its last block.
    pub(crate) fn last(&self) -> usize {
        self.number + self.firsts.count - 1
    }

    fn end(&self, local: usize) -> u64 {
        u64_at(&self.bytes, self.ends + local * 8)
    }

    /// Where the segment's block `number`, which it indexes, starts in the file.
    pub(crate) fn at(&self, number: usize) -> u64 {
        (number - self.number)
            .checked_sub(1)
            .map_or(self.start, |before| self.end(before))
    }

    /// The bytes block `number` takes in the file.
    pub(crate) fn size(&self, number: usize) -> u32 {
        let local = number - self.number;
        u32::try_from(self.end(local) - self.at(number)).unwrap_or(u32::MAX)
    }

    /// The work of the entries before block `number`.
    pub(crate) fn before(&self, number: usize) -> u64 {
        (number - self.number)
            .checked_sub(1)
            .map_or(self.before, |last| {
                u64_at(&self.bytes, self.works + last * 8)
            })
    }

    /// How block `number`'s first key orders against `key`.
    pub(crate) fn order(&self, number: usize, key: &[u8]) -> Ordering {
        self.firsts.order(&self.bytes, number - self.number, key)
    }

    /// The segment's number of its first block whose first key is past `key` (or is `key` unless
    /// `inclusive`), its blocks' end when none is: for a key its range holds, the end of the
    /// blocks before it.
    pub(crate) fn bound(&self, key: &[u8], inclusive: bool) -> usize {
        self.number + self.firsts.bound(&self.bytes, key, inclusive)
    }
}

/// A sealed segment's table, read in place and resident: its partitions, last key, range
/// deletions, work, the bytes its deletions hide and the id of the segment that wrote it.
pub(crate) struct Table {
    bytes: Box<[u8]>,
    firsts: Firsts,
    ats: usize,
    sizes: usize,
    filters: usize,
    numbers: usize,
    /// Its blocks.
    pub(crate) blocks: usize,
    /// docs/spec/storage/segments.md, Partitions
    first: Box<[u8]>,
    last: Range<usize>,
    pub(crate) ranges: Ranges,
    pub(crate) work: u64,
    pub(crate) values: u64,
    pub(crate) hidden: u64,
    pub(crate) id: u64,
}

impl Table {
    /// Appends the table of partitions `parts` over `blocks` blocks, `last` the largest key, then
    /// `ranges` and the segment's work, values, hidden bytes and id.
    pub(crate) fn encode(
        parts: &Closed<Placed>,
        (blocks, last): (usize, &[u8]),
        ranges: &Ranges,
        counts: [u64; 4],
        out: &mut Vec<u8>,
    ) {
        parts.encode(out);
        for at in 0..parts.len() {
            out.extend_from_slice(&parts.place(at).at.to_le_bytes());
        }
        for at in 0..parts.len() {
            out.extend_from_slice(&parts.place(at).size.to_le_bytes());
        }
        for at in 0..parts.len() {
            out.extend_from_slice(&parts.place(at).filter.to_le_bytes());
        }
        for at in 0..parts.len() {
            out.extend_from_slice(&parts.place(at).number.to_le_bytes());
        }
        out.extend_from_slice(&length(blocks).to_le_bytes());
        out.extend_from_slice(&length(last.len()).to_le_bytes());
        out.extend_from_slice(last);
        out.extend_from_slice(&length(ranges.iter().count()).to_le_bytes());
        for (lower, upper) in ranges.iter() {
            for bound in [lower, upper] {
                out.extend_from_slice(&length(bound.len()).to_le_bytes());
                out.extend_from_slice(bound);
            }
        }
        for count in counts {
            out.extend_from_slice(&count.to_le_bytes());
        }
    }

    /// The bytes the table of `parts` takes, with `ranges` bytes of range deletions and a last
    /// key of `last` bytes.
    pub(crate) fn encoded(parts: &Closed<Placed>, ranges: usize, last: usize) -> usize {
        parts.encoded() + parts.len() * 20 + 8 + last + 4 + ranges + 32
    }

    /// The table in `bytes`, its offsets checked so every read of it stays within it.
    pub(crate) fn decode(bytes: Vec<u8>) -> Result<Self, Error> {
        let mut cursor = Cursor {
            bytes: &bytes,
            at: 0,
        };
        let firsts = Firsts::decode(&mut cursor)?;
        let count = firsts.count;
        let (ats, _) = cursor.take(count.saturating_mul(8))?;
        let (sizes, _) = cursor.take(count.saturating_mul(4))?;
        let (filters, _) = cursor.take(count.saturating_mul(4))?;
        let numbers = cursor.ascending::<4>(count, 0, true)?;
        let blocks = cursor.u32()?;
        let numbered = match count.checked_sub(1) {
            None => blocks == 0,
            Some(last) => {
                u32_at(&bytes, numbers) == 0
                    && (u32_at(&bytes, numbers + last * 4) as usize) < blocks
            }
        };
        if !numbered {
            return Err(malformed("partitions that do not number its blocks"));
        }
        let size = cursor.u32()?;
        let (last, _) = cursor.take(size)?;
        let mut ranges = Ranges::default();
        for _ in 0..cursor.u32()? {
            let lower = cursor.field()?.into();
            let upper = cursor.field()?.into();
            ranges.insert(lower, upper);
        }
        let work = cursor.u64()?;
        let values = cursor.u64()?;
        let hidden = cursor.u64()?;
        let id = cursor.u64()?;
        if cursor.at != bytes.len() {
            return Err(malformed("bytes past its id"));
        }
        let first = if count == 0 {
            Box::default()
        } else {
            [firsts.prefix(&bytes), firsts.suffix(&bytes, 0)]
                .concat()
                .into()
        };
        Ok(Self {
            bytes: bytes.into_boxed_slice(),
            firsts,
            ats: ats.start,
            sizes: sizes.start,
            filters: filters.start,
            numbers,
            blocks,
            first,
            last,
            ranges,
            work,
            values,
            hidden,
            id,
        })
    }

    /// The bytes it holds.
    #[cfg(feature = "counters")]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes.len()
    }

    /// Where partition `part` lies in the file, and its bytes.
    pub(crate) fn place(&self, part: usize) -> (u64, u32) {
        (
            u64_at(&self.bytes, self.ats + part * 8),
            u32_at(&self.bytes, self.sizes + part * 4),
        )
    }

    /// Where partition `part`'s filter lies in the file, and its bytes.
    pub(crate) fn filter(&self, part: usize) -> (u64, u32) {
        let (at, size) = self.place(part);
        (
            at.saturating_add(u64::from(size)),
            u32_at(&self.bytes, self.filters + part * 4),
        )
    }

    /// The segment's number of partition `part`'s first block; its block count past the last.
    pub(crate) fn number(&self, part: usize) -> usize {
        if part >= self.firsts.count {
            return self.blocks;
        }
        u32_at(&self.bytes, self.numbers + part * 4) as usize
    }

    /// The partition indexing block `number`.
    pub(crate) fn holding(&self, number: usize) -> usize {
        let (mut low, mut high) = (0, self.firsts.count);
        while low + 1 < high {
            let middle = low + (high - low) / 2;
            if self.number(middle) <= number {
                low = middle;
            } else {
                high = middle;
            }
        }
        low
    }

    /// How block `number`'s first key orders against `key`, when it is the first of its
    /// partition: answered from the table alone.
    pub(crate) fn order(&self, number: usize, key: &[u8]) -> Option<Ordering> {
        let part = self.holding(number);
        (self.number(part) == number).then(|| self.firsts.order(&self.bytes, part, key))
    }

    /// The partition whose blocks' range holds `key`: the last whose first key is at most `key`.
    pub(crate) fn containing(&self, key: &[u8]) -> Option<usize> {
        self.firsts.bound(&self.bytes, key, true).checked_sub(1)
    }

    /// The first partition whose first key is past `key`, or is `key` unless `inclusive`.
    pub(crate) fn bound(&self, key: &[u8], inclusive: bool) -> usize {
        self.firsts.bound(&self.bytes, key, inclusive)
    }

    /// Whether `key` lies within the segment's keys, by two comparisons.
    pub(crate) fn within(&self, key: &[u8]) -> bool {
        self.firsts.count > 0
            && self.firsts.order(&self.bytes, 0, key) != Ordering::Greater
            && key <= &self.bytes[self.last]
    }

    pub(crate) fn first(&self) -> &[u8] {
        &self.first
    }

    pub(crate) fn last(&self) -> &[u8] {
        &self.bytes[self.last]
    }

    /// The partitions that may hold a key within the bounds, `first..=last`, or `None` when none
    /// can.
    pub(crate) fn overlapping(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
    ) -> Option<(usize, usize)> {
        let first = match lower {
            Bound::Included(key) if key > self.last() => return None,
            Bound::Excluded(key) if key >= self.last() => return None,
            Bound::Included(key) | Bound::Excluded(key) => self.containing(key).unwrap_or(0),
            Bound::Unbounded => 0,
        };
        let end = match upper {
            Bound::Included(key) => self.bound(key, true),
            Bound::Excluded(key) => self.bound(key, false),
            Bound::Unbounded => self.firsts.count,
        };
        (first < end).then(|| (first, end - 1))
    }
}
