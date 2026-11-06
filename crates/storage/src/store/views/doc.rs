use super::{scoped, subviews};
use crate::store::{Page, ReadSpec, StorageError};

scoped! {
    Doc,
    DocPage,
    DocPlan,
    Count,
    Search,
}

subviews!(Doc {
    page: DocPage,
    plan: DocPlan,
    count: Count,
    search: Search,
});

/// One row's key as a handler's first read of it builds it.
pub enum Built {
    Held(value::Value),
    Absent,
    /// A field under it the device does not hold, in a row the handler did not read.
    Pending,
}

/// docs/spec/storage/ids.md, Unnamed
pub struct Builds {
    pub built: Vec<Built>,
    pub unnamed: Vec<String>,
}

/// docs/spec/storage/ids.md, Unnamed
pub struct Documents {
    pub page: Page,
    pub unnamed: Vec<String>,
}

impl Doc<'_> {
    /// Reads the documents of `table` that `ids` names, in that order, from one snapshot,
    /// materialising only the merge `fields` the caller discloses (`None` keeps every declared
    /// field); an id no row holds is left out. Undisclosed fields are still hidden from results
    /// by the read guard.
    pub fn read(
        &self,
        table: &str,
        ids: &[String],
        fields: Option<&[String]>,
        early: bool,
    ) -> Result<Documents, StorageError> {
        self.store.snapshot(|txn| {
            Ok(Documents {
                page: txn.doc_rows_by_id(table, ids, fields, early)?,
                unnamed: txn.unnamed(),
            })
        })
    }

    /// The documents of `table` that `ids` names, in that order, as a result the deployment
    /// returned holds them, each with the merge fields under its top-level `keys` rendered (every
    /// one when `keys` is empty); an id no row holds is left out.
    /// docs/spec/fields/disclosure.yaml, Manifest
    pub fn returned(
        &self,
        table: &str,
        ids: &[String],
        keys: &[String],
    ) -> Result<Documents, StorageError> {
        self.store.snapshot(|txn| {
            Ok(Documents {
                page: txn.doc_rows_returned(table, ids, keys)?,
                unnamed: txn.unnamed(),
            })
        })
    }

    /// The value of the top-level key `root` of each row `rows` names by id and creation time,
    /// in that order, with the merge `fields` under it rendered: what a query's handler builds on
    /// its first read of the key. The row `read` names is the one the handler read: a field it
    /// lacks refuses the read; another row's leaves that row `Pending`.
    pub fn built(
        &self,
        table: &str,
        rows: &[(String, f64)],
        read: Option<&str>,
        root: &str,
        fields: &[String],
    ) -> Result<Builds, StorageError> {
        self.store.snapshot(|txn| {
            Ok(Builds {
                built: txn.doc_built(table, rows, read, root, fields)?,
                unnamed: txn.unnamed(),
            })
        })
    }

    /// The plain fields of the document `id` of `table`, its id and creation time among them;
    /// `None` when the table holds no such row.
    pub fn image(&self, table: &str, id: &str) -> Result<Option<value::Value>, StorageError> {
        self.store.snapshot(|txn| txn.doc_image(table, id))
    }

    /// The names of the shape a page named by `shape`, in the order its rows hold them.
    pub fn names(&self, shape: u32) -> Result<std::sync::Arc<[String]>, StorageError> {
        self.store.shape_names(shape)
    }

    /// Whether the store holds a manifest of each of `fields` of each row `ids` names, row by row
    /// in their order, from one snapshot.
    pub fn held(
        &self,
        table: &str,
        ids: &[String],
        fields: &[String],
    ) -> Result<Vec<bool>, StorageError> {
        self.store
            .snapshot(|txn| txn.fields_held_many(table, ids, fields))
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
        self.store.read(|txn| {
            let mut answer = txn.plan_read(plan)?;
            answer.unnamed = txn.unnamed();
            Ok(answer)
        })
    }
}

impl Count<'_> {
    /// The rows `table` holds, from its counter.
    pub fn read(&self, table: &str) -> Result<i64, StorageError> {
        self.store.read(|txn| {
            let runtime = txn.store().runtime(table)?;
            #[expect(
                clippy::redundant_closure_for_method_calls,
                reason = "the method's receiver lifetimes are not general enough for a path"
            )]
            let held = txn.documents(&runtime, |documents| documents.count())?;
            Ok(i64::try_from(held).unwrap_or(i64::MAX))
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
}
