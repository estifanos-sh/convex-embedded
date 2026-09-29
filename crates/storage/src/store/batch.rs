use super::{FxHashSet, WriteBatch};

/// A batch's fresh, data-only and seeded rows, each set built once per commit so a row's lookup
/// costs one probe, not a scan of the batch.
pub(super) struct BatchRows<'a> {
    fresh: FxHashSet<(&'a str, &'a str)>,
    data_only: FxHashSet<(&'a str, &'a str)>,
    seeded: FxHashSet<(&'a str, &'a str, &'a str)>,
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
                // A plan stands on the field its initializer seeds, as an edit made after the
                // insert would.
                .filter(|op| !matches!(op.operation, crate::types::MergeOperation::Plan { .. }))
                .map(|op| {
                    (
                        op.row.table.as_str(),
                        op.row.document_id.as_str(),
                        op.field.as_str(),
                    )
                })
                .collect(),
        }
    }

    /// Rows the sets hold: the work building them cost.
    pub(super) fn len(&self) -> usize {
        self.fresh.len() + self.data_only.len() + self.seeded.len()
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
}
