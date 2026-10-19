//! A sequence container's order tree: every placement, live and
//! tombstoned, in the shared order, held as a counted B-tree of runs in pre-order of the origin
//! tree. Sibling order is the sequence itself: a canonical insert goes right after its visible
//! left, which is where a newest child sits, and a purge removes a run in place, so its children
//! keep the slot inherited keys kept for them.
//!
//! The tree is the walker's run tree (`crate::tree`) over v2's runs: the run-start index to the
//! leaf, the parent-pointer walk for an id's place, run joining, and the lazy delete, retract and
//! `named` tags a range write leaves on the nodes covering it. It lives in memory; `persist` writes
//! the nodes changed since as pages, the page codec being only the persistence boundary.

use std::sync::Arc;

use crate::error::Error;
use crate::id::{Id, Writer, ID};
use crate::shared::ARC;
use crate::tree::{At, Laid, Slot, Tree, Write};

use super::aliases::Aliases;
use super::pack::Pack;
use super::run::Run;
use super::store::{Key, Nodes, Page, Position, BUDGET};
use super::summary::{Lazy, Summary};

/// Children a page names at most, as the tree's leaves and nodes hold them.
pub const CAP: usize = 64;

/// A node as its page holds it.
#[derive(Clone)]
pub struct OrderPage {
    pub position: Position,
    /// The parent node's position.
    pub parent: Option<Position>,
    pub body: Body,
}

/// A page's body: a group of consecutive sibling leaves, each its runs in order, or a node's
/// children.
#[derive(Clone)]
pub enum Body {
    Leaf(Vec<Vec<Run>>),
    Branch(Vec<Child>),
}

/// A child as its parent's page names it: its exact key (a leaf's, its group's), its summary,
/// the tags pending over it, a leaf's encoded size (none for a node), which groups leaves without
/// reading them, and the item it is anchored on where its key's position is anchored elsewhere
/// (a leaf after the first of its group).
#[derive(Clone, Debug)]
pub struct Child {
    pub key: Key,
    pub summary: Summary,
    pub lazy: Lazy,
    pub bytes: u64,
    pub anchor: Option<Id>,
}

/// One item where it stands: the items and visible items before it, its run with every tag over
/// it applied, its offset in the run, and its place in the tree (a cursor, good until the next
/// write).
#[derive(Clone, Debug)]
pub struct Spot {
    pub total: u64,
    pub visible: u64,
    pub run: Run,
    pub offset: u32,
    pub at: At,
    /// The tags over its leaf.
    pub lazy: Lazy,
}

impl Spot {
    #[must_use]
    pub fn id(&self) -> Id {
        self.run.first.add(self.offset)
    }

    #[must_use]
    pub const fn depth(&self) -> u32 {
        self.run.depth + self.offset
    }

    /// The tag that placed the item.
    #[must_use]
    pub const fn tag(&self) -> super::tag::Tag {
        self.run.tag(self.offset)
    }

    /// The item's parent: its run's parent for the first item, the item before it otherwise.
    #[must_use]
    pub fn parent(&self) -> Option<Id> {
        if self.offset == 0 {
            self.run.parent
        } else {
            Some(self.run.first.add(self.offset - 1))
        }
    }
}

/// A slot's last page: its key (a leaf's group's), the item it is anchored on (its own: a leaf's
/// group is anchored on its first leaf's), the parent it named, a leaf's encoded size, and how
/// many leaves its page holds.
#[derive(Clone, Debug)]
struct Stored {
    key: Key,
    anchor: Id,
    under: Option<(u8, Id)>,
    bytes: u64,
    group: usize,
}

/// The leaves of one stored page, and its last page while that still stands for them.
struct Group {
    leaves: Vec<u32>,
    kept: Option<Key>,
}

/// What a persist retires, and what it writes: a key it writes again (a group at the position
/// and version it retires) stays.
#[derive(Default)]
struct Retiring {
    retired: Vec<Key>,
    written: rustc_hash::FxHashSet<Key>,
}

/// The item a page's position is anchored on.
fn anchor_of(position: &Position) -> Result<Id, Error> {
    Id::decode(&position.anchor).ok_or_else(|| Error::mismatch("an order page anchored on no id"))
}

/// One container's order tree.
#[derive(Clone)]
pub struct Order {
    pub container: u32,
    tree: Tree<Run>,
    #[expect(
        clippy::rc_buffer,
        reason = "a persist grows the records in place, and a clone shares them"
    )]
    leaves: Arc<Vec<Option<Stored>>>,
    #[expect(
        clippy::rc_buffer,
        reason = "a persist grows the records in place, and a clone shares them"
    )]
    nodes: Arc<Vec<Option<Stored>>>,
    /// The field's reclaims, which a run's author is read through (`author`).
    pub aliases: Aliases,
}

impl Default for Order {
    fn default() -> Self {
        Self::new(0)
    }
}

impl std::fmt::Debug for Order {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Order")
            .field("container", &self.container)
            .field("total", &self.total())
            .field("visible", &self.visible())
            .finish_non_exhaustive()
    }
}

fn wide(value: u32) -> usize {
    value as usize
}

impl Order {
    #[must_use]
    pub fn new(container: u32) -> Self {
        Self {
            container,
            tree: Tree::new(),
            leaves: Arc::new(Vec::new()),
            nodes: Arc::new(Vec::new()),
            aliases: Aliases::default(),
        }
    }

    /// The writer whose own `run` is: its author, or the writer a reclaim moved its frame to.
    #[must_use]
    pub fn author(&self, run: &Run) -> Writer {
        self.aliases.of(run.author())
    }

    /// The runs the order holds.
    #[must_use]
    pub const fn units(&self) -> usize {
        self.tree.units()
    }

    /// The heap one write to the order copies while a clone still holds it.
    #[must_use]
    pub fn fork(&self) -> usize {
        self.tree.fork()
    }

    /// The heap the order holds beside its own size: its tree, and the page each slot last
    /// stood in, named by an anchor of its own.
    #[must_use]
    pub fn heap(&self) -> usize {
        self.tree.heap()
            + (self.leaves.len() + self.nodes.len()) * (size_of::<Option<Stored>>() + ARC + ID)
            + 2 * (ARC + size_of::<Vec<Option<Stored>>>())
            + self.aliases.heap()
    }

    #[must_use]
    pub fn total(&self) -> u64 {
        self.tree.total().total
    }

    #[must_use]
    pub fn visible(&self) -> u64 {
        self.tree.total().visible
    }

    /// Nodes walks stepped onto so far.
    #[must_use]
    pub fn reads(&self) -> u64 {
        self.tree.steps()
    }

    /// The tree's height in levels, its leaves one.
    #[must_use]
    pub fn height(&self) -> u8 {
        self.tree.height()
    }

    /// The item at `at` with every tag over it applied, given the sum before its run and the
    /// tags over its leaf.
    fn spot(&self, at: At, before: &Summary, lazy: &Lazy) -> Spot {
        let mut run = self.tree.span(at).clone();
        lazy.apply(&mut run);
        let offset = u64::from(at.item);
        Spot {
            total: before.total + offset,
            visible: before.visible + if run.visible() { offset } else { 0 },
            run,
            offset: at.item,
            at,
            lazy: *lazy,
        }
    }

    /// The first position in `cursor.total + 1..to` whose run `hit` accepts: a scan of the
    /// cursor's leaf, then a descent from where it ends.
    pub fn find_from(
        &self,
        cursor: &Spot,
        to: u64,
        test: &dyn Fn(&Summary) -> bool,
        hit: &dyn Fn(&Run) -> bool,
    ) -> Result<Option<u64>, Error> {
        let units = self.tree.leaf(cursor.at.leaf);
        let mut position = cursor.total + 1;
        let mut first = cursor.offset + 1;
        for unit in &units[cursor.at.span as usize..] {
            if position >= to {
                return Ok(None);
            }
            if first < unit.len {
                let found = if cursor.lazy.empty() {
                    hit(unit)
                } else {
                    let mut run = unit.clone();
                    cursor.lazy.apply(&mut run);
                    hit(&run)
                };
                if found {
                    return Ok(Some(position));
                }
                position += u64::from(unit.len - first);
            }
            first = 0;
        }
        self.find(position, to, test, hit, false)
    }

    /// The item at `total`, past the cursor: read off the cursor's leaf when it holds it.
    pub fn seek_from(&self, cursor: &Spot, total: u64) -> Result<Option<Spot>, Error> {
        let units = self.tree.leaf(cursor.at.leaf);
        let mut position = cursor.total - u64::from(cursor.offset);
        let mut visible = cursor.visible
            - if cursor.run.visible() {
                u64::from(cursor.offset)
            } else {
                0
            };
        for (index, unit) in units.iter().enumerate().skip(cursor.at.span as usize) {
            let len = u64::from(unit.len);
            if total < position + len {
                if total <= cursor.total {
                    break;
                }
                let mut run = unit.clone();
                cursor.lazy.apply(&mut run);
                let offset = total - position;
                let shown = run.visible();
                return Ok(Some(Spot {
                    total,
                    visible: visible + if shown { offset } else { 0 },
                    run,
                    offset: u32::try_from(offset).unwrap_or(u32::MAX),
                    at: At {
                        leaf: cursor.at.leaf,
                        span: u32::try_from(index).unwrap_or(u32::MAX),
                        item: u32::try_from(offset).unwrap_or(u32::MAX),
                    },
                    lazy: cursor.lazy,
                }));
            }
            let shown = if cursor.lazy.empty() {
                unit.visible()
            } else {
                let mut run = unit.clone();
                cursor.lazy.apply(&mut run);
                run.visible()
            };
            if shown {
                visible += len;
            }
            position += len;
        }
        self.seek(total)
    }

    /// The item at `total`.
    pub fn seek(&self, total: u64) -> Result<Option<Spot>, Error> {
        Ok(self
            .tree
            .seek(&|sum| sum.total, total)
            .map(|found| self.spot(found.at, &found.before, &found.tag)))
    }

    /// The `rank`-th visible item.
    pub fn seek_visible(&self, rank: u64) -> Result<Option<Spot>, Error> {
        Ok(self
            .tree
            .seek(&|sum| sum.visible, rank)
            .map(|found| self.spot(found.at, &found.before, &found.tag)))
    }

    /// Visible items before position `total`.
    pub fn visible_before(&self, total: u64) -> Result<u64, Error> {
        Ok(match self.seek(total)? {
            Some(spot) => spot.visible,
            None => self.visible(),
        })
    }

    /// Where `id` stands, through the run-start index and the walk up the parents.
    pub fn locate(&self, id: &Id) -> Result<Option<Spot>, Error> {
        Ok(self.tree.find(*id).map(|at| {
            let (before, lazy) = self.tree.prefix(at);
            self.spot(at, &before, &lazy)
        }))
    }

    /// The first position in `from..to` whose run `hit` accepts, descending only into subtrees
    /// whose summary `test` accepts. With `starts`, a run the range enters in its middle is
    /// passed over.
    pub fn find(
        &self,
        from: u64,
        to: u64,
        test: &dyn Fn(&Summary) -> bool,
        hit: &dyn Fn(&Run) -> bool,
        starts: bool,
    ) -> Result<Option<u64>, Error> {
        Ok(self.tree.search((from, to), test, hit, starts))
    }

    /// The end of the subtree of the item at `spot`: the first run that starts after it no
    /// deeper than it.
    pub fn end(&self, spot: &Spot) -> Result<u64, Error> {
        let depth = spot.depth();
        Ok(self
            .find(
                spot.total + 1,
                self.total(),
                &|summary| summary.depth <= depth,
                &|run| run.depth <= depth,
                true,
            )?
            .unwrap_or_else(|| self.total()))
    }

    /// The first position at or after `from` that no drop took out (a right origin's read-through).
    pub fn undropped(&self, from: u64) -> Result<u64, Error> {
        Ok(self
            .find(
                from,
                self.total(),
                &|summary| summary.undropped > 0,
                &|run| run.dropped.is_none(),
                false,
            )?
            .unwrap_or_else(|| self.total()))
    }

    /// Insert `run` right after the item `after` names (the container's start when none): a
    /// cursor a read of this version made.
    pub fn insert_after(&mut self, after: Option<&Spot>, run: Run) -> Result<(), Error> {
        let at = match after {
            Some(spot) => self.tree.after(spot.at),
            None => self.tree.start(),
        };
        self.tree.insert(at, run);
        Ok(())
    }

    pub fn tag(&mut self, from: u64, to: u64, lazy: Lazy) -> Result<(), Error> {
        self.tree.write(from, to, &mut Write::Tag(lazy));
        Ok(())
    }

    pub fn update(
        &mut self,
        from: u64,
        to: u64,
        change: &mut dyn FnMut(&mut Run),
    ) -> Result<(), Error> {
        self.tree.write(from, to, &mut Write::Change(change));
        Ok(())
    }

    pub fn remove(&mut self, from: u64, to: u64) -> Result<(), Error> {
        self.tree.write(from, to, &mut Write::Remove);
        Ok(())
    }

    /// Every run in order, each with the tags over it applied: a whole-tree walk, for a
    /// snapshot or a harness's check.
    pub fn runs(&self) -> Result<Vec<Run>, Error> {
        Ok(self.tree.runs())
    }

    /// The visible items `from..to`, as id-consecutive pieces in order: each one's first id
    /// and length.
    pub fn pieces(&self, from: u64, to: u64, out: &mut dyn FnMut(Id, u32)) {
        self.tree.each(
            &|sum| sum.visible,
            (from, to),
            &mut |run, _, offset, count| {
                out(run.first.add(offset), count);
            },
        );
    }

    fn position(&self, level: u8, anchor: &Id) -> Position {
        Position {
            tree: super::store::Tree::Order,
            container: self.container,
            level,
            anchor: Arc::from(&anchor.bytes()[..]),
        }
    }

    fn stored(&self, slot: Slot) -> Option<&Stored> {
        match slot {
            Slot::Leaf(leaf) => self.leaves.get(wide(leaf)),
            Slot::Node(node) => self.nodes.get(wide(node)),
        }
        .and_then(Option::as_ref)
    }

    fn keep(&mut self, slot: Slot, stored: Option<Stored>) {
        let (table, handle) = match slot {
            Slot::Leaf(leaf) => (Arc::make_mut(&mut self.leaves), leaf),
            Slot::Node(node) => (Arc::make_mut(&mut self.nodes), node),
        };
        if table.len() <= wide(handle) {
            table.resize(wide(handle) + 1, None);
        }
        table[wide(handle)] = stored;
    }

    /// The item a slot's position is anchored on: the one its last page was, while it still
    /// holds it, else its first item.
    fn anchor(&self, slot: Slot) -> Option<Id> {
        let held = self.stored(slot).map(|stored| stored.anchor);
        if let (false, Some(anchor)) = (self.tree.dirty(slot), held) {
            return Some(anchor);
        }
        match slot {
            Slot::Leaf(leaf) => {
                let units = self.tree.leaf(leaf);
                if let Some(anchor) =
                    held.filter(|anchor| units.iter().any(|run| run.offset(anchor).is_some()))
                {
                    return Some(anchor);
                }
                units.first().map(|run| run.first)
            }
            Slot::Node(node) => {
                let branch = self.tree.node(node);
                let leaves = branch.leaves;
                let mut first = None;
                for child in branch.children {
                    let child = if leaves {
                        Slot::Leaf(*child)
                    } else {
                        Slot::Node(*child)
                    };
                    let anchor = self.anchor(child);
                    if anchor.is_some() && anchor == held {
                        return held;
                    }
                    first = first.or(anchor);
                }
                first
            }
        }
    }

    /// Write every node changed since the last persist as a page at the store's version,
    /// consecutive sibling leaves grouped into pages of about `BUDGET` bytes, and retire the pages
    /// the tree stopped holding: the tree's top as its parent would name it.
    pub fn persist(&mut self, nodes: &mut dyn Nodes) -> Result<Option<Child>, Error> {
        let mut retiring = Retiring::default();
        for slot in self.tree.freed() {
            if let Some(stored) = self.stored(slot).cloned() {
                retiring.retired.push(stored.key);
                self.keep(slot, None);
            }
        }
        let total = self.tree.total();
        let top = if total.total == 0 {
            None
        } else {
            let root = self.tree.root();
            let level = self.tree.height() - 1;
            let key = self.store(nodes, root, level, None, &mut retiring)?;
            Some(Child {
                key,
                summary: total,
                lazy: self.tree.tag(),
                bytes: 0,
                anchor: None,
            })
        };
        let mut seen = rustc_hash::FxHashSet::default();
        for key in retiring.retired {
            if !retiring.written.contains(&key) && seen.insert(key.clone()) {
                nodes.retire(&key)?;
            }
        }
        Ok(top)
    }

    /// The bytes its leaves' pages encode to, counted until they pass `limit`.
    #[must_use]
    pub fn content(&self, limit: u64) -> u64 {
        if self.total() == 0 {
            return 0;
        }
        let mut total = 0;
        let mut stack = vec![self.tree.root()];
        while let Some(handle) = stack.pop() {
            if total > limit {
                break;
            }
            let branch = self.tree.node(handle);
            if branch.leaves {
                for leaf in branch.children {
                    total += self.bytes(*leaf);
                }
            } else {
                stack.extend_from_slice(branch.children);
            }
        }
        total
    }

    /// Forget every page the tree was written in, retiring each in `into` when given, so the
    /// next persist writes every node.
    pub fn forget(&mut self, into: Option<&mut dyn Nodes>) -> Result<(), Error> {
        let mut keys = std::collections::BTreeSet::new();
        for stored in self.leaves.iter().chain(self.nodes.iter()).flatten() {
            keys.insert(stored.key.clone());
        }
        self.leaves = Arc::new(Vec::new());
        self.nodes = Arc::new(Vec::new());
        if let Some(into) = into {
            for key in &keys {
                into.retire(key)?;
            }
        }
        Ok(())
    }

    /// A leaf's encoded size: its last page's while it has not changed.
    fn bytes(&self, leaf: u32) -> u64 {
        let slot = Slot::Leaf(leaf);
        if let (false, Some(stored)) = (self.tree.dirty(slot), self.stored(slot)) {
            return stored.bytes;
        }
        Pack::size(self.tree.leaf(leaf))
    }

    /// A node's leaves in stored pages: consecutive leaves, each page as many as fit `BUDGET`
    /// bytes (one at least), and whether a group's last page still stands for it: every leaf of
    /// it unchanged, all of that page and nothing else, under the same parent.
    fn groups(&self, leaves: &[u32], under: Option<(u8, Id)>) -> Vec<Group> {
        let mut out = Vec::new();
        let mut open: Vec<u32> = Vec::new();
        let mut bytes = 0;
        for &leaf in leaves {
            let size = self.bytes(leaf);
            if !open.is_empty() && bytes + size > BUDGET {
                out.push(self.close(std::mem::take(&mut open), under));
                bytes = 0;
            }
            open.push(leaf);
            bytes += size;
        }
        if !open.is_empty() {
            out.push(self.close(open, under));
        }
        out
    }

    fn close(&self, leaves: Vec<u32>, under: Option<(u8, Id)>) -> Group {
        let first = leaves
            .first()
            .and_then(|leaf| self.stored(Slot::Leaf(*leaf)));
        let kept = first
            .filter(|first| {
                first.group == leaves.len()
                    && first.under == under
                    && leaves.iter().all(|leaf| {
                        let slot = Slot::Leaf(*leaf);
                        !self.tree.dirty(slot)
                            && self
                                .stored(slot)
                                .is_some_and(|stored| stored.key == first.key)
                    })
            })
            .map(|first| first.key.clone());
        Group { leaves, kept }
    }

    fn store(
        &mut self,
        nodes: &mut dyn Nodes,
        node: u32,
        level: u8,
        parent: Option<(u8, Id)>,
        retiring: &mut Retiring,
    ) -> Result<Key, Error> {
        let slot = Slot::Node(node);
        let anchor = self
            .anchor(slot)
            .ok_or_else(|| Error::mismatch("an order node with no item to anchor on"))?;
        if let Some(stored) = self.stored(slot) {
            if !self.tree.dirty(slot) && stored.anchor == anchor && stored.under == parent {
                return Ok(stored.key.clone());
            }
        }
        let branch = self.tree.node(node);
        let leaves = branch.leaves;
        let held: Vec<(u32, Summary, Lazy)> = branch
            .children
            .iter()
            .zip(branch.sums)
            .zip(branch.tags)
            .map(|((child, sum), tag)| (*child, *sum, *tag))
            .collect();
        let under = Some((level, anchor));
        let mut children = Vec::with_capacity(held.len());
        if leaves {
            let handles: Vec<u32> = held.iter().map(|child| child.0).collect();
            for group in self.groups(&handles, under) {
                let key = match group.kept {
                    Some(key) => key,
                    None => self.group(nodes, &group.leaves, under, retiring)?,
                };
                let at = anchor_of(&key.position)?;
                for leaf in &group.leaves {
                    let (_, summary, lazy) = held[children.len()];
                    let stored = self.stored(Slot::Leaf(*leaf));
                    let own = stored.map(|stored| stored.anchor);
                    children.push(Child {
                        key: key.clone(),
                        summary,
                        lazy,
                        bytes: stored.map_or(0, |stored| stored.bytes),
                        anchor: own.filter(|own| *own != at),
                    });
                }
            }
        } else {
            for (child, summary, lazy) in held {
                let key = self.store(nodes, child, level - 1, under, retiring)?;
                children.push(Child {
                    key,
                    summary,
                    lazy,
                    bytes: 0,
                    anchor: None,
                });
            }
        }
        let page = OrderPage {
            position: self.position(level, &anchor),
            parent: parent.map(|(level, anchor)| self.position(level, &anchor)),
            body: Body::Branch(children),
        };
        let key = nodes.write(Page::Order(page))?;
        retiring.written.insert(key.clone());
        if let Some(old) = self.stored(slot).map(|stored| stored.key.clone()) {
            retiring.retired.push(old);
        }
        self.keep(
            slot,
            Some(Stored {
                key: key.clone(),
                anchor,
                under: parent,
                bytes: 0,
                group: 1,
            }),
        );
        self.tree.clean(slot);
        Ok(key)
    }

    /// Write `leaves` as one page under `under`: the group's key.
    fn group(
        &mut self,
        nodes: &mut dyn Nodes,
        leaves: &[u32],
        under: Option<(u8, Id)>,
        retiring: &mut Retiring,
    ) -> Result<Key, Error> {
        let mut body = Vec::with_capacity(leaves.len());
        let mut anchors = Vec::with_capacity(leaves.len());
        let mut sizes = Vec::with_capacity(leaves.len());
        for leaf in leaves {
            let own = self
                .anchor(Slot::Leaf(*leaf))
                .ok_or_else(|| Error::mismatch("an order leaf with no item to anchor on"))?;
            anchors.push(own);
            sizes.push(self.bytes(*leaf));
            body.push(self.tree.leaf(*leaf).to_vec());
        }
        let anchor = *anchors
            .first()
            .ok_or_else(|| Error::mismatch("an empty order group"))?;
        let page = OrderPage {
            position: self.position(0, &anchor),
            parent: under.map(|(level, anchor)| self.position(level, &anchor)),
            body: Body::Leaf(body),
        };
        let key = nodes.write(Page::Order(page))?;
        retiring.written.insert(key.clone());
        for ((leaf, own), bytes) in leaves.iter().zip(anchors).zip(sizes) {
            let slot = Slot::Leaf(*leaf);
            if let Some(old) = self.stored(slot).map(|stored| stored.key.clone()) {
                retiring.retired.push(old);
            }
            self.keep(
                slot,
                Some(Stored {
                    key: key.clone(),
                    anchor: own,
                    under,
                    bytes,
                    group: leaves.len(),
                }),
            );
            self.tree.clean(slot);
        }
        Ok(key)
    }

    /// The tree a version's top names, read whole from its pages.
    pub fn open(container: u32, nodes: &dyn Nodes, top: Option<&Child>) -> Result<Self, Error> {
        let mut order = Self::new(container);
        let Some(top) = top else {
            return Ok(order);
        };
        let mut shape = Shape::default();
        let root = shape.load(nodes, &top.key, None)?;
        order.tree = Tree::assemble(shape.leaves, shape.nodes, root, top.lazy);
        order.leaves = Arc::new(shape.stored_leaves);
        order.nodes = Arc::new(shape.stored_nodes);
        Ok(order)
    }
}

/// A tree's shape as its pages hold it, read top down.
#[derive(Default)]
struct Shape {
    leaves: Vec<Vec<Run>>,
    nodes: Vec<Laid<Run>>,
    stored_leaves: Vec<Option<Stored>>,
    stored_nodes: Vec<Option<Stored>>,
}

impl Shape {
    /// The node at `key`, and everything under it: its handle.
    fn load(
        &mut self,
        nodes: &dyn Nodes,
        key: &Key,
        under: Option<(u8, Id)>,
    ) -> Result<u32, Error> {
        let page = nodes.read(key)?;
        let page = page.order()?;
        let anchor = anchor_of(&page.position)?;
        let Body::Branch(children) = &page.body else {
            return Err(Error::mismatch("an order node page holding leaves"));
        };
        let handle = self.nodes.len();
        self.nodes.push(Laid {
            children: Vec::new(),
            sums: Vec::new(),
            tags: Vec::new(),
            leaves: false,
        });
        self.stored_nodes.push(Some(Stored {
            key: key.clone(),
            anchor,
            under,
            bytes: 0,
            group: 1,
        }));
        let level = page.position.level;
        let here = Some((level, anchor));
        let leaves = level == 1;
        let mut held = Vec::with_capacity(children.len());
        let mut at = 0;
        while at < children.len() {
            let named = &children[at];
            if !leaves {
                let child = self.load(nodes, &named.key, here)?;
                held.push((child, named.summary, named.lazy));
                at += 1;
                continue;
            }
            let group = children[at..]
                .iter()
                .take_while(|child| child.key == named.key)
                .count();
            let page = nodes.read(&named.key)?;
            let Body::Leaf(units) = &page.order()?.body else {
                return Err(Error::mismatch("an order leaf key naming a node"));
            };
            if units.len() != group {
                return Err(Error::mismatch(
                    "a group page that its parent names otherwise",
                ));
            }
            for (runs, child) in units.iter().zip(&children[at..at + group]) {
                self.leaves.push(runs.clone());
                self.stored_leaves.push(Some(Stored {
                    key: child.key.clone(),
                    anchor: match child.anchor {
                        Some(anchor) => anchor,
                        None => anchor_of(&child.key.position)?,
                    },
                    under: here,
                    bytes: child.bytes,
                    group,
                }));
                let leaf = u32::try_from(self.leaves.len() - 1).unwrap_or(u32::MAX);
                held.push((leaf, child.summary, child.lazy));
            }
            at += group;
        }
        self.nodes[handle] = Laid {
            children: held.iter().map(|child| child.0).collect(),
            sums: held.iter().map(|child| child.1).collect(),
            tags: held.iter().map(|child| child.2).collect(),
            leaves,
        };
        Ok(u32::try_from(handle).unwrap_or(u32::MAX))
    }
}

impl OrderPage {
    /// `position opt(parent) (0x00 leaves | 0x01 children)`: a group's leaves or a node's
    /// children, each packed (`Pack`).
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = value::Writer::new();
        self.position.write(&mut out);
        out.option(self.parent.as_ref(), &mut |out, parent| parent.write(out));
        match &self.body {
            Body::Leaf(leaves) => {
                out.byte(0);
                Pack::write(&mut out, leaves);
            }
            Body::Branch(children) => {
                out.byte(1);
                Pack::write_children(&mut out, &self.position, children);
            }
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, value::Refusal> {
        let mut reader = value::Reader::new(bytes);
        let position = Position::read(&mut reader)?;
        let parent = reader.option(&mut |reader| Position::read(reader))?;
        let body = if reader.tag(2)? == 0 {
            Body::Leaf(Pack::read(&mut reader)?)
        } else {
            Body::Branch(Pack::read_children(&mut reader, &position)?)
        };
        reader.finish()?;
        Ok(Self {
            position,
            parent,
            body,
        })
    }
}
