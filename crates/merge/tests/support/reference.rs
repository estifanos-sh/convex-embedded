use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

use crate::protocol::{
    CanonicalValue, ContainerKind, Group, MarkBoundaryAffinity, Operation, Scenario,
};
use num_bigint::BigInt;
use serde_json::{json, Value};

#[derive(Clone, Copy)]
struct Located<'a> {
    group: &'a Group,
    ordinal: usize,
    operation: &'a Operation,
}

fn compare_decimal(left: &str, right: &str) -> Ordering {
    left.len()
        .cmp(&right.len())
        .then_with(|| left.as_bytes().cmp(right.as_bytes()))
}

fn heights(scenario: &Scenario) -> HashMap<&str, usize> {
    let mut result = HashMap::new();
    while result.len() < scenario.groups.len() {
        for group in &scenario.groups {
            if result.contains_key(group.id.as_str()) {
                continue;
            }
            let dependency_heights: Option<Vec<_>> = group
                .dependency_group_ids
                .iter()
                .map(|dependency| result.get(dependency.as_str()).copied())
                .collect();
            if let Some(dependency_heights) = dependency_heights {
                result.insert(
                    group.id.as_str(),
                    dependency_heights
                        .into_iter()
                        .max()
                        .map_or(0, |value| value + 1),
                );
            }
        }
    }
    result
}

fn compare_located(
    left: Located<'_>,
    right: Located<'_>,
    heights: &HashMap<&str, usize>,
) -> Ordering {
    heights[left.group.id.as_str()]
        .cmp(&heights[right.group.id.as_str()])
        .then_with(|| {
            left.group
                .actor_id
                .as_bytes()
                .cmp(right.group.actor_id.as_bytes())
        })
        .then_with(|| compare_decimal(&left.group.counter, &right.group.counter))
        .then_with(|| left.ordinal.cmp(&right.ordinal))
}

fn maximum<'a>(
    values: impl Iterator<Item = Located<'a>>,
    heights: &HashMap<&str, usize>,
) -> Option<Located<'a>> {
    values.max_by(|left, right| compare_located(*left, *right, heights))
}

fn reachable_groups<'a>(scenario: &'a Scenario, delivery: &[String]) -> Vec<&'a Group> {
    let delivered: HashSet<_> = delivery.iter().map(String::as_str).collect();
    let mut reachable = HashSet::new();
    loop {
        let mut changed = false;
        for group in &scenario.groups {
            if delivered.contains(group.id.as_str())
                && group.epoch == scenario.epoch
                && !reachable.contains(group.id.as_str())
                && group
                    .dependency_group_ids
                    .iter()
                    .all(|dependency| reachable.contains(dependency.as_str()))
            {
                reachable.insert(group.id.as_str());
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    scenario
        .groups
        .iter()
        .filter(|group| reachable.contains(group.id.as_str()))
        .collect()
}

fn visible_operations<'a>(
    scenario: &'a Scenario,
    delivery: &[String],
    heights: &HashMap<&str, usize>,
) -> Vec<Located<'a>> {
    let reachable = reachable_groups(scenario, delivery);
    let mut controls = HashMap::<&str, Located<'a>>::new();
    for group in &reachable {
        for (ordinal, operation) in group.operations.iter().enumerate() {
            let Operation::GroupVisibilityAssign {
                group_id: target, ..
            } = operation
            else {
                continue;
            };
            let candidate = Located {
                group,
                ordinal,
                operation,
            };
            if controls
                .get(target.as_str())
                .is_none_or(|previous| compare_located(*previous, candidate, heights).is_lt())
            {
                controls.insert(target, candidate);
            }
        }
    }
    reachable
        .into_iter()
        .filter(|group| {
            controls.get(group.id.as_str()).is_none_or(|control| {
                matches!(
                    control.operation,
                    Operation::GroupVisibilityAssign { visible: true, .. }
                )
            })
        })
        .flat_map(|group| {
            group
                .operations
                .iter()
                .enumerate()
                .filter(|(_, operation)| {
                    !matches!(operation, Operation::GroupVisibilityAssign { .. })
                })
                .map(move |(ordinal, operation)| Located {
                    group,
                    ordinal,
                    operation,
                })
        })
        .collect()
}

fn all_operations<'a>(scenario: &'a Scenario, delivery: &[String]) -> Vec<Located<'a>> {
    reachable_groups(scenario, delivery)
        .into_iter()
        .flat_map(|group| {
            group
                .operations
                .iter()
                .enumerate()
                .filter(|(_, operation)| {
                    !matches!(operation, Operation::GroupVisibilityAssign { .. })
                })
                .map(move |(ordinal, operation)| Located {
                    group,
                    ordinal,
                    operation,
                })
        })
        .collect()
}

fn canonical_key(value: &CanonicalValue) -> String {
    serde_json::to_string(value).expect("canonical values serialize")
}

fn operation_value(operation: &Operation) -> Option<&CanonicalValue> {
    match operation {
        Operation::RegisterAssign { value, .. }
        | Operation::SetAdd { value, .. }
        | Operation::MapAssign { value, .. }
        | Operation::SequenceInsert { value, .. }
        | Operation::TextMarkAssign { value, .. }
        | Operation::TreeInsert { value, .. } => Some(value),
        _ => None,
    }
}

fn value_references_are_active(value: &CanonicalValue, active: &HashSet<&str>) -> bool {
    match value {
        CanonicalValue::Container {
            container_id: id, ..
        } => active.contains(id.as_str()),
        CanonicalValue::Array { items } => items
            .iter()
            .all(|item| value_references_are_active(item, active)),
        CanonicalValue::Object { entries } => entries
            .iter()
            .all(|entry| value_references_are_active(&entry.value, active)),
        _ => true,
    }
}

fn operation_references_are_active(operation: &Operation, active: &HashSet<&str>) -> bool {
    operation
        .container_id()
        .is_none_or(|container_id| active.contains(container_id))
        && operation_value(operation).is_none_or(|value| value_references_are_active(value, active))
}

fn winning_value<'a>(
    operations: &[Located<'a>],
    heights: &HashMap<&str, usize>,
) -> Option<Located<'a>> {
    maximum(
        operations
            .iter()
            .copied()
            .filter(|item| matches!(item.operation, Operation::RegisterAssign { .. })),
        heights,
    )
}

type RetractionCoverage = HashMap<String, HashSet<String>>;

fn surviving_set_adds<'a>(
    operations: &[Located<'a>],
    coverage: &RetractionCoverage,
) -> Vec<Located<'a>> {
    let removed: HashSet<_> = operations
        .iter()
        .flat_map(|item| match item.operation {
            Operation::SetRetract { id, .. } => coverage
                .get(id)
                .into_iter()
                .flatten()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    operations
        .iter()
        .copied()
        .filter(|item| {
            matches!(item.operation, Operation::SetAdd { ref id, .. } if !removed.contains(id.as_str()))
        })
        .collect()
}

fn winning_map_assignments<'a>(
    operations: &[Located<'a>],
    heights: &HashMap<&str, usize>,
    coverage: &RetractionCoverage,
) -> HashMap<&'a str, Located<'a>> {
    let removed: HashSet<_> = operations
        .iter()
        .flat_map(|item| match item.operation {
            Operation::MapRetract { id, .. } => coverage
                .get(id)
                .into_iter()
                .flatten()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    let mut winners = HashMap::new();
    for item in operations {
        let Operation::MapAssign { id, key, .. } = item.operation else {
            continue;
        };
        if removed.contains(id.as_str()) {
            continue;
        }
        if winners
            .get(key.as_str())
            .is_none_or(|previous| compare_located(*previous, *item, heights).is_lt())
        {
            winners.insert(key.as_str(), *item);
        }
    }
    winners
}

/// The same walk over placements, with an explicit stack for the same reason.
///
/// One sibling at a time: the child is entered, its whole subtree finishes, and only then is the
/// next sibling reached. Scheduling every sibling up front would emit them all before any subtree
/// and would also mark them visited before they were reached, which changes what the cycle guard
/// means.
fn visit_sequence<'a>(
    anchor: Option<&'a str>,
    by_anchor: &HashMap<Option<&'a str>, Vec<Located<'a>>>,
    winners: &HashMap<&str, Located<'a>>,
    removed: &HashSet<&str>,
    visiting: &mut HashSet<&'a str>,
    output: &mut Vec<&'a str>,
) {
    enum Step<'a> {
        /// The child at this index of this anchor, and everything after it.
        Children(Option<&'a str>, usize),
        /// This placement's subtree is finished, so it stops being on the path.
        Leave(&'a str),
    }
    let mut pending = vec![Step::Children(anchor, 0)];
    while let Some(step) = pending.pop() {
        match step {
            Step::Leave(id) => {
                visiting.remove(id);
            }
            Step::Children(at, index) => {
                let Some(placement) = by_anchor.get(&at).and_then(|list| list.get(index)) else {
                    continue;
                };
                // The next sibling waits beneath this child's whole subtree.
                pending.push(Step::Children(at, index + 1));
                let id = placement.operation.id();
                if !visiting.insert(id) {
                    continue;
                }
                let element_id = match placement.operation {
                    Operation::SequenceInsert { element_id, .. }
                    | Operation::SequenceMove { element_id, .. } => element_id.as_str(),
                    _ => unreachable!("only placements are indexed"),
                };
                if winners
                    .get(element_id)
                    .is_some_and(|winner| winner.operation.id() == placement.operation.id())
                    && !removed.contains(element_id)
                {
                    output.push(element_id);
                }
                pending.push(Step::Leave(id));
                pending.push(Step::Children(Some(id), 0));
            }
        }
    }
}

fn sequence_order<'a>(operations: &[Located<'a>], heights: &HashMap<&str, usize>) -> Vec<&'a str> {
    let inserted: HashSet<_> = operations
        .iter()
        .filter_map(|item| match item.operation {
            Operation::SequenceInsert { element_id, .. } => Some(element_id.as_str()),
            _ => None,
        })
        .collect();
    let removed: HashSet<_> = operations
        .iter()
        .filter_map(|item| match item.operation {
            Operation::SequenceRetract { element_id, .. } => Some(element_id.as_str()),
            _ => None,
        })
        .collect();
    let mut winners = HashMap::<&str, Located<'a>>::new();
    let mut by_anchor = HashMap::<Option<&str>, Vec<Located<'a>>>::new();
    for item in operations {
        let (element_id, after) = match item.operation {
            Operation::SequenceInsert {
                element_id,
                after_position_id,
                ..
            }
            | Operation::SequenceMove {
                element_id,
                after_position_id,
                ..
            } => (element_id.as_str(), after_position_id.as_deref()),
            _ => continue,
        };
        if inserted.contains(element_id)
            && winners
                .get(element_id)
                .is_none_or(|previous| compare_located(*previous, *item, heights).is_lt())
        {
            winners.insert(element_id, *item);
        }
        by_anchor.entry(after).or_default().push(*item);
    }
    for placements in by_anchor.values_mut() {
        placements.sort_by(|left, right| compare_located(*right, *left, heights));
    }
    let mut output = Vec::new();
    visit_sequence(
        None,
        &by_anchor,
        &winners,
        &removed,
        &mut HashSet::new(),
        &mut output,
    );
    output
}

#[derive(Clone)]
struct TextScalar<'a> {
    id: String,
    character: char,
    after: Option<String>,
    source: Located<'a>,
}

/// Walk the anchor chain with an explicit stack rather than the call stack.
///
/// A document's scalars form one chain as long as the text itself — ten thousand appended
/// characters are ten thousand links — so recursing per scalar overflows on documents people
/// actually write. The traversal order is unchanged: children are pushed in reverse so they pop in
/// the order they would have been recursed into.
fn visit_text<'a>(
    anchor: Option<&str>,
    scalars: &[TextScalar<'a>],
    by_anchor: &HashMap<Option<&str>, Vec<usize>>,
    removed: &HashSet<&str>,
    output: &mut Vec<TextScalar<'a>>,
) {
    let mut pending: Vec<usize> = Vec::new();
    if let Some(children) = by_anchor.get(&anchor) {
        pending.extend(children.iter().rev().copied());
    }
    while let Some(index) = pending.pop() {
        let scalar = &scalars[index];
        if !removed.contains(scalar.id.as_str()) {
            output.push(scalar.clone());
        }
        if let Some(children) = by_anchor.get(&Some(scalar.id.as_str())) {
            pending.extend(children.iter().rev().copied());
        }
    }
}

fn text_scalars<'a>(
    operations: &[Located<'a>],
    heights: &HashMap<&str, usize>,
) -> Vec<TextScalar<'a>> {
    let mut scalars = Vec::new();
    for item in operations {
        let Operation::TextInsert {
            id,
            after_scalar_id: after,
            text,
            ..
        } = item.operation
        else {
            continue;
        };
        for (offset, character) in text.chars().enumerate() {
            scalars.push(TextScalar {
                id: format!("{id}/{offset}"),
                character,
                after: if offset == 0 {
                    after.clone()
                } else {
                    Some(format!("{id}/{}", offset - 1))
                },
                source: *item,
            });
        }
    }
    let mut by_anchor = HashMap::<Option<&str>, Vec<usize>>::new();
    for (index, scalar) in scalars.iter().enumerate() {
        by_anchor
            .entry(scalar.after.as_deref())
            .or_default()
            .push(index);
    }
    for indexes in by_anchor.values_mut() {
        indexes.sort_by(|left, right| {
            compare_located(scalars[*right].source, scalars[*left].source, heights)
        });
    }
    let mut output = Vec::new();
    visit_text(None, &scalars, &by_anchor, &HashSet::new(), &mut output);
    output
}

fn tree_parent(operation: &Operation) -> Option<&str> {
    match operation {
        Operation::TreeInsert { parent_node_id, .. }
        | Operation::TreeMove { parent_node_id, .. } => parent_node_id.as_deref(),
        _ => None,
    }
}

fn tree_after(operation: &Operation) -> Option<&str> {
    match operation {
        Operation::TreeInsert {
            after_position_id, ..
        }
        | Operation::TreeMove {
            after_position_id, ..
        } => after_position_id.as_deref(),
        _ => None,
    }
}

struct TreeState<'a> {
    roots: Vec<&'a str>,
    children: HashMap<&'a str, Vec<&'a str>>,
    values: HashMap<&'a str, &'a CanonicalValue>,
}

type TreeCandidates<'a> = HashMap<&'a str, Vec<Located<'a>>>;
type TreeGaps<'a> = HashMap<(Option<&'a str>, Option<&'a str>), Vec<Located<'a>>>;

fn selected_tree<'a>(
    node_id: &str,
    candidates: &TreeCandidates<'a>,
    indexes: &HashMap<&str, usize>,
) -> Option<Located<'a>> {
    candidates
        .get(node_id)
        .and_then(|items| items.get(*indexes.get(node_id).unwrap_or(&0)))
        .copied()
}

fn resolve_tree_cycles<'a>(
    nodes: &HashSet<&'a str>,
    candidates: &TreeCandidates<'a>,
    heights: &HashMap<&str, usize>,
) -> HashMap<&'a str, usize> {
    let mut indexes: HashMap<_, _> = nodes.iter().copied().map(|node_id| (node_id, 0)).collect();
    loop {
        let mut cycle = None;
        for start in nodes {
            let mut path = Vec::new();
            let mut positions = HashMap::new();
            let mut cursor = Some(*start);
            while let Some(node_id) = cursor.filter(|node_id| nodes.contains(node_id)) {
                if let Some(position) = positions.insert(node_id, path.len()) {
                    cycle = Some(path[position..].to_vec());
                    break;
                }
                path.push(node_id);
                cursor = selected_tree(node_id, candidates, &indexes)
                    .and_then(|item| tree_parent(item.operation));
            }
            if cycle.is_some() {
                break;
            }
        }
        let Some(cycle) = cycle else { break };
        let loser = cycle
            .into_iter()
            .filter_map(|node_id| {
                selected_tree(node_id, candidates, &indexes).map(|item| (node_id, item))
            })
            .min_by(|(_, left), (_, right)| compare_located(*left, *right, heights));
        let Some((loser, _)) = loser else { break };
        *indexes.entry(loser).or_default() += 1;
    }
    indexes
}

fn tree_is_hidden(
    node_id: &str,
    candidates: &TreeCandidates<'_>,
    indexes: &HashMap<&str, usize>,
    removed: &HashSet<&str>,
) -> bool {
    let mut cursor = Some(node_id);
    let mut seen = HashSet::new();
    while let Some(current) = cursor.filter(|current| seen.insert(*current)) {
        if removed.contains(current) {
            return true;
        }
        cursor = selected_tree(current, candidates, indexes)
            .and_then(|item| tree_parent(item.operation));
    }
    false
}

fn order_tree<'a>(
    parent_node_id: Option<&'a str>,
    anchor: Option<&'a str>,
    by_gap: &TreeGaps<'a>,
    selected: &impl Fn(&str) -> Option<Located<'a>>,
    hidden: &impl Fn(&str) -> bool,
    visiting: &mut HashSet<&'a str>,
    output: &mut Vec<&'a str>,
) {
    for placement in by_gap.get(&(parent_node_id, anchor)).into_iter().flatten() {
        if !visiting.insert(placement.operation.id()) {
            continue;
        }
        let node_id = match placement.operation {
            Operation::TreeInsert { node_id, .. } | Operation::TreeMove { node_id, .. } => {
                node_id.as_str()
            }
            _ => unreachable!("only tree placements are indexed"),
        };
        if selected(node_id).is_some_and(|winner| winner.operation.id() == placement.operation.id())
            && !hidden(node_id)
        {
            output.push(node_id);
        }
        order_tree(
            parent_node_id,
            Some(placement.operation.id()),
            by_gap,
            selected,
            hidden,
            visiting,
            output,
        );
        visiting.remove(placement.operation.id());
    }
}

fn tree_state<'a>(operations: &[Located<'a>], heights: &HashMap<&str, usize>) -> TreeState<'a> {
    let values: HashMap<_, _> = operations
        .iter()
        .filter_map(|item| match item.operation {
            Operation::TreeInsert { node_id, value, .. } => Some((node_id.as_str(), value)),
            _ => None,
        })
        .collect();
    let nodes: HashSet<_> = values.keys().copied().collect();
    let removed: HashSet<_> = operations
        .iter()
        .filter_map(|item| match item.operation {
            Operation::TreeRetract { node_id, .. } => Some(node_id.as_str()),
            _ => None,
        })
        .collect();
    let mut candidates = TreeCandidates::new();
    let mut by_gap = TreeGaps::new();
    for item in operations {
        let node_id = match item.operation {
            Operation::TreeInsert { node_id, .. } | Operation::TreeMove { node_id, .. } => {
                node_id.as_str()
            }
            _ => continue,
        };
        if nodes.contains(node_id) {
            candidates.entry(node_id).or_default().push(*item);
            by_gap
                .entry((tree_parent(item.operation), tree_after(item.operation)))
                .or_default()
                .push(*item);
        }
    }
    for placements in candidates.values_mut() {
        placements.sort_by(|left, right| compare_located(*right, *left, heights));
    }
    for placements in by_gap.values_mut() {
        placements.sort_by(|left, right| compare_located(*right, *left, heights));
    }
    let indexes = resolve_tree_cycles(&nodes, &candidates, heights);
    let selected_at = |node_id: &str| selected_tree(node_id, &candidates, &indexes);
    let hidden = |node_id: &str| tree_is_hidden(node_id, &candidates, &indexes, &removed);
    let mut children = HashMap::new();
    for parent_node_id in &nodes {
        let mut ordered = Vec::new();
        order_tree(
            Some(*parent_node_id),
            None,
            &by_gap,
            &selected_at,
            &hidden,
            &mut HashSet::new(),
            &mut ordered,
        );
        children.insert(*parent_node_id, ordered);
    }
    let mut roots = Vec::new();
    order_tree(
        None,
        None,
        &by_gap,
        &selected_at,
        &hidden,
        &mut HashSet::new(),
        &mut roots,
    );
    let mut fallback: Vec<_> = nodes
        .iter()
        .copied()
        .filter(|node_id| selected_at(node_id).is_none() && !hidden(node_id))
        .collect();
    fallback.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    roots.extend(fallback);
    TreeState {
        roots,
        children,
        values,
    }
}

fn materialized_ids<'a>(
    kind: ContainerKind,
    operations: &[Located<'a>],
    heights: &HashMap<&str, usize>,
    coverage: &RetractionCoverage,
) -> HashSet<&'a str> {
    match kind {
        ContainerKind::Register => winning_value(operations, heights)
            .map_or_else(HashSet::new, |winner| {
                HashSet::from([winner.operation.id()])
            }),
        ContainerKind::Set => surviving_set_adds(operations, coverage)
            .into_iter()
            .map(|item| item.operation.id())
            .collect(),
        ContainerKind::Map => winning_map_assignments(operations, heights, coverage)
            .into_values()
            .map(|item| item.operation.id())
            .collect(),
        ContainerKind::Sequence => sequence_order(operations, heights).into_iter().collect(),
        ContainerKind::Tree => {
            let state = tree_state(operations, heights);
            state
                .roots
                .iter()
                .chain(state.children.values().flatten())
                .copied()
                .collect()
        }
        ContainerKind::Count | ContainerKind::Text => HashSet::new(),
    }
}

fn observe_value(operations: &[Located<'_>], heights: &HashMap<&str, usize>) -> Value {
    winning_value(operations, heights).map_or_else(
        || json!({ "kind": "register", "assigned": false }),
        |winner| match winner.operation {
            Operation::RegisterAssign { value, .. } => {
                json!({ "kind": "register", "assigned": true, "value": value })
            }
            _ => unreachable!("winner is a value assignment"),
        },
    )
}

fn observe_count(operations: &[Located<'_>]) -> Value {
    let value: BigInt = operations
        .iter()
        .filter_map(|item| match item.operation {
            Operation::CountAdd { delta, .. } => Some(
                delta
                    .parse::<BigInt>()
                    .expect("validated count deltas parse as integers"),
            ),
            _ => None,
        })
        .sum();
    json!({ "kind": "count", "value": value.to_string() })
}

fn observe_set(operations: &[Located<'_>], coverage: &RetractionCoverage) -> Value {
    let mut values = HashMap::new();
    for item in surviving_set_adds(operations, coverage) {
        if let Operation::SetAdd { value, .. } = item.operation {
            values.entry(canonical_key(value)).or_insert(value);
        }
    }
    let mut values: Vec<_> = values.into_iter().collect();
    values.sort_by(|(left, _), (right, _)| left.as_bytes().cmp(right.as_bytes()));
    json!({
        "kind": "set",
        "values": values.into_iter().map(|(_, value)| value).collect::<Vec<_>>()
    })
}

fn observe_map(
    operations: &[Located<'_>],
    heights: &HashMap<&str, usize>,
    coverage: &RetractionCoverage,
) -> Value {
    let winners = winning_map_assignments(operations, heights, coverage);
    let mut keys: Vec<_> = winners.keys().copied().collect();
    keys.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    let entries: Vec<_> = keys
        .into_iter()
        .map(|key| match winners[key].operation {
            Operation::MapAssign { value, .. } => json!({ "key": key, "value": value }),
            _ => unreachable!("map winner is an assignment"),
        })
        .collect();
    json!({ "kind": "map", "entries": entries })
}

fn observe_sequence(operations: &[Located<'_>], heights: &HashMap<&str, usize>) -> Value {
    let values: HashMap<_, _> = operations
        .iter()
        .filter_map(|item| match item.operation {
            Operation::SequenceInsert {
                element_id, value, ..
            } => Some((element_id.as_str(), value)),
            _ => None,
        })
        .collect();
    let elements: Vec<_> = sequence_order(operations, heights)
        .into_iter()
        .map(|id| json!({ "id": id, "value": values[id] }))
        .collect();
    json!({ "kind": "sequence", "elements": elements })
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum TextMarkMutant {
    CollapseFixedToExpand,
    CoverKnownEnclosed,
}

fn mark_causal_closure<'a>(scenario: &'a Scenario, mark: Located<'a>) -> HashSet<&'a str> {
    let definitions: HashMap<_, _> = scenario
        .groups
        .iter()
        .map(|group| (group.id.as_str(), group))
        .collect();
    let mut causal = HashSet::new();
    let mut pending: Vec<_> = mark
        .group
        .dependency_group_ids
        .iter()
        .map(String::as_str)
        .collect();
    while let Some(id) = pending.pop() {
        if causal.insert(id) {
            pending.extend(
                definitions[id]
                    .dependency_group_ids
                    .iter()
                    .map(String::as_str),
            );
        }
    }
    causal
}

fn text_mark_knows_scalar(
    causal: &HashSet<&str>,
    mark: Located<'_>,
    scalar: &TextScalar<'_>,
) -> bool {
    causal.contains(scalar.source.group.id.as_str())
        || (scalar.source.group.id == mark.group.id && scalar.source.ordinal < mark.ordinal)
}

/// The half of mark coverage that depends on the mark alone.
///
/// Deriving it costs a causal closure and a topology sort, and neither reads the
/// scalar being tested — so computing it inside the per-scalar loop made a
/// marked document cost time in the cube of its length. One document with a
/// hundred marks was minutes of work to read once.
struct MarkCoverage<'a> {
    scalar_ids: &'a [String],
    start_index: usize,
    end_index: usize,
    /// The mark's causal closure. Deriving it walks every group in the scenario,
    /// and the scalar only ever asks whether its own author is inside.
    causal: HashSet<&'a str>,
}

fn mark_coverage<'a>(
    mark: Located<'a>,
    topology: &[TextScalar<'a>],
    heights: &HashMap<&str, usize>,
    scenario: &'a Scenario,
    mutant: Option<TextMarkMutant>,
) -> MarkCoverage<'a> {
    let (scalar_ids, affinity) = match mark.operation {
        Operation::TextMarkAssign {
            scalar_ids,
            affinity,
            ..
        }
        | Operation::TextMarkRetract {
            scalar_ids,
            affinity,
            ..
        } => (scalar_ids, affinity.expect("validated mark affinity")),
        _ => unreachable!("mark coverage only evaluates mark operations"),
    };
    let causal = mark_causal_closure(scenario, mark);
    let author = author_view(scenario, mark, heights);
    let author_topology = text_scalars(&author, heights);
    let removed: HashSet<_> = author
        .iter()
        .flat_map(|item| match item.operation {
            Operation::TextRetract { scalar_ids, .. } => {
                scalar_ids.iter().map(String::as_str).collect::<Vec<_>>()
            }
            _ => Vec::new(),
        })
        .collect();
    let visible: Vec<_> = author_topology
        .iter()
        .filter(|item| !removed.contains(item.id.as_str()))
        .collect();
    let first = visible
        .iter()
        .position(|item| item.id == scalar_ids[0])
        .expect("validated mark start");
    let last_id = scalar_ids.last().expect("validated nonempty mark range");
    let last = visible
        .iter()
        .position(|item| item.id == *last_id)
        .expect("validated mark end");
    let (start_affinity, end_affinity) = if mutant == Some(TextMarkMutant::CollapseFixedToExpand) {
        (MarkBoundaryAffinity::Expand, MarkBoundaryAffinity::Expand)
    } else {
        (affinity.start, affinity.end)
    };
    let start_anchor = match start_affinity {
        MarkBoundaryAffinity::Fixed => Some(visible[first].id.as_str()),
        MarkBoundaryAffinity::Expand => {
            first.checked_sub(1).map(|index| visible[index].id.as_str())
        }
    };
    let end_anchor = match end_affinity {
        MarkBoundaryAffinity::Fixed => Some(visible[last].id.as_str()),
        MarkBoundaryAffinity::Expand => visible.get(last + 1).map(|item| item.id.as_str()),
    };
    let start_index = match start_affinity {
        MarkBoundaryAffinity::Fixed => topology
            .iter()
            .position(|item| Some(item.id.as_str()) == start_anchor)
            .expect("fixed start anchor belongs to topology"),
        MarkBoundaryAffinity::Expand => start_anchor.map_or(0, |anchor| {
            topology
                .iter()
                .position(|item| item.id == anchor)
                .expect("expand start anchor belongs to topology")
                + 1
        }),
    };
    let end_index = match end_affinity {
        MarkBoundaryAffinity::Fixed => {
            topology
                .iter()
                .position(|item| Some(item.id.as_str()) == end_anchor)
                .expect("fixed end anchor belongs to topology")
                + 1
        }
        MarkBoundaryAffinity::Expand => end_anchor.map_or(topology.len(), |anchor| {
            topology
                .iter()
                .position(|item| item.id == anchor)
                .expect("expand end anchor belongs to topology")
        }),
    };
    MarkCoverage {
        scalar_ids,
        start_index,
        end_index,
        causal,
    }
}

/// The half that does depend on the scalar, given the mark's window.
fn text_mark_covers(
    mark: Located<'_>,
    scalar: &TextScalar<'_>,
    coverage: &MarkCoverage<'_>,
    scalar_index: usize,
    mutant: Option<TextMarkMutant>,
) -> bool {
    if coverage.scalar_ids.contains(&scalar.id) {
        return true;
    }
    if text_mark_knows_scalar(&coverage.causal, mark, scalar)
        && mutant != Some(TextMarkMutant::CoverKnownEnclosed)
    {
        return false;
    }
    (coverage.start_index..coverage.end_index).contains(&scalar_index)
}

fn observe_text(
    scenario: &Scenario,
    all_operations: &[Located<'_>],
    operations: &[Located<'_>],
    heights: &HashMap<&str, usize>,
    mutant: Option<TextMarkMutant>,
) -> Value {
    let topology = text_scalars(all_operations, heights);
    let removed: HashSet<_> = operations
        .iter()
        .flat_map(|item| match item.operation {
            Operation::TextRetract { scalar_ids, .. } => {
                scalar_ids.iter().map(String::as_str).collect::<Vec<_>>()
            }
            _ => Vec::new(),
        })
        .collect();
    let visible_groups: HashSet<_> = operations
        .iter()
        .map(|item| item.group.id.as_str())
        .collect();
    let scalars: Vec<_> = topology
        .iter()
        .filter(|scalar| {
            visible_groups.contains(scalar.source.group.id.as_str())
                && !removed.contains(scalar.id.as_str())
        })
        .cloned()
        .collect();
    // One window per mark and one index over the topology, both built before the
    // scalar loop rather than inside it.
    let scalar_index: HashMap<&str, usize> = topology
        .iter()
        .enumerate()
        .map(|(index, item)| (item.id.as_str(), index))
        .collect();
    let coverage: HashMap<(&str, usize), MarkCoverage<'_>> = operations
        .iter()
        .filter(|item| {
            matches!(
                item.operation,
                Operation::TextMarkAssign { .. } | Operation::TextMarkRetract { .. }
            )
        })
        .map(|item| {
            (
                (item.group.id.as_str(), item.ordinal),
                mark_coverage(*item, &topology, heights, scenario, mutant),
            )
        })
        .collect();
    let mut marks = Vec::new();
    for scalar in &scalars {
        let index = *scalar_index
            .get(scalar.id.as_str())
            .expect("scalar belongs to topology");
        marks.extend(scalar_marks(
            scalar, index, operations, &coverage, heights, mutant,
        ));
    }
    let text: String = scalars.iter().map(|scalar| scalar.character).collect();
    let scalar_ids: Vec<_> = scalars.iter().map(|scalar| scalar.id.as_str()).collect();
    json!({ "kind": "text", "text": text, "scalars": scalar_ids, "marks": marks })
}

/// The marks that resolve onto one visible scalar, in ascending key order.
///
/// Split out of `observe_text` so the scalar walk and the mark resolution read as two steps.
/// The resolution itself is unchanged.
fn scalar_marks(
    scalar: &TextScalar<'_>,
    index: usize,
    operations: &[Located<'_>],
    coverage: &HashMap<(&str, usize), MarkCoverage<'_>>,
    heights: &HashMap<&str, usize>,
    mutant: Option<TextMarkMutant>,
) -> Vec<Value> {
    let mut marks = Vec::new();
    let mut keys = HashSet::new();
    for item in operations {
        match item.operation {
            Operation::TextMarkAssign {
                scalar_ids: items,
                key,
                ..
            }
            | Operation::TextMarkRetract {
                scalar_ids: items,
                key,
                ..
            } if coverage
                .get(&(item.group.id.as_str(), item.ordinal))
                .is_some_and(|window| text_mark_covers(*item, scalar, window, index, mutant)) =>
            {
                keys.insert(key.as_str());
            }
            _ => {}
        }
    }
    let mut keys: Vec<_> = keys.into_iter().collect();
    keys.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    for key in keys {
        let winner = maximum(
            operations
                .iter()
                .copied()
                .filter(|item| match item.operation {
                    Operation::TextMarkAssign {
                        scalar_ids: _,
                        key: candidate,
                        ..
                    }
                    | Operation::TextMarkRetract {
                        scalar_ids: _,
                        key: candidate,
                        ..
                    } => {
                        candidate == key
                            && coverage
                                .get(&(item.group.id.as_str(), item.ordinal))
                                .is_some_and(|window| {
                                    text_mark_covers(*item, scalar, window, index, mutant)
                                })
                    }
                    _ => false,
                }),
            heights,
        );
        if let Some(Located {
            operation: Operation::TextMarkAssign { value, .. },
            ..
        }) = winner
        {
            marks.push(json!({ "item": scalar.id, "key": key, "value": value }));
        }
    }
    marks
}

fn tree_node(node_id: &str, state: &TreeState<'_>) -> Value {
    json!({
        "id": node_id,
        "value": state.values[node_id],
        "children": state.children.get(node_id).into_iter().flatten()
            .map(|child| tree_node(child, state)).collect::<Vec<_>>()
    })
}

fn observe_tree(operations: &[Located<'_>], heights: &HashMap<&str, usize>) -> Value {
    let state = tree_state(operations, heights);
    json!({
        "kind": "tree",
        "roots": state.roots.iter().map(|node_id| tree_node(node_id, &state)).collect::<Vec<_>>()
    })
}

fn author_view<'a>(
    scenario: &'a Scenario,
    source: Located<'a>,
    heights: &HashMap<&str, usize>,
) -> Vec<Located<'a>> {
    let definitions: HashMap<_, _> = scenario
        .groups
        .iter()
        .map(|group| (group.id.as_str(), group))
        .collect();
    let mut ids = HashSet::new();
    let mut pending: Vec<_> = source
        .group
        .dependency_group_ids
        .iter()
        .map(String::as_str)
        .collect();
    while let Some(id) = pending.pop() {
        if !ids.insert(id) {
            continue;
        }
        if let Some(group) = definitions.get(id) {
            pending.extend(group.dependency_group_ids.iter().map(String::as_str));
        }
    }
    let causal: Vec<_> = scenario
        .groups
        .iter()
        .filter(|group| ids.contains(group.id.as_str()))
        .collect();
    let mut controls = HashMap::<&str, Located<'a>>::new();
    for group in &causal {
        for (ordinal, operation) in group.operations.iter().enumerate() {
            let Operation::GroupVisibilityAssign {
                group_id: target, ..
            } = operation
            else {
                continue;
            };
            let candidate = Located {
                group,
                ordinal,
                operation,
            };
            if controls
                .get(target.as_str())
                .is_none_or(|previous| compare_located(*previous, candidate, heights).is_lt())
            {
                controls.insert(target, candidate);
            }
        }
    }
    let mut result: Vec<_> = causal
        .into_iter()
        .filter(|group| {
            controls.get(group.id.as_str()).is_none_or(|control| {
                matches!(
                    control.operation,
                    Operation::GroupVisibilityAssign { visible: true, .. }
                )
            })
        })
        .flat_map(|group| {
            group
                .operations
                .iter()
                .enumerate()
                .filter(|(_, operation)| {
                    !matches!(operation, Operation::GroupVisibilityAssign { .. })
                })
                .map(move |(ordinal, operation)| Located {
                    group,
                    ordinal,
                    operation,
                })
        })
        .collect();
    result.extend(
        source.group.operations[..source.ordinal]
            .iter()
            .enumerate()
            .filter(|(_, operation)| !matches!(operation, Operation::GroupVisibilityAssign { .. }))
            .map(|(ordinal, operation)| Located {
                group: source.group,
                ordinal,
                operation,
            }),
    );
    result
}

fn active_containers<'a>(
    scenario: &'a Scenario,
    delivered: &[Located<'a>],
    heights: &HashMap<&str, usize>,
    coverage: &RetractionCoverage,
) -> HashSet<&'a str> {
    let roots: HashMap<_, _> = scenario
        .containers
        .iter()
        .map(|container_id| (container_id.id.as_str(), container_id.kind))
        .collect();
    let creates: HashMap<_, _> = delivered
        .iter()
        .filter_map(|item| match item.operation {
            Operation::ContainerCreate { id, kind, owner } => {
                Some((id.as_str(), (*kind, owner.operation_id.as_str())))
            }
            _ => None,
        })
        .collect();
    let mut active: HashSet<_> = roots.keys().copied().collect();
    loop {
        let mut additions = Vec::new();
        for container_id in &active {
            let kind = roots
                .get(container_id)
                .copied()
                .or_else(|| creates.get(container_id).map(|(kind, _)| *kind));
            let Some(kind) = kind else { continue };
            let scoped: Vec<_> = delivered
                .iter()
                .copied()
                .filter(|item| item.operation.container_id() == Some(*container_id))
                .collect();
            let materialized = materialized_ids(kind, &scoped, heights, coverage);
            for (id, (_, owner)) in &creates {
                if !active.contains(id) && materialized.contains(owner) {
                    additions.push(*id);
                }
            }
        }
        if additions.is_empty() {
            return active;
        }
        active.extend(additions);
    }
}

fn derive_retraction_coverage(
    scenario: &Scenario,
    heights: &HashMap<&str, usize>,
) -> RetractionCoverage {
    let mut located: Vec<_> = scenario
        .groups
        .iter()
        .flat_map(|group| {
            group
                .operations
                .iter()
                .enumerate()
                .map(move |(ordinal, operation)| Located {
                    group,
                    ordinal,
                    operation,
                })
        })
        .collect();
    located.sort_by(|left, right| compare_located(*left, *right, heights));
    let mut coverage = RetractionCoverage::new();
    for source in located {
        if !matches!(
            source.operation,
            Operation::SetRetract { .. } | Operation::MapRetract { .. }
        ) {
            continue;
        }
        let view = author_view(scenario, source, heights);
        let active = active_containers(scenario, &view, heights, &coverage);
        let active_operations: Vec<_> = view
            .into_iter()
            .filter(|item| operation_references_are_active(item.operation, &active))
            .collect();
        let removed: HashSet<_> = active_operations
            .iter()
            .filter_map(|item| match item.operation {
                Operation::SetRetract { id, .. } | Operation::MapRetract { id, .. } => {
                    coverage.get(id)
                }
                _ => None,
            })
            .flatten()
            .map(String::as_str)
            .collect();
        let covered = active_operations
            .iter()
            .filter_map(|item| match (source.operation, item.operation) {
                (
                    Operation::SetRetract {
                        container_id,
                        value,
                        ..
                    },
                    Operation::SetAdd {
                        id,
                        container_id: found,
                        value: found_value,
                    },
                ) if found == container_id
                    && found_value == value
                    && !removed.contains(id.as_str()) =>
                {
                    Some(id.clone())
                }
                (
                    Operation::MapRetract {
                        container_id, key, ..
                    },
                    Operation::MapAssign {
                        id,
                        container_id: found,
                        key: found_key,
                        ..
                    },
                ) if found == container_id
                    && found_key == key
                    && !removed.contains(id.as_str()) =>
                {
                    Some(id.clone())
                }
                _ => None,
            })
            .collect();
        coverage.insert(source.operation.id().to_owned(), covered);
    }
    coverage
}

#[must_use]
pub(crate) fn evaluate_with_text_mark_mutant(
    scenario: &Scenario,
    delivery: &[String],
    text_mark_mutant: Option<TextMarkMutant>,
) -> Value {
    let heights = heights(scenario);
    let coverage = derive_retraction_coverage(scenario, &heights);
    let delivered = visible_operations(scenario, delivery, &heights);
    let all_delivered = all_operations(scenario, delivery);
    let roots: HashMap<_, _> = scenario
        .containers
        .iter()
        .map(|container_id| (container_id.id.as_str(), container_id.kind))
        .collect();
    let creates: HashMap<_, _> = delivered
        .iter()
        .filter_map(|item| match item.operation {
            Operation::ContainerCreate { id, kind, owner } => {
                Some((id.as_str(), (*kind, owner.operation_id.as_str())))
            }
            _ => None,
        })
        .collect();
    let mut active: HashSet<_> = roots.keys().copied().collect();
    loop {
        let mut additions = Vec::new();
        for container_id in &active {
            let kind = roots
                .get(container_id)
                .copied()
                .or_else(|| creates.get(container_id).map(|(kind, _)| *kind));
            let Some(kind) = kind else { continue };
            let scoped: Vec<_> = delivered
                .iter()
                .copied()
                .filter(|item| item.operation.container_id() == Some(*container_id))
                .collect();
            let materialized = materialized_ids(kind, &scoped, &heights, &coverage);
            for (id, (_, owner)) in &creates {
                if !active.contains(id) && materialized.contains(owner) {
                    additions.push(*id);
                }
            }
        }
        if additions.is_empty() {
            break;
        }
        active.extend(additions);
    }
    let operations: Vec<_> = delivered
        .into_iter()
        .filter(|item| operation_references_are_active(item.operation, &active))
        .collect();
    let mut containers = roots;
    for id in &active {
        if let Some((kind, _)) = creates.get(id) {
            containers.insert(id, *kind);
        }
    }
    let mut output = serde_json::Map::new();
    for (container_id, kind) in containers {
        let scoped: Vec<_> = operations
            .iter()
            .copied()
            .filter(|item| item.operation.container_id() == Some(container_id))
            .collect();
        let value = match kind {
            ContainerKind::Register => observe_value(&scoped, &heights),
            ContainerKind::Count => observe_count(&scoped),
            ContainerKind::Set => observe_set(&scoped, &coverage),
            ContainerKind::Map => observe_map(&scoped, &heights, &coverage),
            ContainerKind::Sequence => observe_sequence(&scoped, &heights),
            ContainerKind::Text => {
                let all_scoped: Vec<_> = all_delivered
                    .iter()
                    .copied()
                    .filter(|item| item.operation.container_id() == Some(container_id))
                    .collect();
                observe_text(scenario, &all_scoped, &scoped, &heights, text_mark_mutant)
            }
            ContainerKind::Tree => observe_tree(&scoped, &heights),
        };
        output.insert(container_id.to_owned(), value);
    }
    Value::Object(output)
}

#[must_use]
pub(crate) fn evaluate(scenario: &Scenario, delivery: &[String]) -> Value {
    evaluate_with_text_mark_mutant(scenario, delivery, None)
}
