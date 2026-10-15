//! A sequence container's order tree (architecture v2 §3.1): every placement, live and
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
use crate::id::Id;
use crate::tree::{At, Laid, Slot, Tree, Write};

use super::run::Run;
use super::store::{Key, Nodes, Page, Position};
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

#[derive(Clone)]
pub enum Body {
    Leaf(Vec<Run>),
    Branch(Vec<Child>),
}

/// A child as its parent's page names it: its exact key, its summary and the tags pending over
/// it.
#[derive(Clone, Debug)]
pub struct Child {
    pub key: Key,
    pub summary: Summary,
    pub lazy: Lazy,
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

/// A slot's last page: its key, the item its position is anchored on, and the parent position
/// it named.
#[derive(Clone, Debug)]
struct Stored {
    key: Key,
    anchor: Id,
    under: Option<(u8, Id)>,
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
        }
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

    /// The first position at or after `from` that no drop took out (FIX 2's read-through).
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

    /// Write every node changed since the last persist as a page at the store's version, and
    /// retire the pages the tree stopped holding: the tree's top as its parent would name it.
    pub fn persist(&mut self, nodes: &mut dyn Nodes) -> Result<Option<Child>, Error> {
        for slot in self.tree.freed() {
            if let Some(stored) = self.stored(slot).cloned() {
                nodes.retire(&stored.key)?;
                self.keep(slot, None);
            }
        }
        let total = self.tree.total();
        if total.total == 0 {
            return Ok(None);
        }
        let root = self.tree.root();
        let level = self.tree.height() - 1;
        let key = self.store(nodes, Slot::Node(root), level, None)?;
        Ok(Some(Child {
            key,
            summary: total,
            lazy: self.tree.tag(),
        }))
    }

    fn store(
        &mut self,
        nodes: &mut dyn Nodes,
        slot: Slot,
        level: u8,
        parent: Option<(u8, Id)>,
    ) -> Result<Key, Error> {
        let anchor = self
            .anchor(slot)
            .ok_or_else(|| Error::mismatch("an order node with no item to anchor on"))?;
        if let Some(stored) = self.stored(slot) {
            if !self.tree.dirty(slot) && stored.anchor == anchor && stored.under == parent {
                return Ok(stored.key.clone());
            }
        }
        let body = match slot {
            Slot::Leaf(leaf) => Body::Leaf(self.tree.leaf(leaf).to_vec()),
            Slot::Node(node) => {
                let branch = self.tree.node(node);
                let leaves = branch.leaves;
                let held: Vec<(u32, Summary, Lazy)> = branch
                    .children
                    .iter()
                    .zip(branch.sums)
                    .zip(branch.tags)
                    .map(|((child, sum), tag)| (*child, *sum, *tag))
                    .collect();
                let mut out = Vec::with_capacity(held.len());
                for (child, summary, lazy) in held {
                    let child = if leaves {
                        Slot::Leaf(child)
                    } else {
                        Slot::Node(child)
                    };
                    let key = self.store(nodes, child, level - 1, Some((level, anchor)))?;
                    out.push(Child { key, summary, lazy });
                }
                Body::Branch(out)
            }
        };
        let page = OrderPage {
            position: self.position(level, &anchor),
            parent: parent.map(|(level, anchor)| self.position(level, &anchor)),
            body,
        };
        let key = nodes.write(Page::Order(page))?;
        if let Some(old) = self.stored(slot).map(|stored| stored.key.clone()) {
            if old != key {
                nodes.retire(&old)?;
            }
        }
        self.keep(
            slot,
            Some(Stored {
                key: key.clone(),
                anchor,
                under: parent,
            }),
        );
        self.tree.clean(slot);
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
        let Slot::Node(root) = root else {
            return Err(Error::mismatch("an order top that is a leaf"));
        };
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
    fn load(
        &mut self,
        nodes: &dyn Nodes,
        key: &Key,
        under: Option<(u8, Id)>,
    ) -> Result<Slot, Error> {
        let page = nodes.read(key)?;
        let page = page.order()?;
        let anchor = Id::decode(&page.position.anchor)
            .ok_or_else(|| Error::mismatch("an order page anchored on no id"))?;
        let stored = Some(Stored {
            key: key.clone(),
            anchor,
            under,
        });
        match &page.body {
            Body::Leaf(runs) => {
                self.leaves.push(runs.clone());
                self.stored_leaves.push(stored);
                Ok(Slot::Leaf(
                    u32::try_from(self.leaves.len() - 1).unwrap_or(u32::MAX),
                ))
            }
            Body::Branch(children) => {
                let handle = self.nodes.len();
                self.nodes.push(Laid {
                    children: Vec::new(),
                    sums: Vec::new(),
                    tags: Vec::new(),
                    leaves: false,
                });
                self.stored_nodes.push(stored);
                let mut held = Vec::with_capacity(children.len());
                let mut leaves = false;
                for child in children {
                    let slot = self.load(nodes, &child.key, Some((page.position.level, anchor)))?;
                    let child_handle = match slot {
                        Slot::Leaf(leaf) => {
                            leaves = true;
                            leaf
                        }
                        Slot::Node(node) => node,
                    };
                    held.push((child_handle, child.summary, child.lazy));
                }
                self.nodes[handle] = Laid {
                    children: held.iter().map(|child| child.0).collect(),
                    sums: held.iter().map(|child| child.1).collect(),
                    tags: held.iter().map(|child| child.2).collect(),
                    leaves,
                };
                Ok(Slot::Node(u32::try_from(handle).unwrap_or(u32::MAX)))
            }
        }
    }
}

impl OrderPage {
    /// `position opt(parent) (0x00 count run* | 0x01 count (key summary lazy)*)`.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = value::Writer::new();
        self.position.write(&mut out);
        out.option(self.parent.as_ref(), &mut |out, parent| parent.write(out));
        match &self.body {
            Body::Leaf(runs) => {
                out.byte(0);
                out.count(runs.len());
                for run in runs {
                    run.write(&mut out);
                }
            }
            Body::Branch(children) => {
                out.byte(1);
                out.count(children.len());
                for child in children {
                    child.key.write(&mut out);
                    child.summary.write(&mut out);
                    child.lazy.write(&mut out);
                }
            }
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, value::Refusal> {
        let mut reader = value::Reader::new(bytes);
        let position = Position::read(&mut reader)?;
        let parent = reader.option(&mut |reader| Position::read(reader))?;
        let body = if reader.tag(2)? == 0 {
            let count = reader.count()?;
            let mut runs = Vec::with_capacity(count.min(CAP * 2));
            for _ in 0..count {
                runs.push(Run::read(&mut reader)?);
            }
            Body::Leaf(runs)
        } else {
            let count = reader.count()?;
            let mut children = Vec::with_capacity(count.min(CAP * 2));
            for _ in 0..count {
                children.push(Child {
                    key: Key::read(&mut reader)?,
                    summary: Summary::read(&mut reader)?,
                    lazy: Lazy::read(&mut reader)?,
                });
            }
            Body::Branch(children)
        };
        reader.finish()?;
        Ok(Self {
            position,
            parent,
            body,
        })
    }
}
