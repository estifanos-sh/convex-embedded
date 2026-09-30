//! The store answering the call table: each operation's arguments converted to the storage
//! view's own values and its answer back to the declared type.

use base64::Engine as _;
use storage::{EmbeddedStore, FieldAt, StorageError};

use crate::Value;
use crate::{
    AuthorRequest, Bound, Column, CommitOptions, CommitResult, CountSpec, DispositionWrite,
    DocCommit, DocReadAnswer, DocReadRequest, Failure, FieldRef, FieldWriter, FileMetadata,
    FileStore, Handler, IdMapping, IdentityState, LedgerDelete, Manifest, Materialization, MergeOp,
    MergeRestore, MigrationCandidate, MigrationStep, MutationCall, MutationRecord, OriginCursor,
    OriginPage, Page, PendingUpload, ReadAnswer, ReadSpec, ResultEntry, Row, Scalar, ScheduledJob,
    Schema, SearchPage, SearchSpec, WalWrite, WriteBatch,
};
use storage::json;

impl From<StorageError> for Failure {
    #[cold]
    #[inline(never)]
    fn from(error: StorageError) -> Self {
        Self(format!("[convex-embedded:{}] {error}", error.code()))
    }
}

#[cold]
#[inline(never)]
fn invalid(what: &str) -> Failure {
    Failure(format!("invalid {what}"))
}

fn json(text: &str, what: &str) -> Result<serde_json::Value, Failure> {
    serde_json::from_str(text).map_err(|_| invalid(what))
}

/// The largest document the store keeps, measured as its Convex JSON text.
const MAX_DOCUMENT_BYTES: usize = 1024 * 1024;

/// A document's data as the store takes it: an object within the size bound, in the binary
/// value encoding.
fn document(data: &Value) -> Result<Vec<u8>, Failure> {
    if !matches!(data, Value::Object(_)) {
        return Err(invalid(
            "document data: stored document data must be an object",
        ));
    }
    let size = json::size(data);
    if size > MAX_DOCUMENT_BYTES {
        return Err(oversized(size));
    }
    Ok(data.encode())
}

#[cold]
#[inline(never)]
fn oversized(bytes: usize) -> Failure {
    Failure(format!(
        "document exceeds the maximum size of {MAX_DOCUMENT_BYTES} bytes (got {bytes})."
    ))
}

fn kind(kind: crate::MergeFieldKind) -> Result<storage::MergeFieldKind, Failure> {
    storage::MergeFieldKind::decode(kind.text()).ok_or_else(|| invalid("merge field kind"))
}

fn named(kind: storage::MergeFieldKind) -> crate::MergeFieldKind {
    match kind {
        storage::MergeFieldKind::Count => crate::MergeFieldKind::Count,
        storage::MergeFieldKind::Doc => crate::MergeFieldKind::Doc,
        storage::MergeFieldKind::Set => crate::MergeFieldKind::Set,
        storage::MergeFieldKind::Text => crate::MergeFieldKind::Text,
    }
}

fn row(table: String, id: String) -> storage::RowKey {
    storage::RowKey {
        table,
        document_id: id,
    }
}

impl FieldRef {
    fn at(&self) -> FieldAt<'_> {
        FieldAt::new(&self.table, &self.row_id, &self.field)
    }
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

fn bounds(bounds: Option<Vec<Bound>>) -> Option<Vec<storage::Bound>> {
    bounds.map(|bounds| bounds.into_iter().map(Into::into).collect())
}

impl TryFrom<ReadSpec> for storage::ReadSpec {
    type Error = Failure;

    fn try_from(spec: ReadSpec) -> Result<Self, Failure> {
        Ok(Self {
            table: spec.table,
            index: spec.index,
            bounds: bounds(spec.bounds),
            order: match spec.order {
                crate::Order::Asc => storage::Order::Asc,
                crate::Order::Desc => storage::Order::Desc,
            },
            page_size: spec
                .page_size
                .map(|size| usize::try_from(size).map_err(|_| invalid("page size")))
                .transpose()?,
            cursor: spec.cursor,
            resume_after_key: spec
                .resume_after_key
                .map(|key| key.into_iter().map(Into::into).collect()),
            merge: spec.merge,
        })
    }
}

impl From<CountSpec> for storage::CountSpec {
    fn from(spec: CountSpec) -> Self {
        Self {
            table: spec.table,
            index: spec.index,
            bounds: bounds(spec.bounds),
        }
    }
}

impl TryFrom<SearchSpec> for storage::SearchSpec {
    type Error = Failure;

    fn try_from(spec: SearchSpec) -> Result<Self, Failure> {
        Ok(Self {
            table: spec.table,
            index: spec.index,
            query: spec.query,
            filters: {
                let Value::Object(values) = spec.filter_values else {
                    return Err(invalid("search filter values"));
                };
                let mut filters = Vec::with_capacity(spec.filter_fields.len());
                for (at, field) in spec.filter_fields.into_iter().enumerate() {
                    // Keyed `f0` to `f7`: Convex takes at most eight filters.
                    let key = [
                        b'f',
                        b'0'.saturating_add(u8::try_from(at).unwrap_or(u8::MAX)),
                    ];
                    let value = std::str::from_utf8(&key)
                        .ok()
                        .and_then(|key| values.get(key))
                        .cloned();
                    filters.push((field, value));
                }
                filters
            },
            after: spec.after.map(|after| storage::SearchKey {
                score: after.score,
                creation_time: after.creation_time,
                id: after.id,
            }),
            limit: usize::try_from(spec.limit).map_err(|_| invalid("search limit"))?,
            merge: spec.merge,
            staged: spec
                .staged
                .into_iter()
                .map(|row| storage::SearchRow {
                    id: row.id,
                    creation_time: row.creation_time,
                    fields: row.fields,
                })
                .collect(),
            deleted: spec.deleted,
        })
    }
}

fn columns(columns: Vec<Column>) -> Vec<(String, storage::ColValue)> {
    columns
        .into_iter()
        .map(|column| (column.name, column.value.into()))
        .collect()
}

impl TryFrom<MergeOp> for storage::MergeOp {
    type Error = Failure;

    fn try_from(op: MergeOp) -> Result<Self, Failure> {
        let MergeOp {
            table,
            id,
            field,
            seed,
            plan,
            group,
        } = op;
        Ok(Self {
            row: row(table, id),
            field,
            seed: Some(json(&seed, "merge seed JSON")?),
            operation: storage::MergeOperation::Plan {
                plan,
                group: Some(group),
            },
        })
    }
}

fn operations(ops: Vec<MergeOp>) -> Result<Vec<storage::MergeOp>, Failure> {
    ops.into_iter().map(TryInto::try_into).collect()
}

impl TryFrom<MergeRestore> for storage::MergeRestore {
    type Error = Failure;

    fn try_from(restore: MergeRestore) -> Result<Self, Failure> {
        let (table, id, field, field_kind, checkpoint) = match restore {
            MergeRestore::Checkpoint {
                table,
                id,
                field,
                field_kind,
                bytes,
                hash,
            } => (table, id, field, field_kind, Some((bytes, hash))),
            MergeRestore::Clear {
                table,
                id,
                field,
                field_kind,
            } => (table, id, field, field_kind, None),
        };
        let clear = checkpoint.is_none();
        let (bytes, hash) = checkpoint.unzip();
        Ok(Self {
            row: row(table, id),
            field,
            kind: kind(field_kind)?,
            clear,
            bytes,
            hash,
        })
    }
}

impl TryFrom<IdMapping> for storage::IdMapping {
    type Error = Failure;

    fn try_from(mapping: IdMapping) -> Result<Self, Failure> {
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

impl From<storage::IdMapping> for IdMapping {
    fn from(mapping: storage::IdMapping) -> Self {
        let convex_id = mapping.convex_id().map(str::to_owned);
        let state = match mapping.mapping.as_str() {
            "local" => crate::IdState::Local,
            "mapped" => crate::IdState::Mapped,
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
            state: storage::ScheduledState::decode(job.state.text(), job.lease_until)
                .ok_or_else(|| invalid(&format!("scheduled job state: {}", job.state.text())))?,
            kind: storage::ScheduledFunctionKind::decode(job.kind.text())
                .ok_or_else(|| invalid(&format!("scheduled function kind: {}", job.kind.text())))?,
            job_id: job.job_id,
            name: job.name,
            args: json::text(&job.args),
            due_time: job.due_time,
            created_time: job.created_time,
            updated_time: job.updated_time,
        })
    }
}

impl TryFrom<storage::ScheduledJob> for ScheduledJob {
    type Error = Failure;

    fn try_from(job: storage::ScheduledJob) -> Result<Self, Failure> {
        let lease_until = job.state.lease_until();
        let kind = match job.kind {
            storage::ScheduledFunctionKind::Mutation => crate::FunctionKind::Mutation,
            storage::ScheduledFunctionKind::Action => crate::FunctionKind::Action,
        };
        let state = match job.state.as_str() {
            "pending" => crate::ScheduledState::Pending,
            "running" => crate::ScheduledState::Running,
            "complete" => crate::ScheduledState::Complete,
            "canceled" => crate::ScheduledState::Canceled,
            _ => crate::ScheduledState::Failed,
        };
        Ok(Self {
            job_id: job.job_id,
            kind,
            name: job.name,
            args: json::parse_pending(&job.args)?,
            due_time: job.due_time,
            state,
            lease_until,
            created_time: job.created_time,
            updated_time: job.updated_time,
        })
    }
}

impl TryFrom<WriteBatch> for storage::WriteBatch {
    type Error = Failure;

    fn try_from(batch: WriteBatch) -> Result<Self, Failure> {
        let pending = |flags: &mut dyn Iterator<Item = bool>| {
            flags
                .enumerate()
                .filter_map(|(index, pending)| pending.then_some(index))
                .collect::<Vec<_>>()
        };
        let commit_ts_doc_writes =
            pending(&mut batch.doc_writes.iter().map(|w| w.pending_commit_ts));
        let commit_ts_local_field_writes =
            pending(&mut batch.local_field_writes.iter().map(|w| w.pending_commit_ts));
        Ok(Self {
            doc_writes: batch
                .doc_writes
                .into_iter()
                .map(|write| {
                    Ok(storage::DocWrite {
                        data: document(&write.data)?,
                        table: write.table,
                        id: write.id,
                        cols: columns(write.cols),
                        creation_time: write.creation_time,
                    })
                })
                .collect::<Result<_, Failure>>()?,
            deletes: batch
                .deletes
                .into_iter()
                .map(|delete| storage::DeleteIn {
                    table: delete.table,
                    id: delete.id,
                })
                .collect(),
            local_field_writes: batch
                .local_field_writes
                .into_iter()
                .map(|write| {
                    Ok(storage::LocalFieldWrite {
                        value: json::encode(&write.value),
                        table: write.table,
                        id: write.id,
                        field: write.field,
                    })
                })
                .collect::<Result<_, Failure>>()?,
            local_field_deletes: batch
                .local_field_deletes
                .into_iter()
                .map(|delete| storage::LocalFieldDelete {
                    table: delete.table,
                    id: delete.id,
                    field: delete.field,
                })
                .collect(),
            merge_ops: operations(batch.merge_ops)?,
            merge_restores: batch
                .merge_restores
                .into_iter()
                .map(TryInto::try_into)
                .collect::<Result<_, Failure>>()?,
            fresh_ids: batch
                .fresh_ids
                .into_iter()
                .map(|fresh| row(fresh.table, fresh.id))
                .collect(),
            data_only_ids: batch
                .data_only_ids
                .into_iter()
                .map(|data| row(data.table, data.id))
                .collect(),
            id_mappings: batch
                .id_mappings
                .into_iter()
                .map(TryInto::try_into)
                .collect::<Result<_, Failure>>()?,
            schedules: batch
                .schedules
                .into_iter()
                .map(TryInto::try_into)
                .collect::<Result<_, Failure>>()?,
            commit_ts_doc_writes,
            commit_ts_local_field_writes,
        })
    }
}

/// The flat commit metadata both commits carry, as the store's options.
struct Commit {
    source: Option<crate::Source>,
    mutation_id: Option<String>,
    mutation_name: Option<String>,
    mutation_args: Option<Value>,
    mutation_result: Option<Value>,
    push: Option<(String, i64)>,
    fresh: bool,
    include_changes: bool,
}

impl TryFrom<Commit> for storage::CommitOptions {
    type Error = Failure;

    fn try_from(commit: Commit) -> Result<Self, Failure> {
        let (push_json, push_now_ms) = commit.push.unzip();
        Self::decode(
            commit.source.map(crate::Source::text),
            commit.mutation_id,
            commit.mutation_name,
            commit.mutation_args.as_ref().map(json::text),
            commit.mutation_result.as_ref().map(json::text),
            push_json,
            push_now_ms,
            commit.fresh,
            commit.include_changes,
        )
        .ok_or_else(|| invalid("exact commit metadata"))
    }
}

impl TryFrom<CommitOptions> for storage::CommitOptions {
    type Error = Failure;

    fn try_from(options: CommitOptions) -> Result<Self, Failure> {
        let push = match (options.push_envelope, options.push_envelope_now_ms) {
            (None, None) => None,
            (Some(json), Some(now_ms)) => Some((json, now_ms)),
            _ => return Err(invalid("exact commit metadata")),
        };
        let mut decoded: Self = Commit {
            source: options.source,
            mutation_id: options.mutation_id,
            mutation_name: options.mutation_name,
            mutation_args: options.mutation_args,
            mutation_result: options.mutation_result,
            push,
            fresh: options.mutation_is_fresh,
            include_changes: options.include_changes,
        }
        .try_into()?;
        decoded.commit_ts = options.commit_ts;
        decoded.mutation_result_commit_ts = options.mutation_result_commit_ts;
        if let Some(push) = &mut decoded.push {
            push.after_images_commit_ts = options.push_after_images_commit_ts;
        }
        Ok(decoded)
    }
}

impl CommitResult {
    fn encode_result(
        result: storage::CommitResult,
        include_changes: bool,
    ) -> Result<Self, Failure> {
        Ok(Self {
            changed_tables: result.changed_tables,
            changes: if include_changes {
                result
                    .changes
                    .into_iter()
                    .map(|change| {
                        Ok(crate::RowChange {
                            op: match change.op {
                                storage::RowChangeOp::Write => crate::ChangeOp::Write,
                                storage::RowChangeOp::Delete => crate::ChangeOp::Delete,
                            },
                            table: change.table,
                            id: change.id,
                            row: change.row.as_deref().map(json::parse).transpose()?,
                        })
                    })
                    .collect::<Result<_, Failure>>()?
            } else {
                Vec::new()
            },
            commit_seq: result.commit_seq,
            wal_checkpoint_due: result.wal_checkpoint_due,
            commit_ts: result.commit_ts,
            merge_ops: result
                .merge_ops
                .into_iter()
                .map(|op| crate::MergeWireOp {
                    effect_id: op.effect_id,
                    actor_id: op.actor_id,
                    table: op.table,
                    row_id: op.row_id,
                    field: op.field,
                    kind: named(op.kind),
                    paged: op.paged,
                    payload: base64::engine::general_purpose::STANDARD.encode(&op.payload),
                    hash: op.hash,
                    intent: op.intent.to_string(),
                })
                .collect(),
        })
    }
}

impl TryFrom<Schema> for storage::StoreSchema {
    type Error = Failure;

    fn try_from(schema: Schema) -> Result<Self, Failure> {
        let value = |text: Option<String>| {
            text.as_deref()
                .map(|text| json(text, "validator JSON"))
                .transpose()
        };
        let mut tables = Vec::with_capacity(schema.tables.len());
        for table in schema.tables {
            let mut indexes = Vec::with_capacity(table.indexes.len());
            for index in table.indexes {
                if index
                    .columns
                    .as_ref()
                    .is_some_and(|columns| columns.len() != index.fields.len())
                {
                    return Err(invalid("index storage columns"));
                }
                indexes.push(storage::IndexDef {
                    name: index.name,
                    fields: index.fields,
                    columns: index.columns,
                });
            }
            let mut merge_fields = Vec::new();
            for field in table.merge_fields.unwrap_or_default() {
                merge_fields.push(match field {
                    crate::MergeFieldDef::Text { field, optional } => {
                        merge_field(field, storage::MergeFieldKind::Text, optional)
                    }
                    crate::MergeFieldDef::Count { field, optional } => {
                        merge_field(field, storage::MergeFieldKind::Count, optional)
                    }
                    crate::MergeFieldDef::Doc {
                        field,
                        optional,
                        projection,
                        paged,
                    } => storage::MergeFieldDef {
                        projection: value(Some(projection))?,
                        paged,
                        ..merge_field(field, storage::MergeFieldKind::Doc, optional)
                    },
                    crate::MergeFieldDef::Set {
                        field,
                        optional,
                        member,
                    } => storage::MergeFieldDef {
                        member: value(Some(member))?,
                        ..merge_field(field, storage::MergeFieldKind::Set, optional)
                    },
                });
            }
            let mut local_fields = Vec::new();
            for field in table.local_fields.unwrap_or_default() {
                local_fields.push(storage::LocalFieldDef {
                    field: field.field,
                    validator: value(field.validator)?,
                });
            }
            tables.push(storage::TableDef {
                search_indexes: table
                    .search_indexes
                    .unwrap_or_default()
                    .into_iter()
                    .map(|index| storage::IndexDef {
                        name: index.name,
                        fields: index.fields,
                        columns: None,
                    })
                    .collect(),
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
                local_fields,
                document: value(table.document)?,
                indexes,
            });
        }
        Ok(Self {
            hash: schema.hash,
            setup_hash: schema.setup_hash.unwrap_or_default(),
            tables,
        })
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
        projection: None,
        paged: false,
        member: None,
    }
}

impl From<storage::StoreSchema> for Schema {
    fn from(schema: storage::StoreSchema) -> Self {
        let text = |value: Option<serde_json::Value>| value.map(|value| value.to_string());
        Self {
            hash: schema.hash,
            setup_hash: (!schema.setup_hash.is_empty()).then_some(schema.setup_hash),
            tables: schema
                .tables
                .into_iter()
                .map(|table| crate::TableDef {
                    name: table.name,
                    placement: match table.placement {
                        storage::TablePlacement::Replicated => crate::Placement::Replicated,
                        storage::TablePlacement::Device => crate::Placement::Device,
                    },
                    columns: table
                        .columns
                        .into_iter()
                        .map(|column| crate::ColumnDef {
                            name: column.name,
                            field: column.field,
                        })
                        .collect(),
                    merge_fields: Some(
                        table
                            .merge_fields
                            .into_iter()
                            .map(|field| match field.kind {
                                storage::MergeFieldKind::Text => crate::MergeFieldDef::Text {
                                    field: field.field,
                                    optional: field.optional,
                                },
                                storage::MergeFieldKind::Count => crate::MergeFieldDef::Count {
                                    field: field.field,
                                    optional: field.optional,
                                },
                                storage::MergeFieldKind::Doc => crate::MergeFieldDef::Doc {
                                    field: field.field,
                                    optional: field.optional,
                                    projection: text(field.projection)
                                        .unwrap_or_else(|| "null".to_owned()),
                                    paged: field.paged,
                                },
                                storage::MergeFieldKind::Set => crate::MergeFieldDef::Set {
                                    field: field.field,
                                    optional: field.optional,
                                    member: text(field.member).unwrap_or_else(|| "null".to_owned()),
                                },
                            })
                            .collect(),
                    ),
                    local_fields: Some(
                        table
                            .local_fields
                            .into_iter()
                            .map(|field| crate::LocalFieldDef {
                                field: field.field,
                                validator: text(field.validator),
                            })
                            .collect(),
                    ),
                    document: text(table.document),
                    indexes: table
                        .indexes
                        .into_iter()
                        .map(|index| crate::IndexDef {
                            name: index.name,
                            fields: index.fields,
                            columns: index.columns,
                        })
                        .collect(),
                    search_indexes: (!table.search_indexes.is_empty()).then(|| {
                        table
                            .search_indexes
                            .into_iter()
                            .map(|index| crate::SearchIndexDef {
                                name: index.name,
                                fields: index.fields,
                            })
                            .collect()
                    }),
                })
                .collect(),
        }
    }
}

fn step(step: storage::MigrationStep) -> MigrationStep {
    MigrationStep {
        done: step.done,
        records: i64::try_from(step.records).unwrap_or(i64::MAX),
    }
}

fn author(request: AuthorRequest) -> Result<storage::MergeFieldAuthorRequest, Failure> {
    Ok(storage::MergeFieldAuthorRequest {
        kind: kind(request.kind)?,
        table: request.table,
        row_id: request.row_id,
        field: request.field,
    })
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

impl From<FileStore> for storage::FileStore {
    fn from(input: FileStore) -> Self {
        let metadata = input.metadata;
        Self {
            bytes: input.bytes,
            metadata: storage::FileMetadata {
                storage_id: metadata.storage_id,
                sha256: metadata.sha256,
                size: metadata.size,
                content_type: metadata.content_type,
                source: metadata.source,
                created_time: metadata.created_time,
                updated_time: metadata.updated_time,
            },
        }
    }
}

impl From<storage::ResultEntry> for ResultEntry {
    fn from(entry: storage::ResultEntry) -> Self {
        Self {
            key: entry.key,
            function: entry.function,
            args: entry.args,
            schema_hash: entry.schema_hash,
            module_hash: entry.module_hash,
            skeleton: entry.skeleton,
            paths: entry.paths,
            skeleton_hash: entry.skeleton_hash,
            clock: entry.clock,
        }
    }
}

impl From<ResultEntry> for storage::ResultEntry {
    fn from(entry: ResultEntry) -> Self {
        Self {
            key: entry.key,
            function: entry.function,
            args: entry.args,
            schema_hash: entry.schema_hash,
            module_hash: entry.module_hash,
            skeleton: entry.skeleton,
            paths: entry.paths,
            skeleton_hash: entry.skeleton_hash,
            clock: entry.clock,
        }
    }
}

impl TryFrom<storage::MutationRecord> for MutationRecord {
    type Error = Failure;

    fn try_from(record: storage::MutationRecord) -> Result<Self, Failure> {
        Ok(Self {
            commit_seq: record.commit_seq,
            error: record.error,
            mutation_id: record.mutation_id,
            result: record
                .result
                .as_deref()
                .map(json::parse_pending)
                .transpose()?,
            status: match record.status {
                storage::MutationStatus::Accepted => crate::MutationStatus::Accepted,
                storage::MutationStatus::Committed => crate::MutationStatus::Committed,
                storage::MutationStatus::Failed => crate::MutationStatus::Failed,
                storage::MutationStatus::Rejected => crate::MutationStatus::Rejected,
            },
        })
    }
}

fn call(call: MutationCall) -> storage::MutationCall {
    storage::MutationCall {
        args: json::text(&call.args),
        mutation_id: call.mutation_id,
        name: call.name,
    }
}

fn job(job: Option<storage::ScheduledJob>) -> Result<Option<ScheduledJob>, Failure> {
    job.map(TryInto::try_into).transpose()
}

impl Handler for EmbeddedStore {
    fn setup(&self, schema: Schema) -> Result<(), Failure> {
        Ok(EmbeddedStore::setup(self, &schema.try_into()?)?)
    }

    fn commit(&self, batch: WriteBatch, options: CommitOptions) -> Result<CommitResult, Failure> {
        let include_changes = options.include_changes;
        let batch = batch.try_into()?;
        let options = options.try_into()?;
        let result = self.doc().commit(batch, &options)?;
        CommitResult::encode_result(result, include_changes)
    }

    fn clear(&self) -> Result<(), Failure> {
        Ok(self.identity().clear()?)
    }

    fn clock_read(&self) -> Result<f64, Failure> {
        Ok(self.clock().read()?)
    }

    fn identity_read(&self) -> Result<IdentityState, Failure> {
        let (identity_key, identity) = self.identity().read()?;
        Ok(IdentityState {
            identity_key,
            identity,
        })
    }

    fn identity_write(
        &self,
        identity_key: String,
        identity: Option<String>,
    ) -> Result<(), Failure> {
        Ok(self.identity().write(&identity_key, identity.as_deref())?)
    }

    fn migration_prepare(&self, schema: Schema) -> Result<MigrationCandidate, Failure> {
        let candidate = self.migration().prepare(&schema.try_into()?)?;
        Ok(MigrationCandidate {
            active_generation: candidate.active_generation,
            candidate_generation: candidate.candidate_generation,
            cleanup_generation: candidate.cleanup_generation,
            setup_complete: candidate.setup_complete,
            source_schema: candidate.source_schema.into(),
            deleted_generations: candidate.deleted_generations,
            required: candidate.required,
            resumed: candidate.resumed,
        })
    }

    fn migration_copy(&self, generation: i64) -> Result<MigrationStep, Failure> {
        Ok(step(self.migration().copy().step(generation)?))
    }

    fn migration_bind(&self, schema: Schema, generation: i64) -> Result<(), Failure> {
        Ok(self.migration().bind(&schema.try_into()?, generation)?)
    }

    fn migration_materialize(&self, generation: i64) -> Result<MigrationStep, Failure> {
        Ok(step(self.migration().materialize().step(generation)?))
    }

    fn migration_unbind(&self) -> Result<(), Failure> {
        Ok(self.migration().unbind()?)
    }

    fn migration_complete(&self, generation: i64) -> Result<(), Failure> {
        Ok(self.migration().complete(generation)?)
    }

    fn migration_finalize(&self, schema: Schema, generation: i64) -> Result<(), Failure> {
        Ok(self.migration().finalize(&schema.try_into()?, generation)?)
    }

    fn migration_cutover(&self, schema: Schema, generation: i64) -> Result<(), Failure> {
        Ok(self.migration().cutover(&schema.try_into()?, generation)?)
    }

    fn migration_delete(&self, generation: i64) -> Result<MigrationStep, Failure> {
        Ok(step(self.migration().delete().step(generation)?))
    }

    fn migration_policy_read(&self, generation: i64) -> Result<String, Failure> {
        Ok(self.migration().policy().read(generation)?)
    }

    fn migration_policy_write(&self, generation: i64, policy: String) -> Result<bool, Failure> {
        Ok(self.migration().policy().write(generation, &policy)?)
    }

    fn migration_disposition_write(&self, write: DispositionWrite) -> Result<(), Failure> {
        Ok(self.migration().disposition().write(
            write.generation,
            &write.identity_key,
            write.kind,
            &write.record_key,
            &write.migration_id,
            &write.reason,
            write.discard,
        )?)
    }

    fn origin_page_read(
        &self,
        generation: i64,
        cursor: Option<OriginCursor>,
        page_size: u32,
    ) -> Result<OriginPage, Failure> {
        let cursor = cursor.map(|cursor| storage::OriginCursor {
            identity_key: cursor.identity_key,
            kind: cursor.kind,
            record_key: cursor.record_key,
        });
        let page_size = usize::try_from(page_size).map_err(|_| invalid("origin page size"))?;
        let page = self
            .origin()
            .page()
            .read(generation, cursor.as_ref(), page_size)?;
        Ok(OriginPage {
            records: page
                .records
                .into_iter()
                .map(|record| crate::OriginRecord {
                    identity_key: record.identity_key,
                    kind: record.kind,
                    record_key: record.record_key,
                    flags: record.flags,
                    payload: record.payload,
                    payload_hash: record.payload_hash,
                })
                .collect(),
            cursor: page.cursor.map(|cursor| OriginCursor {
                identity_key: cursor.identity_key,
                kind: cursor.kind,
                record_key: cursor.record_key,
            }),
        })
    }

    fn mutation_cache_read(&self, call_: MutationCall) -> Result<MutationRecord, Failure> {
        self.mutation().cache().read(&call(call_))?.try_into()
    }

    fn mutation_cache_write(&self, call_: MutationCall) -> Result<MutationRecord, Failure> {
        self.mutation().cache().write(&call(call_))?.try_into()
    }

    fn mutation_fail(&self, mutation_id: String, error: String) -> Result<(), Failure> {
        Ok(self.mutation().fail(&mutation_id, &error)?)
    }

    fn doc_read(
        &self,
        table: String,
        id: String,
        merge: Option<Vec<String>>,
    ) -> Result<Option<Row>, Failure> {
        Ok(self
            .doc()
            .read_fields(&table, &id, merge.as_deref())?
            .map(Row::from))
    }

    fn doc_local_fields_read(&self, table: String, id: String) -> Result<Value, Failure> {
        Ok(json::decode(serde_json::Value::Object(
            self.doc().local_fields().read(&table, &id)?,
        ))?)
    }

    fn doc_version_read(&self, table: String, id: String) -> Result<Option<i64>, Failure> {
        Ok(self.doc().version().read(&table, &id)?)
    }

    fn doc_page_read(&self, spec: ReadSpec) -> Result<Page, Failure> {
        self.doc().page().read(&spec.try_into()?)?.try_into()
    }

    fn doc_count_read(&self, spec: CountSpec) -> Result<Option<i64>, Failure> {
        Ok(self.doc().count().read(&spec.into())?)
    }

    fn doc_search_read(&self, spec: SearchSpec) -> Result<SearchPage, Failure> {
        let read = self.doc().search().read(&spec.try_into()?)?;
        Ok(SearchPage {
            page: read.page.try_into()?,
            ids: read.ids,
            scores: read.scores,
            more: read.more,
            capped: read.capped,
        })
    }

    fn doc_read_batch(&self, requests: Vec<DocReadRequest>) -> Result<Vec<DocReadAnswer>, Failure> {
        let mut reads = Vec::with_capacity(requests.len());
        let mut refused = Vec::with_capacity(requests.len());
        for request in requests {
            let read = match request {
                DocReadRequest::Doc { table, id, merge } => Ok(storage::DocRead::Doc {
                    table,
                    id,
                    fields: merge,
                }),
                DocReadRequest::Page { spec } => spec.try_into().map(storage::DocRead::Page),
                DocReadRequest::Version { table, id } => {
                    Ok(storage::DocRead::Version { table, id })
                }
            };
            match read {
                Ok(read) => {
                    reads.push(read);
                    refused.push(None);
                }
                Err(failure) => refused.push(Some(failure)),
            }
        }
        let mut answers = self.doc().read_batch(&reads)?.into_iter();
        Ok(refused
            .into_iter()
            .map(|refusal| match refusal {
                Some(Failure(error)) => DocReadAnswer::Error { error },
                None => match answers.next() {
                    Some(Ok(storage::DocAnswer::Doc(doc))) => DocReadAnswer::Doc {
                        doc: doc.map(Row::from),
                    },
                    Some(Ok(storage::DocAnswer::Page(page))) => match page.try_into() {
                        Ok(page) => DocReadAnswer::Page { page },
                        Err(Failure(error)) => DocReadAnswer::Error { error },
                    },
                    Some(Ok(storage::DocAnswer::Version(version))) => {
                        DocReadAnswer::Version { version }
                    }
                    Some(Err(error)) => DocReadAnswer::Error {
                        error: Failure::from(error).0,
                    },
                    None => DocReadAnswer::Error {
                        error: "document batch answered too few reads".to_owned(),
                    },
                },
            })
            .collect())
    }

    fn doc_base_read(&self, table: String, id: String) -> Result<Option<Value>, Failure> {
        Ok(self
            .remote()
            .doc()
            .read(&table, &id)?
            .and_then(|state| state.server_row)
            .as_deref()
            .map(json::parse)
            .transpose()?)
    }

    fn doc_commit(&self, commit: DocCommit) -> Result<i64, Failure> {
        let cols = commit
            .encoded_cols
            .iter()
            .map(|key| {
                storage::ColValue::decode_key(key)
                    .map(|value| (String::new(), value))
                    .ok_or_else(|| invalid("encoded column key"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let options = Commit {
            source: commit.source,
            mutation_id: commit.mutation_id,
            mutation_name: commit.mutation_name,
            mutation_args: commit.mutation_args,
            mutation_result: commit.mutation_result,
            push: None,
            fresh: commit.mutation_is_fresh,
            include_changes: false,
        }
        .try_into()?;
        let key = row(commit.table.clone(), commit.id.clone());
        let batch = storage::WriteBatch {
            doc_writes: vec![storage::DocWrite {
                table: commit.table,
                id: commit.id,
                data: document(&commit.data)?,
                cols,
                creation_time: commit.creation_time,
            }],
            fresh_ids: commit.fresh.then(|| key.clone()).into_iter().collect(),
            data_only_ids: commit.data_only.then_some(key).into_iter().collect(),
            ..storage::WriteBatch::default()
        };
        Ok(self.doc().commit(batch, &options)?.commit_seq)
    }

    fn merge_manifest_read(&self, field: FieldRef) -> Result<Option<Manifest>, Failure> {
        Ok(self
            .merge()
            .manifest()
            .read(&field.at())?
            .map(|manifest| Manifest {
                table: manifest.table,
                row_id: manifest.row_id,
                field: manifest.field,
                kind: named(manifest.kind),
                epoch: manifest.epoch,
                version: manifest.version,
                frontier: manifest.frontier,
                accepted_frontier: manifest.accepted_frontier,
                accepted_cursor: manifest.accepted_cursor,
                checkpoint: manifest.checkpoint.map(|checkpoint| crate::Checkpoint {
                    hash: checkpoint.hash,
                    through_cursor: checkpoint.through_cursor,
                }),
                held: manifest.held,
            }))
    }

    fn merge_change_cursor(&self, field: FieldRef) -> Result<String, Failure> {
        Ok(self.merge().change().cursor(&field.at())?)
    }

    fn merge_change_list(
        &self,
        request: crate::ChangeRequest,
    ) -> Result<crate::ChangePage, Failure> {
        let limit = usize::try_from(request.limit).map_err(|_| invalid("change page limit"))?;
        let page = self.merge().change().list_tokenized(
            &FieldAt::new(&request.table, &request.row_id, &request.field),
            limit,
            request.cursor.as_deref(),
        )?;
        Ok(crate::ChangePage {
            page: page
                .page
                .iter()
                .map(|item| serde_json::to_string(item).map_err(|_| invalid("merge change")))
                .collect::<Result<_, _>>()?,
            is_done: page.is_done,
            continue_cursor: page.continue_cursor,
        })
    }

    fn merge_materialization_read(
        &self,
        table: String,
        row_id: String,
        ops: Vec<MergeOp>,
    ) -> Result<Vec<Materialization>, Failure> {
        let ops = operations(ops)?;
        Ok(self
            .merge()
            .materialization()
            .read(&table, &row_id, &ops)?
            .into_iter()
            .map(|value| Materialization {
                field: value.field,
                kind: named(value.kind),
                bytes: value.bytes,
                hash: value.hash,
            })
            .collect())
    }

    fn merge_value_read(
        &self,
        field: FieldRef,
        ops: Vec<MergeOp>,
    ) -> Result<Option<String>, Failure> {
        let ops = operations(ops)?;
        Ok(self
            .merge()
            .value()
            .read(&field.at(), &ops)?
            .map(storage::MergeProjectedValue::into_json))
    }

    fn merge_field_has(&self, field: FieldRef) -> Result<bool, Failure> {
        Ok(self.merge().field(field.at()).has_pending()?)
    }

    fn merge_field_read_batch(
        &self,
        field: FieldRef,
        requests: Vec<String>,
    ) -> Result<Vec<ReadAnswer>, Failure> {
        let requests = requests
            .iter()
            .map(|request| storage::MergeMaterializedReadRequest::from_json(request))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(self
            .merge()
            .materialized()
            .read_batch(&field.at(), requests)?
            .into_iter()
            .map(|answer| match answer {
                Ok(value) => ReadAnswer::Value {
                    value: value.into_json(),
                },
                Err(error) => ReadAnswer::Error {
                    error: Failure::from(error).0,
                },
            })
            .collect())
    }

    fn merge_field_writer(&self, request: AuthorRequest) -> Result<FieldWriter, Failure> {
        let writer = self.merge().author().writer(author(request)?)?;
        Ok(FieldWriter {
            group: writer.group,
            lineage: writer.lineage.to_vec(),
            epoch: writer.epoch,
        })
    }

    fn ledger_delete(&self, up_to_seq: i64) -> Result<LedgerDelete, Failure> {
        let deleted = self.ledger().delete(up_to_seq)?;
        Ok(LedgerDelete {
            commits_deleted: deleted.commits_deleted,
            mutations_deleted: deleted.mutations_deleted,
        })
    }

    fn wal_fence_write(&self) -> Result<(), Failure> {
        Ok(self.wal().fence_write()?)
    }

    fn wal_write(&self) -> Result<(), Failure> {
        Ok(self.wal().write()?)
    }

    fn wal_write_bounded(&self, frames: u32) -> Result<WalWrite, Failure> {
        let written = self.wal().write_bounded(u64::from(frames))?;
        Ok(WalWrite {
            frames: u32::try_from(written.frames).unwrap_or(u32::MAX),
            remaining: u32::try_from(written.remaining).unwrap_or(u32::MAX),
        })
    }

    fn wal_checkpoint_due(&self) -> Result<bool, Failure> {
        Ok(self.wal().checkpoint_due())
    }

    fn blob_read(&self, key: String) -> Result<Option<Vec<u8>>, Failure> {
        Ok(self.blob().read(&key)?)
    }

    fn result_read(&self, key: String) -> Result<Option<ResultEntry>, Failure> {
        Ok(self.result().read(&key)?.map(Into::into))
    }

    fn result_write(&self, entry: ResultEntry) -> Result<bool, Failure> {
        Ok(self.result().write(&entry.into())?)
    }

    fn result_delete(&self, key: String) -> Result<(), Failure> {
        Ok(self.result().delete(&key)?)
    }

    fn id_write(&self, mapping: IdMapping) -> Result<(), Failure> {
        Ok(self.id().write(&mapping.try_into()?)?)
    }

    fn id_read(&self, table: String, local_id: String) -> Result<Option<IdMapping>, Failure> {
        Ok(self.id().read(&table, &local_id)?.map(Into::into))
    }

    fn id_hosted_read(
        &self,
        table: String,
        convex_id: String,
    ) -> Result<Option<IdMapping>, Failure> {
        Ok(self.id().hosted().read(&table, &convex_id)?.map(Into::into))
    }

    fn id_list(&self, table: String) -> Result<Vec<IdMapping>, Failure> {
        Ok(self
            .id()
            .list(&table)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    fn file_write(&self, input: FileStore) -> Result<(), Failure> {
        Ok(self.file().write(&input.into())?)
    }

    fn file_read(&self, storage_id: String) -> Result<Option<FileMetadata>, Failure> {
        Ok(self.file().read(&storage_id)?.map(Into::into))
    }

    fn file_delete(&self, storage_id: String) -> Result<(), Failure> {
        Ok(self.file().delete(&storage_id)?)
    }

    fn upload_list(&self) -> Result<Vec<PendingUpload>, Failure> {
        Ok(self
            .upload()
            .list()?
            .into_iter()
            .map(|upload| PendingUpload {
                state: match upload.lease.as_str() {
                    "claimed" => crate::UploadState::Claimed,
                    _ => crate::UploadState::Pending,
                },
                owner: upload.lease.owner().map(str::to_owned),
                lease_until: upload.lease.lease_until(),
                local_storage_id: upload.local_storage_id,
                sha256: upload.sha256,
                size: upload.size,
                content_type: upload.content_type,
                created_time: upload.created_time,
                updated_time: upload.updated_time,
            })
            .collect())
    }

    fn schedule_write(&self, scheduled: ScheduledJob) -> Result<(), Failure> {
        Ok(self.schedule().write(&scheduled.try_into()?)?)
    }

    fn schedule_list(&self) -> Result<Vec<ScheduledJob>, Failure> {
        self.schedule()
            .list()?
            .into_iter()
            .map(TryInto::try_into)
            .collect()
    }

    fn schedule_wake_read(&self) -> Result<Option<i64>, Failure> {
        Ok(self.schedule().wake()?)
    }

    fn schedule_lease_write(&self, now_ms: i64) -> Result<Option<ScheduledJob>, Failure> {
        job(self.schedule().lease().write(now_ms)?)
    }

    fn schedule_complete(
        &self,
        job_id: String,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, Failure> {
        job(self.schedule().complete(&job_id, now_ms)?)
    }

    fn schedule_fail(&self, job_id: String, now_ms: i64) -> Result<Option<ScheduledJob>, Failure> {
        job(self.schedule().fail(&job_id, now_ms)?)
    }

    fn schedule_cancel(
        &self,
        job_id: String,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, Failure> {
        job(self.schedule().cancel(&job_id, now_ms)?)
    }

    fn fence_write(&self) -> Result<String, Failure> {
        Ok(self.fence().write()?)
    }
}

impl From<storage::Row> for Row {
    fn from(row: storage::Row) -> Self {
        Self {
            shape: row.shape,
            row: row.row,
        }
    }
}

impl TryFrom<storage::Page> for Page {
    type Error = Failure;

    fn try_from(page: storage::Page) -> Result<Self, Failure> {
        let local_fields = if page.local_fields.is_empty() {
            None
        } else {
            Some(
                page.local_fields
                    .into_iter()
                    .map(|(id, fields)| Ok((id, json::decode(serde_json::Value::Object(fields))?)))
                    .collect::<Result<_, Failure>>()?,
            )
        };
        Ok(Self {
            shape: page.shape,
            rows: page.rows,
            cursor: page.cursor,
            versions: page.versions,
            local_fields,
        })
    }
}
