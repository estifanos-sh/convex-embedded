use super::{scoped, subviews};
use crate::store::{
    millis, CommitOptions, CommitResult, CountSpec, Ident, Page, Projection, ReadSpec,
    StorageError, WriteBatch,
};

scoped! {
    Doc,
    Version,
    DocPage,
    Keys,
    Count,
    LocalFields,
}

subviews!(Doc {
    version: Version,
    page: DocPage,
    keys: Keys,
    count: Count,
    local_fields: LocalFields,
});

impl Doc<'_> {
    pub fn commit(
        &self,
        batch: WriteBatch,
        options: &CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        self.store.read(|txn| {
            let mut result = txn.atomic(|| txn.commit_batch(batch, options))?;
            result.wal_checkpoint_due = txn.wal_checkpoint_due()?;
            Ok(result)
        })
    }

    pub fn read(&self, table: &str, id: &str) -> Result<Option<String>, StorageError> {
        self.store
            .read(|txn| txn.doc_read_fields(table, id, None, crate::store::dirty::Reader::Caller))
    }

    /// Reads one document, materialising only the merge `fields` the caller discloses (`None` keeps
    /// every declared field). Undisclosed fields are still hidden from results by the read guard.
    pub fn read_fields(
        &self,
        table: &str,
        id: &str,
        fields: Option<&[String]>,
    ) -> Result<Option<String>, StorageError> {
        self.store
            .read(|txn| txn.doc_read_fields(table, id, fields, crate::store::dirty::Reader::Caller))
    }
}

impl Version<'_> {
    pub fn read(&self, table: &str, id: &str) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            Ok(txn.remote_doc_read(table, id)?.and_then(|state| {
                state
                    .logical_clock
                    .is_finite()
                    .then_some(millis(state.logical_clock))
            }))
        })
    }
}

impl DocPage<'_> {
    pub fn read(&self, spec: &ReadSpec) -> Result<Page, StorageError> {
        self.store.read(|txn| txn.read_page(spec, Projection::Docs))
    }
}

impl Keys<'_> {
    pub fn read(&self, spec: &ReadSpec) -> Result<Page, StorageError> {
        self.store.read(|txn| txn.read_page(spec, Projection::Keys))
    }
}

impl Count<'_> {
    pub fn read(&self, spec: &CountSpec) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| {
            let runtime = txn.store().runtime(&spec.table)?;
            let bounds = spec.bounds.as_deref().unwrap_or(&[]);
            let (mut scan, filter) =
                crate::store::documents::doc_scan(&runtime, spec.index.as_deref(), bounds, false)?;
            if scan.path == crate::keyspace::documents::Path::Rows && bounds.is_empty() {
                scan.path = crate::keyspace::documents::Path::Ids;
            }
            let hits = crate::store::documents::doc_scan_run(
                txn,
                &runtime,
                scan,
                filter.as_deref(),
                usize::MAX,
                false,
            )?;
            Ok(Some(i64::try_from(hits.len()).unwrap_or(i64::MAX)))
        })
    }
}

impl LocalFields<'_> {
    pub fn read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<serde_json::Map<String, serde_json::Value>, StorageError> {
        self.store.read(|txn| txn.local_fields_read(table, id))
    }
}
