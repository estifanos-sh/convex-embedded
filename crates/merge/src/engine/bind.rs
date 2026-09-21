//! Membership: which operations a container counts, and which containers exist at all.
//!
//! Two memberships, not one. The container-activation fixpoint reads every visible operation,
//! because that is what decides whether a dynamic container's owner is materialized; a read then
//! renders only the operations whose container references all resolve. Collapsing them would make
//! activation depend on itself.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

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
        let key = op.key();
        if !self.admitted.insert(key.clone()) {
            return;
        }
        if let Operation::ContainerCreate { id, kind, owner } = operation {
            let (id, kind, owner) = (id.clone(), *kind, owner.operation_id.clone());
            let identity = op.production_id().map(crate::ContainerId::from_operation);
            self.creates.insert(
                id.clone(),
                CreateRecord {
                    kind,
                    owner,
                    identity,
                },
            );
            self.ensure_slot(&id, kind);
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
        }
        for reference in referenced_containers(operation) {
            self.references
                .entry(reference)
                .or_default()
                .insert(key.clone());
        }
        self.resync(&key);
    }

    /// Stop counting one operation, because the group carrying it became hidden.
    pub(super) fn unbind(&mut self, op: &OpRef) {
        let operation = op.operation();
        if matches!(operation, Operation::GroupVisibilityAssign { .. }) {
            return;
        }
        let key = op.key();
        if !self.admitted.remove(&key) {
            return;
        }
        self.resync(&key);
        if let Operation::ContainerCreate { id, .. } = operation {
            self.creates.remove(id);
        } else if let Some(container) = operation.container_id() {
            let container = container.to_owned();
            self.op_container.remove(operation.id());
            if let Some(slot) = self.slots.get_mut(&container) {
                remove_raw(slot, op);
            }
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
            && referenced_containers(operation)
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
            self.rendered.insert(key.clone());
            add_out(&mut slot.out, &op, &coverage, window);
        } else {
            self.rendered.remove(key);
            remove_out(&mut slot.out, &op);
        }
    }

    /// Recompute which containers exist, and re-render every operation the answer moved.
    pub(super) fn sync_activity(&mut self) {
        let next = self.compute_active();
        if next.len() == self.active.len() && next.iter().all(|id| self.active.contains(*id)) {
            return;
        }
        let mut changed: Vec<String> = next
            .iter()
            .filter(|id| !self.active.contains(**id))
            .map(|id| (*id).to_owned())
            .collect();
        changed.extend(
            self.active
                .iter()
                .filter(|id| !next.contains(id.as_str()))
                .cloned(),
        );
        self.active = next.into_iter().map(str::to_owned).collect();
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

    fn compute_active(&self) -> HashSet<&str> {
        let mut owners: HashMap<&str, Vec<(&str, &CreateRecord)>> = HashMap::new();
        for (id, record) in &self.creates {
            let Some(container) = self.op_container.get(&record.owner) else {
                continue;
            };
            owners
                .entry(container.as_str())
                .or_default()
                .push((id.as_str(), record));
        }

        let mut active: HashSet<&str> = self.root_kinds.keys().map(String::as_str).collect();
        let mut pending: Vec<&str> = active.iter().copied().collect();
        while let Some(container) = pending.pop() {
            let Some(slot) = self.slots.get(container) else {
                continue;
            };
            let Some(children) = owners.get(container) else {
                continue;
            };
            for (id, record) in children {
                if slot.raw.is_materialized(&record.owner) && active.insert(id) {
                    pending.push(id);
                }
            }
        }
        active
    }

    fn slot_kind(&self, container_id: &str, operation: &Operation) -> ContainerKind {
        self.container(container_id)
            .kind()
            .or_else(|| super::implied_kind(operation))
            .unwrap_or(ContainerKind::Register)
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

fn add_raw(slot: &mut Slot, op: &OpRef, coverage: &[String]) {
    match &mut slot.raw {
        KindState::Register(state) => state.add(op),
        KindState::Set(state) => state.add(op, coverage),
        KindState::Map(state) => state.add(op, coverage),
        KindState::Sequence(state) => state.add(op),
        KindState::Tree(state) => state.add(op),
        KindState::Count(_) | KindState::Text(_) => {}
    }
}

fn remove_raw(slot: &mut Slot, op: &OpRef) {
    match &mut slot.raw {
        KindState::Register(state) => state.remove(op),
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
        KindState::Register(register) => register.add(op),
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
        KindState::Register(register) => register.remove(op),
        KindState::Count(count) => count.remove(op),
        KindState::Set(set) => set.remove(op),
        KindState::Map(map) => map.remove(op),
        KindState::Sequence(seq) => seq.remove(op),
        KindState::Tree(tree) => tree.remove(op),
        KindState::Text(text) => text.remove(op),
    }
}
