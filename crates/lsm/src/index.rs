//! docs/spec/storage/lsm.yaml, Format, Firsts; docs/spec/storage/segments.md, Partitions

use std::cmp::Ordering;
use std::ops::Bound;
use std::range::Range;

use crate::Error;
use crate::frame::length;
use crate::pages::Pages;
use crate::range::Ranges;

/// docs/spec/storage/lsm.yaml, Firsts
pub(crate) const PART: usize = 4 * 1024;

/// docs/spec/storage/lsm.yaml, Built
const KEY_PAGE: usize = 16_384;

/// docs/spec/storage/lsm.yaml, Built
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

    /// docs/spec/storage/lsm.yaml, Built
    fn hold(&mut self, bytes: usize) {
        self.places.hold(bytes);
        Pages::first(&mut self.pages, bytes.min(KEY_PAGE));
    }

    pub(crate) fn get(&self, number: usize) -> &[u8] {
        let place = &self.places[number];
        let start = place.start as usize;
        &self.pages[place.page as usize][start..start + place.len as usize]
    }

    /// docs/spec/storage/lsm.yaml, Built
    #[cfg(feature = "counters")]
    fn held(&self) -> usize {
        self.places.held() + self.pages.len()
    }

    /// docs/spec/storage/lsm.yaml, Built
    fn clear(&mut self) {
        self.places.clear();
        self.pages.truncate(1);
        if let Some(page) = self.pages.first_mut() {
            page.clear();
        }
    }
}

/// docs/spec/storage/lsm.yaml, Built
pub(crate) struct Closed<P> {
    places: Pages<P>,
    firsts: Keys,
    /// docs/spec/storage/lsm.yaml, Built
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
    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) fn hold(&mut self, bytes: usize) {
        self.places.hold(bytes);
        self.firsts.hold(bytes);
    }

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

    /// docs/spec/storage/lsm.yaml, Built
    #[cfg(feature = "counters")]
    pub(crate) fn held(&self) -> usize {
        self.places.held() + self.firsts.held()
    }

    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) fn clear(&mut self) {
        self.places.clear();
        self.firsts.clear();
        self.bytes = 0;
    }

    /// docs/spec/storage/lsm.yaml, Built
    fn prefix(&self) -> &[u8] {
        let Some(last) = self.len().checked_sub(1) else {
            return &[];
        };
        let (first, last) = (self.first(0), self.first(last));
        &first[..common(first, last)]
    }

    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) fn encoded(&self) -> usize {
        let (count, prefix) = (self.len(), self.prefix().len());
        8 + prefix + count * 12 + self.bytes - count * prefix
    }

    /// docs/spec/storage/lsm.yaml, Built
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

/// docs/spec/storage/lsm.yaml, Firsts
pub(crate) fn common(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

/// docs/spec/storage/lsm.yaml, Firsts
pub(crate) fn word(key: &[u8]) -> u64 {
    let mut bytes = [0; 8];
    let take = key.len().min(8);
    bytes[..take].copy_from_slice(&key[..take]);
    u64::from_be_bytes(bytes)
}

/// docs/spec/storage/lsm.yaml, Firsts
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

/// docs/spec/storage/lsm.yaml, Format
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    /// docs/spec/storage/lsm.yaml, Format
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

    /// docs/spec/storage/lsm.yaml, Format
    fn field(&mut self) -> Result<&'a [u8], Error> {
        let size = self.u32()?;
        Ok(self.take(size)?.1)
    }

    /// docs/spec/storage/lsm.yaml, Format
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

/// docs/spec/storage/lsm.yaml, Firsts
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

    /// docs/spec/storage/lsm.yaml, Firsts
    fn suffix<'b>(&self, bytes: &'b [u8], number: usize) -> &'b [u8] {
        let end = |number: usize| u32_at(bytes, self.keys + number * 4) as usize;
        let start = number.checked_sub(1).map_or_default(end);
        &bytes[self.heap + start..self.heap + end(number)]
    }

    /// docs/spec/storage/lsm.yaml, Firsts
    fn order(&self, bytes: &[u8], number: usize, key: &[u8]) -> Ordering {
        let prefix = self.prefix(bytes);
        let lead = key.get(..prefix.len()).unwrap_or(key);
        match prefix[..lead.len()].cmp(lead) {
            Ordering::Equal if lead.len() < prefix.len() => Ordering::Greater,
            Ordering::Equal => self.suffix(bytes, number).cmp(&key[prefix.len()..]),
            other => other,
        }
    }

    /// docs/spec/storage/lsm.yaml, Firsts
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

    /// docs/spec/storage/lsm.yaml, Firsts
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

/// docs/spec/storage/lsm.yaml, Built
pub(crate) struct Placed {
    pub(crate) at: u64,
    pub(crate) size: u32,
    pub(crate) filter: u32,
    pub(crate) number: u32,
}

/// docs/spec/storage/lsm.yaml, Built
pub(crate) struct Ended {
    pub(crate) end: u64,
    pub(crate) work: u64,
}

/// docs/spec/storage/lsm.yaml, Format
pub(crate) struct Part {
    bytes: Vec<u8>,
    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) segment: u64,
    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) number: usize,
    start: u64,
    before: u64,
    firsts: Firsts,
    ends: usize,
    works: usize,
}

impl Part {
    /// docs/spec/storage/lsm.yaml, Format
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

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn encoded(blocks: &Closed<Ended>) -> usize {
        24 + blocks.encoded() + blocks.len() * 16
    }

    /// docs/spec/storage/lsm.yaml, Format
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

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn held(&self) -> usize {
        std::mem::size_of::<Self>() + self.bytes.capacity()
    }

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn has(&self, number: usize) -> bool {
        number >= self.number && number - self.number < self.firsts.count
    }

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn last(&self) -> usize {
        self.number + self.firsts.count - 1
    }

    fn end(&self, local: usize) -> u64 {
        u64_at(&self.bytes, self.ends + local * 8)
    }

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn at(&self, number: usize) -> u64 {
        (number - self.number)
            .checked_sub(1)
            .map_or(self.start, |before| self.end(before))
    }

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn size(&self, number: usize) -> u32 {
        let local = number - self.number;
        u32::try_from(self.end(local) - self.at(number)).unwrap_or(u32::MAX)
    }

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn before(&self, number: usize) -> u64 {
        (number - self.number)
            .checked_sub(1)
            .map_or(self.before, |last| {
                u64_at(&self.bytes, self.works + last * 8)
            })
    }

    /// docs/spec/storage/lsm.yaml, Firsts
    pub(crate) fn order(&self, number: usize, key: &[u8]) -> Ordering {
        self.firsts.order(&self.bytes, number - self.number, key)
    }

    /// docs/spec/storage/lsm.yaml, Firsts
    pub(crate) fn bound(&self, key: &[u8], inclusive: bool) -> usize {
        self.number + self.firsts.bound(&self.bytes, key, inclusive)
    }
}

/// docs/spec/storage/lsm.yaml, Format
pub(crate) struct Table {
    bytes: Box<[u8]>,
    firsts: Firsts,
    ats: usize,
    sizes: usize,
    filters: usize,
    numbers: usize,
    /// docs/spec/storage/lsm.yaml, Format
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
    /// docs/spec/storage/lsm.yaml, Format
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

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn encoded(parts: &Closed<Placed>, ranges: usize, last: usize) -> usize {
        parts.encoded() + parts.len() * 20 + 8 + last + 4 + ranges + 32
    }

    /// docs/spec/storage/lsm.yaml, Format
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

    /// docs/spec/storage/lsm.yaml, Format
    #[cfg(feature = "counters")]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes.len()
    }

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn place(&self, part: usize) -> (u64, u32) {
        (
            u64_at(&self.bytes, self.ats + part * 8),
            u32_at(&self.bytes, self.sizes + part * 4),
        )
    }

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn filter(&self, part: usize) -> (u64, u32) {
        let (at, size) = self.place(part);
        (
            at.saturating_add(u64::from(size)),
            u32_at(&self.bytes, self.filters + part * 4),
        )
    }

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn number(&self, part: usize) -> usize {
        if part >= self.firsts.count {
            return self.blocks;
        }
        u32_at(&self.bytes, self.numbers + part * 4) as usize
    }

    /// docs/spec/storage/lsm.yaml, Format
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

    /// docs/spec/storage/lsm.yaml, Firsts
    pub(crate) fn order(&self, number: usize, key: &[u8]) -> Option<Ordering> {
        let part = self.holding(number);
        (self.number(part) == number).then(|| self.firsts.order(&self.bytes, part, key))
    }

    /// docs/spec/storage/lsm.yaml, Firsts
    pub(crate) fn containing(&self, key: &[u8]) -> Option<usize> {
        self.firsts.bound(&self.bytes, key, true).checked_sub(1)
    }

    /// docs/spec/storage/lsm.yaml, Firsts
    pub(crate) fn bound(&self, key: &[u8], inclusive: bool) -> usize {
        self.firsts.bound(&self.bytes, key, inclusive)
    }

    /// docs/spec/storage/lsm.yaml, Firsts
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

    /// docs/spec/storage/lsm.yaml, Point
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
