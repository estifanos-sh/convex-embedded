use super::{scoped, subviews};
use crate::sql;
use crate::store::{
    millis, text_value, CommitOptions, CommitResult, CountSpec, Ident, Page, Projection, ReadSpec,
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
            let table = txn.store().def(&spec.table)?;
            let plan = txn.store().plan(sql::documents::read_count_key(spec), || {
                sql::documents::compile_count(spec, &table)
            })?;
            let mut params = vec![text_value(txn.identity_key)];
            params.extend(sql::documents::read_count_params(spec, &table)?);
            let n = txn.driver.run_row(&plan.query, params, |row| row.int(0))?;
            Ok(Some(n.unwrap_or(0)))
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
