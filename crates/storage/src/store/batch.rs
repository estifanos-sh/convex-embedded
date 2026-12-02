use super::{FxHashSet, WriteBatch};

/// A batch's fresh and data-only rows, each built once per commit so a lookup costs one probe, not
/// a scan of the batch.
pub(super) struct BatchRows<'a> {
    fresh: FxHashSet<(&'a str, &'a str)>,
    data_only: FxHashSet<(&'a str, &'a str)>,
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
        }
    }

    pub(super) fn fresh(&self, table: &str, id: &str) -> bool {
        #[cfg(feature = "counters")]
        crate::COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.fresh.contains(&(table, id))
    }

    pub(super) fn data_only(&self, table: &str, id: &str) -> bool {
        self.data_only.contains(&(table, id))
    }
}
