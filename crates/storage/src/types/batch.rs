//! docs/spec/storage/layout.md, Documents

use std::borrow::Cow;
use std::sync::Arc;

use value::{Entries, Value};

use super::{BoundIds, IdMap, JobCompletion, ScheduledJob, TableDef};
use crate::StorageError;
use crate::keyspace::documents::{Doc, Image, Put, PutIds};

#[derive(Debug, Clone)]
pub struct DocWrite<'a> {
    pub table: String,
    pub id: String,
    pub data: Cow<'a, [u8]>,
    pub creation_time: f64,
    pub insert: bool,
}

#[derive(Debug, Clone)]
pub struct DeleteIn {
    pub table: String,
    pub id: String,
}

#[derive(Debug, Clone, Default)]
pub struct WriteBatch<'a> {
    pub doc_writes: Vec<DocWrite<'a>>,
    pub deletes: Vec<DeleteIn>,
    pub field_writes: Vec<FieldWrite>,
    pub fresh_ids: Vec<RowKey>,
    /// docs/spec/storage/layout.md, Documents
    pub(crate) data_only: Vec<(RowKey, Arc<Doc>)>,
    pub id_mappings: Vec<IdMap>,
    pub schedules: Vec<ScheduledJob>,
    pub completes: Option<JobCompletion>,
    pub cancels: Vec<JobCompletion>,
    pub file_deletes: Vec<String>,
    pub commit_ts_doc_writes: Vec<usize>,
    pub(crate) bound: BoundIds,
}

impl DocWrite<'_> {
    pub(crate) fn put<'a>(&'a self, binding: &'a PutIds<'a>) -> Put<'a> {
        Put {
            data: &self.data,
            creation_time: self.creation_time,
            binding,
        }
    }

    pub(crate) fn image<'a>(&'a self, binding: &'a PutIds<'a>) -> Image<'a> {
        let image = if self.insert { Image::Born } else { Image::Put };
        image(self.put(binding))
    }

    /// docs/spec/principles.yaml, Cost
    pub(crate) fn encoded(
        table: &TableDef,
        local_id: &str,
        row: Cow<'_, [u8]>,
        now_ms: i64,
    ) -> Result<Self, StorageError> {
        let (mut created, mut system) = (None, false);
        for (name, value) in Entries::new(&row).map_err(unbatched)? {
            system |= name == "_creationTime" || name == "_id";
            if name == "_creationTime"
                && let Ok(Value::Float64(time)) = Value::decode(value)
            {
                created = Some(time);
            }
        }
        let data = if system {
            Entries::patched(&row, &mut [("_creationTime", None), ("_id", None)])
                .map_err(unbatched)?
        } else {
            row.into_owned()
        };
        Ok(Self {
            creation_time: created.unwrap_or_else(|| crate::clock::float(now_ms)),
            data: Cow::Owned(data),
            id: local_id.to_owned(),
            table: table.name.clone(),
            insert: false,
        })
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unbatched(refusal: value::Refusal) -> StorageError {
    StorageError::undecoded("a batch's document", refusal.to_string())
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldWrite {
    pub row: RowKey,
    pub field: String,
    pub value: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowChangeOp {
    Write,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RowKey {
    pub table: String,
    pub document_id: String,
}

impl super::push::Image {
    #[must_use]
    pub fn row(&self) -> (&str, &str) {
        match self {
            Self::Value { table, row_id, .. } | Self::Deleted { table, row_id } => (table, row_id),
        }
    }
}

impl super::push::ImageView<'_> {
    #[must_use]
    pub fn row(&self) -> (&str, &str) {
        match self {
            Self::Value { table, row_id, .. } | Self::Deleted { table, row_id } => (table, row_id),
        }
    }
}
