use super::{FxHashMap, FxHashSet, WriteBatch};
use crate::keyspace::documents::Doc;

pub(super) struct BatchRows<'a> {
    fresh: FxHashSet<(&'a str, &'a str)>,
    data_only: FxHashMap<(&'a str, &'a str), &'a Doc>,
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
            data_only: batch
                .data_only
                .iter()
                .map(|(row, stored)| ((row.table.as_str(), row.document_id.as_str()), &**stored))
                .collect(),
        }
    }

    pub(super) fn fresh(&self, table: &str, id: &str) -> bool {
        #[cfg(feature = "counters")]
        crate::COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.fresh.contains(&(table, id))
    }

    /// docs/spec/storage/layout.md, Documents
    pub(super) fn data_only(&self, table: &str, id: &str) -> Option<&'a Doc> {
        self.data_only.get(&(table, id)).copied()
    }
}
