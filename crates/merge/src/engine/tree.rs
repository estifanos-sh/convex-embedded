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

use serde_json::{Map, Value};

use crate::token::PositionAffinity;

use super::{EngineError, MaterializedTreeEntry, OpRef, Operation, Priority};

/// Every placement, insert, and retraction the container holds, keyed by the priority that both
/// orders siblings and identifies the operation for retraction.
#[derive(Default, Clone)]
pub(super) struct TreeState {
    operations: BTreeMap<Priority, OpRef>,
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
    }

    pub(super) fn remove(&mut self, op: &OpRef) {
        self.operations.remove(&op.priority());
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
                unreachable!("a node is introduced by its insert")
            };
            let children = topology
                .children
                .get(node)
                .into_iter()
                .flatten()
                .map(|child| built.remove(child).expect("child was built first"))
                .collect::<Vec<_>>();
            let mut observed = Map::new();
            observed.insert("id".to_owned(), Value::String(node.to_owned()));
            observed.insert(
                "value".to_owned(),
                serde_json::to_value(value).expect("a canonical value serializes"),
            );
            observed.insert("children".to_owned(), Value::Array(children));
            built.insert(node, Value::Object(observed));
        }
        let roots = topology
            .roots
            .iter()
            .map(|node| built.remove(node).expect("root was built"))
            .collect::<Vec<_>>();
        let mut observed = Map::new();
        observed.insert("kind".to_owned(), Value::String("tree".to_owned()));
        observed.insert("roots".to_owned(), Value::Array(roots));
        Value::Object(observed)
    }

    /// A rendered node's value is live, so an insert that published a container reference owns
    /// that container for as long as its node is visible.
    pub(super) fn is_materialized(&self, id: &str) -> bool {
        let topology = self.topology();
        let mut pending: Vec<&str> = topology.roots.clone();
        while let Some(node) = pending.pop() {
            if topology.inserts.get(node).is_some_and(|op| op.id() == id) {
                return true;
            }
            if let Some(children) = topology.children.get(node) {
                pending.extend(children.iter().copied());
            }
        }
        false
    }

    pub(super) fn entries(&self) -> Result<Vec<MaterializedTreeEntry>, EngineError> {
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
            let position_id = topology
                .placements
                .get(node)
                .ok_or_else(|| EngineError::MissingTreePlacement(node.to_owned()))?
                .id()
                .to_owned();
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
                position_id,
                production_position_id: topology.placements[node]
                    .production_id()
                    .map(crate::PositionId::from_operation),
                value: value.clone(),
            });
        }
        Ok(entries)
    }

    pub(super) fn position_index(
        &self,
        parent: Option<&str>,
        anchor: &str,
        affinity: PositionAffinity,
    ) -> Option<usize> {
        let topology = self.topology();
        let order = topology.placement_order.get(&parent)?;
        let position = order.iter().position(|(id, _)| *id == anchor)?;
        let visible_before = order[..position]
            .iter()
            .filter(|(_, visible)| *visible)
            .count();
        Some(visible_before + usize::from(affinity == PositionAffinity::Left && order[position].1))
    }

    fn topology(&self) -> Topology<'_> {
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

        let indexes = resolve_cycles(&nodes, &candidates);
        let selected = |node: &str| -> Option<&OpRef> {
            candidates
                .get(node)
                .and_then(|items| items.get(*indexes.get(node).unwrap_or(&0)))
                .copied()
        };
        let hidden = |node: &str| -> bool {
            let mut cursor = Some(node);
            let mut seen = HashSet::new();
            while let Some(current) = cursor.filter(|current| seen.insert(*current)) {
                if removed.contains(current) {
                    return true;
                }
                cursor = selected(current).and_then(parent_of);
            }
            false
        };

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
) -> HashMap<&'a str, usize> {
    let mut ordered: Vec<&str> = nodes.iter().copied().collect();
    ordered.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    let mut indexes: HashMap<&str, usize> = ordered.iter().map(|node| (*node, 0)).collect();
    loop {
        let selected = |node: &str, indexes: &HashMap<&str, usize>| -> Option<&'a OpRef> {
            candidates
                .get(node)
                .and_then(|items| items.get(*indexes.get(node).unwrap_or(&0)))
                .copied()
        };
        let mut cycle = None;
        for start in &ordered {
            let mut path = Vec::new();
            let mut positions = HashMap::new();
            let mut cursor = Some(*start);
            while let Some(node) = cursor.filter(|node| nodes.contains(node)) {
                if let Some(position) = positions.insert(node, path.len()) {
                    cycle = Some(path[position..].to_vec());
                    break;
                }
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
