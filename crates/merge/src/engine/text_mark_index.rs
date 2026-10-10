use std::{collections::BTreeMap, sync::Arc};

use imbl::OrdMap as PersistentOrdMap;

use super::{
    text::{MarkWindow, ScalarKey},
    text_mark_tree::{MarkTree, Point},
    text_order::TextOrder,
    text_runs::Runs,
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
    /// The highest mark naming each scalar on each key, ordered by key, by run.
    named: Runs<Arc<[Priority]>>,
    tree: MarkTree,
}

impl MarkIndex {
    pub(super) fn seeded(seed: [u8; 16]) -> Self {
        Self {
            tree: MarkTree::seeded(seed),
            ..Self::default()
        }
    }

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
        // A scalar keeps only the highest mark naming it on each key, which is all a read offers:
        // nested marks of one key then share runs instead of each run listing every one of them.
        let Self { marks, named, .. } = self;
        for run in window.targets.iter() {
            named.update(
                run.operation_id,
                (run.first, run.last),
                &|left, right| left == right,
                &|held| {
                    let mut best = held.map_or_else(Vec::new, |held| held.to_vec());
                    match best.binary_search_by(|held| marks[held].key.as_str().cmp(key)) {
                        Ok(at) if best[at] < priority => best[at] = priority.clone(),
                        Ok(_) => {}
                        Err(at) => best.insert(at, priority.clone()),
                    }
                    Some(best.into())
                },
            );
        }
        if let Some(placed) = placement {
            self.tree.insert(priority, placed, order);
        }
    }

    pub(super) fn entry(&self, priority: &Priority) -> &MarkEntry {
        &self.marks[priority]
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

    /// The marks naming `key` as the run of scalars that share them holds them: the same value
    /// for every scalar of that run, so a reader that sees it again knows nothing changed.
    pub(super) fn named_run(&self, key: &ScalarKey) -> Option<&Arc<[Priority]>> {
        self.named.get(key)
    }

    /// The marks naming `key` itself, which win their key over any lower mark.
    pub(super) fn named(&self, key: &ScalarKey) -> impl Iterator<Item = &MarkEntry> {
        self.named
            .get(key)
            .into_iter()
            .flat_map(|marks| marks.iter())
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
                let Operation::TextMarkAssign(mark) = winner.op.operation() else {
                    return None;
                };
                let value = &mark.value;
                Some(MaterializedTextMark {
                    key: (*key).to_owned(),
                    operation_id: winner.op.id(),
                    value: value.clone(),
                })
            })
            .collect()
    }
}
