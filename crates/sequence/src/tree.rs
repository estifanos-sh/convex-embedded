//! The walker's transient order (Eg-walker §3.3): every item a replay has placed, in document
//! order, as runs of items in leaves of a counted B+tree. This is the W8 rope with Eg-walker's
//! item: each item has a left origin and a right parent (`FugueMax`), a state at the version the
//! replay stands at (`cur`: not yet inserted, inserted, or deleted some number of times) and
//! whether it is deleted at the end (`end`).
//!
//! A run is items `id..id + len` inserted together, each the left origin of the next, sharing one
//! right parent and one state. Nodes count their subtree's items, the items known at the current
//! version (inserted or deleted), the items inserted there, and the items visible at the end, so
//! each position a replay asks for is one descent. Runs are indexed by their first id, so an item a
//! retreat or advance names is one ordered lookup and a scan of one leaf.

use std::collections::BTreeMap;

use crate::graph::Lv;

/// The id `NONE` stands for the start (as a left origin) or the end (as a right parent).
pub const NONE: Lv = Lv::MAX;
/// Ids from here up are placeholders: the text as it stood before the replay began.
pub const PLACEHOLDER: Lv = 1 << 31;

const LEAF_SPANS: usize = 64;
const NODE_CHILDREN: usize = 32;
const NIL: u32 = u32::MAX;

/// An item's state at the current version.
pub(crate) const NOT_YET: i32 = -1;
pub(crate) const INSERTED: i32 = 0;

#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub id: Lv,
    pub len: u32,
    /// The first item's left origin; each later item's is the item before it.
    pub left: Lv,
    pub right: Lv,
    pub cur: i32,
    pub end: bool,
}

impl Span {
    pub const fn left_at(&self, at: u32) -> Lv {
        if at == 0 {
            self.left
        } else {
            self.id + at - 1
        }
    }

    fn split(&mut self, at: u32) -> Self {
        let tail = Self {
            id: self.id + at,
            len: self.len - at,
            left: self.id + at - 1,
            ..*self
        };
        self.len = at;
        tail
    }

    const fn continues(&self, next: &Self) -> bool {
        self.id + self.len == next.id
            && next.left == self.id + self.len - 1
            && self.right == next.right
            && self.cur == next.cur
            && self.end == next.end
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Sum {
    items: u64,
    known: u64,
    cur: u64,
    end: u64,
}

impl Sum {
    fn add(&mut self, other: &Self) {
        self.items += other.items;
        self.known += other.known;
        self.cur += other.cur;
        self.end += other.end;
    }

    fn of(span: &Span) -> Self {
        let len = u64::from(span.len);
        Self {
            items: len,
            known: if span.cur == NOT_YET { 0 } else { len },
            cur: if span.cur == INSERTED { len } else { 0 },
            end: if span.end { 0 } else { len },
        }
    }
}

/// Which items a count or a position counts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Count {
    Items,
    Known,
    Cur,
    End,
}

impl Count {
    const fn of(self, sum: &Sum) -> u64 {
        match self {
            Self::Items => sum.items,
            Self::Known => sum.known,
            Self::Cur => sum.cur,
            Self::End => sum.end,
        }
    }
}

struct Leaf {
    spans: Vec<Span>,
    parent: u32,
    next: u32,
}

struct Node {
    children: Vec<u32>,
    sums: Vec<Sum>,
    parent: u32,
    leaves: bool,
}

/// Item `item` of span `span` of leaf `leaf`, or, as an insertion point, the place before it;
/// `span == spans.len()` is the leaf's end.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct At {
    pub leaf: u32,
    pub span: u32,
    pub item: u32,
}

pub struct Tree {
    leaves: Vec<Leaf>,
    nodes: Vec<Node>,
    root: u32,
    first: u32,
    index: BTreeMap<Lv, u32>,
}

impl Default for Tree {
    fn default() -> Self {
        Self::new()
    }
}

fn index_of(children: &[u32], child: u32) -> usize {
    children.iter().position(|held| *held == child).unwrap_or(0)
}

fn narrow(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

impl Tree {
    #[must_use]
    pub fn new() -> Self {
        Self {
            leaves: vec![Leaf {
                spans: Vec::new(),
                parent: 0,
                next: NIL,
            }],
            nodes: vec![Node {
                children: vec![0],
                sums: vec![Sum::default()],
                parent: NIL,
                leaves: true,
            }],
            root: 0,
            first: 0,
            index: BTreeMap::new(),
        }
    }

    /// A tree holding only `len` placeholder items, inserted and visible.
    #[must_use]
    pub fn placeholder(len: u32) -> Self {
        let mut tree = Self::new();
        if len > 0 {
            let span = Span {
                id: PLACEHOLDER,
                len,
                left: NONE,
                right: NONE,
                cur: INSERTED,
                end: false,
            };
            tree.leaves[0].spans.push(span);
            tree.index.insert(PLACEHOLDER, 0);
            tree.refresh(0);
        }
        tree
    }

    fn total(&self, node: u32) -> Sum {
        let mut sum = Sum::default();
        for child in &self.nodes[node as usize].sums {
            sum.add(child);
        }
        sum
    }

    #[must_use]
    pub fn count(&self, count: Count) -> u64 {
        count.of(&self.total(self.root))
    }

    fn refresh(&mut self, leaf: u32) {
        let mut sum = Sum::default();
        for span in &self.leaves[leaf as usize].spans {
            sum.add(&Sum::of(span));
        }
        let node = self.leaves[leaf as usize].parent;
        let held = &mut self.nodes[node as usize];
        let at = index_of(&held.children, leaf);
        held.sums[at] = sum;
        self.lift(node);
    }

    fn lift(&mut self, mut node: u32) {
        loop {
            let parent = self.nodes[node as usize].parent;
            if parent == NIL {
                return;
            }
            let sum = self.total(node);
            let held = &mut self.nodes[parent as usize];
            let at = index_of(&held.children, node);
            held.sums[at] = sum;
            node = parent;
        }
    }

    #[must_use]
    pub fn span(&self, at: At) -> &Span {
        &self.leaves[at.leaf as usize].spans[at.span as usize]
    }

    #[must_use]
    pub const fn start(&self) -> At {
        At {
            leaf: self.first,
            span: 0,
            item: 0,
        }
    }

    /// The item at `at`, moving past a leaf's end; `None` past the last.
    #[must_use]
    pub fn item(&self, mut at: At) -> Option<At> {
        loop {
            let leaf = &self.leaves[at.leaf as usize];
            if (at.span as usize) < leaf.spans.len() {
                return Some(at);
            }
            if leaf.next == NIL {
                return None;
            }
            at = At {
                leaf: leaf.next,
                span: 0,
                item: 0,
            };
        }
    }

    /// The place just after item `at`.
    #[must_use]
    pub fn after(&self, at: At) -> At {
        if at.item + 1 < self.span(at).len {
            At {
                item: at.item + 1,
                ..at
            }
        } else {
            At {
                span: at.span + 1,
                item: 0,
                ..at
            }
        }
    }

    /// The place just after span `at` ends.
    #[must_use]
    pub const fn past(&self, at: At) -> At {
        At {
            span: at.span + 1,
            item: 0,
            ..at
        }
    }

    /// The `index`th item `count` counts.
    #[must_use]
    pub fn locate(&self, count: Count, mut index: u64) -> Option<At> {
        let mut node = self.root;
        loop {
            let held = &self.nodes[node as usize];
            let mut child = None;
            for (sum, at) in held.sums.iter().zip(&held.children) {
                let here = count.of(sum);
                if index < here {
                    child = Some(*at);
                    break;
                }
                index -= here;
            }
            let child = child?;
            if !held.leaves {
                node = child;
                continue;
            }
            for (span, held) in self.leaves[child as usize].spans.iter().enumerate() {
                let here = count.of(&Sum::of(held));
                // A span's items share one state, so it counts all of them or none.
                if index < here {
                    return Some(At {
                        leaf: child,
                        span: narrow(span),
                        item: u32::try_from(index).ok()?,
                    });
                }
                index -= here;
            }
            return None;
        }
    }

    /// How many items `count` counts before `at`.
    #[must_use]
    pub fn before(&self, count: Count, at: At) -> u64 {
        let leaf = &self.leaves[at.leaf as usize];
        let mut total: u64 = leaf.spans[..(at.span as usize).min(leaf.spans.len())]
            .iter()
            .map(|span| count.of(&Sum::of(span)))
            .sum();
        if let Some(span) = leaf.spans.get(at.span as usize) {
            if count.of(&Sum::of(span)) > 0 {
                total += u64::from(at.item);
            }
        }
        let mut child = at.leaf;
        let mut node = leaf.parent;
        while node != NIL {
            let held = &self.nodes[node as usize];
            let upto = index_of(&held.children, child);
            total += held.sums[..upto]
                .iter()
                .map(|sum| count.of(sum))
                .sum::<u64>();
            child = node;
            node = held.parent;
        }
        total
    }

    /// The item `id`, when the tree holds it.
    #[must_use]
    pub fn find(&self, id: Lv) -> Option<At> {
        let (_, leaf) = self.index.range(..=id).next_back()?;
        let spans = &self.leaves[*leaf as usize].spans;
        let span = spans
            .iter()
            .position(|span| span.id <= id && id < span.id + span.len)?;
        Some(At {
            leaf: *leaf,
            span: narrow(span),
            item: id - spans[span].id,
        })
    }

    /// Item `id`'s place among all items: `-1` for the start (`NONE` as a left origin).
    #[must_use]
    pub fn rank(&self, id: Lv) -> i64 {
        self.find(id).map_or(-1, |at| {
            i64::try_from(self.before(Count::Items, at)).unwrap_or(i64::MAX)
        })
    }

    /// Item `id`'s place among all items, the end for `NONE` (as a right parent).
    #[must_use]
    pub fn rank_right(&self, id: Lv) -> i64 {
        if id == NONE {
            return i64::try_from(self.count(Count::Items)).unwrap_or(i64::MAX);
        }
        self.rank(id)
    }

    /// Split the span at `at` before item `at.item`; answers the place of that item.
    fn cut(&mut self, at: At) -> At {
        if at.item == 0 {
            return at;
        }
        let leaf = &mut self.leaves[at.leaf as usize];
        let tail = leaf.spans[at.span as usize].split(at.item);
        leaf.spans.insert(at.span as usize + 1, tail);
        self.index.insert(tail.id, at.leaf);
        let at = At {
            span: at.span + 1,
            item: 0,
            ..at
        };
        if self.leaves[at.leaf as usize].spans.len() > LEAF_SPANS {
            return self.split_leaf(at.leaf, at);
        }
        at
    }

    /// Place `span` just before `at`, extending the span before it when it continues it; answers
    /// where its first item landed.
    pub fn insert(&mut self, at: At, span: Span) -> At {
        let at = self.cut(at);
        let index = at.span as usize;
        let leaf = &mut self.leaves[at.leaf as usize];
        if index > 0 && leaf.spans[index - 1].continues(&span) {
            let before = &mut leaf.spans[index - 1];
            before.len += span.len;
            let landed = At {
                span: at.span - 1,
                item: before.len - span.len,
                ..at
            };
            self.refresh(at.leaf);
            return landed;
        }
        leaf.spans.insert(index, span);
        self.index.insert(span.id, at.leaf);
        if self.leaves[at.leaf as usize].spans.len() > LEAF_SPANS {
            return self.split_leaf(at.leaf, at);
        }
        self.refresh(at.leaf);
        at
    }

    /// Change `len` items from `id` on with `change`, a span at a time.
    pub fn modify(&mut self, id: Lv, len: u32, change: &mut dyn FnMut(&mut Span)) {
        let mut id = id;
        let mut left = len;
        while left > 0 {
            let Some(found) = self.find(id) else {
                return;
            };
            let at = self.cut(found);
            let held = self.span(at).len;
            if left < held {
                self.cut(At { item: left, ..at });
            }
            let at = self.find(id).unwrap_or(at);
            let leaf = &mut self.leaves[at.leaf as usize];
            let span = &mut leaf.spans[at.span as usize];
            let taken = span.len;
            change(span);
            self.refresh(at.leaf);
            id += taken;
            left -= taken.min(left);
        }
    }

    fn split_leaf(&mut self, leaf: u32, landed: At) -> At {
        let half = self.leaves[leaf as usize].spans.len() / 2;
        let fresh = narrow(self.leaves.len());
        let held = &mut self.leaves[leaf as usize];
        let spans = held.spans.split_off(half);
        let parent = held.parent;
        let next = held.next;
        held.next = fresh;
        for span in &spans {
            self.index.insert(span.id, fresh);
        }
        self.leaves.push(Leaf {
            spans,
            parent,
            next,
        });
        self.adopt(parent, leaf, fresh);
        self.refresh(leaf);
        self.refresh(fresh);
        if landed.span as usize >= half {
            At {
                leaf: fresh,
                span: landed.span - narrow(half),
                ..landed
            }
        } else {
            landed
        }
    }

    fn adopt(&mut self, node: u32, child: u32, fresh: u32) {
        let held = &mut self.nodes[node as usize];
        let at = index_of(&held.children, child) + 1;
        held.children.insert(at, fresh);
        held.sums.insert(at, Sum::default());
        if held.children.len() <= NODE_CHILDREN {
            return;
        }
        let half = held.children.len() / 2;
        let children = held.children.split_off(half);
        let sums = held.sums.split_off(half);
        let leaves = held.leaves;
        let parent = held.parent;
        let split = narrow(self.nodes.len());
        for moved in &children {
            if leaves {
                self.leaves[*moved as usize].parent = split;
            } else {
                self.nodes[*moved as usize].parent = split;
            }
        }
        self.nodes.push(Node {
            children,
            sums,
            parent,
            leaves,
        });
        if parent == NIL {
            let root = narrow(self.nodes.len());
            let sums = vec![self.total(node), self.total(split)];
            self.nodes.push(Node {
                children: vec![node, split],
                sums,
                parent: NIL,
                leaves: false,
            });
            self.nodes[node as usize].parent = root;
            self.nodes[split as usize].parent = root;
            self.root = root;
        } else {
            self.adopt(parent, node, split);
            self.lift(node);
            self.lift(split);
        }
    }

    /// Every span in document order.
    pub fn spans(&self) -> impl Iterator<Item = &Span> {
        let mut leaf = self.first;
        let mut spans: std::slice::Iter<'_, Span> = [].iter();
        std::iter::from_fn(move || loop {
            if let Some(span) = spans.next() {
                return Some(span);
            }
            if leaf == NIL {
                return None;
            }
            spans = self.leaves[leaf as usize].spans.iter();
            leaf = self.leaves[leaf as usize].next;
        })
    }

    /// How many spans and leaves the tree holds.
    #[must_use]
    pub fn size(&self) -> (usize, usize) {
        let spans = self.leaves.iter().map(|leaf| leaf.spans.len()).sum();
        (spans, self.leaves.len())
    }
}
