use std::collections::BTreeMap;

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

    /// Index `op`'s window at `placement` in `order`, when it has one; a mark already indexed is
    /// left as it is.
    pub(super) fn add(
        &mut self,
        op: &OpRef,
        key: &str,
        window: &MarkWindow,
        placement: Option<(Point, Point)>,
        order: &TextOrder,
    ) {
        let priority = op.priority();
        let entry = MarkEntry {
            op: op.clone(),
            key: key.to_owned(),
        };
        if self.marks.insert(priority.clone(), entry).is_some() {
            return;
        }
        for target in window.targets.iter().map(|id| ScalarKey::of(*id)) {
            self.named
                .entry(target)
                .or_default()
                .push_back(priority.clone());
        }
        if let Some(placed) = placement {
            self.tree.insert(priority, placed, order);
        }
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

    /// Per key, the highest of `covering`, whatever its author saw.
    pub(super) fn winners<'a, 's>(
        &'a self,
        covering: impl Iterator<Item = &'s Priority>,
    ) -> Winners<'a> {
        let mut winners = Winners::new();
        for priority in covering {
            Self::offer(&mut winners, &self.marks[priority]);
        }
        winners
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
                    operation_id: winner.op.id(),
                    value: value.clone(),
                })
            })
            .collect()
    }
}
