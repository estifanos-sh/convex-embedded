//! Which nodes render, where, and in what order, kept up to date as operations arrive rather than
//! derived from the whole topology each time a reader or activation asks.
//!
//! The topology decides three things per node: the placement it renders at, whether a retraction
//! hides it or an ancestor, and where each placement sits among its parent's. The placement is the
//! first candidate, in descending priority, that the cycle law accepts: a candidate is refused
//! when its node and parent are already joined by accepted placements of higher priority. That
//! law is a priority-ordered greedy, so a change reaches only the forest trees it touches:
//! - when no refused candidate could be unblocked by the change (none in those trees, or none
//!   whose refusal runs through the placement that moves), a new candidate that closes a cycle
//!   wins and the lowest placement on the cycle loses, and the loser's own candidates are settled
//!   next;
//! - otherwise the greedy is rerun over those trees, grown by any tree it joins.
//!
//! A placement whose anchor is not a placement under the same parent anchors nothing and renders
//! nowhere, as the walk that never reaches it. What stays out of reach — an anchor its container's
//! activity took out with placements after it, an insert taken out, a second insert of one node, a
//! move before its node's insert — falls back to the derived topology until the next activity
//! change rebuilds this.

use crate::hash::{HashMap, HashSet};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use super::super::order::{Chunk, Item, Order};
use super::{after_of, CycleForest, MaterializedTreeEntry, OpRef, Operation, Priority};

/// How many entry changes the journal keeps; a change derivation reaching further back than
/// this has more changes than one change version carries, so it collapses to a reset anyway.
const JOURNAL_MAX: usize = 8_192;

#[derive(Default, Clone)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
pub(in crate::engine) struct Membership {
    pub fallen: bool,
    /// Rebuild from the operations at the next chance: set when a visibility change may have
    /// taken away what made this fall.
    pub(super) retry: bool,
    /// Every node named so far, by id, as an index into `records`.
    pub(super) nodes: HashMap<String, usize>,
    pub(super) records: Vec<Node>,
    /// The parent each reachable placement places under: an anchor is a gap under that parent.
    placements: HashMap<String, Parent>,
    /// Placements whose anchor is not a reachable placement under their parent.
    unreachable: HashSet<Arc<str>>,
    /// The insert operations of the rendered nodes.
    pub(super) visible: HashSet<Arc<str>>,
    /// Insert operations whose node's rendering flipped since activation last asked.
    pub(super) moved: HashSet<Arc<str>>,
    /// Once fallen, the rendered inserts the last derivation found.
    pub(super) derived: OnceLock<HashSet<Arc<str>>>,
    /// Nodes by their wire identity, for a point read.
    pub(super) production: HashMap<crate::NodeId, usize>,
    /// Every reachable placement by the gap it names, highest priority first.
    gaps: HashMap<(Parent, Option<Arc<str>>), Gap>,
    /// Unreachable placements by the parent and anchor they wait on.
    stranded: HashMap<(Parent, Arc<str>), Vec<Waiting>>,
    /// Each parent's reachable placements in walk order.
    pub(super) siblings: HashMap<Parent, Siblings>,
    /// Nodes every candidate of which the cycle law refused, unretracted: they render at the top,
    /// after the walked roots, in id order.
    pub(super) fallback: Fallback,
    /// Each node's entry as it stood before each change to it, so a change derivation reads
    /// what changed rather than diffing the tree.
    pub(super) journal: Journal,
    /// Cycle-law work, so gates count it.
    #[cfg(any(test, feature = "testkit"))]
    pub cycles: CycleWork,
}

/// Entry changes in the order they happened, numbered from `start`; a mark before `broken` was
/// taken across a fall or a rebuild and cannot be answered.
#[derive(Clone, Default)]
pub(super) struct Journal {
    /// Shared by every copy of one engine's tree and no other, so a mark is only ever read
    /// against the journal it was taken from.
    lineage: Arc<()>,
    start: u64,
    broken: u64,
    notes: Vec<(usize, Option<MaterializedTreeEntry>)>,
}

/// A position in one tree's journal.
#[derive(Clone)]
pub(in crate::engine) struct Mark {
    lineage: Arc<()>,
    at: u64,
}

impl Journal {
    fn position(&self) -> u64 {
        self.start + u64::try_from(self.notes.len()).expect("journal length fits")
    }

    pub(super) fn mark(&self) -> Mark {
        Mark {
            lineage: Arc::clone(&self.lineage),
            at: self.position(),
        }
    }

    /// Start over at the current position: no mark before it is answered.
    pub(super) fn restart(&mut self) {
        let position = self.position();
        self.notes.clear();
        self.start = position;
        self.broken = position;
    }

    pub(super) fn continue_from(&mut self, previous: &Self) {
        let position = previous.position();
        self.lineage = Arc::clone(&previous.lineage);
        self.notes.clear();
        self.start = position;
        self.broken = position;
    }

    /// The first note of each node since `mark`, or `None` when the journal no longer reaches it.
    pub(super) fn since(
        &self,
        mark: &Mark,
    ) -> Option<Vec<(usize, Option<&MaterializedTreeEntry>)>> {
        if !Arc::ptr_eq(&mark.lineage, &self.lineage)
            || mark.at < self.start.max(self.broken)
            || mark.at > self.position()
        {
            return None;
        }
        let from = usize::try_from(mark.at - self.start).ok()?;
        let mut seen = HashSet::default();
        Some(
            self.notes[from..]
                .iter()
                .filter(|(node, _)| seen.insert(*node))
                .map(|(node, entry)| (*node, entry.as_ref()))
                .collect(),
        )
    }
}

/// What the cycle law cost: cycle searches started, chain steps walked, placements demoted, and
/// reruns with the nodes they covered.
#[cfg(any(test, feature = "testkit"))]
#[derive(Default, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
pub(super) struct CycleWork {
    pub searches: usize,
    pub steps: usize,
    pub demotions: usize,
    pub reruns: usize,
    pub rerun_nodes: usize,
}

/// One gap's placements, highest priority first, each with the node it places.
type Gap = Vec<(Reverse<Priority>, OpRef, usize)>;

/// A placement waiting on its anchor, with the node it places.
type Waiting = (OpRef, usize);

#[derive(Default, Clone)]
pub(super) struct Node {
    pub(super) id: Arc<str>,
    pub(super) insert: Option<OpRef>,
    /// Every placement by priority, each naming the parent it places under.
    pub(super) candidates: BTreeMap<Priority, (Parent, OpRef)>,
    /// The candidate the cycle law accepted; `None` when there is none or it refused them all.
    pub(super) selected: Option<Priority>,
    /// Where the selected placement puts the node.
    pub(super) parent: Parent,
    children: HashSet<usize>,
    retracts: usize,
    pub(super) rendered: bool,
    /// The node's entry while it renders, kept so a read borrows it.
    pub(super) entry: Option<MaterializedTreeEntry>,
    /// Whether the cycle law refused a candidate above the selected one.
    demoted: bool,
    /// Demoted nodes in this node's subtree, itself included.
    demoted_below: usize,
}

impl Node {
    pub(super) fn removed(&self) -> bool {
        self.retracts > 0
    }

    /// The placement the node renders at, and its parent: the selected candidate, or for a node
    /// every candidate of which was refused, the insert that introduced it, at the top.
    pub(super) fn placement(&self) -> Option<(Parent, &OpRef)> {
        match &self.selected {
            Some(selected) => self
                .candidates
                .get(selected)
                .map(|(parent, placement)| (*parent, placement)),
            None => self.insert.as_ref().map(|insert| (Parent::Root, insert)),
        }
    }
}

/// Where a placement puts a node: at the top, under another node, or nowhere yet.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Parent {
    #[default]
    Unplaced,
    Root,
    Node(usize),
}

/// One parent's reachable placements in the order its gap walk visits them, each weighted by
/// whether it renders there. A read of the parent asks this order, so its cost follows the
/// output and the order's depth rather than every placement the parent has ever held.
#[derive(Clone, Default)]
pub(super) struct Siblings {
    pub(super) order: Order<Placed>,
    locations: crate::hash::PersistentMap<Arc<str>, u128>,
}

#[derive(Clone)]
pub(super) struct Placed {
    id: Arc<str>,
    pub(super) node: usize,
    depth: usize,
    visible: bool,
}

impl Item for Placed {
    fn weight(&self) -> usize {
        usize::from(self.visible)
    }

    fn depth(&self) -> usize {
        self.depth
    }
}

/// The nodes the cycle law left without a placement, in id order, so a page of them is a rank.
#[derive(Clone, Default)]
pub(super) struct Fallback {
    pub(super) order: Order<Fallen>,
    held: HashSet<usize>,
}

#[derive(Clone)]
pub(super) struct Fallen {
    id: Arc<str>,
    pub(super) node: usize,
}

impl Item for Fallen {
    fn weight(&self) -> usize {
        1
    }

    fn depth(&self) -> usize {
        0
    }
}

impl Fallback {
    fn insert(&mut self, id: &Arc<str>, node: usize) {
        if !self.held.insert(node) {
            return;
        }
        let fallen = Fallen {
            id: Arc::clone(id),
            node,
        };
        match self.order.seek(|held| held.id.as_ref().cmp(id.as_ref())) {
            None => self.order.seed(fallen, &mut |_: &Chunk<Fallen>| {}),
            Some((label, at)) => {
                self.order.edit(
                    label,
                    |entries| entries.insert(at, fallen),
                    &mut |_: &Chunk<Fallen>| {},
                );
            }
        }
    }

    fn remove(&mut self, id: &str, node: usize) {
        if !self.held.remove(&node) {
            return;
        }
        if let Some((label, at)) = self.order.seek(|held| held.id.as_ref().cmp(id)) {
            self.order.edit(
                label,
                |entries| {
                    entries.remove(at);
                },
                &mut |_: &Chunk<Fallen>| {},
            );
        }
    }
}

impl Siblings {
    fn locate(&self, id: &str) -> Option<(u128, usize, &Placed)> {
        let label = *self.locations.get(id)?;
        let chunk = self.order.find(label)?;
        let at = chunk
            .entries
            .iter()
            .position(|entry| entry.id.as_ref() == id)?;
        Some((label, at, &chunk.entries[at]))
    }

    fn depth(&self, id: &str) -> Option<usize> {
        self.locate(id).map(|(_, _, placed)| placed.depth)
    }

    /// The last placement of the subtree `id` starts: its own chain and every later sibling's.
    fn end(&self, id: &str) -> Option<Arc<str>> {
        let (label, at, placed) = self.locate(id)?;
        let (label, at) = self.order.subtree_end(label, at, placed.depth)?;
        Some(Arc::clone(&self.order.find(label)?.entries[at].id))
    }

    fn insert(&mut self, after: Option<&str>, placed: Placed) {
        let target = after.map(|after| self.locate(after).map(|(label, at, _)| (label, at + 1)));
        let Self { order, locations } = self;
        let mut index = |chunk: &Chunk<Placed>| {
            for entry in &chunk.entries {
                locations.insert(Arc::clone(&entry.id), chunk.label);
            }
        };
        if order.is_empty() {
            order.seed(placed, &mut index);
            return;
        }
        let (label, at) = match target {
            Some(Some(target)) => target,
            Some(None) => unreachable!("an anchor is a reachable placement under its parent"),
            None => (order.first().expect("ordered parent has chunks").label, 0),
        };
        order.edit(label, |entries| entries.insert(at, placed), &mut index);
    }

    fn remove(&mut self, id: &str) {
        let Some((label, at, _)) = self.locate(id) else {
            return;
        };
        let Self { order, locations } = self;
        order.edit(
            label,
            |entries| {
                entries.remove(at);
            },
            &mut |chunk: &Chunk<Placed>| {
                for entry in &chunk.entries {
                    locations.insert(Arc::clone(&entry.id), chunk.label);
                }
            },
        );
        locations.remove(id);
    }

    fn show(&mut self, id: &str, visible: bool) {
        let Some((label, at, placed)) = self.locate(id) else {
            return;
        };
        if placed.visible == visible {
            return;
        }
        let Self { order, locations } = self;
        order.edit(
            label,
            |entries| entries[at].visible = visible,
            &mut |chunk: &Chunk<Placed>| {
                for entry in &chunk.entries {
                    locations.insert(Arc::clone(&entry.id), chunk.label);
                }
            },
        );
    }

    /// How many rendered placements precede `id`, and whether it renders itself.
    pub(super) fn before(&self, id: &str) -> Option<(usize, bool)> {
        let (label, at, placed) = self.locate(id)?;
        let chunk = self.order.find(label)?;
        let within = chunk.entries[..at].iter().map(Item::weight).sum::<usize>();
        Some((self.order.prefix(label) + within, placed.visible))
    }
}

impl Membership {
    /// Leave the incremental answer for the derived one. The first derivation is diffed against
    /// the last incremental state, so nothing that flipped in between goes unreported.
    pub(super) fn fall(&mut self) {
        if !self.fallen {
            self.fallen = true;
            self.derived = OnceLock::from(std::mem::take(&mut self.visible));
            self.siblings = HashMap::default();
            self.journal.restart();
        }
    }

    pub(super) fn add(&mut self, op: &OpRef) {
        if self.fallen {
            return;
        }
        match op.operation() {
            Operation::TreeInsert {
                node_id,
                parent_node_id,
                ..
            } => {
                let node = self.node(node_id);
                if self.records[node].insert.is_some() {
                    self.fall();
                    return;
                }
                self.records[node].insert = Some(op.clone());
                if let Some(production) = op.production_id() {
                    self.production
                        .insert(crate::NodeId::from_operation(production), node);
                }
                let parent = self.under(parent_node_id.as_deref());
                self.records[node]
                    .candidates
                    .insert(op.priority(), (parent, op.clone()));
                let dormant: Vec<(Parent, OpRef)> =
                    self.records[node].candidates.values().cloned().collect();
                for (parent, placement) in dormant {
                    self.enter(&placement, node, parent);
                }
                let mut seeds = vec![node];
                seeds.extend(self.records[node].children.iter().copied());
                if seeds.len() == 1 && self.quiet(parent) {
                    self.settle_on(node, None);
                } else {
                    // Its children accepted it while it was no node, so no edge joined them yet.
                    self.rerun(&seeds);
                }
            }
            Operation::TreeMove {
                node_id,
                parent_node_id,
                ..
            } => {
                let node = self.node(node_id);
                let parent = self.under(parent_node_id.as_deref());
                self.records[node]
                    .candidates
                    .insert(op.priority(), (parent, op.clone()));
                if self.records[node].insert.is_none() {
                    // A move of a node no insert introduced is no candidate yet; it waits.
                    return;
                }
                self.enter(op, node, parent);
                self.settle_candidate(node, parent, &op.priority());
            }
            Operation::TreeRetract { node_id, .. } => {
                let node = self.node(node_id);
                self.records[node].retracts += 1;
                if self.records[node].retracts == 1 {
                    self.repaint(node);
                    self.settle(node);
                }
            }
            _ => {}
        }
    }

    /// Take back one operation a visibility change hid.
    pub(super) fn remove(&mut self, op: &OpRef) {
        if self.fallen {
            self.retry = true;
            return;
        }
        match op.operation() {
            Operation::TreeRetract { node_id, .. } => {
                let Some(&node) = self.nodes.get(node_id) else {
                    return;
                };
                self.records[node].retracts -= 1;
                if self.records[node].retracts == 0 {
                    self.repaint(node);
                    self.settle(node);
                }
            }
            Operation::TreeMove { node_id, .. } => {
                let Some(&node) = self.nodes.get(node_id) else {
                    return;
                };
                let Some((parent, _)) = self.records[node].candidates.remove(&op.priority()) else {
                    return;
                };
                if self.records[node].insert.is_none() {
                    return;
                }
                let was = self.records[node].selected.as_ref() == Some(&op.priority());
                if was {
                    self.show(node, false);
                    self.records[node].selected = None;
                }
                self.leave(op, parent);
                if was || self.records[node].demoted {
                    self.rerun(&[node]);
                } else {
                    self.refresh_demoted(node);
                }
            }
            Operation::TreeInsert { node_id, .. } => {
                let Some(&node) = self.nodes.get(node_id) else {
                    return;
                };
                if self.records[node]
                    .insert
                    .as_ref()
                    .is_none_or(|insert| insert.id() != op.id())
                {
                    self.fall();
                    self.retry = true;
                    return;
                }
                self.retire(node, op);
            }
            _ => {}
        }
    }

    /// Take a node's insert back: it is no node until the insert returns, so none of its
    /// placements is a candidate or anchors anything, and nodes placed under it are joined to it
    /// by no edge.
    fn retire(&mut self, node: usize, insert: &OpRef) {
        self.note(node);
        let carried = self.records[node].demoted_below;
        let before = self.records[node].parent;
        self.show(node, false);
        self.carry(before, -isize::try_from(carried).expect("count fits"));
        let placements: Vec<(Parent, OpRef)> =
            self.records[node].candidates.values().cloned().collect();
        for (parent, placement) in &placements {
            self.leave(placement, *parent);
        }
        self.records[node].candidates.remove(&insert.priority());
        self.records[node].selected = None;
        self.records[node].insert = None;
        if let Some(production) = insert.production_id() {
            self.production
                .remove(&crate::NodeId::from_operation(production));
        }
        self.link(node, Parent::Unplaced);
        self.records[node].demoted = false;
        self.records[node].demoted_below = 0;
        self.settle(node);
        let mut seeds: Vec<usize> = self.records[node].children.iter().copied().collect();
        if let Parent::Node(parent) = before {
            seeds.push(parent);
        }
        if !seeds.is_empty() {
            self.rerun(&seeds);
        }
    }

    fn node(&mut self, id: &str) -> usize {
        if let Some(&node) = self.nodes.get(id) {
            return node;
        }
        self.records.push(Node {
            id: Arc::from(id),
            ..Node::default()
        });
        let node = self.records.len() - 1;
        self.nodes.insert(id.to_owned(), node);
        node
    }

    fn under(&mut self, parent: Option<&str>) -> Parent {
        parent.map_or(Parent::Root, |parent| Parent::Node(self.node(parent)))
    }

    /// Enter one placement of a node with an insert: in its parent's walk order when its anchor
    /// is reachable there — bringing back every placement stranded on it — or stranded on its
    /// anchor until that is.
    fn enter(&mut self, op: &OpRef, node: usize, parent: Parent) {
        let id: Arc<str> = Arc::from(op.id());
        if self.placements.contains_key(op.id()) || self.unreachable.contains(&id) {
            return;
        }
        match after_of(op) {
            Some(anchor) if self.placements.get(anchor) != Some(&parent) => {
                self.unreachable.insert(Arc::clone(&id));
                self.stranded
                    .entry((parent, Arc::from(anchor)))
                    .or_default()
                    .push((op.clone(), node));
            }
            _ => {
                let mut pending = vec![(op.clone(), node)];
                while let Some((op, node)) = pending.pop() {
                    let id: Arc<str> = Arc::from(op.id());
                    self.unreachable.remove(&id);
                    self.reach(&op, node, parent);
                    if let Some(waiting) = self.stranded.remove(&(parent, Arc::clone(&id))) {
                        pending.extend(waiting);
                    }
                    if self.records[node].selected.as_ref() == Some(&op.priority()) {
                        let visible = !self.records[node].removed();
                        self.show(node, visible);
                        self.settle(node);
                    }
                }
            }
        }
    }

    /// Put a reachable placement in its gap and its parent's walk order.
    fn reach(&mut self, op: &OpRef, node: usize, parent: Parent) {
        let id: Arc<str> = Arc::from(op.id());
        self.placements.insert(op.id().to_owned(), parent);
        let anchor = after_of(op).map(Arc::from);
        let gap = self.gaps.entry((parent, anchor.clone())).or_default();
        let priority = Reverse(op.priority());
        let at = gap.partition_point(|(held, _, _)| *held < priority);
        let sibling = at
            .checked_sub(1)
            .map(|before| Arc::from(gap[before].1.id()));
        gap.insert(at, (priority, op.clone(), node));
        let siblings = self.siblings.entry(parent).or_default();
        let depth = anchor
            .as_deref()
            .and_then(|anchor| siblings.depth(anchor))
            .map_or(0, |depth| depth + 1);
        let after = match sibling {
            Some(sibling) => siblings.end(&sibling),
            None => anchor,
        };
        siblings.insert(
            after.as_deref(),
            Placed {
                id,
                node,
                depth,
                visible: false,
            },
        );
    }

    /// Take one placement out of its parent's walk: every placement reached only through it is
    /// stranded on its anchor until that is reachable again.
    fn leave(&mut self, op: &OpRef, parent: Parent) {
        let id: Arc<str> = Arc::from(op.id());
        if self.unreachable.remove(&id) {
            if let Some(anchor) = after_of(op) {
                if let Some(waiting) = self.stranded.get_mut(&(parent, Arc::from(anchor))) {
                    waiting.retain(|(held, _)| held.id() != op.id());
                }
            }
            return;
        }
        if self.placements.remove(op.id()).is_none() {
            return;
        }
        let anchor = after_of(op).map(Arc::from);
        if let Some(gap) = self.gaps.get_mut(&(parent, anchor)) {
            gap.retain(|(_, held, _)| held.id() != op.id());
        }
        if let Some(siblings) = self.siblings.get_mut(&parent) {
            siblings.remove(&id);
        }
        let mut pending = vec![id];
        while let Some(anchor) = pending.pop() {
            let Some(gap) = self.gaps.remove(&(parent, Some(Arc::clone(&anchor)))) else {
                continue;
            };
            for (_, held, node) in gap {
                let held_id: Arc<str> = Arc::from(held.id());
                self.placements.remove(held.id());
                if let Some(siblings) = self.siblings.get_mut(&parent) {
                    siblings.remove(&held_id);
                }
                self.unreachable.insert(Arc::clone(&held_id));
                self.stranded
                    .entry((parent, Arc::clone(&anchor)))
                    .or_default()
                    .push((held.clone(), node));
                self.settle(node);
                pending.push(held_id);
            }
        }
    }

    /// Let the cycle law settle `node` after a new candidate at `priority` under `parent`.
    fn settle_candidate(&mut self, node: usize, parent: Parent, priority: &Priority) {
        let beats = self.records[node]
            .selected
            .as_ref()
            .is_none_or(|selected| priority > selected);
        if !beats {
            self.refresh_demoted(node);
            return;
        }
        if (self.quiet(Parent::Node(node)) && self.quiet(parent)) || !self.unblocks(node) {
            self.settle_on(node, None);
        } else {
            let mut seeds = vec![node];
            if let Parent::Node(parent) = parent {
                seeds.push(parent);
            }
            self.rerun(&seeds);
        }
    }

    /// Whether moving `node` can unblock a refused candidate. A candidate `(y → u)` was refused
    /// because `u` was below `y` through placements of higher priority; taking `node` out from
    /// under its ancestors can break that only when the path from `u` up to `y` runs through
    /// `node`'s own placement: `y` above `node` and `u` at or below it. Joining `node` under a new
    /// parent only adds paths, so it refuses nothing beyond the cycle it may close, which
    /// [`Self::settle_on`] settles. Its cost is the ancestors' refused candidates times the depth.
    fn unblocks(&mut self, node: usize) -> bool {
        let mut cursor = node;
        while let Parent::Node(above) = self.records[cursor].parent {
            #[cfg(any(test, feature = "testkit"))]
            {
                self.cycles.steps += 1;
            }
            if self.records[above].insert.is_none() {
                return false;
            }
            if self.records[above].demoted {
                let refused: Vec<usize> = match &self.records[above].selected {
                    Some(selected) => self.records[above]
                        .candidates
                        .range(selected..)
                        .skip(1)
                        .filter_map(|(_, (parent, _))| match parent {
                            Parent::Node(target) => Some(*target),
                            _ => None,
                        })
                        .collect(),
                    None => self.records[above]
                        .candidates
                        .values()
                        .filter_map(|(parent, _)| match parent {
                            Parent::Node(target) => Some(*target),
                            _ => None,
                        })
                        .collect(),
                };
                if refused
                    .into_iter()
                    .any(|target| self.below(target, node, above))
                {
                    return true;
                }
            }
            cursor = above;
        }
        false
    }

    /// Whether `target` is `node` or below it, walking up from `target` no further than `stop`.
    fn below(&mut self, target: usize, node: usize, stop: usize) -> bool {
        let mut cursor = target;
        loop {
            #[cfg(any(test, feature = "testkit"))]
            {
                self.cycles.steps += 1;
            }
            if cursor == node {
                return true;
            }
            if cursor == stop {
                return false;
            }
            match self.records[cursor].parent {
                Parent::Node(above) if self.records[above].insert.is_some() => cursor = above,
                _ => return false,
            }
        }
    }

    /// Whether the forest tree holding `parent` has no refused candidate anywhere.
    fn quiet(&mut self, parent: Parent) -> bool {
        match self.root(parent) {
            Some(root) => self.records[root].demoted_below == 0,
            None => true,
        }
    }

    /// The top of the forest tree `parent` sits in: `None` for the root or no node.
    fn root(&mut self, parent: Parent) -> Option<usize> {
        let Parent::Node(mut node) = parent else {
            return None;
        };
        self.records[node].insert.as_ref()?;
        while let Parent::Node(above) = self.records[node].parent {
            #[cfg(any(test, feature = "testkit"))]
            {
                self.cycles.steps += 1;
            }
            if self.records[above].insert.is_none() {
                break;
            }
            node = above;
        }
        Some(node)
    }

    /// Settle `node` on its first candidate below `below` (all of them when `None`) that the
    /// cycle law accepts, as the priority-ordered greedy would once every placement above is
    /// decided. A candidate whose parent is joined to the node only through a placement of lower
    /// priority wins, and that lowest placement on the cycle loses; its node is settled next.
    fn settle_on(&mut self, mut node: usize, mut below: Option<Priority>) {
        loop {
            match self.choose(node, below.as_ref()) {
                None => {
                    self.adopt(node, None);
                    return;
                }
                Some((priority, None)) => {
                    self.adopt(node, Some(priority));
                    return;
                }
                Some((_, Some(loser))) if self.unblocks(loser) => {
                    self.rerun(&[node, loser]);
                    return;
                }
                Some((priority, Some(loser))) => {
                    let lost = self.records[loser]
                        .selected
                        .clone()
                        .expect("a node on a cycle is placed");
                    #[cfg(any(test, feature = "testkit"))]
                    {
                        self.cycles.demotions += 1;
                    }
                    self.adopt(loser, None);
                    self.adopt(node, Some(priority));
                    node = loser;
                    below = Some(lost);
                }
            }
        }
    }

    /// The first acceptable candidate of `node` below `below`, and the node whose placement it
    /// displaces from a cycle, if any.
    fn choose(
        &mut self,
        node: usize,
        below: Option<&Priority>,
    ) -> Option<(Priority, Option<usize>)> {
        let candidates: Vec<(Priority, Parent)> = match below {
            Some(below) => self.records[node]
                .candidates
                .range(..below)
                .rev()
                .map(|(priority, (parent, _))| (priority.clone(), *parent))
                .collect(),
            None => self.records[node]
                .candidates
                .iter()
                .rev()
                .map(|(priority, (parent, _))| (priority.clone(), *parent))
                .collect(),
        };
        for (priority, parent) in candidates {
            let Parent::Node(target) = parent else {
                return Some((priority, None));
            };
            if self.records[target].insert.is_none() {
                return Some((priority, None));
            }
            #[cfg(any(test, feature = "testkit"))]
            {
                self.cycles.searches += 1;
            }
            let Some(path) = self.path(target, node) else {
                return Some((priority, None));
            };
            let lowest = path.into_iter().min_by(|left, right| {
                self.records[*left]
                    .selected
                    .cmp(&self.records[*right].selected)
            });
            match lowest {
                Some(lowest)
                    if self.records[lowest]
                        .selected
                        .as_ref()
                        .is_some_and(|lowest| *lowest < priority) =>
                {
                    return Some((priority, Some(lowest)));
                }
                _ => {
                    #[cfg(any(test, feature = "testkit"))]
                    {
                        self.cycles.demotions += 1;
                    }
                }
            }
        }
        None
    }

    /// The nodes from `from` up the selected chain to just below `node`, when `node` is on it.
    fn path(&mut self, from: usize, node: usize) -> Option<Vec<usize>> {
        let mut path = Vec::new();
        let mut cursor = from;
        loop {
            #[cfg(any(test, feature = "testkit"))]
            {
                self.cycles.steps += 1;
            }
            if cursor == node {
                return Some(path);
            }
            path.push(cursor);
            match self.records[cursor].parent {
                Parent::Node(above) if self.records[above].insert.is_some() => cursor = above,
                _ => return None,
            }
        }
    }

    /// Rerun the greedy over the forest trees holding `seeds`, grown by every tree a selected
    /// candidate joins, and apply what it selects.
    fn rerun(&mut self, seeds: &[usize]) {
        let mut roots: BTreeSet<usize> = seeds
            .iter()
            .filter_map(|seed| self.root(Parent::Node(*seed)))
            .collect();
        loop {
            let nodes = self.trees(&roots);
            #[cfg(any(test, feature = "testkit"))]
            {
                self.cycles.reruns += 1;
                self.cycles.rerun_nodes += nodes.len();
            }
            let index: HashMap<usize, usize> = nodes
                .iter()
                .enumerate()
                .map(|(at, node)| (*node, at))
                .collect();
            let mut edges: Vec<(Priority, usize, Parent)> = nodes
                .iter()
                .flat_map(|node| {
                    self.records[*node]
                        .candidates
                        .iter()
                        .map(|(priority, (parent, _))| (priority.clone(), *node, *parent))
                })
                .collect();
            edges.sort_by(|left, right| right.0.cmp(&left.0));
            let mut forest = CycleForest::new(nodes.len());
            let mut selection = HashMap::<usize, Priority>::default();
            let mut joined = BTreeSet::new();
            let mut visits = 0;
            for (priority, node, parent) in edges {
                if selection.contains_key(&node) {
                    continue;
                }
                if let Parent::Node(target) = parent {
                    if self.records[target].insert.is_some() {
                        match index.get(&target) {
                            Some(target) => {
                                if !forest.connect(index[&node], *target, &mut visits) {
                                    continue;
                                }
                            }
                            None => {
                                if let Some(root) = self.root(parent) {
                                    joined.insert(root);
                                }
                            }
                        }
                    }
                }
                selection.insert(node, priority);
            }
            if joined.is_empty() {
                self.apply(&nodes, &selection);
                return;
            }
            roots.extend(joined);
        }
    }

    /// Every node of the forest trees under `roots`.
    fn trees(&self, roots: &BTreeSet<usize>) -> Vec<usize> {
        let mut nodes = Vec::new();
        let mut pending: Vec<usize> = roots.iter().copied().collect();
        let mut seen = HashSet::default();
        while let Some(node) = pending.pop() {
            if !seen.insert(node) {
                continue;
            }
            nodes.push(node);
            pending.extend(self.records[node].children.iter().copied());
        }
        nodes
    }

    /// Put a rerun's selections in place: every node detached, then each placed where it was
    /// selected, then subtree counts and rendering recomputed from the new tops down.
    fn apply(&mut self, nodes: &[usize], selection: &HashMap<usize, Priority>) {
        for node in nodes {
            self.note(*node);
        }
        for node in nodes {
            let old = self.records[*node].selected.clone();
            let new = selection.get(node).cloned();
            if old != new {
                self.show(*node, false);
            }
            self.link(*node, Parent::Unplaced);
            self.records[*node].demoted_below = 0;
        }
        for node in nodes {
            let new = selection.get(node).cloned();
            let parent = new.as_ref().map_or(Parent::Unplaced, |priority| {
                self.records[*node].candidates[priority].0
            });
            self.records[*node].selected = new;
            self.link(*node, parent);
            self.mark(*node);
            let visible = !self.records[*node].removed();
            self.show(*node, visible);
        }
        let set: HashSet<usize> = nodes.iter().copied().collect();
        let tops: Vec<usize> = nodes
            .iter()
            .copied()
            .filter(|node| match self.records[*node].parent {
                Parent::Node(parent) => !set.contains(&parent),
                _ => true,
            })
            .collect();
        for top in &tops {
            self.count(*top);
        }
        for top in tops {
            self.settle_all(top);
        }
        for node in nodes {
            self.refresh(*node);
        }
    }

    /// Recount demoted nodes under `node`, children first.
    fn count(&mut self, node: usize) -> usize {
        // Taken rather than copied: a recount reaches only descendants, never this node's set.
        let children = std::mem::take(&mut self.records[node].children);
        let below: usize = children.iter().map(|&child| self.count(child)).sum();
        self.records[node].children = children;
        let total = below + usize::from(self.records[node].demoted);
        self.records[node].demoted_below = total;
        total
    }

    /// Change a node's selection, relinking it and reweighting its placements.
    fn adopt(&mut self, node: usize, selection: Option<Priority>) {
        self.note(node);
        if self.records[node].selected != selection {
            self.show(node, false);
        }
        let parent = selection.as_ref().map_or(Parent::Unplaced, |priority| {
            self.records[node].candidates[priority].0
        });
        self.records[node].selected = selection;
        let carried = self.records[node].demoted_below;
        let before = self.records[node].parent;
        if before == parent {
            self.refresh_fallback(node);
        } else {
            self.carry(before, -isize::try_from(carried).expect("count fits"));
            self.link(node, parent);
            self.carry(parent, isize::try_from(carried).expect("count fits"));
        }
        self.refresh_demoted(node);
        let visible = !self.records[node].removed();
        self.show(node, visible);
        self.settle(node);
        self.refresh(node);
    }

    /// Move a node under `parent` in the forest, and in or out of the fallback set.
    fn link(&mut self, node: usize, parent: Parent) {
        let before = self.records[node].parent;
        if let Parent::Node(previous) = before {
            self.records[previous].children.remove(&node);
        }
        if let Parent::Node(next) = parent {
            self.records[next].children.insert(node);
        }
        self.records[node].parent = parent;
        self.refresh_fallback(node);
    }

    fn refresh_fallback(&mut self, node: usize) {
        let record = &self.records[node];
        let id = Arc::clone(&record.id);
        let exhausted = record.selected.is_none()
            && !record.candidates.is_empty()
            && record.insert.is_some()
            && !record.removed();
        if exhausted {
            self.fallback.insert(&id, node);
        } else {
            self.fallback.remove(&id, node);
        }
    }

    /// Recompute whether the node's selection is below its best candidate, carrying the change
    /// to every subtree count above it.
    fn refresh_demoted(&mut self, node: usize) {
        let record = &self.records[node];
        let demoted = !record.candidates.is_empty()
            && record.selected.as_ref() != record.candidates.keys().next_back();
        if demoted == record.demoted {
            return;
        }
        self.records[node].demoted = demoted;
        let delta = if demoted { 1 } else { -1 };
        self.records[node].demoted_below = self.records[node]
            .demoted_below
            .checked_add_signed(delta)
            .expect("count stays whole");
        let parent = self.records[node].parent;
        self.carry(parent, delta);
    }

    fn mark(&mut self, node: usize) {
        let record = &self.records[node];
        self.records[node].demoted = !record.candidates.is_empty()
            && record.selected.as_ref() != record.candidates.keys().next_back();
        self.refresh_fallback(node);
    }

    /// Add `delta` to the subtree count of every node from `parent` up.
    fn carry(&mut self, mut parent: Parent, delta: isize) {
        if delta == 0 {
            return;
        }
        while let Parent::Node(node) = parent {
            if self.records[node].insert.is_none() {
                return;
            }
            self.records[node].demoted_below = self.records[node]
                .demoted_below
                .checked_add_signed(delta)
                .expect("count stays whole");
            parent = self.records[node].parent;
        }
    }

    /// Weight the node's selected placement in its parent's order.
    fn show(&mut self, node: usize, visible: bool) {
        let record = &self.records[node];
        let Some(selected) = &record.selected else {
            return;
        };
        let Some((parent, placement)) = record.candidates.get(selected) else {
            return;
        };
        let (parent, id) = (*parent, Arc::<str>::from(placement.id()));
        if let Some(siblings) = self.siblings.get_mut(&parent) {
            siblings.show(&id, visible);
        }
    }

    /// Reweight the node's selected placement by whether a retraction of the node hides it.
    fn repaint(&mut self, node: usize) {
        let visible = !self.records[node].removed();
        self.show(node, visible);
        self.refresh_fallback(node);
    }

    /// Whether `node` renders: introduced, not retracted, and placed where it is reached.
    fn renders(&self, node: usize) -> bool {
        let record = &self.records[node];
        if record.insert.is_none() || record.removed() {
            return false;
        }
        match record.selected.as_ref() {
            None => !record.candidates.is_empty(),
            Some(selected) => {
                let placement = &record.candidates[selected].1;
                !self.unreachable.contains(placement.id())
                    && match record.parent {
                        Parent::Unplaced => false,
                        Parent::Root => true,
                        Parent::Node(parent) => self.records[parent].rendered,
                    }
            }
        }
    }

    /// Recompute whether `node` renders, and everything under it while the answer moves.
    fn settle(&mut self, node: usize) {
        let mut pending = vec![node];
        while let Some(node) = pending.pop() {
            let rendered = self.renders(node);
            if rendered == self.records[node].rendered {
                continue;
            }
            self.flip(node, rendered);
            pending.extend(self.records[node].children.iter().copied());
        }
    }

    /// Recompute rendering for `node` and its whole subtree.
    fn settle_all(&mut self, node: usize) {
        let mut pending = vec![node];
        while let Some(node) = pending.pop() {
            let rendered = self.renders(node);
            if rendered != self.records[node].rendered {
                self.flip(node, rendered);
            }
            pending.extend(self.records[node].children.iter().copied());
        }
    }

    fn flip(&mut self, node: usize, rendered: bool) {
        self.note(node);
        if let Some(insert) = &self.records[node].insert {
            let insert: Arc<str> = Arc::from(insert.id());
            if rendered {
                self.visible.insert(Arc::clone(&insert));
            } else {
                self.visible.remove(&insert);
            }
            self.moved.insert(insert);
        }
        self.records[node].rendered = rendered;
        self.refresh(node);
    }

    /// Rebuild the kept entry of a node whose rendering or placement moved.
    fn refresh(&mut self, node: usize) {
        let entry = self.records[node].rendered.then(|| self.entry(node));
        self.records[node].entry = entry;
    }

    /// Keep the node's entry as it stands, before a change that may move it.
    fn note(&mut self, node: usize) {
        if self.fallen {
            return;
        }
        let entry = self.records[node].entry.clone();
        let journal = &mut self.journal;
        if journal.notes.len() == JOURNAL_MAX {
            let dropped = JOURNAL_MAX / 2;
            journal.notes.drain(..dropped);
            journal.start += u64::try_from(dropped).expect("journal length fits");
        }
        journal.notes.push((node, entry));
    }

    /// A rendered node's entry, built from its insert and the placement it renders at.
    pub(super) fn entry(&self, node: usize) -> MaterializedTreeEntry {
        let record = &self.records[node];
        let insert = record
            .insert
            .as_ref()
            .expect("a rendered node has an insert");
        let (parent, placement) = record.placement().expect("a rendered node has a placement");
        let Operation::TreeInsert { value, .. } = insert.operation() else {
            unreachable!("a node is introduced by its insert")
        };
        let parent = match parent {
            Parent::Node(parent) => Some(&self.records[parent]),
            Parent::Root | Parent::Unplaced => None,
        };
        MaterializedTreeEntry {
            node_id: record.id.to_string(),
            production_node_id: insert.production_id().map(crate::NodeId::from_operation),
            parent_node_id: parent.map(|parent| parent.id.to_string()),
            production_parent_node_id: parent
                .and_then(|parent| parent.insert.as_ref())
                .and_then(OpRef::production_id)
                .map(crate::NodeId::from_operation),
            position_id: placement.id().to_owned(),
            production_position_id: placement
                .production_id()
                .map(crate::PositionId::from_operation),
            value: value.clone(),
        }
    }

    /// The parent a reader names: the root, a node this state holds, or none it knows.
    pub(super) fn parent(&self, parent: Option<&str>) -> Option<Parent> {
        match parent {
            None => Some(Parent::Root),
            Some(name) => self.nodes.get(name).map(|node| Parent::Node(*node)),
        }
    }

    /// One parent's ordered placements: `None` for a node no insert introduced, which holds no
    /// gaps a reader can name.
    pub(super) fn siblings_of(&self, parent: Parent) -> Option<&Siblings> {
        if let Parent::Node(node) = parent {
            self.records[node].insert.as_ref()?;
        }
        self.siblings.get(&parent)
    }

    /// Whether a retraction on the selected chain from `parent` up hides every placement under
    /// it: positions count nothing there, even where the walk never reaches.
    pub(super) fn retracted(&self, mut parent: Parent) -> bool {
        while let Parent::Node(node) = parent {
            if self.records[node].removed() {
                return true;
            }
            parent = self.records[node].parent;
        }
        false
    }

    /// Whether `parent`'s children cannot render: it is not itself rendered, whether a
    /// retraction hides it or the walk never reaches where it is placed.
    pub(super) fn hidden(&self, parent: Parent) -> bool {
        match parent {
            Parent::Root => false,
            Parent::Unplaced => true,
            Parent::Node(node) => !self.records[node].rendered,
        }
    }
}

#[cfg(feature = "testkit")]
impl Membership {
    pub fn unreachable_count(&self) -> usize {
        self.unreachable.len()
    }

    pub fn fallback_length(&self) -> usize {
        self.fallback.order.length()
    }
}
