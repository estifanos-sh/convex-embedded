//! An author's frozen view, for the histories the fast path cannot claim.
//!
//! A retraction covers what its author could see, and a mark's boundaries anchor to the scalars
//! its author could see. Where the delivered history is a chain, that view is the state already
//! folded and costs nothing to consult. Where it is not — concurrent writers, hidden groups — a
//! set or map retraction's view is rebuilt from the causal closure here, at the cost of the
//! history. A mark's view is an [`Author`] asked of the text's own order, one scalar at a time.

use imbl::{HashMap as PersistentMap, Vector as PersistentVector};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use super::{Engine, OpRef, Operation, Priority};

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
    let ops = author_view(engine, source);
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
    let ops = author_view(engine, source);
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

/// Every visibility assignment the history holds, per target group.
pub(super) type Controls = PersistentMap<String, PersistentVector<OpRef>>;

/// Whose view a mark's boundaries are frozen against: an operation's author, and — where the
/// history assigns visibility — the assignments that decide which merged groups it saw shown.
#[derive(Clone, Copy)]
pub(super) struct Author<'a> {
    op: &'a OpRef,
    controls: Option<&'a Controls>,
}

impl<'a> Author<'a> {
    pub(super) fn new(op: &'a OpRef, controls: Option<&'a Controls>) -> Self {
        Self { op, controls }
    }

    /// Whether the author had merged `other`, shown or hidden.
    pub(super) fn saw(self, other: &OpRef) -> bool {
        self.op.saw(other)
    }

    /// Whether `other` was in the author's document: merged, and in its own group or a group the
    /// latest assignment the author had merged left shown.
    pub(super) fn held(self, other: &OpRef) -> bool {
        self.op.saw(other) && (other.group.id == self.op.group.id || self.shown(&other.group.id))
    }

    fn shown(self, group: &str) -> bool {
        let Some(controls) = self.controls else {
            return true;
        };
        controls
            .get(group)
            .into_iter()
            .flatten()
            .filter(|assignment| self.op.group.knows(&assignment.group))
            .max_by_key(|assignment| assignment.priority())
            .is_none_or(|assignment| {
                matches!(
                    assignment.operation(),
                    Operation::GroupVisibilityAssign { visible: true, .. }
                )
            })
    }
}
