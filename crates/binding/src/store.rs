//! docs/spec/runtime/calls.yaml, Answered

use storage::StorageError;

use crate::{
    Bound, Encoded, Failure, FileMetadata, FileStoreInput, Handler, IdMap, IdentityState,
    PendingUpload, ReadAnswer, ReadSpec, Scalar, ScheduledJob, Schema, Walk,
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

impl From<Scalar> for storage::ColValue {
    fn from(scalar: Scalar) -> Self {
        match scalar {
            Scalar::Null => Self::Null,
            Scalar::Undefined => Self::Undefined,
            Scalar::Text { value } => Self::Text(value),
            Scalar::Real { value } => Self::Real(value),
            Scalar::Int { value } => Self::Integer(value),
            Scalar::Bool { value } => Self::Bool(value),
            Scalar::CommitTs => Self::PendingCommitTs,
            Scalar::Compound { value } => Self::of(Some(&value)),
        }
    }
}

impl From<Bound> for storage::Bound {
    fn from(bound: Bound) -> Self {
        match bound {
            Bound::Eq { value } => Self::Eq {
                value: value.into(),
            },
            Bound::Range {
                lower,
                lower_inclusive,
                upper,
                upper_inclusive,
            } => Self::Range {
                lower: lower.map(Into::into),
                lower_inclusive,
                upper: upper.map(Into::into),
                upper_inclusive,
            },
        }
    }
}

impl From<storage::ColValue> for Scalar {
    fn from(value: storage::ColValue) -> Self {
        match value {
            storage::ColValue::Null => Self::Null,
            storage::ColValue::Undefined => Self::Undefined,
            storage::ColValue::Text(value) => Self::Text { value },
            storage::ColValue::Real(value) => Self::Real { value },
            storage::ColValue::Integer(value) => Self::Int { value },
            storage::ColValue::Bool(value) => Self::Bool { value },
            storage::ColValue::PendingCommitTs => Self::CommitTs,
            storage::ColValue::Compound(value) => Self::Compound { value },
        }
    }
}

fn scalars(key: Vec<storage::ColValue>) -> Vec<Scalar> {
    key.into_iter().map(Into::into).collect()
}

fn bounds(bounds: Vec<Bound>) -> Vec<storage::Bound> {
    bounds.into_iter().map(Into::into).collect()
}

impl TryFrom<ReadSpec> for storage::ReadSpec {
    type Error = Failure;

    fn try_from(spec: ReadSpec) -> Result<Self, Failure> {
        Ok(Self {
            table: spec.table,
            index: spec.index,
            bounds: spec.bounds.map(bounds),
            order: match spec.order {
                crate::Order::Asc => storage::Order::Asc,
                crate::Order::Desc => storage::Order::Desc,
            },
            page_size: spec
                .page_size
                .map(|size| usize::try_from(size).map_err(|_| invalid("page size")))
                .transpose()?,
            resume_after_key: spec
                .resume_after_key
                .map(|key| key.into_iter().map(Into::into).collect()),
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
            kind: storage::ScheduledFunctionKind::decode(job.kind.text())
                .ok_or_else(|| invalid(&format!("scheduled function kind: {}", job.kind.text())))?,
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
            order: match self.order {
                crate::Order::Asc => storage::Order::Asc,
                crate::Order::Desc => storage::Order::Desc,
            },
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
        let kind = match job.kind {
            storage::ScheduledFunctionKind::Mutation => crate::FunctionKind::Mutation,
            storage::ScheduledFunctionKind::Action => crate::FunctionKind::Action,
        };
        let state = match job.state.as_str() {
            "pending" => crate::ScheduledState::Pending,
            "inProgress" => crate::ScheduledState::InProgress,
            "complete" => crate::ScheduledState::Complete,
            "canceled" => crate::ScheduledState::Canceled,
            _ => crate::ScheduledState::Failed,
        };
        Ok(Self {
            job_id: job.job_id,
            kind,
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
                if index
                    .columns
                    .as_ref()
                    .is_some_and(|columns| columns.len() != index.fields.len())
                {
                    return Err(invalid("index storage columns"));
                }
                let index = storage::IndexDef {
                    name: index.name,
                    fields: index.fields,
                    columns: index.columns,
                };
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
                placement: match table.placement {
                    crate::Placement::Replicated => storage::TablePlacement::Replicated,
                    crate::Placement::Device => storage::TablePlacement::Device,
                },
                columns: table
                    .columns
                    .into_iter()
                    .map(|column| storage::ColumnDef {
                        name: column.name,
                        field: column.field,
                    })
                    .collect(),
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
            source: metadata.source,
            created_time: metadata.created_time,
            updated_time: metadata.updated_time,
        }
    }
}

impl From<FileStoreInput> for storage::FileStoreInput {
    fn from(input: FileStoreInput) -> Self {
        Self {
            storage_id: input.storage_id,
            content_type: input.content_type,
            source: input.source,
            sha256: input.sha256,
            created_time: input.created_time,
            updated_time: input.updated_time,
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
        Ok(self.id().mapping(&table, id)?.map(Into::into))
    }

    fn id_pending(&self, table: String, local_id: String) -> Result<bool, Failure> {
        let Some(id) = value::RowId::decode(&local_id) else {
            return Ok(false);
        };
        let filing = self.id().resolve(&table, id)?;
        Ok(self.id().pending(&table, &filing)?)
    }

    fn id_list(
        &self,
        table: String,
        after: Option<String>,
        limit: u32,
    ) -> Result<Vec<IdMap>, Failure> {
        Ok(self
            .id()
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
            next: next.map(scalars),
        })
    }
}
