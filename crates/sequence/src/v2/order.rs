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
//!
//! A tree opened `lazy` holds its top as a stub and reads a page only when a walk steps into it
//! (`reach`): an item it looks up by id is found through where the store filed its leaf
//! (`Nodes::find`), each hint checked against the pages read; one that leads nowhere reads the
//! tree whole, which alone knows an item absent.

use std::sync::Arc;

use crate::error::{Error, Miss};
use crate::id::{Id, Writer, ID};
use crate::shared::{Map as _, Slab as _, Slots, Sorted, ARC};
use crate::tree::{At, Slot, Tree, Write};

use super::aliases::Aliases;
use super::held::Held;
use super::integrate::Own;
use super::pack::Pack;
use super::run::Run;
use super::store::{Key, Nodes, Page, Position, Span, BUDGET};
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
/// group is anchored on its first leaf's), the parent it named, a leaf's encoded size, how many
/// leaves its page holds and which of them it is.
#[derive(Clone, Debug)]
struct Stored {
    key: Key,
    anchor: Id,
    under: Option<(u8, Id)>,
    bytes: u64,
    group: usize,
    nth: usize,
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

/// A slot as a map value: its handle, and whether it is a node.
const fn code(slot: Slot) -> u32 {
    match slot {
        Slot::Leaf(leaf) => leaf << 1,
        Slot::Node(node) => (node << 1) | 1,
    }
}

const fn slot_of(code: u32) -> Slot {
    if code & 1 == 0 {
        Slot::Leaf(code >> 1)
    } else {
        Slot::Node(code >> 1)
    }
}

/// A page a seek read to find the node above, by its key.
type Read = (Key, Arc<Page>);

/// One container's order tree.
#[derive(Clone)]
pub struct Order {
    pub container: u32,
    tree: Tree<Run>,
    leaves: Slots<Option<Stored>>,
    nodes: Slots<Option<Stored>>,
    /// The tree's summary while its root is a stub.
    top: Option<Summary>,
    /// Each stub by its page's level and anchor.
    stubs: Sorted<(u8, Id), u32>,
    /// Stubs standing in rows a version retired, which the next persist reads and writes again.
    forgotten: Vec<Slot>,
    /// The field's reclaims, which a run's author is read through (`author`).
    pub aliases: Aliases,
    /// Each writer's runs placed as its own past its pin, which a record of that writer at an
    /// older base knows (`Integrate::place`); persisted in the version's tops.
    pub own: Held<Own>,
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
            leaves: Slots::default(),
            nodes: Slots::default(),
            top: None,
            stubs: Sorted::default(),
            forgotten: Vec::new(),
            aliases: Aliases::default(),
            own: Held::default(),
        }
    }

    /// The tree a version's top names, its root a stub: nothing is read until a walk steps in.
    pub fn lazy(container: u32, top: Option<&Child>) -> Result<Self, Error> {
        let mut order = Self::new(container);
        let Some(top) = top else {
            return Ok(order);
        };
        let anchor = anchor_of(&top.key.position)?;
        let level = top.key.position.level;
        order.tree = Tree::lazy(level + 1, top.lazy);
        order.top = Some(top.summary);
        let root = Slot::Node(order.tree.root());
        order.keep(
            root,
            Some(Stored {
                key: top.key.clone(),
                anchor,
                under: None,
                bytes: 0,
                group: 1,
                nth: 0,
            }),
        );
        order.stubs.insert((level, anchor), code(root));
        Ok(order)
    }

    /// Whether every page of the tree is read.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.stubs.is_empty()
    }

    /// Read in what `miss` names: the stub, or the leaf holding the item and the nodes above it,
    /// or, when no hint leads to it, every page, so the tree read whole knows it absent.
    pub fn reach(&mut self, nodes: &dyn Nodes, miss: &Miss) -> Result<(), Error> {
        match miss {
            Miss::Slot(slot) => self.fill(nodes, *slot),
            Miss::Id(id) => self.seek_id(nodes, id),
            Miss::Page(row) => row.read(nodes),
            Miss::Entry(_) | Miss::Placement(_) | Miss::List(_) => {
                Err(Error::mismatch("a directory entry in an order"))
            }
        }
    }

    /// Read every page of the tree.
    pub fn load(&mut self, nodes: &dyn Nodes) -> Result<(), Error> {
        loop {
            let Some(&(_, code)) = self.stubs.all().next() else {
                return Ok(());
            };
            self.fill(nodes, slot_of(code))?;
        }
    }

    /// Before a persist that retires `keys`, which this tree may share with the version that
    /// retired them: read in the path to an item of each, so every slot standing in one is read
    /// or a stub `unshare` sees.
    pub fn reach_rows(&mut self, nodes: &dyn Nodes, keys: &[Key]) -> Result<(), Error> {
        for key in keys {
            if key.position.tree != super::store::Tree::Order
                || key.position.container != self.container
                || self.complete()
            {
                continue;
            }
            let mut at = key.clone();
            let first = loop {
                let page = nodes.read(&at)?;
                match &page.order()?.body {
                    Body::Leaf(leaves) => {
                        break leaves
                            .first()
                            .and_then(|runs| runs.first())
                            .map(|run| run.first)
                    }
                    Body::Branch(children) => match children.first() {
                        Some(child) => at = child.key.clone(),
                        None => break None,
                    },
                }
            };
            if let Some(id) = first {
                self.seek_id(nodes, &id)?;
            }
        }
        Ok(())
    }

    /// The stub standing at `level` and `anchor`, if any.
    fn stubbed(&self, level: u8, anchor: Id) -> Option<Slot> {
        self.stubs
            .below(&(level, anchor))
            .filter(|(at, _)| *at == (level, anchor))
            .map(|(_, code)| slot_of(code))
    }

    /// Read in the leaf holding `id` and the stubs above it: the leaf its store filed it in, that
    /// leaf's parent, and each node above found by its newest page's parent, until one is a stub;
    /// that stub and each below it on the way is read. A hint that leads nowhere, as one filed for
    /// another version's layout may, reads the whole tree: a lookup misses only an item the
    /// version does not hold, which a mismatched page names.
    fn seek_id(&mut self, nodes: &dyn Nodes, id: &Id) -> Result<(), Error> {
        if self.tree.find(*id).is_some() {
            return Ok(());
        }
        let Some((leaf, parent)) = nodes.find(self.container, id)? else {
            return self.load(nodes);
        };
        let mut chain: Vec<(u8, Id, Option<Read>)> = vec![(0, leaf, None), (1, parent, None)];
        let lowest = loop {
            if let Some(at) = chain
                .iter()
                .position(|(level, anchor, _)| self.stubbed(*level, *anchor).is_some())
            {
                break at;
            }
            let last = chain.len() - 1;
            let (level, anchor, _) = chain[last];
            let Some(key) = nodes.latest(&self.position(level, &anchor))? else {
                return self.load(nodes);
            };
            let page = nodes.read(&key)?;
            let Some(above) = page.order()?.parent.clone() else {
                return self.load(nodes);
            };
            chain[last].2 = Some((key, page));
            chain.push((above.level, anchor_of(&above)?, None));
        };
        chain.truncate(lowest + 1);
        for (level, anchor, read) in chain.into_iter().rev() {
            let Some(slot) = self.stubbed(level, anchor) else {
                return self.load(nodes);
            };
            match read {
                Some((key, page)) if self.stored(slot).is_some_and(|it| it.key == key) => {
                    self.fill_from(slot, page)?;
                }
                _ => self.fill(nodes, slot)?,
            }
        }
        Ok(())
    }

    /// Read stub `slot` in from its page: a node's children as stubs of their own, or a leaf's
    /// runs, with every stub leaf beside it its group's page holds.
    fn fill(&mut self, nodes: &dyn Nodes, slot: Slot) -> Result<(), Error> {
        if !self.tree.stub(slot) {
            return Ok(());
        }
        let key = self
            .stored(slot)
            .map(|stored| stored.key.clone())
            .ok_or_else(|| Error::mismatch("an order stub with no page"))?;
        self.fill_from(slot, nodes.read(&key)?)
    }

    /// Read stub `slot` in from `page`, the page its stored key names: a leaf's runs are moved out
    /// of it, copied only from a page another holder still shares.
    fn fill_from(&mut self, slot: Slot, page: Arc<Page>) -> Result<(), Error> {
        if !self.tree.stub(slot) {
            return Ok(());
        }
        let stored = self
            .stored(slot)
            .cloned()
            .ok_or_else(|| Error::mismatch("an order stub with no page"))?;
        let level = page.order()?.position.level;
        match (slot, &page.order()?.body) {
            (Slot::Node(node), Body::Branch(children)) => {
                let leaves = level == 1;
                let sums: Vec<(Summary, Lazy)> = children
                    .iter()
                    .map(|child| (child.summary, child.lazy))
                    .collect();
                let handles = self.tree.fill_node(node, &sums, leaves);
                self.unstub(level, stored.anchor);
                if node == self.tree.root() {
                    self.top = None;
                }
                let under = Some((level, stored.anchor));
                let mut at = 0;
                while at < children.len() {
                    let key = &children[at].key;
                    let group = children[at..]
                        .iter()
                        .take_while(|child| child.key == *key)
                        .count();
                    let group = if leaves { group } else { 1 };
                    for nth in 0..group {
                        let child = &children[at + nth];
                        let handle = handles[at + nth];
                        let (slot, anchor) = if leaves {
                            let anchor = match child.anchor {
                                Some(anchor) => anchor,
                                None => anchor_of(&child.key.position)?,
                            };
                            (Slot::Leaf(handle), anchor)
                        } else {
                            (Slot::Node(handle), anchor_of(&child.key.position)?)
                        };
                        self.keep(
                            slot,
                            Some(Stored {
                                key: child.key.clone(),
                                anchor,
                                under,
                                bytes: child.bytes,
                                group,
                                nth,
                            }),
                        );
                        self.stubs.insert((level - 1, anchor), code(slot));
                    }
                    at += group;
                }
            }
            (Slot::Leaf(leaf), Body::Leaf(_)) => {
                let Page::Order(OrderPage {
                    body: Body::Leaf(units),
                    ..
                }) = Arc::unwrap_or_clone(page)
                else {
                    return Err(Error::mismatch("an order page of the other kind"));
                };
                self.fill_group(leaf, &stored, units)?;
            }
            _ => return Err(Error::mismatch("an order page of the other kind")),
        }
        Ok(())
    }

    /// Fill leaf `leaf` and every stub beside it that the same group page holds, moving each
    /// one's runs out of `units`.
    fn fill_group(
        &mut self,
        leaf: u32,
        stored: &Stored,
        mut units: Vec<Vec<Run>>,
    ) -> Result<(), Error> {
        if units.len() != stored.group {
            return Err(Error::mismatch(
                "a group page that its parent names otherwise",
            ));
        }
        let parent = self.tree.parent(Slot::Leaf(leaf));
        let beside: Vec<u32> = self
            .tree
            .node(parent)
            .children
            .iter()
            .copied()
            .filter(|other| *other != leaf)
            .collect();
        for handle in std::iter::once(leaf).chain(beside) {
            let held = Slot::Leaf(handle);
            if !self.tree.stub(held) {
                continue;
            }
            let Some(own) = self
                .stored(held)
                .filter(|own| own.key == stored.key)
                .cloned()
            else {
                continue;
            };
            let runs = units
                .get_mut(own.nth)
                .ok_or_else(|| Error::mismatch("a leaf past its group's page"))?;
            self.tree.fill_leaf(handle, std::mem::take(runs));
            self.unstub(0, own.anchor);
        }
        Ok(())
    }

    fn unstub(&mut self, level: u8, anchor: Id) {
        let at = (level, anchor);
        self.stubs.remove(&at, &at);
    }

    /// Whether `id` is absent, which a tree read whole knows: else the item is unreached.
    fn missing(&self, id: &Id) -> Result<Option<Spot>, Error> {
        if self.complete() {
            Ok(None)
        } else {
            Err(Error::unreached(self.container, Miss::Id(*id)))
        }
    }

    /// Fails while the root is a stub: a walk reads the root first.
    fn ready(&self) -> Result<(), Error> {
        let root = Slot::Node(self.tree.root());
        if self.tree.stub(root) {
            return Err(Error::unreached(self.container, Miss::Slot(root)));
        }
        Ok(())
    }

    /// Fails with the stub the last walk stepped into.
    fn walked(&self) -> Result<(), Error> {
        match self.tree.faulted() {
            Some(slot) => Err(Error::unreached(self.container, Miss::Slot(slot))),
            None => Ok(()),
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

    /// The heap the order holds beside its own size: its tree, and the page each slot last
    /// stood in, named by an anchor of its own.
    #[must_use]
    pub fn heap(&self) -> usize {
        self.tree.heap()
            + self.leaves.heap()
            + self.nodes.heap()
            + (self.leaves.len() + self.nodes.len()) * (ARC + ID)
            + self.stubs.heap()
            + self.aliases.heap()
            + self.own.heap()
    }

    /// The tree's summary: its top's while its root is unread.
    fn sum(&self) -> Summary {
        self.top.unwrap_or_else(|| self.tree.total())
    }

    #[must_use]
    pub fn total(&self) -> u64 {
        self.sum().total
    }

    #[must_use]
    pub fn visible(&self) -> u64 {
        self.sum().visible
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

    /// The item at `total`.
    pub fn seek(&self, total: u64) -> Result<Option<Spot>, Error> {
        self.ready()?;
        let found = self.tree.seek(&|sum| sum.total, total);
        self.walked()?;
        Ok(found.map(|found| self.spot(found.at, &found.before, &found.tag)))
    }

    /// The `rank`-th visible item.
    pub fn seek_visible(&self, rank: u64) -> Result<Option<Spot>, Error> {
        self.ready()?;
        let found = self.tree.seek(&|sum| sum.visible, rank);
        self.walked()?;
        Ok(found.map(|found| self.spot(found.at, &found.before, &found.tag)))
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
        self.ready()?;
        let Some(at) = self.tree.find(*id) else {
            return self.missing(id);
        };
        let (before, lazy) = self.tree.prefix(at);
        Ok(Some(self.spot(at, &before, &lazy)))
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
        self.ready()?;
        let found = self.tree.search((from, to), test, hit, starts);
        self.walked()?;
        Ok(found)
    }

    /// The end, within `from..to`, of the last run there `hit` accepts, descending only into
    /// subtrees whose summary `test` accepts.
    pub fn last(
        &self,
        from: u64,
        to: u64,
        test: &dyn Fn(&Summary) -> bool,
        hit: &dyn Fn(&Run) -> bool,
    ) -> Result<Option<u64>, Error> {
        self.ready()?;
        let found = self.tree.search_last((from, to), test, hit);
        self.walked()?;
        Ok(found)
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

    /// Insert `run` right after the item `after` names (the container's start when none): a
    /// cursor a read of this version made.
    pub fn insert_after(&mut self, after: Option<&Spot>, run: Run) -> Result<(), Error> {
        self.ready()?;
        let at = match after {
            Some(spot) => self.tree.after(spot.at),
            None => match self.tree.leftmost() {
                Some(leaf) => At {
                    leaf,
                    span: 0,
                    item: 0,
                },
                None => return self.walked(),
            },
        };
        self.tree.insert(at, run);
        Ok(())
    }

    pub fn tag(&mut self, from: u64, to: u64, lazy: Lazy) -> Result<(), Error> {
        self.write(from, to, &mut Write::Tag(lazy))
    }

    pub fn update(
        &mut self,
        from: u64,
        to: u64,
        change: &mut dyn FnMut(&mut Run),
    ) -> Result<(), Error> {
        self.write(from, to, &mut Write::Change(change))
    }

    pub fn remove(&mut self, from: u64, to: u64) -> Result<(), Error> {
        self.write(from, to, &mut Write::Remove)
    }

    fn write(&mut self, from: u64, to: u64, write: &mut Write<'_, Run>) -> Result<(), Error> {
        self.ready()?;
        self.tree.write(from, to, write);
        self.walked()
    }

    /// Every run in order, each with the tags over it applied: a whole-tree walk, for a
    /// snapshot or a harness's check.
    pub fn runs(&self) -> Result<Vec<Run>, Error> {
        self.ready()?;
        let runs = self.tree.runs();
        self.walked()?;
        Ok(runs)
    }

    /// The visible items `from..to`, as id-consecutive pieces in order: each one's first id
    /// and length, of a tree read whole.
    pub fn pieces(&self, from: u64, to: u64, out: &mut dyn FnMut(Id, u32)) {
        self.tree.each(
            &|sum| sum.visible,
            (from, to),
            &mut |run, _, offset, count| {
                out(run.first.add(offset), count);
            },
        );
    }

    /// [`Self::pieces`] of a tree that may be read in part.
    pub fn cover(&self, from: u64, to: u64, out: &mut dyn FnMut(Id, u32)) -> Result<(), Error> {
        self.ready()?;
        self.pieces(from, to, out);
        self.walked()
    }

    fn position(&self, level: u8, anchor: &Id) -> Position {
        Position {
            tree: super::store::Tree::Order,
            container: self.container,
            level,
            anchor: Span::from(&anchor.bytes()[..]),
        }
    }

    fn stored(&self, slot: Slot) -> Option<&Stored> {
        let (table, handle) = match slot {
            Slot::Leaf(leaf) => (&self.leaves, wide(leaf)),
            Slot::Node(node) => (&self.nodes, wide(node)),
        };
        if handle < table.len() {
            table[handle].as_ref()
        } else {
            None
        }
    }

    fn keep(&mut self, slot: Slot, stored: Option<Stored>) {
        let (table, handle) = match slot {
            Slot::Leaf(leaf) => (&mut self.leaves, leaf),
            Slot::Node(node) => (&mut self.nodes, node),
        };
        while table.len() <= wide(handle) {
            table.push(None);
        }
        table.set(wide(handle), stored);
    }

    /// The item a slot's position is anchored on: the one its last page was, while it still
    /// holds it; else one a node above it is anchored on, which it holds; else its first item.
    /// A split that carries a node's anchor to a fresh leaf or node names the fresh one by it, so
    /// the node above keeps its position, and every page naming that position as its parent stands.
    fn anchor(&self, slot: Slot) -> Option<Id> {
        let held = self.stored(slot).map(|stored| stored.anchor);
        // A stub holds the items its page did: a tag over it changes none of them.
        if let (false, Some(anchor)) = (self.tree.dirty(slot) && !self.tree.stub(slot), held) {
            return Some(anchor);
        }
        match slot {
            Slot::Leaf(leaf) => {
                let units = self.tree.leaf(leaf);
                let holds = |anchor: &Id| units.iter().any(|run| run.offset(anchor).is_some());
                held.filter(holds)
                    .or_else(|| self.above(slot).find(holds))
                    .or_else(|| units.first().map(|run| run.first))
            }
            Slot::Node(node) => {
                let branch = self.tree.node(node);
                let anchors: Vec<Id> = branch
                    .children
                    .iter()
                    .filter_map(|child| {
                        self.anchor(if branch.leaves {
                            Slot::Leaf(*child)
                        } else {
                            Slot::Node(*child)
                        })
                    })
                    .collect();
                let holds = |anchor: &Id| anchors.contains(anchor);
                held.filter(holds)
                    .or_else(|| self.above(slot).find(holds))
                    .or_else(|| anchors.first().copied())
            }
        }
    }

    /// The items the nodes above `slot` were last anchored on, nearest first.
    fn above(&self, slot: Slot) -> impl Iterator<Item = Id> + '_ {
        let root = self.tree.root();
        let mut node = (slot != Slot::Node(root)).then(|| self.tree.parent(slot));
        std::iter::from_fn(move || {
            let at = node?;
            node = (at != root).then(|| self.tree.parent(Slot::Node(at)));
            Some(self.stored(Slot::Node(at)).map(|stored| stored.anchor))
        })
        .flatten()
    }

    /// Write every node changed since the last persist as a page at the store's version,
    /// consecutive sibling leaves grouped into pages of about `BUDGET` bytes, and retire the pages
    /// the tree stopped holding: the tree's top as its parent would name it.
    pub fn persist(&mut self, nodes: &mut dyn Nodes) -> Result<Option<Child>, Error> {
        for slot in std::mem::take(&mut self.forgotten) {
            self.fill(&*nodes, slot)?;
            self.keep(slot, None);
            self.tree.soil(slot);
        }
        let root = Slot::Node(self.tree.root());
        if let (Some(summary), Some(stored)) = (self.top, self.stored(root)) {
            return Ok(Some(Child {
                key: stored.key.clone(),
                summary,
                lazy: self.tree.tag(),
                bytes: 0,
                anchor: None,
            }));
        }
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

    /// Forget the page of every node standing in a row `gone` names, so the next persist writes
    /// it and the nodes above it again: a version sharing rows another version retired stops
    /// reading them. Answers whether it forgot any.
    pub fn unshare(&mut self, gone: &dyn Fn(&Key) -> bool) -> bool {
        if self.total() == 0 {
            return false;
        }
        let mut hit = Vec::new();
        let mut stubs = Vec::new();
        let mut stack = vec![self.tree.root()];
        while let Some(node) = stack.pop() {
            let slot = Slot::Node(node);
            let stub = self.tree.stub(slot);
            if self.stored(slot).is_some_and(|stored| gone(&stored.key)) {
                if stub { &mut stubs } else { &mut hit }.push(slot);
            }
            if stub {
                continue;
            }
            let branch = self.tree.node(node);
            if branch.leaves {
                for leaf in branch.children {
                    let slot = Slot::Leaf(*leaf);
                    if self.stored(slot).is_some_and(|stored| gone(&stored.key)) {
                        if self.tree.stub(slot) {
                            &mut stubs
                        } else {
                            &mut hit
                        }
                        .push(slot);
                    }
                }
            } else {
                stack.extend_from_slice(branch.children);
            }
        }
        let changed = !hit.is_empty() || !stubs.is_empty();
        for slot in hit {
            self.keep(slot, None);
            self.tree.soil(slot);
        }
        self.forgotten.extend(stubs);
        changed
    }

    /// The bytes its leaves' pages encode to, counted until they pass `limit`. A tree read in part
    /// stands in rows, as it was opened from, and counts as past any limit: it keeps them.
    #[must_use]
    pub fn content(&self, limit: u64) -> u64 {
        if !self.complete() {
            return u64::MAX;
        }
        if self.total() == 0 {
            return 0;
        }
        let mut total = 0;
        let mut pack = Pack::default();
        let mut stack = vec![self.tree.root()];
        while let Some(handle) = stack.pop() {
            if total > limit {
                break;
            }
            let branch = self.tree.node(handle);
            if branch.leaves {
                for leaf in branch.children {
                    total += self.bytes(*leaf, &mut pack);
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
        if let Some(&(_, code)) = self.stubs.all().next() {
            return Err(Error::unreached(self.container, Miss::Slot(slot_of(code))));
        }
        let mut keys = std::collections::BTreeSet::new();
        for stored in self.leaves.all().chain(self.nodes.all()).flatten() {
            keys.insert(stored.key.clone());
        }
        self.leaves = Slots::default();
        self.nodes = Slots::default();
        if let Some(into) = into {
            for key in &keys {
                into.retire(key)?;
            }
        }
        Ok(())
    }

    /// A leaf's encoded size: its last page's while it has not changed, else measured in `pack`.
    fn bytes(&self, leaf: u32, pack: &mut Pack) -> u64 {
        let slot = Slot::Leaf(leaf);
        if let (false, Some(stored)) = (self.tree.dirty(slot), self.stored(slot)) {
            return stored.bytes;
        }
        pack.size(self.tree.leaf(leaf))
    }

    /// A node's leaves in stored pages: consecutive leaves, each page as many as fit `BUDGET`
    /// bytes (one at least), and whether a group's last page still stands for it: every leaf of
    /// it unchanged, all of that page and nothing else, under the same parent.
    fn groups(&self, leaves: &[u32], under: Option<(u8, Id)>) -> Vec<Group> {
        let mut out = Vec::new();
        let mut open: Vec<u32> = Vec::new();
        let mut bytes = 0;
        let mut pack = Pack::default();
        for &leaf in leaves {
            let size = self.bytes(leaf, &mut pack);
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
        if self.tree.stub(slot) {
            if let Some(stored) = self.stored(slot) {
                if !self.tree.dirty(slot) && stored.under == parent {
                    return Ok(stored.key.clone());
                }
            }
            self.fill(&*nodes, slot)?;
        }
        let anchor = self
            .anchor(slot)
            .ok_or_else(|| Error::mismatch("an order node with no item to anchor on"))?;
        if let Some(stored) = self.stored(slot) {
            if !self.tree.dirty(slot) && stored.anchor == anchor && stored.under == parent {
                return Ok(stored.key.clone());
            }
        }
        if self.tree.node(node).leaves {
            self.fill_moved(&*nodes, node, Some((level, anchor)))?;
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
                let key = if let Some(key) = group.kept {
                    key
                } else {
                    for leaf in &group.leaves {
                        self.fill(&*nodes, Slot::Leaf(*leaf))?;
                    }
                    self.group(nodes, &group.leaves, under, retiring)?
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
                nth: 0,
            }),
        );
        self.tree.clean(slot);
        Ok(key)
    }

    /// Read in every stub leaf of `node` its page no longer stands for: one changed, or one whose
    /// parent is no longer `here`, which a persist files again.
    fn fill_moved(
        &mut self,
        nodes: &dyn Nodes,
        node: u32,
        here: Option<(u8, Id)>,
    ) -> Result<(), Error> {
        let moved: Vec<u32> = self
            .tree
            .node(node)
            .children
            .iter()
            .copied()
            .filter(|leaf| {
                let slot = Slot::Leaf(*leaf);
                self.tree.stub(slot)
                    && (self.tree.dirty(slot)
                        || self.stored(slot).and_then(|stored| stored.under) != here)
            })
            .collect();
        for leaf in moved {
            self.fill(nodes, Slot::Leaf(leaf))?;
        }
        Ok(())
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
        let mut pack = Pack::default();
        for leaf in leaves {
            let own = self
                .anchor(Slot::Leaf(*leaf))
                .ok_or_else(|| Error::mismatch("an order leaf with no item to anchor on"))?;
            anchors.push(own);
            sizes.push(self.bytes(*leaf, &mut pack));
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
        let parent = under.map(|(_, anchor)| anchor);
        for (nth, ((leaf, own), bytes)) in leaves.iter().zip(anchors).zip(sizes).enumerate() {
            let slot = Slot::Leaf(*leaf);
            let stored = self.stored(slot);
            let changed = self.tree.dirty(slot);
            let moved = stored.is_none_or(|stored| stored.under != under || stored.anchor != own);
            if let (true, Some(parent)) = (changed || moved, parent) {
                let runs: Vec<(Id, u32)> = self
                    .tree
                    .leaf(*leaf)
                    .iter()
                    .map(|run| (run.first, run.len))
                    .collect();
                nodes.file(self.container, (&parent, &own), &runs, changed)?;
            }
            if let Some(old) = stored.map(|stored| stored.key.clone()) {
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
                    nth,
                }),
            );
            self.tree.clean(slot);
        }
        Ok(key)
    }

    /// The tree a version's top names, read whole from its pages.
    pub fn open(container: u32, nodes: &dyn Nodes, top: Option<&Child>) -> Result<Self, Error> {
        let mut order = Self::lazy(container, top)?;
        order.load(nodes)?;
        Ok(order)
    }

    /// File every leaf's runs where its last page stands (`Nodes::file`): a tree read whole from
    /// pages no persist of it wrote, as a snapshot's are.
    pub fn file(&self, nodes: &mut dyn Nodes) -> Result<(), Error> {
        for (leaf, stored) in (0u32..).zip(self.leaves.all()) {
            let Some(Stored {
                anchor,
                under: Some((_, parent)),
                ..
            }) = stored
            else {
                continue;
            };
            let runs: Vec<(Id, u32)> = self
                .tree
                .leaf(leaf)
                .iter()
                .map(|run| (run.first, run.len))
                .collect();
            nodes.file(self.container, (parent, anchor), &runs, false)?;
        }
        Ok(())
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
