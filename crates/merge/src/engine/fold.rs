//! Promotion: turning one delivered group into a change to the materialized state.
//!
//! The order here is not decoration. A group's visibility controls settle before its own
//! operations are folded, and its operations are folded in ordinal order, because a retraction and
//! a mark are both frozen against the view their author had — which is everything already folded
//! and nothing after it.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use super::{view, Closure, Engine, GroupRecord, KindState, OpRef, Operation};
use crate::protocol::{CanonicalValue, ContainerKind, Group, TextMarkAffinity};

impl Engine {
    pub(super) fn enqueue(&mut self, group: &Group) {
        self.withheld.insert(group.id.clone(), group.clone());
        self.schedule(&group.id);
    }

    /// Queue one withheld group, or park it on whatever it is still waiting for.
    ///
    /// A rooted group waits on the groups its context leaves name, exactly as a labelled group
    /// waits on its dependencies; once every leaf is applied the root either resolves or names a
    /// context no replica can hold, and the latter stays withheld.
    fn schedule(&mut self, id: &str) {
        let Some(group) = self.withheld.get(id) else {
            return;
        };
        let mut unmet: HashSet<String> = group
            .dependency_group_ids
            .iter()
            .filter(|dependency| !self.reachable.contains_key(*dependency))
            .cloned()
            .collect();
        if let Some(root) = group.context_root {
            for leaf in &group.context {
                let dependency = leaf_group_id(leaf);
                if !self.reachable.contains_key(&dependency) {
                    unmet.insert(dependency);
                }
            }
            if unmet.is_empty() && self.context.resolve(&root, &group.context).is_none() {
                self.unresolved.push(id.to_owned());
                return;
            }
        }
        if unmet.is_empty() {
            self.ready.push(id.to_owned());
            return;
        }
        for dependency in &unmet {
            self.waiters
                .entry(dependency.clone())
                .or_default()
                .push(id.to_owned());
        }
        self.blocked.insert(id.to_owned(), unmet);
    }

    pub(super) fn drain(&mut self) {
        while let Some(id) = self.ready.pop() {
            let Some(group) = self.withheld.remove(&id) else {
                continue;
            };
            self.admit_group(group);
            self.resolve_contexts();
        }
    }

    /// Release the groups whose context root the clock has now reached.
    ///
    /// One pass per admission: a released group advances the clock again, and `drain` calls this
    /// after each, so a chain held out of order unwinds a group at a time.
    fn resolve_contexts(&mut self) {
        for id in std::mem::take(&mut self.unresolved) {
            self.schedule(&id);
        }
    }

    fn admit_group(&mut self, mut group: Group) {
        let dependencies = std::mem::take(&mut group.dependency_group_ids);
        let operations = std::mem::take(&mut group.operations);
        let record = self.record(&group, dependencies, operations);
        let changed = self.apply_controls(&record);
        self.reachable.insert(group.id.clone(), Arc::clone(&record));
        self.order.push(Arc::clone(&record));
        self.context
            .apply(&group.actor_id, &group.counter, record.height as u64);
        for target in changed {
            if target != group.id && self.reachable.contains_key(&target) {
                self.set_visible(&target);
            }
        }
        // When the delivered history is a chain, this group's author saw exactly what is folded
        // already, so a retraction's coverage and a mark's boundaries can be read off the current
        // state instead of rebuilt. The three extra conditions are conservative rather than
        // demonstrated: no differential case distinguishes them from the chain condition alone,
        // and they are kept because the shapes they exclude — a mid-group container activation, a
        // second text container — are ones the frozen view and the current state could diverge on.
        let fast = self.controls.is_empty() && self.creates.is_empty() && self.text_containers <= 1;
        let visible = self.is_visible(&group.id);
        if visible {
            self.registered.insert(group.id.clone());
        }
        for ordinal in 0..record.operations.len() {
            let op = OpRef {
                group: Arc::clone(&record),
                ordinal,
            };
            self.fold(
                &op,
                fast && matches!(record.closure, Closure::Prefix),
                visible,
            );
        }
        self.sync_activity();
        self.release(&group.id);
    }

    fn record(
        &mut self,
        group: &Group,
        dependencies: Vec<String>,
        operations: Vec<Operation>,
    ) -> Arc<GroupRecord> {
        // A group carrying a context root is placed by what that root resolves to; only a group
        // spelling its reachability the oracle's way is placed by dependency labels. `enqueue`
        // withholds a root this clock cannot resolve, so a rooted group here always resolves.
        let context = group
            .context_root
            .and_then(|root| self.context.resolve(&root, &group.context));
        let (height, prefix_closed) = match context {
            Some(context) => (
                usize::try_from(context.maximum_height).unwrap_or(usize::MAX) + 1,
                context.prefix_closed,
            ),
            None => (
                dependencies
                    .iter()
                    .filter_map(|id| self.reachable.get(id))
                    .map(|record| record.height)
                    .max()
                    .map_or(0, |height| height + 1),
                match &self.chain_last {
                    None => self.order.is_empty(),
                    Some(last) => dependencies.iter().any(|id| id == last),
                },
            ),
        };
        let chained = self.chain_intact && prefix_closed;
        let closure = if chained {
            Closure::Prefix
        } else if context.is_some() {
            // Everything the author had applied: each actor's groups through the counter its leaf
            // names. Order-independent, unlike a delivery prefix.
            let through: HashMap<&[u8; 16], u64> = group
                .context
                .iter()
                .map(|leaf| (&leaf.actor, leaf.through_counter))
                .collect();
            Closure::Explicit(
                self.order
                    .iter()
                    .filter(|record| {
                        actor_bytes(&record.actor).is_some_and(|actor| {
                            through.get(&actor).is_some_and(|counter| {
                                record
                                    .counter
                                    .parse::<u64>()
                                    .is_ok_and(|own| own <= *counter)
                            })
                        })
                    })
                    .map(|record| Arc::clone(&record.id))
                    .collect(),
            )
        } else {
            Closure::Explicit(self.closure_of(&dependencies))
        };
        self.chain_intact = chained;
        self.chain_last = Some(group.id.clone());
        Arc::new(GroupRecord {
            id: Arc::from(group.id.as_str()),
            actor: Arc::from(group.actor_id.as_str()),
            counter: Arc::from(group.counter.as_str()),
            height,
            sequence: self.order.len(),
            dependencies,
            operations,
            closure,
        })
    }

    fn closure_of(&self, dependencies: &[String]) -> HashSet<Arc<str>> {
        let mut ids = HashSet::new();
        let mut pending: Vec<&str> = dependencies.iter().map(String::as_str).collect();
        while let Some(id) = pending.pop() {
            let Some(record) = self.reachable.get(id) else {
                continue;
            };
            if ids.insert(Arc::clone(&record.id)) {
                pending.extend(record.dependencies.iter().map(String::as_str));
            }
        }
        ids
    }

    fn release(&mut self, id: &str) {
        let Some(waiting) = self.waiters.remove(id) else {
            return;
        };
        for candidate in waiting {
            let Some(unmet) = self.blocked.get_mut(&candidate) else {
                continue;
            };
            unmet.remove(id);
            if unmet.is_empty() {
                self.blocked.remove(&candidate);
                self.ready.push(candidate);
            }
        }
    }

    /// Settle the winning visibility control for every group this one names, and report the groups
    /// whose disposition actually moved.
    fn apply_controls(&mut self, record: &Arc<GroupRecord>) -> Vec<String> {
        let mut changed = Vec::new();
        for (ordinal, operation) in record.operations.iter().enumerate() {
            let Operation::GroupVisibilityAssign {
                group_id, visible, ..
            } = operation
            else {
                continue;
            };
            let priority = record.priority(ordinal);
            let beaten = self
                .controls
                .get(group_id)
                .is_none_or(|(existing, _)| *existing < priority);
            if !beaten {
                continue;
            }
            let previous = self
                .controls
                .insert(group_id.clone(), (priority, *visible))
                .is_none_or(|(_, shown)| shown);
            if previous != *visible {
                changed.push(group_id.clone());
            }
        }
        changed
    }

    fn is_visible(&self, group_id: &str) -> bool {
        self.controls.get(group_id).is_none_or(|(_, shown)| *shown)
    }

    fn set_visible(&mut self, group_id: &str) {
        let Some(record) = self.reachable.get(group_id).cloned() else {
            return;
        };
        let wanted = self.is_visible(group_id);
        if wanted == self.registered.contains(group_id) {
            return;
        }
        if wanted {
            self.registered.insert(group_id.to_owned());
            for ordinal in 0..record.operations.len() {
                let op = OpRef {
                    group: Arc::clone(&record),
                    ordinal,
                };
                self.bind(&op);
            }
        } else {
            self.registered.remove(group_id);
            for ordinal in (0..record.operations.len()).rev() {
                let op = OpRef {
                    group: Arc::clone(&record),
                    ordinal,
                };
                self.unbind(&op);
            }
        }
    }

    /// One operation, in the order its author wrote it.
    fn fold(&mut self, op: &OpRef, fast: bool, visible: bool) {
        let operation = op.operation();
        if matches!(operation, Operation::GroupVisibilityAssign { .. }) {
            return;
        }
        if let Operation::TextInsert { container_id, .. } = operation {
            let container = container_id.clone();
            self.ensure_slot(&container, ContainerKind::Text);
            if let Some(KindState::Text(state)) = self.slots.get_mut(&container).map(|s| &mut s.out)
            {
                state.insert(op);
            }
        }
        self.freeze(op, fast);
        if visible {
            self.bind(op);
        }
    }

    /// Compute the parts of an operation that are fixed at authoring time and never move again.
    fn freeze(&mut self, op: &OpRef, fast: bool) {
        match op.operation() {
            Operation::SetRetract {
                id,
                container_id,
                value,
            } => {
                if self.coverage.contains_key(id) {
                    return;
                }
                let covered = if fast {
                    self.set_members(container_id, value)
                } else {
                    view::set_coverage(self, op)
                };
                self.coverage.insert(id.clone(), covered);
            }
            Operation::MapRetract {
                id,
                container_id,
                key,
            } => {
                if self.coverage.contains_key(id) {
                    return;
                }
                let covered = if fast {
                    self.map_members(container_id, key)
                } else {
                    view::map_coverage(self, op)
                };
                self.coverage.insert(id.clone(), covered);
            }
            Operation::TextMarkAssign {
                id,
                container_id,
                scalar_ids,
                affinity,
                ..
            }
            | Operation::TextMarkRetract {
                id,
                container_id,
                scalar_ids,
                affinity,
                ..
            } => {
                if self.windows.contains_key(id) {
                    return;
                }
                let Some((affinity, bounds)) = affinity.zip(mark_bounds(scalar_ids)) else {
                    return;
                };
                let window = if fast && self.active.contains(container_id) {
                    self.frozen_window(container_id, scalar_ids, bounds, affinity)
                } else {
                    view::mark_window(self, op, scalar_ids, bounds, affinity)
                };
                self.windows.insert(id.clone(), Arc::new(window));
            }
            _ => {}
        }
    }

    fn set_members(&self, container_id: &str, value: &CanonicalValue) -> Vec<String> {
        match self.slots.get(container_id).map(|slot| &slot.out) {
            Some(KindState::Set(state)) => state.members_of(value),
            _ => Vec::new(),
        }
    }

    fn map_members(&self, container_id: &str, key: &str) -> Vec<String> {
        match self.slots.get(container_id).map(|slot| &slot.out) {
            Some(KindState::Map(state)) => state.members_of(key),
            _ => Vec::new(),
        }
    }

    fn frozen_window(
        &self,
        container_id: &str,
        scalar_ids: &[String],
        (first, last): (&str, &str),
        affinity: TextMarkAffinity,
    ) -> super::MarkWindow {
        let neighbours = match self.slots.get(container_id).map(|slot| &slot.out) {
            Some(KindState::Text(state)) => state.neighbours(first, last).unwrap_or((None, None)),
            _ => (None, None),
        };
        super::MarkWindow::frozen(scalar_ids, (first, last), affinity, neighbours)
    }
}

/// The first and last scalar a mark names, or `None` for a mark naming nothing.
pub(super) fn mark_bounds(scalar_ids: &[String]) -> Option<(&str, &str)> {
    Some((scalar_ids.first()?.as_str(), scalar_ids.last()?.as_str()))
}

/// The delivered group a context leaf names, spelled as the engine keys groups.
fn leaf_group_id(leaf: &crate::checkpoint::ActorClockLeaf) -> String {
    format!(
        "{}:{}",
        crate::bytes::hex(&leaf.actor),
        leaf.through_counter
    )
}

fn actor_bytes(actor: &str) -> Option<[u8; 16]> {
    if actor.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (at, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(actor.get(at * 2..at * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}
