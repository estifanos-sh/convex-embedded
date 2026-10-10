//! Membership: which operations a container counts, and which containers exist at all.
//!
//! Two memberships, not one. The container-activation fixpoint reads every visible operation,
//! because that is what decides whether a dynamic container's owner is materialized; a read then
//! renders only the operations whose container references all resolve. Collapsing them would make
//! activation depend on itself.

use crate::hash::{HashMap, HashSet};
use crate::hash::{PersistentMap, PersistentSet};
use std::sync::Arc;

use super::{
    referenced_containers, CreateRecord, Engine, KindState, MarkWindow, OpKey, OpRef, Operation,
    Slot,
};
use crate::protocol::{Address, ContainerKind};
use crate::OperationId;

impl Engine {
    /// Count one operation of a group that is visible; `depths` are the render depths of the
    /// containers its group creates.
    pub(super) fn bind(&mut self, op: &OpRef, depths: &HashMap<OperationId, usize>) {
        let operation = op.operation();
        if self.bound.contains_key(&op.key()) {
            return;
        }
        self.bound.insert(op.key(), false);
        let references = referenced_containers(operation);
        if let Operation::ContainerCreate { id, kind, owner } = operation {
            if let Some(container) = self.owner_container(op, *owner) {
                self.owned.entry(container).or_default().insert(*id);
                if let Some(uncreated) = self.uncreated.get_mut(&container) {
                    uncreated.remove(id);
                }
                self.activity_dirty.insert(container);
            }
            self.created_by.entry(*owner).or_default().insert(*id);
            self.creates.insert(
                *id,
                CreateRecord {
                    kind: *kind,
                    owner: *owner,
                    depth: depths.get(id).copied(),
                },
            );
            self.ensure_slot(Address::Created(*id), *kind);
        } else if let Some(container) = operation.container_id() {
            let kind = self.slot_kind(container, operation);
            self.ensure_slot(container, kind);
            if references.len() > 1 {
                self.op_container.insert(operation.id(), container);
            }
            let coverage = self.frozen_coverage(operation);
            if let Some(slot) = self
                .slots
                .get_mut(&container)
                .filter(|slot| slot.raw.is_some())
                .map(Arc::make_mut)
            {
                add_raw(slot, op, &coverage);
            }
            self.activity_dirty.insert(container);
        }
        for reference in references
            .into_iter()
            .filter(|reference| *reference != Address::Root)
        {
            self.references
                .entry(reference)
                .or_default()
                .insert(op.key());
        }
        self.resync(&op.key());
    }

    /// Bring one operation's rendered membership back in line with what activation now says.
    pub(super) fn resync(&mut self, key: &OpKey) {
        let Some(record) = self.reachable.get(&key.group()).cloned() else {
            return;
        };
        let op = OpRef {
            group: record,
            ordinal: usize::from(key.ordinal()),
        };
        let operation = op.operation();
        let Some(container) = operation.container_id() else {
            return;
        };
        let Some(rendered) = self.bound.get(key).copied() else {
            return;
        };
        let wanted = rendering_references(operation)
            .iter()
            .all(|reference| self.active.contains(reference));
        if wanted == rendered {
            return;
        }
        let coverage = self.frozen_coverage(operation);
        let window = self.frozen_mark(operation);
        let Some(slot) = self.slots.get_mut(&container).map(Arc::make_mut) else {
            return;
        };
        if wanted {
            self.bound.insert(op.key(), true);
            add_out(&mut slot.out, &op, &coverage, window);
        } else {
            self.bound.insert(*key, false);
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
        let mut pending: Vec<(Address, bool)> = self
            .activity_dirty
            .iter()
            .map(|container| (*container, false))
            .collect();
        self.activity_dirty.clear();
        let mut evaluated: HashSet<Address> = HashSet::default();
        let mut changed: Vec<Address> = Vec::new();
        while let Some((container, flipped_below)) = pending.pop() {
            if evaluated.contains(&container) {
                continue;
            }
            // Only activation reads which operations moved, and it reads `raw`'s; `out` notes its
            // own moves the same way and is drained here too, or it would keep every one for the
            // life of the field and copy them on every fork.
            // A slot no write moved is read, not written, so a fork sharing it keeps sharing it.
            let moved = match self.slots.get(&container) {
                Some(slot)
                    if slot.raw.as_ref().is_none_or(KindState::unmoved) && slot.out.unmoved() =>
                {
                    slot.raw.as_ref().map(|_| HashSet::default())
                }
                _ => self.slots.get_mut(&container).and_then(|slot| {
                    let slot = Arc::make_mut(slot);
                    let _ = slot.out.take_moved();
                    slot.raw.as_mut().and_then(KindState::take_moved)
                }),
            };
            let mut activation = Activation {
                creates: &self.creates,
                op_container: &self.op_container,
                slots: &self.slots,
                active: &mut self.active,
                changed: &mut changed,
            };
            let flipped = flipped_below
                || matches!(container, Address::Created(created) if activation.settle(created));
            // The children to look at again: every child when the container's own activity just
            // moved or it owns nothing it can index, otherwise the children of the owners whose
            // rendering flipped since the last pass. A child whose create is gone is always
            // looked at, so it goes dormant with it.
            let moved = moved.filter(|_| !flipped && activation.active.contains(&container));
            let owned = self.owned.get(&container);
            let children: Vec<OperationId> = match &moved {
                None => owned.into_iter().flatten().copied().collect(),
                Some(moved) => moved
                    .iter()
                    .filter_map(|owner| self.created_by.get(owner))
                    .flatten()
                    .filter(|child| owned.is_some_and(|owned| owned.contains(*child)))
                    .chain(self.uncreated.get(&container).into_iter().flatten())
                    .copied()
                    .collect(),
            };
            for child in &children {
                let follows = moved.as_ref().is_none_or(|moved| {
                    activation
                        .creates
                        .get(child)
                        .is_none_or(|record| moved.contains(&record.owner))
                });
                if follows && activation.settle(*child) {
                    evaluated.remove(&Address::Created(*child));
                    pending.push((Address::Created(*child), true));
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
                candidates.extend(keys.iter().copied());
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
    fn owner_container(&self, create: &OpRef, owner: OperationId) -> Option<Address> {
        create
            .group
            .operations()
            .get(usize::from(owner.ordinal()))
            .filter(|_| owner.group() == create.group.identity)
            .and_then(Operation::container_id)
            .or_else(|| self.op_container.get(&owner).copied())
    }

    fn slot_kind(&self, container_id: Address, operation: &Operation) -> ContainerKind {
        self.container(container_id)
            .kind()
            .or_else(|| super::implied_kind(operation))
            .unwrap_or(ContainerKind::Cell)
    }

    fn frozen_coverage(&self, operation: &Operation) -> Arc<[OperationId]> {
        self.coverage
            .get(&operation.id())
            .map_or_else(|| Arc::from([]), Arc::clone)
    }

    fn frozen_mark(&self, operation: &Operation) -> Option<Arc<MarkWindow>> {
        self.windows.get(&operation.id()).cloned()
    }
}

/// The containers an operation must find active to render. An ordered insert is a placement as
/// well as a value: the element it introduces is the anchor of every element placed after it, so
/// its value's container going dormant — which is what retracting the element does — must not
/// take the placement out of the rendered order with it. The value is not read while the element
/// is hidden, and a visible element's own container is materialized by that very insert.
fn rendering_references(operation: &Operation) -> Vec<Address> {
    match operation {
        Operation::SequenceInsert(insert) => vec![insert.container_id],
        Operation::TreeInsert(insert) => vec![insert.container_id],
        _ => referenced_containers(operation),
    }
}

/// The activity of dynamic containers, settled one at a time against the field's membership.
struct Activation<'a> {
    creates: &'a PersistentMap<OperationId, CreateRecord>,
    op_container: &'a PersistentMap<OperationId, Address>,
    slots: &'a PersistentMap<Address, Arc<Slot>>,
    active: &'a mut PersistentSet<Address>,
    changed: &'a mut Vec<Address>,
}

impl Activation<'_> {
    /// Bring one dynamic container's activity in line with its owner; whether it changed.
    fn settle(&mut self, container: OperationId) -> bool {
        let wanted = self.wanted(container);
        let address = Address::Created(container);
        if wanted == self.active.contains(&address) {
            return false;
        }
        if wanted {
            self.active.insert(address);
        } else {
            self.active.remove(&address);
        }
        self.changed.push(address);
        true
    }

    /// Whether a dynamic container is active as the field stands: its owner operation is bound
    /// into an active container that renders it.
    fn wanted(&self, container: OperationId) -> bool {
        let Some(record) = self.creates.get(&container) else {
            return false;
        };
        let Some(owner) = self.op_container.get(&record.owner) else {
            return false;
        };
        self.active.contains(owner)
            && self
                .slots
                .get(owner)
                .and_then(|slot| slot.raw.as_ref())
                .is_some_and(|raw| raw.is_materialized(record.owner))
    }
}

fn add_raw(slot: &mut Slot, op: &OpRef, coverage: &Arc<[OperationId]>) {
    match &mut slot.raw {
        Some(KindState::Cell(state)) => state.add(op),
        Some(KindState::Set(state)) => state.add(op, coverage),
        Some(KindState::Map(state)) => state.add(op, coverage),
        Some(KindState::Sequence(state)) => state.add(op),
        Some(KindState::Tree(state)) => state.add(op),
        Some(KindState::Count(_) | KindState::Text(_)) | None => {}
    }
}

fn add_out(
    state: &mut KindState,
    op: &OpRef,
    coverage: &Arc<[OperationId]>,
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
        // A text's or a tree's operations stop rendering only with its whole container, whose
        // state nothing reads while it is dormant; they are added back, as the same operations,
        // once it renders.
        KindState::Text(_) | KindState::Tree(_) => {}
    }
}
