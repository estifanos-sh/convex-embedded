//! One log generation's newest write or deletion of each key, in key order, and its range
//! deletions. The keys and the values it holds lie end to end in an arena of chunks that never
//! move, and the order is a skip list whose nodes name them by offset into it: an entry costs
//! its bytes and a node of 32 bytes with about one and a third 4-byte links, and no allocation
//! of its own.

use std::ops::Bound;

use crate::frame::{length, Place};
use crate::pages::Pages;
use crate::range::Ranges;

/// Bytes an arena chunk is made with. A chunk never grows past what it was made with, so the
/// bytes it holds never move: an entry that does not fit the last chunk's room starts the next,
/// and one longer than a chunk gets a chunk of its own, so each full chunk leaves less than one
/// entry unused.
const CHUNK: usize = 64 * 1024;
/// Levels of the skip list. A node reaches each level above its first with probability one in
/// four, so the top level is about `log4` of the entries and 16 index any memtable addressable.
const LEVELS: usize = 16;
/// The link that names no node.
const NIL: u32 = u32::MAX;
/// The head node: before every key, at every level.
const HEAD: u32 = 0;

/// What a node holds for its key.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Kind {
    Deleted,
    /// The value is in the arena at `value`.
    Value,
    /// The value is in the log at `value`.
    Logged,
}

#[derive(Clone, Copy)]
struct Node {
    /// Where its key lies in the arena.
    key: u64,
    /// Where its value lies: in the arena or in the log, as `kind` says.
    value: u64,
    key_len: u32,
    value_len: u32,
    /// Its first link in `links`, one a level from the first.
    tower: u32,
    kind: Kind,
}

const _: () = assert!(std::mem::size_of::<Node>() == 32);

/// What the memtable holds for a key it writes.
#[derive(Clone, Copy)]
pub(crate) enum Held<'a> {
    Value(&'a [u8]),
    At(Place),
}

/// The arena: chunks of key and value bytes, each made at its size and never grown past it. An
/// address is a chunk's number in its high half and an offset into it in its low half.
#[derive(Default)]
struct Arena {
    chunks: Vec<Vec<u8>>,
}

impl Arena {
    /// Appends `first` then `second` together, in one chunk, and answers where they start.
    fn push(&mut self, first: &[u8], second: &[u8]) -> u64 {
        let need = first.len() + second.len();
        let fits = self
            .chunks
            .last()
            .is_some_and(|chunk| chunk.capacity() - chunk.len() >= need);
        if !fits {
            self.chunks.push(Vec::with_capacity(need.max(CHUNK)));
        }
        let number = self.chunks.len() - 1;
        let chunk = &mut self.chunks[number];
        let offset = chunk.len();
        chunk.extend_from_slice(first);
        chunk.extend_from_slice(second);
        ((number as u64) << 32) | offset as u64
    }

    fn get(&self, at: u64, len: u32) -> &[u8] {
        let (number, offset) = Self::split(at);
        &self.chunks[number][offset..offset + len as usize]
    }

    fn get_mut(&mut self, at: u64, len: u32) -> &mut [u8] {
        let (number, offset) = Self::split(at);
        &mut self.chunks[number][offset..offset + len as usize]
    }

    fn split(at: u64) -> (usize, usize) {
        let number = usize::try_from(at >> 32).unwrap_or(usize::MAX);
        let offset = usize::try_from(at & u64::from(u32::MAX)).unwrap_or(usize::MAX);
        (number, offset)
    }
}

pub(crate) struct Memtable {
    arena: Arena,
    nodes: Pages<Node>,
    links: Pages<u32>,
    /// Levels some node reaches: a search starts at the highest.
    top: usize,
    /// Nodes linked at level 0, the head aside.
    len: usize,
    /// The state of the generator that draws heights: a fixed sequence, so a memtable's shape is
    /// a function of its writes.
    seed: u64,
    pub(crate) ranges: Ranges,
}

impl Default for Memtable {
    fn default() -> Self {
        let mut memtable = Self {
            arena: Arena::default(),
            nodes: Pages::default(),
            links: Pages::default(),
            top: 1,
            len: 0,
            seed: 0,
            ranges: Ranges::default(),
        };
        memtable.node(0, 0, LEVELS);
        memtable
    }
}

impl Memtable {
    /// Adds a node of `height` levels for the key at `key`, linked nowhere yet.
    fn node(&mut self, key: u64, key_len: u32, height: usize) -> u32 {
        let id = Self::id(self.nodes.len());
        let tower = Self::id(self.links.len());
        for _ in 0..height {
            self.links.push(NIL);
        }
        self.nodes.push(Node {
            key,
            value: 0,
            key_len,
            value_len: 0,
            tower,
            kind: Kind::Deleted,
        });
        id
    }

    /// A node or link number: `u32::MAX` nodes would take 128 GiB of nodes alone, so no
    /// memtable reaches it.
    fn id(at: usize) -> u32 {
        u32::try_from(at).unwrap_or(NIL)
    }

    /// A height drawn from `SplitMix64`: one level, and one more for each pair of trailing zero
    /// bits, so each level holds about a quarter of the one below.
    fn height(&mut self) -> usize {
        self.seed = self.seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut drawn = self.seed;
        drawn = (drawn ^ (drawn >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        drawn = (drawn ^ (drawn >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        drawn ^= drawn >> 31;
        (1 + drawn.trailing_zeros() as usize / 2).min(LEVELS)
    }

    fn key(&self, node: u32) -> &[u8] {
        let node = &self.nodes[node as usize];
        self.arena.get(node.key, node.key_len)
    }

    fn next(&self, node: u32, level: usize) -> u32 {
        self.links[self.nodes[node as usize].tower as usize + level]
    }

    fn link(&mut self, node: u32, level: usize, to: u32) {
        let at = self.nodes[node as usize].tower as usize + level;
        self.links[at] = to;
    }

    /// The last node whose key is below `key`, or at most `key` when `or_equal`; the head when
    /// none is. With `preds`, the same at every level.
    fn below(&self, key: &[u8], or_equal: bool, mut preds: Option<&mut [u32; LEVELS]>) -> u32 {
        let mut node = HEAD;
        for level in (0..self.top).rev() {
            loop {
                let next = self.next(node, level);
                if next == NIL {
                    break;
                }
                let held = self.key(next);
                if held < key || (or_equal && held == key) {
                    node = next;
                } else {
                    break;
                }
            }
            if let Some(preds) = preds.as_deref_mut() {
                preds[level] = node;
            }
        }
        node
    }

    /// The node holding `key`, if any does.
    fn find(&self, key: &[u8]) -> Option<u32> {
        let next = self.next(self.below(key, false, None), 0);
        (next != NIL && self.key(next) == key).then_some(next)
    }

    /// What node `node` holds: its value, or `None` for a deletion.
    fn held(&self, node: u32) -> Option<Held<'_>> {
        let node = &self.nodes[node as usize];
        match node.kind {
            Kind::Deleted => None,
            Kind::Value => Some(Held::Value(self.arena.get(node.value, node.value_len))),
            Kind::Logged => Some(Held::At(Place {
                at: node.value,
                len: node.value_len,
            })),
        }
    }

    /// Writes `key`'s newest value: `None` deletes it. A value the node already holds in the
    /// arena is overwritten in place when the new one fits there; any other takes new arena
    /// bytes, and the old ones stay until the memtable goes, bounded by the log that wrote them.
    pub(crate) fn write(&mut self, key: &[u8], value: Option<Held<'_>>) {
        let mut preds = [HEAD; LEVELS];
        let before = self.below(key, false, Some(&mut preds));
        let next = self.next(before, 0);
        let node = if next != NIL && self.key(next) == key {
            next
        } else {
            let inline = match &value {
                Some(Held::Value(bytes)) => *bytes,
                _ => &[],
            };
            let at = self.arena.push(key, inline);
            let key_len = length(key.len());
            let height = self.height();
            let node = self.node(at, key_len, height);
            if height > self.top {
                self.top = height;
            }
            for (level, pred) in preds.iter().enumerate().take(height) {
                let after = self.next(*pred, level);
                self.link(node, level, after);
                self.link(*pred, level, node);
            }
            self.len += 1;
            let held = &mut self.nodes[node as usize];
            if let Some(Held::Value(bytes)) = value {
                held.kind = Kind::Value;
                held.value = at + u64::from(key_len);
                held.value_len = length(bytes.len());
            }
            if let Some(Held::At(place)) = value {
                held.kind = Kind::Logged;
                held.value = place.at;
                held.value_len = place.len;
            }
            return;
        };
        let held = self.nodes[node as usize];
        let (kind, at, len) = match value {
            None => (Kind::Deleted, 0, 0),
            Some(Held::At(place)) => (Kind::Logged, place.at, place.len),
            Some(Held::Value(bytes)) => {
                let len = length(bytes.len());
                if held.kind == Kind::Value && len <= held.value_len {
                    self.arena.get_mut(held.value, len).copy_from_slice(bytes);
                    (Kind::Value, held.value, len)
                } else {
                    (Kind::Value, self.arena.push(bytes, &[]), len)
                }
            }
        };
        let held = &mut self.nodes[node as usize];
        held.kind = kind;
        held.value = at;
        held.value_len = len;
    }

    /// Deletes every key in `[lower, upper)`: unlinks the nodes there and records the range.
    pub(crate) fn delete_range(&mut self, lower: &[u8], upper: &[u8]) {
        if lower >= upper {
            return;
        }
        let mut preds = [HEAD; LEVELS];
        self.below(lower, false, Some(&mut preds));
        for (level, &pred) in preds.iter().enumerate().take(self.top) {
            let mut next = self.next(pred, level);
            while next != NIL && self.key(next) < upper {
                next = self.next(next, level);
                if level == 0 {
                    self.len -= 1;
                }
            }
            self.link(pred, level, next);
        }
        self.ranges.insert(lower.into(), upper.into());
    }

    /// What the memtable holds for `key`: `Some(None)` when it deletes it, `None` when it says
    /// nothing.
    #[expect(
        clippy::option_option,
        reason = "a memtable that deletes a key and one that says nothing of it differ"
    )]
    pub(crate) fn get(&self, key: &[u8]) -> Option<Option<Held<'_>>> {
        if let Some(node) = self.find(key) {
            return Some(self.held(node));
        }
        self.ranges.covers(key).then_some(None)
    }

    /// The first entry at or past `key`.
    pub(crate) fn seek(&self, key: &[u8]) -> Option<Spot> {
        Self::spot(self.next(self.below(key, false, None), 0))
    }

    /// The entry after `spot`.
    pub(crate) fn after(&self, spot: Spot) -> Option<Spot> {
        Self::spot(self.next(spot.0, 0))
    }

    /// The key and what the memtable holds for it at `spot`.
    pub(crate) fn entry(&self, spot: Spot) -> (&[u8], Option<Held<'_>>) {
        (self.key(spot.0), self.held(spot.0))
    }

    fn spot(node: u32) -> Option<Spot> {
        (node != NIL && node != HEAD).then_some(Spot(node))
    }

    /// The entries within the bounds, ascending or descending. A descending step searches for
    /// the entry before, so it costs a logarithm of the entries.
    pub(crate) fn range<'a>(
        &'a self,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
    ) -> Entries<'a> {
        let next = if descending {
            match upper {
                Bound::Included(key) => self.below(key, true, None),
                Bound::Excluded(key) => self.below(key, false, None),
                Bound::Unbounded => self.last(),
            }
        } else {
            match lower {
                Bound::Included(key) => self.next(self.below(key, false, None), 0),
                Bound::Excluded(key) => self.next(self.below(key, true, None), 0),
                Bound::Unbounded => self.next(HEAD, 0),
            }
        };
        Entries {
            memtable: self,
            next: Self::spot(next),
            lower,
            upper,
            descending,
        }
    }

    /// The last node, or the head when there is none.
    fn last(&self) -> u32 {
        let mut node = HEAD;
        for level in (0..self.top).rev() {
            while self.next(node, level) != NIL {
                node = self.next(node, level);
            }
        }
        node
    }

    /// Entries it holds, deletions among them.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0 && self.ranges.is_empty()
    }
}

/// An entry's place in a memtable, valid while the memtable is not written.
#[derive(Clone, Copy)]
pub(crate) struct Spot(u32);

/// A memtable's entries within bounds, in one direction.
pub(crate) struct Entries<'a> {
    memtable: &'a Memtable,
    next: Option<Spot>,
    lower: Bound<&'a [u8]>,
    upper: Bound<&'a [u8]>,
    descending: bool,
}

impl<'a> Iterator for Entries<'a> {
    type Item = (&'a [u8], Option<Held<'a>>);

    fn next(&mut self) -> Option<Self::Item> {
        let spot = self.next?;
        let memtable = self.memtable;
        let key = memtable.key(spot.0);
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
            self.next = None;
            return None;
        }
        self.next = if self.descending {
            Memtable::spot(memtable.below(key, false, None))
        } else {
            memtable.after(spot)
        };
        Some((key, memtable.held(spot.0)))
    }
}
