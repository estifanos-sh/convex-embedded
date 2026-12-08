//! A transaction's writes and deletions over the engine (docs/spec/storage/segments.md, Staged).
//!
//! Its keys and values lie end to end in one buffer, and its keys are nodes of one vector: a
//! treap ordered by key (Seidel and Aragon, "Randomized Search Trees", Algorithmica 16, 1996),
//! each node also linked to its neighbours in key order, so a scan steps from one entry to the
//! next by one link and a commit reads them in order without a walk of the tree. A node's
//! priority is a bijective hash of its place in the vector (`SplitMix64`'s finalizer: Steele, Lea
//! and Flood, "Fast Splittable Pseudorandom Number Generators", OOPSLA 2014), so no two collide and
//! no order of keys a caller stages shapes the tree. A node a range deletion or a savepoint takes
//! out is unlinked and its slot left, so the buffers only grow until the commit empties them, and
//! the engine keeps them for its next transaction.

use std::cmp::Ordering;
use std::ops::Bound;

use crate::frame::{Item, Op};
use crate::range::{Bounds, Ranges};

const NIL: usize = usize::MAX;

/// docs/spec/storage/segments.md, Staged: the most room of each buffer an emptied layer keeps, a
/// page allocator's largest size class (`value::region`); a buffer past it would be a mapping of
/// its own, which keeping charges for good.
const KEPT: usize = 8 * 1024;

/// docs/spec/storage/segments.md, Staged: the room a buffer keeps for its next transaction, twice
/// what its last one filled, as a buffer doubling to fit it holds at most, within `KEPT` bytes.
const fn kept(filled: usize, each: usize) -> usize {
    let most = KEPT / each;
    if filled >= most / 2 { most } else { 2 * filled }
}

/// Where bytes lie in the layer's buffer.
type Span = (usize, usize);

/// What a layer holds for a key.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    Deleted,
    Written(Span),
}

#[derive(Clone, Copy)]
struct Node {
    key: Span,
    entry: Entry,
    left: usize,
    right: usize,
    prev: usize,
    next: usize,
    /// Whether the tree and the order reach it: a node taken out keeps its slot.
    linked: bool,
}

/// The treap over the layer's keys and the order beside it.
struct Tree {
    nodes: Vec<Node>,
    root: usize,
    first: usize,
    last: usize,
}

impl Default for Tree {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            root: NIL,
            first: NIL,
            last: NIL,
        }
    }
}

/// A node's priority: a bijection of its place, so a parent's is above its children's.
const fn priority(at: usize) -> u64 {
    let mut mixed = (at as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^ (mixed >> 31)
}

/// Which child of a node a link names, or the root.
#[derive(Clone, Copy)]
enum Link {
    Root,
    Left(usize),
    Right(usize),
}

impl Tree {
    fn key<'b>(&self, bytes: &'b [u8], at: usize) -> &'b [u8] {
        let (start, end) = self.nodes[at].key;
        &bytes[start..end]
    }

    /// The node linked under `key`, or its neighbours in key order, either `NIL`.
    fn find(&self, bytes: &[u8], key: &[u8]) -> Result<usize, (usize, usize)> {
        let (mut at, mut before, mut after) = (self.root, NIL, NIL);
        while at != NIL {
            match self.key(bytes, at).cmp(key) {
                Ordering::Equal => return Ok(at),
                Ordering::Greater => {
                    after = at;
                    at = self.nodes[at].left;
                }
                Ordering::Less => {
                    before = at;
                    at = self.nodes[at].right;
                }
            }
        }
        Err((before, after))
    }

    fn set(&mut self, link: Link, to: usize) {
        match link {
            Link::Root => self.root = to,
            Link::Left(at) => self.nodes[at].left = to,
            Link::Right(at) => self.nodes[at].right = to,
        }
    }

    /// Links node `at`, whose key `key` no linked node holds, between its neighbours `near`.
    fn link(&mut self, bytes: &[u8], at: usize, key: &[u8], (before, after): (usize, usize)) {
        let rank = priority(at);
        let (mut link, mut down) = (Link::Root, self.root);
        while down != NIL && priority(down) > rank {
            (link, down) = if key < self.key(bytes, down) {
                (Link::Left(down), self.nodes[down].left)
            } else {
                (Link::Right(down), self.nodes[down].right)
            };
        }
        let (left, right) = self.split(bytes, down, key);
        let node = &mut self.nodes[at];
        (node.left, node.right, node.prev, node.next) = (left, right, before, after);
        node.linked = true;
        self.set(link, at);
        match before {
            NIL => self.first = at,
            before => self.nodes[before].next = at,
        }
        match after {
            NIL => self.last = at,
            after => self.nodes[after].prev = at,
        }
    }

    /// Splits the subtree at `at` into its keys below `key` and those above it.
    fn split(&mut self, bytes: &[u8], mut at: usize, key: &[u8]) -> (usize, usize) {
        let (mut below, mut above) = (Link::Root, Link::Root);
        let (mut low, mut high) = (NIL, NIL);
        while at != NIL {
            if self.key(bytes, at) < key {
                match below {
                    Link::Root => low = at,
                    link => self.set(link, at),
                }
                below = Link::Right(at);
                at = self.nodes[at].right;
            } else {
                match above {
                    Link::Root => high = at,
                    link => self.set(link, at),
                }
                above = Link::Left(at);
                at = self.nodes[at].left;
            }
        }
        if !matches!(below, Link::Root) {
            self.set(below, NIL);
        }
        if !matches!(above, Link::Root) {
            self.set(above, NIL);
        }
        (low, high)
    }

    /// Takes node `at` out of the tree and the order; its slot stays.
    fn unlink(&mut self, bytes: &[u8], at: usize) {
        let key = self.key(bytes, at);
        let (mut link, mut down) = (Link::Root, self.root);
        while down != NIL && down != at {
            (link, down) = if key < self.key(bytes, down) {
                (Link::Left(down), self.nodes[down].left)
            } else {
                (Link::Right(down), self.nodes[down].right)
            };
        }
        if down != at {
            return;
        }
        let Node {
            left,
            right,
            prev,
            next,
            ..
        } = self.nodes[at];
        let joined = self.join(left, right);
        self.set(link, joined);
        match prev {
            NIL => self.first = next,
            prev => self.nodes[prev].next = next,
        }
        match next {
            NIL => self.last = prev,
            next => self.nodes[next].prev = prev,
        }
        self.nodes[at].linked = false;
    }

    /// One subtree of `low`'s keys and `high`'s, every one of `low`'s below every one of `high`'s.
    fn join(&mut self, mut low: usize, mut high: usize) -> usize {
        let (mut root, mut hole) = (NIL, Link::Root);
        loop {
            let (top, next) = match (low, high) {
                (NIL, rest) | (rest, NIL) => (rest, None),
                _ if priority(low) > priority(high) => {
                    let top = low;
                    low = self.nodes[top].right;
                    (top, Some(Link::Right(top)))
                }
                _ => {
                    let top = high;
                    high = self.nodes[top].left;
                    (top, Some(Link::Left(top)))
                }
            };
            match hole {
                Link::Root => root = top,
                link => self.set(link, top),
            }
            match next {
                Some(link) => hole = link,
                None => return root,
            }
        }
    }

    /// The first linked node within `lower`, ascending.
    fn first_from(&self, bytes: &[u8], lower: Bound<&[u8]>) -> usize {
        let (key, open) = match lower {
            Bound::Unbounded => return self.first,
            Bound::Included(key) => (key, false),
            Bound::Excluded(key) => (key, true),
        };
        let (mut at, mut found) = (self.root, NIL);
        while at != NIL {
            let order = self.key(bytes, at).cmp(key);
            if order == Ordering::Greater || (order == Ordering::Equal && !open) {
                found = at;
                at = self.nodes[at].left;
            } else {
                at = self.nodes[at].right;
            }
        }
        found
    }

    /// The last linked node within `upper`, descending.
    fn last_to(&self, bytes: &[u8], upper: Bound<&[u8]>) -> usize {
        let (key, open) = match upper {
            Bound::Unbounded => return self.last,
            Bound::Included(key) => (key, false),
            Bound::Excluded(key) => (key, true),
        };
        let (mut at, mut found) = (self.root, NIL);
        while at != NIL {
            let order = self.key(bytes, at).cmp(key);
            if order == Ordering::Less || (order == Ordering::Equal && !open) {
                found = at;
                at = self.nodes[at].right;
            } else {
                at = self.nodes[at].left;
            }
        }
        found
    }

    fn clear(&mut self) {
        self.nodes.clear();
        (self.root, self.first, self.last) = (NIL, NIL, NIL);
    }
}

/// A transaction's writes and deletions over the engine. Every point entry is newer than any of
/// the layer's ranges that covers it, since a range deletion takes out the points it covers.
#[derive(Default)]
pub(crate) struct Layer {
    /// Every key and value staged, end to end, and the range bounds the undo log names.
    bytes: Vec<u8>,
    tree: Tree,
    pub(crate) ranges: Ranges,
    /// docs/spec/storage/durability.md, Savepoint: what each write staged under an open savepoint
    /// replaced, newest last.
    undo: Vec<Undo>,
    /// Whether an open savepoint takes back by the undo log: one opened over an empty layer, under
    /// none that notes, takes back by clearing it, so the writes staged under it note nothing.
    noting: bool,
    /// The most entries the undo log held since the layer was last emptied.
    noted: usize,
}

/// docs/spec/storage/durability.md, Savepoint: where a transaction stood when it was opened.
#[derive(Debug, Clone, Copy)]
pub struct Savepoint {
    /// Where it begins in the undo log, or `None` when the layer was empty and no savepoint
    /// around it notes writes.
    at: Option<usize>,
    /// Whether the savepoint around it notes writes.
    noting: bool,
}

/// What a layer stages under a key.
pub(crate) enum Staged<'a> {
    Value(&'a [u8]),
    Deleted,
}

/// What one staged write replaced in its layer.
enum Undo {
    /// A key no node held linked: the node the write linked.
    Absent(usize),
    /// A node's entry before the write, or before a range deletion took it out.
    Point(usize, Entry),
    /// A range inserted from the bounds at `Span`, and the ranges it coalesced and took out.
    Range(Span, Vec<Bounds>),
}

impl Layer {
    pub(crate) fn write(&mut self, key: &[u8], value: &[u8]) {
        self.stage(key, Some(value));
    }

    pub(crate) fn delete(&mut self, key: &[u8]) {
        self.stage(key, None);
    }

    fn stage(&mut self, key: &[u8], value: Option<&[u8]>) {
        match self.tree.find(&self.bytes, key) {
            Ok(at) => {
                let held = self.tree.nodes[at].entry;
                let entry = match (value, held) {
                    (Some(value), Entry::Written(span)) if !self.noting => {
                        Entry::Written(self.overwrite(span, value))
                    }
                    (Some(value), _) => Entry::Written(self.append(value)),
                    (None, _) => Entry::Deleted,
                };
                self.tree.nodes[at].entry = entry;
                if self.noting {
                    self.undo.push(Undo::Point(at, held));
                }
            }
            Err(near) => {
                let entry = match value {
                    Some(value) => Entry::Written(self.append(value)),
                    None => Entry::Deleted,
                };
                self.link(key, entry, near);
            }
        }
    }

    /// Stages under `key` the value `encode` appends to the buffer, encoded where it lies rather
    /// than copied in, and answers it. `encode` only appends.
    pub(crate) fn write_with(&mut self, key: &[u8], encode: &mut dyn FnMut(&mut Vec<u8>)) -> &[u8] {
        let start = self.bytes.len();
        encode(&mut self.bytes);
        let (from, to) = match self.tree.find(&self.bytes, key) {
            Ok(at) => {
                let held = self.tree.nodes[at].entry;
                let span = match held {
                    Entry::Written(span) if !self.noting => self.settle(Some(span), start),
                    _ => self.settle(None, start),
                };
                self.tree.nodes[at].entry = Entry::Written(span);
                if self.noting {
                    self.undo.push(Undo::Point(at, held));
                }
                span
            }
            Err(near) => {
                let span = self.settle(None, start);
                self.link(key, Entry::Written(span), near);
                span
            }
        };
        &self.bytes[from..to]
    }

    /// Where the value encoded from `start` to the buffer's end lies: over `held`, a value no undo
    /// log names, where it fits or ends the buffer before it, as [`Self::overwrite`] places one
    /// copied in.
    fn settle(&mut self, held: Option<Span>, start: usize) -> Span {
        let end = self.bytes.len();
        let length = end - start;
        if length == 0 {
            return (0, 0);
        }
        match held {
            Some((from, to)) if to == start || length <= to - from => {
                self.bytes.copy_within(start..end, from);
                self.bytes
                    .truncate(if to == start { from + length } else { start });
                (from, from + length)
            }
            _ => (start, end),
        }
    }

    /// Links a node for `key`, which no linked node holds, between its neighbours `near`.
    fn link(&mut self, key: &[u8], entry: Entry, near: (usize, usize)) {
        let span = self.append(key);
        let at = self.tree.nodes.len();
        self.tree.nodes.push(Node {
            key: span,
            entry,
            left: NIL,
            right: NIL,
            prev: NIL,
            next: NIL,
            linked: false,
        });
        self.tree
            .link(&self.bytes, at, &self.bytes[span.0..span.1], near);
        if self.noting {
            self.undo.push(Undo::Absent(at));
        }
    }

    /// Where `bytes` lie once appended: an empty one names no place, so no span lies past the
    /// last bytes appended and a rewrite may take their room back ([`Self::overwrite`]).
    fn append(&mut self, bytes: &[u8]) -> Span {
        if bytes.is_empty() {
            return (0, 0);
        }
        let start = self.bytes.len();
        self.bytes.extend_from_slice(bytes);
        (start, self.bytes.len())
    }

    /// Writes `value` over the value at `span`, which no undo log names, where it fits or ends
    /// the buffer, so a key a transaction rewrites holds one value's bytes, not one a write.
    fn overwrite(&mut self, (start, end): Span, value: &[u8]) -> Span {
        if end == self.bytes.len() {
            self.bytes.truncate(start);
            return self.append(value);
        }
        match self.bytes.get_mut(start..start + value.len()) {
            Some(held) if value.len() <= end - start => {
                held.copy_from_slice(value);
                (start, start + value.len())
            }
            _ => self.append(value),
        }
    }

    pub(crate) fn delete_range(&mut self, lower: &[u8], upper: &[u8]) {
        if lower >= upper {
            return;
        }
        let mut at = self.tree.first_from(&self.bytes, Bound::Included(lower));
        while at != NIL && self.tree.key(&self.bytes, at) < upper {
            let next = self.tree.nodes[at].next;
            self.tree.unlink(&self.bytes, at);
            if self.noting {
                self.undo.push(Undo::Point(at, self.tree.nodes[at].entry));
            }
            at = next;
        }
        if !self.noting {
            self.ranges.insert(lower.into(), upper.into());
            return;
        }
        let mut joined = Vec::new();
        let span = self.append(lower);
        self.ranges
            .join(lower.into(), upper.into(), Some(&mut joined));
        self.undo.push(Undo::Range(span, joined));
    }

    /// What the layer stages under `key`, if anything.
    pub(crate) fn get(&self, key: &[u8]) -> Option<Staged<'_>> {
        let at = self.tree.find(&self.bytes, key).ok()?;
        Some(match self.valued(self.tree.nodes[at].entry) {
            Some(value) => Staged::Value(value),
            None => Staged::Deleted,
        })
    }

    fn valued(&self, entry: Entry) -> Option<&[u8]> {
        match entry {
            Entry::Deleted => None,
            Entry::Written((start, end)) => Some(&self.bytes[start..end]),
        }
    }

    /// docs/spec/storage/durability.md, Savepoint: opens a savepoint over what the layer stages
    /// next.
    pub(crate) fn savepoint(&mut self) -> Savepoint {
        // Under a savepoint that notes, the undo log names the layer's slots, so emptying the
        // layer would take back that savepoint's work too.
        let at = (self.noting || !self.is_empty()).then_some(self.undo.len());
        let savepoint = Savepoint {
            at,
            noting: self.noting,
        };
        self.noting |= at.is_some();
        savepoint
    }

    /// Takes back every write staged since `savepoint`, and closes it.
    pub(crate) fn rollback_to(&mut self, savepoint: Savepoint) {
        let Some(mark) = savepoint.at else {
            self.bytes.clear();
            self.tree.clear();
            self.ranges.clear();
            return self.close(savepoint);
        };
        while self.undo.len() > mark {
            match self.undo.pop() {
                Some(Undo::Point(at, before)) => {
                    if !self.tree.nodes[at].linked {
                        let (start, end) = self.tree.nodes[at].key;
                        let key = &self.bytes[start..end];
                        if let Err(near) = self.tree.find(&self.bytes, key) {
                            self.tree.link(&self.bytes, at, key, near);
                        }
                    }
                    self.tree.nodes[at].entry = before;
                }
                Some(Undo::Absent(at)) => self.tree.unlink(&self.bytes, at),
                Some(Undo::Range((start, end), joined)) => {
                    self.ranges.unjoin(&self.bytes[start..end], joined);
                }
                None => break,
            }
        }
        self.close(savepoint);
    }

    /// Keeps every write staged since `savepoint`, and closes it: a savepoint around it still
    /// takes them back.
    pub(crate) fn release(&mut self, savepoint: Savepoint) {
        self.close(savepoint);
    }

    /// The undo log's room is kept for the transaction's next savepoint, and freed with it.
    fn close(&mut self, savepoint: Savepoint) {
        self.noting = savepoint.noting;
        if !self.noting {
            self.noted = self.noted.max(self.undo.len());
            self.undo.clear();
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.tree.first == NIL && self.ranges.is_empty()
    }

    /// docs/spec/storage/segments.md, Staged: empties the layer for the engine's next
    /// transaction, keeping of each buffer's room what [`kept`] says of what this one filled; one
    /// that staged nothing, as a read's, leaves the room as it was.
    pub(crate) fn empty(&mut self) {
        let filled = [
            self.bytes.len(),
            self.tree.nodes.len(),
            self.noted.max(self.undo.len()),
        ];
        self.bytes.clear();
        self.tree.clear();
        self.ranges.clear();
        self.undo.clear();
        (self.noting, self.noted) = (false, 0);
        if filled == [0; 3] {
            return;
        }
        self.bytes.shrink_to(kept(filled[0], 1));
        self.tree
            .nodes
            .shrink_to(kept(filled[1], size_of::<Node>()));
        self.undo.shrink_to(kept(filled[2], size_of::<Undo>()));
    }

    /// Whether it holds room worth keeping for another transaction.
    pub(crate) fn roomy(&self) -> bool {
        self.bytes.capacity() > 0 || self.tree.nodes.capacity() > 0
    }

    /// Its points in key order: each key and its value, `None` for a deletion.
    pub(crate) fn points(&self) -> impl Iterator<Item = (&[u8], Option<&[u8]>)> + Clone {
        let mut at = self.tree.first;
        std::iter::from_fn(move || {
            if at == NIL {
                return None;
            }
            let node = &self.tree.nodes[at];
            let point = (self.tree.key(&self.bytes, at), self.valued(node.entry));
            at = node.next;
            Some(point)
        })
    }

    /// The layer as operations that rebuild it: its ranges, then its points.
    pub(crate) fn ops(&self) -> impl Iterator<Item = Op<'_>> {
        self.ranges
            .iter()
            .map(|(lower, upper)| Op::Range(lower, upper))
            .chain(self.points().map(|(key, value)| match value {
                Some(value) => Op::Write(key, value),
                None => Op::Delete(key),
            }))
    }

    /// Its entries within the bounds, in `descending` order or ascending.
    pub(crate) fn within<'a>(
        &'a self,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
    ) -> Overlay<'a> {
        let at = if descending {
            self.tree.last_to(&self.bytes, upper)
        } else {
            self.tree.first_from(&self.bytes, lower)
        };
        Overlay {
            layer: self,
            at,
            end: if descending { lower } else { upper },
            descending,
        }
    }
}

/// A transaction's own entries within a scan's bounds, in its order.
pub(crate) struct Overlay<'a> {
    layer: &'a Layer,
    at: usize,
    /// The bound the walk stops at: the lower one descending, the upper one ascending.
    end: Bound<&'a [u8]>,
    descending: bool,
}

impl<'a> Iterator for Overlay<'a> {
    type Item = Result<Item<'a>, crate::Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.at == NIL {
            return None;
        }
        let layer = self.layer;
        let key = layer.tree.key(&layer.bytes, self.at);
        let within = match (self.end, self.descending) {
            (Bound::Unbounded, _) => true,
            (Bound::Included(end), false) => key <= end,
            (Bound::Excluded(end), false) => key < end,
            (Bound::Included(end), true) => key >= end,
            (Bound::Excluded(end), true) => key > end,
        };
        if !within {
            self.at = NIL;
            return None;
        }
        let node = &layer.tree.nodes[self.at];
        self.at = if self.descending {
            node.prev
        } else {
            node.next
        };
        Some(Ok(Item::Borrowed(key, layer.valued(node.entry))))
    }
}
