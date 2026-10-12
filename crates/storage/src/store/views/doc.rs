use super::{scoped, subviews};
use crate::store::{
    millis, CommitOptions, CommitResult, CountSpec, Ident, Page, ReadSpec, StorageError, Txn,
    WriteBatch,
};
use crate::{DocAnswer, DocRead, FieldAt};

scoped! {
    Doc,
    Version,
    DocPage,
    DocPlan,
    Count,
    Search,
}

subviews!(Doc {
    version: Version,
    page: DocPage,
    plan: DocPlan,
    count: Count,
    search: Search,
});

impl Doc<'_> {
    /// Bytes one bounded step of store work moves, which a reader of many rows pages its reads
    /// by: what one maintenance step of the engine does.
    pub fn step(&self) -> usize {
        self.store.read(|txn| txn.driver.step_bytes())
    }

    pub fn commit(
        &self,
        batch: WriteBatch,
        options: CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        self.store.read(|txn| {
            let mut result = txn.atomic(|| txn.commit_batch(batch, options))?;
            result.maintenance = txn.maintenance_owed();
            Ok(result)
        })
    }

    /// Reads the documents of `table` that `ids` names, in that order, from one snapshot,
    /// materialising only the merge `fields` the caller discloses (`None` keeps every declared
    /// field); an id no row holds is left out. Undisclosed fields are still hidden from results
    /// by the read guard.
    pub fn read(
        &self,
        table: &str,
        ids: &[String],
        fields: Option<&[String]>,
    ) -> Result<Page, StorageError> {
        self.store
            .snapshot(|txn| txn.doc_rows_by_id(table, ids, fields))
    }

    /// The rows of `table` that `rows` names by id and creation time, in that order, with the merge
    /// `fields` rendered: what a query's handler builds on its first read of a field of a page.
    pub fn rows(
        &self,
        table: &str,
        rows: &[(String, f64)],
        fields: &[String],
    ) -> Result<Page, StorageError> {
        self.store.snapshot(|txn| txn.doc_rows(table, rows, fields))
    }

    /// The names of the shape a page named by `shape`, in the order its rows hold them.
    pub fn names(&self, shape: u32) -> Result<Vec<String>, StorageError> {
        self.store.shape_names(shape)
    }

    /// Which of `fields` of the row the store holds a manifest of, from one snapshot.
    pub fn held(
        &self,
        table: &str,
        id: &str,
        fields: Vec<String>,
    ) -> Result<Vec<String>, StorageError> {
        self.store.snapshot(|txn| {
            let mut held = Vec::with_capacity(fields.len());
            for field in fields {
                if txn
                    .merge_manifest_read(&FieldAt::new(table, id, &field))?
                    .is_some()
                {
                    held.push(field);
                }
            }
            Ok(held)
        })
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
                        DocRead::Page(spec) => txn.read_page(spec).map(DocAnswer::Page),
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
        self.store.read(|txn| txn.read_page(spec))
    }
}

impl DocPlan<'_> {
    pub fn read(
        &self,
        plan: &crate::types::Plan,
    ) -> Result<crate::types::PlanAnswer, StorageError> {
        self.store.read(|txn| txn.plan_read(plan))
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
            Ok(Some(i64::try_from(hits.hits.len()).unwrap_or(i64::MAX)))
        })
    }
}

impl Search<'_> {
    pub fn read(
        &self,
        spec: &crate::types::SearchSpec,
        rows: usize,
        merge: Option<&[String]>,
    ) -> Result<crate::types::SearchRanked, StorageError> {
        self.store.read(|txn| txn.search_read(spec, rows, merge))
    }

    /// The stored rows of `table` that `rows` names by id and creation time, in that order, read
    /// only while the store stands at `version`, the state a ranking read: `None` once a commit
    /// has moved it.
    pub fn rows(
        &self,
        table: &str,
        rows: &[(String, f64)],
        version: i64,
        merge: Option<&[String]>,
    ) -> Result<Option<Page>, StorageError> {
        self.store
            .read(|txn| txn.search_rows(table, rows, version, merge))
    }
}
