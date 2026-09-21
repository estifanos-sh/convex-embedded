use super::Scope;
use super::{scoped, subviews};
use crate::sql;
use crate::store::{
    millis, text_value, CommitOptions, CommitResult, CountSpec, Ident, Page, Projection, ReadSpec,
    StorageError, WriteBatch,
};

scoped! {
    Doc,
    #[cfg(any(test, feature = "testkit"))] Data,
    Version,
    DocPage,
    Keys,
    Count,
    LocalFields,
}

subviews!(Doc {
    #[cfg(any(test, feature = "testkit"))]
    data: Data,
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
        self.scope.run(|txn| {
            let mut result = txn.atomic(|| txn.commit_batch(batch, options))?;
            result.wal_checkpoint_due = txn.wal_checkpoint_due()?;
            Ok(result)
        })
    }

    pub fn read(&self, table: &str, id: &str) -> Result<Option<String>, StorageError> {
        self.scope.run(|txn| txn.doc_read_fields(table, id, None))
    }

    /// Reads one document, materialising only the merge `fields` the caller discloses (`None` keeps
    /// every declared field). Undisclosed fields are still hidden from results by the read guard.
    pub fn read_fields(
        &self,
        table: &str,
        id: &str,
        fields: Option<&[String]>,
    ) -> Result<Option<String>, StorageError> {
        self.scope.run(|txn| txn.doc_read_fields(table, id, fields))
    }
}

#[cfg(any(test, feature = "testkit"))]
impl Data<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub fn read(&self, table: &str, id: &str) -> Result<Option<String>, StorageError> {
        self.scope.run(|txn| txn.doc_data_read(table, id))
    }
}

impl Version<'_> {
    pub fn read(&self, table: &str, id: &str) -> Result<Option<i64>, StorageError> {
        self.scope.run(|txn| {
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
        self.scope.run(|txn| txn.read_page(spec, Projection::Docs))
    }
}

impl Keys<'_> {
    pub fn read(&self, spec: &ReadSpec) -> Result<Page, StorageError> {
        self.scope.run(|txn| txn.read_page(spec, Projection::Keys))
    }
}

impl Count<'_> {
    pub fn read(&self, spec: &CountSpec) -> Result<Option<i64>, StorageError> {
        self.scope.run(|txn| {
            let table = txn.store().def(&spec.table)?;
            let plan = txn.store().plan(sql::documents::read_count_key(spec), || {
                sql::documents::compile_count(spec, &table)
            })?;
            let mut params = vec![text_value(txn.identity_key)];
            params.extend(sql::documents::read_count_params(spec, &table)?);
            let n = txn.driver.run_row(&plan.sql, params, |row| row.int(0))?;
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
        self.scope.run(|txn| txn.local_fields_read(table, id))
    }
}
