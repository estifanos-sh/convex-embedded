//! docs/spec/storage/lsm.yaml, Listed; docs/spec/storage/segments.md, Memtable

use std::cmp::Ordering as Order;
use std::ops::Bound;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use crate::Error;

/// docs/spec/storage/lsm.yaml, Listed
const OFFSET: u32 = 14;
const MASK: usize = (1 << OFFSET) - 1;
/// docs/spec/storage/segments.md, Memtable
const CHUNK: usize = 7 * 1024 / size_of::<AtomicU32>();
/// docs/spec/storage/lsm.yaml, Listed
const RACKS: usize = 32;
/// docs/spec/storage/lsm.yaml, Listed
const LEVELS: usize = 16;
/// docs/spec/storage/lsm.yaml, Listed
const NIL: u32 = u32::MAX;
/// docs/spec/storage/lsm.yaml, Listed
const HEAD: u32 = 0;

/// docs/spec/storage/lsm.yaml, Listed; docs/spec/storage/segments.md, Lengths
const NODE_SHAPE: usize = 0;
const NODE_CHAIN: usize = 1;
const NODE_BACK: usize = 2;
const NODE_LINKS: usize = 3;
/// docs/spec/storage/lsm.yaml, Listed; docs/spec/storage/segments.md, Lengths
const VERSION_STAMP: usize = 0;
const VERSION_SHAPE: usize = 2;
const VERSION_OLDER: usize = 3;
const VERSION_VALUE: usize = 4;
const VERSION_AT: usize = 5;
const VERSION_WORDS: usize = 6;
const WRITE: u32 = 1 << 31;

/// docs/spec/storage/segments.md, Sorted
pub(crate) type Newest<'a> =
    dyn FnMut(&[u8], u64, Option<&[u8]>) -> Result<std::ops::ControlFlow<()>, Error> + 'a;
/// docs/spec/storage/segments.md, Memtable
type Slot = OnceLock<Box<[u8]>>;

/// docs/spec/storage/segments.md, Memtable
#[derive(Clone, Copy)]
pub(crate) struct Placed {
    pub(crate) shelf: u32,
    pub(crate) at: u32,
    pub(crate) len: u32,
}

/// docs/spec/storage/segments.md, Memtable
pub(crate) struct Along {
    shelf: u32,
    at: u32,
}

impl Along {
    pub(crate) const fn new(shelf: u32) -> Self {
        Self { shelf, at: 0 }
    }

    /// docs/spec/storage/segments.md, Memtable
    pub(crate) fn place(&mut self, len: usize) -> Placed {
        let len = u32::try_from(len).unwrap_or(u32::MAX);
        let placed = Placed {
            shelf: if len == 0 { NIL } else { self.shelf },
            at: self.at,
            len,
        };
        self.at = self.at.saturating_add(len);
        placed
    }
}

/// docs/spec/storage/segments.md, Memtable
pub(crate) fn packed<'a>(values: impl Iterator<Item = &'a [u8]> + Clone) -> Box<[u8]> {
    let mut packed = Vec::with_capacity(values.clone().map(<[u8]>::len).sum());
    for value in values {
        packed.extend_from_slice(value);
    }
    packed.into_boxed_slice()
}

/// docs/spec/storage/segments.md, Memtable
struct Racks<T> {
    racks: [OnceLock<Box<[OnceLock<T>]>>; RACKS],
}

/// docs/spec/storage/segments.md, Memtable
const fn place(at: usize) -> Option<(usize, usize)> {
    let Some(next) = at.checked_add(1) else {
        return None;
    };
    let rack = next.ilog2() as usize;
    Some((rack, next - (1 << rack)))
}

/// docs/spec/storage/segments.md, Memtable
const fn made(taken: usize) -> usize {
    match taken.checked_sub(1) {
        Some(last) => (1 << (last + 1).ilog2() << 1) - 1,
        None => 0,
    }
}

impl<T> Racks<T> {
    fn new() -> Self {
        Self {
            racks: std::array::from_fn(|_| OnceLock::new()),
        }
    }

    fn get(&self, at: usize) -> Option<&OnceLock<T>> {
        let (rack, index) = place(at)?;
        self.racks.get(rack)?.get()?.get(index)
    }

    /// docs/spec/storage/segments.md, Memtable
    fn take(&self, at: usize) -> Option<&OnceLock<T>> {
        let (rack, index) = place(at)?;
        self.racks
            .get(rack)?
            .get_or_init(|| (0..1usize << rack).map(|_| OnceLock::new()).collect())
            .get(index)
    }
}

/// docs/spec/storage/lsm.yaml, Listed
struct Cursor {
    marks: Marks,
    chunk: usize,
    used: usize,
    room: usize,
    chunks: usize,
    /// docs/spec/storage/lsm.yaml, Listed
    words: usize,
    /// docs/spec/storage/lsm.yaml, Listed
    slots: usize,
    /// docs/spec/storage/lsm.yaml, Listed
    shelved: usize,
    /// docs/spec/storage/lsm.yaml, Backlog
    slack: usize,
    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    keys: usize,
    seed: u64,
    finger: [u32; LEVELS],
}

/// docs/spec/storage/lsm.yaml, Listed
#[derive(Default)]
struct Marks {
    last: Vec<[u32; LEVELS]>,
    next: Vec<[u32; LEVELS]>,
    at: usize,
}

pub(crate) struct Memtable {
    chunks: Racks<Box<[AtomicU32]>>,
    /// docs/spec/storage/lsm.yaml, Listed
    values: Racks<Box<[u8]>>,
    /// docs/spec/storage/lsm.yaml, Listed
    top: AtomicUsize,
    /// docs/spec/storage/lsm.yaml, Listed
    len: AtomicUsize,
    /// docs/spec/storage/lsm.yaml, Listed
    work: AtomicU64,
    /// docs/spec/storage/lsm.yaml, Listed
    deleted: AtomicU64,
    /// docs/spec/storage/lsm.yaml, Listed
    deleted_work: AtomicU64,
    cursor: Mutex<Cursor>,
}

impl Default for Memtable {
    fn default() -> Self {
        let memtable = Self {
            chunks: Racks::new(),
            values: Racks::new(),
            top: AtomicUsize::new(1),
            len: AtomicUsize::new(0),
            work: AtomicU64::new(0),
            deleted: AtomicU64::new(0),
            deleted_work: AtomicU64::new(0),
            cursor: Mutex::new(Cursor {
                marks: Marks::default(),
                chunk: 0,
                used: 0,
                room: 0,
                chunks: 0,
                words: 0,
                slots: 0,
                shelved: 0,
                slack: 0,
                #[cfg(feature = "counters")]
                keys: 0,
                seed: 0,
                finger: [HEAD; LEVELS],
            }),
        };
        let mut cursor = memtable.writer();
        // docs/spec/storage/segments.md, Memtable
        memtable.node(&mut cursor, &[], LEVELS, NIL, 0);
        drop(cursor);
        memtable
    }
}

/// docs/spec/storage/lsm.yaml, Listed
#[derive(Clone, Copy)]
pub(crate) struct Spot(u32);

impl Memtable {
    fn writer(&self) -> MutexGuard<'_, Cursor> {
        self.cursor.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn chunk(&self, chunk: usize) -> Option<&[AtomicU32]> {
        Some(self.chunks.get(chunk)?.get()?)
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn record(&self, address: u32) -> &[AtomicU32] {
        let chunk = usize::try_from(address >> OFFSET).unwrap_or(usize::MAX);
        let word = usize::try_from(address).unwrap_or(usize::MAX) & MASK;
        self.chunk(chunk)
            .and_then(|chunk| chunk.get(word..))
            .unwrap_or_default()
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn word(&self, address: u32, at: usize) -> Option<&AtomicU32> {
        self.record(address).get(at)
    }

    fn load(&self, address: u32, at: usize) -> u32 {
        self.word(address, at)
            .map_or_default(|word| word.load(Ordering::Relaxed))
    }

    /// docs/spec/storage/segments.md, Memtable
    fn slot(&self, slot: u32) -> Option<&Slot> {
        self.values.get(usize::try_from(slot).ok()?)
    }

    /// docs/spec/storage/segments.md, Memtable
    pub(crate) fn shelve(&self, values: Box<[u8]>) -> u32 {
        if values.is_empty() {
            return NIL;
        }
        let mut cursor = self.writer();
        self.shelved(&mut cursor, values)
    }

    fn shelved(&self, cursor: &mut Cursor, value: Box<[u8]>) -> u32 {
        let taken = cursor.slots;
        cursor.shelved += value.len();
        cursor.slack += value::region::reserved(value.len()) - value.len();
        if let Some(slot) = self.values.take(taken) {
            drop(slot.set(value));
        }
        cursor.slots += 1;
        u32::try_from(taken).unwrap_or(NIL)
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn take(&self, cursor: &mut Cursor, words: usize, least: usize) -> u32 {
        if cursor.room - cursor.used >= words {
            let address = (cursor.chunk << OFFSET) | cursor.used;
            cursor.used += words;
            return u32::try_from(address).unwrap_or(NIL);
        }
        let room = words.max(least.min(cursor.words));
        u32::try_from(self.grow(cursor, room, words) << OFFSET).unwrap_or(NIL)
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn hold(&self, keys: impl Iterator<Item = usize>) {
        let words = keys
            .map(|key| VERSION_WORDS + NODE_LINKS + LEVELS + key.div_ceil(4))
            .sum::<usize>();
        let mut cursor = self.writer();
        if cursor.room - cursor.used < words {
            let room = words.min(CHUNK).max(CHUNK.min(cursor.words));
            self.grow(&mut cursor, room, 0);
        }
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn grow(&self, cursor: &mut Cursor, room: usize, used: usize) -> usize {
        let made = cursor.chunks;
        if let Some(slot) = self.chunks.take(made) {
            slot.get_or_init(|| (0..room).map(|_| AtomicU32::new(0)).collect());
        }
        cursor.chunks += 1;
        cursor.words += room;
        // docs/spec/storage/lsm.yaml, Listed
        if room - used >= cursor.room - cursor.used {
            cursor.chunk = made;
            cursor.used = used;
            cursor.room = room;
        }
        made
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn fill(record: &[AtomicU32], at: usize, words: impl Iterator<Item = u32>) {
        for (word, value) in record.get(at..).unwrap_or_default().iter().zip(words) {
            word.store(value, Ordering::Relaxed);
        }
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn words(bytes: &[u8], word: fn([u8; 4]) -> u32) -> impl Iterator<Item = u32> + '_ {
        let (whole, rest) = bytes.as_chunks::<4>();
        let last = (!rest.is_empty()).then(|| {
            let mut padded = [0u8; 4];
            padded[..rest.len()].copy_from_slice(rest);
            word(padded)
        });
        whole.iter().map(move |chunk| word(*chunk)).chain(last)
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn node(
        &self,
        cursor: &mut Cursor,
        key: &[u8],
        height: usize,
        chain: u32,
        least: usize,
    ) -> u32 {
        let address = self.take(cursor, NODE_LINKS + height + key.len().div_ceil(4), least);
        #[cfg(feature = "counters")]
        {
            cursor.keys += key.len();
        }
        let record = self.record(address);
        let shape = u32::try_from((key.len() << 8) | height).unwrap_or(u32::MAX);
        Self::fill(record, NODE_SHAPE, [shape, chain, NIL].into_iter());
        Self::fill(record, NODE_LINKS, std::iter::repeat_n(NIL, height));
        Self::fill(
            record,
            NODE_LINKS + height,
            Self::words(key, u32::from_be_bytes),
        );
        address
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn version(&self, cursor: &mut Cursor, value: Option<Placed>, stamp: u64, older: u32) -> u32 {
        let address = self.take(cursor, VERSION_WORDS, CHUNK);
        let record = self.record(address);
        let (written, slot, at) = match value {
            Some(Placed { shelf, at, len }) => (len & !WRITE | WRITE, shelf, at),
            None => (0, NIL, 0),
        };
        let high = u32::try_from(stamp >> 32).unwrap_or(u32::MAX);
        let low = u32::try_from(stamp & u64::from(u32::MAX)).unwrap_or(0);
        Self::fill(
            record,
            VERSION_STAMP,
            [high, low, written, older, slot, at].into_iter(),
        );
        address
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn height(cursor: &mut Cursor) -> usize {
        cursor.seed = cursor.seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut drawn = cursor.seed;
        drawn = (drawn ^ (drawn >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        drawn = (drawn ^ (drawn >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        drawn ^= drawn >> 31;
        (1 + drawn.trailing_zeros() as usize / 2).min(LEVELS)
    }

    fn next(&self, node: u32, level: usize) -> u32 {
        self.word(node, NODE_LINKS + level)
            .map_or(NIL, |link| link.load(Ordering::Acquire))
    }

    fn link(&self, node: u32, level: usize, to: u32) {
        if let Some(link) = self.word(node, NODE_LINKS + level) {
            link.store(to, Ordering::Release);
        }
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn back(&self, node: u32) -> u32 {
        self.word(node, NODE_BACK)
            .map_or(NIL, |back| back.load(Ordering::Acquire))
    }

    fn link_back(&self, node: u32, to: u32) {
        if let Some(back) = self.word(node, NODE_BACK) {
            back.store(to, Ordering::Release);
        }
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn piece(bytes: &[u8]) -> u64 {
        let mut word = [0u8; 8];
        word[..bytes.len()].copy_from_slice(bytes);
        u64::from_be_bytes(word)
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn compare(&self, node: u32, key: &[u8]) -> Order {
        Self::against(self.record(node), key)
    }

    /// docs/spec/storage/lsm.yaml, Listed
    #[inline]
    fn spelled(record: &[AtomicU32]) -> (usize, &[AtomicU32]) {
        let shape = record
            .get(NODE_SHAPE)
            .map_or_default(|word| word.load(Ordering::Relaxed));
        let len = usize::try_from(shape >> 8).unwrap_or(0);
        let height = usize::try_from(shape & 0xff).unwrap_or(0);
        let words = record
            .get(NODE_LINKS + height..NODE_LINKS + height + len.div_ceil(4))
            .unwrap_or_default();
        (len, words)
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn against(record: &[AtomicU32], key: &[u8]) -> Order {
        let (len, words) = Self::spelled(record);
        let half = |at: usize| {
            words
                .get(at)
                .map_or_default(|word| u64::from(word.load(Ordering::Relaxed)))
        };
        let (whole, rest) = key.as_chunks::<8>();
        let pieces = whole
            .iter()
            .map(|piece| u64::from_be_bytes(*piece))
            .chain((!rest.is_empty()).then(|| Self::piece(rest)));
        for (at, piece) in (0..len.div_ceil(8)).zip(pieces) {
            match ((half(2 * at) << 32) | half(2 * at + 1)).cmp(&piece) {
                Order::Equal => {}
                other => return other,
            }
        }
        len.cmp(&key.len())
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn search(&self, key: &[u8], inclusive: bool) -> (u32, u32) {
        let mut node = HEAD;
        let mut links = self.record(HEAD);
        let mut after = NIL;
        for level in (0..self.top.load(Ordering::Relaxed)).rev() {
            loop {
                after = links
                    .get(NODE_LINKS + level)
                    .map_or(NIL, |link| link.load(Ordering::Acquire));
                if after == NIL {
                    break;
                }
                let record = self.record(after);
                let past = match Self::against(record, key) {
                    Order::Less => false,
                    Order::Equal => !inclusive,
                    Order::Greater => true,
                };
                if past {
                    break;
                }
                node = after;
                links = record;
            }
        }
        (node, after)
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn seek(&self, key: &[u8], cursor: &mut Cursor, preds: &mut [u32; LEVELS]) -> (u32, bool) {
        let before = |node: u32| node == HEAD || self.compare(node, key) == Order::Less;
        let top = self.top.load(Ordering::Relaxed);
        *preds = cursor.finger;
        let ahead = before(preds[0]);
        let next = self.next(preds[0], 0);
        if ahead && (next == NIL || self.compare(next, key) != Order::Less) {
            return (next, false);
        }
        let marks = &mut cursor.marks;
        if !ahead {
            std::mem::swap(&mut marks.last, &mut marks.next);
            marks.next.clear();
            marks.at = 0;
        }
        let passed = marks.at;
        while marks.last.get(marks.at).is_some_and(|mark| before(mark[0])) {
            marks.at += 1;
        }
        let marked = marks.at > passed;
        if marked && let Some(mark) = marks.last.get(marks.at - 1) {
            *preds = *mark;
        }
        let ahead = ahead || marked;
        let mut level = top;
        let mut node = HEAD;
        for (at, &pred) in preds
            .iter()
            .enumerate()
            .take(top)
            .skip(usize::from(!marked))
        {
            let next = self.next(pred, at);
            if (ahead || before(pred)) && (next == NIL || self.compare(next, key) != Order::Less) {
                level = at;
                node = pred;
                break;
            }
        }
        let mut after = if level == top {
            NIL
        } else {
            self.next(node, level)
        };
        for at in (0..level.min(top)).rev() {
            loop {
                after = self.next(node, at);
                if after == NIL || self.compare(after, key) != Order::Less {
                    break;
                }
                node = after;
            }
            preds[at] = node;
        }
        (after, true)
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn write(&self, key: &[u8], value: Option<Placed>, stamp: u64) {
        let mut cursor = self.writer();
        let mut preds = [HEAD; LEVELS];
        let (after, jumped) = self.seek(key, &mut cursor, &mut preds);
        let written = value.map_or_default(|value| u64::from(value.len));
        let writes = value.is_some();
        if after != NIL && self.compare(after, key) == Order::Equal {
            let older = self.load(after, NODE_CHAIN);
            self.work.fetch_add(written, Ordering::Relaxed);
            if older != NIL {
                self.work
                    .fetch_sub(self.value_len(Spot(older)) as u64, Ordering::Relaxed);
            }
            let own = key.len() as u64 + 9;
            match (writes, older == NIL || self.stamp(Spot(older)).1) {
                (true, false) => {
                    self.deleted.fetch_sub(1, Ordering::Relaxed);
                    self.deleted_work.fetch_sub(own, Ordering::Relaxed);
                }
                (false, true) => {
                    self.deleted.fetch_add(1, Ordering::Relaxed);
                    self.deleted_work.fetch_add(own, Ordering::Relaxed);
                }
                _ => {}
            }
            let version = self.version(&mut cursor, value, stamp, older);
            if let Some(chain) = self.word(after, NODE_CHAIN) {
                chain.store(version, Ordering::Release);
            }
            if jumped {
                cursor.marks.next.push(preds);
            }
            cursor.finger = preds;
            return;
        }
        let version = self.version(&mut cursor, value, stamp, NIL);
        let height = Self::height(&mut cursor);
        let node = self.node(&mut cursor, key, height, version, CHUNK);
        if height > self.top.load(Ordering::Relaxed) {
            self.top.store(height, Ordering::Relaxed);
        }
        self.link_back(node, preds[0]);
        for (level, pred) in preds.iter_mut().enumerate().take(height) {
            // docs/spec/storage/lsm.yaml, Listed
            let mut next = self.next(*pred, level);
            while next != NIL && self.compare(next, key) == Order::Less {
                *pred = next;
                next = self.next(next, level);
            }
            self.link(node, level, next);
            self.link(*pred, level, node);
            *pred = node;
        }
        let after = self.next(node, 0);
        if after != NIL {
            self.link_back(after, node);
        }
        if jumped {
            cursor.marks.next.push(preds);
        }
        cursor.finger = preds;
        self.len.fetch_add(1, Ordering::Relaxed);
        if !writes {
            self.deleted.fetch_add(1, Ordering::Relaxed);
            self.deleted_work
                .fetch_add(key.len() as u64 + 9, Ordering::Relaxed);
        }
        self.work
            .fetch_add(key.len() as u64 + written + 9, Ordering::Relaxed);
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn at(&self, node: u32, stamp: u64) -> Option<Spot> {
        let mut version = self
            .word(node, NODE_CHAIN)
            .map_or(NIL, |chain| chain.load(Ordering::Acquire));
        while version != NIL {
            if self.stamped(version) <= stamp {
                return Some(Spot(version));
            }
            version = self.load(version, VERSION_OLDER);
        }
        None
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn get(&self, key: &[u8], stamp: u64) -> Option<Spot> {
        let (_, node) = self.search(key, false);
        if node == NIL || self.compare(node, key) != Order::Equal {
            return None;
        }
        self.at(node, stamp)
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn stamp(&self, spot: Spot) -> (u64, bool) {
        (
            self.stamped(spot.0),
            self.load(spot.0, VERSION_SHAPE) & WRITE != 0,
        )
    }

    fn stamped(&self, version: u32) -> u64 {
        (u64::from(self.load(version, VERSION_STAMP)) << 32)
            | u64::from(self.load(version, VERSION_STAMP + 1))
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn value(&self, spot: Spot) -> &[u8] {
        let at = usize::try_from(self.load(spot.0, VERSION_AT)).unwrap_or(usize::MAX);
        self.slot(self.load(spot.0, VERSION_VALUE))
            .and_then(OnceLock::get)
            .and_then(|shelf| shelf.get(at..at.saturating_add(self.value_len(spot))))
            .unwrap_or_default()
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn value_len(&self, spot: Spot) -> usize {
        usize::try_from(self.load(spot.0, VERSION_SHAPE) & !WRITE).unwrap_or(0)
    }

    fn key(&self, node: u32, out: &mut Vec<u8>) {
        Self::spell(self.record(node), out);
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn spell(record: &[AtomicU32], out: &mut Vec<u8>) {
        let (len, words) = Self::spelled(record);
        out.reserve(len);
        let whole = len / 4;
        for word in words.get(..whole).unwrap_or_default() {
            out.extend_from_slice(&word.load(Ordering::Relaxed).to_be_bytes());
        }
        if let Some(word) = words.get(whole) {
            out.extend_from_slice(&word.load(Ordering::Relaxed).to_be_bytes()[..len % 4]);
        }
    }

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn first(&self) -> Option<u32> {
        Some(self.next(HEAD, 0)).filter(|node| *node != NIL)
    }

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn newest(&self, from: u32, visit: &mut Newest<'_>) -> Result<Option<u32>, Error> {
        let load = |record: &[AtomicU32], at: usize| {
            record
                .get(at)
                .map_or_default(|word| word.load(Ordering::Relaxed))
        };
        let mut key = Vec::new();
        let mut node = from;
        while node != NIL {
            let record = self.record(node);
            key.clear();
            Self::spell(record, &mut key);
            let chain = record
                .get(NODE_CHAIN)
                .map_or(NIL, |chain| chain.load(Ordering::Acquire));
            if chain != NIL {
                let version = self.record(chain);
                let stamp = (u64::from(load(version, VERSION_STAMP)) << 32)
                    | u64::from(load(version, VERSION_STAMP + 1));
                let shape = load(version, VERSION_SHAPE);
                let value = (shape & WRITE != 0).then(|| {
                    let at = usize::try_from(load(version, VERSION_AT)).unwrap_or(usize::MAX);
                    let len = usize::try_from(shape & !WRITE).unwrap_or(0);
                    self.slot(load(version, VERSION_VALUE))
                        .and_then(OnceLock::get)
                        .and_then(|shelf| shelf.get(at..at.saturating_add(len)))
                        .unwrap_or_default()
                });
                if visit(&key, stamp, value)?.is_break() {
                    return Ok(Some(node));
                }
            }
            node = record
                .get(NODE_LINKS)
                .map_or(NIL, |link| link.load(Ordering::Acquire));
        }
        Ok(None)
    }

    /// docs/spec/storage/lsm.yaml, Listed
    fn last(&self) -> u32 {
        let mut node = HEAD;
        for level in (0..self.top.load(Ordering::Relaxed)).rev() {
            loop {
                let next = self.next(node, level);
                if next == NIL {
                    break;
                }
                node = next;
            }
        }
        node
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn range<'a>(
        &'a self,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
        stamp: u64,
    ) -> Entries<'a> {
        let node = if descending {
            match upper {
                Bound::Included(upper) => self.search(upper, true).0,
                Bound::Excluded(upper) => self.search(upper, false).0,
                Bound::Unbounded => self.last(),
            }
        } else {
            match lower {
                Bound::Included(lower) => self.search(lower, false).1,
                Bound::Excluded(lower) => self.search(lower, true).1,
                Bound::Unbounded => self.next(HEAD, 0),
            }
        };
        Entries {
            memtable: self,
            node: if node == HEAD { NIL } else { node },
            lower,
            upper,
            descending,
            stamp,
        }
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn work(&self) -> u64 {
        self.work.load(Ordering::Relaxed)
    }

    pub(crate) fn deleted(&self) -> u64 {
        self.deleted.load(Ordering::Relaxed)
    }

    pub(crate) fn deleted_work(&self) -> u64 {
        self.deleted_work.load(Ordering::Relaxed)
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn len(&self) -> usize {
        self.len.load(Ordering::Relaxed)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    pub(crate) fn held(&self) -> usize {
        let cursor = self.writer();
        cursor.words * size_of::<AtomicU32>()
            + made(cursor.slots) * size_of::<Slot>()
            + cursor.shelved
            + cursor.slack
    }

    /// docs/spec/storage/lsm.yaml, Backlog
    pub(crate) fn slack(&self) -> usize {
        self.writer().slack
    }

    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    pub(crate) fn own(&self) -> usize {
        let cursor = self.writer();
        cursor.words * size_of::<AtomicU32>() + made(cursor.slots) * size_of::<Slot>() - cursor.keys
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) fn tally(&self) -> [u64; 2] {
        let values = self.values();
        let cursor = self.writer();
        let shelves = made(cursor.slots);
        let filled = cursor.words - (cursor.room - cursor.used);
        [(cursor.words, shelves), (filled, cursor.slots)].map(|(words, slots)| {
            (words * size_of::<AtomicU32>() + slots * size_of::<Slot>()) as u64 + values
        })
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) fn values(&self) -> u64 {
        let mut values = 0;
        let mut node = self.next(HEAD, 0);
        while node != NIL {
            let mut version = self.load(node, NODE_CHAIN);
            while version != NIL {
                values += self.value_len(Spot(version)) as u64;
                version = self.load(version, VERSION_OLDER);
            }
            node = self.next(node, 0);
        }
        values
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) fn census(&self) -> [u64; 2] {
        let mut census = [0; 2];
        let mut node = self.next(HEAD, 0);
        while node != NIL {
            census[0] += 1;
            let mut version = self.load(node, NODE_CHAIN);
            while version != NIL {
                census[1] += 1;
                version = self.load(version, VERSION_OLDER);
            }
            node = self.next(node, 0);
        }
        census
    }
}

/// docs/spec/storage/lsm.yaml, Listed
pub(crate) struct Entries<'a> {
    memtable: &'a Memtable,
    /// docs/spec/storage/lsm.yaml, Listed
    node: u32,
    lower: Bound<&'a [u8]>,
    upper: Bound<&'a [u8]>,
    descending: bool,
    stamp: u64,
}

impl<'a> Entries<'a> {
    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn seek(&mut self, edge: Bound<&'a [u8]>) {
        let (lower, upper) = if self.descending {
            (self.lower, edge)
        } else {
            (edge, self.upper)
        };
        *self = self
            .memtable
            .range(lower, upper, self.descending, self.stamp);
    }

    /// docs/spec/storage/lsm.yaml, Listed
    pub(crate) fn next_into(&mut self, out: &mut Vec<u8>) -> Option<Spot> {
        let memtable = self.memtable;
        loop {
            let node = self.node;
            if node == NIL {
                return None;
            }
            let start = out.len();
            memtable.key(node, out);
            let key = &out[start..];
            let within = if self.descending {
                match self.lower {
                    Bound::Included(lower) => key >= lower,
                    Bound::Excluded(lower) => key > lower,
                    Bound::Unbounded => true,
                }
            } else {
                match self.upper {
                    Bound::Included(upper) => key <= upper,
                    Bound::Excluded(upper) => key < upper,
                    Bound::Unbounded => true,
                }
            };
            if !within {
                out.truncate(start);
                self.node = NIL;
                return None;
            }
            self.node = if self.descending {
                match memtable.back(node) {
                    HEAD => NIL,
                    prior => prior,
                }
            } else {
                memtable.next(node, 0)
            };
            if let Some(spot) = memtable.at(node, self.stamp) {
                return Some(spot);
            }
            out.truncate(start);
        }
    }
}
