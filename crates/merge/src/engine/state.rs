//! The unordered container states: cell, count, set, and map.
//!
//! Each one answers three questions in time proportional to the change rather than the history —
//! what does one more operation do, what does taking one back do, and what does the container hold
//! now.
use crate::hash::HashSet;

use std::collections::{BTreeMap, BTreeSet};

use num_bigint::BigInt;
#[cfg(feature = "testkit")]
use serde_json::{json, Value};

use super::{canonical_key, MaterializedMapEntry, OpRef, Operation, Priority};
use crate::OperationId;

/// Last writer wins by the canonical priority order, with every candidate retained so that hiding
/// the winner exposes the runner-up instead of emptying the cell.
#[derive(Default, Clone)]
pub(super) struct CellState {
    candidates: BTreeMap<Priority, OpRef>,
    /// Assignments whose winning flipped since activation last asked.
    moved: HashSet<OperationId>,
}

impl CellState {
    pub(super) fn add(&mut self, op: &OpRef) {
        let before = self.winner_id();
        self.candidates.insert(op.priority(), op.clone());
        self.note_winner(before);
    }

    pub(super) fn remove(&mut self, op: &OpRef) {
        let before = self.winner_id();
        self.candidates.remove(&op.priority());
        self.note_winner(before);
    }

    fn note_winner(&mut self, before: Option<OperationId>) {
        let after = self.winner_id();
        if before != after {
            self.moved.extend(before);
            self.moved.extend(after);
        }
    }

    pub(super) fn take_moved(&mut self) -> HashSet<OperationId> {
        std::mem::take(&mut self.moved)
    }

    fn winner(&self) -> Option<&OpRef> {
        self.candidates.values().next_back()
    }

    fn winner_id(&self) -> Option<OperationId> {
        self.winner().map(OpRef::id)
    }

    pub(super) fn is_materialized(&self, id: OperationId) -> bool {
        self.winner().is_some_and(|winner| winner.id() == id)
    }

    pub(super) fn observed(&self) -> super::Observed {
        super::Observed::Cell(match self.winner().map(OpRef::operation) {
            Some(Operation::CellAssign { value, .. }) => Some(value.clone()),
            _ => None,
        })
    }

    #[cfg(feature = "testkit")]
    pub(super) fn observe(&self) -> Value {
        match self.winner().map(OpRef::operation) {
            Some(Operation::CellAssign { value, .. }) => {
                json!({ "kind": "cell", "assigned": true, "value": value.observe() })
            }
            _ => json!({ "kind": "cell", "assigned": false }),
        }
    }
}

/// An exact signed sum. Taking a contribution back subtracts it; nothing is replayed.
#[derive(Default, Clone)]
pub(super) struct CountState {
    sum: BigInt,
}

impl CountState {
    pub(super) fn add(&mut self, op: &OpRef) {
        if let Operation::CountAdd { delta, .. } = op.operation() {
            self.sum += parse_delta(delta);
        }
    }

    pub(super) fn remove(&mut self, op: &OpRef) {
        if let Operation::CountAdd { delta, .. } = op.operation() {
            self.sum -= parse_delta(delta);
        }
    }

    /// Start from a sum an image carries in place of the additions behind it.
    pub(super) fn start(&mut self, sum: &str) {
        self.sum += parse_delta(sum);
    }

    pub(super) fn observed(&self) -> super::Observed {
        super::Observed::Count(self.sum.to_string())
    }

    #[cfg(feature = "testkit")]
    pub(super) fn observe(&self) -> Value {
        json!({ "kind": "count", "value": self.sum.to_string() })
    }

    pub(super) fn value(&self) -> String {
        self.sum.to_string()
    }
}

/// A delta the wire decoder validated as a canonical integer; anything else adds nothing.
fn parse_delta(delta: &str) -> BigInt {
    delta.parse::<BigInt>().unwrap_or_default()
}

/// Add-wins membership. A retraction carries the frozen set of contributions it covers, so
/// applying one is a bounded decrement rather than a rescan. Every table is persistent, as the
/// map's are, so a write on a forked engine copies what it touches.
#[derive(Default, Clone)]
pub(super) struct SetState {
    adds: crate::hash::PersistentMap<OperationId, OpRef>,
    retracts: crate::hash::PersistentMap<OperationId, Vec<OperationId>>,
    covered: crate::hash::PersistentMap<OperationId, usize>,
    /// The retractions covering each contribution, so a concurrent author's view of one is
    /// answered by asking which of them it had seen.
    coverers: crate::hash::PersistentMap<OperationId, Vec<OpRef>>,
    live: imbl::OrdMap<String, BTreeSet<OperationId>>,
    /// Every contribution by value, covered or not.
    held: imbl::OrdMap<String, BTreeSet<OperationId>>,
    /// Contributions whose rendering flipped since activation last asked.
    moved: HashSet<OperationId>,
}

impl SetState {
    pub(super) fn add(&mut self, op: &OpRef, coverage: &[OperationId]) {
        match op.operation() {
            Operation::SetAdd { id, value, .. } => {
                self.adds.insert(*id, op.clone());
                let key = canonical_key(value);
                self.held.entry(key.clone()).or_default().insert(*id);
                if self.covered.get(id).copied().unwrap_or(0) == 0 {
                    self.live.entry(key).or_default().insert(*id);
                    self.moved.insert(op.id());
                }
            }
            Operation::SetRetract { id, .. } => {
                self.retracts.insert(*id, coverage.to_vec());
                for target in coverage {
                    self.coverers.entry(*target).or_default().push(op.clone());
                    let count = self.covered.entry(*target).or_insert(0);
                    *count += 1;
                    if *count == 1 {
                        self.unlist(*target);
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn remove(&mut self, op: &OpRef) {
        match op.operation() {
            Operation::SetAdd { id, value, .. } => {
                self.adds.remove(id);
                let key = canonical_key(value);
                drop_member(&mut self.held, &key, *id);
                if self.covered.get(id).copied().unwrap_or(0) == 0 {
                    drop_member(&mut self.live, &key, *id);
                    self.moved.insert(op.id());
                }
            }
            Operation::SetRetract { id, .. } => {
                let Some(coverage) = self.retracts.remove(id) else {
                    return;
                };
                for target in &coverage {
                    if let Some(coverers) = self.coverers.get_mut(target) {
                        coverers.retain(|coverer| coverer.id() != *id);
                    }
                    let Some(count) = self.covered.get_mut(target) else {
                        continue;
                    };
                    *count -= 1;
                    if *count == 0 {
                        self.covered.remove(target);
                        self.relist(*target);
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn take_moved(&mut self) -> HashSet<OperationId> {
        std::mem::take(&mut self.moved)
    }

    fn unlist(&mut self, add_id: OperationId) {
        let Some(op) = self.adds.get(&add_id) else {
            return;
        };
        let Operation::SetAdd { value, .. } = op.operation() else {
            return;
        };
        drop_member(&mut self.live, &canonical_key(value), add_id);
        self.moved.insert(add_id);
    }

    fn relist(&mut self, add_id: OperationId) {
        let Some(op) = self.adds.get(&add_id) else {
            return;
        };
        let Operation::SetAdd { value, .. } = op.operation() else {
            return;
        };
        self.live
            .entry(canonical_key(value))
            .or_default()
            .insert(add_id);
        self.moved.insert(add_id);
    }

    pub(super) fn is_materialized(&self, id: OperationId) -> bool {
        self.adds.contains_key(&id) && self.covered.get(&id).copied().unwrap_or(0) == 0
    }

    /// What a retraction of this value covers: every surviving contribution carrying it, as the
    /// current view has them — or, for a `known` author, the contributions that author had seen
    /// and had not seen retracted.
    pub(super) fn members_of(
        &self,
        value: &super::CanonicalValue,
        known: Option<&OpRef>,
    ) -> Vec<OperationId> {
        let key = canonical_key(value);
        let Some(author) = known else {
            return self
                .live
                .get(&key)
                .map_or_default(|ids| ids.iter().copied().collect());
        };
        self.held.get(&key).map_or_default(|ids| {
            ids.iter()
                .filter(|id| {
                    self.adds.get(*id).is_some_and(|add| author.saw(add))
                        && !self.coverers.get(*id).is_some_and(|coverers| {
                            coverers.iter().any(|coverer| author.saw(coverer))
                        })
                })
                .copied()
                .collect()
        })
    }

    pub(super) fn observed(&self) -> super::Observed {
        super::Observed::Set(self.values())
    }

    #[cfg(feature = "testkit")]
    pub(super) fn observe(&self) -> Value {
        json!({ "kind": "set", "values": self.values().iter().map(super::CanonicalValue::observe).collect::<Vec<_>>() })
    }

    pub(super) fn values(&self) -> Vec<super::CanonicalValue> {
        self.members().cloned().collect()
    }

    fn members(&self) -> impl Iterator<Item = &super::CanonicalValue> {
        self.live
            .values()
            .filter_map(|ids| ids.iter().next())
            .filter_map(|id| self.adds.get(id))
            .filter_map(|op| match op.operation() {
                Operation::SetAdd { value, .. } => Some(value),
                _ => None,
            })
    }
}

fn drop_member(live: &mut imbl::OrdMap<String, BTreeSet<OperationId>>, key: &str, id: OperationId) {
    let Some(members) = live.get_mut(key) else {
        return;
    };
    members.remove(&id);
    if members.is_empty() {
        live.remove(key);
    }
}

#[derive(Default, Clone)]
struct KeyEntry {
    live: BTreeMap<Priority, OpRef>,
    covered: BTreeMap<Priority, OpRef>,
}

impl KeyEntry {
    fn winner(&self) -> Option<OperationId> {
        self.live.last_key_value().map(|(_, op)| op.id())
    }
}

/// Change one key's entry, noting the assignments its winner moved off and onto.
fn edit(entry: &mut KeyEntry, moved: &mut HashSet<OperationId>, edit: impl FnOnce(&mut KeyEntry)) {
    let before = entry.winner();
    edit(entry);
    let after = entry.winner();
    if before != after {
        moved.extend(before);
        moved.extend(after);
    }
}

/// Last writer wins per key, with retraction coverage handled the same way the set handles it.
///
/// Every table is persistent: an engine is forked for each author and commit, and a write then
/// copies the path to what it touches rather than every key the map has ever held.
#[derive(Default, Clone)]
pub(super) struct MapState {
    assigns: crate::hash::PersistentMap<OperationId, (String, Priority)>,
    keys: imbl::OrdMap<String, KeyEntry>,
    retracts: crate::hash::PersistentMap<OperationId, Vec<OperationId>>,
    covered: crate::hash::PersistentMap<OperationId, usize>,
    coverers: crate::hash::PersistentMap<OperationId, Vec<OpRef>>,
    /// Assignments whose winning flipped since activation last asked.
    moved: HashSet<OperationId>,
}

impl MapState {
    pub(super) fn take_moved(&mut self) -> HashSet<OperationId> {
        std::mem::take(&mut self.moved)
    }

    pub(super) fn add(&mut self, op: &OpRef, coverage: &[OperationId]) {
        match op.operation() {
            Operation::MapAssign { id, key, .. } => {
                let priority = op.priority();
                self.assigns.insert(*id, (key.clone(), priority.clone()));
                let live = self.covered.get(id).copied().unwrap_or(0) == 0;
                let entry = self.keys.entry(key.clone()).or_default();
                edit(entry, &mut self.moved, |entry| {
                    if live {
                        entry.live.insert(priority, op.clone());
                    } else {
                        entry.covered.insert(priority, op.clone());
                    }
                });
            }
            Operation::MapRetract { id, .. } => {
                self.retracts.insert(*id, coverage.to_vec());
                for target in coverage {
                    self.coverers.entry(*target).or_default().push(op.clone());
                    let count = self.covered.entry(*target).or_insert(0);
                    *count += 1;
                    if *count == 1 {
                        self.move_assign(*target, false);
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn remove(&mut self, op: &OpRef) {
        match op.operation() {
            Operation::MapAssign { id, .. } => {
                let Some((key, priority)) = self.assigns.remove(id) else {
                    return;
                };
                if let Some(entry) = self.keys.get_mut(&key) {
                    edit(entry, &mut self.moved, |entry| {
                        entry.live.remove(&priority);
                        entry.covered.remove(&priority);
                    });
                    if entry.live.is_empty() && entry.covered.is_empty() {
                        self.keys.remove(&key);
                    }
                }
            }
            Operation::MapRetract { id, .. } => {
                let Some(coverage) = self.retracts.remove(id) else {
                    return;
                };
                for target in &coverage {
                    if let Some(coverers) = self.coverers.get_mut(target) {
                        coverers.retain(|coverer| coverer.id() != *id);
                    }
                    let Some(count) = self.covered.get_mut(target) else {
                        continue;
                    };
                    *count -= 1;
                    if *count == 0 {
                        self.covered.remove(target);
                        self.move_assign(*target, true);
                    }
                }
            }
            _ => {}
        }
    }

    fn move_assign(&mut self, assign_id: OperationId, into_live: bool) {
        let Some((key, priority)) = self.assigns.get(&assign_id).cloned() else {
            return;
        };
        let Some(entry) = self.keys.get_mut(&key) else {
            return;
        };
        edit(entry, &mut self.moved, |entry| {
            let moved = if into_live {
                entry.covered.remove(&priority)
            } else {
                entry.live.remove(&priority)
            };
            let Some(op) = moved else { return };
            if into_live {
                entry.live.insert(priority, op);
            } else {
                entry.covered.insert(priority, op);
            }
        });
    }

    pub(super) fn is_materialized(&self, id: OperationId) -> bool {
        let Some((key, priority)) = self.assigns.get(&id) else {
            return false;
        };
        self.keys
            .get(key)
            .and_then(|entry| entry.live.last_key_value())
            .is_some_and(|(winner, _)| winner == priority)
    }

    /// What a retraction of this key covers: every surviving assignment at it, as the current
    /// view has them — or, for a `known` author, the assignments that author had seen and had
    /// not seen retracted.
    pub(super) fn members_of(&self, key: &str, known: Option<&OpRef>) -> Vec<OperationId> {
        let Some(entry) = self.keys.get(key) else {
            return Vec::new();
        };
        let Some(author) = known else {
            return entry.live.values().map(OpRef::id).collect();
        };
        entry
            .live
            .values()
            .chain(entry.covered.values())
            .filter(|op| {
                author.saw(op)
                    && !self
                        .coverers
                        .get(&op.id())
                        .is_some_and(|coverers| coverers.iter().any(|coverer| author.saw(coverer)))
            })
            .map(OpRef::id)
            .collect()
    }

    pub(super) fn observed(&self) -> super::Observed {
        super::Observed::Map(
            self.keys
                .iter()
                .filter_map(|(key, entry)| {
                    let (_, op) = entry.live.last_key_value()?;
                    match op.operation() {
                        Operation::MapAssign { value, .. } => Some((key.clone(), value.clone())),
                        _ => None,
                    }
                })
                .collect(),
        )
    }

    #[cfg(feature = "testkit")]
    pub(super) fn observe(&self) -> Value {
        let entries: Vec<_> = self
            .keys
            .iter()
            .filter_map(|(key, entry)| {
                let (_, op) = entry.live.last_key_value()?;
                match op.operation() {
                    Operation::MapAssign { value, .. } => {
                        Some(json!({ "key": key, "value": value.observe() }))
                    }
                    _ => None,
                }
            })
            .collect();
        json!({ "kind": "map", "entries": entries })
    }

    /// The count of rendered keys and the `limit` entries from `offset`, cloning only those.
    pub(super) fn page(&self, offset: usize, limit: usize) -> (usize, Vec<MaterializedMapEntry>) {
        let rendered = || {
            self.keys
                .iter()
                .filter(|(_, entry)| map_winner(entry).is_some())
        };
        let page = rendered()
            .skip(offset)
            .take(limit)
            .filter_map(|(key, entry)| map_entry(key, entry))
            .collect();
        (rendered().count(), page)
    }
}

fn map_winner(entry: &KeyEntry) -> Option<(&OpRef, &super::CanonicalValue)> {
    let (_, op) = entry.live.last_key_value()?;
    let Operation::MapAssign { value, .. } = op.operation() else {
        return None;
    };
    Some((op, value))
}

fn map_entry(key: &str, entry: &KeyEntry) -> Option<MaterializedMapEntry> {
    let (op, value) = map_winner(entry)?;
    Some(MaterializedMapEntry {
        key: key.to_owned(),
        operation_id: op.id(),
        value: value.clone(),
    })
}
