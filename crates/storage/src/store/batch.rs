use super::{FxHashMap, FxHashSet, WriteBatch};
use crate::types::DocWrite;

/// A batch's fresh, data-only and seeded rows, its first write of each row and its first seed
/// plan of each field, each built once per commit so a lookup costs one probe, not a scan of the
/// batch.
pub(super) struct BatchRows<'a> {
    fresh: FxHashSet<(&'a str, &'a str)>,
    data_only: FxHashSet<(&'a str, &'a str)>,
    seeded: FxHashSet<(&'a str, &'a str, &'a str)>,
    writes: FxHashMap<(&'a str, &'a str), &'a DocWrite>,
    plans: FxHashMap<(&'a str, &'a str, &'a str), &'a [u8]>,
}

impl<'a> BatchRows<'a> {
    pub(super) fn new(batch: &'a WriteBatch) -> Self {
        let rows = |rows: &'a [crate::types::RowKey]| {
            rows.iter()
                .map(|row| (row.table.as_str(), row.document_id.as_str()))
                .collect()
        };
        Self {
            fresh: rows(&batch.fresh_ids),
            data_only: rows(&batch.data_only_ids),
            seeded: batch
                .merge_ops
                .iter()
                // A written value stands on the field its initializer seeds, as an edit made after
                // the insert would.
                .filter(|op| !matches!(op.operation, crate::types::MergeOperation::Value { .. }))
                .map(|op| {
                    (
                        op.row.table.as_str(),
                        op.row.document_id.as_str(),
                        op.field.as_str(),
                    )
                })
                .collect(),
            writes: batch
                .doc_writes
                .iter()
                .rev()
                .map(|write| ((write.table.as_str(), write.id.as_str()), write))
                .collect(),
            plans: batch
                .merge_seeds
                .iter()
                .rev()
                .map(|seed| {
                    (
                        (
                            seed.row.table.as_str(),
                            seed.row.document_id.as_str(),
                            seed.field.as_str(),
                        ),
                        seed.plan.as_slice(),
                    )
                })
                .collect(),
        }
    }

    pub(super) fn fresh(&self, table: &str, id: &str) -> bool {
        self.fresh.contains(&(table, id))
    }

    pub(super) fn data_only(&self, table: &str, id: &str) -> bool {
        self.data_only.contains(&(table, id))
    }

    pub(super) fn seeded(&self, table: &str, id: &str, field: &str) -> bool {
        self.seeded.contains(&(table, id, field))
    }

    pub(super) fn write(&self, table: &str, id: &str) -> Option<&'a DocWrite> {
        self.writes.get(&(table, id)).copied()
    }

    pub(super) fn plan(&self, table: &str, id: &str, field: &str) -> Option<&'a [u8]> {
        self.plans.get(&(table, id, field)).copied()
    }
}
