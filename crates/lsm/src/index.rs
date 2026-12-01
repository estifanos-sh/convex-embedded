//! A segment's block index: where each block lies in its file, and its first key.
//!
//! While a segment is built, [`Closed`] keeps them: the keys end to end in shared pages rather
//! than in an allocation a block, and the places in fixed-size pages, so it holds its key bytes
//! and 36 bytes a block, and grows by at most a page in any one step, however large the segment.
//!
//! A sealed segment's table holds the index as a read uses it, so an open reads it and checks its
//! offsets, never decoding a key ([`Index`]):
//!
//! `[count u32][prefix length u32][prefix][last length u32][last]` (the segment's largest key)
//! `[word u64]` a block, `[end u64]` a block (where it
//! ends in the file: blocks lie end to end from its start), `[work u64]` a block (the work the
//! entries of it and the blocks before it stand for), `[key end u32]` a block (where its
//! first key's bytes past the prefix end in the heap), the heap, then the segment's range
//! deletions `[count u32]` and `[lower length u32][lower][upper length u32][upper]` each, its
//! Bloom filter `[length u32][bits]`, the work its entries stand for `[work u64]`, the entries it
//! holds that are values `[values u64]`, the bytes its deletions hide in older segments `[hidden u64]`, and the
//! segment's own id `[id u64]`.
//!
//! The prefix is the one every first key shares, and a block's word the eight bytes of its first
//! key past it, big-endian and zero-padded. Words order as their keys do wherever they differ, so
//! a search compares words, branch-free, and compares whole keys only among the blocks whose
//! words tie with the key's (Graefe's "poor man's normalized keys"). A key past a block's last
//! reads that block and finds nothing there, which its filter makes rare.

use std::cmp::Ordering;
use std::ops::Bound;
use std::range::Range;

use crate::Error;
use crate::filter::{self, Filter};
use crate::frame::length;
use crate::pages::Pages;
use crate::range::Ranges;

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
}

/// The blocks a builder has closed: where each lies and its first key.
#[derive(Default)]
pub(crate) struct Closed {
    places: Pages<Place>,
    firsts: Keys,
    /// The first keys' bytes.
    bytes: usize,
}

struct Place {
    at: u64,
    size: u32,
    work: u64,
}

impl Closed {
    /// Adds the block at `at` of `size` bytes, whose first key is `first`, once the entries
    /// through its last stand for `work`.
    pub(crate) fn push(&mut self, first: &[u8], at: u64, size: u32, work: u64) {
        self.firsts.push(first);
        self.bytes += first.len();
        self.places.push(Place { at, size, work });
    }

    /// The work the entries of block `number` and those before it stand for.
    pub(crate) fn work(&self, number: usize) -> u64 {
        self.places[number].work
    }

    pub(crate) fn len(&self) -> usize {
        self.places.len()
    }

    /// Where block `number` ends in the file.
    pub(crate) fn end(&self, number: usize) -> u64 {
        let place = &self.places[number];
        place.at + u64::from(place.size)
    }

    pub(crate) fn first(&self, number: usize) -> &[u8] {
        self.firsts.get(number)
    }

    /// The prefix every first key shares: the first's and the last's.
    pub(crate) fn prefix(&self) -> &[u8] {
        let Some(last) = self.len().checked_sub(1) else {
            return &[];
        };
        let (first, last) = (self.first(0), self.first(last));
        &first[..common(first, last)]
    }

    /// The bytes the index's part of a table takes, through its heap, beside its last key.
    pub(crate) fn encoded(&self) -> usize {
        let (count, prefix) = (self.len(), self.prefix().len());
        12 + prefix + count * 28 + self.bytes - count * prefix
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

/// A sealed segment's table, read in place: its block index, range deletions, filter, work, the
/// bytes its deletions hide and the id of the segment that wrote it.
pub(crate) struct Index {
    bytes: Box<[u8]>,
    count: usize,
    prefix: Range<usize>,
    last: Range<usize>,
    words: usize,
    ends: usize,
    works: usize,
    keys: usize,
    heap: usize,
    filter: Range<usize>,
    pub(crate) ranges: Ranges,
    pub(crate) work: u64,
    pub(crate) values: u64,
    pub(crate) hidden: u64,
    pub(crate) id: u64,
}

/// A little-endian word of `bytes` at `at`, which [`Index::decode`] checked lies within them.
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

/// Reads a table's fields in order, each checked to lie within it.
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
}

impl Index {
    /// The bytes it holds.
    #[cfg(feature = "counters")]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes.len()
    }

    /// The table in `bytes`, its offsets checked so every read of it stays within it.
    pub(crate) fn decode(bytes: Vec<u8>) -> Result<Self, Error> {
        let mut cursor = Cursor {
            bytes: &bytes,
            at: 0,
        };
        let count = cursor.u32()?;
        let size = cursor.u32()?;
        let (prefix, _) = cursor.take(size)?;
        let size = cursor.u32()?;
        let (last, _) = cursor.take(size)?;
        let (words, _) = cursor.take(count.saturating_mul(8))?;
        let (ends, end_words) = cursor.take(count.saturating_mul(8))?;
        let (totals, total_words) = cursor.take(count.saturating_mul(8))?;
        let (keys, key_words) = cursor.take(count.saturating_mul(4))?;
        let mut before = 0;
        for word in key_words.as_chunks::<4>().0 {
            let end = u32::from_le_bytes(*word) as usize;
            if end < before {
                return Err(malformed("first keys out of order"));
            }
            before = end;
        }
        let (heap, _) = cursor.take(before)?;
        let mut at = 0;
        for word in end_words.as_chunks::<8>().0 {
            let end = u64::from_le_bytes(*word);
            if end <= at {
                return Err(malformed("blocks out of order"));
            }
            at = end;
        }
        let mut ahead = 0;
        for word in total_words.as_chunks::<8>().0 {
            let work = u64::from_le_bytes(*word);
            if work < ahead {
                return Err(malformed("block work out of order"));
            }
            ahead = work;
        }
        let mut ranges = Ranges::default();
        for _ in 0..cursor.u32()? {
            let lower = cursor.field()?.into();
            let upper = cursor.field()?.into();
            ranges.insert(lower, upper);
        }
        let size = cursor.u32()?;
        let (filter, _) = cursor.take(size / filter::LINE * filter::LINE)?;
        cursor.take(size % filter::LINE)?;
        let work = cursor.u64()?;
        let values = cursor.u64()?;
        let hidden = cursor.u64()?;
        let id = cursor.u64()?;
        if cursor.at != bytes.len() {
            return Err(malformed("bytes past its id"));
        }
        Ok(Self {
            bytes: bytes.into_boxed_slice(),
            count,
            prefix,
            last,
            words: words.start,
            ends: ends.start,
            works: totals.start,
            keys: keys.start,
            heap: heap.start,
            filter,
            ranges,
            work,
            values,
            hidden,
            id,
        })
    }

    /// Where block `number` ends in the file.
    fn end(&self, number: usize) -> u64 {
        u64_at(&self.bytes, self.ends + number * 8)
    }

    /// Where block `number` starts in the file.
    pub(crate) fn at(&self, number: usize) -> u64 {
        number
            .checked_sub(1)
            .map_or_default(|before| self.end(before))
    }

    /// The work the entries of the blocks before block `number` stand for.
    pub(crate) fn before(&self, number: usize) -> u64 {
        number
            .checked_sub(1)
            .map_or_default(|last| u64_at(&self.bytes, self.works + last * 8))
    }

    /// The bytes block `number` takes in the file.
    pub(crate) fn size(&self, number: usize) -> u32 {
        u32::try_from(self.end(number) - self.at(number)).unwrap_or(u32::MAX)
    }

    fn prefix(&self) -> &[u8] {
        &self.bytes[self.prefix]
    }

    /// Block `number`'s first key past the prefix.
    fn suffix(&self, number: usize) -> &[u8] {
        let end = |number: usize| u32_at(&self.bytes, self.keys + number * 4) as usize;
        let start = number.checked_sub(1).map_or_default(end);
        &self.bytes[self.heap + start..self.heap + end(number)]
    }

    /// How block `number`'s first key orders against `key`.
    pub(crate) fn order(&self, number: usize, key: &[u8]) -> Ordering {
        let prefix = self.prefix();
        let lead = key.get(..prefix.len()).unwrap_or(key);
        match prefix[..lead.len()].cmp(lead) {
            Ordering::Equal if lead.len() < prefix.len() => Ordering::Greater,
            Ordering::Equal => self.suffix(number).cmp(&key[prefix.len()..]),
            other => other,
        }
    }

    /// The first block whose first key is past `key`, or is `key` itself unless `inclusive`:
    /// the end of the blocks before it.
    pub(crate) fn bound(&self, key: &[u8], inclusive: bool) -> usize {
        let prefix = self.prefix();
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
            .map_or(self.count, |past| self.rank(past));
        let mut low = self.rank(word);
        while low < high {
            let middle = low + (high - low) / 2;
            let held = self.suffix(middle);
            if held < rest || (inclusive && held == rest) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// How many words lie below `word`, found without a branch on the words.
    fn rank(&self, word: u64) -> usize {
        let words = self.bytes[self.words..self.words + self.count * 8]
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

    /// Whether the segment may hold `key`, whose filter hash is `hash` (`None` for a key the
    /// filter leaves out): a key outside its range is ruled out by two comparisons, before the
    /// filter's probes.
    pub(crate) fn may_hold(&self, key: &[u8], hash: Option<u64>) -> bool {
        self.count > 0
            && self.order(0, key) != Ordering::Greater
            && key <= &self.bytes[self.last]
            && hash.is_none_or(|hash| Filter::holds(&self.bytes[self.filter], hash))
    }

    /// The most keys its filter holds, as its size bounds them.
    pub(crate) fn keys(&self) -> usize {
        Filter::bounds(self.filter.end - self.filter.start)
    }

    /// The block that would hold `key`: the last whose first key is at most `key`, if any is.
    pub(crate) fn containing(&self, key: &[u8]) -> Option<usize> {
        self.bound(key, true).checked_sub(1)
    }

    /// The blocks that may hold a key within the bounds, `first..=last`, or `None` when none can.
    pub(crate) fn overlapping(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
    ) -> Option<(usize, usize)> {
        let first = match lower {
            Bound::Included(key) | Bound::Excluded(key) => self.containing(key).unwrap_or(0),
            Bound::Unbounded => 0,
        };
        let end = match upper {
            Bound::Included(key) => self.bound(key, true),
            Bound::Excluded(key) => self.bound(key, false),
            Bound::Unbounded => self.count,
        };
        (first < end).then(|| (first, end - 1))
    }

    /// The blocks holding keys from `first` to `last`, found by the block index alone.
    pub(crate) fn spanning(&self, first: &[u8], last: &[u8]) -> Option<(usize, usize)> {
        self.overlapping(Bound::Included(first), Bound::Included(last))
    }

    /// Whether block `number`'s range holds `key`.
    pub(crate) fn covers(&self, number: usize, key: &[u8]) -> bool {
        self.order(number, key) != Ordering::Greater
            && (number + 1 == self.count || self.order(number + 1, key) == Ordering::Greater)
    }
}
