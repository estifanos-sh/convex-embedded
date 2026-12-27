//! docs/spec/runtime/calls.yaml, Answered

use storage::StorageError;

use crate::{
    Encoded, Failure, FileMetadata, Handler, IdMap, IdentityState, PendingUpload, ReadAnswer,
    ReadSpec, ScheduledJob, Schema, Walk,
};

impl From<StorageError> for Failure {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn from(error: StorageError) -> Self {
        let convex = matches!(error, StorageError::Convex(_) | StorageError::Exceeded(_));
        Self {
            refusal: error.refusal().map(str::to_owned),
            name: convex.then(|| "Error".to_owned()),
            ..Self::coded(error.code(), error.message())
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn invalid(what: &str) -> Failure {
    StorageError::InvalidArgument(format!("invalid {what}")).into()
}

impl TryFrom<ReadSpec> for storage::ReadSpec {
    type Error = Failure;

    fn try_from(spec: ReadSpec) -> Result<Self, Failure> {
        Ok(Self {
            table: spec.table,
            index: spec.index,
            bounds: spec.bounds,
            order: spec.order,
            page_size: spec
                .page_size
                .map(|size| usize::try_from(size).map_err(|_| invalid("page size")))
                .transpose()?,
            resume_after_key: spec.resume_after_key,
        })
    }
}

impl TryFrom<IdMap> for storage::IdMap {
    type Error = Failure;

    fn try_from(mapping: IdMap) -> Result<Self, Failure> {
        Ok(Self {
            mapping: storage::IdMappingContent::decode(mapping.state.text(), mapping.convex_id)
                .ok_or_else(|| {
                    invalid(&format!(
                        "id mapping content for state {}",
                        mapping.state.text()
                    ))
                })?,
            table: mapping.table,
            local_id: mapping.local_id,
            created_time: mapping.created_time,
            updated_time: mapping.updated_time,
        })
    }
}

impl From<storage::IdMap> for IdMap {
    fn from(mapping: storage::IdMap) -> Self {
        let convex_id = mapping.convex_id().map(str::to_owned);
        let state = match mapping.mapping.as_str() {
            "local" => crate::IdState::Local,
            "mapped" | "placed" => crate::IdState::Mapped,
            _ => crate::IdState::Deleted,
        };
        Self {
            table: mapping.table,
            local_id: mapping.local_id,
            convex_id,
            state,
            created_time: mapping.created_time,
            updated_time: mapping.updated_time,
        }
    }
}

impl TryFrom<ScheduledJob> for storage::ScheduledJob {
    type Error = Failure;

    fn try_from(job: ScheduledJob) -> Result<Self, Failure> {
        Ok(Self {
            state: storage::ScheduledState::decode(job.state.text())
                .ok_or_else(|| invalid(&format!("scheduled job state: {}", job.state.text())))?,
            kind: job.kind,
            job_id: job.job_id,
            name: job.name,
            args: job.args,
            due_time: job.due_time,
            created_time: job.created_time,
            updated_time: job.updated_time,
            error: job.error,
            call: None,
        })
    }
}

impl Walk {
    /// docs/spec/runtime/calls.yaml, Answered
    #[must_use]
    pub fn storage(&self) -> storage::Walk<'_> {
        storage::Walk {
            created: self.created,
            order: self.order,
            time: self.time,
            id: self.id.as_deref(),
            inclusive: false,
            limit: self.limit as usize,
        }
    }
}

impl TryFrom<storage::ScheduledJob> for ScheduledJob {
    type Error = Failure;

    fn try_from(job: storage::ScheduledJob) -> Result<Self, Failure> {
        let state = match job.state.as_str() {
            "pending" => crate::ScheduledState::Pending,
            "inProgress" => crate::ScheduledState::InProgress,
            "complete" => crate::ScheduledState::Complete,
            "canceled" => crate::ScheduledState::Canceled,
            _ => crate::ScheduledState::Failed,
        };
        Ok(Self {
            job_id: job.job_id,
            kind: job.kind,
            name: job.name,
            args: job.args,
            due_time: job.due_time,
            state,
            created_time: job.created_time,
            updated_time: job.updated_time,
            error: job.error,
        })
    }
}

impl TryFrom<Schema> for storage::StoreSchema {
    type Error = Failure;

    fn try_from(schema: Schema) -> Result<Self, Failure> {
        let mut tables = Vec::with_capacity(schema.tables.len());
        for table in schema.tables {
            let searched = table.search_indexes.unwrap_or_default();
            let mut indexes = Vec::with_capacity(table.indexes.len());
            let mut search_indexes = Vec::new();
            for index in table.indexes {
                if searched.contains(&index.name) {
                    search_indexes.push(index);
                } else {
                    indexes.push(index);
                }
            }
            let merge_fields = table
                .merge_fields
                .unwrap_or_default()
                .into_iter()
                .map(merge_def)
                .collect();
            let (staged, vector_indexes): (Vec<_>, Vec<_>) = table
                .vector_indexes
                .unwrap_or_default()
                .into_iter()
                .partition(|index| index.staged);
            let vector_indexes = vector_indexes
                .into_iter()
                .map(|index| storage::VectorIndexDef {
                    name: index.name,
                    field: index.field,
                    dimensions: index.dimensions as usize,
                    filters: index.filters,
                })
                .collect();
            let staged_vectors = staged.into_iter().map(|index| index.name).collect();
            tables.push(std::sync::Arc::new(storage::TableDef {
                search_indexes,
                vector_indexes,
                staged_vectors,
                scope: table.scope,
                name: table.name,
                placement: table.placement,
                merge_fields,
                document: table.document,
                indexes,
            }));
        }
        Ok(Self {
            hash: schema.hash,
            tables,
        })
    }
}

fn merge_def(field: crate::MergeFieldDef) -> storage::MergeFieldDef {
    match field {
        crate::MergeFieldDef::Text { field, optional } => {
            merge_field(field, storage::MergeFieldKind::Text, optional)
        }
        crate::MergeFieldDef::Rich { field, optional } => {
            merge_field(field, storage::MergeFieldKind::Rich, optional)
        }
        crate::MergeFieldDef::Count { field, optional } => {
            merge_field(field, storage::MergeFieldKind::Count, optional)
        }
        crate::MergeFieldDef::Object {
            field,
            optional,
            validator,
            shape,
        } => shaped(
            field,
            storage::MergeFieldKind::Object,
            optional,
            validator,
            shape,
        ),
        crate::MergeFieldDef::List {
            field,
            optional,
            validator,
            shape,
        } => shaped(
            field,
            storage::MergeFieldKind::List,
            optional,
            validator,
            shape,
        ),
        crate::MergeFieldDef::Tree {
            field,
            optional,
            validator,
            shape,
        } => shaped(
            field,
            storage::MergeFieldKind::Tree,
            optional,
            validator,
            shape,
        ),
        crate::MergeFieldDef::Set {
            field,
            optional,
            member,
        } => storage::MergeFieldDef {
            member: Some(member),
            ..merge_field(field, storage::MergeFieldKind::Set, optional)
        },
    }
}

fn merge_field(
    field: String,
    kind: storage::MergeFieldKind,
    optional: bool,
) -> storage::MergeFieldDef {
    storage::MergeFieldDef {
        field,
        kind,
        optional,
        validator: None,
        member: None,
        shape: None,
    }
}

fn shaped(
    field: String,
    kind: storage::MergeFieldKind,
    optional: bool,
    validator: value::Encoded,
    shape: value::Encoded,
) -> storage::MergeFieldDef {
    storage::MergeFieldDef {
        validator: Some(validator),
        shape: Some(shape),
        ..merge_field(field, kind, optional)
    }
}

impl From<storage::FileMetadata> for FileMetadata {
    fn from(metadata: storage::FileMetadata) -> Self {
        Self {
            storage_id: metadata.storage_id,
            sha256: metadata.sha256,
            size: metadata.size,
            content_type: metadata.content_type,
            created_time: metadata.created_time,
            updated_time: metadata.updated_time,
        }
    }
}

impl Handler for storage::Step<'_> {
    fn identity_read(&self) -> Result<IdentityState, Failure> {
        let (identity_key, identity) = self.identity().read()?;
        Ok(IdentityState {
            identity_key,
            identity,
        })
    }

    fn id_read(&self, table: String, local_id: String) -> Result<Option<IdMap>, Failure> {
        let Some(id) = value::RowId::decode(&local_id) else {
            return Ok(None);
        };
        Ok(self.ids().mapping(&table, id)?.map(Into::into))
    }

    fn id_pending(&self, table: String, local_id: String) -> Result<bool, Failure> {
        let Some(id) = value::RowId::decode(&local_id) else {
            return Ok(false);
        };
        let filing = self.ids().resolve(&table, id)?;
        Ok(self.ids().pending(&table, filing.id())?)
    }

    fn id_list(
        &self,
        table: String,
        after: Option<String>,
        limit: u32,
    ) -> Result<Vec<IdMap>, Failure> {
        Ok(self
            .ids()
            .page(&table, after.as_deref(), limit as usize)?
            .into_iter()
            .map(Into::into)
            .collect())
    }
}

impl From<storage::PendingUpload> for PendingUpload {
    fn from(upload: storage::PendingUpload) -> Self {
        Self {
            state: match upload.lease {
                storage::Lease::Held { .. } => crate::UploadState::Claimed,
                storage::Lease::Free => crate::UploadState::Unclaimed,
            },
            local_storage_id: upload.local_storage_id,
            sha256: upload.sha256,
            size: upload.size,
            content_type: upload.content_type,
            created_time: upload.created_time,
            updated_time: upload.updated_time,
        }
    }
}

/// docs/spec/runtime/calls.yaml, Answered
impl TryFrom<(storage::Objects, Option<Vec<storage::ColValue>>)> for ReadAnswer {
    type Error = Failure;

    fn try_from(
        (rows, next): (storage::Objects, Option<Vec<storage::ColValue>>),
    ) -> Result<Self, Failure> {
        Ok(Self::Page {
            docs: Encoded::decode(&rows.array())?,
            next,
        })
    }
}
