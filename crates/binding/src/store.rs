//! The store answering the call table: each operation's arguments converted to the storage
//! view's own values and its answer back to the declared type.

use storage::{EmbeddedStore, FieldAt, StorageError};

use crate::{
    AuthorRequest, Bound, Column, CommitOptions, CommitResult, ContainerKind, CountSpec,
    DispositionWrite, DocReadAnswer, DocReadRequest, Failure, FieldRef, FieldWriter, FileBody,
    FileMetadata, FileStage, FileStoreInput, FilterExpr, Handler, IdMapping, IdentityState,
    MaintenanceStep, MaintenanceWake, Manifest, MapEntry, MergeEntry, MergeOp, MergePagination,
    MergeRead, MergeRef, MergeValue, MigrationCandidate, MigrationStep, MutationCall,
    MutationRecord, OriginCursor, OriginPage, Page, PendingUpload, PlanPage, PlanSpec, QueuePolicy,
    QueuePolicyState, ReadAnswer, ReadSpec, ResultEntry, ResultMember, ResultRow, ResultSince, Row,
    Scalar, ScalarId, ScheduledJob, Schema, SearchRanked, SearchSpec, SequenceEntry, TextScalar,
    Token, TreeEntry, Walk, WriteBatch,
};
use crate::{Value, Writer};

/// A count of frames as the call table carries it, saturating past what it holds.
fn frames(count: u64) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

impl From<StorageError> for Failure {
    #[cold]
    #[inline(never)]
    fn from(error: StorageError) -> Self {
        // A refusal in Convex's words is marked so the host hands on the words alone.
        let words = if matches!(error, StorageError::Convex(_)) {
            ":convex"
        } else {
            ""
        };
        Self(format!("[convex-embedded:{}{words}] {error}", error.code()))
    }
}

#[cold]
#[inline(never)]
fn invalid(what: &str) -> Failure {
    StorageError::InvalidArgument(format!("invalid {what}")).into()
}

/// A document's data as the store takes it: an object.
fn document(data: Value) -> Result<Value, Failure> {
    if !matches!(data, Value::Object(_)) {
        return Err(invalid(
            "document data: stored document data must be an object",
        ));
    }
    Ok(data)
}

/// Refuses data past Convex's document size once it holds an `_id` of the hosted length `id`
/// (`"_id"`, its terminator, and the string's marker, text and terminator); the runtime measures
/// the same (`packages/embedded/src/lib/size.ts`).
fn sized(data: &Value, id: usize) -> Result<(), Failure> {
    match storage::DocumentSize::refusal(storage::DocumentSize::measure(data, id)) {
        Some(refusal) => Err(StorageError::InvalidArgument(refusal).into()),
        None => Ok(()),
    }
}

fn kind(kind: crate::MergeFieldKind) -> Result<storage::MergeFieldKind, Failure> {
    storage::MergeFieldKind::decode(kind.text()).ok_or_else(|| invalid("merge field kind"))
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
        }
    }
}

fn key(key: Vec<Scalar>) -> Vec<storage::ColValue> {
    key.into_iter().map(Into::into).collect()
}

fn scalars(key: Vec<storage::ColValue>) -> Vec<Scalar> {
    key.into_iter().map(Into::into).collect()
}

/// A filter expression as the store evaluates it: each operation with its arity, each field path
/// parsed as Convex parses it.
fn expression(expr: FilterExpr) -> Result<storage::query::Expression, Failure> {
    use crate::FilterOp;
    use storage::query::{Arithmetic, Comparison, Expression};
    let (op, args) = match expr {
        FilterExpr::Field { path } => {
            return storage::query::FieldPath::decode(&path)
                .map(Expression::Field)
                .map_err(|refused| StorageError::Convex(refused.0).into());
        }
        FilterExpr::Literal { value } => return Ok(Expression::Literal(value)),
        FilterExpr::Apply { op, args } => (op, args),
    };
    let args = args
        .into_iter()
        .map(expression)
        .collect::<Result<Vec<_>, _>>()?;
    let arity = |_| invalid("filter expression arity");
    match op {
        FilterOp::And => return Ok(Expression::And(args)),
        FilterOp::Or => return Ok(Expression::Or(args)),
        FilterOp::Neg | FilterOp::Not => {
            let [inner] = <[Expression; 1]>::try_from(args).map_err(arity)?;
            let inner = Box::new(inner);
            return Ok(if op == FilterOp::Neg {
                Expression::Neg(inner)
            } else {
                Expression::Not(inner)
            });
        }
        _ => {}
    }
    let [left, right] = <[Expression; 2]>::try_from(args).map_err(arity)?;
    let (left, right) = (Box::new(left), Box::new(right));
    Ok(match op {
        FilterOp::Eq => Expression::Compare(Comparison::Eq, left, right),
        FilterOp::Neq => Expression::Compare(Comparison::Neq, left, right),
        FilterOp::Lt => Expression::Compare(Comparison::Lt, left, right),
        FilterOp::Lte => Expression::Compare(Comparison::Lte, left, right),
        FilterOp::Gt => Expression::Compare(Comparison::Gt, left, right),
        FilterOp::Gte => Expression::Compare(Comparison::Gte, left, right),
        FilterOp::Add => Expression::Arithmetic(Arithmetic::Add, left, right),
        FilterOp::Sub => Expression::Arithmetic(Arithmetic::Sub, left, right),
        FilterOp::Mul => Expression::Arithmetic(Arithmetic::Mul, left, right),
        FilterOp::Div => Expression::Arithmetic(Arithmetic::Div, left, right),
        FilterOp::Mod => Expression::Arithmetic(Arithmetic::Mod, left, right),
        FilterOp::And | FilterOp::Or | FilterOp::Neg | FilterOp::Not => {
            return Err(invalid("filter expression arity"))
        }
    })
}

impl TryFrom<PlanSpec> for storage::Plan {
    type Error = Failure;

    fn try_from(spec: PlanSpec) -> Result<Self, Failure> {
        let count = |value: u32| usize::try_from(value).unwrap_or(usize::MAX);
        Ok(Self {
            table: spec.table,
            index: spec.index,
            bounds: bounds(spec.bounds),
            order: match spec.order {
                crate::Order::Asc => storage::Order::Asc,
                crate::Order::Desc => storage::Order::Desc,
            },
            after: spec.after.map(key),
            merge: spec.merge,
            filters: spec
                .filters
                .into_iter()
                .map(expression)
                .collect::<Result<_, _>>()?,
            declared: spec.declared,
            staged: spec
                .staged
                .into_iter()
                .map(|row| match row.fields {
                    Value::Object(fields) => Ok(storage::StagedRow {
                        id: row.id,
                        creation_time: row.creation_time,
                        fields,
                        key: key(row.key),
                    }),
                    _ => Err(invalid("staged row")),
                })
                .collect::<Result<_, _>>()?,
            shadowed: spec.shadowed,
            take: count(spec.take),
            page: spec.page.map(|limits| storage::PageLimits {
                rows: limits.rows.map(count),
                bytes: limits.bytes.map(count),
                pinned: limits.pinned,
            }),
            end: spec.end.map(key),
            budget: storage::Budget {
                rows: count(spec.budget_rows),
                bytes: count(spec.budget_bytes),
            },
            hosted: count(spec.hosted),
        })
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
        Self {
            table: spec.table,
            index: spec.index,
            query: spec.query,
            ..Self::default()
        }
        .overlaid(spec.overlay)
        .ok_or_else(|| invalid("search overlay"))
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
            value,
            group,
        } = op;
        Ok(Self {
            row: row(table, id),
            field,
            seed: Some(seed),
            operation: storage::MergeOperation::Value {
                value,
                group: Some(group),
            },
        })
    }
}

fn operations(ops: Vec<MergeOp>) -> Result<Vec<storage::MergeOp>, Failure> {
    ops.into_iter().map(TryInto::try_into).collect()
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
        })
    }
}

impl Walk {
    /// The storage walk this one names, borrowing its id.
    fn storage(&self) -> storage::Walk<'_> {
        storage::Walk {
            created: self.created,
            order: match self.order {
                crate::Order::Asc => storage::Order::Asc,
                crate::Order::Desc => storage::Order::Desc,
            },
            time: self.time,
            id: self.id.as_deref(),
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
            "running" => crate::ScheduledState::Running,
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
        Ok(Self {
            doc_writes: batch
                .doc_writes
                .into_iter()
                .map(|write| {
                    Ok(storage::DocWrite {
                        data: document(write.data)?,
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
            merge_ops: operations(batch.merge_ops)?,
            merge_seeds: batch
                .merge_seeds
                .into_iter()
                .map(|seed| storage::MergeSeed {
                    row: row(seed.table, seed.id),
                    field: seed.field,
                    plan: seed.plan,
                })
                .collect(),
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
            completes: batch.completes.map(|completion| storage::JobCompletion {
                job_id: completion.job_id,
                now_ms: completion.now_ms,
            }),
            cancels: batch
                .cancels
                .into_iter()
                .map(|cancel| storage::JobCompletion {
                    job_id: cancel.job_id,
                    now_ms: cancel.now_ms,
                })
                .collect(),
            file_deletes: batch.file_deletes,
            commit_ts_doc_writes,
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
    push: Option<(Vec<u8>, i64)>,
    include_changes: bool,
}

impl TryFrom<Commit> for storage::CommitOptions {
    type Error = Failure;

    fn try_from(commit: Commit) -> Result<Self, Failure> {
        let (push, push_now_ms) = commit.push.unzip();
        Self::decode(
            commit.source.map(crate::Source::text),
            commit.mutation_id,
            commit.mutation_name,
            commit.mutation_args,
            commit.mutation_result,
            push,
            push_now_ms,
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
            assigned: result
                .assigned
                .into_iter()
                .map(|assigned| crate::AssignedId {
                    table: assigned.table,
                    id: assigned.row_id,
                    field: assigned.field,
                    path: assigned
                        .path
                        .into_iter()
                        .map(|step| match step {
                            storage::PathStep::Index(index) => crate::PathStep::Index { index },
                            storage::PathStep::Key(key) => crate::PathStep::Key { key },
                        })
                        .collect(),
                    item_id: assigned.id,
                })
                .collect(),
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
                            row: change.row,
                        })
                    })
                    .collect::<Result<_, Failure>>()?
            } else {
                Vec::new()
            },
            commit_seq: result.commit_seq,
            maintenance: frames(result.maintenance),
            commit_ts: result.commit_ts,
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
            let mut merge_fields = Vec::new();
            for field in table.merge_fields.unwrap_or_default() {
                merge_fields.push(match field {
                    crate::MergeFieldDef::Text {
                        field,
                        optional,
                        shape,
                    } => storage::MergeFieldDef {
                        shape,
                        ..merge_field(field, storage::MergeFieldKind::Text, optional)
                    },
                    crate::MergeFieldDef::Count { field, optional } => {
                        merge_field(field, storage::MergeFieldKind::Count, optional)
                    }
                    crate::MergeFieldDef::Doc {
                        field,
                        optional,
                        projection,
                        shape,
                    } => storage::MergeFieldDef {
                        projection: Some(projection),
                        shape,
                        ..merge_field(field, storage::MergeFieldKind::Doc, optional)
                    },
                    crate::MergeFieldDef::Set {
                        field,
                        optional,
                        member,
                    } => storage::MergeFieldDef {
                        member: Some(member),
                        ..merge_field(field, storage::MergeFieldKind::Set, optional)
                    },
                });
            }
            tables.push(storage::TableDef {
                search_indexes,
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
            });
        }
        Ok(Self {
            hash: schema.hash,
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
        member: None,
        shape: None,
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

/// A stage or content id as the store keys it: the call table carries it as an `i64`, and the
/// store mints them counting up from one.
fn content(id: i64) -> Result<u64, StorageError> {
    u64::try_from(id)
        .map_err(|_| StorageError::InvalidArgument(format!("{id} names no file content")))
}

/// A stage or content id as the call table carries it.
fn content_id(id: u64) -> i64 {
    i64::try_from(id).unwrap_or(i64::MAX)
}

/// A chunk's or file's byte count as the call table carries it, saturating past what it holds.
fn bytes(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

impl From<storage::ResultEntry> for ResultEntry {
    fn from(entry: storage::ResultEntry) -> Self {
        Self {
            key: entry.key,
            skeleton: entry.skeleton,
            rows: entry
                .rows
                .into_iter()
                .map(|row| ResultRow {
                    path: row.path,
                    table: row.table,
                    row_id: row.row_id,
                })
                .collect(),
            members: entry
                .members
                .into_iter()
                .map(|member| ResultMember {
                    table: member.table,
                    row_id: member.server_document_id,
                })
                .collect(),
            skeleton_hash: hex(&entry.skeleton_hash),
        }
    }
}

/// A digest as the lowercase hex the binding carries it in.
fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

impl TryFrom<storage::MutationRecord> for MutationRecord {
    type Error = Failure;

    fn try_from(record: storage::MutationRecord) -> Result<Self, Failure> {
        Ok(Self {
            data: record.data,
            error: record.error,
            mutation_id: record.mutation_id,
            result: record.result,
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
        args: call.args,
        mutation_id: call.mutation_id,
        name: call.name,
    }
}

impl From<OriginCursor> for storage::OriginCursor {
    fn from(cursor: OriginCursor) -> Self {
        Self {
            identity_key: cursor.identity_key,
            kind: cursor.kind,
            record_key: cursor.record_key,
        }
    }
}

impl From<storage::OriginCursor> for OriginCursor {
    fn from(cursor: storage::OriginCursor) -> Self {
        Self {
            identity_key: cursor.identity_key,
            kind: cursor.kind,
            record_key: cursor.record_key,
        }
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
        let gate = options.gate;
        for write in &batch.doc_writes {
            sized(&write.data, self.id().hosted().length(&write.table)?)?;
        }
        let batch = batch.try_into()?;
        let options = options.try_into()?;
        let result = self.doc().commit(batch, &options)?;
        // The committing mutation's hold ends in its commit's job, so its caller never waits a
        // second store job, behind the maintenance step the commit paid for, to release it.
        if gate {
            self.gate().delete();
        }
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

    fn identity_write(&self, identity_key: String, identity: Option<Value>) -> Result<(), Failure> {
        Ok(self.identity().write(&identity_key, identity.as_ref())?)
    }

    fn migration_prepare(&self, schema: Schema) -> Result<MigrationCandidate, Failure> {
        let candidate = self.migration().prepare(&schema.try_into()?)?;
        Ok(MigrationCandidate {
            active_generation: candidate.active_generation,
            candidate_generation: candidate.candidate_generation,
            cleanup_generation: candidate.cleanup_generation,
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

    fn migration_finalize(&self, schema: Schema, generation: i64) -> Result<(), Failure> {
        Ok(self.migration().finalize(&schema.try_into()?, generation)?)
    }

    fn migration_cutover(&self, schema: Schema, generation: i64) -> Result<(), Failure> {
        Ok(self.migration().cutover(&schema.try_into()?, generation)?)
    }

    fn migration_delete(&self, generation: i64) -> Result<MigrationStep, Failure> {
        Ok(step(self.migration().delete().step(generation)?))
    }

    fn migration_policy_read(&self, generation: i64) -> Result<QueuePolicyState, Failure> {
        let state = self.migration().policy().read(generation)?;
        Ok(QueuePolicyState {
            done: state.done,
            state: state.state,
            cursor: state.cursor.map(Into::into),
        })
    }

    fn migration_policy_write(
        &self,
        generation: i64,
        policy: QueuePolicy,
    ) -> Result<bool, Failure> {
        let policy = storage::QueuePolicy {
            collect_complete: policy.collect_complete,
            cursor: policy.cursor.map(Into::into),
            thresholds: policy
                .thresholds
                .into_iter()
                .map(|threshold| (threshold.identity_key, threshold.commit_seq))
                .collect(),
        };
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
        let cursor = cursor.map(storage::OriginCursor::from);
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
            cursor: page.cursor.map(Into::into),
        })
    }

    fn mutation_cache_read(
        &self,
        call_: MutationCall,
        owner: String,
    ) -> Result<MutationRecord, Failure> {
        self.mutation()
            .cache()
            .read(&call(call_), &owner)?
            .try_into()
    }

    fn mutation_fail(&self, mutation_id: String, error: String) -> Result<(), Failure> {
        Ok(self.mutation().fail(&mutation_id, &error)?)
    }

    fn mutation_receipt_delete(
        &self,
        owner: String,
        mutation_ids: Vec<String>,
    ) -> Result<(), Failure> {
        Ok(self.mutation().receipt().delete(&owner, &mutation_ids)?)
    }

    fn mutation_receipt_clear(&self, owner: String) -> Result<(), Failure> {
        Ok(self.mutation().receipt().clear(&owner)?)
    }

    fn mutation_owners_read(&self) -> Result<Vec<String>, Failure> {
        Ok(self.mutation().receipt().owners()?)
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

    fn doc_version_read(&self, table: String, id: String) -> Result<Option<i64>, Failure> {
        Ok(self.doc().version().read(&table, &id)?)
    }

    fn doc_page_read(&self, spec: ReadSpec) -> Result<Page, Failure> {
        self.doc().page().read(&spec.try_into()?)?.try_into()
    }

    fn doc_plan_read(&self, spec: PlanSpec) -> Result<PlanPage, Failure> {
        let answer = self.doc().plan().read(&spec.try_into()?)?;
        let count = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
        Ok(PlanPage {
            page: answer.page.try_into()?,
            order: answer.order,
            staged: count(answer.staged),
            read: count(answer.read),
            bytes: count(answer.bytes),
            scanned: count(answer.scanned),
            after: answer.after.map(scalars),
            exhausted: answer.exhausted,
            cut: answer.cut,
            last: answer.last.map(scalars),
            middle: answer.middle.map(scalars),
            disclosed: answer.disclosed,
        })
    }

    fn doc_count_read(&self, spec: CountSpec) -> Result<Option<i64>, Failure> {
        Ok(self.doc().count().read(&spec.into())?)
    }

    fn doc_search_read(
        &self,
        spec: SearchSpec,
        rows: u32,
        merge: Option<Vec<String>>,
    ) -> Result<SearchRanked, Failure> {
        let read = self.doc().search().read(
            &spec.try_into()?,
            usize::try_from(rows).unwrap_or(usize::MAX),
            merge.as_deref(),
        )?;
        Ok(SearchRanked {
            ids: read.ids,
            scores: read.scores,
            times: read.times,
            capped: read.capped,
            version: read.version,
            page: read.page.try_into()?,
        })
    }

    fn doc_search_rows_read(
        &self,
        table: String,
        ids: Vec<String>,
        times: Vec<f64>,
        version: i64,
        merge: Option<Vec<String>>,
    ) -> Result<Option<Page>, Failure> {
        if ids.len() != times.len() {
            return Err(StorageError::Unsatisfiable(
                "a search's rows name each id with its creation time".to_owned(),
            )
            .into());
        }
        let rows = ids.into_iter().zip(times).collect::<Vec<_>>();
        self.doc()
            .search()
            .rows(&table, &rows, version, merge.as_deref())?
            .map(Page::try_from)
            .transpose()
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
        Ok(self.remote().doc().base(&table, &id)?)
    }

    fn doc_rows_read(
        &self,
        table: String,
        ids: Vec<String>,
        times: Vec<f64>,
        merge: Vec<String>,
    ) -> Result<Page, Failure> {
        if ids.len() != times.len() {
            return Err(StorageError::Unsatisfiable(
                "a read of rows names each id with its creation time".to_owned(),
            )
            .into());
        }
        let rows = ids.into_iter().zip(times).collect::<Vec<_>>();
        Page::try_from(self.doc().rows(&table, &rows, &merge)?)
    }

    fn doc_held(
        &self,
        table: String,
        id: String,
        fields: Vec<String>,
    ) -> Result<Vec<String>, Failure> {
        Ok(self.doc().held(&table, &id, fields)?)
    }

    fn merge_manifest_read(&self, field: FieldRef) -> Result<Option<Manifest>, Failure> {
        Ok(self
            .merge()
            .manifest()
            .read(&field.at())?
            .map(|manifest| Manifest {
                accepted_cursor: manifest.accepted_cursor,
            }))
    }

    fn merge_field_has(&self, field: FieldRef) -> Result<bool, Failure> {
        Ok(self.merge().field(field.at()).has_pending()?)
    }

    fn merge_field_read_batch(
        &self,
        field: FieldRef,
        requests: Vec<MergeRead>,
    ) -> Result<Vec<ReadAnswer>, Failure> {
        Ok(self
            .merge()
            .materialized()
            .read_batch(
                &field.at(),
                requests.into_iter().map(merge_read).collect(),
                &Shipped,
            )?
            .into_iter()
            .map(|answer| match answer {
                Ok(answer) => read_answer(answer),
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
        })
    }

    fn wal_fence_write(&self) -> Result<(), Failure> {
        Ok(self.wal().fence_write()?)
    }

    fn gate_write(&self) -> Result<(), Failure> {
        self.gate().write();
        Ok(())
    }

    fn gate_delete(&self) -> Result<(), Failure> {
        self.gate().delete();
        Ok(())
    }

    fn maintenance_wake(&self, reason: MaintenanceWake) -> Result<u32, Failure> {
        let reason = match reason {
            MaintenanceWake::Commit => storage::MaintenanceWake::Commit,
            MaintenanceWake::Idle => storage::MaintenanceWake::Idle,
        };
        Ok(frames(self.maintenance().wake(reason)?))
    }

    fn maintenance_step(&self, budget: u32) -> Result<MaintenanceStep, Failure> {
        let step = self.maintenance().step(u64::from(budget))?;
        Ok(MaintenanceStep {
            frames: frames(step.frames),
            remaining: frames(step.remaining),
            next: frames(step.next),
        })
    }

    fn filter_read(
        &self,
        filters: Vec<FilterExpr>,
        rows: Vec<Value>,
    ) -> Result<Vec<bool>, Failure> {
        let expressions = filters
            .into_iter()
            .map(expression)
            .collect::<Result<Vec<_>, _>>()?;
        let filters = storage::query::Filters::new(&expressions, &[]);
        rows.iter()
            .map(|row| match row {
                Value::Object(document) => filters
                    .admits(document)
                    .map_err(|refused| StorageError::Convex(refused.0).into()),
                _ => Err(invalid("filtered row")),
            })
            .collect()
    }

    fn doc_step(&self) -> Result<u32, Failure> {
        Ok(u32::try_from(self.doc().step()).unwrap_or(u32::MAX))
    }

    fn maintenance_due(&self) -> Result<u32, Failure> {
        Ok(frames(self.maintenance().due()))
    }

    fn result_read(&self, key: String) -> Result<Option<ResultEntry>, Failure> {
        Ok(self.result().read(&key)?.map(Into::into))
    }

    fn result_since(
        &self,
        key: String,
        known: Option<Vec<u8>>,
    ) -> Result<Option<ResultSince>, Failure> {
        Ok(self
            .result()
            .since(&key, known.as_deref())?
            .map(|since| ResultSince {
                digest: since.digest.to_vec(),
                entry: since.entry.map(Into::into),
            }))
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

    fn id_pending(&self, table: String, local_id: String) -> Result<bool, Failure> {
        Ok(self.id().pending(&table, &local_id)?)
    }

    fn id_hosted_read(
        &self,
        table: String,
        convex_id: String,
    ) -> Result<Option<IdMapping>, Failure> {
        Ok(self.id().hosted().read(&table, &convex_id)?.map(Into::into))
    }

    fn id_hosted_peek(
        &self,
        table: String,
        convex_id: String,
    ) -> Result<Option<IdMapping>, Failure> {
        self.id_hosted_read(table, convex_id)
    }

    fn id_hosted_any(&self, table: String) -> Result<Option<String>, Failure> {
        Ok(self.id().hosted().any(&table)?)
    }

    fn id_hosted_length(&self, table: String) -> Result<u32, Failure> {
        let length = self.id().hosted().length(&table)?;
        u32::try_from(length).map_err(|_| invalid("hosted id length"))
    }

    fn id_list(
        &self,
        table: String,
        after: Option<String>,
        limit: u32,
    ) -> Result<Vec<IdMapping>, Failure> {
        Ok(self
            .id()
            .page(&table, after.as_deref(), limit as usize)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    fn file_stage(&self) -> Result<FileStage, Failure> {
        let stage = self.stage().open()?;
        Ok(FileStage {
            stage: content_id(stage.stage),
            chunk: bytes(stage.chunk),
        })
    }

    fn file_append(&self, stage: i64, piece: Vec<u8>) -> Result<(), Failure> {
        Ok(self.stage().append(content(stage)?, &piece)?)
    }

    fn file_discard(&self, stage: i64) -> Result<(), Failure> {
        Ok(self.stage().discard(content(stage)?)?)
    }

    fn file_write(&self, stage: i64, input: FileStoreInput) -> Result<FileMetadata, Failure> {
        Ok(self.file().write(content(stage)?, input.into())?.into())
    }

    fn file_body(&self, sha256: String) -> Result<Option<FileBody>, Failure> {
        Ok(self.file().body(&sha256)?.map(|body| FileBody {
            content: content_id(body.content),
            size: content_id(body.size),
            chunk: bytes(body.chunk),
        }))
    }

    fn file_chunk(&self, content_id: i64, index: u32) -> Result<Option<Vec<u8>>, Failure> {
        Ok(self.file().chunk(content(content_id)?, index)?)
    }

    fn file_read(&self, storage_id: String) -> Result<Option<FileMetadata>, Failure> {
        Ok(self.file().read(&storage_id)?.map(Into::into))
    }

    fn file_delete(&self, storage_id: String) -> Result<(), Failure> {
        Ok(self.file().delete(&storage_id)?)
    }

    fn file_waiting(&self) -> Result<bool, Failure> {
        Ok(self.file().waiting()?)
    }

    fn file_list(&self, walk: Walk) -> Result<Vec<FileMetadata>, Failure> {
        Ok(self
            .file()
            .page(&walk.storage())?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    fn upload_list(
        &self,
        after: Option<String>,
        limit: u32,
    ) -> Result<Vec<PendingUpload>, Failure> {
        Ok(self
            .upload()
            .page(after.as_deref(), limit as usize)?
            .into_iter()
            .map(|upload| PendingUpload {
                state: match upload.lease {
                    storage::Lease::Held { .. } => crate::UploadState::Claimed,
                    storage::Lease::Free => crate::UploadState::Pending,
                },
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

    fn schedule_list(&self, walk: Walk) -> Result<Vec<ScheduledJob>, Failure> {
        self.schedule()
            .page(&walk.storage())?
            .into_iter()
            .map(TryInto::try_into)
            .collect()
    }

    fn schedule_job_read(&self, job_id: String) -> Result<Option<ScheduledJob>, Failure> {
        job(self.schedule().read(&job_id)?)
    }

    fn schedule_wake_read(&self, local: bool) -> Result<Option<i64>, Failure> {
        Ok(self.schedule().wake(local)?)
    }

    fn schedule_lease_write(
        &self,
        now_ms: i64,
        local: bool,
    ) -> Result<Option<ScheduledJob>, Failure> {
        job(self.schedule().lease().write(now_ms, local)?)
    }

    fn schedule_complete(
        &self,
        job_id: String,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, Failure> {
        job(self.schedule().complete(&job_id, now_ms)?)
    }

    fn schedule_fail(
        &self,
        job_id: String,
        now_ms: i64,
        error: String,
    ) -> Result<Option<ScheduledJob>, Failure> {
        job(self.schedule().fail(&job_id, now_ms, &error)?)
    }

    fn schedule_cancel(
        &self,
        job_id: String,
        now_ms: i64,
        local: bool,
    ) -> Result<Option<ScheduledJob>, Failure> {
        job(self.schedule().cancel(&job_id, now_ms, local)?)
    }

    fn fence_write(&self, floor: Option<String>) -> Result<String, Failure> {
        Ok(self.fence().write(floor.as_deref())?)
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
        Ok(Self {
            shape: page.shape,
            rows: page.rows,
            cursor: page.cursor,
            versions: page.versions,
        })
    }
}

fn container_kind(kind: ContainerKind) -> storage::ContainerKind {
    match kind {
        ContainerKind::Cell => storage::ContainerKind::Cell,
        ContainerKind::Count => storage::ContainerKind::Count,
        ContainerKind::Set => storage::ContainerKind::Set,
        ContainerKind::Map => storage::ContainerKind::Map,
        ContainerKind::Sequence => storage::ContainerKind::Sequence,
        ContainerKind::Text => storage::ContainerKind::Text,
        ContainerKind::Tree => storage::ContainerKind::Tree,
    }
}

fn kind_of(kind: storage::ContainerKind) -> ContainerKind {
    match kind {
        storage::ContainerKind::Cell => ContainerKind::Cell,
        storage::ContainerKind::Count => ContainerKind::Count,
        storage::ContainerKind::Set => ContainerKind::Set,
        storage::ContainerKind::Map => ContainerKind::Map,
        storage::ContainerKind::Sequence => ContainerKind::Sequence,
        storage::ContainerKind::Text => ContainerKind::Text,
        storage::ContainerKind::Tree => ContainerKind::Tree,
    }
}

fn token(token: Token) -> storage::MergeToken {
    storage::MergeToken {
        bytes: token.bytes,
        key: token.key,
    }
}

fn token_of(token: storage::MergeToken) -> Token {
    Token {
        bytes: token.bytes,
        key: token.key,
    }
}

fn pagination(pagination: MergePagination) -> storage::MergeReadPagination {
    storage::MergeReadPagination {
        num_items: usize::try_from(pagination.num_items).unwrap_or(usize::MAX),
        cursor: pagination.cursor,
    }
}

/// A read as the store takes it: a locate reads a text, and a tree's list names its parent.
fn merge_read(read: MergeRead) -> storage::MergeRead {
    let reference = |reference: Option<MergeRef>| {
        reference.map(|reference| (token(reference.id), container_kind(reference.kind)))
    };
    match read {
        MergeRead::List {
            kind,
            r#ref,
            pagination: page,
        } => storage::MergeRead {
            kind: container_kind(kind),
            reference: reference(r#ref),
            method: storage::MergeReadMethod::List(pagination(page)),
        },
        MergeRead::TreeList {
            r#ref,
            parent_node_id,
            pagination: page,
        } => storage::MergeRead {
            kind: storage::ContainerKind::Tree,
            reference: reference(r#ref),
            method: storage::MergeReadMethod::TreeList {
                parent: parent_node_id.map(token),
                pagination: pagination(page),
            },
        },
        MergeRead::Locate { r#ref, index } => storage::MergeRead {
            kind: storage::ContainerKind::Text,
            reference: reference(r#ref),
            method: storage::MergeReadMethod::Locate(index),
        },
        MergeRead::Carried { r#ref, index } => storage::MergeRead {
            kind: storage::ContainerKind::Text,
            reference: reference(r#ref),
            method: storage::MergeReadMethod::Carried(index),
        },
    }
}

fn merge_value(value: storage::MergeValue) -> MergeValue {
    match value {
        storage::MergeValue::Null => MergeValue::Null,
        storage::MergeValue::Boolean { value } => MergeValue::Boolean { value },
        storage::MergeValue::String { value } => MergeValue::String { value },
        storage::MergeValue::Integer { value } => MergeValue::Integer { value },
        storage::MergeValue::Float { bits } => MergeValue::Float { bits },
        storage::MergeValue::Bytes { base64 } => MergeValue::Bytes { base64 },
        storage::MergeValue::Container { id, kind } => MergeValue::Container {
            id: token_of(id),
            kind: kind_of(kind),
        },
        storage::MergeValue::Array { items } => MergeValue::Array {
            items: items.into_iter().map(merge_value).collect(),
        },
        storage::MergeValue::Object { entries } => MergeValue::Object {
            entries: entries
                .into_iter()
                .map(|entry| MergeEntry {
                    key: entry.key,
                    value: merge_value(entry.value),
                })
                .collect(),
        },
    }
}

fn map_entry(entry: storage::MergeReadMapEntry) -> MapEntry {
    MapEntry {
        key: entry.key,
        operation_id: token_of(entry.operation_id),
        value: merge_value(entry.value),
    }
}

fn sequence_entry(entry: storage::MergeReadSequenceEntry) -> SequenceEntry {
    SequenceEntry {
        id: token_of(entry.id),
        position_id: token_of(entry.position_id),
        value: merge_value(entry.value),
    }
}

fn tree_entry(entry: storage::MergeReadTreeEntry) -> TreeEntry {
    TreeEntry {
        id: token_of(entry.id),
        parent_node_id: entry.parent_node_id.map(token_of),
        position_id: token_of(entry.position_id),
        value: merge_value(entry.value),
    }
}

/// A merge read's page items measured as the generated codec writes them into the answer.
struct Shipped;

impl Shipped {
    fn measured(encode: &dyn Fn(&mut Writer)) -> usize {
        let mut size = Writer::measure();
        encode(&mut size);
        size.size()
    }
}

impl storage::PageBytes for Shipped {
    fn map(&self, entry: &storage::MergeReadMapEntry) -> usize {
        let entry = map_entry(entry.clone());
        Self::measured(&|out| entry.encode(out))
    }

    fn sequence(&self, entry: &storage::MergeReadSequenceEntry) -> usize {
        let entry = sequence_entry(entry.clone());
        Self::measured(&|out| entry.encode(out))
    }

    fn tree(&self, entry: &storage::MergeReadTreeEntry) -> usize {
        let entry = tree_entry(entry.clone());
        Self::measured(&|out| entry.encode(out))
    }
}

fn read_answer(answer: storage::MergeReadAnswer) -> ReadAnswer {
    match answer {
        storage::MergeReadAnswer::Map(page) => ReadAnswer::Map {
            page: page.page.into_iter().map(map_entry).collect(),
            is_done: page.is_done,
            continue_cursor: page.continue_cursor,
        },
        storage::MergeReadAnswer::Sequence(page) => ReadAnswer::Sequence {
            page: page.page.into_iter().map(sequence_entry).collect(),
            is_done: page.is_done,
            continue_cursor: page.continue_cursor,
        },
        storage::MergeReadAnswer::Tree(page) => ReadAnswer::Tree {
            page: page.page.into_iter().map(tree_entry).collect(),
            is_done: page.is_done,
            continue_cursor: page.continue_cursor,
        },
        storage::MergeReadAnswer::Scalar(scalar) => ReadAnswer::Scalar {
            scalar: scalar.map(|scalar| TextScalar {
                id: ScalarId {
                    bytes: scalar.id.bytes,
                    key: scalar.id.key,
                    operation_id: token_of(scalar.id.operation_id),
                    scalar_offset: u32::from(scalar.id.scalar_offset),
                },
                value: scalar.value.to_string(),
            }),
        },
        storage::MergeReadAnswer::Keys(keys) => ReadAnswer::Keys { keys },
    }
}
