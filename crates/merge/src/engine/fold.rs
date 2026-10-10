//! Promotion: turning one delivered group into a change to the materialized state.
//!
//! The order here is not decoration. A group's visibility controls settle before its own
//! operations are folded, and its operations are folded in ordinal order, because a retraction and
//! a mark are both frozen against the view their author had — which is everything already folded
//! and nothing after it.

use crate::hash::{HashMap, HashSet};
use std::sync::Arc;

use super::context::{ContextClock, Unresolved};
use super::{Author, Closure, Engine, GroupRecord, KindState, OpRef, Operation, Wait};
use crate::protocol::{Address, CanonicalValue, ContainerKind, Group, TextMarkAffinity};
use crate::{GroupId, OperationId, ScalarRun};

impl Engine {
    pub(super) fn enqueue(&mut self, group: Arc<Group>, trusted: bool) {
        let id = group.id;
        self.withheld.insert(id, group);
        if trusted {
            self.trusted.insert(id);
        }
        self.schedule(id);
    }

    /// Queue one withheld group, or park it on whatever it is still waiting for.
    ///
    /// A group waits on the groups its witness names; once every one is applied its root either
    /// resolves or names a context no replica can hold, and the latter is refused.
    fn schedule(&mut self, id: GroupId) {
        let Some(group) = self.withheld.get(&id) else {
            return;
        };
        let mut unmet: HashSet<Wait> = HashSet::default();
        for (actor, counter) in ContextClock::named(&group.witness) {
            let Some(dependency) = GroupId::of(actor, counter) else {
                continue;
            };
            if !self.reachable.contains_key(&dependency) && !self.context.installed(&actor, counter)
            {
                unmet.insert(Wait::Group(dependency));
            }
        }
        if unmet.is_empty() {
            let verify = !self.trusted.contains(&id);
            let resolved = self
                .context
                .resolve(&group.lineage, &group.context_root, &group.witness, verify)
                .map_err(|unresolved| match unresolved {
                    Unresolved::NonCanonical => Some(super::Refusal::NonCanonical),
                    Unresolved::Mismatch => Some(super::Refusal::ContextMismatch),
                    Unresolved::Unknown => None,
                })
                .and_then(|context| {
                    own_chain(group, &context.tree)
                        .map(|()| context)
                        .map_err(Some)
                });
            match resolved {
                Ok(context) => {
                    self.resolved.insert(id, context);
                }
                Err(None) => {
                    // A group the installed image placed is named without the facts that
                    // resolve it: the group waits for them, as for any group not yet placed.
                    unmet.insert(Wait::Unlearned);
                }
                Err(Some(refusal)) => {
                    // Every group the witness names is placed at a height that never moves,
                    // so a context that does not resolve now never will.
                    self.withheld.remove(&id);
                    self.trusted.remove(&id);
                    self.refused.insert(id, refusal);
                    return;
                }
            }
        }
        if unmet.is_empty() {
            self.ready.push(id);
            return;
        }
        for dependency in &unmet {
            self.waiters.entry(*dependency).or_default().push(id);
        }
        self.blocked.insert(id, unmet);
    }

    pub(super) fn drain(&mut self) {
        while let Some(id) = self.ready.pop() {
            let Some(group) = self.withheld.remove(&id) else {
                continue;
            };
            self.admit_group(group);
        }
    }

    // Kept out of line: inlined through `drain`, it put `deliver_as` past the size gate's 16 KiB.
    #[inline(never)]
    fn admit_group(&mut self, mut group: Arc<Group>) {
        // Admission is judged for the whole group before anything folds: a snapshot to restore
        // would pin every container the group touches and force it to be copied.
        let chain = self.chain_intact;
        // Placement reads the witness for the last time. A group only this engine holds drops it
        // in place; one its caller shares is copied without it when the witness holds anything
        // on the heap, so the caller, which reads the placed group back through `held`, keeps
        // one copy and no witness once it lets its own go.
        if let Some(owned) = Arc::get_mut(&mut group) {
            owned.witness = crate::witness::Witness::empty();
        } else if !group.witness.changes.is_empty() {
            group = Arc::new(Group {
                id: group.id,
                context_root: group.context_root,
                lineage: group.lineage,
                witness: crate::witness::Witness::empty(),
                operations: group.operations.clone(),
            });
        }
        let Some(record) = self.record(&group) else {
            return;
        };
        let nesting = self.nesting(record.operations());
        if let Err(refusal) = self.judge_group(&record, &nesting) {
            self.chain_intact = chain;
            self.refused.insert(group.id, refusal);
            return;
        }
        self.reachable.insert(group.id, Arc::clone(&record));
        self.order.push_back(Arc::clone(&record));
        self.context.apply(
            record.identity.actor(),
            record.identity.counter(),
            record.height as u64,
            group.context_root,
        );
        // When the delivered history is a chain, this group's author saw exactly what is folded
        // already, so a retraction's coverage and a mark's boundaries are read off the current
        // state. A concurrent author saw a subset of it — the groups its closure names — read off
        // the state too, one membership test per candidate.
        let frozen = if matches!(record.closure, Closure::Prefix) {
            Frozen::Current
        } else {
            Frozen::Known
        };
        let mut structural = false;
        let mut created = false;
        for ordinal in 0..record.operations().len() {
            let op = OpRef {
                group: Arc::clone(&record),
                ordinal,
            };
            structural |= !matches!(
                op.operation(),
                Operation::TextInsert { .. }
                    | Operation::TextRetract { .. }
                    | Operation::TextMarkAssign(_)
                    | Operation::TextMarkRetract { .. }
            );
            // A container this group created is active in its author's view from the operation
            // that published it, and a mark later in the group is frozen against that view — so
            // activation catches up before one is read off the state.
            if created
                && matches!(
                    op.operation(),
                    Operation::TextMarkAssign(_) | Operation::TextMarkRetract { .. }
                )
            {
                self.sync_activity();
            }
            created |= matches!(op.operation(), Operation::ContainerCreate { .. });
            self.fold(&op, frozen, &nesting.creates);
        }
        // Text operations own no container, so a group of them alone moves no activation.
        if structural {
            self.sync_activity();
        }
        self.release(Wait::Group(group.id));
    }

    /// Place one group an image carries at the height the image gives it, its operations folded
    /// as they stand and its marks at the windows their authors froze. Its author's context is
    /// not carried: what it saw of the image's other groups is already settled in what the image
    /// keeps, and every later group is judged by its own context, so it knows none of them.
    #[inline(never)]
    pub(super) fn install_group(&mut self, kept: &crate::image::Kept) {
        let group = Arc::clone(&kept.group);
        let record = Arc::new(GroupRecord {
            identity: group.id,
            height: usize::try_from(kept.height).unwrap_or(usize::MAX),
            sequence: self.order.len(),
            source: group,
            closure: Closure::Clock(super::clock_tree::ClockTree::default()),
        });
        self.reachable.insert(record.identity, Arc::clone(&record));
        self.order.push_back(Arc::clone(&record));
        for (ordinal, window) in &kept.windows {
            let (ordinal, window) = (*ordinal, window.clone());
            if ordinal >= record.operations().len() {
                continue;
            }
            let op = OpRef {
                group: Arc::clone(&record),
                ordinal,
            };
            let id = op.id();
            match super::MarkWindow::installed(op.operation(), window) {
                Some(window) => {
                    self.windows.insert(id, Arc::new(window));
                }
                None => {
                    self.skipped.insert(id, op);
                }
            }
        }
        let depths = if record
            .operations()
            .iter()
            .any(|operation| matches!(operation, Operation::ContainerCreate { .. }))
        {
            self.nesting(record.operations()).creates
        } else {
            HashMap::default()
        };
        let mut created = false;
        for ordinal in 0..record.operations().len() {
            let op = OpRef {
                group: Arc::clone(&record),
                ordinal,
            };
            match op.operation() {
                Operation::Elided { .. } => continue,
                Operation::TextMarkAssign(_) | Operation::TextMarkRetract { .. } if created => {
                    self.sync_activity();
                }
                _ => {}
            }
            created |= matches!(op.operation(), Operation::ContainerCreate { .. });
            self.fold(&op, Frozen::Known, &depths);
        }
        self.sync_activity();
    }

    /// The record a ready group is placed by: the height and closure the context `schedule`
    /// resolved for it gives.
    #[inline(never)]
    fn record(&mut self, group: &Arc<Group>) -> Option<Arc<GroupRecord>> {
        self.trusted.remove(&group.id);
        let context = self.resolved.remove(&group.id)?;
        let chained =
            self.chain_intact && context.prefix_closed && context.applied == self.order.len();
        self.chain_intact = chained;
        // A chained group's author saw every group placed before it; any other saw each actor's
        // groups through the counter its context names, whatever order they were delivered in.
        let closure = if chained {
            Closure::Prefix
        } else {
            Closure::Clock(context.tree)
        };
        Some(Arc::new(GroupRecord {
            identity: group.id,
            height: usize::try_from(context.maximum_height).unwrap_or(usize::MAX) + 1,
            sequence: self.order.len(),
            source: Arc::clone(group),
            closure,
        }))
    }

    pub(super) fn release(&mut self, wait: Wait) {
        let Some(waiting) = self.waiters.remove(&wait) else {
            return;
        };
        for candidate in waiting {
            let Some(unmet) = self.blocked.get_mut(&candidate) else {
                continue;
            };
            unmet.remove(&wait);
            if unmet.is_empty() {
                self.blocked.remove(&candidate);
                self.schedule(candidate);
            }
        }
    }

    /// One operation, in the order its author wrote it.
    #[inline(never)]
    fn fold(&mut self, op: &OpRef, frozen: Frozen, depths: &HashMap<OperationId, usize>) {
        let operation = op.operation();
        if let Operation::TextInsert { container_id, .. } = operation {
            let container = *container_id;
            self.ensure_slot(container, ContainerKind::Text);
            if let Some(KindState::Text(state)) = self
                .slots
                .get_mut(&container)
                .map(|slot| &mut Arc::make_mut(slot).out)
            {
                state.insert(op);
            }
        }
        if let Operation::TextRetract { container_id, .. } = operation {
            if let Some(KindState::Text(state)) = self
                .slots
                .get_mut(container_id)
                .map(|slot| &mut Arc::make_mut(slot).out)
            {
                state.retract(op);
            }
        }
        self.freeze(op, frozen);
        self.bind(op, depths);
    }

    /// Compute the parts of an operation that are fixed at authoring time and never move again.
    #[inline(never)]
    fn freeze(&mut self, op: &OpRef, frozen: Frozen) {
        match op.operation() {
            Operation::SetRetract {
                id,
                container_id,
                value,
            } => {
                if self.coverage.contains_key(id) {
                    return;
                }
                let covered = self.set_members(*container_id, value, frozen.of(op));
                self.coverage.insert(*id, covered.into());
            }
            Operation::MapRetract {
                id,
                container_id,
                key,
            } => {
                if self.coverage.contains_key(id) {
                    return;
                }
                let covered = self.map_members(*container_id, key, frozen.of(op));
                self.coverage.insert(*id, covered.into());
            }
            Operation::TextMarkAssign(_) | Operation::TextMarkRetract { .. } => {
                let (Some(container_id), Some(scalars), Some((_, affinity))) = (
                    op.operation().container_id(),
                    op.operation().named_scalars(),
                    op.operation().mark(),
                ) else {
                    return;
                };
                let id = &op.id();
                if self.windows.contains_key(id) || self.skipped.contains_key(id) {
                    return;
                }
                let author = match frozen {
                    Frozen::Current => None,
                    Frozen::Known => Some(Author::new(op)),
                };
                let window = self.frozen_window(container_id, scalars, affinity, author);
                match window {
                    Some(window) => {
                        self.windows.insert(*id, Arc::new(window));
                    }
                    None => {
                        self.skipped.insert(*id, op.clone());
                    }
                }
            }
            _ => {}
        }
    }

    // Coverage reads `raw`, not `out`: a retraction covers what its author saw whether or not it
    // renders now, and what renders now follows activation as delivered, not as the author saw it.
    fn set_members(
        &self,
        container_id: Address,
        value: &CanonicalValue,
        known: Option<&OpRef>,
    ) -> Vec<OperationId> {
        match self
            .slots
            .get(&container_id)
            .and_then(|slot| slot.raw.as_ref())
        {
            Some(KindState::Set(state)) => state.members_of(value, known),
            _ => Vec::new(),
        }
    }

    fn map_members(
        &self,
        container_id: Address,
        key: &str,
        known: Option<&OpRef>,
    ) -> Vec<OperationId> {
        match self
            .slots
            .get(&container_id)
            .and_then(|slot| slot.raw.as_ref())
        {
            Some(KindState::Map(state)) => state.members_of(key, known),
            _ => Vec::new(),
        }
    }

    fn frozen_window(
        &self,
        container_id: Address,
        scalars: &[ScalarRun],
        affinity: TextMarkAffinity,
        author: Option<Author<'_>>,
    ) -> Option<super::MarkWindow> {
        let listed = scalars.first()?.first_scalar();
        let Some(KindState::Text(state)) = self.slots.get(&container_id).map(|slot| &slot.out)
        else {
            return Some(super::MarkWindow::named(scalars, listed));
        };
        // A mark names a set of scalars; the wire spells it in ascending identity order, so its
        // ends are the named scalars earliest and latest in the text, never the list's ends.
        let Some((first, last)) = state.ends(scalars) else {
            return Some(super::MarkWindow::named(scalars, listed));
        };
        if state.skips(scalars, (first, last), author) {
            return None;
        }
        // A named end the author never held bounds nothing: the mark covers only what it names.
        let Some(neighbours) = state.neighbours(first, last, author) else {
            return Some(super::MarkWindow::named(scalars, first));
        };
        Some(super::MarkWindow::frozen(
            scalars,
            (first, last),
            affinity,
            neighbours,
        ))
    }
}

/// Whose view a retraction's coverage and a mark's boundaries are frozen against.
#[derive(Clone, Copy)]
enum Frozen {
    /// The author saw the state as it is folded now.
    Current,
    /// The author saw the groups its closure names.
    Known,
}

impl Frozen {
    /// The author whose view filters the state, when the state is filtered at all.
    fn of(self, op: &OpRef) -> Option<&OpRef> {
        match self {
            Self::Current => None,
            Self::Known => Some(op),
        }
    }
}

/// The actor-chain law over the rebuilt context, for an own leaf the witness left to its base: a
/// group's own actor is held through exactly its previous counter, or not at all for its first.
fn own_chain(group: &Group, context: &super::clock_tree::ClockTree) -> Result<(), super::Refusal> {
    let (actor, counter) = (group.id.actor(), group.id.counter());
    let own = context.get(&actor).map(|leaf| leaf.through_counter);
    if own.is_some_and(|own| own >= counter) {
        return Err(super::Refusal::SelfDependency);
    }
    if counter > 0 && own != Some(counter - 1) {
        return Err(super::Refusal::ActorChain);
    }
    Ok(())
}
