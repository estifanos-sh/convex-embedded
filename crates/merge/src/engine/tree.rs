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
#[cfg(any(test, feature = "testkit"))]
use std::sync::Arc;
#[cfg(feature = "testkit")]
use std::sync::OnceLock;

#[cfg(feature = "testkit")]
use serde_json::{Map, Value};

#[cfg(feature = "testkit")]
use super::{Discard, TreeRead};
use super::{MaterializedTreeEntry, OpRef, Operation, Priority};
use crate::OperationId;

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
use membership::{Membership, Parent, Placed, Siblings};

/// Every placement, insert, and retraction the container holds, keyed by the priority that both
/// orders siblings and identifies the operation for retraction.
#[derive(Default, Clone)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
pub(super) struct TreeState {
    pub operations: imbl::OrdMap<Priority, OpRef>,
    /// The whole tree derived from scratch, the oracle the incremental membership is held to.
    #[cfg(feature = "testkit")]
    rendered: OnceLock<Arc<TreeRead>>,
    pub membership: Membership,
    /// Placements and nodes a read walked, so cost gates count work rather than time.
    #[cfg(any(test, feature = "testkit"))]
    pub work: Arc<std::sync::atomic::AtomicUsize>,
}

/// One derived view of the container: which placement each node renders at, and the resulting
/// parent-ordered topology.
#[cfg_attr(feature = "testkit", visibility::make(pub))]
struct Topology<'a> {
    pub roots: Vec<OperationId>,
    pub children: HashMap<OperationId, Vec<OperationId>>,
    pub inserts: HashMap<OperationId, &'a OpRef>,
    #[cfg(feature = "testkit")]
    pub placements: HashMap<OperationId, &'a OpRef>,
}

impl TreeState {
    #[cfg(any(test, feature = "testkit"))]
    pub(super) fn take_work(&self) -> usize {
        self.work.swap(0, std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn add(&mut self, op: &OpRef) {
        self.operations.insert(op.priority(), op.clone());
        #[cfg(feature = "testkit")]
        {
            self.rendered = OnceLock::new();
        }
        self.membership.add(op);
    }

    /// Whether the insert `id` introduces a node that renders.
    pub(super) fn is_materialized(&self, id: OperationId) -> bool {
        self.membership.visible.contains(&id)
    }

    /// The inserts whose rendering flipped since the last time activation asked.
    pub(super) fn take_moved(&mut self) -> HashSet<OperationId> {
        std::mem::take(&mut self.membership.moved)
    }

    /// The rendered nodes in pre-order, each naming its children by index.
    pub(super) fn observed(&self) -> super::Observed {
        let topology = self.topology();
        let mut tree = super::ObservedTree::default();
        // Each pending node is placed, then its parent learns its index; children are pushed
        // reversed so they are placed in order.
        let mut pending: Vec<(OperationId, Option<usize>)> = topology
            .roots
            .iter()
            .rev()
            .map(|node| (*node, None))
            .collect();
        while let Some((node, parent)) = pending.pop() {
            let Operation::TreeInsert { value, .. } = topology.inserts[&node].operation() else {
                continue;
            };
            let index = tree.nodes.len();
            tree.nodes.push(super::ObservedNode {
                id: node,
                value: value.clone(),
                children: Vec::new(),
            });
            match parent {
                Some(parent) => tree.nodes[parent].children.push(index),
                None => tree.roots.push(index),
            }
            if let Some(children) = topology.children.get(&node) {
                pending.extend(children.iter().rev().map(|child| (*child, Some(index))));
            }
        }
        super::Observed::Tree(tree)
    }

    #[cfg(feature = "testkit")]
    pub(super) fn observe(&self) -> Value {
        let topology = self.topology();
        let mut built = HashMap::<OperationId, Value>::default();
        let mut pending: Vec<_> = topology
            .roots
            .iter()
            .rev()
            .map(|node| (*node, false))
            .collect();
        while let Some((node, expanded)) = pending.pop() {
            if !expanded {
                pending.push((node, true));
                if let Some(children) = topology.children.get(&node) {
                    pending.extend(children.iter().rev().map(|child| (*child, false)));
                }
                continue;
            }
            let Operation::TreeInsert { value, .. } = topology.inserts[&node].operation() else {
                continue;
            };
            let children = topology
                .children
                .get(&node)
                .into_iter()
                .flatten()
                .filter_map(|child| built.remove(child))
                .collect::<Vec<_>>();
            let mut observed = Map::new();
            observed.insert("id".to_owned(), Value::String(node.to_string()));
            observed.insert("value".to_owned(), value.observe());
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

    /// Every tree operation that holds no place: a move of a node retracted or never introduced,
    /// and a placement the cycle law refused, read off membership.
    #[cfg(feature = "testkit")]
    pub(super) fn discarded(&self) -> Vec<(&OpRef, Discard)> {
        let mut inserts = HashSet::<OperationId>::default();
        let mut removed = HashSet::<OperationId>::default();
        for op in self.operations.values() {
            match op.operation() {
                Operation::TreeInsert { id, .. } => {
                    inserts.insert(*id);
                }
                Operation::TreeRetract { node_id, .. } => {
                    removed.insert(*node_id);
                }
                _ => {}
            }
        }
        let selected = |node: OperationId| -> Option<Option<Priority>> {
            self.membership
                .nodes
                .get(&node)
                .map(|index| self.membership.records[*index].selected.clone())
        };
        let mut discarded = Vec::new();
        for op in self.operations.values() {
            let (node, moves) = match op.operation() {
                Operation::TreeMove { node_id, .. } => (*node_id, true),
                Operation::TreeInsert { id, .. } => (*id, false),
                _ => continue,
            };
            if !inserts.contains(&node) || removed.contains(&node) {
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

    #[cfg(feature = "testkit")]
    pub fn read(&self) -> &TreeRead {
        self.rendered
            .get_or_init(|| Arc::new(self.derive_read()))
            .as_ref()
    }

    #[cfg(feature = "testkit")]
    pub fn derive_read(&self) -> TreeRead {
        let mut visits = 0;
        let topology = self.topology_counted(&mut visits);
        #[cfg(any(test, feature = "testkit"))]
        self.work
            .fetch_add(visits, std::sync::atomic::Ordering::Relaxed);
        let mut entries = Vec::with_capacity(topology.inserts.len());
        let mut pending: Vec<(Option<OperationId>, OperationId)> = topology
            .roots
            .iter()
            .rev()
            .map(|node| (None, *node))
            .collect();
        while let Some((parent, node)) = pending.pop() {
            if let Some(children) = topology.children.get(&node) {
                pending.extend(children.iter().rev().map(|child| (Some(node), *child)));
            }
            let Operation::TreeInsert { value, .. } = topology.inserts[&node].operation() else {
                unreachable!("a node is introduced by its insert")
            };
            // A node whose every placement lost to cycle resolution stands at the top; the
            // insert that introduced it is the placement it is addressed by there.
            let placement = topology
                .placements
                .get(&node)
                .copied()
                .unwrap_or(topology.inserts[&node]);
            entries.push(MaterializedTreeEntry {
                node_id: crate::NodeId::from_operation(node),
                parent_node_id: parent.map(crate::NodeId::from_operation),
                position_id: crate::PositionId::from_operation(placement.id()),
                value: value.clone(),
            });
        }
        TreeRead::new(entries)
    }

    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    fn topology(&self) -> Topology<'_> {
        self.topology_counted(&mut 0)
    }

    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    fn topology_counted(&self, visits: &mut usize) -> Topology<'_> {
        let mut inserts = HashMap::<OperationId, &OpRef>::default();
        let mut removed = HashSet::<OperationId>::default();
        for op in self.operations.values() {
            match op.operation() {
                Operation::TreeInsert { id, .. } => {
                    inserts.insert(*id, op);
                }
                Operation::TreeRetract { node_id, .. } => {
                    removed.insert(*node_id);
                }
                _ => {}
            }
        }
        let nodes: HashSet<OperationId> = inserts.keys().copied().collect();

        // A placement for a node no insert introduced is not a candidate and anchors nothing: a
        // tree gap is identified by its parent as well as its anchor, so an unknown parent takes
        // its placements out of every rendered gap with it.
        let mut candidates = HashMap::<OperationId, Vec<&OpRef>>::default();
        let mut by_gap =
            HashMap::<(Option<OperationId>, Option<OperationId>), Vec<&OpRef>>::default();
        for op in self.operations.values() {
            let Some(node_id) = node_of(op) else {
                continue;
            };
            if !nodes.contains(&node_id) {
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
        let selected = |node: OperationId| -> Option<&OpRef> {
            candidates
                .get(&node)
                .and_then(|items| items.get(*indexes.get(&node).unwrap_or(&0)))
                .copied()
        };
        let mut hidden_nodes = HashMap::<OperationId, bool>::default();
        for node in &nodes {
            let mut path = Vec::new();
            let mut cursor = Some(*node);
            let hidden = loop {
                let Some(current) = cursor else { break false };
                if let Some(&hidden) = hidden_nodes.get(&current) {
                    break hidden;
                }
                *visits += 1;
                path.push(current);
                if removed.contains(&current) {
                    break true;
                }
                cursor = selected(current).and_then(parent_of);
            };
            hidden_nodes.extend(path.into_iter().map(|current| (current, hidden)));
        }
        let hidden = |node: OperationId| hidden_nodes.get(&node).copied().unwrap_or(false);

        let mut children = HashMap::default();
        for parent in &nodes {
            let mut ordered = Vec::new();
            order(Some(*parent), &by_gap, &selected, &hidden, &mut ordered);
            children.insert(*parent, ordered);
        }
        let mut roots = Vec::new();
        order(None, &by_gap, &selected, &hidden, &mut roots);

        // A node whose every candidate was exhausted by cycle resolution still exists. It renders
        // at the top rather than vanishing, in a stable order so two replicas agree.
        let mut fallback: Vec<OperationId> = nodes
            .iter()
            .copied()
            .filter(|node| selected(*node).is_none() && !hidden(*node))
            .collect();
        // The order both engines agree on is their names' text order.
        fallback.sort_by_cached_key(ToString::to_string);
        roots.extend(fallback);

        Topology {
            roots,
            children,
            inserts,
            #[cfg(feature = "testkit")]
            placements: nodes
                .iter()
                .filter_map(|node| selected(*node).map(|placement| (*node, placement)))
                .collect(),
        }
    }
}

fn parent_of(op: &OpRef) -> Option<OperationId> {
    match op.operation() {
        Operation::TreeInsert { parent_node_id, .. }
        | Operation::TreeMove { parent_node_id, .. } => *parent_node_id,
        _ => None,
    }
}

fn after_of(op: &OpRef) -> Option<OperationId> {
    match op.operation() {
        Operation::TreeInsert {
            after_position_id, ..
        }
        | Operation::TreeMove {
            after_position_id, ..
        } => *after_position_id,
        _ => None,
    }
}

/// The node a tree placement places: an insert's own, a move's named one.
fn node_of(op: &OpRef) -> Option<OperationId> {
    match op.operation() {
        Operation::TreeInsert { .. } | Operation::TreeMove { .. } => op.operation().element(),
        _ => None,
    }
}

/// A candidate closes a cycle precisely when its node and parent are already connected by
/// higher-priority placements. Rejecting that candidate demotes the same edge the cycle walk
/// would demote, while every accepted edge remains selected.
fn resolve_cycles(
    nodes: &HashSet<OperationId>,
    candidates: &HashMap<OperationId, Vec<&OpRef>>,
    operations: &imbl::OrdMap<Priority, OpRef>,
    visits: &mut usize,
) -> HashMap<OperationId, usize> {
    let ids: HashMap<OperationId, usize> = nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (*node, index))
        .collect();
    let mut forest = CycleForest::new(nodes.len());
    let mut indexes = HashMap::default();
    let mut rejected = HashMap::<OperationId, usize>::default();
    for op in operations.values().rev() {
        let Some(node) = node_of(op) else {
            continue;
        };
        let Some(&node_index) = ids.get(&node) else {
            continue;
        };
        if indexes.contains_key(&node) {
            continue;
        }
        *visits += 1;
        if parent_of(op)
            .and_then(|parent| ids.get(&parent).copied())
            .is_some_and(|parent| !forest.connect(node_index, parent, visits))
        {
            *rejected.entry(node).or_default() += 1;
            continue;
        }
        indexes.insert(node, *rejected.get(&node).unwrap_or(&0));
    }
    for node in nodes {
        if !indexes.contains_key(node) {
            indexes.insert(*node, candidates[node].len());
        }
    }
    indexes
}

/// Walk one parent's gap chain, emitting each node at its selected placement.
///
/// Concurrent moves can anchor two placements at each other inside one parent, so the walk carries
/// the path it is on and refuses to re-enter it.
fn order<'a>(
    parent: Option<OperationId>,
    by_gap: &HashMap<(Option<OperationId>, Option<OperationId>), Vec<&'a OpRef>>,
    selected: &impl Fn(OperationId) -> Option<&'a OpRef>,
    hidden: &impl Fn(OperationId) -> bool,
    output: &mut Vec<OperationId>,
) {
    enum Step {
        /// The child at this index of this gap, and everything after it.
        Children(Option<OperationId>, usize),
        /// This placement's chain is finished, so it stops being on the path.
        Leave(OperationId),
    }
    let mut visiting = HashSet::<OperationId>::default();
    let mut pending = vec![Step::Children(None, 0)];
    while let Some(step) = pending.pop() {
        match step {
            Step::Leave(id) => {
                visiting.remove(&id);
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
                let Some(node) = node_of(placement) else {
                    continue;
                };
                if selected(node).is_some_and(|winner| winner.id() == id) && !hidden(node) {
                    output.push(node);
                }
                pending.push(Step::Leave(id));
                pending.push(Step::Children(Some(id), 0));
            }
        }
    }
}
