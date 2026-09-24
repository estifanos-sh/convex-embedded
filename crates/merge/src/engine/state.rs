//! The unordered container states: cell, count, set, and map.
//!
//! Each one answers three questions in time proportional to the change rather than the history —
//! what does one more operation do, what does taking one back do, and what does the container hold
//! now.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::Arc,
};

use num_bigint::BigInt;
use serde_json::{json, Value};

use super::{
    canonical_key, contributions::Contributions, Disposition, MaterializedCellEntry,
    MaterializedMapEntry, OpRef, Operation, Priority,
};

/// Last writer wins by the canonical priority order, with every candidate retained so that hiding
/// the winner exposes the runner-up instead of emptying the cell.
#[derive(Default, Clone)]
pub(super) struct CellState {
    candidates: BTreeMap<Priority, OpRef>,
    contributions: Contributions,
    /// Assignments whose winning flipped since activation last asked.
    moved: HashSet<Arc<str>>,
}

impl CellState {
    pub(super) fn add(&mut self, op: &OpRef) {
        let before = self.winner_id();
        self.candidates.insert(op.priority(), op.clone());
        self.contributions.retain(op);
        self.contributions.live(op);
        self.note_winner(before);
    }

    pub(super) fn remove(&mut self, op: &OpRef) {
        let before = self.winner_id();
        if self.candidates.remove(&op.priority()).is_some() {
            self.contributions.release(op);
            self.contributions.dead(op, self.candidates.values().rev());
        }
        self.note_winner(before);
    }

    /// How `op` stands among this cell's contributions, or `None` when the cell holds no such one.
    pub(super) fn disposition(&self, op: &OpRef) -> Option<Disposition> {
        if !self.contributions.holds(op) {
            return None;
        }
        Some(
            if self.winner().is_some_and(|winner| winner.key() == op.key()) {
                Disposition::Current
            } else if self.contributions.maximal(op) {
                Disposition::Concurrent
            } else {
                Disposition::Replaced
            },
        )
    }

    pub(super) fn contributions(&self) -> &Contributions {
        &self.contributions
    }

    fn note_winner(&mut self, before: Option<Arc<str>>) {
        let after = self.winner_id();
        if before != after {
            self.moved.extend(before);
            self.moved.extend(after);
        }
    }

    pub(super) fn take_moved(&mut self) -> HashSet<Arc<str>> {
        std::mem::take(&mut self.moved)
    }

    fn winner(&self) -> Option<&OpRef> {
        self.candidates.values().next_back()
    }

    fn winner_id(&self) -> Option<Arc<str>> {
        self.winner().map(|winner| Arc::from(winner.id()))
    }

    pub(super) fn is_materialized(&self, id: &str) -> bool {
        self.winner().is_some_and(|winner| winner.id() == id)
    }

    pub(super) fn observe(&self) -> Value {
        match self.winner().map(OpRef::operation) {
            Some(Operation::CellAssign { value, .. }) => {
                json!({ "kind": "cell", "assigned": true, "value": value })
            }
            _ => json!({ "kind": "cell", "assigned": false }),
        }
    }

    pub(super) fn entry(&self) -> Option<MaterializedCellEntry> {
        let winner = self.winner()?;
        let Operation::CellAssign { value, .. } = winner.operation() else {
            return None;
        };
        Some(MaterializedCellEntry {
            operation_id: winner.id().to_owned(),
            production_operation_id: winner.production_id(),
            value: value.clone(),
        })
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
    adds: imbl::HashMap<String, OpRef>,
    retracts: imbl::HashMap<String, Vec<String>>,
    covered: imbl::HashMap<String, usize>,
    /// The retractions covering each contribution, so a concurrent author's view of one is
    /// answered by asking which of them it had seen.
    coverers: imbl::HashMap<String, Vec<OpRef>>,
    live: imbl::OrdMap<String, BTreeSet<String>>,
    /// Every contribution by value, covered or not.
    held: imbl::OrdMap<String, BTreeSet<String>>,
    /// Contributions whose rendering flipped since activation last asked.
    moved: HashSet<Arc<str>>,
}

impl SetState {
    pub(super) fn add(&mut self, op: &OpRef, coverage: &[String]) {
        match op.operation() {
            Operation::SetAdd { id, value, .. } => {
                self.adds.insert(id.clone(), op.clone());
                let key = canonical_key(value);
                self.held.entry(key.clone()).or_default().insert(id.clone());
                if self.covered.get(id).copied().unwrap_or(0) == 0 {
                    self.live.entry(key).or_default().insert(id.clone());
                    self.moved.insert(Arc::from(op.id()));
                }
            }
            Operation::SetRetract { id, .. } => {
                self.retracts.insert(id.clone(), coverage.to_vec());
                for target in coverage {
                    self.coverers
                        .entry(target.clone())
                        .or_default()
                        .push(op.clone());
                    let count = self.covered.entry(target.clone()).or_insert(0);
                    *count += 1;
                    if *count == 1 {
                        self.unlist(target);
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
                drop_member(&mut self.held, &key, id);
                if self.covered.get(id).copied().unwrap_or(0) == 0 {
                    drop_member(&mut self.live, &key, id);
                    self.moved.insert(Arc::from(op.id()));
                }
            }
            Operation::SetRetract { id, .. } => {
                let Some(coverage) = self.retracts.remove(id) else {
                    return;
                };
                for target in &coverage {
                    if let Some(coverers) = self.coverers.get_mut(target) {
                        coverers.retain(|coverer| coverer.id() != id);
                    }
                    let Some(count) = self.covered.get_mut(target) else {
                        continue;
                    };
                    *count -= 1;
                    if *count == 0 {
                        self.covered.remove(target);
                        self.relist(target);
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn take_moved(&mut self) -> HashSet<Arc<str>> {
        std::mem::take(&mut self.moved)
    }

    fn unlist(&mut self, add_id: &str) {
        let Some(op) = self.adds.get(add_id) else {
            return;
        };
        let Operation::SetAdd { value, .. } = op.operation() else {
            return;
        };
        drop_member(&mut self.live, &canonical_key(value), add_id);
        self.moved.insert(Arc::from(add_id));
    }

    fn relist(&mut self, add_id: &str) {
        let Some(op) = self.adds.get(add_id) else {
            return;
        };
        let Operation::SetAdd { value, .. } = op.operation() else {
            return;
        };
        self.live
            .entry(canonical_key(value))
            .or_default()
            .insert(add_id.to_owned());
        self.moved.insert(Arc::from(add_id));
    }

    pub(super) fn is_materialized(&self, id: &str) -> bool {
        self.adds.contains_key(id) && self.covered.get(id).copied().unwrap_or(0) == 0
    }

    /// What a retraction of this value covers: every surviving contribution carrying it, as the
    /// current view has them — or, for a `known` author, the contributions that author had seen
    /// and had not seen retracted.
    pub(super) fn members_of(
        &self,
        value: &super::CanonicalValue,
        known: Option<&OpRef>,
    ) -> Vec<String> {
        let key = canonical_key(value);
        let Some(author) = known else {
            return self
                .live
                .get(&key)
                .map(|ids| ids.iter().cloned().collect())
                .unwrap_or_default();
        };
        self.held
            .get(&key)
            .map(|ids| {
                ids.iter()
                    .filter(|id| {
                        self.adds.get(*id).is_some_and(|add| author.saw(add))
                            && !self.coverers.get(*id).is_some_and(|coverers| {
                                coverers.iter().any(|coverer| author.saw(coverer))
                            })
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn observe(&self) -> Value {
        json!({ "kind": "set", "values": self.values() })
    }

    /// The live adds that hold `member`.
    pub(super) fn holders(&self, member: &super::CanonicalValue) -> Vec<&str> {
        self.live
            .get(&canonical_key(member))
            .into_iter()
            .flatten()
            .filter(|id| self.adds.contains_key(*id))
            .map(String::as_str)
            .collect()
    }

    pub(super) fn entry(
        &self,
        member: &super::CanonicalValue,
    ) -> Option<super::MaterializedSetEntry> {
        let winner = self
            .live
            .get(&canonical_key(member))?
            .iter()
            .filter_map(|id| self.adds.get(id))
            .min_by_key(|op| op.production_id().map(|id| *id.as_bytes()))?;
        Some(super::MaterializedSetEntry {
            operation_id: winner.id().to_owned(),
            production_operation_id: winner.production_id(),
        })
    }

    pub(super) fn contains(&self, member: &super::CanonicalValue) -> bool {
        self.live.contains_key(&canonical_key(member))
    }

    pub(super) fn values(&self) -> Vec<super::CanonicalValue> {
        self.members().cloned().collect()
    }

    /// The count of members and the `limit` members from `offset`, cloning only those.
    pub(super) fn page(&self, offset: usize, limit: usize) -> (usize, Vec<super::CanonicalValue>) {
        let page = self.members().skip(offset).take(limit).cloned().collect();
        (self.members().count(), page)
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

fn drop_member(live: &mut imbl::OrdMap<String, BTreeSet<String>>, key: &str, id: &str) {
    let Some(members) = live.get_mut(key) else {
        return;
    };
    members.remove(id);
    if members.is_empty() {
        live.remove(key);
    }
}

#[derive(Default, Clone)]
struct KeyEntry {
    live: BTreeMap<Priority, OpRef>,
    covered: BTreeMap<Priority, OpRef>,
    contributions: Contributions,
}

impl KeyEntry {
    fn winner(&self) -> Option<Arc<str>> {
        self.live.last_key_value().map(|(_, op)| Arc::from(op.id()))
    }
}

/// Change one key's entry, noting the assignments its winner moved off and onto.
fn edit(entry: &mut KeyEntry, moved: &mut HashSet<Arc<str>>, edit: impl FnOnce(&mut KeyEntry)) {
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
    assigns: imbl::HashMap<String, (String, Priority)>,
    keys: imbl::OrdMap<String, KeyEntry>,
    retracts: imbl::HashMap<String, Vec<String>>,
    covered: imbl::HashMap<String, usize>,
    coverers: imbl::HashMap<String, Vec<OpRef>>,
    /// Assignments whose winning flipped since activation last asked.
    moved: HashSet<Arc<str>>,
}

impl MapState {
    pub(super) fn take_moved(&mut self) -> HashSet<Arc<str>> {
        std::mem::take(&mut self.moved)
    }

    pub(super) fn add(&mut self, op: &OpRef, coverage: &[String]) {
        match op.operation() {
            Operation::MapAssign { id, key, .. } => {
                let priority = op.priority();
                self.assigns
                    .insert(id.clone(), (key.clone(), priority.clone()));
                let live = self.covered.get(id).copied().unwrap_or(0) == 0;
                let entry = self.keys.entry(key.clone()).or_default();
                edit(entry, &mut self.moved, |entry| {
                    entry.contributions.retain(op);
                    if live {
                        entry.live.insert(priority, op.clone());
                        entry.contributions.live(op);
                    } else {
                        entry.covered.insert(priority, op.clone());
                    }
                });
            }
            Operation::MapRetract { id, .. } => {
                self.retracts.insert(id.clone(), coverage.to_vec());
                for target in coverage {
                    self.coverers
                        .entry(target.clone())
                        .or_default()
                        .push(op.clone());
                    let count = self.covered.entry(target.clone()).or_insert(0);
                    *count += 1;
                    if *count == 1 {
                        self.move_assign(target, false);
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
                        entry.contributions.release(op);
                        if entry.live.remove(&priority).is_some() {
                            entry.contributions.dead(op, entry.live.values().rev());
                        }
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
                        coverers.retain(|coverer| coverer.id() != id);
                    }
                    let Some(count) = self.covered.get_mut(target) else {
                        continue;
                    };
                    *count -= 1;
                    if *count == 0 {
                        self.covered.remove(target);
                        self.move_assign(target, true);
                    }
                }
            }
            _ => {}
        }
    }

    fn move_assign(&mut self, assign_id: &str, into_live: bool) {
        let Some((key, priority)) = self.assigns.get(assign_id).cloned() else {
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
                entry.contributions.live(&op);
                entry.live.insert(priority, op);
            } else {
                entry.contributions.dead(&op, entry.live.values().rev());
                entry.covered.insert(priority, op);
            }
        });
    }

    pub(super) fn is_materialized(&self, id: &str) -> bool {
        let Some((key, priority)) = self.assigns.get(id) else {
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
    pub(super) fn members_of(&self, key: &str, known: Option<&OpRef>) -> Vec<String> {
        let Some(entry) = self.keys.get(key) else {
            return Vec::new();
        };
        let Some(author) = known else {
            return entry.live.values().map(|op| op.id().to_owned()).collect();
        };
        entry
            .live
            .values()
            .chain(entry.covered.values())
            .filter(|op| {
                author.saw(op)
                    && !self
                        .coverers
                        .get(op.id())
                        .is_some_and(|coverers| coverers.iter().any(|coverer| author.saw(coverer)))
            })
            .map(|op| op.id().to_owned())
            .collect()
    }

    pub(super) fn observe(&self) -> Value {
        let entries: Vec<_> = self
            .keys
            .iter()
            .filter_map(|(key, entry)| {
                let (_, op) = entry.live.last_key_value()?;
                match op.operation() {
                    Operation::MapAssign { value, .. } => {
                        Some(json!({ "key": key, "value": value }))
                    }
                    _ => None,
                }
            })
            .collect();
        json!({ "kind": "map", "entries": entries })
    }

    pub(super) fn entries(&self) -> Vec<MaterializedMapEntry> {
        self.keys
            .iter()
            .filter_map(|(key, entry)| map_entry(key, entry))
            .collect()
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

    pub(super) fn entry(&self, key: &str) -> Option<MaterializedMapEntry> {
        self.keys
            .get_key_value(key)
            .and_then(|(key, entry)| map_entry(key, entry))
    }

    pub(super) fn contributions(&self, key: &str) -> Option<&Contributions> {
        self.keys.get(key).map(|entry| &entry.contributions)
    }

    /// How the assignment `op` stands among its key's contributions, or `None` when the map holds
    /// no such one.
    pub(super) fn disposition(&self, op: &OpRef) -> Option<Disposition> {
        let (key, priority) = self.assigns.get(op.id())?;
        let entry = self.keys.get(key)?;
        if !entry.contributions.holds(op) {
            return None;
        }
        Some(if entry.covered.contains_key(priority) {
            Disposition::Retracted
        } else if entry
            .live
            .last_key_value()
            .is_some_and(|(winner, _)| winner == priority)
        {
            Disposition::Current
        } else if entry.contributions.maximal(op) {
            Disposition::Concurrent
        } else {
            Disposition::Replaced
        })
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
        operation_id: op.id().to_owned(),
        production_operation_id: op.production_id(),
        value: value.clone(),
    })
}
