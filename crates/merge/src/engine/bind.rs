//! Membership: which operations a container counts, and which containers exist at all.
//!
//! Two memberships, not one. The container-activation fixpoint reads every visible operation,
//! because that is what decides whether a dynamic container's owner is materialized; a read then
//! renders only the operations whose container references all resolve. Collapsing them would make
//! activation depend on itself.

use imbl::{HashMap as PersistentMap, HashSet as PersistentSet};
use std::{collections::HashSet, sync::Arc};

use super::{
    referenced_containers, CreateRecord, Engine, KindState, MarkWindow, OpKey, OpRef, Operation,
    Slot,
};
use crate::protocol::ContainerKind;

impl Engine {
    /// Count one operation of a group that is visible.
    pub(super) fn bind(&mut self, op: &OpRef) {
        let operation = op.operation();
        if matches!(operation, Operation::GroupVisibilityAssign { .. }) {
            return;
        }
        if self.admitted.insert(op.key()).is_some() {
            return;
        }
        if let Operation::ContainerCreate { id, kind, owner } = operation {
            let owner = owner.operation_id.as_str();
            let identity = op.production_id().map(crate::ContainerId::from_operation);
            if let Some(container) = self.owner_container(op, owner) {
                self.owned
                    .entry(container.clone())
                    .or_default()
                    .insert(id.clone());
                if let Some(uncreated) = self.uncreated.get_mut(&container) {
                    uncreated.remove(id);
                }
                self.activity_dirty.insert(container);
            }
            self.created_by
                .entry(owner.to_owned())
                .or_default()
                .insert(id.clone());
            let depth = self.nesting(&op.group.operations).creates.get(id).copied();
            if let Some(identity) = identity {
                self.container_names.insert(identity, id.clone());
            }
            self.creates.insert(
                id.clone(),
                CreateRecord {
                    kind: *kind,
                    owner: owner.to_owned(),
                    identity,
                    depth,
                },
            );
            self.ensure_slot(id, *kind);
        } else if let Some(container) = operation.container_id() {
            let container = container.to_owned();
            let kind = self.slot_kind(&container, operation);
            self.ensure_slot(&container, kind);
            self.op_container
                .insert(operation.id().to_owned(), container.clone());
            let coverage = self.frozen_coverage(operation);
            if let Some(slot) = self.slots.get_mut(&container) {
                add_raw(slot, op, &coverage);
            }
            self.activity_dirty.insert(container);
        }
        for reference in referenced_containers(operation) {
            self.references
                .entry(reference)
                .or_default()
                .insert(op.key());
        }
        self.resync(&op.key());
    }

    /// Stop counting one operation, because the group carrying it became hidden.
    pub(super) fn unbind(&mut self, op: &OpRef) {
        let operation = op.operation();
        if matches!(operation, Operation::GroupVisibilityAssign { .. }) {
            return;
        }
        let key = op.key();
        if self.admitted.remove(&key).is_none() {
            return;
        }
        self.resync(&key);
        if let Operation::ContainerCreate { id, owner, .. } = operation {
            if let Some(identity) = self.creates.remove(id).and_then(|record| record.identity) {
                if self.container_names.get(&identity) == Some(id) {
                    self.container_names.remove(&identity);
                }
            }
            if let Some(created) = self.created_by.get_mut(&owner.operation_id) {
                created.remove(id);
            }
            if let Some(container) = self.owner_container(op, &owner.operation_id) {
                if self
                    .owned
                    .get(&container)
                    .is_some_and(|owned| owned.contains(id))
                {
                    self.uncreated
                        .entry(container.clone())
                        .or_default()
                        .insert(id.clone());
                }
                self.activity_dirty.insert(container);
            }
        } else if let Some(container) = operation.container_id() {
            let container = container.to_owned();
            self.op_container.remove(operation.id());
            if let Some(slot) = self.slots.get_mut(&container) {
                remove_raw(slot, op);
            }
            self.activity_dirty.insert(container);
        }
        for reference in referenced_containers(operation) {
            if let Some(keys) = self.references.get_mut(&reference) {
                keys.remove(&key);
            }
        }
    }

    /// Bring one operation's rendered membership back in line with what activation now says.
    pub(super) fn resync(&mut self, key: &OpKey) {
        let Some(record) = self.reachable.get(key.0.as_ref()).cloned() else {
            return;
        };
        let op = OpRef {
            group: record,
            ordinal: key.1,
        };
        let operation = op.operation();
        let Some(container) = operation.container_id().map(str::to_owned) else {
            return;
        };
        let wanted = self.admitted.contains(key)
            && rendering_references(operation)
                .iter()
                .all(|reference| self.active.contains(reference));
        if wanted == self.rendered.contains(key) {
            return;
        }
        let coverage = self.frozen_coverage(operation);
        let window = self.frozen_mark(operation);
        let Some(slot) = self.slots.get_mut(&container) else {
            return;
        };
        if wanted {
            self.rendered.insert(op.key());
            add_out(&mut slot.out, &op, &coverage, window);
        } else {
            self.rendered.remove(key);
            remove_out(&mut slot.out, &op);
        }
    }

    /// Bring activation in line with the containers whose operations changed, and re-render
    /// every operation the answer moved.
    ///
    /// A dynamic container is active when the container its owner operation writes is active and
    /// renders that operation. Only a container whose operations changed can render a different
    /// set of owners, and only a container whose activity changed can move its children's, so
    /// the recomputation starts from the changed containers and follows the children whose
    /// activity flips — never the whole field.
    pub(super) fn sync_activity(&mut self) {
        let mut pending: Vec<(String, bool)> = self
            .activity_dirty
            .iter()
            .cloned()
            .map(|container| (container, false))
            .collect();
        self.activity_dirty.clear();
        let mut evaluated: HashSet<String> = HashSet::new();
        let mut changed: Vec<String> = Vec::new();
        while let Some((container, flipped_below)) = pending.pop() {
            if evaluated.contains(&container) {
                continue;
            }
            let root = self.root_kinds.contains_key(&container);
            // Only activation reads which operations moved, and it reads `raw`'s; `out` notes its
            // own moves the same way and is drained here too, or it would keep every one for the
            // life of the field and copy them on every fork.
            let moved = self.slots.get_mut(&container).and_then(|slot| {
                let _ = slot.out.take_moved();
                slot.raw.take_moved()
            });
            let mut activation = Activation {
                creates: &self.creates,
                op_container: &self.op_container,
                slots: &self.slots,
                active: &mut self.active,
                changed: &mut changed,
            };
            let flipped = flipped_below || (!root && activation.settle(&container));
            // The children to look at again: every child when the container's own activity just
            // moved or it owns nothing it can index, otherwise the children of the owners whose
            // rendering flipped since the last pass. A child whose create is gone is always
            // looked at, so it goes dormant with it.
            let moved = moved.filter(|_| !flipped && activation.active.contains(&container));
            let owned = self.owned.get(&container);
            let children: Vec<String> = match &moved {
                None => owned.into_iter().flatten().cloned().collect(),
                Some(moved) => moved
                    .iter()
                    .filter_map(|owner| self.created_by.get(owner.as_ref()))
                    .flatten()
                    .filter(|child| owned.is_some_and(|owned| owned.contains(*child)))
                    .chain(self.uncreated.get(&container).into_iter().flatten())
                    .cloned()
                    .collect(),
            };
            for child in &children {
                #[cfg(feature = "testkit")]
                self.activation_visits
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let follows = moved.as_ref().is_none_or(|moved| {
                    activation
                        .creates
                        .get(child)
                        .is_none_or(|record| moved.contains(record.owner.as_str()))
                });
                if follows && activation.settle(child) {
                    evaluated.remove(child);
                    pending.push((child.clone(), true));
                }
            }
            evaluated.insert(container);
        }
        if changed.is_empty() {
            return;
        }
        let mut candidates: Vec<OpKey> = Vec::new();
        for container in &changed {
            if let Some(keys) = self.references.get(container) {
                candidates.extend(keys.iter().cloned());
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        for key in candidates {
            self.resync(&key);
        }
    }

    /// The container a create's owner operation writes. The owner is published in the create's
    /// own group — `wire.rs` derives it from exactly one publication there — so it is read off
    /// that group whether or not it is bound yet; an owner named from another group is known
    /// only once bound.
    fn owner_container(&self, create: &OpRef, owner: &str) -> Option<String> {
        create
            .group
            .operations
            .iter()
            .find(|operation| operation.id() == owner)
            .and_then(Operation::container_id)
            .or_else(|| self.op_container.get(owner).map(String::as_str))
            .map(str::to_owned)
    }

    fn slot_kind(&self, container_id: &str, operation: &Operation) -> ContainerKind {
        self.container(container_id)
            .kind()
            .or_else(|| super::implied_kind(operation))
            .unwrap_or(ContainerKind::Cell)
    }

    fn frozen_coverage(&self, operation: &Operation) -> Vec<String> {
        self.coverage
            .get(operation.id())
            .cloned()
            .unwrap_or_default()
    }

    fn frozen_mark(&self, operation: &Operation) -> Option<Arc<MarkWindow>> {
        self.windows.get(operation.id()).cloned()
    }
}

/// The containers an operation must find active to render. An ordered insert is a placement as
/// well as a value: the element it introduces is the anchor of every element placed after it, so
/// its value's container going dormant — which is what retracting the element does — must not
/// take the placement out of the rendered order with it. The value is not read while the element
/// is hidden, and a visible element's own container is materialized by that very insert.
fn rendering_references(operation: &Operation) -> Vec<String> {
    match operation {
        Operation::SequenceInsert { container_id, .. }
        | Operation::TreeInsert { container_id, .. } => vec![container_id.clone()],
        _ => referenced_containers(operation),
    }
}

/// The activity of dynamic containers, settled one at a time against the field's membership.
struct Activation<'a> {
    creates: &'a PersistentMap<String, CreateRecord>,
    op_container: &'a PersistentMap<String, String>,
    slots: &'a PersistentMap<String, Slot>,
    active: &'a mut PersistentSet<String>,
    changed: &'a mut Vec<String>,
}

impl Activation<'_> {
    /// Bring one dynamic container's activity in line with its owner; whether it changed.
    fn settle(&mut self, container: &str) -> bool {
        let wanted = self.wanted(container);
        if wanted == self.active.contains(container) {
            return false;
        }
        if wanted {
            self.active.insert(container.to_owned());
        } else {
            self.active.remove(container);
        }
        self.changed.push(container.to_owned());
        true
    }

    /// Whether a dynamic container is active as the field stands: its owner operation is bound
    /// into an active container that renders it.
    fn wanted(&self, container: &str) -> bool {
        let Some(record) = self.creates.get(container) else {
            return false;
        };
        let Some(owner) = self.op_container.get(&record.owner) else {
            return false;
        };
        self.active.contains(owner)
            && self
                .slots
                .get(owner)
                .is_some_and(|slot| slot.raw.is_materialized(&record.owner))
    }
}

fn add_raw(slot: &mut Slot, op: &OpRef, coverage: &[String]) {
    match &mut slot.raw {
        KindState::Cell(state) => state.add(op),
        KindState::Set(state) => state.add(op, coverage),
        KindState::Map(state) => state.add(op, coverage),
        KindState::Sequence(state) => state.add(op),
        KindState::Tree(state) => state.add(op),
        KindState::Count(_) | KindState::Text(_) => {}
    }
}

fn remove_raw(slot: &mut Slot, op: &OpRef) {
    match &mut slot.raw {
        KindState::Cell(state) => state.remove(op),
        KindState::Set(state) => state.remove(op),
        KindState::Map(state) => state.remove(op),
        KindState::Sequence(state) => state.remove(op),
        KindState::Tree(state) => state.remove(op),
        KindState::Count(_) | KindState::Text(_) => {}
    }
}

fn add_out(
    state: &mut KindState,
    op: &OpRef,
    coverage: &[String],
    window: Option<Arc<MarkWindow>>,
) {
    match state {
        KindState::Cell(cell) => cell.add(op),
        KindState::Count(count) => count.add(op),
        KindState::Set(set) => set.add(op, coverage),
        KindState::Map(map) => map.add(op, coverage),
        KindState::Sequence(seq) => seq.add(op),
        KindState::Tree(tree) => tree.add(op),
        KindState::Text(text) => text.add(op, window),
    }
}

fn remove_out(state: &mut KindState, op: &OpRef) {
    match state {
        KindState::Cell(cell) => cell.remove(op),
        KindState::Count(count) => count.remove(op),
        KindState::Set(set) => set.remove(op),
        KindState::Map(map) => map.remove(op),
        KindState::Sequence(seq) => seq.remove(op),
        KindState::Tree(tree) => tree.remove(op),
        KindState::Text(text) => text.remove(op),
    }
}
