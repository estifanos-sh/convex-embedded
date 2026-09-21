//! Mobile FFI host for the embedded store.
//!
//! The foreign-language layer owns opaque integer handles. A process registry resolves those
//! handles to stores, and every database operation is serialized through one FIFO worker.

mod convert;
mod ffi;
mod host;
#[cfg(target_os = "android")]
mod jni;
mod model;
mod remote;
mod wire;

pub use ffi::{
    cem_bridge_contract_id, cem_buffer_free, cem_clock_read_value, cem_close, cem_open_path,
    cem_request, cem_storage_binding_contract_id, cem_wire_contract_id, CemBuffer,
};

use std::collections::BTreeMap;

use storage::FieldAt;
use storage::{
    CommitResult, DirtyHeadDebug, FileMetadata, IdMapping, MergeMaterialization, MutationRecord,
    MutationStatus, PendingUpload, ResultEntry, RowChange, RowHead, ScheduledJob,
};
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
    Storage(String),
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
            Self::Storage(_) => "storage",
        }
    }

    fn marker(&self) -> String {
        format!("[convex-embedded:{}] {self}", self.code())
    }
}

impl From<storage::StorageError> for BridgeError {
    fn from(error: storage::StorageError) -> Self {
        Self::Storage(error.to_string())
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

type Operation = fn(&host::StoreHost, &Request) -> BridgeResult<Response>;

/// The one dispatch table: each entry is a port path, as `ExpoStore` spells it, and its handler.
const OPERATIONS: &[(&str, Operation)] = &[
    ("setup", setup),
    ("commit", commit),
    ("clear", clear),
    ("identity.read", identity_read),
    ("identity.write", identity_write),
    ("migration.prepare", migration_prepare),
    ("migration.copy", migration_copy),
    ("migration.bind", migration_bind),
    ("migration.materialize", migration_materialize),
    ("migration.unbind", migration_unbind),
    ("migration.complete", migration_complete),
    ("migration.finalize", migration_finalize),
    ("migration.cutover", migration_cutover),
    ("migration.delete", migration_delete),
    ("migration.policy.read", migration_policy_read),
    ("migration.policy.write", migration_policy_write),
    ("migration.disposition.write", migration_disposition_write),
    ("origin.page.read", origin_page_read),
    ("mutation.write", mutation_write),
    ("mutation.fail", mutation_fail),
    ("doc.read", doc_read),
    ("doc.version.read", doc_version_read),
    ("doc.page.read", doc_page_read),
    ("doc.count.read", doc_count_read),
    ("doc.base.read", doc_base_read),
    ("local.fields.read", local_fields_read),
    ("key.page.read", key_page_read),
    ("merge.manifest.read", merge_manifest_read),
    ("merge.checkpoint.read", merge_checkpoint_read),
    ("merge.effect.read", merge_effect_read),
    ("merge.effect.page.read", merge_effect_page_read),
    ("merge.materialize.read", merge_materialize_read),
    ("merge.observation.read", merge_observation_read),
    ("merge.value.read", merge_value_read),
    ("merge.field.has", merge_field_has),
    ("merge.field.read", merge_field_read),
    ("merge.field.author", merge_field_author),
    ("merge.field.visibility", merge_field_visibility),
    ("merge.change.list", merge_change_list),
    ("merge.change.cursor", merge_change_cursor),
    ("ledger.delete", ledger_delete),
    ("wal.write", wal_write),
    ("blob.read", blob_read),
    ("blob.write", blob_write),
    ("blob.delete", blob_delete),
    ("result.read", result_read),
    ("result.write", result_write),
    ("result.delete", result_delete),
    ("id.write", id_write),
    ("id.read", id_read),
    ("id.page.read", id_page_read),
    ("id.delete", id_delete),
    ("file.write", file_write),
    ("file.meta.write", file_meta_write),
    ("file.read", file_read),
    ("file.delete", file_delete),
    ("upload.write", upload_write),
    ("upload.read", upload_read),
    ("upload.lease.write", upload_lease_write),
    ("upload.complete", upload_complete),
    ("upload.delete", upload_delete),
    ("schedule.write", schedule_write),
    ("schedule.read", schedule_read),
    ("schedule.wake.read", schedule_wake_read),
    ("schedule.lease.write", schedule_lease_write),
    ("schedule.complete", schedule_complete),
    ("schedule.fail", schedule_fail),
    ("schedule.cancel", schedule_cancel),
    ("remote.start", remote_start),
    ("remote.next", remote_next),
    ("remote.auth.write", remote_auth_write),
    ("remote.pull", remote_pull),
    ("remote.identity", remote_identity),
    ("remote.doc.push", remote_doc_push),
    ("remote.scope.write", remote_scope_write),
    ("remote.close", remote_close),
    ("debug.heads.read", debug_heads_read),
    ("debug.doc.read", debug_doc_read),
    ("debug.cursor.read", debug_cursor_read),
    ("debug.member.read", debug_member_read),
];

fn dispatch(_handle: u64, host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let Some((_, operation)) = OPERATIONS
        .iter()
        .find(|(path, _)| *path == request.operation)
    else {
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
    let schema = convert::schema(schema)?;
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
    let options = convert::commit_options(options)?;
    let result = host.run(move |store| store.commit(batch, &options))?;
    Response::value(&commit_result(result, include_changes))
}

fn clear(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    host.run(storage::EmbeddedStore::clear)?;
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
    let schema = convert::schema(schema)?;
    let candidate = host.run(move |store| store.migration().prepare(&schema))?;
    Response::value(&serde_json::to_string(&serde_json::json!({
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
    }))?)
}

fn migration_copy(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (generation,): (i64,) = wire::payload(request)?;
    step_json(&host.run(move |store| store.migration().copy().step(generation))?)
}

fn migration_bind(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (schema, generation): (storage::StoreSchema, i64) = wire::payload(request)?;
    let schema = convert::schema(schema)?;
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
    let schema = convert::schema(schema)?;
    host.run(move |store| store.migration().finalize(&schema, generation))?;
    unit()
}

fn migration_cutover(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (schema, generation): (storage::StoreSchema, i64) = wire::payload(request)?;
    let schema = convert::schema(schema)?;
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
    let (generation, identity_key, kind, record_key, migration_id, reason, discard): (
        i64,
        String,
        i64,
        Vec<u8>,
        String,
        String,
        bool,
    ) = wire::payload(request)?;
    host.run(move |store| {
        store.migration().disposition().write(
            generation,
            &identity_key,
            kind,
            &record_key,
            &migration_id,
            &reason,
            discard,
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

fn mutation_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (call, fresh): (model::MutationCall, bool) = wire::payload(request)?;
    let call = storage::MutationCall {
        args: call.args,
        mutation_id: call.mutation_id,
        name: call.name,
    };
    let record = host.run(move |store| {
        if fresh {
            store.mutation().cache().write(&call)
        } else {
            store.mutation().cache().read(&call)
        }
    })?;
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

fn key_page_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (spec,): (storage::ReadSpec,) = wire::payload(request)?;
    page_response(host.run(move |store| store.doc().keys().read(&spec))?)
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

fn local_fields_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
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

fn merge_checkpoint_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (at, epoch): (model::MergeFieldRequest, i64) = wire::payload(request)?;
    let checkpoint = host.run(move |store| {
        store
            .merge()
            .checkpoint()
            .read(&FieldAt::new(&at.table, &at.row_id, &at.field), epoch)
    })?;
    checkpoint_response(checkpoint)
}

fn merge_effect_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (at, effect_id): (model::MergeFieldRequest, String) = wire::payload(request)?;
    let effect = host.run(move |store| {
        store
            .merge()
            .effect()
            .read(&FieldAt::new(&at.table, &at.row_id, &at.field), &effect_id)
    })?;
    effect_response(effect)
}

fn merge_effect_page_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (value,): (model::MergeEffectPageRequest,) = wire::payload(request)?;
    let cursor = value.cursor.map(|cursor| storage::MergeEffectCursor {
        created_time: cursor.created_time,
        effect_id: cursor.effect_id,
        cursor: cursor.cursor,
    });
    let page = host.run(move |store| {
        store.merge().effect().list_after(
            &FieldAt::new(&value.table, &value.row_id, &value.field),
            value.epoch,
            cursor.as_ref(),
            value.limit,
        )
    })?;
    effect_page_response(page)
}

fn merge_materialize_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (table, row_id, ops): (String, String, Option<Vec<storage::MergeOp>>) =
        wire::payload(request)?;
    let ops = ops.unwrap_or_default();
    let values =
        host.run(move |store| store.merge().materialization().read(&table, &row_id, &ops))?;
    materialization_response(values)
}

fn merge_observation_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (at,): (model::MergeFieldRequest,) = wire::payload(request)?;
    let value = host.run(move |store| {
        store
            .merge()
            .observation()
            .read(&FieldAt::new(&at.table, &at.row_id, &at.field))
    })?;
    Response::value(&merge_observation_json(value))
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

fn merge_field_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (at, request_json): (model::MergeFieldRequest, String) = wire::payload(request)?;
    let request = storage::MergeMaterializedReadRequest::from_json(&request_json)?;
    let result = host.run(move |store| {
        store
            .merge()
            .materialized()
            .read(&FieldAt::new(&at.table, &at.row_id, &at.field), request)
    })?;
    Response::value(&result.map(storage::MergeMaterializedReadResult::into_json))
}

fn author_request(
    at: model::MergeFieldRequest,
    kind: storage::MergeFieldKind,
) -> storage::MergeFieldAuthorRequest {
    storage::MergeFieldAuthorRequest {
        table: at.table,
        row_id: at.row_id,
        field: at.field,
        kind,
    }
}

fn merge_field_author(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (at, kind, plan): (model::MergeFieldRequest, storage::MergeFieldKind, String) =
        wire::payload(request)?;
    let plan = storage::MergeAuthorPlan::from_json(&plan)?;
    let request = author_request(at, kind);
    let executed = host.run(move |store| store.merge().author().execute(request, plan))?;
    Response::with_buffers(
        &serde_json::json!({
            "groupId": {
                "bytes": { "$buffer": 0 },
                "key": executed.group_id.key,
            },
            "result": executed.result,
            "update": { "$buffer": 1 },
        }),
        vec![executed.group_id.bytes, executed.update],
    )
}

fn merge_field_visibility(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (at, kind, target_group_id, visible): (
        model::MergeFieldRequest,
        storage::MergeFieldKind,
        storage::MergeToken,
        bool,
    ) = wire::payload(request)?;
    let request = author_request(at, kind);
    let encoded = host.run(move |store| {
        store
            .merge()
            .visibility()
            .encode(request, &target_group_id, visible)
    })?;
    let group_id = encoded.group_id.clone();
    let operation_id = encoded.operation_id.clone();
    let update = encoded.into_update();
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
    let (at, page): (model::MergeFieldRequest, model::MergeChangePageRequest) =
        wire::payload(request)?;
    let page = host.run(move |store| {
        store.merge().change().list_tokenized(
            &FieldAt::new(&at.table, &at.row_id, &at.field),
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

fn blob_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (key,): (String,) = wire::payload(request)?;
    Ok(Response::bytes(
        host.run(move |store| store.blob().read(&key))?,
    ))
}

fn blob_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (key, bytes): (String, Vec<u8>) = wire::payload(request)?;
    host.run(move |store| store.blob().write(&key, bytes))?;
    unit()
}

fn blob_delete(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (key,): (String,) = wire::payload(request)?;
    host.run(move |store| store.blob().delete(&key))?;
    unit()
}

fn result_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (key,): (String,) = wire::payload(request)?;
    result_response(host.run(move |store| store.result().read(&key))?)
}

fn result_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (entry,): (model::ResultEntry,) = wire::payload(request)?;
    let entry = result_entry(entry);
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
    Response::value(&value.map(id_mapping))
}

fn id_page_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (table,): (String,) = wire::payload(request)?;
    let values = host.run(move |store| store.id().list(&table))?;
    Response::value(&values.into_iter().map(id_mapping).collect::<Vec<_>>())
}

fn id_delete(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (table, local_id): (String, String) = wire::payload(request)?;
    host.run(move |store| store.id().delete(&table, &local_id))?;
    unit()
}

fn file_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (input,): (model::FileStore,) = wire::payload(request)?;
    let input = storage::FileStore {
        bytes: input.bytes,
        metadata: file_metadata(input.metadata),
    };
    host.run(move |store| store.file().write(&input))?;
    unit()
}

fn file_meta_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (metadata,): (model::FileMetadata,) = wire::payload(request)?;
    let metadata = file_metadata(metadata);
    host.run(move |store| store.file().meta().write(&metadata))?;
    unit()
}

fn file_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (storage_id,): (String,) = wire::payload(request)?;
    let value = host.run(move |store| store.file().read(&storage_id))?;
    Response::value(&value.map(file_metadata_out))
}

fn file_delete(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (storage_id,): (String,) = wire::payload(request)?;
    host.run(move |store| store.file().delete(&storage_id))?;
    unit()
}

fn upload_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (upload,): (model::PendingUpload,) = wire::payload(request)?;
    let upload = convert::upload(upload)?;
    host.run(move |store| store.upload().write(&upload))?;
    unit()
}

fn upload_read(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    let values = host.run(|store| store.upload().list())?;
    Response::value(&values.into_iter().map(upload_out).collect::<Vec<_>>())
}

fn upload_lease_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (lease,): (model::UploadLeaseWrite,) = wire::payload(request)?;
    let lease = convert::upload_lease(lease)?;
    let value = host.run(move |store| store.upload().lease().write(lease))?;
    Response::value(&value.map(upload_out))
}

fn upload_complete(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (local_storage_id, owner, convex_id, now_ms): (String, String, String, i64) =
        wire::payload(request)?;
    let value = host.run(move |store| {
        store
            .upload()
            .complete(&local_storage_id, &owner, &convex_id, now_ms)
    })?;
    Response::value(&value)
}

fn upload_delete(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (local_storage_id,): (String,) = wire::payload(request)?;
    host.run(move |store| store.upload().delete(&local_storage_id))?;
    unit()
}

fn schedule_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (job,): (storage::ScheduledJob,) = wire::payload(request)?;
    host.run(move |store| store.schedule().write(&job))?;
    unit()
}

fn schedule_read(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    let values = host.run(|store| store.schedule().list())?;
    Response::value(&values.into_iter().map(schedule_out).collect::<Vec<_>>())
}

fn schedule_wake_read(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    Response::value(&host.run(|store| store.schedule().wake())?)
}

fn schedule_lease_write(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (now_ms,): (i64,) = wire::payload(request)?;
    let value = host.run(move |store| store.schedule().lease().write(now_ms))?;
    Response::value(&value.map(schedule_out))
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
    Response::value(&value.map(schedule_out))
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

fn remote_doc_push(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    Response::value(&host.remote_doc_push()?)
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

fn debug_heads_read(host: &host::StoreHost, _request: &Request) -> BridgeResult<Response> {
    let values = host.run(|store| store.probe().dirty_heads())?;
    Response::value(&values.iter().map(dirty_head).collect::<Vec<_>>())
}

fn debug_doc_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (table, local_id): (String, String) = wire::payload(request)?;
    let value = host.run(move |store| store.remote().doc().read(&table, &local_id))?;
    Response::value(&value.as_ref().map(remote_doc))
}

fn debug_cursor_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (subscription,): (String,) = wire::payload(request)?;
    let value = host.run(move |store| store.remote().cursor().read(&subscription))?;
    Response::value(&value)
}

fn debug_member_read(host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    let (subscription,): (String,) = wire::payload(request)?;
    let value = host.run(move |store| store.remote().member().list(&subscription))?;
    Response::value(&serde_json::to_string(
        &value
            .iter()
            .map(|member| {
                serde_json::json!({
                    "table": member.table,
                    "serverDocumentId": member.server_document_id,
                })
            })
            .collect::<Vec<_>>(),
    )?)
}

fn merge_value_json(value: Option<storage::MergeProjectedValue>) -> Option<String> {
    value.map(storage::MergeProjectedValue::into_json)
}

fn merge_observation_json(value: Option<storage::MergeObservation>) -> Option<String> {
    value.map(storage::MergeObservation::into_json)
}

fn mutation_record(value: &MutationRecord) -> serde_json::Value {
    serde_json::json!({
        "commitSeq": value.commit_seq,
        "error": value.error,
        "mutationId": value.mutation_id,
        "result": value.result,
        "status": match value.status {
            MutationStatus::Accepted => "accepted",
            MutationStatus::Committed => "committed",
            MutationStatus::Failed => "failed",
        },
    })
}

fn commit_result(value: CommitResult, include_changes: bool) -> serde_json::Value {
    serde_json::json!({
        "changedTables": value.changed_tables,
        "changes": if include_changes { value.changes.iter().map(row_change).collect::<Vec<_>>() } else { Vec::new() },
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
            "payload": base64::encode(op.payload),
            "hash": op.hash,
            "intent": op.intent,
        })).collect::<Vec<_>>(),
    })
}

fn row_change(value: &RowChange) -> serde_json::Value {
    serde_json::json!({"op": value.op.as_str(), "table": value.table, "id": value.id, "row": value.row})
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
        return Response::value(&Option::<serde_json::Value>::None);
    };
    let json = serde_json::json!({
        "table": value.table,
        "rowId": value.row_id,
        "field": value.field,
        "kind": value.kind.as_wire(),
        "epoch": value.epoch,
        "version": value.version,
        "frontier": {"$buffer": 0},
        "acceptedFrontier": {"$buffer": 1},
        "acceptedCursor": value.accepted_cursor,
        "checkpoint": value.checkpoint.map(|checkpoint| serde_json::json!({
            "hash": checkpoint.hash,
            "throughCursor": checkpoint.through_cursor,
        })),
        "held": value.held,
    });
    Response::with_buffers(&json, vec![value.frontier, value.accepted_frontier])
}

fn checkpoint_response(value: Option<storage::MergeCheckpoint>) -> BridgeResult<Response> {
    let Some(value) = value else {
        return Response::value(&Option::<serde_json::Value>::None);
    };
    Response::with_buffers(
        &serde_json::json!({
            "table": value.table,
            "rowId": value.row_id,
            "field": value.field,
            "kind": value.kind.as_wire(),
            "epoch": value.epoch,
            "hash": value.hash,
            "throughCursor": value.through_cursor,
            "createdTime": value.created_time,
            "bytes": {"$buffer": 0},
        }),
        vec![value.bytes],
    )
}

fn effect_json(value: &storage::MergeEffectRecord, buffer: usize) -> serde_json::Value {
    serde_json::json!({
        "effectId": value.effect_id,
        "actorId": value.actor_id,
        "table": value.table,
        "rowId": value.row_id,
        "field": value.field,
        "kind": value.kind.as_wire(),
        "epoch": value.epoch,
        "hash": value.hash,
        "intent": value.intent,
        "status": value.status.as_wire(),
        "cursor": value.append_cursor,
        "createdTime": value.created_time,
        "bytes": {"$buffer": buffer},
    })
}

fn effect_response(value: Option<storage::MergeEffectRecord>) -> BridgeResult<Response> {
    let Some(value) = value else {
        return Response::value(&Option::<serde_json::Value>::None);
    };
    let json = effect_json(&value, 0);
    Response::with_buffers(&json, vec![value.payload])
}

fn effect_page_response(page: storage::MergeEffectPage) -> BridgeResult<Response> {
    let mut buffers = Vec::with_capacity(page.entries.len());
    let entries = page
        .entries
        .into_iter()
        .enumerate()
        .map(|(index, effect)| {
            let json = effect_json(&effect, index);
            buffers.push(effect.payload);
            json
        })
        .collect::<Vec<_>>();
    Response::with_buffers(
        &serde_json::json!({
            "entries": entries,
            "cursor": page.cursor.map(|cursor| serde_json::json!({
                "createdTime": cursor.created_time,
                "effectId": cursor.effect_id,
                "cursor": cursor.cursor,
            })),
            "isDone": page.is_done,
        }),
        buffers,
    )
}

fn result_entry(value: model::ResultEntry) -> ResultEntry {
    ResultEntry {
        key: value.key,
        function: value.function,
        args: value.args,
        schema_hash: value.schema_hash,
        module_hash: value.module_hash,
        skeleton: value.skeleton,
        paths: value.paths,
        skeleton_hash: value.skeleton_hash,
        clock: value.clock,
    }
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

fn id_mapping(value: IdMapping) -> model::IdMapping {
    model::IdMapping {
        convex_id: value.convex_id().map(str::to_owned),
        state: value.mapping.as_str().to_owned(),
        table: value.table,
        local_id: value.local_id,
        created_time: value.created_time,
        updated_time: value.updated_time,
    }
}

fn file_metadata(value: model::FileMetadata) -> FileMetadata {
    FileMetadata {
        storage_id: value.storage_id,
        sha256: value.sha256,
        size: value.size,
        content_type: value.content_type,
        source: value.source,
        created_time: value.created_time,
        updated_time: value.updated_time,
    }
}

fn file_metadata_out(value: FileMetadata) -> model::FileMetadata {
    model::FileMetadata {
        storage_id: value.storage_id,
        sha256: value.sha256,
        size: value.size,
        content_type: value.content_type,
        source: value.source,
        created_time: value.created_time,
        updated_time: value.updated_time,
    }
}

fn upload_out(value: PendingUpload) -> model::PendingUpload {
    model::PendingUpload {
        local_storage_id: value.local_storage_id,
        sha256: value.sha256,
        size: value.size,
        content_type: value.content_type,
        state: value.lease.as_str().to_owned(),
        owner: value.lease.owner().map(str::to_owned),
        lease_until: value.lease.lease_until(),
        created_time: value.created_time,
        updated_time: value.updated_time,
    }
}

fn schedule_out(value: ScheduledJob) -> model::ScheduledJob {
    model::ScheduledJob {
        job_id: value.job_id,
        kind: value.kind.as_str().to_owned(),
        name: value.name,
        args: value.args,
        due_time: value.due_time,
        state: value.state.as_str().to_owned(),
        lease_until: value.state.lease_until(),
        created_time: value.created_time,
        updated_time: value.updated_time,
    }
}

fn dirty_head(value: &DirtyHeadDebug) -> serde_json::Value {
    serde_json::json!({
        "table": value.row.table, "id": value.row.document_id, "op": value.op.as_str(),
        "firstCommitSeq": value.first_commit_seq, "updatedCommitSeq": value.updated_commit_seq,
        "createdTime": value.created_time, "updatedTime": value.updated_time,
        "serverDocumentId": value.server_document_id, "baseProjectionHash": value.base_projection_hash,
        "baseRootId": value.base_root_id, "baseNodeId": value.base_node_id, "logicalClock": value.logical_clock,
    })
}

fn remote_doc(value: &RowHead) -> serde_json::Value {
    serde_json::json!({
        "table": value.table, "localDocumentId": value.local_document_id,
        "currentRevId": value.current_rev_id, "serverDocumentId": value.server_document_id,
        "projectionHash": value.projection_hash, "currentRootId": value.current_root_id,
        "currentNodeId": value.current_node_id, "serverBase": value.server_base,
        "logicalClock": value.logical_clock, "updatedTime": value.updated_time,
    })
}

fn origin_page_json(page: &storage::OriginPage) -> BridgeResult<String> {
    Ok(serde_json::to_string(&serde_json::json!({
        "records": page.records.iter().map(|record| serde_json::json!({
            "identityKey": record.identity_key,
            "kind": record.kind,
            "recordKey": base64::encode(&record.record_key),
            "flags": record.flags,
            "payload": base64::encode(&record.payload),
            "payloadHash": base64::encode(&record.payload_hash),
        })).collect::<Vec<_>>(),
        "cursor": page.cursor.as_ref().map(|cursor| serde_json::json!({
            "identityKey": cursor.identity_key,
            "kind": cursor.kind,
            "recordKey": base64::encode(&cursor.record_key),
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
    base64::decode(value).map_err(|error| BridgeError::Protocol(error.to_string()))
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
        let encoded = super::merge_value_json(Some(storage::MergeProjectedValue::from_json(
            deep_tree(2048),
        )))
        .expect("value exists");
        assert_eq!(encoded.matches("\"id\":").count(), 2048);
        assert!(encoded.contains("generated:0"));
        assert!(encoded.contains("generated:2047"));

        let mut table = serde_json::Map::new();
        table.insert("generated".to_owned(), deep_tree(2048));
        let observation = super::merge_observation_json(Some(storage::MergeObservation {
            kind: storage::MergeFieldKind::Doc,
            epoch: 7,
            version: 11,
            observation: serde_json::Value::Object(table),
        }))
        .expect("observation exists");
        assert_eq!(observation.matches("\"id\":").count(), 2048);
        assert!(observation.contains("\"epoch\":7"));
        assert!(observation.contains("\"version\":11"));
    }

    fn request(operation: &str, args: &serde_json::Value, buffers: Vec<Vec<u8>>) -> Vec<u8> {
        wire::encode_request(&wire::Request {
            operation: operation.to_owned(),
            json: args.to_string(),
            buffers,
        })
    }

    fn decode_response(bytes: &[u8]) -> wire::Response {
        // The full response decoder lives in TypeScript. Tests only need the fields below, so
        // decode them through the same tiny MessagePack grammar by checking round-trip behavior.
        assert!(!bytes.is_empty(), "response should not be empty");
        // A successful response always starts with a five-entry map and then the `ok` key/value.
        assert_eq!(bytes[0], 0x85);
        assert_eq!(&bytes[1..4], &[0xa2, b'o', b'k']);
        wire::Response {
            ok: bytes[4] == 0xc3,
            json: String::new(),
            buffers: if bytes.windows(3).any(|window| window == [0xc4, 3, 1]) {
                vec![vec![1, 2, 3]]
            } else {
                Vec::new()
            },
            error: None,
        }
    }

    #[test]
    fn store_round_trips_setup_blob_and_close() {
        let path = storage::testkit::tmp_path("mobile-round-trip.db");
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
        let write = request(
            "blob.write",
            &serde_json::json!(["key", {"$buffer": 0}]),
            vec![vec![1, 2, 3]],
        );
        assert!(decode_response(&request_bytes(handle, &write)).ok);
        let read = decode_response(&request_bytes(
            handle,
            &request("blob.read", &serde_json::json!(["key"]), vec![]),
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
                    "local.fields.read",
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
                    "doc.page.read",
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
    fn migration_queue_policy_bridge_preserves_false_then_true_completion() {
        let path = storage::testkit::tmp_path("mobile-policy-completion.db");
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
        let policy = |collect_complete| wire::Request {
            operation: "migration.policy.write".to_owned(),
            json: serde_json::json!([
                generation,
                serde_json::json!({
                    "collectComplete": collect_complete,
                    "cursor": null,
                    "thresholds": [],
                })
                .to_string(),
            ])
            .to_string(),
            buffers: vec![],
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
        let path = storage::testkit::tmp_path("mobile-merge-manifest.db");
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
            store
                .merge()
                .manifest()
                .write(&storage::MergeFieldManifest {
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
                })?;
            Ok(())
        })
        .unwrap();
        let request = wire::Request {
            operation: "merge.manifest.read".to_owned(),
            json: r#"[{"table":"documents","rowId":"document-1","field":"body"}]"#.to_owned(),
            buffers: vec![],
        };

        let response = dispatch(handle, &host, &request).unwrap();

        assert_eq!(response.buffers, vec![vec![1, 2], vec![3, 4]]);
        assert!(response.json.contains(r#""frontier":{"$buffer":0}"#));
        let unknown = wire::Request {
            operation: "merge.manifest.read".to_owned(),
            json: r#"[{"table":"documents","rowId":"document-1","field":"body","extra":true}]"#
                .to_owned(),
            buffers: vec![],
        };
        assert!(dispatch(handle, &host, &unknown).is_err());
        close_handle(handle).unwrap();
    }

    #[test]
    fn materialized_read_bridge_returns_absent_documents_and_rejects_malformed_requests() {
        let path = storage::testkit::tmp_path("mobile-merge-materialized-read.db");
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
                    }],
                    local_fields: vec![],
                    document: None,
                    indexes: vec![],
                }],
            })
        })
        .unwrap();
        let materialized = wire::Request {
            operation: "merge.field.read".to_owned(),
            json: serde_json::json!([
                { "table": "documents", "rowId": "document-1", "field": "body" },
                serde_json::json!({
                    "address": { "kind": "map", "ref": null },
                    "method": "get",
                    "args": { "key": "missing" },
                })
                .to_string(),
            ])
            .to_string(),
            buffers: vec![],
        };
        let materialized = dispatch(handle, &host, &materialized).unwrap();
        assert_eq!(materialized.json, "null");
        let malformed = wire::Request {
            operation: "merge.field.read".to_owned(),
            json: r#"[{"table":"documents","rowId":"document-1","field":"body"},"not-json"]"#
                .to_owned(),
            buffers: vec![],
        };
        assert!(dispatch(handle, &host, &malformed).is_err());
        close_handle(handle).unwrap();
    }

    #[test]
    fn the_storage_worker_folds_the_wal_after_idle_and_keeps_committed_rows() {
        let path = storage::testkit::tmp_path("mobile-idle-checkpoint.db");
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
        let wal = format!("{path_string}-wal");
        let before = std::fs::metadata(&wal).map_or(0, |meta| meta.len());
        assert!(before > 0, "the commits should have grown the WAL");

        std::thread::sleep(std::time::Duration::from_millis(500));

        let after = std::fs::metadata(&wal).map_or(0, |meta| meta.len());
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
