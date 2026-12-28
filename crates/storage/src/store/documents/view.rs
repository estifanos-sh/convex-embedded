use value::{DocId, TableId};

use crate::objects::Objects;
use crate::store::documents::doc_bounds;
use crate::store::receivers::scoped;
use crate::store::{Page, ReadSpec, StorageError};
use crate::surface::{Keyed, Span};
use crate::types::ColValue;

scoped! { Documents }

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
pub struct Returned {
    pub page: Page,
    pub unnamed: Vec<String>,
}

impl Documents<'_> {
    /// docs/spec/fields/disclosure.yaml, Manifest
    pub fn returned(
        &self,
        table: &str,
        ids: &[String],
        keys: &[String],
    ) -> Result<Returned, StorageError> {
        self.store.snapshot(|txn| {
            Ok(Returned {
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

    pub fn row(&self, doc: DocId) -> Result<Option<(Vec<u8>, usize)>, StorageError> {
        self.store.snapshot(|txn| {
            txn.doc_names(doc)
                .and_then(|(table, id)| txn.doc_row(&table, &id))
        })
    }

    pub fn image(&self, doc: DocId) -> Result<Option<value::Value>, StorageError> {
        self.store.snapshot(|txn| {
            txn.doc_names(doc)
                .and_then(|(table, id)| txn.doc_image(&table, &id))
        })
    }

    pub fn count(&self, table: TableId) -> Result<i64, StorageError> {
        self.store.read(|txn| {
            let runtime = txn
                .table_name(table)
                .and_then(|table| txn.store().runtime(&table))?;
            #[expect(
                clippy::redundant_closure_for_method_calls,
                reason = "the method's receiver lifetimes are not general enough for a path"
            )]
            let held = txn.documents(&runtime, |documents| documents.count())?;
            Ok(i64::try_from(held).unwrap_or(i64::MAX))
        })
    }

    pub fn bounds(
        &self,
        table: TableId,
        order: Keyed,
        span: &Span<'_>,
    ) -> Result<(Vec<u8>, Vec<u8>), StorageError> {
        self.store.read(|txn| {
            let table = txn.table_name(table)?;
            doc_bounds(&*txn.store().runtime(&table)?, order, span)
        })
    }

    pub fn page(&self, spec: &ReadSpec) -> Result<(Objects, Option<Vec<ColValue>>), StorageError> {
        self.store.read(|txn| txn.read_page(spec))
    }

    pub fn plan(
        &self,
        plan: &crate::types::Plan,
    ) -> Result<crate::types::PlanAnswer, StorageError> {
        self.store.read(|txn| {
            let mut answer = txn.plan_read(plan)?;
            answer.unnamed = txn.unnamed();
            Ok(answer)
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    pub fn system(
        &self,
        system: crate::store::system::System,
        plan: &crate::types::Plan,
        staged: &dyn crate::store::system::Staged,
    ) -> Result<crate::types::PlanAnswer, StorageError> {
        self.store.read(|txn| txn.system_read(system, plan, staged))
    }

    pub fn search(
        &self,
        spec: &crate::types::SearchSpec,
        rows: usize,
    ) -> Result<crate::types::SearchRanked, StorageError> {
        self.store.read(|txn| txn.search_read(spec, rows))
    }

    pub fn vector(
        &self,
        spec: &crate::types::VectorSpec,
    ) -> Result<Vec<crate::types::VectorHit>, StorageError> {
        self.store.read(|txn| txn.vector_search(spec))
    }

    pub fn names(&self, shape: u32) -> Result<std::sync::Arc<[String]>, StorageError> {
        self.store.shape_names(shape)
    }
}
