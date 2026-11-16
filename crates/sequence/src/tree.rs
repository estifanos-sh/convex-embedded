//! A counted B+tree of runs: the v2 order tree, the rope and the marks are
//! this tree, each over its own run (`Unit`). Every item is in
//! document order, as runs of items in leaves; nodes keep each child's summary, so each position
//! asked for is one descent, and runs are indexed by their first key, so an item named by its key
//! is one ordered lookup, a scan of one leaf and a walk up the parents.
//!
//! A run is items `key..` placed together, each continuing the one before, sharing one state. A
//! node also keeps a tag pending over each child (the v2 order's lazy delete, retract and `named`
//! tags), so a range write tags the O(log n) nodes covering it and pushes a
//! tag down only along the paths it walks. Leaves and nodes are slots linked by handle, a leaf to
//! its parent and its neighbours; each records whether it changed since its owner last wrote it
//! out.
//!
//! A slot may be a stub: a child its owner has not read yet, known only by the sum and tags its
//! parent keeps. A walk that would step into one stops and leaves the stub as its fault
//! (`Tree::faulted`); the owner reads it (`fill_node`, `fill_leaf`) and walks again. A tree with
//! stubs keeps no neighbour links its owner may read: its first leaf is found by descent.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::shared::{Layout, Map, Slab};

const NODE_CHILDREN: usize = 32;
const NIL: u32 = u32::MAX;

/// A run of items the tree holds.
#[expect(
    clippy::len_without_is_empty,
    reason = "a run's items: a tree never holds an empty run"
)]
pub trait Unit: Clone {
    type Key: Ord + Copy;
    type Sum: Total;
    type Tag: Tag<Self>;
    /// Where the tree keeps its slots and index: shared by its clones or not.
    type Layout: Layout;
    /// Runs a leaf holds before it splits.
    const CAP: usize;
    /// Whether its tags can be pending at all.
    const TAGGED: bool = true;
    /// Whether the tree keeps an index of its runs by key.
    const INDEXED: bool = true;
    fn key(&self) -> Self::Key;
    /// The key of its last item.
    fn last(&self) -> Self::Key;
    fn len(&self) -> u32;
    /// The offset of the item `key` names, when the run holds it.
    fn offset(&self, key: &Self::Key) -> Option<u32>;
    /// The items from `at` on, as a run of their own; this run keeps those before.
    #[must_use]
    fn split(&mut self, at: u32) -> Self;
    /// Whether `next`, right after this run, continues it as one run.
    fn continues(&self, next: &Self) -> bool;
    /// `next`, which continues this run, joined onto it.
    fn absorb(&mut self, next: &Self);
    fn sum(&self) -> Self::Sum;
}

/// What a node knows of a subtree: sums every part of it adds to.
pub trait Total: Copy {
    const ZERO: Self;
    fn add(&mut self, other: &Self);
    /// The items it counts.
    fn items(&self) -> u64;
}

/// A tag pending over a subtree.
pub trait Tag<U: Unit>: Copy + Default {
    fn empty(&self) -> bool;
    /// `outer` applied over this one: the two as one pending tag.
    fn absorb(&mut self, outer: &Self);
    fn apply(&self, unit: &mut U);
    /// The sum of a subtree once this tag covers it.
    fn under(&self, sum: U::Sum) -> U::Sum;
}

impl<U: Unit> Tag<U> for () {
    fn empty(&self) -> bool {
        true
    }

    fn absorb(&mut self, _outer: &Self) {}

    fn apply(&self, _unit: &mut U) {}

    fn under(&self, sum: U::Sum) -> U::Sum {
        sum
    }
}

#[derive(Clone)]
struct Leaf<U> {
    units: Vec<U>,
    parent: u32,
    prev: u32,
    next: u32,
    dirty: bool,
    stub: bool,
}

#[derive(Clone)]
struct Node<U: Unit> {
    children: Vec<u32>,
    /// Each child's sum, its own tag applied.
    sums: Vec<U::Sum>,
    tags: Vec<U::Tag>,
    parent: u32,
    leaves: bool,
    dirty: bool,
    stub: bool,
}

/// Item `item` of run `span` of leaf `leaf`, or, as an insertion point, the place before it;
/// `span == units.len()` is the leaf's end.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct At {
    pub leaf: u32,
    pub span: u32,
    pub item: u32,
}

/// Which end of its range a search answers from: the first run a test accepts (passing over one
/// the range enters in its middle, with `starts`), or the last.
#[derive(Clone, Copy)]
enum Toward {
    First { starts: bool },
    Last,
}

/// A slot of the tree: a leaf or a node.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slot {
    Leaf(u32),
    Node(u32),
}

/// A position a descent found: the item, the sum of everything before its run with every tag
/// over it applied, and the tags over its leaf.
#[derive(Clone, Copy, Debug)]
pub struct Found<S, T> {
    pub at: At,
    pub before: S,
    pub tag: T,
}

/// A visit of the runs a range holds: each run, the tags over it, and the offset and count of
/// its items in the range.
pub(crate) type Visit<'a, U> = dyn FnMut(&U, &<U as Unit>::Tag, u32, u32) + 'a;

/// A node as its owner reads it: its children (leaves when `leaves`), their sums and their tags.
pub struct Branch<'a, U: Unit> {
    pub children: &'a [u32],
    pub sums: &'a [U::Sum],
    pub tags: &'a [U::Tag],
    pub leaves: bool,
}

/// What a range write does to every run it covers.
pub enum Write<'f, U: Unit> {
    /// Leave a tag over the range: on the covering nodes, materialized only at its ends.
    Tag(U::Tag),
    /// Change every run of the range, its ends split off.
    Change(&'f mut dyn FnMut(&mut U)),
    Remove,
}

type Slots<U, T> = <<U as Unit>::Layout as Layout>::Slab<T>;

#[derive(Clone)]
pub struct Tree<U: Unit> {
    leaves: Slots<U, Leaf<U>>,
    nodes: Slots<U, Node<U>>,
    root: u32,
    first: u32,
    /// Levels from the root to the leaves, the leaves one.
    levels: u8,
    /// The tag pending over the whole tree.
    tag: U::Tag,
    index: <U::Layout as Layout>::Map<U::Key, u32>,
    free_leaves: Vec<u32>,
    free_nodes: Vec<u32>,
    /// Slots emptied since their owner last took them.
    freed: Vec<Slot>,
    left: Left,
    #[cfg(feature = "bench")]
    steps: Steps,
    fault: Fault,
    /// The runs the leaves hold.
    units: usize,
}

/// The first stub a walk stepped into since its owner last asked: none, or a leaf's or a node's
/// handle, kept as `Steps` is, so a walk that only reads can leave it.
#[derive(Debug, Default)]
struct Fault(AtomicU64);

impl Clone for Fault {
    fn clone(&self) -> Self {
        Self(AtomicU64::new(self.0.load(Ordering::Relaxed)))
    }
}

impl Fault {
    fn set(&self, slot: Slot) {
        let code = match slot {
            Slot::Leaf(leaf) => (u64::from(leaf) + 1) << 1,
            Slot::Node(node) => ((u64::from(node) + 1) << 1) | 1,
        };
        if self.0.load(Ordering::Relaxed) == 0 {
            self.0.store(code, Ordering::Relaxed);
        }
    }

    fn take(&self) -> Option<Slot> {
        let code = self.0.swap(0, Ordering::Relaxed);
        let handle = u32::try_from((code >> 1).checked_sub(1)?).ok()?;
        Some(if code & 1 == 0 {
            Slot::Leaf(handle)
        } else {
            Slot::Node(handle)
        })
    }
}

/// The nodes and leaves descents step onto: a relaxed load and store, never a lock, so a tree is
/// `Sync` and a field's containers can be shared by the clones its tables hand out.
#[cfg(feature = "bench")]
#[derive(Debug, Default)]
struct Steps(AtomicU64);

#[cfg(feature = "bench")]
impl Clone for Steps {
    fn clone(&self) -> Self {
        Self(AtomicU64::new(self.0.load(Ordering::Relaxed)))
    }
}

/// The leaves a range write left emptied, past their cap, and under a quarter of it, and the
/// nodes it left a child short.
#[derive(Clone, Default)]
struct Left {
    emptied: Vec<u32>,
    grown: Vec<u32>,
    thin: Vec<u32>,
    /// Nodes that lost a child.
    nodes: Vec<u32>,
}

fn index_of(children: &[u32], child: u32) -> usize {
    children.iter().position(|held| *held == child).unwrap_or(0)
}

fn narrow(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn wide(value: u32) -> usize {
    value as usize
}

impl<U: Unit> Default for Tree<U> {
    fn default() -> Self {
        Self::new()
    }
}

impl<U: Unit> Tree<U> {
    #[must_use]
    pub fn new() -> Self {
        Self {
            leaves: Slots::<U, Leaf<U>>::one(Leaf {
                units: Vec::new(),
                parent: 0,
                prev: NIL,
                next: NIL,
                dirty: true,
                stub: false,
            }),
            nodes: Slots::<U, Node<U>>::one(Node {
                children: vec![0],
                sums: vec![U::Sum::ZERO],
                tags: vec![U::Tag::default()],
                parent: NIL,
                leaves: true,
                dirty: true,
                stub: false,
            }),
            root: 0,
            first: 0,
            levels: 2,
            tag: U::Tag::default(),
            index: Default::default(),
            free_leaves: Vec::new(),
            free_nodes: Vec::new(),
            freed: Vec::new(),
            left: Left::default(),
            #[cfg(feature = "bench")]
            steps: Steps::default(),
            fault: Fault::default(),
            units: 0,
        }
    }

    /// A tree `levels` tall whose root is a stub, `tag` pending over it: its owner fills the root
    /// before it walks it.
    #[must_use]
    pub fn lazy(levels: u8, tag: U::Tag) -> Self {
        Self {
            leaves: Slots::<U, Leaf<U>>::default(),
            nodes: Slots::<U, Node<U>>::one(Node {
                children: Vec::new(),
                sums: Vec::new(),
                tags: Vec::new(),
                parent: NIL,
                leaves: levels <= 2,
                dirty: false,
                stub: true,
            }),
            root: 0,
            first: NIL,
            levels,
            tag,
            index: Default::default(),
            free_leaves: Vec::new(),
            free_nodes: Vec::new(),
            freed: Vec::new(),
            left: Left::default(),
            #[cfg(feature = "bench")]
            steps: Steps::default(),
            fault: Fault::default(),
            units: 0,
        }
    }

    /// The stub a walk stepped into since the last call, if any.
    pub fn faulted(&self) -> Option<Slot> {
        self.fault.take()
    }

    /// The node a slot hangs from.
    #[must_use]
    pub fn parent(&self, slot: Slot) -> u32 {
        match slot {
            Slot::Leaf(leaf) => self.leaves[wide(leaf)].parent,
            Slot::Node(node) => self.nodes[wide(node)].parent,
        }
    }

    /// Whether a slot is a stub.
    #[must_use]
    pub fn stub(&self, slot: Slot) -> bool {
        match slot {
            Slot::Leaf(leaf) => self.leaves[wide(leaf)].stub,
            Slot::Node(node) => self.nodes[wide(node)].stub,
        }
    }

    /// Whether `node` is a stub, which is then the walk's fault.
    fn hollow(&self, node: u32) -> bool {
        let stub = self.nodes[wide(node)].stub;
        if stub {
            self.fault.set(Slot::Node(node));
        }
        stub
    }

    /// Whether `leaf` is a stub, which is then the walk's fault.
    fn hollow_leaf(&self, leaf: u32) -> bool {
        let stub = self.leaves[wide(leaf)].stub;
        if stub {
            self.fault.set(Slot::Leaf(leaf));
        }
        stub
    }

    /// Whether a child of a node `leaves` says the kind of is a stub, which is then the walk's
    /// fault.
    fn hollow_child(&self, child: u32, leaves: bool) -> bool {
        if leaves {
            self.hollow_leaf(child)
        } else {
            self.hollow(child)
        }
    }

    /// Read stub `node` in: its children, each a stub of its own with the sum and the tags it
    /// keeps for it, leaves when `leaves`. Answers their handles.
    pub fn fill_node(
        &mut self,
        node: u32,
        children: &[(U::Sum, U::Tag)],
        leaves: bool,
    ) -> Vec<u32> {
        let mut handles = Vec::with_capacity(children.len());
        for _ in children {
            let handle = if leaves {
                self.alloc_leaf(Leaf {
                    units: Vec::new(),
                    parent: node,
                    prev: NIL,
                    next: NIL,
                    dirty: false,
                    stub: true,
                })
            } else {
                self.alloc_node(Node {
                    children: Vec::new(),
                    sums: Vec::new(),
                    tags: Vec::new(),
                    parent: node,
                    leaves: false,
                    dirty: false,
                    stub: true,
                })
            };
            handles.push(handle);
        }
        let held = &mut self.nodes[wide(node)];
        held.children.clone_from(&handles);
        held.sums = children.iter().map(|child| child.0).collect();
        held.tags = children.iter().map(|child| child.1).collect();
        held.leaves = leaves;
        held.stub = false;
        handles
    }

    /// Read stub `leaf` in: the runs it holds, as its parent's sum for it counts them.
    pub fn fill_leaf(&mut self, leaf: u32, units: Vec<U>) {
        self.units += units.len();
        for unit in &units {
            if U::INDEXED {
                self.index.insert(unit.key(), leaf);
            }
        }
        let held = &mut self.leaves[wide(leaf)];
        held.units = units;
        held.stub = false;
    }

    /// The runs the leaves hold.
    #[must_use]
    pub const fn units(&self) -> usize {
        self.units
    }

    /// The heap the tree holds beside its own size and what its runs own: its slots, the runs'
    /// vectors, the nodes' child lists, its index and its free lists.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn heap(&self) -> usize {
        let leaves = self.leaves.len() - self.free_leaves.len();
        let nodes = self.nodes.len() - self.free_nodes.len();
        let children = (leaves + nodes).saturating_sub(1);
        self.leaves.heap()
            + self.nodes.heap()
            + self.units * size_of::<U>()
            + children * (size_of::<u32>() + size_of::<U::Sum>() + size_of::<U::Tag>())
            + self.index.heap()
            + (self.free_leaves.capacity() + self.free_nodes.capacity()) * size_of::<u32>()
            + self.freed.capacity() * size_of::<Slot>()
    }

    /// Nodes and leaves descents and walks have stepped onto so far.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn steps(&self) -> u64 {
        self.steps.0.load(Ordering::Relaxed)
    }

    #[cfg(feature = "bench")]
    fn step(&self) {
        let steps = &self.steps.0;
        steps.store(steps.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
    }

    fn sum_of(&self, node: u32) -> U::Sum {
        let mut sum = U::Sum::ZERO;
        for child in &self.nodes[wide(node)].sums {
            sum.add(child);
        }
        sum
    }

    fn leaf_sum(&self, leaf: u32) -> U::Sum {
        let mut sum = U::Sum::ZERO;
        for unit in &self.leaves[wide(leaf)].units {
            sum.add(&unit.sum());
        }
        sum
    }

    /// The whole tree's sum.
    #[must_use]
    pub fn total(&self) -> U::Sum {
        self.tag.under(self.sum_of(self.root))
    }

    /// The tree's height in levels, its leaves one.
    #[must_use]
    pub const fn height(&self) -> u8 {
        self.levels
    }

    /// Recompute `leaf`'s entry in its parent, and every sum above it.
    fn refresh(&mut self, leaf: u32) {
        let sum = self.leaf_sum(leaf);
        self.leaves[wide(leaf)].dirty = true;
        let node = self.leaves[wide(leaf)].parent;
        let held = &mut self.nodes[wide(node)];
        let at = index_of(&held.children, leaf);
        held.sums[at] = held.tags[at].under(sum);
        held.dirty = true;
        self.lift(node);
    }

    fn lift(&mut self, mut node: u32) {
        loop {
            let parent = self.nodes[wide(node)].parent;
            if parent == NIL {
                return;
            }
            let sum = self.sum_of(node);
            let held = &mut self.nodes[wide(parent)];
            let at = index_of(&held.children, node);
            held.sums[at] = held.tags[at].under(sum);
            held.dirty = true;
            node = parent;
        }
    }

    /// Add `delta`, what `leaf` gained, to every sum above it.
    fn bump(&mut self, leaf: u32, delta: U::Sum) {
        self.leaves[wide(leaf)].dirty = true;
        let mut child = leaf;
        let mut node = self.leaves[wide(leaf)].parent;
        let mut delta = delta;
        while node != NIL {
            let held = &mut self.nodes[wide(node)];
            let at = index_of(&held.children, child);
            delta = held.tags[at].under(delta);
            held.sums[at].add(&delta);
            held.dirty = true;
            child = node;
            node = held.parent;
        }
    }

    #[must_use]
    pub fn span(&self, at: At) -> &U {
        &self.leaves[wide(at.leaf)].units[wide(at.span)]
    }

    #[must_use]
    pub const fn start(&self) -> At {
        At {
            leaf: self.first,
            span: 0,
            item: 0,
        }
    }

    /// The tree's first leaf, by descent: none when a stub stands on the way.
    #[must_use]
    pub fn leftmost(&self) -> Option<u32> {
        let mut node = self.root;
        loop {
            #[cfg(feature = "bench")]
            self.step();
            if self.hollow(node) {
                return None;
            }
            let held = &self.nodes[wide(node)];
            let child = *held.children.first()?;
            if held.leaves {
                return (!self.hollow_leaf(child)).then_some(child);
            }
            node = child;
        }
    }

    /// The item at `at`, moving past a leaf's end; `None` past the last.
    #[must_use]
    pub fn item(&self, mut at: At) -> Option<At> {
        loop {
            let leaf = &self.leaves[wide(at.leaf)];
            if wide(at.span) < leaf.units.len() {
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
        if at.item + 1 < self.span(at).len() {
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

    /// The `index`th item `measure` counts, with every tag over it applied: the sum before its
    /// run and the tags over its leaf.
    pub fn seek(
        &self,
        measure: &dyn Fn(&U::Sum) -> u64,
        mut index: u64,
    ) -> Option<Found<U::Sum, U::Tag>> {
        let mut node = self.root;
        let mut tag = self.tag;
        let mut before = U::Sum::ZERO;
        loop {
            #[cfg(feature = "bench")]
            self.step();
            if self.hollow(node) {
                return None;
            }
            let held = &self.nodes[wide(node)];
            let mut found = None;
            for ((sum, child), own) in held.sums.iter().zip(&held.children).zip(&held.tags) {
                let seen = tag.under(*sum);
                let here = measure(&seen);
                if index < here {
                    found = Some((*child, *own));
                    break;
                }
                index -= here;
                before.add(&seen);
            }
            let (child, own) = found?;
            let mut inner = own;
            inner.absorb(&tag);
            tag = inner;
            if !held.leaves {
                node = child;
                continue;
            }
            #[cfg(feature = "bench")]
            self.step();
            if self.hollow_leaf(child) {
                return None;
            }
            for (span, unit) in self.leaves[wide(child)].units.iter().enumerate() {
                let seen = tag.under(unit.sum());
                let here = measure(&seen);
                // A run's items share one state, so it counts all of them or none.
                if index < here {
                    return Some(Found {
                        at: At {
                            leaf: child,
                            span: narrow(span),
                            item: u32::try_from(index).ok()?,
                        },
                        before,
                        tag,
                    });
                }
                index -= here;
                before.add(&seen);
            }
            return None;
        }
    }

    /// The sum of everything before run `at.span` of its leaf, every tag over it applied, and
    /// the tags over its leaf: one walk up the parents.
    #[must_use]
    pub fn prefix(&self, at: At) -> (U::Sum, U::Tag) {
        #[cfg(feature = "bench")]
        self.step();
        let leaf = &self.leaves[wide(at.leaf)];
        let mut sum = U::Sum::ZERO;
        for unit in &leaf.units[..wide(at.span).min(leaf.units.len())] {
            sum.add(&unit.sum());
        }
        let mut tag = U::Tag::default();
        let mut child = at.leaf;
        let mut node = leaf.parent;
        while node != NIL {
            #[cfg(feature = "bench")]
            self.step();
            let held = &self.nodes[wide(node)];
            let upto = index_of(&held.children, child);
            sum = held.tags[upto].under(sum);
            tag.absorb(&held.tags[upto]);
            for prior in &held.sums[..upto] {
                sum.add(prior);
            }
            child = node;
            node = held.parent;
        }
        tag.absorb(&self.tag);
        (self.tag.under(sum), tag)
    }

    /// The item `key`, when the tree holds it.
    #[must_use]
    pub fn find(&self, key: U::Key) -> Option<At> {
        let (_, leaf) = self.index.below(&key)?;
        let units = &self.leaves[wide(leaf)].units;
        let (span, offset) = units
            .iter()
            .enumerate()
            .find_map(|(span, unit)| unit.offset(&key).map(|offset| (span, offset)))?;
        Some(At {
            leaf,
            span: narrow(span),
            item: offset,
        })
    }

    /// File every key of the run `key..=last` under `leaf`.
    fn refile(&mut self, key: U::Key, last: U::Key, leaf: u32) {
        if U::INDEXED {
            self.index.assign(&key, &last, leaf);
            self.index.insert(key, leaf);
        }
    }

    /// Split the run at `at` before item `at.item`, without splitting the leaf; answers the
    /// place of that item.
    fn cut_in(&mut self, at: At) -> At {
        if at.item == 0 {
            return at;
        }
        let leaf = &mut self.leaves[wide(at.leaf)];
        // The tail needs no entry of its own: the run before it, in the same leaf, holds the
        // nearest entry below its keys until a split moves it (`refile`) or a removal takes the
        // head (`change`).
        let tail = leaf.units[wide(at.span)].split(at.item);
        leaf.units.insert(wide(at.span) + 1, tail);
        leaf.dirty = true;
        self.units += 1;
        At {
            span: at.span + 1,
            item: 0,
            ..at
        }
    }

    /// Split the run at `at` before item `at.item`; answers the place of that item.
    fn cut(&mut self, at: At) -> At {
        let at = self.cut_in(at);
        if self.leaves[wide(at.leaf)].units.len() > U::CAP {
            return self.split_leaf(at.leaf, at);
        }
        at
    }

    /// Push every tag pending over `leaf` down into it, top first, so its runs are as they read
    /// and no entry on its path tags it.
    fn unfold(&mut self, leaf: u32) {
        if self.bare(leaf) {
            return;
        }
        let mut path = Vec::new();
        let mut node = self.leaves[wide(leaf)].parent;
        while node != NIL {
            path.push(node);
            node = self.nodes[wide(node)].parent;
        }
        if !self.tag.empty() {
            let tag = std::mem::take(&mut self.tag);
            self.push(Slot::Node(self.root), &tag);
        }
        for (depth, node) in path.iter().enumerate().rev() {
            let child = match depth.checked_sub(1) {
                Some(below) => Slot::Node(path[below]),
                None => Slot::Leaf(leaf),
            };
            let handle = match child {
                Slot::Leaf(handle) | Slot::Node(handle) => handle,
            };
            let held = &mut self.nodes[wide(*node)];
            let at = index_of(&held.children, handle);
            if held.tags[at].empty() {
                continue;
            }
            let tag = std::mem::take(&mut held.tags[at]);
            held.dirty = true;
            self.push(child, &tag);
        }
    }

    /// Whether no tag is pending over `leaf`.
    fn bare(&self, leaf: u32) -> bool {
        if !U::TAGGED {
            return true;
        }
        if !self.tag.empty() {
            return false;
        }
        let mut child = leaf;
        let mut node = self.leaves[wide(leaf)].parent;
        while node != NIL {
            let held = &self.nodes[wide(node)];
            if !held.tags[index_of(&held.children, child)].empty() {
                return false;
            }
            child = node;
            node = held.parent;
        }
        true
    }

    /// Push `tag` one level down into a slot's children or runs.
    fn push(&mut self, slot: Slot, tag: &U::Tag) {
        if tag.empty() {
            return;
        }
        match slot {
            Slot::Leaf(leaf) => {
                let held = &mut self.leaves[wide(leaf)];
                for unit in &mut held.units {
                    tag.apply(unit);
                }
                held.dirty = true;
                // A leaf never holds two neighbours that continue each other; a tag can make
                // them so.
                let mut index = 0;
                while index + 1 < held.units.len() {
                    if held.units[index].continues(&held.units[index + 1]) {
                        let next = held.units.remove(index + 1);
                        held.units[index].absorb(&next);
                        self.units -= 1;
                    } else {
                        index += 1;
                    }
                }
            }
            Slot::Node(node) => {
                let held = &mut self.nodes[wide(node)];
                for (own, sum) in held.tags.iter_mut().zip(&mut held.sums) {
                    own.absorb(tag);
                    *sum = tag.under(*sum);
                }
                held.dirty = true;
            }
        }
    }

    /// Change the run at `at` in place with `change`, which adds `delta` to the tree's sums.
    pub fn widen(&mut self, at: At, change: &mut dyn FnMut(&mut U), delta: U::Sum) {
        self.unfold(at.leaf);
        change(&mut self.leaves[wide(at.leaf)].units[wide(at.span)]);
        self.bump(at.leaf, delta);
    }

    /// Change the run at `at` in place with `change`, its sums read again.
    pub fn reshape(&mut self, at: At, change: &mut dyn FnMut(&mut U)) {
        self.unfold(at.leaf);
        change(&mut self.leaves[wide(at.leaf)].units[wide(at.span)]);
        self.refresh(at.leaf);
    }

    /// Place `unit` just before `at`, joined onto the run before it when it continues that run
    /// and with the run after it when that continues it; answers where its first item landed.
    pub fn insert(&mut self, at: At, unit: U) -> At {
        let at = if self.bare(at.leaf) {
            at
        } else {
            // Pushing tags down may join runs of the leaf: the place is kept by its item.
            let item = self.leaves[wide(at.leaf)].units[..wide(at.span)]
                .iter()
                .map(|unit| u64::from(unit.len()))
                .sum::<u64>()
                + u64::from(at.item);
            self.unfold(at.leaf);
            self.place_of(at.leaf, item)
        };
        let at = self.cut(at);
        let delta = unit.sum();
        let index = wide(at.span);
        let leaf = &mut self.leaves[wide(at.leaf)];
        let (landed, into) = if index > 0 && leaf.units[index - 1].continues(&unit) {
            let before = &mut leaf.units[index - 1];
            let item = before.len();
            before.absorb(&unit);
            (
                At {
                    span: at.span - 1,
                    item,
                    ..at
                },
                index - 1,
            )
        } else {
            leaf.units.insert(index, unit);
            self.units += 1;
            let key = leaf.units[index].key();
            if U::INDEXED {
                self.index.insert(key, at.leaf);
            }
            (at, index)
        };
        let leaf = &mut self.leaves[wide(at.leaf)];
        if into + 1 < leaf.units.len() && leaf.units[into].continues(&leaf.units[into + 1]) {
            let next = leaf.units.remove(into + 1);
            leaf.units[into].absorb(&next);
            self.units -= 1;
        }
        if self.leaves[wide(at.leaf)].units.len() > U::CAP {
            let landed = self.split_leaf(at.leaf, landed);
            return landed;
        }
        self.bump(at.leaf, delta);
        landed
    }

    fn alloc_leaf(&mut self, leaf: Leaf<U>) -> u32 {
        if let Some(handle) = self.free_leaves.pop() {
            self.leaves.set(wide(handle), leaf);
            handle
        } else {
            narrow(self.leaves.push(leaf))
        }
    }

    fn alloc_node(&mut self, node: Node<U>) -> u32 {
        if let Some(handle) = self.free_nodes.pop() {
            self.nodes.set(wide(handle), node);
            handle
        } else {
            narrow(self.nodes.push(node))
        }
    }

    fn split_leaf(&mut self, leaf: u32, landed: At) -> At {
        let half = self.leaves[wide(leaf)].units.len() / 2;
        let held = &mut self.leaves[wide(leaf)];
        let units = held.units.split_off(half);
        let parent = held.parent;
        let next = held.next;
        held.dirty = true;
        let fresh = self.alloc_leaf(Leaf {
            units,
            parent,
            prev: leaf,
            next,
            dirty: true,
            stub: false,
        });
        self.leaves[wide(leaf)].next = fresh;
        if next != NIL {
            self.leaves[wide(next)].prev = fresh;
        }
        for at in 0..self.leaves[wide(fresh)].units.len() {
            let (key, last) = {
                let unit = &self.leaves[wide(fresh)].units[at];
                (unit.key(), unit.last())
            };
            self.refile(key, last, fresh);
        }
        self.adopt(parent, leaf, fresh);
        self.refresh(leaf);
        self.refresh(fresh);
        if wide(landed.span) >= half {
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
        let held = &mut self.nodes[wide(node)];
        let at = index_of(&held.children, child) + 1;
        let tag = held.tags[at - 1];
        held.children.insert(at, fresh);
        held.sums.insert(at, U::Sum::ZERO);
        held.tags.insert(at, tag);
        held.dirty = true;
        if held.children.len() <= NODE_CHILDREN {
            return;
        }
        let half = held.children.len() / 2;
        let children = held.children.split_off(half);
        let sums = held.sums.split_off(half);
        let tags = held.tags.split_off(half);
        let leaves = held.leaves;
        let parent = held.parent;
        let split = self.alloc_node(Node {
            children,
            sums,
            tags,
            parent,
            leaves,
            dirty: true,
            stub: false,
        });
        for at in 0..self.nodes[wide(split)].children.len() {
            let moved = self.nodes[wide(split)].children[at];
            if leaves {
                let leaf = &mut self.leaves[wide(moved)];
                leaf.parent = split;
                leaf.dirty = true;
            } else {
                let node = &mut self.nodes[wide(moved)];
                node.parent = split;
                node.dirty = true;
            }
        }
        if parent == NIL {
            let sums = vec![self.sum_of(node), self.sum_of(split)];
            let root = self.alloc_node(Node {
                children: vec![node, split],
                sums,
                tags: vec![U::Tag::default(); 2],
                parent: NIL,
                leaves: false,
                dirty: true,
                stub: false,
            });
            self.nodes[wide(node)].parent = root;
            self.nodes[wide(split)].parent = root;
            self.root = root;
            self.levels += 1;
        } else {
            self.adopt(parent, node, split);
            self.lift(node);
            self.lift(split);
        }
    }

    /// Every run in document order, as its leaf holds it (tags pending over it not applied).
    pub fn spans(&self) -> impl Iterator<Item = &U> + Clone {
        let mut leaf = self.first;
        let mut units: std::slice::Iter<'_, U> = [].iter();
        std::iter::from_fn(move || {
            loop {
                if let Some(unit) = units.next() {
                    return Some(unit);
                }
                if leaf == NIL {
                    return None;
                }
                units = self.leaves[wide(leaf)].units.iter();
                leaf = self.leaves[wide(leaf)].next;
            }
        })
    }

    /// Every run in reverse document order, as its leaf holds it (tags pending over it not
    /// applied): the last leaf found by one descent, then each leaf before it.
    pub fn spans_rev(&self) -> impl Iterator<Item = &U> + Clone {
        let mut node = self.root;
        let mut leaf = loop {
            let held = &self.nodes[wide(node)];
            let last = held.children.last().copied().unwrap_or(NIL);
            if held.leaves || last == NIL {
                break last;
            }
            node = last;
        };
        let mut units: std::iter::Rev<std::slice::Iter<'_, U>> = [].iter().rev();
        std::iter::from_fn(move || {
            loop {
                if let Some(unit) = units.next() {
                    return Some(unit);
                }
                if leaf == NIL {
                    return None;
                }
                units = self.leaves[wide(leaf)].units.iter().rev();
                leaf = self.leaves[wide(leaf)].prev;
            }
        })
    }

    /// Every run in document order, every tag over it applied.
    #[must_use]
    pub fn runs(&self) -> Vec<U> {
        let mut out = Vec::new();
        self.gather(Slot::Node(self.root), &self.tag, &mut out);
        out
    }

    fn gather(&self, slot: Slot, tag: &U::Tag, out: &mut Vec<U>) {
        if self.stub(slot) {
            self.fault.set(slot);
            return;
        }
        match slot {
            Slot::Leaf(leaf) => {
                for unit in &self.leaves[wide(leaf)].units {
                    let mut unit = unit.clone();
                    tag.apply(&mut unit);
                    out.push(unit);
                }
            }
            Slot::Node(node) => {
                let held = &self.nodes[wide(node)];
                for (child, own) in held.children.iter().zip(&held.tags) {
                    let mut inner = *own;
                    inner.absorb(tag);
                    let slot = if held.leaves {
                        Slot::Leaf(*child)
                    } else {
                        Slot::Node(*child)
                    };
                    self.gather(slot, &inner, out);
                }
            }
        }
    }

    /// The first position in `from..to` whose run `hit` accepts (every tag over it applied),
    /// descending only into subtrees whose sum `test` accepts. With `starts`, a run the range
    /// enters in its middle is passed over.
    pub fn search(
        &self,
        range: (u64, u64),
        test: &dyn Fn(&U::Sum) -> bool,
        hit: &dyn Fn(&U) -> bool,
        starts: bool,
    ) -> Option<u64> {
        self.searched(range, test, hit, Toward::First { starts })
    }

    /// The end, within `from..to`, of the last run there `hit` accepts: [`Self::search`] from
    /// the range's other end.
    pub fn search_last(
        &self,
        range: (u64, u64),
        test: &dyn Fn(&U::Sum) -> bool,
        hit: &dyn Fn(&U) -> bool,
    ) -> Option<u64> {
        self.searched(range, test, hit, Toward::Last)
    }

    fn searched(
        &self,
        (from, to): (u64, u64),
        test: &dyn Fn(&U::Sum) -> bool,
        hit: &dyn Fn(&U) -> bool,
        toward: Toward,
    ) -> Option<u64> {
        let to = to.min(self.total().items());
        if from >= to || !test(&self.total()) {
            return None;
        }
        self.scan(
            Slot::Node(self.root),
            &self.tag,
            0,
            (from, to),
            test,
            hit,
            toward,
        )
    }

    #[expect(clippy::too_many_arguments, reason = "one recursive descent")]
    fn scan(
        &self,
        slot: Slot,
        tag: &U::Tag,
        start: u64,
        (from, to): (u64, u64),
        test: &dyn Fn(&U::Sum) -> bool,
        hit: &dyn Fn(&U) -> bool,
        toward: Toward,
    ) -> Option<u64> {
        #[cfg(feature = "bench")]
        self.step();
        if self.stub(slot) {
            self.fault.set(slot);
            return None;
        }
        let last = matches!(toward, Toward::Last);
        match slot {
            Slot::Node(node) => {
                let held = &self.nodes[wide(node)];
                let count = held.children.len();
                let mut at = if last {
                    start + held.sums.iter().map(Total::items).sum::<u64>()
                } else {
                    start
                };
                for step in 0..count {
                    let index = if last { count - 1 - step } else { step };
                    let sum = &held.sums[index];
                    let (low, high) = if last {
                        (at - sum.items(), at)
                    } else {
                        (at, at + sum.items())
                    };
                    if high > from && low < to && test(&tag.under(*sum)) {
                        let mut inner = held.tags[index];
                        inner.absorb(tag);
                        let child = held.children[index];
                        let slot = if held.leaves {
                            Slot::Leaf(child)
                        } else {
                            Slot::Node(child)
                        };
                        if let Some(found) =
                            self.scan(slot, &inner, low, (from, to), test, hit, toward)
                        {
                            return Some(found);
                        }
                    }
                    at = if last { low } else { high };
                    if (last && at <= from) || (!last && at >= to) {
                        break;
                    }
                }
            }
            Slot::Leaf(leaf) => {
                let units = &self.leaves[wide(leaf)].units;
                let count = units.len();
                let mut at = if last {
                    start + units.iter().map(|unit| u64::from(unit.len())).sum::<u64>()
                } else {
                    start
                };
                for step in 0..count {
                    let unit = &units[if last { count - 1 - step } else { step }];
                    let (low, high) = if last {
                        (at - u64::from(unit.len()), at)
                    } else {
                        (at, at + u64::from(unit.len()))
                    };
                    let entered = matches!(toward, Toward::First { starts: true }) && low < from;
                    if high > from && low < to && !entered {
                        let found = if tag.empty() {
                            hit(unit)
                        } else {
                            let mut unit = unit.clone();
                            tag.apply(&mut unit);
                            hit(&unit)
                        };
                        if found {
                            return Some(if last { high.min(to) } else { low.max(from) });
                        }
                    }
                    at = if last { low } else { high };
                    if (last && at <= from) || (!last && at >= to) {
                        break;
                    }
                }
            }
        }
        None
    }

    /// Visit the runs holding the items `measure` counts in `from..to`: each run (its tags not
    /// applied), the tags over it, and the offset and count of its items in the range.
    pub fn each(
        &self,
        measure: &dyn Fn(&U::Sum) -> u64,
        (from, to): (u64, u64),
        visit: &mut Visit<'_, U>,
    ) {
        let mut skip = from;
        let mut left = to.saturating_sub(from);
        self.walk(
            Slot::Node(self.root),
            &self.tag,
            measure,
            &mut skip,
            &mut left,
            visit,
        );
    }

    fn walk(
        &self,
        slot: Slot,
        tag: &U::Tag,
        measure: &dyn Fn(&U::Sum) -> u64,
        skip: &mut u64,
        left: &mut u64,
        visit: &mut Visit<'_, U>,
    ) {
        if self.stub(slot) {
            self.fault.set(slot);
            *left = 0;
            return;
        }
        match slot {
            Slot::Node(node) => {
                let held = &self.nodes[wide(node)];
                for ((child, sum), own) in held.children.iter().zip(&held.sums).zip(&held.tags) {
                    if *left == 0 {
                        break;
                    }
                    let here = measure(&tag.under(*sum));
                    if *skip >= here {
                        *skip -= here;
                        continue;
                    }
                    let mut inner = *own;
                    inner.absorb(tag);
                    let slot = if held.leaves {
                        Slot::Leaf(*child)
                    } else {
                        Slot::Node(*child)
                    };
                    self.walk(slot, &inner, measure, skip, left, visit);
                }
            }
            Slot::Leaf(leaf) => {
                for unit in &self.leaves[wide(leaf)].units {
                    if *left == 0 {
                        break;
                    }
                    let here = measure(&tag.under(unit.sum()));
                    if *skip >= here {
                        *skip -= here;
                        continue;
                    }
                    let take = (here - *skip).min(*left);
                    visit(
                        unit,
                        tag,
                        u32::try_from(*skip).unwrap_or(u32::MAX),
                        u32::try_from(take).unwrap_or(u32::MAX),
                    );
                    *left -= take;
                    *skip = 0;
                }
            }
        }
    }

    /// Apply `write` to the items at positions `from..to`.
    pub fn write(&mut self, from: u64, to: u64, write: &mut Write<'_, U>) {
        let total = self.sum_of(self.root).items();
        if let Write::Tag(tag) = write
            && from == 0
            && to >= total
        {
            self.tag.absorb(tag);
            return;
        }
        if from >= to {
            return;
        }
        if !self.tag.empty() {
            let tag = std::mem::take(&mut self.tag);
            self.push(Slot::Node(self.root), &tag);
        }
        let mut left = std::mem::take(&mut self.left);
        self.visit(self.root, (from, to), write, &mut left);
        for leaf in left.emptied.drain(..) {
            if let Some(node) = self.drop_leaf(leaf) {
                left.nodes.push(node);
            }
        }
        for leaf in left.grown.drain(..) {
            if self.leaves[wide(leaf)].units.len() > U::CAP {
                self.split_leaf(
                    leaf,
                    At {
                        leaf,
                        span: 0,
                        item: 0,
                    },
                );
            }
        }
        for leaf in left.thin.drain(..) {
            if let Some(node) = self.mend(leaf) {
                left.nodes.push(node);
            }
        }
        for node in left.nodes.drain(..) {
            self.mend_node(node);
        }
        self.left = left;
        self.shrink();
    }

    /// Join `leaf`, left with under a quarter of its cap, to a sibling of its parent's when the
    /// two hold at most half of it: its next sibling first, else its previous. A leaf the pass
    /// already joined to another is skipped. Answers the parent that lost a child.
    fn mend(&mut self, leaf: u32) -> Option<u32> {
        let held = &self.leaves[wide(leaf)];
        if held.parent == NIL || held.units.len() >= U::CAP / 4 {
            return None;
        }
        let node = held.parent;
        let children = &self.nodes[wide(node)].children;
        let at = index_of(children, leaf);
        let near = [at.checked_sub(1), Some(at + 1)];
        for sibling in near.into_iter().flatten().filter_map(|at| children.get(at)) {
            if self.hollow_leaf(*sibling) {
                return None;
            }
        }
        let fits = |a: u32, b: u32| {
            self.leaves[wide(a)].units.len() + self.leaves[wide(b)].units.len() <= U::CAP / 2
        };
        let at = if at + 1 < children.len() && fits(leaf, children[at + 1]) {
            at
        } else if at > 0 && fits(children[at - 1], leaf) {
            at - 1
        } else {
            return None;
        };
        self.join(node, at);
        Some(node)
    }

    /// [`Self::mend`] for `node` and each node above it a join leaves under a quarter of its
    /// children: joined to a sibling node when the two name at most half of them. A node a join
    /// or a drop emptied, and the root, are left.
    fn mend_node(&mut self, mut node: u32) {
        loop {
            let held = &self.nodes[wide(node)];
            if node == self.root
                || held.children.is_empty()
                || held.children.len() >= NODE_CHILDREN / 4
            {
                return;
            }
            let parent = held.parent;
            let siblings = &self.nodes[wide(parent)].children;
            let at = index_of(siblings, node);
            let near = [at.checked_sub(1), Some(at + 1)];
            for sibling in near.into_iter().flatten().filter_map(|at| siblings.get(at)) {
                if self.hollow(*sibling) {
                    return;
                }
            }
            let fits = |a: u32, b: u32| {
                self.nodes[wide(a)].children.len() + self.nodes[wide(b)].children.len()
                    <= NODE_CHILDREN / 2
            };
            let at = if at + 1 < siblings.len() && fits(node, siblings[at + 1]) {
                at
            } else if at > 0 && fits(siblings[at - 1], node) {
                at - 1
            } else {
                return;
            };
            self.adjoin(parent, at);
            node = parent;
        }
    }

    /// Move the children of `node`'s child node `at + 1` onto its child node `at`, with the tags
    /// pending over each pushed into it, and free the emptied node.
    fn adjoin(&mut self, node: u32, at: usize) {
        let (left, right) = {
            let held = &self.nodes[wide(node)];
            (held.children[at], held.children[at + 1])
        };
        for (index, child) in [(at, left), (at + 1, right)] {
            let tag = std::mem::take(&mut self.nodes[wide(node)].tags[index]);
            self.push(Slot::Node(child), &tag);
        }
        let held = &mut self.nodes[wide(right)];
        let children = std::mem::take(&mut held.children);
        let sums = std::mem::take(&mut held.sums);
        let tags = std::mem::take(&mut held.tags);
        let leaves = held.leaves;
        for child in &children {
            if leaves {
                let leaf = &mut self.leaves[wide(*child)];
                leaf.parent = left;
                leaf.dirty = true;
            } else {
                let moved = &mut self.nodes[wide(*child)];
                moved.parent = left;
                moved.dirty = true;
            }
        }
        let held = &mut self.nodes[wide(left)];
        held.children.extend(children);
        held.sums.extend(sums);
        held.tags.extend(tags);
        held.dirty = true;
        let parent = &mut self.nodes[wide(node)];
        parent.children.remove(at + 1);
        parent.sums.remove(at + 1);
        parent.tags.remove(at + 1);
        self.free_nodes.push(right);
        self.freed.push(Slot::Node(right));
        let sum = self.sum_of(left);
        let parent = &mut self.nodes[wide(node)];
        parent.sums[at] = sum;
        parent.dirty = true;
        self.lift(node);
    }

    /// Move the runs of `node`'s child `at + 1` onto its child `at`, both leaves, with the tags
    /// pending over each pushed into it, and free the emptied leaf.
    fn join(&mut self, node: u32, at: usize) {
        let (left, right) = {
            let held = &self.nodes[wide(node)];
            (held.children[at], held.children[at + 1])
        };
        for (index, leaf) in [(at, left), (at + 1, right)] {
            let tag = std::mem::take(&mut self.nodes[wide(node)].tags[index]);
            self.push(Slot::Leaf(leaf), &tag);
        }
        let units = std::mem::take(&mut self.leaves[wide(right)].units);
        for unit in &units {
            self.refile(unit.key(), unit.last(), left);
        }
        let next = self.leaves[wide(right)].next;
        let held = &mut self.leaves[wide(left)];
        let seam = held.units.len();
        held.units.extend(units);
        if seam > 0 && held.units[seam - 1].continues(&held.units[seam]) {
            let joined = held.units.remove(seam);
            held.units[seam - 1].absorb(&joined);
            self.units -= 1;
        }
        held.next = next;
        if next != NIL {
            self.leaves[wide(next)].prev = left;
        }
        let parent = &mut self.nodes[wide(node)];
        parent.children.remove(at + 1);
        parent.sums.remove(at + 1);
        parent.tags.remove(at + 1);
        self.leaves[wide(right)].parent = NIL;
        self.free_leaves.push(right);
        self.freed.push(Slot::Leaf(right));
        self.refresh(left);
    }

    fn visit(
        &mut self,
        node: u32,
        (from, to): (u64, u64),
        write: &mut Write<'_, U>,
        left: &mut Left,
    ) {
        #[cfg(feature = "bench")]
        self.step();
        if self.hollow(node) {
            return;
        }
        let leaves = self.nodes[wide(node)].leaves;
        let mut at = 0u64;
        let count = self.nodes[wide(node)].children.len();
        for index in 0..count {
            let held = &self.nodes[wide(node)];
            let (child, sum) = (held.children[index], held.sums[index]);
            let end = at + sum.items();
            if end > from && at < to {
                if let (Write::Tag(tag), true) = (&*write, from <= at && end <= to) {
                    let tag = *tag;
                    let held = &mut self.nodes[wide(node)];
                    held.tags[index].absorb(&tag);
                    held.sums[index] = tag.under(held.sums[index]);
                    held.dirty = true;
                } else {
                    if self.hollow_child(child, leaves) {
                        return;
                    }
                    let own = std::mem::take(&mut self.nodes[wide(node)].tags[index]);
                    let range = (from.max(at) - at, to.min(end) - at);
                    let fresh = if leaves {
                        self.push(Slot::Leaf(child), &own);
                        self.change(child, range, write, left);
                        self.leaf_sum(child)
                    } else {
                        self.push(Slot::Node(child), &own);
                        self.visit(child, range, write, left);
                        self.sum_of(child)
                    };
                    let held = &mut self.nodes[wide(node)];
                    held.sums[index] = fresh;
                    held.dirty = true;
                }
            }
            at = end;
            if at >= to {
                break;
            }
        }
    }

    fn change(
        &mut self,
        leaf: u32,
        (from, to): (u64, u64),
        write: &mut Write<'_, U>,
        left: &mut Left,
    ) {
        #[cfg(feature = "bench")]
        self.step();
        let low = self.place_of(leaf, from);
        let low = self.cut_in(low);
        let high = self.place_of(leaf, to);
        let high = self.cut_in(high);
        let (start, end) = (wide(low.span), wide(high.span));
        let mut removed = 0;
        let held = &mut self.leaves[wide(leaf)];
        held.dirty = true;
        match write {
            Write::Tag(tag) => {
                for unit in &mut held.units[start..end] {
                    tag.apply(unit);
                }
            }
            Write::Change(change) => {
                for unit in &mut held.units[start..end] {
                    change(unit);
                }
            }
            Write::Remove => {
                removed = end - start;
                if U::INDEXED {
                    for unit in &held.units[start..end] {
                        self.index.remove(&unit.key(), &unit.last());
                    }
                }
                held.units.drain(start..end);
            }
        }
        self.units -= removed;
        // Only runs the write touched, and their neighbours, can newly continue each other.
        let mut index = start.saturating_sub(1);
        let mut stop = if removed == 0 { end } else { start };
        while index + 1 < held.units.len() && index <= stop {
            if held.units[index].continues(&held.units[index + 1]) {
                let next = held.units.remove(index + 1);
                held.units[index].absorb(&next);
                self.units -= 1;
                stop = stop.saturating_sub(1);
            } else {
                index += 1;
            }
        }
        let (len, empty) = (held.units.len(), held.units.is_empty());
        if removed > 0 && U::INDEXED {
            for unit in &self.leaves[wide(leaf)].units {
                self.index.insert(unit.key(), leaf);
            }
        }
        if empty {
            left.emptied.push(leaf);
        } else if len > U::CAP {
            left.grown.push(leaf);
        } else if len < U::CAP / 4 {
            left.thin.push(leaf);
        }
    }

    /// The insertion point before item `item` of `leaf`, counted from the leaf's start.
    fn place_of(&self, leaf: u32, item: u64) -> At {
        let mut start = 0u64;
        for (span, unit) in self.leaves[wide(leaf)].units.iter().enumerate() {
            let len = u64::from(unit.len());
            if item < start + len {
                return At {
                    leaf,
                    span: narrow(span),
                    item: u32::try_from(item - start).unwrap_or(u32::MAX),
                };
            }
            start += len;
        }
        At {
            leaf,
            span: narrow(self.leaves[wide(leaf)].units.len()),
            item: 0,
        }
    }

    /// Whether the leaf under `node` is the tree's only one: every node from it up holds one
    /// child.
    fn alone(&self, mut node: u32) -> bool {
        while node != NIL {
            let held = &self.nodes[wide(node)];
            if held.children.len() != 1 {
                return false;
            }
            node = held.parent;
        }
        true
    }

    /// Take an emptied leaf out of the tree, and every node it empties. Answers the node that
    /// lost a child and still holds others.
    fn drop_leaf(&mut self, leaf: u32) -> Option<u32> {
        let (prev, next, parent) = {
            let held = &self.leaves[wide(leaf)];
            (held.prev, held.next, held.parent)
        };
        if self.alone(parent) {
            return None;
        }
        if prev == NIL {
            self.first = next;
        } else {
            self.leaves[wide(prev)].next = next;
        }
        if next != NIL {
            self.leaves[wide(next)].prev = prev;
        }
        self.free_leaves.push(leaf);
        self.freed.push(Slot::Leaf(leaf));
        let mut child = leaf;
        let mut node = parent;
        while node != NIL {
            let held = &mut self.nodes[wide(node)];
            let at = index_of(&held.children, child);
            held.children.remove(at);
            held.sums.remove(at);
            held.tags.remove(at);
            held.dirty = true;
            if !held.children.is_empty() {
                self.lift(node);
                return Some(node);
            }
            let parent = held.parent;
            self.free_nodes.push(node);
            self.freed.push(Slot::Node(node));
            child = node;
            node = parent;
        }
        None
    }

    /// Collapse a root over one node into that node.
    fn shrink(&mut self) {
        loop {
            let held = &self.nodes[wide(self.root)];
            if held.leaves || held.children.len() != 1 {
                return;
            }
            let (child, own) = (held.children[0], held.tags[0]);
            if self.hollow(child) {
                return;
            }
            let mut tag = own;
            tag.absorb(&self.tag);
            self.tag = tag;
            self.free_nodes.push(self.root);
            self.freed.push(Slot::Node(self.root));
            self.nodes[wide(child)].parent = NIL;
            self.nodes[wide(child)].dirty = true;
            self.root = child;
            self.levels -= 1;
        }
    }

    /// The root node.
    #[must_use]
    pub const fn root(&self) -> u32 {
        self.root
    }

    /// The tag pending over the whole tree.
    #[must_use]
    pub const fn tag(&self) -> U::Tag {
        self.tag
    }

    /// A node's children, their sums and their tags.
    #[must_use]
    pub fn node(&self, node: u32) -> Branch<'_, U> {
        let held = &self.nodes[wide(node)];
        Branch {
            children: &held.children,
            sums: &held.sums,
            tags: &held.tags,
            leaves: held.leaves,
        }
    }

    #[must_use]
    pub fn leaf(&self, leaf: u32) -> &[U] {
        &self.leaves[wide(leaf)].units
    }

    /// Whether a slot changed since its owner last wrote it out, and that it now has.
    #[must_use]
    pub fn dirty(&self, slot: Slot) -> bool {
        match slot {
            Slot::Leaf(leaf) => self.leaves[wide(leaf)].dirty,
            Slot::Node(node) => self.nodes[wide(node)].dirty,
        }
    }

    /// Mark `slot` changed, and every node above it, so its owner writes them out again.
    pub fn soil(&mut self, slot: Slot) {
        let mut node = match slot {
            Slot::Leaf(leaf) => {
                let held = &mut self.leaves[wide(leaf)];
                held.dirty = true;
                held.parent
            }
            Slot::Node(node) => node,
        };
        while node != NIL {
            let held = &mut self.nodes[wide(node)];
            held.dirty = true;
            node = held.parent;
        }
    }

    pub fn clean(&mut self, slot: Slot) {
        match slot {
            Slot::Leaf(leaf) => self.leaves[wide(leaf)].dirty = false,
            Slot::Node(node) => self.nodes[wide(node)].dirty = false,
        }
    }

    /// The slots emptied since the last call.
    pub fn freed(&mut self) -> Vec<Slot> {
        std::mem::take(&mut self.freed)
    }
}
