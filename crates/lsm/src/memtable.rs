//! One log generation's writes and deletions, every version of each key, readable by any thread
//! while one writer adds to it (the `LevelDB` memtable contract: the writer is serialized outside,
//! readers take no lock and need only the memtable to outlive their read).
//!
//! A skip list holds one node per key, ordered by key, and each node a chain of the key's
//! versions, newest first, each stamped with its operation's place in commit order: a reader at a
//! snapshot takes, of each key, the first version stamped at or before it, and never sees a later
//! commit's. A key's newest version is its chain's head, so a read of what was just written
//! costs the search and one step, however often the key was rewritten. Range deletions are kept
//! beside it by the engine's version, since they are rare.
//!
//! Nodes, links, keys and versions with their values lie in an arena of word chunks that are made
//! once and never move, every word an atomic. The writer fills a record's words with relaxed
//! stores and publishes it by a release store of the link or chain head that reaches it; a
//! reader's acquire load of that word sees everything written before. So nothing here is
//! `unsafe`, and a key costs its bytes rounded up to words and two words beside its links, about
//! one and a third, and a version its value so rounded and three words.

use std::cmp::Ordering as Order;
use std::ops::Bound;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use crate::Error;

/// Words an arena chunk is made with, unless a record needs more: it then gets a chunk of its
/// own. A chunk never grows, so each full chunk leaves less than one record unused.
const CHUNK: usize = 8 * 1024;
/// Chunks a directory holds, and directories a memtable may make: 65,536 chunks, past what
/// twice a backlog holds.
const SPAN: usize = 256;
/// Levels of the skip list. A node reaches each level above its first with probability one in
/// four, so the top level is about `log4` of the keys and 16 index any memtable addressable.
const LEVELS: usize = 16;
/// The address that names no record.
const NIL: u64 = u64::MAX;
/// The head node, the arena's first record: before every key, at every level.
const HEAD: u64 = 0;

/// A node's words: its key's length and its height, its chain's head, then one link a level and
/// its key.
const NODE_SHAPE: usize = 0;
const NODE_CHAIN: usize = 1;
const NODE_LINKS: usize = 2;
/// A version's words: its stamp, its value's length and whether it writes, the next older
/// version, then its value.
const VERSION_STAMP: usize = 0;
const VERSION_SHAPE: usize = 1;
const VERSION_OLDER: usize = 2;
const VERSION_VALUE: usize = 3;

const WRITE: u64 = 1 << 32;

type Directory = Box<[OnceLock<Box<[AtomicU64]>>]>;

/// What a walk hands each key and its version to: whether to go on.
pub(crate) type Walk<'a> = dyn FnMut(&[u8], Spot) -> Result<bool, Error> + 'a;

/// What the writer alone keeps: the chunk being filled and its free words, the chunks made, the
/// generator that draws heights, and its finger: at each level, the last node before or at the key
/// written last, so a write near it, as a sorted commit's next key is, starts its search there.
struct Cursor {
    chunk: usize,
    used: usize,
    room: usize,
    chunks: usize,
    seed: u64,
    finger: [u64; LEVELS],
}

pub(crate) struct Memtable {
    chunks: Box<[OnceLock<Directory>]>,
    /// Levels some node reaches: a search starts at the highest.
    top: AtomicUsize,
    /// Keys it holds a version of, deletions among them.
    len: AtomicUsize,
    cursor: Mutex<Cursor>,
}

impl Default for Memtable {
    fn default() -> Self {
        let memtable = Self {
            chunks: (0..SPAN).map(|_| OnceLock::new()).collect(),
            top: AtomicUsize::new(1),
            len: AtomicUsize::new(0),
            cursor: Mutex::new(Cursor {
                chunk: 0,
                used: 0,
                room: 0,
                chunks: 0,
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
pub(crate) struct Spot(u64);

impl Memtable {
    fn writer(&self) -> MutexGuard<'_, Cursor> {
        self.cursor.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn chunk(&self, chunk: usize) -> Option<&[AtomicU64]> {
        Some(
            self.chunks
                .get(chunk / SPAN)?
                .get()?
                .get(chunk % SPAN)?
                .get()?,
        )
    }

    /// The words from the record at `address` to its chunk's end.
    fn record(&self, address: u64) -> &[AtomicU64] {
        let chunk = usize::try_from(address >> 32).unwrap_or(usize::MAX);
        let word = usize::try_from(address & u64::from(u32::MAX)).unwrap_or(usize::MAX);
        self.chunk(chunk)
            .and_then(|chunk| chunk.get(word..))
            .unwrap_or_default()
    }

    /// The word `at` words into the record at `address`.
    fn word(&self, address: u64, at: usize) -> Option<&AtomicU64> {
        self.record(address).get(at)
    }

    fn load(&self, address: u64, at: usize) -> u64 {
        self.word(address, at)
            .map_or(0, |word| word.load(Ordering::Relaxed))
    }

    /// Takes `words` fresh words of the arena; answers their address.
    fn take(&self, cursor: &mut Cursor, words: usize) -> u64 {
        if cursor.room - cursor.used >= words {
            let address = ((cursor.chunk as u64) << 32) | cursor.used as u64;
            cursor.used += words;
            return address;
        }
        let room = words.max(CHUNK);
        let made = cursor.chunks;
        if let Some(directory) = self.chunks.get(made / SPAN) {
            let slot = directory
                .get_or_init(|| (0..SPAN).map(|_| OnceLock::new()).collect())
                .get(made % SPAN);
            if let Some(slot) = slot {
                slot.get_or_init(|| (0..room).map(|_| AtomicU64::new(0)).collect());
            }
        }
        cursor.chunks += 1;
        // The writer fills whichever chunk has more room left, so a record given a chunk of its
        // own leaves the chunk being filled to the records after it.
        if room - words >= cursor.room - cursor.used {
            cursor.chunk = made;
            cursor.used = words;
            cursor.room = room;
        }
        (made as u64) << 32
    }

    /// Writes each of `words` into the words of `record` from `at`, in order.
    fn fill(record: &[AtomicU64], at: usize, words: impl Iterator<Item = u64>) {
        for (word, value) in record.get(at..).unwrap_or_default().iter().zip(words) {
            word.store(value, Ordering::Relaxed);
        }
    }

    /// `bytes` as words of eight, the last padded with zeros, each read by `word`.
    fn words(bytes: &[u8], word: fn([u8; 8]) -> u64) -> impl Iterator<Item = u64> + '_ {
        let (whole, rest) = bytes.as_chunks::<8>();
        let last = (!rest.is_empty()).then(|| {
            let mut padded = [0u8; 8];
            padded[..rest.len()].copy_from_slice(rest);
            word(padded)
        });
        whole.iter().map(move |chunk| word(*chunk)).chain(last)
    }

    /// Appends the `len` bytes held from word `at` of the record at `address` to `out`.
    fn copy(&self, address: u64, at: usize, len: usize, out: &mut Vec<u8>) {
        out.reserve(len);
        let words = self.record(address).get(at..).unwrap_or_default();
        let whole = words.get(..len / 8).unwrap_or_default();
        for word in whole {
            out.extend_from_slice(&word.load(Ordering::Relaxed).to_le_bytes());
        }
        if let Some(last) = words.get(len / 8).filter(|_| !len.is_multiple_of(8)) {
            out.extend_from_slice(&last.load(Ordering::Relaxed).to_le_bytes()[..len % 8]);
        }
    }

    /// A node of `height` levels for `key` whose chain starts at `chain`, linked nowhere yet.
    fn node(&self, cursor: &mut Cursor, key: &[u8], height: usize, chain: u64) -> u64 {
        let address = self.take(cursor, NODE_LINKS + height + key.len().div_ceil(8));
        let record = self.record(address);
        let head = [((key.len() as u64) << 8) | height as u64, chain];
        Self::fill(record, NODE_SHAPE, head.into_iter());
        Self::fill(record, NODE_LINKS, std::iter::repeat_n(NIL, height));
        Self::fill(
            record,
            NODE_LINKS + height,
            Self::words(key, u64::from_be_bytes),
        );
        address
    }

    /// A version stamped `stamp` writing `value`, or deleting, before `older`.
    fn version(&self, cursor: &mut Cursor, value: Option<&[u8]>, stamp: u64, older: u64) -> u64 {
        let bytes = value.unwrap_or_default();
        let address = self.take(cursor, VERSION_VALUE + bytes.len().div_ceil(8));
        let record = self.record(address);
        let shape = bytes.len() as u64 | if value.is_some() { WRITE } else { 0 };
        Self::fill(record, VERSION_STAMP, [stamp, shape, older].into_iter());
        Self::fill(
            record,
            VERSION_VALUE,
            Self::words(bytes, u64::from_le_bytes),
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

    fn shape(&self, node: u64) -> (usize, usize) {
        let shape = self.load(node, NODE_SHAPE);
        (
            usize::try_from(shape >> 8).unwrap_or(0),
            usize::try_from(shape & 0xff).unwrap_or(0),
        )
    }

    fn next(&self, node: u64, level: usize) -> u64 {
        self.word(node, NODE_LINKS + level)
            .map_or(NIL, |link| link.load(Ordering::Acquire))
    }

    fn link(&self, node: u64, level: usize, to: u64) {
        if let Some(link) = self.word(node, NODE_LINKS + level) {
            link.store(to, Ordering::Release);
        }
    }

    /// Up to eight bytes of a key as a big-endian word, zeros past them: words compare as the
    /// bytes do, and keys equal over their words by length, so a key compares a word at a time.
    fn piece(bytes: &[u8]) -> u64 {
        let mut word = [0u8; 8];
        word[..bytes.len()].copy_from_slice(bytes);
        u64::from_be_bytes(word)
    }

    /// Node `node`'s key against `key`.
    fn compare(&self, node: u64, key: &[u8]) -> Order {
        let record = self.record(node);
        let shape = record
            .get(NODE_SHAPE)
            .map_or(0, |word| word.load(Ordering::Relaxed));
        let len = usize::try_from(shape >> 8).unwrap_or(0);
        let height = usize::try_from(shape & 0xff).unwrap_or(0);
        let words = record
            .get(NODE_LINKS + height..NODE_LINKS + height + len.div_ceil(8))
            .unwrap_or_default();
        for (word, piece) in words.iter().zip(key.chunks(8)) {
            match word.load(Ordering::Relaxed).cmp(&Self::piece(piece)) {
                Order::Equal => {}
                other => return other,
            }
        }
        len.cmp(&key.len())
    }

    /// The last node whose key is less than `key`, or at most it with `inclusive`, the head when
    /// none is; the node after it as the search read it, the first past it in that order but
    /// for one the writer links between them afterwards.
    fn search(&self, key: &[u8], inclusive: bool) -> (u64, u64) {
        let mut node = HEAD;
        let mut after = NIL;
        for level in (0..self.top.load(Ordering::Relaxed)).rev() {
            loop {
                after = self.next(node, level);
                let past = after == NIL
                    || match self.compare(after, key) {
                        Order::Less => false,
                        Order::Equal => !inclusive,
                        Order::Greater => true,
                    };
                if past {
                    break;
                }
                node = after;
            }
        }
        (node, after)
    }

    /// The last node before `key` at every level, found from the writer's finger: from the
    /// lowest level where the finger still stands before `key` with nothing between, which
    /// holds at every level above it too, so the search descends from there and costs the
    /// distance from the key written last, not the memtable's size. Answers the node after the
    /// found one at the bottom level.
    fn seek(&self, key: &[u8], preds: &mut [u64; LEVELS]) -> u64 {
        let top = self.top.load(Ordering::Relaxed);
        let before = |node: u64| node == HEAD || self.compare(node, key) == Order::Less;
        let mut level = top;
        let mut node = HEAD;
        for (at, &pred) in preds.iter().enumerate().take(top) {
            let next = self.next(pred, at);
            if before(pred) && (next == NIL || self.compare(next, key) != Order::Less) {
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
        after
    }

    /// Writes `key`'s newest version, stamped `stamp`, which is later than every stamp it holds:
    /// `None` deletes the key. Only the one writer calls it.
    pub(crate) fn write(&self, key: &[u8], value: Option<&[u8]>, stamp: u64) {
        let mut cursor = self.writer();
        let mut preds = cursor.finger;
        let after = self.seek(key, &mut preds);
        if after != NIL && self.compare(after, key) == Order::Equal {
            let older = self.load(after, NODE_CHAIN);
            let version = self.version(&mut cursor, value, stamp, older);
            if let Some(chain) = self.word(after, NODE_CHAIN) {
                chain.store(version, Ordering::Release);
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
        for (level, pred) in preds.iter_mut().enumerate().take(height) {
            self.link(node, level, self.next(*pred, level));
            self.link(*pred, level, node);
            *pred = node;
        }
        cursor.finger = preds;
        self.len.fetch_add(1, Ordering::Relaxed);
    }

    /// Node `node`'s newest version stamped at or before `stamp`.
    fn at(&self, node: u64, stamp: u64) -> Option<Spot> {
        let mut version = self
            .word(node, NODE_CHAIN)
            .map_or(NIL, |chain| chain.load(Ordering::Acquire));
        while version != NIL {
            if self.load(version, VERSION_STAMP) <= stamp {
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
            self.load(spot.0, VERSION_STAMP),
            self.load(spot.0, VERSION_SHAPE) & WRITE != 0,
        )
    }

    /// Appends the value at `spot` to `out`; a deletion appends nothing.
    pub(crate) fn value(&self, spot: Spot, out: &mut Vec<u8>) {
        self.copy(spot.0, VERSION_VALUE, self.value_len(spot), out);
    }

    /// The bytes of the value at `spot`.
    pub(crate) fn value_len(&self, spot: Spot) -> usize {
        usize::try_from(self.load(spot.0, VERSION_SHAPE) & u64::from(u32::MAX)).unwrap_or(0)
    }

    fn key(&self, node: u64, out: &mut Vec<u8>) {
        let (len, height) = self.shape(node);
        out.reserve(len);
        let words = self
            .record(node)
            .get(NODE_LINKS + height..)
            .unwrap_or_default();
        let mut left = len;
        for word in words {
            if left == 0 {
                break;
            }
            let take = left.min(8);
            out.extend_from_slice(&word.load(Ordering::Relaxed).to_be_bytes()[..take]);
            left -= take;
        }
    }

    /// The last node, or the head when there is none.
    fn last(&self) -> u64 {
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
    /// reverse. A step ascending costs one link; descending, a search.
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

    /// Each key past `lower` (every key with `None`), ascending, with its newest version at or
    /// before `stamp`, until `visit` answers false: the key is read into one buffer the walk
    /// reuses, so a walk allocates nothing per key.
    pub(crate) fn walk(
        &self,
        lower: Option<&[u8]>,
        stamp: u64,
        visit: &mut Walk<'_>,
    ) -> Result<(), Error> {
        let mut node = match lower {
            Some(lower) => self.search(lower, true).1,
            None => self.next(HEAD, 0),
        };
        let mut key = Vec::new();
        while node != NIL {
            key.clear();
            self.key(node, &mut key);
            if let Some(spot) = self.at(node, stamp) {
                if !visit(&key, spot)? {
                    return Ok(());
                }
            }
            node = self.next(node, 0);
        }
        Ok(())
    }

    /// Keys it holds a version of, deletions among them.
    pub(crate) fn len(&self) -> usize {
        self.len.load(Ordering::Relaxed)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A memtable's versions a reader at `stamp` sees within bounds, in one direction: each key with
/// its version.
pub(crate) struct Entries<'a> {
    memtable: &'a Memtable,
    /// The next node to take, `NIL` once the walk ends.
    node: u64,
    lower: Bound<&'a [u8]>,
    upper: Bound<&'a [u8]>,
    descending: bool,
    stamp: u64,
}

impl Iterator for Entries<'_> {
    type Item = (Vec<u8>, Spot);

    fn next(&mut self) -> Option<Self::Item> {
        let memtable = self.memtable;
        loop {
            let node = self.node;
            if node == NIL {
                return None;
            }
            let mut key = Vec::new();
            memtable.key(node, &mut key);
            let within = if self.descending {
                match self.lower {
                    Bound::Included(lower) => key.as_slice() >= lower,
                    Bound::Excluded(lower) => key.as_slice() > lower,
                    Bound::Unbounded => true,
                }
            } else {
                match self.upper {
                    Bound::Included(upper) => key.as_slice() <= upper,
                    Bound::Excluded(upper) => key.as_slice() < upper,
                    Bound::Unbounded => true,
                }
            };
            if !within {
                self.node = NIL;
                return None;
            }
            self.node = if self.descending {
                let prior = memtable.search(&key, false).0;
                if prior == HEAD {
                    NIL
                } else {
                    prior
                }
            } else {
                memtable.next(node, 0)
            };
            if let Some(spot) = memtable.at(node, self.stamp) {
                return Some((key, spot));
            }
        }
    }
}
