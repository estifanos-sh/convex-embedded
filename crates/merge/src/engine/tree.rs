//! The ordered node container.
//!
//! A tree is a sequence whose placements also name a parent. `TreeMove` authors a new placement
//! for an existing node, so a node has one identity and as many placements as it has been moved,
//! and siblings under one parent are ordered by the same gap-anchored walk a sequence uses.
//!
//! What a sequence cannot produce is a cycle of parents: two authors concurrently moving each
//! other's node into the other's subtree each author a legal placement, and only together do they
//! describe a loop. Authoring refuses a cycle its author can see, so a cycle that survives to
//! here was created by concurrency or forged. It is resolved rather than dropped — the
//! lowest-priority placement in the loop falls back to that node's next-best placement, and the
//! walk repeats until no loop remains. Every operation and position is kept, so a losing move
//! stays addressable by later operations instead of the last arrival winning.

use crate::hash::{HashMap, HashSet};
use std::cmp::Reverse;
use std::sync::{Arc, OnceLock};

use serde_json::{Map, Value};

use crate::token::PositionAffinity;

use super::{Discard, MaterializedTreeEntry, OpRef, Operation, Priority, TreeRead};

#[path = "tree_cycle.rs"]
mod cycle;
use cycle::CycleForest;

#[path = "tree_view.rs"]
mod view;
pub use view::{TreeList, TreeView};

#[path = "tree_membership.rs"]
mod membership;
#[cfg(feature = "testkit")]
pub use membership::CycleWork;
pub(in crate::engine) use membership::Mark;
use membership::{Membership, Parent, Placed, Siblings};

/// One node's entry as it was at a mark and as it is: absent where it did not render.
pub(in crate::engine) type TreeChange = (
    String,
    Option<MaterializedTreeEntry>,
    Option<MaterializedTreeEntry>,
);

/// Every placement, insert, and retraction the container holds, keyed by the priority that both
/// orders siblings and identifies the operation for retraction.
#[derive(Default, Clone)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
pub(super) struct TreeState {
    pub operations: imbl::OrdMap<Priority, OpRef>,
    /// The rendered entries, derived once per state: a page of one parent's children is asked
    /// for per block a reader opens, and each answer is the same walk until the next operation.
    rendered: OnceLock<Arc<TreeRead>>,
    pub membership: Membership,
    /// Each node's placements, and how many inserts introduce and retractions take out each node.
    nodes: crate::hash::PersistentMap<Arc<str>, super::contributions::Contributions>,
    introduced: crate::hash::PersistentMap<Arc<str>, usize>,
    retracted: crate::hash::PersistentMap<Arc<str>, usize>,
    /// Placements and nodes a read walked, so cost gates count work rather than time.
    #[cfg(any(test, feature = "testkit"))]
    pub work: Arc<std::sync::atomic::AtomicUsize>,
}

/// One derived view of the container: which placement each node renders at, and the resulting
/// parent-ordered topology.
#[cfg_attr(feature = "testkit", visibility::make(pub))]
struct Topology<'a> {
    pub roots: Vec<&'a str>,
    pub children: HashMap<&'a str, Vec<&'a str>>,
    pub inserts: HashMap<&'a str, &'a OpRef>,
    pub placements: HashMap<&'a str, &'a OpRef>,
    pub placement_order: HashMap<Option<&'a str>, Vec<(&'a str, bool)>>,
}

impl TreeState {
    #[cfg(any(test, feature = "testkit"))]
    pub(super) fn take_work(&self) -> usize {
        self.work.swap(0, std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn add(&mut self, op: &OpRef) {
        match op.operation() {
            Operation::TreeInsert { node_id, .. } | Operation::TreeMove { node_id, .. } => {
                let held = self.nodes.entry(Arc::from(node_id.as_str())).or_default();
                held.retain(op);
                held.live(op);
                if matches!(op.operation(), Operation::TreeInsert { .. }) {
                    *self
                        .introduced
                        .entry(Arc::from(node_id.as_str()))
                        .or_default() += 1;
                }
            }
            Operation::TreeRetract { node_id, .. } => {
                *self
                    .retracted
                    .entry(Arc::from(node_id.as_str()))
                    .or_default() += 1;
            }
            _ => {}
        }
        self.operations.insert(op.priority(), op.clone());
        self.rendered = OnceLock::new();
        if self.recover() {
            return;
        }
        self.membership.add(op);
    }

    pub(super) fn contributions(&self, node: &str) -> Option<&super::contributions::Contributions> {
        self.nodes.get(node)
    }

    /// The priority of the placement `node` renders at, when it renders.
    fn selected(&self, node: &str) -> Option<Priority> {
        if self.membership.fallen {
            self.topology()
                .placements
                .get(node)
                .map(|selected| selected.priority())
        } else {
            self.membership
                .nodes
                .get(node)
                .and_then(|index| self.membership.records[*index].selected.clone())
        }
    }

    /// Whether a retraction took `node` out: its own, or one of an ancestor, which takes the
    /// subtree out with it, so the node has a placement to render at and renders at none.
    fn taken(&self, node: &str, selected: Option<&Priority>) -> bool {
        self.retracted.contains_key(node) || (selected.is_some() && !self.read().renders(node))
    }

    /// Whether a retraction took `node` out, and the placement it renders at.
    pub(super) fn placing(&self, node: &str) -> (bool, Option<OpRef>) {
        let selected = self.selected(node);
        if self.taken(node, selected.as_ref()) {
            return (true, None);
        }
        (
            false,
            selected.and_then(|selected| self.operations.get(&selected).cloned()),
        )
    }

    /// How the placement `op` stands among its node's placements, or `None` when the tree holds
    /// no such one. The placement the node renders at is its selected one, so a placement the
    /// cycle law refused, or a move of a node no insert introduces, is `discarded`; every
    /// placement of a node a retraction took out, its own or an ancestor's, is `retracted`.
    pub(super) fn disposition(&self, op: &OpRef) -> Option<super::Disposition> {
        let (Operation::TreeInsert { node_id, .. } | Operation::TreeMove { node_id, .. }) =
            op.operation()
        else {
            return None;
        };
        let node = node_id.as_str();
        let held = self.nodes.get(node)?;
        if !held.holds(op) {
            return None;
        }
        if self.retracted.contains_key(node) {
            return Some(super::Disposition::Retracted);
        }
        if !self.introduced.contains_key(node) {
            return Some(super::Disposition::Discarded);
        }
        let selected = self.selected(node);
        if self.taken(node, selected.as_ref()) {
            return Some(super::Disposition::Retracted);
        }
        let priority = op.priority();
        Some(match selected {
            Some(selected) if selected == priority => super::Disposition::Current,
            Some(selected) if priority < selected => {
                if held.maximal(op) {
                    super::Disposition::Concurrent
                } else {
                    super::Disposition::Replaced
                }
            }
            _ => super::Disposition::Discarded,
        })
    }

    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn remove(&mut self, op: &OpRef) {
        if self.operations.remove(&op.priority()).is_some() {
            let count = |counts: &mut crate::hash::PersistentMap<Arc<str>, usize>, node: &str| {
                if let Some(count) = counts.get_mut(node) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        counts.remove(node);
                    }
                }
            };
            match op.operation() {
                Operation::TreeInsert { node_id, .. } | Operation::TreeMove { node_id, .. } => {
                    if let Some(held) = self.nodes.get_mut(node_id.as_str()) {
                        held.leave(op);
                    }
                    if matches!(op.operation(), Operation::TreeInsert { .. }) {
                        count(&mut self.introduced, node_id);
                    }
                }
                Operation::TreeRetract { node_id, .. } => count(&mut self.retracted, node_id),
                _ => {}
            }
        }
        self.rendered = OnceLock::new();
        self.membership.remove(op);
        self.recover();
    }

    /// Rebuild membership from every operation once a visibility change may have taken away
    /// what made it fall; answers whether it rebuilt. Flips since the last report are carried
    /// over, so activation misses nothing across the rebuild.
    fn recover(&mut self) -> bool {
        if !(self.membership.fallen && self.membership.retry) {
            return false;
        }
        let reported = self
            .membership
            .derived
            .take()
            .unwrap_or_else(|| self.materialized());
        let mut rebuilt = Membership::default();
        for op in self.operations.values() {
            rebuilt.add(op);
        }
        if rebuilt.fallen {
            self.membership.derived = OnceLock::from(reported);
            self.membership.retry = false;
            return false;
        }
        rebuilt.moved = reported
            .symmetric_difference(&rebuilt.visible)
            .cloned()
            .collect();
        rebuilt.journal.continue_from(&self.membership.journal);
        self.membership = rebuilt;
        true
    }

    /// Whether the insert `id` introduces a node that renders.
    pub(super) fn is_materialized(&self, id: &str) -> bool {
        if !self.membership.fallen {
            return self.membership.visible.contains(id);
        }
        self.membership
            .derived
            .get_or_init(|| self.materialized())
            .contains(id)
    }

    /// The inserts whose rendering flipped since the last time activation asked.
    pub(super) fn take_moved(&mut self) -> HashSet<Arc<str>> {
        if !self.membership.fallen {
            return std::mem::take(&mut self.membership.moved);
        }
        let previous = self.membership.derived.take();
        let current = self.materialized();
        let moved = match previous {
            Some(previous) => previous.symmetric_difference(&current).cloned().collect(),
            None => current.iter().cloned().collect(),
        };
        self.membership.derived = OnceLock::from(current);
        moved
    }

    pub(super) fn observe(&self) -> Value {
        let topology = self.topology();
        let mut built = HashMap::<&str, Value>::default();
        let mut pending: Vec<_> = topology
            .roots
            .iter()
            .rev()
            .map(|node| (*node, false))
            .collect();
        while let Some((node, expanded)) = pending.pop() {
            if !expanded {
                pending.push((node, true));
                if let Some(children) = topology.children.get(node) {
                    pending.extend(children.iter().rev().map(|child| (*child, false)));
                }
                continue;
            }
            let Operation::TreeInsert { value, .. } = topology.inserts[node].operation() else {
                continue;
            };
            let children = topology
                .children
                .get(node)
                .into_iter()
                .flatten()
                .filter_map(|child| built.remove(child))
                .collect::<Vec<_>>();
            let mut observed = Map::new();
            observed.insert("id".to_owned(), Value::String(node.to_owned()));
            observed.insert(
                "value".to_owned(),
                serde_json::to_value(value).unwrap_or(Value::Null),
            );
            observed.insert("children".to_owned(), Value::Array(children));
            built.insert(node, Value::Object(observed));
        }
        let roots = topology
            .roots
            .iter()
            .filter_map(|node| built.remove(node))
            .collect::<Vec<_>>();
        let mut observed = Map::new();
        observed.insert("kind".to_owned(), Value::String("tree".to_owned()));
        observed.insert("roots".to_owned(), Value::Array(roots));
        Value::Object(observed)
    }

    /// A rendered node's value is live, so an insert that published a container reference owns
    /// that container for as long as its node is visible: the ids of every such insert, from one
    /// derivation of the topology. Activation asks about every owner in the tree at once, and a
    /// topology per question would cost the tree its square.
    fn materialized(&self) -> HashSet<Arc<str>> {
        let topology = self.topology();
        let mut ids = HashSet::default();
        let mut pending = topology.roots;
        while let Some(node) = pending.pop() {
            if let Some(op) = topology.inserts.get(node) {
                ids.insert(Arc::from(op.id()));
            }
            if let Some(children) = topology.children.get(node) {
                pending.extend(children.iter().copied());
            }
        }
        ids
    }

    pub(super) fn entries(&self) -> Vec<MaterializedTreeEntry> {
        let entries = self.read().entries.clone();
        #[cfg(any(test, feature = "testkit"))]
        self.work
            .fetch_add(entries.len(), std::sync::atomic::Ordering::Relaxed);
        entries
    }

    /// Where a change derivation starts reading this tree's journal: `None` while membership
    /// has fallen, when only a copy of the entries answers.
    pub(super) fn mark(&self) -> Option<Mark> {
        (!self.membership.fallen).then(|| self.membership.journal.mark())
    }

    /// Every node whose entry differs from what it was at `mark`, in id order, as it was and as
    /// it is; `None` when the journal no longer reaches `mark`.
    pub(super) fn changes_since(&self, mark: &Mark) -> Option<Vec<TreeChange>> {
        if self.membership.fallen {
            return None;
        }
        let mut changes: Vec<_> = self
            .membership
            .journal
            .since(mark)?
            .into_iter()
            .filter_map(|(node, before)| {
                let after = self.membership.records[node]
                    .rendered
                    .then(|| self.membership.entry(node));
                (before != after.as_ref()).then(|| {
                    (
                        self.membership.records[node].id.to_string(),
                        before.cloned(),
                        after,
                    )
                })
            })
            .collect();
        #[cfg(any(test, feature = "testkit"))]
        self.work
            .fetch_add(changes.len(), std::sync::atomic::Ordering::Relaxed);
        changes.sort_by(|left, right| left.0.cmp(&right.0));
        Some(changes)
    }

    /// Every tree operation that holds no place: a move of a node retracted or never introduced,
    /// and a placement the cycle law refused. Read off membership while it stands, else off the
    /// derived topology, so the two agree with the component's layout either way.
    pub(super) fn discarded(&self) -> Vec<(&OpRef, Discard)> {
        let mut inserts = HashSet::<&str>::default();
        let mut removed = HashSet::<&str>::default();
        for op in self.operations.values() {
            match op.operation() {
                Operation::TreeInsert { node_id, .. } => {
                    inserts.insert(node_id);
                }
                Operation::TreeRetract { node_id, .. } => {
                    removed.insert(node_id);
                }
                _ => {}
            }
        }
        let topology = self.membership.fallen.then(|| self.topology());
        let selected = |node: &str| -> Option<Option<Priority>> {
            match &topology {
                Some(topology) => Some(topology.placements.get(node).map(|op| op.priority())),
                None => self
                    .membership
                    .nodes
                    .get(node)
                    .map(|index| self.membership.records[*index].selected.clone()),
            }
        };
        let mut discarded = Vec::new();
        for op in self.operations.values() {
            let (node, moves) = match op.operation() {
                Operation::TreeMove { node_id, .. } => (node_id.as_str(), true),
                Operation::TreeInsert { node_id, .. } => (node_id.as_str(), false),
                _ => continue,
            };
            if !inserts.contains(node) || removed.contains(node) {
                if moves {
                    discarded.push((op, Discard::StructuralIdentityNotLive));
                }
                continue;
            }
            let Some(selected) = selected(node) else {
                continue;
            };
            if selected.is_none_or(|selected| op.priority() > selected) {
                discarded.push((op, Discard::TreeCycle));
            }
        }
        discarded
    }

    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn view(&self) -> TreeView<'_> {
        TreeView { state: self }
    }

    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn read(&self) -> &TreeRead {
        self.rendered
            .get_or_init(|| Arc::new(self.derive_read()))
            .as_ref()
    }

    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    fn derive_read(&self) -> TreeRead {
        let mut visits = 0;
        let topology = self.topology_counted(&mut visits);
        #[cfg(any(test, feature = "testkit"))]
        self.work
            .fetch_add(visits, std::sync::atomic::Ordering::Relaxed);
        let mut entries = Vec::with_capacity(topology.inserts.len());
        let mut pending: Vec<(Option<&str>, &str)> = topology
            .roots
            .iter()
            .rev()
            .map(|node| (None, *node))
            .collect();
        while let Some((parent, node)) = pending.pop() {
            if let Some(children) = topology.children.get(node) {
                pending.extend(children.iter().rev().map(|child| (Some(node), *child)));
            }
            let Operation::TreeInsert { value, .. } = topology.inserts[node].operation() else {
                unreachable!("a node is introduced by its insert")
            };
            // A node whose every placement lost to cycle resolution stands at the top; the
            // insert that introduced it is the placement it is addressed by there.
            let placement = topology
                .placements
                .get(node)
                .copied()
                .unwrap_or(topology.inserts[node]);
            entries.push(MaterializedTreeEntry {
                node_id: node.to_owned(),
                production_node_id: topology.inserts[node]
                    .production_id()
                    .map(crate::NodeId::from_operation),
                parent_node_id: parent.map(str::to_owned),
                production_parent_node_id: parent.and_then(|parent| {
                    topology.inserts[parent]
                        .production_id()
                        .map(crate::NodeId::from_operation)
                }),
                position_id: placement.id().to_owned(),
                production_position_id: placement
                    .production_id()
                    .map(crate::PositionId::from_operation),
                value: value.clone(),
            });
        }
        TreeRead::new(entries, topology.placement_order)
    }

    pub(super) fn position_index(
        &self,
        parent: Option<&str>,
        anchor: &str,
        affinity: PositionAffinity,
    ) -> Option<usize> {
        self.view().position(parent, anchor, affinity)
    }

    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    fn topology(&self) -> Topology<'_> {
        self.topology_counted(&mut 0)
    }

    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    fn topology_counted(&self, visits: &mut usize) -> Topology<'_> {
        let mut inserts = HashMap::<&str, &OpRef>::default();
        let mut removed = HashSet::<&str>::default();
        for op in self.operations.values() {
            match op.operation() {
                Operation::TreeInsert { node_id, .. } => {
                    inserts.insert(node_id, op);
                }
                Operation::TreeRetract { node_id, .. } => {
                    removed.insert(node_id);
                }
                _ => {}
            }
        }
        let nodes: HashSet<&str> = inserts.keys().copied().collect();

        // A placement for a node no insert introduced is not a candidate and anchors nothing: a
        // tree gap is identified by its parent as well as its anchor, so an unknown parent takes
        // its placements out of every rendered gap with it.
        let mut candidates = HashMap::<&str, Vec<&OpRef>>::default();
        let mut by_gap = HashMap::<(Option<&str>, Option<&str>), Vec<&OpRef>>::default();
        for op in self.operations.values() {
            let node_id = match op.operation() {
                Operation::TreeInsert { node_id, .. } | Operation::TreeMove { node_id, .. } => {
                    node_id.as_str()
                }
                _ => continue,
            };
            if !nodes.contains(node_id) {
                continue;
            }
            *visits += 1;
            candidates.entry(node_id).or_default().push(op);
            by_gap
                .entry((parent_of(op), after_of(op)))
                .or_default()
                .push(op);
        }
        for placements in candidates.values_mut() {
            placements.sort_by_key(|op| Reverse(op.priority()));
        }
        for placements in by_gap.values_mut() {
            placements.sort_by_key(|op| Reverse(op.priority()));
        }

        let indexes = resolve_cycles(&nodes, &candidates, &self.operations, visits);
        let selected = |node: &str| -> Option<&OpRef> {
            candidates
                .get(node)
                .and_then(|items| items.get(*indexes.get(node).unwrap_or(&0)))
                .copied()
        };
        let mut hidden_nodes = HashMap::<&str, bool>::default();
        for node in &nodes {
            let mut path = Vec::new();
            let mut cursor = Some(*node);
            let hidden = loop {
                let Some(current) = cursor else { break false };
                if let Some(&hidden) = hidden_nodes.get(current) {
                    break hidden;
                }
                *visits += 1;
                path.push(current);
                if removed.contains(current) {
                    break true;
                }
                cursor = selected(current).and_then(parent_of);
            };
            hidden_nodes.extend(path.into_iter().map(|current| (current, hidden)));
        }
        let hidden = |node: &str| hidden_nodes.get(node).copied().unwrap_or(false);

        let mut children = HashMap::default();
        for parent in &nodes {
            let mut ordered = Vec::new();
            order(Some(parent), &by_gap, &selected, &hidden, &mut ordered);
            children.insert(*parent, ordered);
        }
        let mut roots = Vec::new();
        order(None, &by_gap, &selected, &hidden, &mut roots);

        let mut placement_order = HashMap::default();
        for parent in nodes.iter().copied().map(Some).chain([None]) {
            let mut ordered = Vec::new();
            order_all(parent, &by_gap, &selected, &hidden, &mut ordered);
            placement_order.insert(parent, ordered);
        }

        // A node whose every candidate was exhausted by cycle resolution still exists. It renders
        // at the top rather than vanishing, in a stable order so two replicas agree.
        let mut fallback: Vec<&str> = nodes
            .iter()
            .copied()
            .filter(|node| selected(node).is_none() && !hidden(node))
            .collect();
        fallback.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
        roots.extend(fallback);

        let placements = nodes
            .iter()
            .filter_map(|node| selected(node).map(|placement| (*node, placement)))
            .collect();

        Topology {
            roots,
            children,
            inserts,
            placements,
            placement_order,
        }
    }
}

fn parent_of(op: &OpRef) -> Option<&str> {
    match op.operation() {
        Operation::TreeInsert { parent_node_id, .. }
        | Operation::TreeMove { parent_node_id, .. } => parent_node_id.as_deref(),
        _ => None,
    }
}

fn after_of(op: &OpRef) -> Option<&str> {
    match op.operation() {
        Operation::TreeInsert {
            after_position_id, ..
        }
        | Operation::TreeMove {
            after_position_id, ..
        } => after_position_id.as_deref(),
        _ => None,
    }
}

fn node_of(op: &OpRef) -> &str {
    match op.operation() {
        Operation::TreeInsert { node_id, .. } | Operation::TreeMove { node_id, .. } => {
            node_id.as_str()
        }
        _ => unreachable!("only tree placements are indexed by gap"),
    }
}

/// A candidate closes a cycle precisely when its node and parent are already connected by
/// higher-priority placements. Rejecting that candidate demotes the same edge the cycle walk
/// would demote, while every accepted edge remains selected.
fn resolve_cycles<'a>(
    nodes: &HashSet<&'a str>,
    candidates: &HashMap<&'a str, Vec<&'a OpRef>>,
    operations: &'a imbl::OrdMap<Priority, OpRef>,
    visits: &mut usize,
) -> HashMap<&'a str, usize> {
    let ids: HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (*node, index))
        .collect();
    let mut forest = CycleForest::new(nodes.len());
    let mut indexes = HashMap::default();
    let mut rejected = HashMap::<&str, usize>::default();
    for op in operations.values().rev() {
        let node = match op.operation() {
            Operation::TreeInsert { node_id, .. } | Operation::TreeMove { node_id, .. } => {
                node_id.as_str()
            }
            _ => continue,
        };
        let Some(&node_index) = ids.get(node) else {
            continue;
        };
        if indexes.contains_key(node) {
            continue;
        }
        *visits += 1;
        if parent_of(op)
            .and_then(|parent| ids.get(parent).copied())
            .is_some_and(|parent| !forest.connect(node_index, parent, visits))
        {
            *rejected.entry(node).or_default() += 1;
            continue;
        }
        indexes.insert(node, *rejected.get(node).unwrap_or(&0));
    }
    for node in nodes {
        if !indexes.contains_key(node) {
            indexes.insert(*node, candidates[*node].len());
        }
    }
    indexes
}

/// Walk one parent's gap chain, emitting each node at its selected placement.
///
/// Concurrent moves can anchor two placements at each other inside one parent, so the walk carries
/// the path it is on and refuses to re-enter it.
fn order<'a>(
    parent: Option<&'a str>,
    by_gap: &HashMap<(Option<&'a str>, Option<&'a str>), Vec<&'a OpRef>>,
    selected: &impl Fn(&str) -> Option<&'a OpRef>,
    hidden: &impl Fn(&str) -> bool,
    output: &mut Vec<&'a str>,
) {
    enum Step<'a> {
        /// The child at this index of this gap, and everything after it.
        Children(Option<&'a str>, usize),
        /// This placement's chain is finished, so it stops being on the path.
        Leave(&'a str),
    }
    let mut visiting = HashSet::<&str>::default();
    let mut pending = vec![Step::Children(None, 0)];
    while let Some(step) = pending.pop() {
        match step {
            Step::Leave(id) => {
                visiting.remove(id);
            }
            Step::Children(anchor, index) => {
                let Some(placement) = by_gap
                    .get(&(parent, anchor))
                    .and_then(|list| list.get(index))
                else {
                    continue;
                };
                // The next sibling waits beneath this child's whole chain.
                pending.push(Step::Children(anchor, index + 1));
                let id = placement.id();
                if !visiting.insert(id) {
                    continue;
                }
                let node = node_of(placement);
                if selected(node).is_some_and(|winner| winner.id() == id) && !hidden(node) {
                    output.push(node);
                }
                pending.push(Step::Leave(id));
                pending.push(Step::Children(Some(id), 0));
            }
        }
    }
}

fn order_all<'a>(
    parent: Option<&'a str>,
    by_gap: &HashMap<(Option<&'a str>, Option<&'a str>), Vec<&'a OpRef>>,
    selected: &impl Fn(&str) -> Option<&'a OpRef>,
    hidden: &impl Fn(&str) -> bool,
    output: &mut Vec<(&'a str, bool)>,
) {
    enum Step<'a> {
        Children(Option<&'a str>, usize),
        Leave(&'a str),
    }
    let mut visiting = HashSet::<&str>::default();
    let mut pending = vec![Step::Children(None, 0)];
    while let Some(step) = pending.pop() {
        match step {
            Step::Leave(id) => {
                visiting.remove(id);
            }
            Step::Children(anchor, index) => {
                let Some(placement) = by_gap
                    .get(&(parent, anchor))
                    .and_then(|list| list.get(index))
                else {
                    continue;
                };
                pending.push(Step::Children(anchor, index + 1));
                let id = placement.id();
                if !visiting.insert(id) {
                    continue;
                }
                let node = node_of(placement);
                let visible = selected(node).is_some_and(|winner| winner.id() == placement.id())
                    && !hidden(node);
                output.push((id, visible));
                pending.push(Step::Leave(id));
                pending.push(Step::Children(Some(id), 0));
            }
        }
    }
}
