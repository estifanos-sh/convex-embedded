use super::{FxHashMap, FxHashSet, WriteBatch};
use crate::types::DocWrite;

/// A batch's fresh, data-only and seeded rows, its first write of each row and its first seed
/// plan of each field, each built once per commit so a lookup costs one probe, not a scan of the
/// batch.
pub(super) struct BatchRows<'a> {
    fresh: FxHashSet<(&'a str, &'a str)>,
    data_only: FxHashSet<(&'a str, &'a str)>,
    writes: FxHashMap<(&'a str, &'a str), &'a DocWrite>,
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
            writes: batch
                .doc_writes
                .iter()
                .rev()
                .map(|write| ((write.table.as_str(), write.id.as_str()), write))
                .collect(),
        }
    }

    pub(super) fn fresh(&self, table: &str, id: &str) -> bool {
        self.fresh.contains(&(table, id))
    }

    pub(super) fn data_only(&self, table: &str, id: &str) -> bool {
        self.data_only.contains(&(table, id))
    }

    pub(super) fn write(&self, table: &str, id: &str) -> Option<&'a DocWrite> {
        self.writes.get(&(table, id)).copied()
    }
}
