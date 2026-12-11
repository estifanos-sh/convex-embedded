//! A log's latest writes and deletions, every version of each key, until they are sorted into the
//! log's run ([`crate::sorted::Sorted`]), readable by any thread
//! while one writer adds to it (the `LevelDB` memtable contract: the writer is serialized outside,
//! readers take no lock and need only the memtable to outlive their read).
//!
//! A skip list holds one node per key, ordered by key, and each node a chain of the key's
//! versions, newest first, each stamped with its operation's place in commit order: a reader at a
//! snapshot takes, of each key, the first version stamped at or before it, and never sees a later
//! commit's. A key's newest version is its chain's head, so a read of what was just written
//! costs the search and one step, however often the key was rewritten. Range deletions are kept
//! beside it, in the engine's version (`Ranged`).
//!
//! Nodes, links, keys and versions lie in an arena of 32-bit word chunks that are made once and
//! never move, every word an atomic and every address one word, as Pebble's `arenaskl` offsets
//! are. The writer fills a record's words with relaxed stores and publishes it by a release store
//! of the link or chain head that reaches it; a reader's acquire load of that word sees
//! everything written before. A commit's values are copied once into one shelf, a buffer set in
//! its slot before any version naming it is published, and each version names its slot and its
//! offset there, so a read borrows its value for as long as it holds the memtable. One buffer a
//! commit, not one a value: the memtable's values are a few large blocks that live and die with
//! it, never thousands of small ones scattered among the commit's transient allocations, which
//! would pin the allocator's pages after the commit freed its own. So nothing here is `unsafe`,
//! and a key costs its bytes rounded up to words and three words beside its links, about one and
//! a third, and a version six words.
//!
//! Each node also links back to the node before it at the bottom level, so a descending walk
//! steps by one link as an ascending one does. The writer sets a node's back link before linking
//! it in and the next node's back link to it after, so a reader following back links reaches
//! every node a walk forward would, and passes over only nodes linked in after its snapshot,
//! whose versions it does not see.

use std::cmp::Ordering as Order;
use std::ops::Bound;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use crate::Error;

/// Bits of an address that name a word in its chunk; the rest name the chunk.
const OFFSET: u32 = 14;
const MASK: usize = (1 << OFFSET) - 1;
/// Words an arena chunk is made with, unless a record needs more: it then gets a chunk of its
/// own. A chunk never grows, so each full chunk leaves less than one record unused. It is 7 KiB,
/// the largest of a page allocator's size classes (`value::region`) nine of which fill a 64 KiB
/// span, so a memtable a sort has just emptied costs a few KiB, not a span.
const CHUNK: usize = 7 * 1024 / size_of::<AtomicU32>();
/// Racks a table makes, the `k`th holding `1 << k` places, so its places number every `u32`.
const RACKS: usize = 32;
/// Levels of the skip list. A node reaches each level above its first with probability one in
/// four, so the top level is about `log4` of the keys and 16 index any memtable addressable.
const LEVELS: usize = 16;
/// The address that names no record.
const NIL: u32 = u32::MAX;
/// The head node, the arena's first record: before every key, at every level.
const HEAD: u32 = 0;

/// A node's words: its key's length (docs/spec/storage/segments.md, Lengths) and its height, its
/// chain's head, its back link, then one link a level and its key.
const NODE_SHAPE: usize = 0;
const NODE_CHAIN: usize = 1;
const NODE_BACK: usize = 2;
const NODE_LINKS: usize = 3;
/// A version's words: its stamp's high and low halves, its value's length
/// (docs/spec/storage/segments.md, Lengths) and whether it writes, the next older version, then
/// its value's shelf, `NIL` for an empty value or a deletion, and its offset in that shelf.
const VERSION_STAMP: usize = 0;
const VERSION_SHAPE: usize = 2;
const VERSION_OLDER: usize = 3;
const VERSION_VALUE: usize = 4;
const VERSION_AT: usize = 5;
const VERSION_WORDS: usize = 6;
const WRITE: u32 = 1 << 31;

/// What [`Memtable::newest`] hands each key's newest version to: the key, its stamp and its value,
/// `None` for a deletion.
pub(crate) type Newest<'a> = dyn FnMut(&[u8], u64, Option<&[u8]>) -> Result<(), Error> + 'a;
/// A shelf's slot, set once by the writer before any version naming it is published.
type Slot = OnceLock<Box<[u8]>>;

/// Where a written value lies: its shelf, its offset there and its length. An empty value names
/// no shelf.
#[derive(Clone, Copy)]
pub(crate) struct Placed {
    pub(crate) shelf: u32,
    pub(crate) at: u32,
    pub(crate) len: u32,
}

/// The values of one shelf in the order they lie there, each placed after the one before.
pub(crate) struct Along {
    shelf: u32,
    at: u32,
}

impl Along {
    pub(crate) const fn new(shelf: u32) -> Self {
        Self { shelf, at: 0 }
    }

    /// Where the next value, `len` bytes, lies.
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

/// `values` copied one after another into one buffer, a shelf.
pub(crate) fn packed<'a>(values: impl Iterator<Item = &'a [u8]> + Clone) -> Box<[u8]> {
    let mut packed = Vec::with_capacity(values.clone().map(<[u8]>::len).sum());
    for value in values {
        packed.extend_from_slice(value);
    }
    packed.into_boxed_slice()
}

/// Places numbered from zero, each set once, in racks that never move: the `k`th rack holds
/// `1 << k` places and is made when its first place is taken, so a table costs under twice the
/// places it has taken, and the first costs one place, whichever commit takes it
/// (docs/spec/storage/segments.md, Memtable).
struct Racks<T> {
    racks: [OnceLock<Box<[OnceLock<T>]>>; RACKS],
}

/// The rack place `at` lies in and its index there; none for `usize::MAX`, which a 32-bit
/// target's `NIL` slot reads as.
const fn place(at: usize) -> Option<(usize, usize)> {
    let Some(next) = at.checked_add(1) else {
        return None;
    };
    let rack = next.ilog2() as usize;
    Some((rack, next - (1 << rack)))
}

/// Places the racks hold once `taken` are taken.
#[cfg(feature = "counters")]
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

    /// Place `at`, its rack made if none is yet.
    fn take(&self, at: usize) -> Option<&OnceLock<T>> {
        let (rack, index) = place(at)?;
        self.racks
            .get(rack)?
            .get_or_init(|| (0..1usize << rack).map(|_| OnceLock::new()).collect())
            .get(index)
    }
}

/// What the writer alone keeps: the chunk being filled and its free words, the chunks made, the
/// generator that draws heights, and its finger: at each level, the last node before or at the key
/// written last, so a write near it, as a sorted commit's next key is, starts its search there.
struct Cursor {
    marks: Marks,
    chunk: usize,
    used: usize,
    room: usize,
    chunks: usize,
    /// Words of the chunks made.
    words: usize,
    /// Value slots taken.
    slots: usize,
    /// Bytes of the values shelved.
    shelved: usize,
    seed: u64,
    finger: [u32; LEVELS],
}

/// Fingers where the last pass of ascending writes jumped (`last`, `at` passed) and this one does.
#[derive(Default)]
struct Marks {
    last: Vec<[u32; LEVELS]>,
    next: Vec<[u32; LEVELS]>,
    at: usize,
}

pub(crate) struct Memtable {
    chunks: Racks<Box<[AtomicU32]>>,
    /// Slots of value shelves.
    values: Racks<Box<[u8]>>,
    /// Levels some node reaches: a search starts at the highest.
    top: AtomicUsize,
    /// Keys it holds a version of, deletions among them.
    len: AtomicUsize,
    /// The work a fold of its newest versions stands for, as a segment counts its entries'.
    work: AtomicU64,
    /// Keys whose newest version is a deletion.
    deleted: AtomicU64,
    /// The share of `work` those deletions stand for.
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
                seed: 0,
                finger: [HEAD; LEVELS],
            }),
        };
        let mut cursor = memtable.writer();
        memtable.node(&mut cursor, &[], LEVELS, NIL);
        drop(cursor);
        memtable
    }
}

/// One version a reader found: its address.
#[derive(Clone, Copy)]
pub(crate) struct Spot(u32);

impl Memtable {
    fn writer(&self) -> MutexGuard<'_, Cursor> {
        self.cursor.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn chunk(&self, chunk: usize) -> Option<&[AtomicU32]> {
        Some(self.chunks.get(chunk)?.get()?)
    }

    /// The words from the record at `address` to its chunk's end.
    fn record(&self, address: u32) -> &[AtomicU32] {
        let chunk = usize::try_from(address >> OFFSET).unwrap_or(usize::MAX);
        let word = usize::try_from(address).unwrap_or(usize::MAX) & MASK;
        self.chunk(chunk)
            .and_then(|chunk| chunk.get(word..))
            .unwrap_or_default()
    }

    /// The word `at` words into the record at `address`.
    fn word(&self, address: u32, at: usize) -> Option<&AtomicU32> {
        self.record(address).get(at)
    }

    fn load(&self, address: u32, at: usize) -> u32 {
        self.word(address, at)
            .map_or_default(|word| word.load(Ordering::Relaxed))
    }

    /// The shelf slot numbered `slot`.
    fn slot(&self, slot: u32) -> Option<&Slot> {
        self.values.get(usize::try_from(slot).ok()?)
    }

    /// Sets the next slot to `values`, one commit's values one after another, which the versions
    /// written from them name by their offsets; answers its number, `NIL` for no bytes.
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
        if let Some(slot) = self.values.take(taken) {
            drop(slot.set(value));
        }
        cursor.slots += 1;
        u32::try_from(taken).unwrap_or(NIL)
    }

    /// Takes `words` fresh words of the arena; answers their address.
    fn take(&self, cursor: &mut Cursor, words: usize) -> u32 {
        if cursor.room - cursor.used >= words {
            let address = (cursor.chunk << OFFSET) | cursor.used;
            cursor.used += words;
            return u32::try_from(address).unwrap_or(NIL);
        }
        let room = words.max(CHUNK);
        let made = cursor.chunks;
        if let Some(slot) = self.chunks.take(made) {
            slot.get_or_init(|| (0..room).map(|_| AtomicU32::new(0)).collect());
        }
        cursor.chunks += 1;
        cursor.words += room;
        // The writer fills whichever chunk has more room left, so a record given a chunk of its
        // own leaves the chunk being filled to the records after it.
        if room - words >= cursor.room - cursor.used {
            cursor.chunk = made;
            cursor.used = words;
            cursor.room = room;
        }
        u32::try_from(made << OFFSET).unwrap_or(NIL)
    }

    /// Writes each of `words` into the words of `record` from `at`, in order.
    fn fill(record: &[AtomicU32], at: usize, words: impl Iterator<Item = u32>) {
        for (word, value) in record.get(at..).unwrap_or_default().iter().zip(words) {
            word.store(value, Ordering::Relaxed);
        }
    }

    /// `bytes` as words of four, the last padded with zeros, each read by `word`.
    fn words(bytes: &[u8], word: fn([u8; 4]) -> u32) -> impl Iterator<Item = u32> + '_ {
        let (whole, rest) = bytes.as_chunks::<4>();
        let last = (!rest.is_empty()).then(|| {
            let mut padded = [0u8; 4];
            padded[..rest.len()].copy_from_slice(rest);
            word(padded)
        });
        whole.iter().map(move |chunk| word(*chunk)).chain(last)
    }

    /// A node of `height` levels for `key` whose chain starts at `chain`, linked nowhere yet.
    fn node(&self, cursor: &mut Cursor, key: &[u8], height: usize, chain: u32) -> u32 {
        let address = self.take(cursor, NODE_LINKS + height + key.len().div_ceil(4));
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

    /// A version stamped `stamp` writing the value `value` places, or deleting, before `older`.
    fn version(&self, cursor: &mut Cursor, value: Option<Placed>, stamp: u64, older: u32) -> u32 {
        let address = self.take(cursor, VERSION_WORDS);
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

    /// A height drawn from `SplitMix64`: one level, and one more for each pair of trailing zero
    /// bits, so each level holds about a quarter of the one below.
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

    /// The node before `node` at the bottom level, as its back link reads.
    fn back(&self, node: u32) -> u32 {
        self.word(node, NODE_BACK)
            .map_or(NIL, |back| back.load(Ordering::Acquire))
    }

    fn link_back(&self, node: u32, to: u32) {
        if let Some(back) = self.word(node, NODE_BACK) {
            back.store(to, Ordering::Release);
        }
    }

    /// Up to eight bytes of a key as a big-endian word, zeros past them: words compare as the
    /// bytes do, and keys equal over their words by length, so a key compares eight bytes at a
    /// time.
    fn piece(bytes: &[u8]) -> u64 {
        let mut word = [0u8; 8];
        word[..bytes.len()].copy_from_slice(bytes);
        u64::from_be_bytes(word)
    }

    /// Node `node`'s key against `key`.
    fn compare(&self, node: u32, key: &[u8]) -> Order {
        Self::against(self.record(node), key)
    }

    /// The key of the node whose record is `record` against `key`, eight bytes at a time: two of
    /// its words, the second zero past its last, against whole pieces read straight from the key,
    /// only its last partial piece assembled.
    fn against(record: &[AtomicU32], key: &[u8]) -> Order {
        let shape = record
            .get(NODE_SHAPE)
            .map_or_default(|word| word.load(Ordering::Relaxed));
        let len = usize::try_from(shape >> 8).unwrap_or(0);
        let height = usize::try_from(shape & 0xff).unwrap_or(0);
        let words = record
            .get(NODE_LINKS + height..NODE_LINKS + height + len.div_ceil(4))
            .unwrap_or_default();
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

    /// The last node whose key is less than `key`, or at most it with `inclusive`, the head when
    /// none is; the node after it as the search read it, the first past it in that order but
    /// for one the writer links between them afterwards.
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

    /// The last node before `key` at every level, the node after it at the bottom, and whether it
    /// lies past the finger's next: then the search climbs from the last mark `key` passed, or the
    /// finger, to the lowest level standing before `key` with nothing between, and descends, so it
    /// costs the distance from a key the pass before or this one wrote, not the memtable's size.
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

    /// Writes `key`'s newest version, stamped `stamp`, which is later than every stamp it holds:
    /// `None` deletes the key. Only the one writer calls it.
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
        let node = self.node(&mut cursor, key, height, version);
        if height > self.top.load(Ordering::Relaxed) {
            self.top.store(height, Ordering::Relaxed);
        }
        self.link_back(node, preds[0]);
        for (level, pred) in preds.iter_mut().enumerate().take(height) {
            self.link(node, level, self.next(*pred, level));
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

    /// Node `node`'s newest version stamped at or before `stamp`.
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

    /// `key`'s version a reader at `stamp` sees: its newest stamped at or before it.
    pub(crate) fn get(&self, key: &[u8], stamp: u64) -> Option<Spot> {
        let (_, node) = self.search(key, false);
        if node == NIL || self.compare(node, key) != Order::Equal {
            return None;
        }
        self.at(node, stamp)
    }

    /// The version at `spot`: its stamp, and whether it writes a value rather than deleting.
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

    /// The value at `spot`, borrowed from its shelf; a deletion's is empty.
    pub(crate) fn value(&self, spot: Spot) -> &[u8] {
        let at = usize::try_from(self.load(spot.0, VERSION_AT)).unwrap_or(usize::MAX);
        self.slot(self.load(spot.0, VERSION_VALUE))
            .and_then(OnceLock::get)
            .and_then(|shelf| shelf.get(at..at.saturating_add(self.value_len(spot))))
            .unwrap_or_default()
    }

    /// The bytes of the value at `spot`.
    pub(crate) fn value_len(&self, spot: Spot) -> usize {
        usize::try_from(self.load(spot.0, VERSION_SHAPE) & !WRITE).unwrap_or(0)
    }

    fn key(&self, node: u32, out: &mut Vec<u8>) {
        Self::spell(self.record(node), out);
    }

    /// Appends the key of the node whose record is `record` to `out`, each whole word one
    /// fixed-width store rather than a copy, then the last word's bytes past them.
    fn spell(record: &[AtomicU32], out: &mut Vec<u8>) {
        let shape = record
            .get(NODE_SHAPE)
            .map_or_default(|word| word.load(Ordering::Relaxed));
        let len = usize::try_from(shape >> 8).unwrap_or(0);
        let height = usize::try_from(shape & 0xff).unwrap_or(0);
        let words = record
            .get(NODE_LINKS + height..NODE_LINKS + height + len.div_ceil(4))
            .unwrap_or_default();
        out.reserve(len);
        let whole = len / 4;
        for word in words.get(..whole).unwrap_or_default() {
            out.extend_from_slice(&word.load(Ordering::Relaxed).to_be_bytes());
        }
        if let Some(word) = words.get(whole) {
            out.extend_from_slice(&word.load(Ordering::Relaxed).to_be_bytes()[..len % 4]);
        }
    }

    /// Hands `visit` each key's newest version in key order. What a sort reads: each node's and
    /// each version's words found once.
    pub(crate) fn newest(&self, visit: &mut Newest<'_>) -> Result<(), Error> {
        let load = |record: &[AtomicU32], at: usize| {
            record
                .get(at)
                .map_or_default(|word| word.load(Ordering::Relaxed))
        };
        let mut key = Vec::new();
        let mut node = self.next(HEAD, 0);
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
                visit(&key, stamp, value)?;
            }
            node = record
                .get(NODE_LINKS)
                .map_or(NIL, |link| link.load(Ordering::Acquire));
        }
        Ok(())
    }

    /// The last node, or the head when there is none.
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

    /// The version at or before `stamp` of each key the bounds admit, in key order or its
    /// reverse. A step costs one link either way.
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

    /// The work a fold of its newest versions stands for: each key, value and nine bytes, as
    /// [`crate::segment::Segment::work`] counts them.
    pub(crate) fn work(&self) -> u64 {
        self.work.load(Ordering::Relaxed)
    }

    pub(crate) fn deleted(&self) -> u64 {
        self.deleted.load(Ordering::Relaxed)
    }

    pub(crate) fn deleted_work(&self) -> u64 {
        self.deleted_work.load(Ordering::Relaxed)
    }

    /// Keys it holds a version of, deletions among them.
    pub(crate) fn len(&self) -> usize {
        self.len.load(Ordering::Relaxed)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The bytes it holds as filled so far: its arena's records, its value slots and its values.
    pub(crate) fn held(&self) -> usize {
        let cursor = self.writer();
        let filled = cursor.words - (cursor.room - cursor.used);
        filled * size_of::<AtomicU32>() + cursor.slots * size_of::<Slot>() + cursor.shelved
    }

    /// The bytes it holds, its arena's chunks and value shelves as made and every value, then as
    /// filled so far, for the bench's resident count.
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

    /// The bytes of every value it holds, for the bench's resident count.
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

    /// The keys it holds and their versions, for the bench's count of records a write makes.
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

/// A memtable's versions a reader at `stamp` sees within bounds, in one direction: each key with
/// its version.
pub(crate) struct Entries<'a> {
    memtable: &'a Memtable,
    /// The next node to take, `NIL` once the walk ends.
    node: u32,
    lower: Bound<&'a [u8]>,
    upper: Bound<&'a [u8]>,
    descending: bool,
    stamp: u64,
}

impl Entries<'_> {
    /// Appends the next key to `out` and answers its version, or leaves `out` as it was once
    /// the walk ends, so a caller copies every key into one buffer it reuses.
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
