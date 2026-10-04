use std::{collections::BTreeMap, sync::Arc};

use imbl::{OrdMap as PersistentOrdMap, Vector as PersistentVector};

use crate::hash::PersistentMap;

use super::{
    text::{MarkWindow, ScalarKey},
    text_mark_tree::{MarkTree, Point},
    text_order::TextOrder,
    MaterializedTextMark, OpRef, Operation, Priority,
};

#[derive(Clone)]
pub(super) struct MarkEntry {
    pub(super) op: OpRef,
    pub(super) key: String,
    pub(super) window: Arc<MarkWindow>,
    /// Where the window starts in the mark tree, or `None` when it covers only what it names.
    start: Option<Point>,
}

/// Per key, the mark that renders on a scalar.
pub(super) type Winners<'a> = BTreeMap<&'a str, &'a MarkEntry>;

/// A text's marks by priority, their windows by where they start, and the marks naming each
/// scalar, kept as marks come and go so no read rebuilds any of them.
#[derive(Clone, Default)]
pub(super) struct MarkIndex {
    marks: PersistentOrdMap<Priority, MarkEntry>,
    named: PersistentMap<ScalarKey, PersistentVector<Priority>>,
    tree: MarkTree,
}

impl MarkIndex {
    pub(super) fn empty(&self) -> bool {
        self.marks.is_empty()
    }

    pub(super) fn tree(&self) -> &MarkTree {
        &self.tree
    }

    /// Index `op`'s window at `placement` in `order`, when it has one.
    pub(super) fn add(
        &mut self,
        op: &OpRef,
        key: &str,
        window: Arc<MarkWindow>,
        placement: Option<(Point, Point)>,
        order: &TextOrder,
    ) {
        let priority = op.priority();
        for target in window.targets.iter().filter_map(|id| ScalarKey::decode(id)) {
            self.named
                .entry(target)
                .or_default()
                .push_back(priority.clone());
        }
        let start = placement.map(|(start, end)| {
            self.tree
                .insert(priority.clone(), (start.clone(), end), order);
            start
        });
        self.marks.insert(
            priority,
            MarkEntry {
                op: op.clone(),
                key: key.to_owned(),
                window,
                start,
            },
        );
    }

    pub(super) fn remove(&mut self, op: &OpRef, order: &TextOrder) -> bool {
        let priority = op.priority();
        let Some(mark) = self.marks.remove(&priority) else {
            return false;
        };
        for target in mark
            .window
            .targets
            .iter()
            .filter_map(|id| ScalarKey::decode(id))
        {
            if let Some(named) = self.named.get_mut(&target) {
                named.retain(|entry| *entry != priority);
                if named.is_empty() {
                    self.named.remove(&target);
                }
            }
        }
        if let Some(start) = &mark.start {
            self.tree.remove(&priority, start, order);
        }
        true
    }

    /// Per key, the highest of `covering` whose author had not seen `source`, the insertion that
    /// wrote the scalar: the same for every scalar of one source under one covering set.
    pub(super) fn covering<'a, 's>(
        &'a self,
        source: &OpRef,
        covering: impl Iterator<Item = &'s Priority>,
    ) -> Winners<'a> {
        let mut winners = Winners::new();
        for priority in covering {
            let mark = &self.marks[priority];
            if !mark.op.saw(source) {
                Self::offer(&mut winners, mark);
            }
        }
        winners
    }

    /// The marks on `key` the rendering of one scalar weighs, by descending priority: those of
    /// `covering` whose author had not seen `source`, the insertion that wrote the scalar, and
    /// those naming the scalar. Each candidate is tested once, so the work is the marks, never the
    /// text.
    pub(super) fn slot<'a, 's>(
        &'a self,
        (source, scalar): (&OpRef, &ScalarKey),
        key: &str,
        covering: impl Iterator<Item = &'s Priority>,
    ) -> Vec<&'a MarkEntry> {
        let mut held: Vec<&MarkEntry> = covering
            .filter_map(|priority| self.marks.get(priority))
            .filter(|mark| mark.key == key && !mark.op.saw(source))
            .chain(self.named(scalar).filter(|mark| mark.key == key))
            .collect();
        held.sort_by_key(|mark| std::cmp::Reverse(mark.op.priority()));
        held.dedup_by(|later, earlier| later.op.priority() == earlier.op.priority());
        held
    }

    /// The marks naming `key` itself, which win their key over any lower mark.
    pub(super) fn named(&self, key: &ScalarKey) -> impl Iterator<Item = &MarkEntry> {
        self.named
            .get(key)
            .into_iter()
            .flatten()
            .map(|priority| &self.marks[priority])
    }

    pub(super) fn offer<'a>(winners: &mut Winners<'a>, mark: &'a MarkEntry) {
        if winners
            .get(mark.key.as_str())
            .is_none_or(|current| current.op.priority() < mark.op.priority())
        {
            winners.insert(mark.key.as_str(), mark);
        }
    }

    pub(super) fn render(winners: &Winners<'_>) -> Vec<MaterializedTextMark> {
        winners
            .iter()
            .filter_map(|(key, winner)| {
                let Operation::TextMarkAssign { value, .. } = winner.op.operation() else {
                    return None;
                };
                Some(MaterializedTextMark {
                    key: (*key).to_owned(),
                    operation_id: winner.op.id().to_owned(),
                    production_operation_id: winner.op.production_id(),
                    value: value.clone(),
                })
            })
            .collect()
    }
}
