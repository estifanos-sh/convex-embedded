//! Which nodes render, where, and in what order, kept up to date as operations arrive rather than
//! derived from the whole topology each time a reader or activation asks.
//!
//! The topology decides three things per node: the placement it renders at, whether a retraction
//! hides it or an ancestor, and where each placement sits among its parent's. The placement is the
//! first candidate, in descending priority, that the cycle law accepts: a candidate is refused
//! when its node and parent are already joined by accepted placements of higher priority. That
//! law is a priority-ordered greedy, and the forest it selects is the only one without a cycle in
//! which every node holds its first candidate not joined to it through placements of higher
//! priority, so a change is settled where it lands: a new candidate that closes a cycle wins and
//! the lowest placement on the cycle loses, the loser's own candidates are settled next, and every
//! refused candidate whose refusal ran through a placement that moved is judged again.
//!
//! A placement whose anchor is not a placement under the same parent anchors nothing and renders
//! nowhere, as the walk that never reaches it.

use crate::hash::{HashMap, HashSet, PersistentMap, PersistentSet};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use super::super::arena::Arena;

use super::super::few::Few;
use super::super::order::{Chunk, Item, Order};
use super::{after_of, Links, MaterializedTreeEntry, OpRef, Operation, Priority, Token, Tour};
use crate::OperationId;

#[derive(Default, Clone)]
pub(in crate::engine) struct Membership {
    /// Every node named so far, by id, as an index into `records`.
    pub(super) nodes: PersistentMap<OperationId, usize>,
    pub(super) records: Arena<Node>,
    /// The parent each reachable placement places under: an anchor is a gap under that parent.
    placements: PersistentMap<OperationId, Parent>,
    /// Placements whose anchor is not a reachable placement under their parent.
    unreachable: PersistentSet<OperationId>,
    /// The insert operations of the rendered nodes.
    pub(super) visible: PersistentSet<OperationId>,
    /// Insert operations whose node's rendering flipped since activation last asked.
    pub(super) moved: HashSet<OperationId>,
    /// Every reachable placement by the gap it names, highest priority first.
    gaps: PersistentMap<(Parent, Option<OperationId>), Gap>,
    /// Unreachable placements by the parent and anchor they wait on.
    stranded: PersistentMap<(Parent, OperationId), Vec<Waiting>>,
    /// Each parent's reachable placements in walk order.
    pub(super) siblings: PersistentMap<Parent, Siblings>,
    /// Nodes every candidate of which the cycle law refused, unretracted: they render at the top,
    /// after the walked roots, in id order.
    pub(super) fallback: Fallback,
    /// The forest of selected placements, keyed by each node's selection and weighted by whether
    /// it is demoted.
    links: Links,
    /// The forest again as an Euler tour, holding a token for every refused candidate.
    tour: Tour,
    /// Refused candidates to judge again before an operation is done, by node: a placement that
    /// moved was on the path that refused them.
    waiting: HashMap<usize, BTreeSet<Priority>>,
    /// The nodes `waiting` holds candidates of, in the order they were queued.
    pending: Vec<usize>,
}

/// What the cycle law makes of one candidate.
enum Verdict {
    Refused,
    /// Accepted, displacing the lowest placement of the cycle it closes, if it closes one.
    Accepted(Option<usize>),
}

/// One gap's placements, highest priority first, each with the node it places.
type Gap = Vec<(Reverse<Priority>, OpRef, usize)>;

/// A placement waiting on its anchor, with the node it places.
type Waiting = (OpRef, usize);

#[derive(Clone)]
pub(super) struct Node {
    pub(super) id: OperationId,
    pub(super) insert: Option<OpRef>,
    /// Every placement by priority, each naming the parent it places under.
    pub(super) candidates: Few<Priority, (Parent, OpRef)>,
    /// The candidate the cycle law accepted; `None` when there is none or it refused them all.
    pub(super) selected: Option<Priority>,
    /// Where the selected placement puts the node.
    pub(super) parent: Parent,
    children: PersistentSet<usize>,
    retracts: usize,
    pub(super) rendered: bool,
    /// The node's entry while it renders, kept so a read borrows it.
    pub(super) entry: Option<MaterializedTreeEntry>,
    /// Whether the cycle law refused a candidate above the selected one.
    demoted: bool,
    /// The tour token of each refused candidate whose refusal holds, by priority.
    refused: BTreeMap<Priority, usize>,
}

impl Node {
    fn new(id: OperationId) -> Self {
        Self {
            id,
            insert: None,
            candidates: Few::default(),
            selected: None,
            parent: Parent::default(),
            children: PersistentSet::default(),
            retracts: 0,
            rendered: false,
            entry: None,
            demoted: false,
            refused: BTreeMap::new(),
        }
    }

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
    locations: crate::hash::PersistentMap<OperationId, u128>,
}

#[derive(Clone)]
pub(super) struct Placed {
    id: OperationId,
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
    held: PersistentSet<usize>,
}

#[derive(Clone)]
pub(super) struct Fallen {
    /// The node's id, which the fallen nodes are ordered by in both engines, as its bytes.
    id: OperationId,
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
    fn insert(&mut self, id: OperationId, node: usize) {
        if self.held.insert(node).is_some() {
            return;
        }
        match self.order.seek(|held| held.id.cmp(&id)) {
            None => self
                .order
                .seed(Fallen { id, node }, &mut |_: &Chunk<Fallen>| {}),
            Some((label, at)) => {
                self.order.edit(
                    label,
                    |entries| entries.insert(at, Fallen { id, node }),
                    &mut |_: &Chunk<Fallen>| {},
                );
            }
        }
    }

    fn remove(&mut self, id: OperationId, node: usize) {
        if self.held.remove(&node).is_none() {
            return;
        }
        if let Some((label, at)) = self.order.seek(|held| held.id.cmp(&id)) {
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
    fn locate(&self, id: OperationId) -> Option<(u128, usize, &Placed)> {
        let label = *self.locations.get(&id)?;
        let chunk = self.order.find(label)?;
        let at = chunk.entries.iter().position(|entry| entry.id == id)?;
        Some((label, at, &chunk.entries[at]))
    }

    fn depth(&self, id: OperationId) -> Option<usize> {
        self.locate(id).map(|(_, _, placed)| placed.depth)
    }

    /// The last placement of the subtree `id` starts: its own chain and every later sibling's.
    fn end(&self, id: OperationId) -> Option<OperationId> {
        let (label, at, placed) = self.locate(id)?;
        let (label, at) = self.order.subtree_end(label, at, placed.depth)?;
        Some(self.order.find(label)?.entries[at].id)
    }

    fn insert(&mut self, after: Option<OperationId>, placed: Placed) {
        let target = after.map(|after| self.locate(after).map(|(label, at, _)| (label, at + 1)));
        let Self { order, locations } = self;
        let mut index = |chunk: &Chunk<Placed>| {
            for entry in &chunk.entries {
                locations.insert(entry.id, chunk.label);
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

    fn show(&mut self, id: OperationId, visible: bool) {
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
                    locations.insert(entry.id, chunk.label);
                }
            },
        );
    }
}

impl Membership {
    pub(super) fn add(&mut self, op: &OpRef) {
        match op.operation() {
            Operation::TreeInsert(insert) => {
                let node = self.node(insert.id);
                self.records[node].insert = Some(op.clone());
                let parent = self.under(insert.parent_node_id);
                self.records[node]
                    .candidates
                    .insert(op.priority(), (parent, op.clone()));
                let dormant: Vec<(Parent, OpRef)> =
                    self.records[node].candidates.values().cloned().collect();
                for (parent, placement) in dormant {
                    self.enter(&placement, node, parent);
                }
                self.settle_on(node);
                self.drain();
            }
            Operation::TreeMove(placed) => {
                let node = self.node(placed.node_id);
                let parent = self.under(placed.parent_node_id);
                self.records[node]
                    .candidates
                    .insert(op.priority(), (parent, op.clone()));
                if self.records[node].insert.is_none() {
                    // Admission refuses a move whose node no insert introduced, but a container
                    // that renders again replays its operations in identity order, so a move can
                    // arrive before its insert; it is no candidate until that does.
                    return;
                }
                self.enter(op, node, parent);
                self.settle_candidate(node, &op.priority());
            }
            Operation::TreeRetract { node_id, .. } => {
                let node = self.node(*node_id);
                self.records[node].retracts += 1;
                if self.records[node].retracts == 1 {
                    self.repaint(node);
                    self.settle(node);
                }
            }
            _ => {}
        }
    }

    fn node(&mut self, id: OperationId) -> usize {
        if let Some(&node) = self.nodes.get(&id) {
            return node;
        }
        self.records.push(Node::new(id));
        self.links.push();
        self.tour.push();
        let node = self.records.len() - 1;
        self.nodes.insert(id, node);
        node
    }

    fn under(&mut self, parent: Option<OperationId>) -> Parent {
        parent.map_or(Parent::Root, |parent| Parent::Node(self.node(parent)))
    }

    /// Enter one placement of a node with an insert: in its parent's walk order when its anchor
    /// is reachable there — bringing back every placement stranded on it — or stranded on its
    /// anchor until that is.
    fn enter(&mut self, op: &OpRef, node: usize, parent: Parent) {
        let id = op.id();
        if self.placements.contains_key(&id) || self.unreachable.contains(&id) {
            return;
        }
        match after_of(op) {
            Some(anchor) if self.placements.get(&anchor) != Some(&parent) => {
                self.unreachable.insert(id);
                self.stranded
                    .entry((parent, anchor))
                    .or_default()
                    .push((op.clone(), node));
            }
            _ => {
                let mut pending = vec![(op.clone(), node)];
                while let Some((op, node)) = pending.pop() {
                    let id = op.id();
                    self.unreachable.remove(&id);
                    self.reach(&op, node, parent);
                    if let Some(waiting) = self.stranded.remove(&(parent, id)) {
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
        let id = op.id();
        self.placements.insert(id, parent);
        let anchor = after_of(op);
        let gap = self.gaps.entry((parent, anchor)).or_default();
        let priority = Reverse(op.priority());
        let at = gap.partition_point(|(held, _, _)| *held < priority);
        let sibling = at.checked_sub(1).map(|before| gap[before].1.id());
        gap.insert(at, (priority, op.clone(), node));
        let siblings = self.siblings.entry(parent).or_default();
        let depth = anchor
            .and_then(|anchor| siblings.depth(anchor))
            .map_or(0, |depth| depth + 1);
        let after = match sibling {
            Some(sibling) => siblings.end(sibling),
            None => anchor,
        };
        siblings.insert(
            after,
            Placed {
                id,
                node,
                depth,
                visible: false,
            },
        );
    }

    /// Let the cycle law settle `node` after a new candidate at `priority`.
    fn settle_candidate(&mut self, node: usize, priority: &Priority) {
        let beats = self.records[node]
            .selected
            .as_ref()
            .is_none_or(|selected| priority > selected);
        if !beats {
            self.refresh_demoted(node);
            return;
        }
        // Every candidate above the selected one is refused and stays so: only the new one is
        // judged.
        match self.judge(node, priority) {
            Verdict::Accepted(loser) => self.take(node, priority.clone(), loser),
            Verdict::Refused => {
                self.refuse(node, priority);
                self.refresh_demoted(node);
            }
        }
        self.drain();
    }

    /// Judge again every refused candidate whose refusal ran through a placement that moved, each
    /// node's from the highest, until none is left: the forest is then the one the
    /// priority-ordered greedy selects, since a forest in which every node holds its first
    /// candidate not joined to it through placements of higher priority, and no cycle, is unique.
    fn drain(&mut self) {
        while let Some(node) = self.pending.pop() {
            let Some(candidates) = self.waiting.remove(&node) else {
                continue;
            };
            for priority in candidates.into_iter().rev() {
                let record = &self.records[node];
                if record
                    .selected
                    .as_ref()
                    .is_some_and(|selected| priority <= *selected)
                    || record.refused.contains_key(&priority)
                {
                    continue;
                }
                match self.judge(node, &priority) {
                    Verdict::Accepted(loser) => {
                        self.take(node, priority, loser);
                        break;
                    }
                    Verdict::Refused => self.refuse(node, &priority),
                }
            }
        }
    }

    /// Queue every refused candidate whose refusal runs through `node`'s placement, about to
    /// move: a candidate `(y → u)` is refused because `u` is below `y` through placements of
    /// higher priority, and that path runs through `node`'s placement exactly when `u` is in
    /// `node`'s subtree and `y` is not. The tour finds those alone, a logarithm squared each.
    fn release(&mut self, node: usize) {
        for token in self.tour.crossing(node) {
            let Some(Token {
                node: owner,
                priority,
            }) = self.tour.take(token)
            else {
                continue;
            };
            self.records[owner].refused.remove(&priority);
            let queued = self.waiting.entry(owner).or_default();
            if queued.is_empty() {
                self.pending.push(owner);
            }
            queued.insert(priority);
        }
    }

    /// Record `node`'s candidate at `priority` as refused by the path to its parent below it.
    fn refuse(&mut self, node: usize, priority: &Priority) {
        if self.records[node].refused.contains_key(priority) {
            return;
        }
        let Parent::Node(target) = self.records[node].candidates[priority].0 else {
            return;
        };
        let token = self.tour.refuse(node, priority.clone(), target);
        self.records[node].refused.insert(priority.clone(), token);
    }

    /// Settle `node` on its first candidate that the cycle law accepts, as the priority-ordered
    /// greedy would once every placement above is decided. A candidate whose parent is joined to
    /// the node only through a placement of lower priority wins, and that lowest placement on the
    /// cycle loses; its node is settled next.
    fn settle_on(&mut self, node: usize) {
        match self.choose(node, None) {
            None => self.adopt(node, None),
            Some((priority, loser)) => self.take(node, priority, loser),
        }
    }

    /// Put `node` on its candidate at `priority`, and when that closes a cycle, settle the loser
    /// below the placement it lost, which the cycle now refuses.
    fn take(&mut self, mut node: usize, mut priority: Priority, mut loser: Option<usize>) {
        while let Some(lowest) = loser {
            let lost = self.records[lowest]
                .selected
                .clone()
                .expect("a node on a cycle is placed");
            self.adopt(lowest, None);
            self.adopt(node, Some(priority));
            self.refuse(lowest, &lost);
            match self.choose(lowest, Some(&lost)) {
                None => {
                    self.adopt(lowest, None);
                    return;
                }
                Some((next, displaced)) => {
                    node = lowest;
                    priority = next;
                    loser = displaced;
                }
            }
        }
        self.adopt(node, Some(priority));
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
                .below(below)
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
        for (priority, _) in candidates {
            match self.judge(node, &priority) {
                Verdict::Accepted(loser) => return Some((priority, loser)),
                Verdict::Refused => self.refuse(node, &priority),
            }
        }
        None
    }

    /// Whether the cycle law accepts `node`'s candidate at `priority`, and if so the node whose
    /// placement it displaces from a cycle: refused when its parent is below `node` through
    /// placements of higher priority alone.
    fn judge(&mut self, node: usize, priority: &Priority) -> Verdict {
        let Parent::Node(target) = self.records[node].candidates[priority].0 else {
            return Verdict::Accepted(None);
        };
        if self.records[target].insert.is_none() || !self.links.holds(node, target) {
            return Verdict::Accepted(None);
        }
        match self.links.lowest(target, node) {
            Some(lowest)
                if self.records[lowest]
                    .selected
                    .as_ref()
                    .is_some_and(|lowest| lowest < priority) =>
            {
                Verdict::Accepted(Some(lowest))
            }
            _ => Verdict::Refused,
        }
    }

    /// Change a node's selection, relinking it and reweighting its placements.
    fn adopt(&mut self, node: usize, selection: Option<Priority>) {
        if self.records[node].selected != selection {
            if self.records[node].selected.is_some() {
                self.release(node);
            }
            self.show(node, false);
        }
        if let Some(selected) = &selection {
            let above = self.records[node].refused.split_off(selected);
            let below = std::mem::replace(&mut self.records[node].refused, above);
            let at = self.records[node].refused.remove(selected);
            for token in below.into_values().chain(at) {
                self.tour.take(token);
            }
        }
        let parent = selection.as_ref().map_or(Parent::Unplaced, |priority| {
            self.records[node].candidates[priority].0
        });
        self.links.set_key(node, selection.clone());
        self.records[node].selected = selection;
        if self.records[node].parent == parent {
            self.refresh_fallback(node);
        } else {
            self.link(node, parent);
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
            self.links.cut(node);
            self.tour.cut(node);
        }
        if let Parent::Node(next) = parent {
            self.records[next].children.insert(node);
            self.links.link(node, next);
            self.tour.link(node, next);
        }
        self.records[node].parent = parent;
        self.refresh_fallback(node);
    }

    fn refresh_fallback(&mut self, node: usize) {
        let record = &self.records[node];
        let id = record.id;
        let exhausted = record.selected.is_none()
            && !record.candidates.is_empty()
            && record.insert.is_some()
            && !record.removed();
        if exhausted {
            self.fallback.insert(id, node);
        } else {
            self.fallback.remove(id, node);
        }
    }

    /// Recompute whether the node's selection is below its best candidate.
    fn refresh_demoted(&mut self, node: usize) {
        let record = &self.records[node];
        let demoted = !record.candidates.is_empty()
            && record.selected.as_ref() != record.candidates.keys().next_back();
        self.records[node].demoted = demoted;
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
        let (parent, id) = (*parent, placement.id());
        if let Some(siblings) = self.siblings.get_mut(&parent) {
            siblings.show(id, visible);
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
                !self.unreachable.contains(&placement.id())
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

    fn flip(&mut self, node: usize, rendered: bool) {
        if let Some(insert) = &self.records[node].insert {
            let insert = insert.id();
            if rendered {
                self.visible.insert(insert);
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

    /// A rendered node's entry, built from its insert and the placement it renders at.
    pub(super) fn entry(&self, node: usize) -> MaterializedTreeEntry {
        let record = &self.records[node];
        let insert = record
            .insert
            .as_ref()
            .expect("a rendered node has an insert");
        let (parent, placement) = record.placement().expect("a rendered node has a placement");
        let Operation::TreeInsert(inserted) = insert.operation() else {
            unreachable!("a node is introduced by its insert")
        };
        let value = &inserted.value;
        let parent = match parent {
            Parent::Node(parent) => Some(&self.records[parent]),
            Parent::Root | Parent::Unplaced => None,
        };
        MaterializedTreeEntry {
            node_id: crate::NodeId::from_operation(insert.id()),
            parent_node_id: parent.map(|parent| crate::NodeId::from_operation(parent.id)),
            position_id: crate::PositionId::from_operation(placement.id()),
            value: value.clone(),
        }
    }

    /// The parent a reader names: the root, a node this state holds, or none it knows.
    pub(super) fn parent(&self, parent: Option<OperationId>) -> Option<Parent> {
        match parent {
            None => Some(Parent::Root),
            Some(id) => self.nodes.get(&id).map(|node| Parent::Node(*node)),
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
