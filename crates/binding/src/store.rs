//! The store answering the call table: each operation's arguments converted to the storage
//! view's own values and its answer back to the declared type.

use storage::{EmbeddedStore, StorageError};

use crate::Value;
use crate::{
    Bound, CountSpec, DispositionWrite, DocReadAnswer, DocReadRequest, Failure, FieldPlace,
    FileBody, FileMetadata, FileStage, FileStoreInput, FilterExpr, Handler, IdMapping,
    IdentityState, JobCompletion, MaintenanceStep, MaintenanceWake, MigrationCandidate,
    MigrationStep, MutationRecord, OriginCursor, OriginPage, Page, PendingUpload, PlanPage,
    PlanSpec, QueuePolicy, QueuePolicyState, ReadSpec, Reply, ResultEntry, ResultField,
    ResultMember, ResultRow, ResultSince, Row, RunChange, RunFinish, RunFinished, RunRoom, RunRow,
    RunStart, RunStarted, RunWrite, RunWritten, Scalar, ScheduledJob, Schema, SearchRanked,
    SearchSpec, Walk,
};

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

impl<'a> TryFrom<SearchSpec<'a>> for storage::SearchSpec<'a> {
    type Error = Failure;

    fn try_from(spec: SearchSpec<'a>) -> Result<Self, Failure> {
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
            fields: entry
                .fields
                .into_iter()
                .map(|field| ResultField {
                    path: field.path,
                    table: field.table,
                    row_id: field.row_id,
                    field: field.field,
                    seq: i64::try_from(field.seq).unwrap_or(i64::MAX),
                    at: field.at,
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
            skeleton_hash: value::Hex::encode(&entry.skeleton_hash),
        }
    }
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

fn completion(completion: JobCompletion) -> storage::JobCompletion {
    storage::JobCompletion {
        job_id: completion.job_id,
        now_ms: completion.now_ms,
    }
}

fn job(job: Option<storage::ScheduledJob>) -> Result<Option<ScheduledJob>, Failure> {
    job.map(TryInto::try_into).transpose()
}

impl Handler for EmbeddedStore {
    fn setup(&self, schema: Schema) -> Result<(), Failure> {
        Ok(EmbeddedStore::setup(self, &schema.try_into()?)?)
    }

    fn clear(&self) -> Result<(), Failure> {
        Ok(self.identity().clear()?)
    }

    fn clock_read(&self) -> Result<f64, Failure> {
        Ok(self.clock().read()?)
    }

    fn clock_commit_read(&self) -> Result<i64, Failure> {
        Ok(self.clock().commit()?)
    }

    fn deployment_read(&self) -> Result<Option<Value>, Failure> {
        Ok(self.deployment().read()?)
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
        ids: Vec<String>,
        merge: Option<Vec<String>>,
        early: Option<bool>,
    ) -> Result<Page, Failure> {
        self.doc()
            .read(&table, &ids, merge.as_deref(), early == Some(true))?
            .try_into()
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
        spec: SearchSpec<'_>,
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

    fn doc_shape_read(&self, shape: u32) -> Result<Vec<String>, Failure> {
        Ok(self.doc().names(shape)?)
    }

    fn doc_held(
        &self,
        table: String,
        ids: Vec<String>,
        fields: Vec<String>,
    ) -> Result<Vec<bool>, Failure> {
        Ok(self.doc().held(&table, &ids, &fields)?)
    }

    fn wal_fence_write(&self) -> Result<(), Failure> {
        Ok(self.wal().fence_write()?)
    }

    fn run_start(&self, start: RunStart) -> Result<RunStarted, Failure> {
        let started = self.run().start(storage::RunStart {
            device: start.device,
            args: start.args,
            call: start.call.map(|call| storage::RunCall {
                mutation_id: call.mutation_id,
                name: call.name,
                owner: call.owner,
            }),
            push: start.push.map(|push| storage::RunPush {
                mutation_id: push.mutation_id,
                function: push.function,
                seed: push.seed,
                id_paths: push.id_paths,
                schema_hash: push.schema_hash,
                module_graph_hash: push.module_graph_hash,
            }),
        })?;
        Ok(RunStarted {
            time: started.time,
            receipt: started.receipt.map(TryInto::try_into).transpose()?,
        })
    }

    fn run_read(
        &self,
        table: String,
        id: String,
        tracked: bool,
    ) -> Result<Option<RunRow>, Failure> {
        Ok(self.run().read(&table, &id, tracked)?.map(|row| RunRow {
            row: row.row.into(),
            size: bytes(row.size),
        }))
    }

    fn run_write(
        &self,
        write: RunWrite,
        room: RunRoom,
        value: &[u8],
    ) -> Result<RunWritten, Failure> {
        let write = match write {
            RunWrite::Insert { table, id, root } => storage::RunWrite::Insert { table, id, root },
            RunWrite::Patch {
                table,
                id,
                unset,
                time,
                root,
            } => storage::RunWrite::Patch {
                table,
                id,
                unset,
                time,
                root,
            },
            RunWrite::Replace {
                table,
                id,
                time,
                root,
            } => storage::RunWrite::Replace {
                table,
                id,
                time,
                root,
            },
            RunWrite::Delete { table, id, root } => storage::RunWrite::Delete { table, id, root },
            RunWrite::Alias {
                table,
                id,
                convex_id,
            } => {
                self.run().alias(&table, &id, &convex_id)?;
                return Ok(RunWritten {
                    read: 0,
                    written: 0,
                });
            }
        };
        let room = storage::RunRoom {
            read: usize::try_from(room.read).unwrap_or(usize::MAX),
            written: usize::try_from(room.written).unwrap_or(usize::MAX),
        };
        let written = self.run().write(&write, room, value)?;
        Ok(RunWritten {
            read: bytes(written.read),
            written: bytes(written.written),
        })
    }

    fn run_mark(&self) -> Result<u32, Failure> {
        Ok(self.run().mark()?)
    }

    fn run_rewind(&self, mark: u32) -> Result<(), Failure> {
        Ok(self.run().rewind(mark)?)
    }

    fn run_finish(&self, finish: RunFinish) -> Result<RunFinished, Failure> {
        let finish = match finish {
            RunFinish::Threw { error } => storage::RunFinish::Threw { error },
            RunFinish::Returned {
                result,
                commit_ts,
                effects,
                changes,
            } => storage::RunFinish::Returned {
                result,
                commit_ts,
                changes,
                effects: storage::RunEffects {
                    schedules: effects
                        .schedules
                        .into_iter()
                        .map(TryInto::try_into)
                        .collect::<Result<_, Failure>>()?,
                    cancels: effects.cancels.into_iter().map(completion).collect(),
                    file_deletes: effects.file_deletes,
                    completes: effects.completes.map(completion),
                    uploads: effects.uploads,
                    checkpoints: effects
                        .checkpoints
                        .into_iter()
                        .map(|checkpoint| storage::push::Checkpoint {
                            operation: checkpoint.operation,
                            table: checkpoint.table,
                            row_id: checkpoint.row_id,
                            rev_id: checkpoint.rev_id,
                            revision: checkpoint.revision,
                            id_paths: checkpoint.id_paths,
                        })
                        .collect(),
                },
            },
        };
        let finished = self.run().finish(finish)?;
        Ok(RunFinished {
            commit_seq: finished.commit_seq,
            commit_ts: finished.commit_ts,
            changes: finished
                .changes
                .into_iter()
                .map(|change| RunChange {
                    op: match change.op {
                        storage::RowChangeOp::Write => crate::ChangeOp::Write,
                        storage::RowChangeOp::Delete => crate::ChangeOp::Delete,
                    },
                    table: change.table,
                    id: change.id,
                    row: change.row,
                    fields: change.fields,
                })
                .collect(),
            changed_tables: finished.changed_tables,
            maintenance: frames(finished.maintenance),
        })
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
        Ok(u32::try_from(storage::STEP).unwrap_or(u32::MAX))
    }

    fn result_read(&self, key: String) -> Result<Option<ResultEntry>, Failure> {
        Ok(self.result().read(&key)?.map(Into::into))
    }

    fn field_read(
        &self,
        table: String,
        id: String,
        field: String,
        seq: i64,
    ) -> Result<Option<Value>, Failure> {
        let seq = u64::try_from(seq).map_err(|_| invalid("a field's seq"))?;
        Ok(self.fields().canonical(&table, &id, &field, seq)?)
    }

    fn field_ahead(&self, places: Vec<FieldPlace>) -> Result<bool, Failure> {
        let places: Vec<_> = places
            .into_iter()
            .map(|place| (place.table, place.id, place.field))
            .collect();
        Ok(self.fields().ahead(&places)?)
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

    fn file_append(&self, stage: i64, piece: &[u8]) -> Result<(), Failure> {
        Ok(self.stage().append(content(stage)?, piece)?)
    }

    fn file_discard(&self, stage: i64) -> Result<(), Failure> {
        self.stage().discard(content(stage)?);
        Ok(())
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

    fn file_chunk(
        &self,
        content_id: i64,
        index: u32,
        reply: &mut Vec<u8>,
    ) -> Result<bool, Failure> {
        Ok(self
            .file()
            .read_chunk(content(content_id)?, index, reply, &mut Reply::head)?)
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
            records: row.row,
        }
    }
}

impl TryFrom<storage::Page> for Page {
    type Error = Failure;

    fn try_from(page: storage::Page) -> Result<Self, Failure> {
        Ok(Self {
            shape: page.shape,
            records: page.rows,
            next: page.next.map(scalars),
            versions: page.versions,
        })
    }
}
