//! Rebuilding an author's frozen view, for the histories the fast path cannot claim.
//!
//! A retraction covers what its author could see, and a mark's boundaries anchor to the scalars
//! its author could see. Where the delivered history is a chain, that view is the state already
//! folded and costs nothing to consult. Where it is not — concurrent writers, hidden groups — the
//! view has to be rebuilt from the causal closure, and this module is that path. It is the one
//! place in the engine whose cost is the history rather than the change.

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    sync::Arc,
};

use super::{
    referenced_containers, text::MarkWindow, ContainerKind, Engine, OpRef, Operation, Priority,
};

/// Every operation the author of this one had already merged, plus its own earlier ordinals.
fn author_view(engine: &Engine, source: &OpRef) -> Vec<OpRef> {
    let mut ids: HashSet<Arc<str>> = HashSet::new();
    let mut pending: Vec<&str> = source
        .group
        .dependencies
        .iter()
        .map(String::as_str)
        .collect();
    while let Some(id) = pending.pop() {
        let Some(record) = engine.reachable.get(id) else {
            continue;
        };
        if ids.insert(Arc::clone(&record.id)) {
            pending.extend(record.dependencies.iter().map(String::as_str));
        }
    }
    let mut controls: HashMap<&str, (Priority, bool)> = HashMap::new();
    for record in &engine.order {
        if !ids.contains(&record.id) {
            continue;
        }
        for (ordinal, operation) in record.operations.iter().enumerate() {
            let Operation::GroupVisibilityAssign {
                group_id, visible, ..
            } = operation
            else {
                continue;
            };
            let priority = record.priority(ordinal);
            if controls
                .get(group_id.as_str())
                .is_none_or(|(existing, _)| *existing < priority)
            {
                controls.insert(group_id.as_str(), (priority, *visible));
            }
        }
    }
    let mut result = Vec::new();
    for record in &engine.order {
        if !ids.contains(&record.id) {
            continue;
        }
        if !controls
            .get(record.id.as_ref())
            .is_none_or(|(_, shown)| *shown)
        {
            continue;
        }
        push_ordinary(record, record.operations.len(), &mut result);
    }
    push_ordinary(&source.group, source.ordinal, &mut result);
    result
}

fn push_ordinary(record: &Arc<super::GroupRecord>, upto: usize, into: &mut Vec<OpRef>) {
    for ordinal in 0..upto {
        if matches!(
            record.operations[ordinal],
            Operation::GroupVisibilityAssign { .. }
        ) {
            continue;
        }
        into.push(OpRef {
            group: Arc::clone(record),
            ordinal,
        });
    }
}

/// The author's view narrowed to operations whose container references all resolve.
fn resolved_view(engine: &Engine, source: &OpRef) -> Vec<OpRef> {
    let view = author_view(engine, source);
    let active = active_containers(engine, &view);
    view.into_iter()
        .filter(|op| {
            referenced_containers(op.operation())
                .iter()
                .all(|reference| active.contains(reference))
        })
        .collect()
}

fn active_containers(engine: &Engine, view: &[OpRef]) -> HashSet<String> {
    let creates: Vec<(String, ContainerKind, String)> = view
        .iter()
        .filter_map(|op| match op.operation() {
            Operation::ContainerCreate { id, kind, owner } => {
                Some((id.clone(), *kind, owner.operation_id.clone()))
            }
            _ => None,
        })
        .collect();
    let mut active: HashSet<String> = engine.root_kinds.keys().cloned().collect();
    loop {
        let mut additions = Vec::new();
        for container in &active {
            let kind = engine.root_kinds.get(container).copied().or_else(|| {
                creates
                    .iter()
                    .find(|(id, _, _)| id == container)
                    .map(|(_, kind, _)| *kind)
            });
            let Some(kind) = kind else { continue };
            let scoped: Vec<&OpRef> = view
                .iter()
                .filter(|op| op.operation().container_id() == Some(container.as_str()))
                .collect();
            let materialized = materialized_ids(kind, &scoped, &engine.coverage);
            for (id, _, owner) in &creates {
                if !active.contains(id) && materialized.contains(owner.as_str()) {
                    additions.push(id.clone());
                }
            }
        }
        if additions.is_empty() {
            return active;
        }
        active.extend(additions);
    }
}

fn covered(coverage: &HashMap<String, Vec<String>>, ops: &[&OpRef]) -> HashSet<String> {
    ops.iter()
        .filter(|op| {
            matches!(
                op.operation(),
                Operation::SetRetract { .. } | Operation::MapRetract { .. }
            )
        })
        .filter_map(|op| coverage.get(op.id()))
        .flatten()
        .cloned()
        .collect()
}

fn materialized_ids<'a>(
    kind: ContainerKind,
    scoped: &[&'a OpRef],
    coverage: &HashMap<String, Vec<String>>,
) -> HashSet<&'a str> {
    match kind {
        ContainerKind::Register => scoped
            .iter()
            .filter(|op| matches!(op.operation(), Operation::RegisterAssign { .. }))
            .max_by_key(|op| op.priority())
            .map(|op| HashSet::from([op.id()]))
            .unwrap_or_default(),
        ContainerKind::Set => {
            let removed = covered(coverage, scoped);
            scoped
                .iter()
                .filter(|op| matches!(op.operation(), Operation::SetAdd { .. }))
                .map(|op| op.id())
                .filter(|id| !removed.contains(*id))
                .collect()
        }
        ContainerKind::Map => {
            let removed = covered(coverage, scoped);
            let mut winners: HashMap<&str, &OpRef> = HashMap::new();
            for op in scoped {
                let Operation::MapAssign { id, key, .. } = op.operation() else {
                    continue;
                };
                if removed.contains(id.as_str()) {
                    continue;
                }
                if winners
                    .get(key.as_str())
                    .is_none_or(|previous| previous.priority() < op.priority())
                {
                    winners.insert(key.as_str(), op);
                }
            }
            winners.into_values().map(OpRef::id).collect()
        }
        _ => HashSet::new(),
    }
}

/// What a set retraction authored against this view covers.
pub(super) fn set_coverage(engine: &Engine, source: &OpRef) -> Vec<String> {
    let Operation::SetRetract {
        container_id,
        value,
        ..
    } = source.operation()
    else {
        return Vec::new();
    };
    let ops = resolved_view(engine, source);
    let borrowed: Vec<&OpRef> = ops.iter().collect();
    let removed = covered(&engine.coverage, &borrowed);
    ops.iter()
        .filter_map(|op| match op.operation() {
            Operation::SetAdd {
                id,
                container_id: found,
                value: found_value,
            } if found == container_id
                && found_value == value
                && !removed.contains(id.as_str()) =>
            {
                Some(id.clone())
            }
            _ => None,
        })
        .collect()
}

/// What a map retraction authored against this view covers.
pub(super) fn map_coverage(engine: &Engine, source: &OpRef) -> Vec<String> {
    let Operation::MapRetract {
        container_id, key, ..
    } = source.operation()
    else {
        return Vec::new();
    };
    let ops = resolved_view(engine, source);
    let borrowed: Vec<&OpRef> = ops.iter().collect();
    let removed = covered(&engine.coverage, &borrowed);
    ops.iter()
        .filter_map(|op| match op.operation() {
            Operation::MapAssign {
                id,
                container_id: found,
                key: found_key,
                ..
            } if found == container_id && found_key == key && !removed.contains(id.as_str()) => {
                Some(id.clone())
            }
            _ => None,
        })
        .collect()
}

/// The boundary anchors a mark froze, read off the author's own visible document.
pub(super) fn mark_window(engine: &Engine, source: &OpRef) -> MarkWindow {
    let (scalar_ids, affinity) = match source.operation() {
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
        _ => unreachable!("only marks carry a window"),
    };
    let view = author_view(engine, source);
    let visible = visible_scalars(&view);
    let first = scalar_ids.first().expect("validated mark start");
    let last = scalar_ids.last().expect("validated nonempty mark range");
    let before = visible
        .iter()
        .position(|id| id == first)
        .and_then(|index| index.checked_sub(1))
        .map(|index| visible[index].clone());
    let after = visible
        .iter()
        .position(|id| id == last)
        .and_then(|index| visible.get(index + 1))
        .cloned();
    MarkWindow::frozen(scalar_ids, (affinity.start, affinity.end), (before, after))
}

/// The author's document: every scalar its view inserted, in order, minus what it retracted.
///
/// This deliberately spans containers, because the reference's mark evaluation does. A mark's
/// boundary anchor is looked up in a topology built from the whole view rather than from the
/// mark's own container.
fn visible_scalars(view: &[OpRef]) -> Vec<String> {
    let mut scalars: Vec<(String, Option<String>, Priority)> = Vec::new();
    for op in view {
        let Operation::TextInsert {
            id,
            after_scalar_id,
            text,
            ..
        } = op.operation()
        else {
            continue;
        };
        for (offset, _) in text.chars().enumerate() {
            let anchor = if offset == 0 {
                after_scalar_id.clone()
            } else {
                Some(format!("{id}/{}", offset - 1))
            };
            scalars.push((format!("{id}/{offset}"), anchor, op.priority()));
        }
    }
    let removed: HashSet<&str> = view
        .iter()
        .filter_map(|op| match op.operation() {
            Operation::TextRetract { scalar_ids, .. } => Some(scalar_ids),
            _ => None,
        })
        .flatten()
        .map(String::as_str)
        .collect();
    let mut children: HashMap<Option<String>, Vec<usize>> = HashMap::new();
    for (index, scalar) in scalars.iter().enumerate() {
        children.entry(scalar.1.clone()).or_default().push(index);
    }
    for indexes in children.values_mut() {
        indexes.sort_by_key(|index| Reverse(scalars[*index].2.clone()));
    }
    let mut output = Vec::new();
    let mut pending: Vec<usize> = children
        .get(&None)
        .map(|roots| roots.iter().rev().copied().collect())
        .unwrap_or_default();
    while let Some(index) = pending.pop() {
        let scalar = &scalars[index];
        if !removed.contains(scalar.0.as_str()) {
            output.push(scalar.0.clone());
        }
        if let Some(next) = children.get(&Some(scalar.0.clone())) {
            pending.extend(next.iter().rev().copied());
        }
    }
    output
}
