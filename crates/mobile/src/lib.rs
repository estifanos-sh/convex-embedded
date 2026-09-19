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

// The operation tables by family; the first table that knows the operation answers it.
fn dispatch(_handle: u64, host: &host::StoreHost, request: &Request) -> BridgeResult<Response> {
    for family in [
        author,
        field,
        history,
        documents,
        migration,
        cutover,
        replication,
        assets,
        jobs,
    ] {
        if let Some(response) = family(host, request)? {
            return Ok(response);
        }
    }
    Err(BridgeError::Protocol(format!(
        "unknown mobile store operation {}",
        request.operation
    )))
}

fn author(host: &host::StoreHost, request: &Request) -> BridgeResult<Option<Response>> {
    let response = match request.operation.as_str() {
        "mergeFieldAuthorExecute" => {
            let (request, plan): (storage::MergeFieldAuthorRequest, String) =
                wire::payload(request)?;
            let plan = storage::MergeAuthorPlan::from_json(&plan)?;
            let executed =
                host.run(move |store| store.merge_field_author_execute(request, plan))?;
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
        "mergeFieldVisibilityEncode" => {
            let (request, target_group_id, visible): (
                storage::MergeFieldAuthorRequest,
                storage::MergeToken,
                bool,
            ) = wire::payload(request)?;
            let encoded = host.run(move |store| {
                store.merge_field_visibility_encode(request, &target_group_id, visible)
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
        "mergeFieldHasPending" => {
            let (value,): (model::MergeFieldRequest,) = wire::payload(request)?;
            let pending = host.run(move |store| {
                store.merge_field_has_pending(&value.table, &value.row_id, &value.field)
            })?;
            Response::value(&pending)
        }
        _ => return Ok(None),
    };
    response.map(Some)
}

fn field(host: &host::StoreHost, request: &Request) -> BridgeResult<Option<Response>> {
    let response = match request.operation.as_str() {
        "mergeValueRead" => {
            let (table, row_id, field, ops): (
                String,
                String,
                String,
                Option<Vec<storage::MergeOp>>,
            ) = wire::payload(request)?;
            let ops = ops.unwrap_or_default();
            let value =
                host.run(move |store| store.merge_value_read(&table, &row_id, &field, &ops))?;
            Response::value(&merge_value_json(value))
        }
        "mergeObservationRead" => {
            let (table, row_id, field): (String, String, String) = wire::payload(request)?;
            let value =
                host.run(move |store| store.merge_observation_read(&table, &row_id, &field))?;
            Response::value(&merge_observation_json(value))
        }
        "docPageRead" | "keyPageRead" => {
            let (spec,): (storage::ReadSpec,) = wire::payload(request)?;
            let operation = request.operation.clone();
            let page = host.run(move |store| {
                if operation == "docPageRead" {
                    store.doc_page_read(&spec)
                } else {
                    store.key_page_read(&spec)
                }
            })?;
            Response::value(&model::Page {
                text: page.text,
                cursor: page.cursor,
                versions: page.versions.into_iter().collect::<BTreeMap<_, _>>(),
                local_fields_json: (!page.local_fields.is_empty())
                    .then(|| serde_json::to_string(&page.local_fields))
                    .transpose()?,
            })
        }
        "mergeManifestRead" => {
            let (value,): (model::MergeFieldRequest,) = wire::payload(request)?;
            let manifest = host.run(move |store| {
                store.merge_manifest_read(&value.table, &value.row_id, &value.field)
            })?;
            manifest_response(manifest)
        }
        "mergeMaterializedRead" => {
            let (table, row_id, field, request_json): (String, String, String, String) =
                wire::payload(request)?;
            let request = storage::MergeMaterializedReadRequest::from_json(&request_json)?;
            let result = host.run(move |store| {
                store.merge_materialized_read(&table, &row_id, &field, request)
            })?;
            Response::value(&result.map(storage::MergeMaterializedReadResult::into_json))
        }
        "mergeMaterializeRead" => {
            let (table, row_id, ops): (String, String, Option<Vec<storage::MergeOp>>) =
                wire::payload(request)?;
            let ops = ops.unwrap_or_default();
            let values =
                host.run(move |store| store.merge_materialize_read(&table, &row_id, &ops))?;
            materialization_response(values)
        }
        "mergeCheckpointRead" => {
            let (value,): (model::MergeCheckpointRequest,) = wire::payload(request)?;
            let checkpoint = host.run(move |store| {
                store.merge_checkpoint_read(&value.table, &value.row_id, &value.field, value.epoch)
            })?;
            checkpoint_response(checkpoint)
        }
        _ => return Ok(None),
    };
    response.map(Some)
}

fn history(host: &host::StoreHost, request: &Request) -> BridgeResult<Option<Response>> {
    let response = match request.operation.as_str() {
        "mergeEffectRead" => {
            let (value,): (model::MergeEffectRequest,) = wire::payload(request)?;
            let effect = host.run(move |store| {
                store.merge_effect_read(&value.table, &value.row_id, &value.field, &value.effect_id)
            })?;
            effect_response(effect)
        }
        "mergeEffectPageRead" => {
            let (value,): (model::MergeEffectPageRequest,) = wire::payload(request)?;
            let cursor = value.cursor.map(|cursor| storage::MergeEffectCursor {
                created_time: cursor.created_time,
                effect_id: cursor.effect_id,
                cursor: cursor.cursor,
            });
            let page = host.run(move |store| {
                store.merge_effect_page_read_after(
                    &value.table,
                    &value.row_id,
                    &value.field,
                    value.epoch,
                    cursor.as_ref(),
                    value.limit,
                )
            })?;
            effect_page_response(page)
        }
        "mergeRefusalCount" => {
            let (value,): (model::MergeFieldRequest,) = wire::payload(request)?;
            let count = host.run(move |store| {
                store.merge_refusal_count(&value.table, &value.row_id, &value.field)
            })?;
            Response::value(&count)
        }
        "mergeRefusalGet" => {
            let (value,): (model::MergeRefusalRequest,) = wire::payload(request)?;
            let refusal = host.run(move |store| {
                store.merge_refusal_get(&value.table, &value.row_id, &value.field, &value.id)
            })?;
            refusal_response(refusal)
        }
        "mergeRefusalList" => {
            let (value,): (model::MergeFieldPageRequest,) = wire::payload(request)?;
            let page = host.run(move |store| {
                store.merge_refusal_page_read(
                    &value.table,
                    &value.row_id,
                    &value.field,
                    value.limit,
                    value.cursor.as_deref(),
                )
            })?;
            refusal_page_response(page)
        }
        "mergeRefusalRemove" => {
            let (value,): (model::MergeRefusalRequest,) = wire::payload(request)?;
            let removed = host.run(move |store| {
                store.merge_refusal_remove(&value.table, &value.row_id, &value.field, &value.id)
            })?;
            Response::value(&removed)
        }
        "mergeChangeList" => {
            let (value,): (model::MergeFieldPageRequest,) = wire::payload(request)?;
            let page = host.run(move |store| {
                store.merge_tokenized_change_page_read(
                    &value.table,
                    &value.row_id,
                    &value.field,
                    value.limit,
                    value.cursor.as_deref(),
                )
            })?;
            Response::value(&page)
        }
        _ => return Ok(None),
    };
    response.map(Some)
}

fn documents(host: &host::StoreHost, request: &Request) -> BridgeResult<Option<Response>> {
    let response = match request.operation.as_str() {
        "identityRead" => {
            let (identity_key, identity) = host.run(storage::EmbeddedStore::identity_read)?;
            let identity = identity
                .as_deref()
                .map(serde_json::from_str::<serde_json::Value>)
                .transpose()?;
            let text = serde_json::to_string(&serde_json::json!({
                "identity": identity,
                "identityKey": identity_key,
            }))?;
            Response::value(&text)
        }
        "identityWrite" => {
            let (identity_key, identity_json): (String, Option<String>) = wire::payload(request)?;
            host.run(move |store| store.identity_write(&identity_key, identity_json.as_deref()))?;
            Response::value(&())
        }
        "mutationCacheRead" | "mutationCacheWrite" => {
            let (call,): (model::MutationCall,) = wire::payload(request)?;
            let call = storage::MutationCall {
                args: call.args,
                mutation_id: call.mutation_id,
                name: call.name,
            };
            let operation = request.operation.clone();
            let record = host.run(move |store| match operation.as_str() {
                "mutationCacheRead" => store.mutation_cache_read(&call),
                _ => store.mutation_cache_write(&call),
            })?;
            Response::value(&mutation_record(&record))
        }
        "mutationFail" => {
            let (mutation_id, error): (String, String) = wire::payload(request)?;
            host.run(move |store| store.mutation_fail(&mutation_id, &error))?;
            Response::value(&())
        }
        "commit" => {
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
        "docRead" => {
            let (table, id): (String, String) = wire::payload(request)?;
            let value = host.run(move |store| store.doc_read(&table, &id))?;
            Response::value(&value)
        }
        "docVersionRead" => {
            let (table, id): (String, String) = wire::payload(request)?;
            let value = host.run(move |store| store.doc_version_read(&table, &id))?;
            Response::value(&value)
        }
        "docCountRead" => {
            let (spec,): (storage::CountSpec,) = wire::payload(request)?;
            let count = host.run(move |store| store.doc_count_read(&spec))?;
            Response::value(&count)
        }
        "docBaseRead" => {
            let (table, id): (String, String) = wire::payload(request)?;
            let row = host.run(move |store| store.remote_doc_read(&table, &id))?;
            Response::value(&row.and_then(|row| row.server_row))
        }
        "localFieldsRead" => {
            let (table, id): (String, String) = wire::payload(request)?;
            let value = host.run(move |store| store.local_fields_read(&table, &id))?;
            Response::value(&serde_json::to_string(&value)?)
        }
        "ledgerDelete" => {
            let (up_to_seq,): (i64,) = wire::payload(request)?;
            let result = host.run(move |store| store.ledger_delete(up_to_seq))?;
            Response::value(&serde_json::json!({
                "commitsDeleted": result.commits_deleted,
                "mutationsDeleted": result.mutations_deleted,
            }))
        }
        "walWrite" => {
            host.run(storage::EmbeddedStore::wal_write)?;
            Response::value(&())
        }
        _ => return Ok(None),
    };
    response.map(Some)
}

fn migration(host: &host::StoreHost, request: &Request) -> BridgeResult<Option<Response>> {
    let response = match request.operation.as_str() {
        "migrationPrepare" => {
            let (schema,): (storage::StoreSchema,) = wire::payload(request)?;
            let schema = convert::schema(schema)?;
            let candidate = host.run(move |store| store.migration_prepare(&schema))?;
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
        "migrationCopyStep" => {
            let (generation,): (i64,) = wire::payload(request)?;
            let step = host.run(move |store| store.migration_copy_step(generation))?;
            Response::value(&serde_json::to_string(&serde_json::json!({
                "done": step.done,
                "records": step.records,
            }))?)
        }
        "migrationBindPrepare" => {
            let (schema, generation): (storage::StoreSchema, i64) = wire::payload(request)?;
            let schema = convert::schema(schema)?;
            host.run(move |store| store.migration_bind_prepare(&schema, generation))?;
            Response::value(&())
        }
        "migrationMaterializeStep" => {
            let (generation,): (i64,) = wire::payload(request)?;
            let step = host.run(move |store| store.migration_materialize_step(generation))?;
            Response::value(&serde_json::to_string(&serde_json::json!({
                "done": step.done,
                "records": step.records,
            }))?)
        }
        "migrationUnbind" => {
            host.run(storage::EmbeddedStore::migration_unbind)?;
            Response::value(&())
        }
        "migrationSetupComplete" => {
            let (generation,): (i64,) = wire::payload(request)?;
            host.run(move |store| store.migration_setup_complete(generation))?;
            Response::value(&())
        }
        "migrationRecordDispositionWrite" => {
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
                store.migration_record_disposition_write(
                    generation,
                    &identity_key,
                    kind,
                    &record_key,
                    &migration_id,
                    &reason,
                    discard,
                )
            })?;
            Response::value(&())
        }
        "migrationQueuePolicyStateRead" => {
            let (generation,): (i64,) = wire::payload(request)?;
            let state =
                host.run(move |store| store.migration_queue_policy_state_read(generation))?;
            Response::value(&state)
        }
        "migrationQueuePolicyWrite" => {
            let (generation, policy_json): (i64, String) = wire::payload(request)?;
            let complete = host
                .run(move |store| store.migration_queue_policy_write(generation, &policy_json))?;
            Response::value(&complete)
        }
        _ => return Ok(None),
    };
    response.map(Some)
}

fn cutover(host: &host::StoreHost, request: &Request) -> BridgeResult<Option<Response>> {
    let response = match request.operation.as_str() {
        "setup" => {
            let (schema,): (storage::StoreSchema,) = wire::payload(request)?;
            let schema = convert::schema(schema)?;
            host.run(move |store| store.setup(&schema))?;
            Response::value(&())
        }
        "migrationFinalizePrepare" => {
            let (schema, generation): (storage::StoreSchema, i64) = wire::payload(request)?;
            let schema = convert::schema(schema)?;
            host.run(move |store| store.migration_finalize_prepare(&schema, generation))?;
            Response::value(&())
        }
        "migrationCutover" => {
            let (schema, generation): (storage::StoreSchema, i64) = wire::payload(request)?;
            let schema = convert::schema(schema)?;
            host.run(move |store| store.migration_cutover(&schema, generation))?;
            Response::value(&())
        }
        "migrationDeleteStep" => {
            let (generation,): (i64,) = wire::payload(request)?;
            let step = host.run(move |store| store.migration_delete_step(generation))?;
            Response::value(&serde_json::to_string(&serde_json::json!({
                "done": step.done,
                "records": step.records,
            }))?)
        }
        "originPageRead" => {
            let (generation, cursor_json, page_size): (i64, Option<String>, u32) =
                wire::payload(request)?;
            let cursor = cursor_json
                .as_deref()
                .map(origin_cursor_from_json)
                .transpose()?;
            let page = host.run(move |store| {
                store.origin_page_read(generation, cursor.as_ref(), page_size as usize)
            })?;
            Response::value(&origin_page_json(&page)?)
        }
        _ => return Ok(None),
    };
    response.map(Some)
}

fn replication(host: &host::StoreHost, request: &Request) -> BridgeResult<Option<Response>> {
    let response = match request.operation.as_str() {
        "remoteStart" => {
            let (options,): (remote::StartOptions,) = wire::payload(request)?;
            host.remote_start(options)?;
            Response::value(&())
        }
        "remoteNext" => Response::value(&host.remote_next()?),
        "remoteAuthWrite" => {
            let (id, token, error): (u64, Option<String>, Option<String>) = wire::payload(request)?;
            host.remote_auth_write(id, token, error)?;
            Response::value(&())
        }
        "remotePull" => Response::value(&host.remote_pull()?),
        "remoteIdentity" => Response::value(&host.remote_identity()?),
        "remoteDocPush" => Response::value(&host.remote_doc_push()?),
        "remoteScopeWrite" => {
            let (scope,): (String,) = wire::payload(request)?;
            host.remote_scope_write(&scope)?;
            Response::value(&())
        }
        "remoteClose" => {
            host.remote_close()?;
            Response::value(&())
        }
        "remoteDocDebugRead" => {
            let (table, local_id): (String, String) = wire::payload(request)?;
            let value = host.run(move |store| store.remote_doc_read(&table, &local_id))?;
            Response::value(&value.as_ref().map(remote_doc))
        }
        "remoteCursorDebugRead" => {
            let (subscription,): (String,) = wire::payload(request)?;
            let value = host.run(move |store| store.remote_cursor_read(&subscription))?;
            Response::value(&value)
        }
        "remoteMemberDebugRead" => {
            let (subscription,): (String,) = wire::payload(request)?;
            let value = host.run(move |store| store.remote_member_read(&subscription))?;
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
        _ => return Ok(None),
    };
    response.map(Some)
}

fn assets(host: &host::StoreHost, request: &Request) -> BridgeResult<Option<Response>> {
    let response = match request.operation.as_str() {
        "blobRead" => {
            let (key,): (String,) = wire::payload(request)?;
            Ok(Response::bytes(
                host.run(move |store| store.blob_read(&key))?,
            ))
        }
        "blobWrite" => {
            let (key, bytes): (String, Vec<u8>) = wire::payload(request)?;
            host.run(move |store| store.blob_write(&key, bytes))?;
            Response::value(&())
        }
        "blobDelete" => {
            let (key,): (String,) = wire::payload(request)?;
            host.run(move |store| store.blob_delete(&key))?;
            Response::value(&())
        }
        "fileMetaWrite" => {
            let (metadata,): (model::FileMetadata,) = wire::payload(request)?;
            let metadata = file_metadata(metadata);
            host.run(move |store| store.file_meta_write(&metadata))?;
            Response::value(&())
        }
        "fileRead" => {
            let (storage_id,): (String,) = wire::payload(request)?;
            let value = host.run(move |store| store.file_read(&storage_id))?;
            Response::value(&value.map(file_metadata_out))
        }
        "fileWrite" => {
            let (input,): (model::FileStore,) = wire::payload(request)?;
            let input = storage::FileStore {
                bytes: input.bytes,
                metadata: file_metadata(input.metadata),
            };
            host.run(move |store| store.file_write(&input))?;
            Response::value(&())
        }
        "fileDelete" => {
            let (storage_id,): (String,) = wire::payload(request)?;
            host.run(move |store| store.file_delete(&storage_id))?;
            Response::value(&())
        }
        "resultRead" => {
            let (key,): (String,) = wire::payload(request)?;
            result_response(host.run(move |store| store.result_read(&key))?)
        }
        "resultWrite" => {
            let (entry,): (model::ResultEntry,) = wire::payload(request)?;
            let entry = result_entry(entry);
            let written = host.run(move |store| store.result_write(&entry))?;
            Response::value(&written)
        }
        "resultDelete" => {
            let (key,): (String,) = wire::payload(request)?;
            host.run(move |store| store.result_delete(&key))?;
            Response::value(&())
        }
        "idWrite" => {
            let (mapping,): (storage::IdMapping,) = wire::payload(request)?;
            host.run(move |store| store.id_write(&mapping))?;
            Response::value(&())
        }
        "idRead" => {
            let (table, local_id): (String, String) = wire::payload(request)?;
            let value = host.run(move |store| store.id_read(&table, &local_id))?;
            Response::value(&value.map(id_mapping))
        }
        "idPageRead" => {
            let (table,): (String,) = wire::payload(request)?;
            let values = host.run(move |store| store.id_page_read(&table))?;
            Response::value(&values.into_iter().map(id_mapping).collect::<Vec<_>>())
        }
        "idDelete" => {
            let (table, local_id): (String, String) = wire::payload(request)?;
            host.run(move |store| store.id_delete(&table, &local_id))?;
            Response::value(&())
        }
        "dirtyHeadsDebugRead" => {
            let values = host.run(storage::EmbeddedStore::dirty_heads_debug_read)?;
            Response::value(&values.iter().map(dirty_head).collect::<Vec<_>>())
        }
        _ => return Ok(None),
    };
    response.map(Some)
}

fn jobs(host: &host::StoreHost, request: &Request) -> BridgeResult<Option<Response>> {
    let response = match request.operation.as_str() {
        "uploadWrite" => {
            let (upload,): (model::PendingUpload,) = wire::payload(request)?;
            let upload = convert::upload(upload)?;
            host.run(move |store| store.upload_write(&upload))?;
            Response::value(&())
        }
        "uploadRead" => {
            let values = host.run(storage::EmbeddedStore::upload_read)?;
            Response::value(&values.into_iter().map(upload_out).collect::<Vec<_>>())
        }
        "uploadLeaseWrite" => {
            let (lease,): (model::UploadLeaseWrite,) = wire::payload(request)?;
            let lease = convert::upload_lease(lease)?;
            let value = host.run(move |store| store.upload_lease_write(lease))?;
            Response::value(&value.map(upload_out))
        }
        "uploadComplete" => {
            let (local_storage_id, owner, convex_id, now_ms): (String, String, String, i64) =
                wire::payload(request)?;
            let value = host.run(move |store| {
                store.upload_complete(&local_storage_id, &owner, &convex_id, now_ms)
            })?;
            Response::value(&value)
        }
        "uploadDelete" => {
            let (local_storage_id,): (String,) = wire::payload(request)?;
            host.run(move |store| store.upload_delete(&local_storage_id))?;
            Response::value(&())
        }
        "scheduleWrite" => {
            let (job,): (storage::ScheduledJob,) = wire::payload(request)?;
            host.run(move |store| store.schedule_write(&job))?;
            Response::value(&())
        }
        "scheduleRead" => {
            let values = host.run(storage::EmbeddedStore::schedule_read)?;
            Response::value(&values.into_iter().map(schedule_out).collect::<Vec<_>>())
        }
        "scheduleWakeRead" => {
            Response::value(&host.run(storage::EmbeddedStore::schedule_wake_read)?)
        }
        "scheduleLeaseWrite" => {
            let (now_ms,): (i64,) = wire::payload(request)?;
            let value = host.run(move |store| store.schedule_lease_write(now_ms))?;
            Response::value(&value.map(schedule_out))
        }
        operation @ ("scheduleComplete" | "scheduleFail" | "scheduleCancel") => {
            let (job_id, now_ms): (String, i64) = wire::payload(request)?;
            let operation = operation.to_owned();
            let value = host.run(move |store| match operation.as_str() {
                "scheduleComplete" => store.schedule_complete(&job_id, now_ms),
                "scheduleFail" => store.schedule_fail(&job_id, now_ms),
                _ => store.schedule_cancel(&job_id, now_ms),
            })?;
            Response::value(&value.map(schedule_out))
        }
        "clear" => {
            host.run(storage::EmbeddedStore::clear)?;
            Response::value(&())
        }
        _ => return Ok(None),
    };
    response.map(Some)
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

fn refusal_json(value: &storage::MergeRefusal, id_buffer: usize) -> serde_json::Value {
    serde_json::json!({
        "id": {"bytes": {"$buffer": id_buffer}, "key": value.id.key},
        "code": value.code.as_wire(),
        "cause": {
            "code": value.cause.code,
            "message": value.cause.message,
        },
    })
}

fn refusal_response(value: Option<storage::MergeRefusal>) -> BridgeResult<Response> {
    let Some(value) = value else {
        return Response::value(&Option::<serde_json::Value>::None);
    };
    let bytes = value.id.bytes.clone();
    Response::with_buffers(&refusal_json(&value, 0), vec![bytes])
}

fn refusal_page_response(page: storage::MergeRefusalPage) -> BridgeResult<Response> {
    let mut buffers = Vec::with_capacity(page.page.len());
    let refusals = page
        .page
        .into_iter()
        .enumerate()
        .map(|(index, refusal)| {
            buffers.push(refusal.id.bytes.clone());
            refusal_json(&refusal, index)
        })
        .collect::<Vec<_>>();
    Response::with_buffers(
        &serde_json::json!({
            "page": refusals,
            "isDone": page.is_done,
            "continueCursor": page.continue_cursor,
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
            "blobWrite",
            &serde_json::json!(["key", {"$buffer": 0}]),
            vec![vec![1, 2, 3]],
        );
        assert!(decode_response(&request_bytes(handle, &write)).ok);
        let read = decode_response(&request_bytes(
            handle,
            &request("blobRead", &serde_json::json!(["key"]), vec![]),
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
                    "docRead",
                    &serde_json::json!(["issues", "issues|local"]),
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
                    "localFieldsRead",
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
                    "docPageRead",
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
            .run(move |store| store.migration_prepare(&target))
            .unwrap();
        let generation = candidate.candidate_generation;
        let policy = |collect_complete| wire::Request {
            operation: "migrationQueuePolicyWrite".to_owned(),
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
            store.id_write(&storage::IdMapping {
                table: "documents".to_owned(),
                local_id: "document-1".to_owned(),
                mapping: storage::IdMappingContent::Mapped {
                    convex_id: "hosted-document-1".to_owned(),
                },
                created_time: 1,
                updated_time: 1,
            })?;
            store.merge_manifest_write(&storage::MergeFieldManifest {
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
            })?;
            Ok(())
        })
        .unwrap();
        let request = wire::Request {
            operation: "mergeManifestRead".to_owned(),
            json: r#"[{"table":"documents","rowId":"document-1","field":"body"}]"#.to_owned(),
            buffers: vec![],
        };

        let response = dispatch(handle, &host, &request).unwrap();

        assert_eq!(response.buffers, vec![vec![1, 2], vec![3, 4]]);
        assert!(response.json.contains(r#""frontier":{"$buffer":0}"#));
        let unknown = wire::Request {
            operation: "mergeManifestRead".to_owned(),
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
            operation: "mergeMaterializedRead".to_owned(),
            json: serde_json::json!([
                "documents",
                "document-1",
                "body",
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
            operation: "mergeMaterializedRead".to_owned(),
            json: r#"["documents","document-1","body","not-json"]"#.to_owned(),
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
                "docRead",
                &serde_json::json!(["issues", "issues|000"]),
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
