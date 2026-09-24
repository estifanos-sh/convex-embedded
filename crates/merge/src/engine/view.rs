//! Rebuilding an author's frozen view, for the histories the fast path cannot claim.
//!
//! A retraction covers what its author could see, and a mark's boundaries anchor to the scalars
//! its author could see. Where the delivered history is a chain, that view is the state already
//! folded and costs nothing to consult. Where it is not — concurrent writers, hidden groups — the
//! view has to be rebuilt from the causal closure, and this module is that path. It is the one
//! place in the engine whose cost is the history rather than the change.

use imbl::HashMap as PersistentMap;
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    sync::Arc,
};

use super::{
    referenced_containers,
    text::{EndBound, MarkWindow, StartBound},
    ContainerKind, Engine, OpRef, Operation, Priority,
};
use crate::protocol::TextMarkAffinity;

/// Every operation the author of this one had already merged, plus its own earlier ordinals.
fn author_view(engine: &Engine, source: &OpRef) -> Vec<OpRef> {
    let ids: HashSet<Arc<str>> = engine
        .order
        .iter()
        .filter(|record| source.group.knows(record))
        .map(|record| Arc::clone(&record.id))
        .collect();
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

fn covered(coverage: &PersistentMap<String, Vec<String>>, ops: &[&OpRef]) -> HashSet<String> {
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
    coverage: &PersistentMap<String, Vec<String>>,
) -> HashSet<&'a str> {
    match kind {
        ContainerKind::Cell => scoped
            .iter()
            .filter(|op| matches!(op.operation(), Operation::CellAssign { .. }))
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

/// The boundary anchors a mark froze, read off the author's own document.
///
/// Each boundary is the scalar the author still held nearest the named end, found by walking out
/// through what the author had retracted: the same boundaries `TextState::neighbours` freezes,
/// so a mark's window never depends on which path froze it. A named end the author never held
/// bounds nothing, and the mark covers only what it names.
pub(super) fn mark_window(
    cut: &AuthorCut,
    scalar_ids: &[String],
    (first, last): (&str, &str),
    affinity: TextMarkAffinity,
) -> Option<MarkWindow> {
    let order = &cut.order;
    let (Some(&first_at), Some(&last_at)) = (cut.at.get(first), cut.at.get(last)) else {
        return Some(MarkWindow {
            targets: scalar_ids.iter().cloned().collect(),
            start: StartBound::At(first.to_owned()),
            end: EndBound::Through(first.to_owned()),
        });
    };
    let listed: HashSet<&str> = scalar_ids.iter().map(String::as_str).collect();
    if order[first_at.min(last_at)..=first_at.max(last_at)]
        .iter()
        .any(|(id, held)| *held && !listed.contains(id.as_str()))
    {
        return None;
    }
    let before = order[..first_at]
        .iter()
        .rev()
        .find(|(_, held)| *held)
        .map(|(id, _)| id.clone());
    let after = order[last_at + 1..]
        .iter()
        .find(|(_, held)| *held)
        .map(|(id, _)| id.clone());
    Some(MarkWindow::frozen(
        scalar_ids,
        (first, last),
        affinity,
        (before, after),
    ))
}

/// One author's document at the cut it wrote against: every scalar it knew, in order, with
/// whether it held each. It depends only on the author's group and the text operations the group
/// wrote before the mark, so every mark of a group frozen against the same cut shares one build.
pub(super) struct AuthorCut {
    group: Arc<str>,
    own: usize,
    container: String,
    order: Vec<(String, bool)>,
    at: HashMap<String, usize>,
}

impl AuthorCut {
    pub(super) fn new(engine: &Engine, source: &OpRef, container: &str) -> Self {
        let order = author_scalars(
            container,
            &author_known(engine, source),
            &author_view(engine, source),
        );
        #[cfg(test)]
        engine
            .cut_scalars
            .fetch_add(order.len(), std::sync::atomic::Ordering::Relaxed);
        let at = order
            .iter()
            .enumerate()
            .map(|(index, (id, _))| (id.clone(), index))
            .collect();
        Self {
            group: Arc::clone(&source.group.id),
            own: Self::own(source),
            container: container.to_owned(),
            order,
            at,
        }
    }

    /// Whether this is the cut `source`'s author wrote against in `container`.
    pub(super) fn serves(&self, source: &OpRef, container: &str) -> bool {
        self.group == source.group.id
            && self.own == Self::own(source)
            && self.container == container
    }

    /// The text operations `source`'s group wrote before it, which its author's document holds.
    fn own(source: &OpRef) -> usize {
        source.group.operations[..source.ordinal]
            .iter()
            .filter(|operation| {
                matches!(
                    operation,
                    Operation::TextInsert { .. } | Operation::TextRetract { .. }
                )
            })
            .count()
    }
}

/// Every operation of every group the author had merged, hidden ones included, plus its own
/// earlier ordinals: the topology a hidden scalar still anchors, though the author could not hold it.
fn author_known(engine: &Engine, source: &OpRef) -> Vec<OpRef> {
    let mut known = Vec::new();
    for record in &engine.order {
        if source.group.knows(record) {
            push_ordinary(record, record.operations.len(), &mut known);
        }
    }
    push_ordinary(&source.group, source.ordinal, &mut known);
    known
}

/// The author's text in `container`: every scalar of it the author knew inserted, in order, each
/// with whether the author held it: inserted by a group its view shows, and not retracted in that
/// view. A hidden group's scalars keep their place and are not held. A mark belongs to one
/// container, so no other container's text can bound it or be skipped by it.
fn author_scalars(container: &str, known: &[OpRef], view: &[OpRef]) -> Vec<(String, bool)> {
    let shown: HashSet<&str> = view.iter().map(|op| op.group.id.as_ref()).collect();
    let mut scalars: Vec<(String, Option<String>, Priority, bool)> = Vec::new();
    for op in known {
        let Operation::TextInsert {
            id,
            container_id,
            after_scalar_id,
            text,
        } = op.operation()
        else {
            continue;
        };
        if container_id != container {
            continue;
        }
        for (offset, _) in text.chars().enumerate() {
            let anchor = if offset == 0 {
                after_scalar_id.clone()
            } else {
                Some(format!("{id}/{}", offset - 1))
            };
            scalars.push((
                format!("{id}/{offset}"),
                anchor,
                op.priority(),
                shown.contains(op.group.id.as_ref()),
            ));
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
        output.push((
            scalar.0.clone(),
            scalar.3 && !removed.contains(scalar.0.as_str()),
        ));
        if let Some(next) = children.get(&Some(scalar.0.clone())) {
            pending.extend(next.iter().rev().copied());
        }
    }
    output
}
