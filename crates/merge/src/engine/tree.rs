//! The ordered node container.
//!
//! A tree is a sequence whose placements also name a parent. `TreeMove` authors a new placement
//! for an existing node, so a node has one identity and as many placements as it has been moved,
//! and siblings under one parent are ordered by the same gap-anchored walk a sequence uses.
//!
//! What a sequence cannot produce is a cycle of parents: two authors concurrently moving each
//! other's node into the other's subtree each author a legal placement, and only together do they
//! describe a loop. The law rejects a causally known cycle at authoring, so a cycle that
//! survives to here was created by concurrency alone. It is resolved rather than dropped — the
//! lowest-priority placement in the loop falls back to that node's next-best placement, and the
//! walk repeats until no loop remains. Every operation and position is kept, so a losing move
//! stays addressable by later operations instead of the last arrival winning.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use serde_json::{Map, Value};

use crate::token::PositionAffinity;

use super::{MaterializedTreeEntry, OpRef, Operation, Priority, TreeRead};

#[cfg(test)]
#[path = "tree_read_tests.rs"]
mod read_tests;

/// Every placement, insert, and retraction the container holds, keyed by the priority that both
/// orders siblings and identifies the operation for retraction.
#[derive(Default, Clone)]
pub(super) struct TreeState {
    operations: BTreeMap<Priority, OpRef>,
    /// The rendered entries, derived once per state: a page of one parent's children is asked
    /// for per block a reader opens, and each answer is the same walk until the next operation.
    rendered: OnceLock<Arc<TreeRead>>,
    membership: Membership,
}

/// Which nodes render, kept up to date as operations arrive rather than derived from the whole
/// topology each time activation asks — a structural group per block would otherwise cost the
/// document its square while it loads.
///
/// The walk in [`TreeState::topology`] decides two things per node: the placement it renders at
/// (its highest-priority candidate, demoted only to break a cycle) and whether a retraction hides
/// it or an ancestor. While every operation the container has ever counted is still counted, no
/// anchor is missing and no placement has lost to a cycle, both are local: a node renders when it
/// has an insert, is not retracted, and its selected parent renders. The moment that stops being
/// true — a group hidden, a cycle formed, a placement for a node or anchor this state has never
/// seen — membership falls back to the topology and stays there.
#[derive(Default, Clone)]
struct Membership {
    fallen: bool,
    /// Every node named so far, by id, as an index into `records`.
    nodes: HashMap<String, usize>,
    records: Vec<Node>,
    /// The parent each placement operation places under: an anchor is a gap under that parent.
    placements: HashMap<String, Parent>,
    /// The insert operations of the rendered nodes.
    visible: HashSet<Arc<str>>,
    /// Insert operations whose node's rendering flipped since activation last asked.
    moved: HashSet<Arc<str>>,
    /// Once fallen, the rendered inserts the last derivation found.
    derived: OnceLock<HashSet<Arc<str>>>,
}

#[derive(Default, Clone)]
struct Node {
    insert: Option<Arc<str>>,
    /// Every placement by priority, each naming the parent it places under.
    candidates: BTreeMap<Priority, Parent>,
    /// Where the selected placement puts the node.
    parent: Parent,
    children: HashSet<usize>,
    removed: bool,
    rendered: bool,
}

/// Where a placement puts a node: at the top, under another node, or nowhere yet.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Parent {
    #[default]
    Unplaced,
    Root,
    Node(usize),
}

impl Membership {
    /// Leave the incremental answer for the derived one. The first derivation is diffed against
    /// the last incremental state, so nothing that flipped in between goes unreported.
    fn fall(&mut self) {
        if !self.fallen {
            self.fallen = true;
            self.derived = OnceLock::from(std::mem::take(&mut self.visible));
        }
    }

    fn add(&mut self, op: &OpRef) {
        if self.fallen {
            return;
        }
        match op.operation() {
            Operation::TreeInsert {
                node_id,
                parent_node_id,
                after_position_id,
                ..
            } => {
                let Some(parent) =
                    self.gap(parent_node_id.as_deref(), after_position_id.as_deref())
                else {
                    self.fall();
                    return;
                };
                let node = self.node(node_id);
                if self.records[node].insert.is_some() {
                    self.fall();
                    return;
                }
                self.records[node].insert = Some(Arc::from(op.id()));
                self.place(op, node, parent);
            }
            Operation::TreeMove {
                node_id,
                parent_node_id,
                after_position_id,
                ..
            } => {
                let Some(parent) =
                    self.gap(parent_node_id.as_deref(), after_position_id.as_deref())
                else {
                    self.fall();
                    return;
                };
                let Some(&node) = self.nodes.get(node_id) else {
                    self.fall();
                    return;
                };
                if self.records[node].insert.is_none() {
                    self.fall();
                    return;
                }
                self.place(op, node, parent);
            }
            Operation::TreeRetract { node_id, .. } => {
                let node = self.node(node_id);
                self.records[node].removed = true;
                self.settle(node);
            }
            _ => {}
        }
    }

    fn node(&mut self, id: &str) -> usize {
        if let Some(&node) = self.nodes.get(id) {
            return node;
        }
        self.records.push(Node::default());
        let node = self.records.len() - 1;
        self.nodes.insert(id.to_owned(), node);
        node
    }

    /// The gap a placement names, as the parent it is under: `None` when the anchor is not a
    /// placement this state holds under that same parent.
    fn gap(&mut self, parent: Option<&str>, anchor: Option<&str>) -> Option<Parent> {
        let parent = parent.map_or(Parent::Root, |parent| Parent::Node(self.node(parent)));
        let anchored = anchor.is_none_or(|anchor| {
            self.placements
                .get(anchor)
                .is_some_and(|under| *under == parent)
        });
        anchored.then_some(parent)
    }

    fn place(&mut self, op: &OpRef, node: usize, parent: Parent) {
        self.placements.insert(op.id().to_owned(), parent);
        self.records[node].candidates.insert(op.priority(), parent);
        self.reselect(node);
        if !self.fallen {
            self.settle(node);
        }
    }

    /// Select the node's highest-priority placement, moving it under that parent; a parent chain
    /// that leads back to the node is a cycle the topology has to break.
    fn reselect(&mut self, node: usize) {
        let Some((_, &parent)) = self.records[node].candidates.last_key_value() else {
            return;
        };
        let current = self.records[node].parent;
        if current == parent {
            return;
        }
        let mut cursor = parent;
        while let Parent::Node(ancestor) = cursor {
            if ancestor == node {
                self.fall();
                return;
            }
            cursor = self.records[ancestor].parent;
        }
        if let Parent::Node(previous) = current {
            self.records[previous].children.remove(&node);
        }
        if let Parent::Node(parent) = parent {
            self.records[parent].children.insert(node);
        }
        self.records[node].parent = parent;
    }

    /// Recompute whether `node` renders, and everything under it while the answer moves.
    fn settle(&mut self, node: usize) {
        let mut pending = vec![node];
        while let Some(node) = pending.pop() {
            let record = &self.records[node];
            let rendered = record.insert.is_some()
                && !record.removed
                && match record.parent {
                    Parent::Unplaced => false,
                    Parent::Root => true,
                    Parent::Node(parent) => self.records[parent].rendered,
                };
            if rendered == record.rendered {
                continue;
            }
            if let Some(insert) = &record.insert {
                if rendered {
                    self.visible.insert(Arc::clone(insert));
                } else {
                    self.visible.remove(insert);
                }
                self.moved.insert(Arc::clone(insert));
            }
            pending.extend(record.children.iter().copied());
            self.records[node].rendered = rendered;
        }
    }
}

/// One derived view of the container: which placement each node renders at, and the resulting
/// parent-ordered topology.
struct Topology<'a> {
    roots: Vec<&'a str>,
    children: HashMap<&'a str, Vec<&'a str>>,
    inserts: HashMap<&'a str, &'a OpRef>,
    placements: HashMap<&'a str, &'a OpRef>,
    placement_order: HashMap<Option<&'a str>, Vec<(&'a str, bool)>>,
}

impl TreeState {
    pub(super) fn add(&mut self, op: &OpRef) {
        self.operations.insert(op.priority(), op.clone());
        self.rendered = OnceLock::new();
        self.membership.add(op);
    }

    pub(super) fn remove(&mut self, op: &OpRef) {
        self.operations.remove(&op.priority());
        self.rendered = OnceLock::new();
        // An operation taken back can revive a runner-up placement that is itself an anchor;
        // the topology is what takes that back exactly.
        self.membership.fall();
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
        let mut built = HashMap::<&str, Value>::new();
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
        let mut ids = HashSet::new();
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
        self.read().entries.clone()
    }

    pub(super) fn read(&self) -> &TreeRead {
        self.rendered
            .get_or_init(|| Arc::new(self.derive_read()))
            .as_ref()
    }

    fn derive_read(&self) -> TreeRead {
        let topology = self.topology();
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
        self.read().position(parent, anchor, affinity)
    }

    fn topology(&self) -> Topology<'_> {
        self.topology_counted(&mut 0)
    }

    fn topology_counted(&self, visits: &mut usize) -> Topology<'_> {
        let mut inserts = HashMap::<&str, &OpRef>::new();
        let mut removed = HashSet::<&str>::new();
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
        let mut candidates = HashMap::<&str, Vec<&OpRef>>::new();
        let mut by_gap = HashMap::<(Option<&str>, Option<&str>), Vec<&OpRef>>::new();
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

        let indexes = resolve_cycles(&nodes, &candidates, visits);
        let selected = |node: &str| -> Option<&OpRef> {
            candidates
                .get(node)
                .and_then(|items| items.get(*indexes.get(node).unwrap_or(&0)))
                .copied()
        };
        let mut hidden_nodes = HashMap::<&str, bool>::new();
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

        let mut children = HashMap::new();
        for parent in &nodes {
            let mut ordered = Vec::new();
            order(Some(parent), &by_gap, &selected, &hidden, &mut ordered);
            children.insert(*parent, ordered);
        }
        let mut roots = Vec::new();
        order(None, &by_gap, &selected, &hidden, &mut roots);

        let mut placement_order = HashMap::new();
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

/// Demote the lowest-priority placement in each parent cycle until none remains.
///
/// Nodes are walked in a fixed order rather than a hash order: which cycle is found first decides
/// which node is demoted when two disjoint loops exist, and two replicas holding the same
/// operations must reach the same tree.
fn resolve_cycles<'a>(
    nodes: &HashSet<&'a str>,
    candidates: &HashMap<&'a str, Vec<&'a OpRef>>,
    visits: &mut usize,
) -> HashMap<&'a str, usize> {
    let mut ordered: Vec<&str> = nodes.iter().copied().collect();
    ordered.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    let mut indexes: HashMap<&str, usize> = ordered.iter().map(|node| (*node, 0)).collect();
    loop {
        let mut visited = HashSet::new();
        let selected = |node: &str, indexes: &HashMap<&str, usize>| -> Option<&'a OpRef> {
            candidates
                .get(node)
                .and_then(|items| items.get(*indexes.get(node).unwrap_or(&0)))
                .copied()
        };
        let mut cycle = None;
        for start in &ordered {
            if visited.contains(start) {
                continue;
            }
            let mut path = Vec::new();
            let mut positions = HashMap::new();
            let mut cursor = Some(*start);
            while let Some(node) = cursor.filter(|node| nodes.contains(node)) {
                *visits += 1;
                if let Some(position) = positions.insert(node, path.len()) {
                    cycle = Some(path[position..].to_vec());
                    break;
                }
                if visited.contains(node) {
                    break;
                }
                visited.insert(node);
                path.push(node);
                cursor = selected(node, &indexes).and_then(parent_of);
            }
            if cycle.is_some() {
                break;
            }
        }
        let Some(cycle) = cycle else { break };
        let loser = cycle
            .into_iter()
            .filter_map(|node| selected(node, &indexes).map(|op| (node, op)))
            .min_by(|(_, left), (_, right)| left.priority().cmp(&right.priority()));
        let Some((loser, _)) = loser else { break };
        *indexes.entry(loser).or_default() += 1;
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
    let mut visiting = HashSet::<&str>::new();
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
    let mut visiting = HashSet::<&str>::new();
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
