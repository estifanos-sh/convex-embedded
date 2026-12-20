//! docs/spec/storage/segments.md, Staged

use std::cmp::Ordering;
use std::ops::Bound;

use crate::frame::{Item, Op};
use crate::range::{Bounds, Ranges};

const NIL: usize = usize::MAX;

/// docs/spec/storage/segments.md, Staged
pub fn keep<T>(buffer: &mut Vec<T>) {
    buffer.clear();
    buffer.shrink_to(value::region::LARGEST / size_of::<T>().max(1));
}

/// docs/spec/storage/segments.md, Staged
type Span = (usize, usize);

/// docs/spec/storage/segments.md, Staged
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
    /// docs/spec/storage/segments.md, Staged
    linked: bool,
}

/// docs/spec/storage/segments.md, Staged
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

/// docs/spec/storage/segments.md, Staged
const fn priority(at: usize) -> u64 {
    let mut mixed = (at as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^ (mixed >> 31)
}

/// docs/spec/storage/segments.md, Staged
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

    /// docs/spec/storage/segments.md, Staged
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

    /// docs/spec/storage/segments.md, Staged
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

    /// docs/spec/storage/segments.md, Staged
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

    /// docs/spec/storage/segments.md, Staged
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

    /// docs/spec/storage/segments.md, Staged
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

    /// docs/spec/storage/segments.md, Staged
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

    /// docs/spec/storage/segments.md, Staged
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

/// docs/spec/storage/segments.md, Staged
#[derive(Default)]
pub(crate) struct Layer {
    /// docs/spec/storage/segments.md, Staged
    bytes: Vec<u8>,
    tree: Tree,
    pub(crate) ranges: Ranges,
    /// docs/spec/storage/durability.md, Savepoint
    undo: Vec<Undo>,
    /// docs/spec/storage/durability.md, Savepoint
    noting: bool,
}

/// docs/spec/storage/durability.md, Savepoint
#[derive(Debug, Clone, Copy)]
pub struct Savepoint(Opened);

#[derive(Debug, Clone, Copy)]
enum Opened {
    Bare,
    Noted { at: usize, outer: bool },
}

/// docs/spec/storage/durability.md, Savepoint
pub(crate) enum Staged<'a> {
    Value(&'a [u8]),
    Deleted,
}

/// docs/spec/storage/durability.md, Savepoint
enum Undo {
    /// docs/spec/storage/durability.md, Savepoint
    Absent(usize),
    /// docs/spec/storage/durability.md, Savepoint
    Point(usize, Entry),
    /// docs/spec/storage/durability.md, Savepoint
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
        // docs/spec/storage/segments.md, Staged
        if let Some(value) = value {
            self.bytes.reserve(value.len() + key.len());
        }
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

    /// docs/spec/storage/segments.md, Staged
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

    /// docs/spec/storage/segments.md, Staged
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

    /// docs/spec/storage/segments.md, Staged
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

    /// docs/spec/storage/segments.md, Staged
    fn append(&mut self, bytes: &[u8]) -> Span {
        if bytes.is_empty() {
            return (0, 0);
        }
        let start = self.bytes.len();
        self.bytes.extend_from_slice(bytes);
        (start, self.bytes.len())
    }

    /// docs/spec/storage/segments.md, Staged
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

    /// docs/spec/storage/segments.md, Staged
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

    /// docs/spec/storage/durability.md, Savepoint
    pub(crate) fn savepoint(&mut self) -> Savepoint {
        // docs/spec/storage/durability.md, Savepoint
        if !self.noting && self.is_empty() {
            return Savepoint(Opened::Bare);
        }
        let savepoint = Savepoint(Opened::Noted {
            at: self.undo.len(),
            outer: self.noting,
        });
        self.noting = true;
        savepoint
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub(crate) fn rollback_to(&mut self, savepoint: Savepoint) {
        let Savepoint(Opened::Noted { at: mark, .. }) = savepoint else {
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

    /// docs/spec/storage/durability.md, Savepoint
    pub(crate) fn release(&mut self, savepoint: Savepoint) {
        self.close(savepoint);
    }

    /// docs/spec/storage/durability.md, Savepoint
    fn close(&mut self, savepoint: Savepoint) {
        self.noting = match savepoint.0 {
            Opened::Bare => false,
            Opened::Noted { outer, .. } => outer,
        };
        if !self.noting {
            self.undo.clear();
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.tree.first == NIL && self.ranges.is_empty()
    }

    /// docs/spec/storage/segments.md, Staged
    #[cfg(feature = "counters")]
    pub(crate) const fn staged_bytes(&self) -> usize {
        self.bytes.len()
    }

    /// docs/spec/storage/segments.md, Staged
    pub(crate) fn empty(&mut self) {
        self.tree.clear();
        self.ranges.clear();
        self.noting = false;
        keep(&mut self.bytes);
        keep(&mut self.tree.nodes);
        keep(&mut self.undo);
    }

    /// docs/spec/storage/segments.md, Staged
    pub(crate) fn roomy(&self) -> bool {
        self.bytes.capacity() > 0 || self.tree.nodes.capacity() > 0
    }

    /// docs/spec/storage/segments.md, Staged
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

    /// docs/spec/storage/segments.md, Staged
    pub(crate) fn ops(&self) -> impl Iterator<Item = Op<'_>> {
        self.ranges
            .iter()
            .map(|(lower, upper)| Op::Range(lower, upper))
            .chain(self.points().map(|(key, value)| match value {
                Some(value) => Op::Write(key, value),
                None => Op::Delete(key),
            }))
    }

    /// docs/spec/storage/lsm.yaml, Buried
    pub(crate) fn staged_from<'a>(&'a self, key: &'a [u8]) -> Option<&'a [u8]> {
        let at = self.tree.first_from(&self.bytes, Bound::Included(key));
        let point = (at != NIL).then(|| self.tree.key(&self.bytes, at));
        match (point, self.ranges.from(key)) {
            (Some(point), Some(range)) => Some(point.min(range)),
            (point, range) => point.or(range),
        }
    }

    /// docs/spec/storage/segments.md, Staged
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

/// docs/spec/storage/segments.md, Staged
pub(crate) struct Overlay<'a> {
    layer: &'a Layer,
    at: usize,
    /// docs/spec/storage/segments.md, Staged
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
