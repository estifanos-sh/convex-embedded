//! The ordered element container.
//!
//! An element's identity and its placement are separate. `SequenceMove` authors a new placement
//! for an element that already exists, so one element has as many placements as it has been moved
//! and renders at exactly one of them — the highest priority. The order is the depth-first walk of
//! the anchor tree those placements form, taking siblings in descending priority, so an insert at
//! an occupied gap precedes the element that already held it.
//!
//! Unlike text this derives the order on observation rather than splicing an arena. Both produce
//! the same order; text pays for the arena because a document is a hundred thousand scalars long,
//! while a sequence is the length of a list a person maintains by hand. Deriving keeps taking a
//! hidden group's placements back exact, which is where an incremental structure is easiest to get
//! subtly wrong: a move revives a runner-up placement, and the runner-up may itself be an anchor.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{json, Value};

use crate::token::PositionAffinity;

use super::{MaterializedSequenceEntry, OpRef, Operation, Priority};

/// Every placement, insert, and retraction the container holds, keyed by the priority that both
/// orders siblings and identifies the operation for retraction.
#[derive(Default, Clone)]
pub(super) struct SequenceState {
    operations: BTreeMap<Priority, OpRef>,
}

impl SequenceState {
    pub(super) fn add(&mut self, op: &OpRef) {
        self.operations.insert(op.priority(), op.clone());
    }

    pub(super) fn remove(&mut self, op: &OpRef) {
        self.operations.remove(&op.priority());
    }

    pub(super) fn observe(&self) -> Value {
        let elements: Vec<_> = self
            .rendered()
            .into_iter()
            .map(|(element, insert, _)| match insert.operation() {
                Operation::SequenceInsert { value, .. } => json!({ "id": element, "value": value }),
                _ => unreachable!("rendered pairs an element with its insert"),
            })
            .collect();
        json!({ "kind": "sequence", "elements": elements })
    }

    /// A rendered element's value is live, so an insert that published a container reference owns
    /// that container for as long as its element is visible.
    pub(super) fn is_materialized(&self, id: &str) -> bool {
        self.rendered()
            .iter()
            .any(|(_, insert, _)| insert.id() == id)
    }

    pub(super) fn entries(&self) -> Vec<MaterializedSequenceEntry> {
        self.rendered()
            .into_iter()
            .map(|(element_id, insert, placement)| {
                let Operation::SequenceInsert { value, .. } = insert.operation() else {
                    unreachable!("rendered pairs an element with its insert")
                };
                MaterializedSequenceEntry {
                    element_id,
                    production_element_id: insert
                        .production_id()
                        .map(crate::ElementId::from_operation),
                    position_id: placement.id().to_owned(),
                    production_position_id: placement
                        .production_id()
                        .map(crate::PositionId::from_operation),
                    value: value.clone(),
                }
            })
            .collect()
    }

    pub(super) fn position_index(&self, anchor: &str, affinity: PositionAffinity) -> Option<usize> {
        let mut inserts = HashMap::<&str, &OpRef>::new();
        let mut removed = HashSet::<&str>::new();
        for op in self.operations.values() {
            match op.operation() {
                Operation::SequenceInsert { element_id, .. } => {
                    inserts.insert(element_id, op);
                }
                Operation::SequenceRetract { element_id, .. } => {
                    removed.insert(element_id);
                }
                _ => {}
            }
        }
        let mut winners = HashMap::<&str, &OpRef>::new();
        let mut by_anchor = HashMap::<Option<&str>, Vec<&OpRef>>::new();
        for op in self.operations.values() {
            let (element_id, after) = match op.operation() {
                Operation::SequenceInsert {
                    element_id,
                    after_position_id,
                    ..
                }
                | Operation::SequenceMove {
                    element_id,
                    after_position_id,
                    ..
                } => (element_id.as_str(), after_position_id.as_deref()),
                _ => continue,
            };
            if inserts.contains_key(element_id)
                && winners
                    .get(element_id)
                    .is_none_or(|winner| winner.priority() < op.priority())
            {
                winners.insert(element_id, op);
            }
            by_anchor.entry(after).or_default().push(op);
        }
        for placements in by_anchor.values_mut() {
            placements.sort_by_key(|op| Reverse(op.priority()));
        }
        let mut ordered = Vec::new();
        visit_all(&by_anchor, &winners, &removed, &mut ordered);
        let position = ordered.iter().position(|(id, _)| *id == anchor)?;
        let visible_before = ordered[..position]
            .iter()
            .filter(|(_, visible)| *visible)
            .count();
        Some(
            visible_before + usize::from(affinity == PositionAffinity::Left && ordered[position].1),
        )
    }

    /// The visible elements in order, each paired with the insert supplying its value.
    fn rendered(&self) -> Vec<(String, OpRef, OpRef)> {
        let mut inserts = HashMap::<&str, &OpRef>::new();
        let mut removed = HashSet::<&str>::new();
        for op in self.operations.values() {
            match op.operation() {
                Operation::SequenceInsert { element_id, .. } => {
                    inserts.insert(element_id, op);
                }
                Operation::SequenceRetract { element_id, .. } => {
                    removed.insert(element_id);
                }
                _ => {}
            }
        }

        // A move for an element no insert introduced places nothing, but it still anchors whatever
        // was placed after it, so it joins the tree without ever winning.
        let mut winners = HashMap::<&str, &OpRef>::new();
        let mut by_anchor = HashMap::<Option<&str>, Vec<&OpRef>>::new();
        for op in self.operations.values() {
            let (element_id, after) = match op.operation() {
                Operation::SequenceInsert {
                    element_id,
                    after_position_id,
                    ..
                }
                | Operation::SequenceMove {
                    element_id,
                    after_position_id,
                    ..
                } => (element_id.as_str(), after_position_id.as_deref()),
                _ => continue,
            };
            if inserts.contains_key(element_id)
                && winners
                    .get(element_id)
                    .is_none_or(|winner| winner.priority() < op.priority())
            {
                winners.insert(element_id, op);
            }
            by_anchor.entry(after).or_default().push(op);
        }
        for placements in by_anchor.values_mut() {
            placements.sort_by_key(|op| Reverse(op.priority()));
        }

        let mut output = Vec::new();
        visit(&by_anchor, &winners, &removed, &inserts, &mut output);
        output
    }
}

fn visit_all<'a>(
    by_anchor: &HashMap<Option<&'a str>, Vec<&'a OpRef>>,
    winners: &HashMap<&'a str, &'a OpRef>,
    removed: &HashSet<&'a str>,
    output: &mut Vec<(&'a str, bool)>,
) {
    enum Step<'a> {
        Children(Option<&'a str>, usize),
        Leave(&'a str),
    }
    let mut visiting = HashSet::<&str>::new();
    let mut pending = vec![Step::Children(None, 0)];
    while let Some(step) = pending.pop() {
        match step {
            Step::Leave(id) => {
                visiting.remove(id);
            }
            Step::Children(at, index) => {
                let Some(placement) = by_anchor.get(&at).and_then(|list| list.get(index)) else {
                    continue;
                };
                pending.push(Step::Children(at, index + 1));
                let id = placement.id();
                if !visiting.insert(id) {
                    continue;
                }
                let element_id = match placement.operation() {
                    Operation::SequenceInsert { element_id, .. }
                    | Operation::SequenceMove { element_id, .. } => element_id.as_str(),
                    _ => unreachable!("only placements are indexed by anchor"),
                };
                let visible = winners
                    .get(element_id)
                    .is_some_and(|winner| winner.id() == placement.id())
                    && !removed.contains(element_id);
                output.push((id, visible));
                pending.push(Step::Leave(id));
                pending.push(Step::Children(Some(id), 0));
            }
        }
    }
}

/// Walk the anchor tree with an explicit stack rather than the call stack.
///
/// Concurrent moves can anchor two placements at each other, so the walk carries the path it is on
/// and refuses to re-enter it. A cycle contributes nothing rather than looping: the placements
/// remain, addressable by later operations, which is what keeps a losing move from being lost.
fn visit(
    by_anchor: &HashMap<Option<&str>, Vec<&OpRef>>,
    winners: &HashMap<&str, &OpRef>,
    removed: &HashSet<&str>,
    inserts: &HashMap<&str, &OpRef>,
    output: &mut Vec<(String, OpRef, OpRef)>,
) {
    enum Step<'a> {
        /// The child at this index of this anchor, and everything after it.
        Children(Option<&'a str>, usize),
        /// This placement's subtree is finished, so it stops being on the path.
        Leave(&'a str),
    }
    let mut visiting = HashSet::<&str>::new();
    let mut pending = vec![Step::Children(None, 0)];
    while let Some(step) = pending.pop() {
        match step {
            Step::Leave(id) => {
                visiting.remove(id);
            }
            Step::Children(at, index) => {
                let Some(placement) = by_anchor.get(&at).and_then(|list| list.get(index)) else {
                    continue;
                };
                // The next sibling waits beneath this child's whole subtree.
                pending.push(Step::Children(at, index + 1));
                let id = placement.id();
                if !visiting.insert(id) {
                    continue;
                }
                let element_id = match placement.operation() {
                    Operation::SequenceInsert { element_id, .. }
                    | Operation::SequenceMove { element_id, .. } => element_id.as_str(),
                    _ => unreachable!("only placements are indexed by anchor"),
                };
                if winners
                    .get(element_id)
                    .is_some_and(|winner| winner.id() == placement.id())
                    && !removed.contains(element_id)
                {
                    let insert = inserts[element_id];
                    output.push((
                        element_id.to_owned(),
                        (*insert).clone(),
                        (*placement).clone(),
                    ));
                }
                pending.push(Step::Leave(id));
                pending.push(Step::Children(Some(id), 0));
            }
        }
    }
}
