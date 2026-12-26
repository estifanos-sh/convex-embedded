use crate::objects::Objects;
use crate::store::receivers::{scoped, subviews};
use crate::store::{Page, ReadSpec, StorageError};
use crate::types::ColValue;

scoped! {
    Doc,
    DocPage,
    DocPlan,
    Count,
    Search,
    Vector,
}

subviews!(Doc {
    page: DocPage,
    plan: DocPlan,
    count: Count,
    search: Search,
    vector: Vector,
});

pub enum Built {
    Held(value::Value),
    Absent,
    Unheld,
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

    pub fn row(&self, table: &str, id: &str) -> Result<Option<(Vec<u8>, usize)>, StorageError> {
        self.store.snapshot(|txn| txn.doc_row(table, id))
    }

    pub fn image(&self, table: &str, id: &str) -> Result<Option<value::Value>, StorageError> {
        self.store.snapshot(|txn| txn.doc_image(table, id))
    }

    pub fn names(&self, shape: u32) -> Result<std::sync::Arc<[String]>, StorageError> {
        self.store.shape_names(shape)
    }
}

impl DocPage<'_> {
    pub fn read(&self, spec: &ReadSpec) -> Result<(Objects, Option<Vec<ColValue>>), StorageError> {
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
    ) -> Result<crate::types::SearchRanked, StorageError> {
        self.store.read(|txn| txn.search_read(spec, rows))
    }
}

impl Vector<'_> {
    pub fn search(
        &self,
        spec: &crate::types::VectorSpec,
    ) -> Result<Vec<crate::types::VectorHit>, StorageError> {
        self.store.read(|txn| txn.vector_search(spec))
    }
}
