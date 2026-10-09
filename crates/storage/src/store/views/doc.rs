use super::{scoped, subviews};
use crate::store::{
    millis, CommitOptions, CommitResult, CountSpec, Ident, Page, Projection, ReadSpec,
    StorageError, Txn, WriteBatch,
};
use crate::{DocAnswer, DocRead, Row};

scoped! {
    Doc,
    Version,
    DocPage,
    Keys,
    Count,
    Search,
}

subviews!(Doc {
    version: Version,
    page: DocPage,
    keys: Keys,
    count: Count,
    search: Search,
});

impl Doc<'_> {
    pub fn commit(
        &self,
        batch: WriteBatch,
        options: &CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        self.store.read(|txn| {
            let mut result = txn.atomic(|| txn.commit_batch(batch, options))?;
            result.maintenance = txn.maintenance_wake()?;
            Ok(result)
        })
    }

    pub fn read(&self, table: &str, id: &str) -> Result<Option<Row>, StorageError> {
        self.store.read(|txn| txn.doc_row(table, id, None))
    }

    /// Reads one document, materialising only the merge `fields` the caller discloses (`None` keeps
    /// every declared field). Undisclosed fields are still hidden from results by the read guard.
    pub fn read_fields(
        &self,
        table: &str,
        id: &str,
        fields: Option<&[String]>,
    ) -> Result<Option<Row>, StorageError> {
        self.store.read(|txn| txn.doc_row(table, id, fields))
    }

    /// Reads the rows a search ranked, by id and creation time, in that order: one batched read
    /// for a page of ranked results, with the merge `fields` the caller discloses.
    pub fn read_rows(
        &self,
        table: &str,
        rows: &[(String, f64)],
        fields: Option<&[String]>,
    ) -> Result<Page, StorageError> {
        self.store.read(|txn| txn.rows_read(table, rows, fields))
    }

    /// Answers every read in order from one snapshot; each read fails on its own.
    pub fn read_batch(
        &self,
        reads: &[DocRead],
    ) -> Result<Vec<Result<DocAnswer, StorageError>>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                Ok(reads
                    .iter()
                    .map(|read| match read {
                        DocRead::Doc { table, id, fields } => txn
                            .doc_row(table, id, fields.as_deref())
                            .map(DocAnswer::Doc),
                        DocRead::Page(spec) => {
                            txn.read_page(spec, Projection::Docs).map(DocAnswer::Page)
                        }
                        DocRead::Version { table, id } => {
                            version(txn, table, id).map(DocAnswer::Version)
                        }
                    })
                    .collect())
            })
        })
    }
}

fn version(txn: &Txn<'_>, table: &str, id: &str) -> Result<Option<i64>, StorageError> {
    Ident::decode(table)?;
    Ok(txn.remote_doc_read(table, id)?.and_then(|state| {
        state
            .logical_clock
            .is_finite()
            .then_some(millis(state.logical_clock))
    }))
}

impl Version<'_> {
    pub fn read(&self, table: &str, id: &str) -> Result<Option<i64>, StorageError> {
        self.store.read(|txn| version(txn, table, id))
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
            let (scan, filter) =
                crate::store::documents::doc_scan(&runtime, spec.index.as_deref(), bounds, false)?;
            let hits = crate::store::documents::doc_scan_run(
                txn,
                &runtime,
                scan,
                filter.as_deref(),
                usize::MAX,
                0,
            )?;
            Ok(Some(i64::try_from(hits.len()).unwrap_or(i64::MAX)))
        })
    }
}

impl Search<'_> {
    pub fn read(
        &self,
        spec: &crate::types::SearchSpec,
    ) -> Result<crate::types::SearchRanked, StorageError> {
        self.store.read(|txn| txn.search_read(spec))
    }
}
