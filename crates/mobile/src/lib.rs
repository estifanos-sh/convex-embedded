//! Mobile FFI host for the embedded store.
//!
//! The foreign-language layer owns opaque integer handles. A process registry resolves those
//! handles to stores, and every database operation is serialized through one FIFO worker.

mod dispatch;
mod ffi;
mod host;
#[cfg(target_os = "android")]
mod jni;
mod model;
mod remote;
#[cfg(feature = "testkit")]
pub mod testkit;
mod wire;

pub use ffi::{
    cem_bridge_contract_id, cem_buffer_free, cem_clock_read_value, cem_close, cem_open_path,
    cem_request, cem_storage_binding_contract_id, cem_wire_contract_id, CemBuffer,
};

use base64::Engine as _;
use std::collections::BTreeMap;

use storage::FieldAt;
use storage::{CommitResult, MergeMaterialization, ResultEntry, ScheduledJob};
use thiserror::Error;

use crate::wire::{Request, Response};

type BridgeResult<T> = Result<T, BridgeError>;

#[derive(Debug, Error)]
enum BridgeError {
    #[error("{0}")]
    Closed(String),
    #[error("{0}")]
    Host(String),
    #[error("{0}")]
    Protocol(String),
    #[error("{0}")]
    Remote(String),
    #[error("{0}")]
    RegisteredRemote(::remote::RemoteError),
    #[error("{0}")]
    Storage(storage::StorageError),
    #[error("JSON codec failed: {0}")]
    Json(#[from] serde_json::Error),
}

impl BridgeError {
    fn code(&self) -> &'static str {
        match self {
            Self::Closed(_) => "closed",
            Self::Host(_) => "host",
            Self::Protocol(_) | Self::Json(_) => "protocol",
            Self::Remote(_) => "remote",
            Self::RegisteredRemote(error) => error.code(),
            Self::Storage(error) => error.code(),
        }
    }

    fn marker(&self) -> String {
        format!("[convex-embedded:{}] {self}", self.code())
    }
}

impl From<storage::StorageError> for BridgeError {
    fn from(error: storage::StorageError) -> Self {
        Self::Storage(error)
    }
}

pub(crate) fn open_path(
    path: String,
    selector_key: Option<String>,
    default_identity_key: Option<String>,
) -> BridgeResult<u64> {
    host::open(path, selector_key, default_identity_key)
}

pub(crate) fn clock_read(handle: u64) -> BridgeResult<f64> {
    host::read(handle)?.clock_read()
}

pub(crate) fn close_handle(handle: u64) -> BridgeResult<()> {
    host::close(handle)
}

pub(crate) fn request_bytes(handle: u64, bytes: &[u8]) -> Vec<u8> {
    encoded_result((|| {
        let request = wire::decode_request(bytes)?;
        let host = host::read(handle)?;
        dispatch(handle, &host, &request)
    })())
}

fn encoded_result(result: BridgeResult<Response>) -> Vec<u8> {
    let response = match result {
        Ok(response) => response,
        Err(error) => Response::failure(&error),
    };
    wire::encode_response(&response)
}

pub(crate) type Operation = fn(&host::StoreHost, &Request) -> BridgeResult<Response>;

fn dispatch(_handle: u64, host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let Some(operation) = dispatch::operation(&request.operation) else {
        return Err(BridgeError::Protocol(format!(
            "unknown mobile store operation {}",
            request.operation
        )));
    };
    operation(host, request)
}

fn unit() -> BridgeResult<Response> {
    Response::value(&())
}

fn step_json(step: &storage::MigrationStep) -> BridgeResult<Response> {
    Response::value(&serde_json::to_string(&serde_json::json!({
        "done": step.done,
        "records": step.records,
    }))?)
}

fn setup(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (schema,): (storage::StoreSchema,) = wire::payload(request)?;
    let schema = model::schema(schema)?;
    host.run(move |store| store.setup(&schema))?;
    unit()
}

fn commit(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (batch, options): (storage::WriteBatch, Option<model::CommitOptions>) =
        wire::payload(request)?;
    let include_changes = options
        .as_ref()
        .and_then(|options| options.include_changes)
        .unwrap_or(true);
    let options = model::CommitOptions::decode(options)?;
    let result = host.run(move |store| store.doc().commit(batch, &options))?;
    Response::value(&commit_result(result, include_changes))
}

fn clear(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    host.run(|store| store.identity().clear())?;
    unit()
}

fn identity_read(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    let (identity_key, identity) = host.run(|store| store.identity().read())?;
    let identity = identity
        .as_deref()
        .map(serde_json::from_str::<serde_json::Value>)
        .transpose()?;
    Response::value(&serde_json::to_string(&serde_json::json!({
        "identity": identity,
        "identityKey": identity_key,
    }))?)
}

fn identity_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (identity_key, identity_json): (String, Option<String>) = wire::payload(request)?;
    host.run(move |store| {
        store
            .identity()
            .write(&identity_key, identity_json.as_deref())
    })?;
    unit()
}

fn migration_prepare(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (schema,): (storage::StoreSchema,) = wire::payload(request)?;
    let schema = model::schema(schema)?;
    let candidate = host.run(move |store| store.migration().prepare(&schema))?;
    Response::value(&serde_json::to_string(&present(serde_json::json!({
        "activeGeneration": candidate.active_generation,
        "candidateGeneration": candidate.candidate_generation,
        "cleanupGeneration": candidate.cleanup_generation,
        "sourceSchema": candidate.source_schema,
        "setupComplete": candidate.setup_complete,
        "sourceContractHash": candidate.source_contract_hash,
        "targetContractHash": candidate.target_contract_hash,
        "deletedGenerations": candidate.deleted_generations,
        "required": candidate.required,
        "resumed": candidate.resumed,
    })))?)
}

fn migration_copy(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (generation,): (i64,) = wire::payload(request)?;
    step_json(&host.run(move |store| store.migration().copy().step(generation))?)
}

fn migration_bind(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (schema, generation): (storage::StoreSchema, i64) = wire::payload(request)?;
    let schema = model::schema(schema)?;
    host.run(move |store| store.migration().bind(&schema, generation))?;
    unit()
}

fn migration_materialize(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (generation,): (i64,) = wire::payload(request)?;
    step_json(&host.run(move |store| store.migration().materialize().step(generation))?)
}

fn migration_unbind(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    host.run(|store| store.migration().unbind())?;
    unit()
}

fn migration_complete(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (generation,): (i64,) = wire::payload(request)?;
    host.run(move |store| store.migration().complete(generation))?;
    unit()
}

fn migration_finalize(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (schema, generation): (storage::StoreSchema, i64) = wire::payload(request)?;
    let schema = model::schema(schema)?;
    host.run(move |store| store.migration().finalize(&schema, generation))?;
    unit()
}

fn migration_cutover(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (schema, generation): (storage::StoreSchema, i64) = wire::payload(request)?;
    let schema = model::schema(schema)?;
    host.run(move |store| store.migration().cutover(&schema, generation))?;
    unit()
}

fn migration_delete(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (generation,): (i64,) = wire::payload(request)?;
    step_json(&host.run(move |store| store.migration().delete().step(generation))?)
}

fn migration_policy_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (generation,): (i64,) = wire::payload(request)?;
    let state = host.run(move |store| store.migration().policy().read(generation))?;
    Response::value(&state)
}

fn migration_policy_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (generation, policy_json): (i64, String) = wire::payload(request)?;
    let complete =
        host.run(move |store| store.migration().policy().write(generation, &policy_json))?;
    Response::value(&complete)
}

fn migration_disposition_write(
    host: &host::StoreHost,
    request: &Request,
) -> BridgeResult<Response> {
    let (write,): (model::DispositionWrite,) = wire::payload(request)?;
    host.run(move |store| {
        store.migration().disposition().write(
            write.generation,
            &write.identity_key,
            write.kind,
            &write.record_key,
            &write.migration_id,
            &write.reason,
            write.discard,
        )
    })?;
    unit()
}

fn origin_page_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (generation, cursor_json, page_size): (i64, Option<String>, u32) = wire::payload(request)?;
    let cursor = cursor_json
        .as_deref()
        .map(origin_cursor_from_json)
        .transpose()?;
    let page = host.run(move |store| {
        store
            .origin()
            .page()
            .read(generation, cursor.as_ref(), page_size as usize)
    })?;
    Response::value(&origin_page_json(&page)?)
}

fn mutation_cache_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (call,): (storage::MutationCall,) = wire::payload(request)?;
    let record = host.run(move |store| store.mutation().cache().read(&call))?;
    Response::value(&mutation_record(&record))
}

fn mutation_cache_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (call,): (storage::MutationCall,) = wire::payload(request)?;
    let record = host.run(move |store| store.mutation().cache().write(&call))?;
    Response::value(&mutation_record(&record))
}

fn mutation_fail(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (mutation_id, error): (String, String) = wire::payload(request)?;
    host.run(move |store| store.mutation().fail(&mutation_id, &error))?;
    unit()
}

fn doc_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (table, id, _merge): (String, String, Option<Vec<String>>) = wire::payload(request)?;
    let value = host.run(move |store| store.doc().read(&table, &id))?;
    Response::value(&value)
}

fn doc_version_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (table, id): (String, String) = wire::payload(request)?;
    let value = host.run(move |store| store.doc().version().read(&table, &id))?;
    Response::value(&value)
}

fn page_response(page: storage::Page) -> BridgeResult<Response> {
    Response::value(&model::Page {
        text: page.text,
        cursor: page.cursor,
        versions: page.versions.into_iter().collect::<BTreeMap<_, _>>(),
        local_fields_json: (!page.local_fields.is_empty())
            .then(|| serde_json::to_string(&page.local_fields))
            .transpose()?,
    })
}

fn doc_page_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (spec,): (storage::ReadSpec,) = wire::payload(request)?;
    page_response(host.run(move |store| store.doc().page().read(&spec))?)
}

fn doc_count_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (spec,): (storage::CountSpec,) = wire::payload(request)?;
    let count = host.run(move |store| store.doc().count().read(&spec))?;
    Response::value(&count)
}

fn doc_base_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (table, id): (String, String) = wire::payload(request)?;
    let row = host.run(move |store| store.remote().doc().read(&table, &id))?;
    Response::value(&row.and_then(|row| row.server_row))
}

fn doc_local_fields_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (table, id): (String, String) = wire::payload(request)?;
    let value = host.run(move |store| store.doc().local_fields().read(&table, &id))?;
    Response::value(&serde_json::to_string(&value)?)
}

fn merge_manifest_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (at,): (model::MergeFieldRequest,) = wire::payload(request)?;
    let manifest = host.run(move |store| {
        store
            .merge()
            .manifest()
            .read(&FieldAt::new(&at.table, &at.row_id, &at.field))
    })?;
    manifest_response(manifest)
}

fn merge_materialization_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (table, row_id, ops): (String, String, Option<Vec<storage::MergeOp>>) =
        wire::payload(request)?;
    let ops = ops.unwrap_or_default();
    let values =
        host.run(move |store| store.merge().materialization().read(&table, &row_id, &ops))?;
    materialization_response(values)
}

fn merge_value_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (at, ops): (model::MergeFieldRequest, Option<Vec<storage::MergeOp>>) =
        wire::payload(request)?;
    let ops = ops.unwrap_or_default();
    let value = host.run(move |store| {
        store
            .merge()
            .value()
            .read(&FieldAt::new(&at.table, &at.row_id, &at.field), &ops)
    })?;
    Response::value(&merge_value_json(value))
}

fn merge_field_has(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (at,): (model::MergeFieldRequest,) = wire::payload(request)?;
    let pending = host.run(move |store| {
        store
            .merge()
            .field(FieldAt::new(&at.table, &at.row_id, &at.field))
            .has_pending()
    })?;
    Response::value(&pending)
}

fn merge_field_read_batch(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (at, requests_json): (model::MergeFieldRequest, Vec<String>) = wire::payload(request)?;
    let requests = requests_json
        .iter()
        .map(|request| storage::MergeMaterializedReadRequest::from_json(request))
        .collect::<Result<Vec<_>, _>>()?;
    let answers = host.run(move |store| {
        store
            .merge()
            .materialized()
            .read_batch(&FieldAt::new(&at.table, &at.row_id, &at.field), requests)
    })?;
    let answers = answers
        .into_iter()
        .map(|answer| match answer {
            Ok(result) => serde_json::json!({
                "value": result.map(storage::MergeMaterializedReadResult::into_json)
            }),
            Err(error) => serde_json::json!({ "error": BridgeError::from(error).marker() }),
        })
        .collect::<Vec<_>>();
    Response::value(&answers)
}

fn merge_field_author(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (request, plan): (storage::MergeFieldAuthorRequest, String) = wire::payload(request)?;
    let plan = storage::MergeAuthorPlan::from_json(&plan)?;
    let executed = host.run(move |store| store.merge().author().execute(request, plan))?;
    Response::with_buffers(
        &serde_json::json!({
            "groupId": {
                "bytes": { "$buffer": 0 },
                "key": executed.group_id.key,
            },
            "result": executed.result.to_string(),
            "update": { "$buffer": 1 },
        }),
        vec![executed.group_id.bytes, executed.update],
    )
}

fn merge_field_visibility(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (request, target_group_id, visible): (
        storage::MergeFieldAuthorRequest,
        storage::MergeToken,
        bool,
    ) = wire::payload(request)?;
    let encoded = host.run(move |store| {
        store
            .merge()
            .visibility()
            .encode(request, &target_group_id, visible)
    })?;
    let group_id = encoded.group_id.clone();
    let operation_id = encoded.operation_id.clone();
    let update = encoded.update;
    Response::with_buffers(
        &serde_json::json!({
            "groupId": {
                "bytes": { "$buffer": 0 },
                "key": group_id.key,
            },
            "operationId": {
                "bytes": { "$buffer": 1 },
                "key": operation_id.key,
            },
            "update": { "$buffer": 2 },
        }),
        vec![group_id.bytes, operation_id.bytes, update],
    )
}

fn merge_change_list(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (page,): (model::MergeChangePageRequest,) = wire::payload(request)?;
    let page = host.run(move |store| {
        store.merge().change().list_tokenized(
            &FieldAt::new(&page.table, &page.row_id, &page.field),
            page.limit,
            page.cursor.as_deref(),
        )
    })?;
    Response::value(&page)
}

fn merge_change_cursor(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (at,): (model::MergeFieldRequest,) = wire::payload(request)?;
    let cursor = host.run(move |store| {
        store
            .merge()
            .change()
            .cursor(&FieldAt::new(&at.table, &at.row_id, &at.field))
    })?;
    Response::value(&cursor)
}

fn ledger_delete(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (up_to_seq,): (i64,) = wire::payload(request)?;
    let result = host.run(move |store| store.ledger().delete(up_to_seq))?;
    Response::value(&serde_json::json!({
        "commitsDeleted": result.commits_deleted,
        "mutationsDeleted": result.mutations_deleted,
    }))
}

fn wal_write(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    host.run(|store| store.wal().write())?;
    unit()
}

fn wal_write_bounded(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (frames,): (u64,) = wire::payload(request)?;
    let written = host.run(move |store| store.wal().write_bounded(frames))?;
    Response::value(&serde_json::json!({
        "frames": written.frames,
        "remaining": written.remaining,
    }))
}

fn wal_fence_write(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    host.run(|store| store.wal().fence_write())?;
    unit()
}

fn blob_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (key,): (String,) = wire::payload(request)?;
    Ok(Response::bytes(
        host.run(move |store| store.blob().read(&key))?,
    ))
}

fn result_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (key,): (String,) = wire::payload(request)?;
    result_response(host.run(move |store| store.result().read(&key))?)
}

fn result_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (entry,): (ResultEntry,) = wire::payload(request)?;
    let written = host.run(move |store| store.result().write(&entry))?;
    Response::value(&written)
}

fn result_delete(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (key,): (String,) = wire::payload(request)?;
    host.run(move |store| store.result().delete(&key))?;
    unit()
}

fn id_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (mapping,): (storage::IdMapping,) = wire::payload(request)?;
    host.run(move |store| store.id().write(&mapping))?;
    unit()
}

fn id_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (table, local_id): (String, String) = wire::payload(request)?;
    let value = host.run(move |store| store.id().read(&table, &local_id))?;
    Response::value(&value.map(model::IdMapping::encode))
}

fn id_list(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (table,): (String,) = wire::payload(request)?;
    let values = host.run(move |store| store.id().list(&table))?;
    Response::value(
        &values
            .into_iter()
            .map(model::IdMapping::encode)
            .collect::<Vec<_>>(),
    )
}

fn file_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (input,): (storage::FileStore,) = wire::payload(request)?;
    host.run(move |store| store.file().write(&input))?;
    unit()
}

fn file_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (storage_id,): (String,) = wire::payload(request)?;
    let value = host.run(move |store| store.file().read(&storage_id))?;
    Response::value(&value)
}

fn file_delete(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (storage_id,): (String,) = wire::payload(request)?;
    host.run(move |store| store.file().delete(&storage_id))?;
    unit()
}

fn upload_list(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    let values = host.run(|store| store.upload().list())?;
    Response::value(
        &values
            .into_iter()
            .map(model::PendingUpload::encode)
            .collect::<Vec<_>>(),
    )
}

fn schedule_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (job,): (storage::ScheduledJob,) = wire::payload(request)?;
    host.run(move |store| store.schedule().write(&job))?;
    unit()
}

fn schedule_list(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    let values = host.run(|store| store.schedule().list())?;
    Response::value(
        &values
            .into_iter()
            .map(model::ScheduledJob::encode)
            .collect::<Vec<_>>(),
    )
}

fn schedule_wake_read(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    Response::value(&host.run(|store| store.schedule().wake())?)
}

fn schedule_lease_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (now_ms,): (i64,) = wire::payload(request)?;
    let value = host.run(move |store| store.schedule().lease().write(now_ms))?;
    Response::value(&value.map(model::ScheduledJob::encode))
}

fn schedule_transition(
    host: &host::StoreHost,
    request: &Request,
    transition: fn(
        &storage::EmbeddedStore,
        &str,
        i64,
    ) -> Result<Option<ScheduledJob>, storage::StorageError>,
) -> BridgeResult<Response> {
    let (job_id, now_ms): (String, i64) = wire::payload(request)?;
    let value = host.run(move |store| transition(store, &job_id, now_ms))?;
    Response::value(&value.map(model::ScheduledJob::encode))
}

fn schedule_complete(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    schedule_transition(host, request, |store, id, now| {
        store.schedule().complete(id, now)
    })
}

fn schedule_fail(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    schedule_transition(host, request, |store, id, now| {
        store.schedule().fail(id, now)
    })
}

fn schedule_cancel(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    schedule_transition(host, request, |store, id, now| {
        store.schedule().cancel(id, now)
    })
}

fn remote_start(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (options,): (remote::StartOptions,) = wire::payload(request)?;
    host.remote_start(options)?;
    unit()
}

fn remote_next(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    Response::value(&host.remote_next()?)
}

fn remote_auth_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (id, token, error): (u64, Option<String>, Option<String>) = wire::payload(request)?;
    host.remote_auth_write(id, token, error)?;
    unit()
}

fn remote_pull(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    Response::value(&host.remote_pull()?)
}

fn remote_identity(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    Response::value(&host.remote_identity()?)
}

fn remote_scope_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (scope,): (String,) = wire::payload(request)?;
    host.remote_scope_write(&scope)?;
    unit()
}

fn remote_close(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    host.remote_close()?;
    unit()
}

fn merge_value_json(value: Option<storage::MergeProjectedValue>) -> Option<String> {
    value.map(storage::MergeProjectedValue::into_json)
}

/// A hand-built object with its absent members removed, as the artifact omits an absent field.
fn present(mut value: serde_json::Value) -> serde_json::Value {
    if let Some(fields) = value.as_object_mut() {
        fields.retain(|_, member| !member.is_null());
    }
    value
}

fn mutation_record(value: &storage::MutationRecord) -> serde_json::Value {
    present(serde_json::json!({
        "commitSeq": value.commit_seq,
        "error": value.error,
        "mutationId": value.mutation_id,
        "result": value.result,
        "status": match value.status {
            storage::MutationStatus::Accepted => "accepted",
            storage::MutationStatus::Committed => "committed",
            storage::MutationStatus::Failed => "failed",
            storage::MutationStatus::Rejected => "rejected",
        },
    }))
}

fn commit_result(value: CommitResult, include_changes: bool) -> serde_json::Value {
    let changes = if include_changes {
        value.changes
    } else {
        Vec::new()
    };
    present(serde_json::json!({
        "changedTables": value.changed_tables,
        "changes": changes.iter().map(|change| present(serde_json::json!({
            "op": change.op.as_str(), "table": change.table, "id": change.id, "row": change.row,
        }))).collect::<Vec<_>>(),
        "commitSeq": value.commit_seq,
        "walCheckpointDue": value.wal_checkpoint_due,
        "commitTs": value.commit_ts.map(|timestamp| timestamp.to_string()),
        "mergeOps": value.merge_ops.into_iter().map(|op| serde_json::json!({
            "effectId": op.effect_id,
            "actorId": op.actor_id,
            "table": op.table,
            "rowId": op.row_id,
            "field": op.field,
            "kind": op.kind.as_wire(),
            "payload": base64::engine::general_purpose::STANDARD.encode(op.payload),
            "hash": op.hash,
            "intentJson": op.intent.to_string(),
        })).collect::<Vec<_>>(),
    }))
}

fn materialization_response(values: Vec<MergeMaterialization>) -> BridgeResult<Response> {
    let mut buffers = Vec::with_capacity(values.len());
    let json = values
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            buffers.push(value.bytes);
            serde_json::json!({
                "field": value.field,
                "kind": value.kind.as_wire(),
                "bytes": {"$buffer": index},
                "hash": value.hash,
            })
        })
        .collect::<Vec<_>>();
    Response::with_buffers(&json, buffers)
}

fn manifest_response(value: Option<storage::MergeFieldManifest>) -> BridgeResult<Response> {
    let Some(value) = value else {
        return Response::value(&Option::<()>::None);
    };
    let json = present(serde_json::json!({
        "table": value.table,
        "rowId": value.row_id,
        "field": value.field,
        "kind": value.kind.as_wire(),
        "epoch": value.epoch,
        "version": value.version,
        "frontier": {"$buffer": 0},
        "acceptedFrontier": {"$buffer": 1},
        "acceptedCursor": value.accepted_cursor,
        "checkpoint": value.checkpoint.map(|checkpoint| present(serde_json::json!({
            "hash": checkpoint.hash,
            "throughCursor": checkpoint.through_cursor,
        }))),
        "held": value.held,
    }));
    Response::with_buffers(&json, vec![value.frontier, value.accepted_frontier])
}

fn result_response(value: Option<ResultEntry>) -> BridgeResult<Response> {
    let Some(value) = value else {
        return Response::value(&Option::<()>::None);
    };
    let json = serde_json::json!({
        "key": value.key,
        "function": value.function,
        "args": value.args,
        "schemaHash": value.schema_hash,
        "moduleHash": value.module_hash,
        "skeleton": {"$buffer": 0},
        "paths": {"$buffer": 1},
        "skeletonHash": value.skeleton_hash,
        "clock": value.clock,
    });
    Response::with_buffers(&json, vec![value.skeleton, value.paths])
}

fn origin_page_json(page: &storage::OriginPage) -> BridgeResult<String> {
    Ok(serde_json::to_string(&serde_json::json!({
        "records": page.records.iter().map(|record| serde_json::json!({
            "identityKey": record.identity_key,
            "kind": record.kind,
            "recordKey": base64::engine::general_purpose::STANDARD.encode(&record.record_key),
            "flags": record.flags,
            "payload": base64::engine::general_purpose::STANDARD.encode(&record.payload),
            "payloadHash": base64::engine::general_purpose::STANDARD.encode(&record.payload_hash),
        })).collect::<Vec<_>>(),
        "cursor": page.cursor.as_ref().map(|cursor| serde_json::json!({
            "identityKey": cursor.identity_key,
            "kind": cursor.kind,
            "recordKey": base64::engine::general_purpose::STANDARD.encode(&cursor.record_key),
        })),
    }))?)
}

fn origin_cursor_from_json(json: &str) -> BridgeResult<storage::OriginCursor> {
    let value: serde_json::Value = serde_json::from_str(json)?;
    Ok(storage::OriginCursor {
        identity_key: origin_json_str(&value, "identityKey")?.to_owned(),
        kind: origin_json_i64(&value, "kind")?,
        record_key: origin_base64_decode(origin_json_str(&value, "recordKey")?)?,
    })
}

fn origin_json_str<'a>(value: &'a serde_json::Value, field: &str) -> BridgeResult<&'a str> {
    value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| BridgeError::Protocol(format!("missing string field {field}")))
}

fn origin_json_i64(value: &serde_json::Value, field: &str) -> BridgeResult<i64> {
    value
        .get(field)
        .and_then(serde_json::Value::as_i64)
        .ok_or_else(|| BridgeError::Protocol(format!("missing integer field {field}")))
}

fn origin_base64_decode(value: &str) -> BridgeResult<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(value)
        .map_err(|error| BridgeError::Protocol(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deep_tree(depth: usize) -> serde_json::Value {
        let mut node = None;
        for level in (0..depth).rev() {
            let mut fields = serde_json::Map::new();
            fields.insert(
                "children".to_owned(),
                serde_json::Value::Array(node.into_iter().collect()),
            );
            fields.insert(
                "id".to_owned(),
                serde_json::Value::String(format!("generated:{level}")),
            );
            fields.insert(
                "value".to_owned(),
                serde_json::Value::String(level.to_string()),
            );
            node = Some(serde_json::Value::Object(fields));
        }
        serde_json::Value::Array(node.into_iter().collect())
    }

    #[test]
    fn mobile_serializes_a_deep_projected_tree_without_recursive_serde() {
        let encoded =
            super::merge_value_json(Some(storage::MergeProjectedValue::decode(deep_tree(2048))))
                .expect("value exists");
        assert_eq!(encoded.matches("\"id\":").count(), 2048);
        assert!(encoded.contains("generated:0"));
        assert!(encoded.contains("generated:2047"));
    }

    fn request(operation: &str, args: &serde_json::Value, buffers: Vec<Vec<u8>>) -> Vec<u8> {
        wire::encode_request(&wire::Request::new(operation, &args.to_string(), buffers))
    }

    fn decode_response(bytes: &[u8]) -> wire::Response {
        wire::Response::decode(bytes).expect("a response envelope decodes")
    }

    #[test]
    fn store_round_trips_setup_blob_and_close() {
        let path = storage::testkit::Scratch::path("mobile-round-trip.db");
        let handle =
            open_path(path.to_string_lossy().into_owned(), None, None).expect("store should open");
        let schema = serde_json::json!([{
            "hash": "0000000000000000000000000000000000000000000000000000000000000000",
            "setupHash": "",
            "tables": [{
                "name": "issues",
                "placement": "replicated",
                "columns": [{"name": "status", "field": "status"}],
                "mergeFields": [],
                "localFields": [{"field": "draft"}],
                "indexes": [{"name": "by_status", "fields": ["status"], "columns": ["status"]}],
            }],
        }]);
        assert!(decode_response(&request_bytes(handle, &request("setup", &schema, vec![]))).ok);
        let metadata = serde_json::json!({
            "storageId": "_storage|key", "sha256": "0".repeat(64), "size": 3,
            "createdTime": 1, "updatedTime": 1,
        });
        let write = request(
            "file.write",
            &serde_json::json!([{ "bytes": {"$buffer": 0}, "metadata": metadata }]),
            vec![vec![1, 2, 3]],
        );
        assert!(decode_response(&request_bytes(handle, &write)).ok);
        let read = decode_response(&request_bytes(
            handle,
            &request("blob.read", &serde_json::json!(["_storage|key"]), vec![]),
        ));
        assert!(read.ok);
        assert_eq!(read.buffers, [vec![1, 2, 3]]);
        let commit = serde_json::json!([{
            "docWrites": [{
                "table": "issues",
                "id": "issues|local",
                "data": "{\"status\":\"open\"}",
                "cols": [{"name": "status", "text": "open"}],
                "creationTime": 1.0,
            }],
            "deletes": [],
            "freshIds": [{"table": "issues", "id": "issues|local"}],
            "dataOnlyIds": [],
        }, {"source": "local", "includeChanges": false}]);
        assert!(decode_response(&request_bytes(handle, &request("commit", &commit, vec![]))).ok);
        assert!(
            decode_response(&request_bytes(
                handle,
                &request(
                    "doc.read",
                    &serde_json::json!(["issues", "issues|local", null]),
                    vec![]
                ),
            ))
            .ok
        );
        let overlay = serde_json::json!([{
            "docWrites": [],
            "deletes": [],
            "localFieldWrites": [{
                "table": "issues",
                "id": "issues|local",
                "field": "draft",
                "valueJson": "true",
            }],
            "localFieldDeletes": [],
        }, {"source": "device", "includeChanges": false}]);
        assert!(decode_response(&request_bytes(handle, &request("commit", &overlay, vec![]))).ok);
        assert!(
            decode_response(&request_bytes(
                handle,
                &request(
                    "doc.localFieldsRead",
                    &serde_json::json!(["issues", "issues|local"]),
                    vec![]
                ),
            ))
            .ok
        );
        assert!(
            decode_response(&request_bytes(
                handle,
                &request(
                    "doc.pageRead",
                    &serde_json::json!([{
                        "table": "issues",
                        "index": null,
                        "bounds": null,
                        "order": "asc",
                        "pageSize": 10,
                        "cursor": null,
                        "resumeAfterKey": null,
                    }]),
                    vec![]
                ),
            ))
            .ok
        );
        close_handle(handle).expect("store should close");
    }

    #[test]
    fn a_prepared_candidate_without_a_stale_generation_omits_the_member() {
        let path = storage::testkit::Scratch::path("mobile-prepare-candidate.db");
        let handle = open_path(path.to_string_lossy().into_owned(), None, None).unwrap();
        let host = host::read(handle).unwrap();
        let schema = serde_json::json!([{
            "hash": "0".repeat(64),
            "setupHash": "",
            "tables": [],
        }]);
        assert!(decode_response(&request_bytes(handle, &request("setup", &schema, vec![]))).ok);
        let prepared = dispatch(
            handle,
            &host,
            &wire::Request::new("migration.prepare", &schema.to_string(), vec![]),
        )
        .unwrap();
        let text: String = serde_json::from_str(&prepared.json).unwrap();
        let candidate: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(!candidate
            .as_object()
            .unwrap()
            .contains_key("cleanupGeneration"));
        close_handle(handle).unwrap();
    }

    #[test]
    fn migration_queue_policy_bridge_preserves_false_then_true_completion() {
        let path = storage::testkit::Scratch::path("mobile-policy-completion.db");
        let handle = open_path(path.to_string_lossy().into_owned(), None, None).unwrap();
        let host = host::read(handle).unwrap();
        let source = storage::StoreSchema {
            hash: "0".repeat(64),
            setup_hash: String::new(),
            tables: vec![],
        };
        host.run({
            let source = source.clone();
            move |store| store.setup(&source)
        })
        .unwrap();
        let target = storage::StoreSchema {
            hash: "1".repeat(64),
            ..source
        };
        let candidate = host
            .run(move |store| store.migration().prepare(&target))
            .unwrap();
        let generation = candidate.candidate_generation;
        let policy = |collect_complete| {
            wire::Request::new(
                "migration.policyWrite",
                &serde_json::json!([
                    generation,
                    serde_json::json!({
                        "collectComplete": collect_complete,
                        "cursor": null,
                        "thresholds": [],
                    })
                    .to_string(),
                ])
                .to_string(),
                Vec::new(),
            )
        };

        let pending = dispatch(handle, &host, &policy(false)).unwrap();
        assert!(pending.ok);
        assert_eq!(pending.json, "false");
        let complete = dispatch(handle, &host, &policy(true)).unwrap();
        assert!(complete.ok);
        assert_eq!(complete.json, "true");
        close_handle(handle).unwrap();
    }

    #[test]
    fn manifest_bridge_returns_frontiers_as_buffers_and_rejects_unknown_fields() {
        let path = storage::testkit::Scratch::path("mobile-merge-manifest.db");
        let handle = open_path(path.to_string_lossy().into_owned(), None, None).unwrap();
        let host = host::read(handle).unwrap();
        host.run(|store| {
            store.setup(&storage::StoreSchema {
                hash: "0".repeat(64),
                setup_hash: String::new(),
                tables: vec![storage::TableDef {
                    name: "documents".to_owned(),
                    placement: storage::TablePlacement::Replicated,
                    columns: vec![],
                    merge_fields: vec![storage::MergeFieldDef {
                        field: "body".to_owned(),
                        kind: storage::MergeFieldKind::Doc,
                        optional: false,
                        paged: false,
                        projection: None,
                        member: None,
                    }],
                    local_fields: vec![],
                    document: None,
                    indexes: vec![],
                }],
            })
        })
        .unwrap();
        host.run(|store| {
            store.id().write(&storage::IdMapping {
                table: "documents".to_owned(),
                local_id: "document-1".to_owned(),
                mapping: storage::IdMappingContent::Mapped {
                    convex_id: "hosted-document-1".to_owned(),
                },
                created_time: 1,
                updated_time: 1,
            })?;
            storage::testkit::manifest_write(
                store,
                &storage::MergeFieldManifest {
                    table: "documents".to_owned(),
                    row_id: "document-1".to_owned(),
                    field: "body".to_owned(),
                    kind: storage::MergeFieldKind::Doc,
                    epoch: 1,
                    version: 1,
                    frontier: vec![1, 2],
                    accepted_frontier: vec![3, 4],
                    accepted_cursor: None,
                    checkpoint: None,
                    held: true,
                },
            )?;
            Ok(())
        })
        .unwrap();
        let request = wire::Request::new(
            "merge.manifestRead",
            r#"[{"table":"documents","rowId":"document-1","field":"body"}]"#,
            Vec::new(),
        );

        let response = dispatch(handle, &host, &request).unwrap();

        assert_eq!(response.buffers, vec![vec![1, 2], vec![3, 4]]);
        assert!(response.json.contains(r#""frontier":{"$buffer":0}"#));
        let unknown = wire::Request::new(
            "merge.manifestRead",
            r#"[{"table":"documents","rowId":"document-1","field":"body","extra":true}]"#,
            Vec::new(),
        );
        assert!(dispatch(handle, &host, &unknown).is_err());
        close_handle(handle).unwrap();
    }

    #[test]
    fn materialized_read_bridge_returns_absent_documents_and_rejects_malformed_requests() {
        let path = storage::testkit::Scratch::path("mobile-merge-materialized-read.db");
        let handle = open_path(path.to_string_lossy().into_owned(), None, None).unwrap();
        let host = host::read(handle).unwrap();
        host.run(|store| {
            store.setup(&storage::StoreSchema {
                hash: "0".repeat(64),
                setup_hash: String::new(),
                tables: vec![storage::TableDef {
                    name: "documents".to_owned(),
                    placement: storage::TablePlacement::Replicated,
                    columns: vec![],
                    merge_fields: vec![storage::MergeFieldDef {
                        field: "body".to_owned(),
                        kind: storage::MergeFieldKind::Doc,
                        optional: false,
                        paged: false,
                        projection: None,
                        member: None,
                    }],
                    local_fields: vec![],
                    document: None,
                    indexes: vec![],
                }],
            })
        })
        .unwrap();
        let materialized = wire::Request::new(
            "merge.fieldReadBatch",
            &serde_json::json!([
                { "table": "documents", "rowId": "document-1", "field": "body" },
                [serde_json::json!({
                    "address": { "kind": "map", "ref": null },
                    "method": "get",
                    "args": { "key": "missing" },
                })
                .to_string()],
            ])
            .to_string(),
            Vec::new(),
        );
        let materialized = dispatch(handle, &host, &materialized).unwrap();
        assert_eq!(materialized.json, r#"[{"value":null}]"#);
        let malformed = wire::Request::new(
            "merge.fieldReadBatch",
            r#"[{"table":"documents","rowId":"document-1","field":"body"},["not-json"]]"#,
            Vec::new(),
        );
        assert!(dispatch(handle, &host, &malformed).is_err());
        close_handle(handle).unwrap();
    }

    #[test]
    fn the_storage_worker_folds_the_wal_after_idle_and_keeps_committed_rows() {
        let path = storage::testkit::Scratch::path("mobile-idle-checkpoint.db");
        let path_string = path.to_string_lossy().into_owned();
        let handle = host::open_with_idle(
            path_string.clone(),
            None,
            None,
            std::time::Duration::from_millis(100),
        )
        .expect("store should open");
        let schema = serde_json::json!([{
            "hash": "0000000000000000000000000000000000000000000000000000000000000000",
            "setupHash": "",
            "tables": [{
                "name": "issues",
                "placement": "replicated",
                "columns": [{"name": "status", "field": "status"}],
                "mergeFields": [],
                "localFields": [],
                "indexes": [{"name": "by_status", "fields": ["status"], "columns": ["status"]}],
            }],
        }]);
        assert!(decode_response(&request_bytes(handle, &request("setup", &schema, vec![]))).ok);
        for index in 0..40 {
            let commit = serde_json::json!([{
                "docWrites": [{
                    "table": "issues",
                    "id": format!("issues|{index:03}"),
                    "data": format!("{{\"status\":\"open-{index}\"}}"),
                    "cols": [{"name": "status", "text": "open"}],
                    "creationTime": f64::from(index),
                }],
                "deletes": [],
                "freshIds": [{"table": "issues", "id": format!("issues|{index:03}")}],
                "dataOnlyIds": [],
            }, {"source": "local", "includeChanges": false}]);
            assert!(
                decode_response(&request_bytes(handle, &request("commit", &commit, vec![]))).ok
            );
        }
        let name = format!(
            "{}.log.",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
        );
        let log = || -> u64 {
            std::fs::read_dir(path.parent().expect("scratch directory"))
                .map(|entries| {
                    entries
                        .filter_map(Result::ok)
                        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&name))
                        .filter_map(|entry| entry.metadata().ok())
                        .map(|meta| meta.len())
                        .sum()
                })
                .unwrap_or(0)
        };
        let before = log();
        assert!(before > 0, "the commits should have grown the WAL");

        std::thread::sleep(std::time::Duration::from_millis(500));

        let after = log();
        assert!(
            after < before,
            "the idle worker must fold the WAL ({before} -> {after})"
        );
        let read = request_bytes(
            handle,
            &request(
                "doc.read",
                &serde_json::json!(["issues", "issues|000", null]),
                vec![],
            ),
        );
        assert!(
            read.windows(6).any(|window| window == b"open-0"),
            "a committed row must survive the idle checkpoint"
        );
        close_handle(handle).expect("store should close");
    }
}
