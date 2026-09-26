use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Weak};

use crate::cell::Value;
use crate::field::MergeField;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::clock::{millis, wall_ms, wall_ns, Clock};
use crate::driver::Driver;
use crate::error::StorageError;
use crate::guarded::Guarded;
use crate::row::Row;
use crate::sql;
use crate::sql::documents::Projection;
use crate::sql::{DEFAULT_READ_PAGE, READ_CAP};
use crate::types::{
    origin_decode, origin_encode, ArchivedRev, AuthoritativeApplyResult, AuthoritativeRow,
    ColValue, CommitMutation, CommitOptions, CommitResult, CommitSource, CountSpec, DeleteIn,
    DeleteResult, DirtyHeadDebug, Disposition, DocWrite, FileMetadata, FileStore, IdMapping,
    IdMappingContent, MergeOp, MergeOperation, MigrationCandidate, MigrationStep, MutationCall,
    MutationRecord, MutationStatus, OriginCursor, OriginKind, OriginPage, OriginRecord, Page,
    PendingUpload, ReadSpec, RemoteMember, RemotePageAttempt, RemotePageAttemptResolution,
    RemotePageReceipt, RemotePageWrite, RemotePageWriteResult, RemotePending,
    RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult, ResultEntry,
    RevKey, RevState, RowChange, RowChangeOp, RowHead, RowKey, ScheduledJob, ScheduledState,
    StoreContract, StoreSchema, TableDef, TablePlacement, UploadLease, UploadLeaseWrite,
    WriteBatch, ORIGIN_FLAG_DISCARDED, ORIGIN_FLAG_QUARANTINED,
};

mod author;
mod batch;
mod blob;
mod change;
mod core;
mod dirty;
mod documents;
mod effects;
mod file;
mod id;
mod lease;
mod ledger;
mod mutation;
mod origin;
pub(crate) mod projection;
mod reject;
mod remote;
mod repository;
mod result;
mod revision;
mod schedule;
#[cfg(feature = "testkit")]
pub mod testkit;
mod txn;
mod upload;
pub(crate) mod views;
pub(super) mod writer;
pub(crate) mod writer_state;

pub(crate) use txn::Txn;
pub use views::{wal::WalWrite, FieldAt};

use change::MergeChangeField;
#[cfg(not(target_arch = "wasm32"))]
use lease::owner_lease;
use result::{result_disclosed_rows, result_disclosed_rows_from_paths, result_paths_encode};

static PATH_LOCKS: LazyLock<Guarded<FxHashMap<String, Weak<Guarded<()>>>>> =
    LazyLock::new(|| Guarded::new(FxHashMap::default()));
static COMMIT_SEQ_CACHE: LazyLock<Guarded<FxHashMap<String, i64>>> =
    LazyLock::new(|| Guarded::new(FxHashMap::default()));
static NEXT_STORE_INSTANCE: AtomicU64 = AtomicU64::new(1);
const SCHEMA_SIGNATURE_KEY: &str = "schema_signature";
const SCHEMA_MANIFEST_KEY: &str = "schema_manifest";
const STORE_META_IDENTITY: &str = "";
const REMOTE_PUSH_ENVELOPE_PREFIX: &str = "push_envelope:";
const REMOTE_PUSH_ENVELOPE_PREFIX_END: &str = "push_envelope;";
const IDENTITY_STATE_META: &str = "identity_state";
const MERGE_MATERIALIZED_CURSOR_KEY: &str = "merge_materialized_cursor_key";
const REMOTE_CURSOR_PREFIX: &str = "pull:";
const ORIGIN_FLAGS_NONE: i64 = 0;
/// Row ids per batched page-read statement. Chunking keeps the `IN` list well under the engine's
/// bound-variable limit while collapsing a page's per-row reads into a few statements.
const PAGE_READ_BATCH_IDS: usize = 256;

/// Manifests for one page's rows, keyed by row id then field.
type MergeManifestIndex = FxHashMap<String, FxHashMap<String, crate::types::MergeFieldManifest>>;
const REPOSITORY_HYDRATE_MAX_BYTES: usize = crate::WIRE_CHECKPOINT_MAX_BYTES;

struct MergeWriterReservation {
    actor_id: String,
    counter: u64,
    epoch: i64,
}

struct MergeAuthorField {
    table: String,
    row_id: String,
    field: String,
    kind: crate::types::MergeFieldKind,
}

impl MergeAuthorField {
    fn at(&self) -> FieldAt<'_> {
        FieldAt::new(&self.table, &self.row_id, &self.field)
    }
}

pub(crate) struct MergeGroupDraft {
    authority: Option<MergeDraftAuthority>,
    pub(crate) author: merge::Author,
}

struct MergeDraftAuthority {
    field: MergeAuthorField,
    epoch: i64,
    store_instance: u64,
    generation: i64,
}

fn remote_cursor_key_encode(subscription: &str) -> String {
    format!("{REMOTE_CURSOR_PREFIX}{subscription}")
}

fn contract_matches_current_layout(contract: &StoreContract) -> bool {
    contract.has_exact_current_layout()
}

pub(crate) const SCHEDULE_LEASE_MS: i64 = 60_000;

struct ProjectionRemoteIdMapping {
    local_id: String,
    stale_document_ids: FxHashSet<String>,
}

struct InitialMergeValue {
    table: String,
    row_id: String,
    field: String,
    kind: crate::types::MergeFieldKind,
    value: serde_json::Value,
}

impl InitialMergeValue {
    fn at(&self) -> FieldAt<'_> {
        FieldAt::new(&self.table, &self.row_id, &self.field)
    }
}

struct DirtyHead {
    row: RowKey,
    change: RowChange,
    first_commit_seq: i64,
    updated_commit_seq: i64,
    created_time: i64,
    updated_time: i64,
    server_document_id: Option<String>,
    base_projection_hash: Option<String>,
    base_root_id: Option<String>,
    base_node_id: Option<String>,
    logical_clock: f64,
}

impl DirtyHead {
    pub(super) fn decode(row: Row<'_>) -> Result<Self, StorageError> {
        let op_text = row.text(2)?;
        let Some(op) = RowChangeOp::decode(&op_text) else {
            return Err(StorageError::Decode {
                expected: "dirty head operation",
                index: 2,
                got: op_text,
            });
        };
        Ok(Self {
            row: RowKey {
                table: row.text(0)?,
                document_id: row.text(1)?,
            },
            change: RowChange {
                op,
                table: row.text(0)?,
                id: row.text(1)?,
                row: None,
            },
            first_commit_seq: row.int(3)?,
            updated_commit_seq: row.int(4)?,
            created_time: row.int(5)?,
            updated_time: row.int(6)?,
            server_document_id: row.optional_text(7)?,
            base_projection_hash: row.optional_text(8)?,
            base_root_id: row.optional_text(9)?,
            base_node_id: row.optional_text(10)?,
            logical_clock: row.real(11)?,
        })
    }
}

#[derive(Clone, Copy, Default)]
struct SubscriptionStateDigest {
    xor: [u8; 32],
    count: u64,
}

impl SubscriptionStateDigest {
    fn write(&mut self, member_hash: &[u8; 32]) {
        for (target, source) in self.xor.iter_mut().zip(member_hash) {
            *target ^= source;
        }
    }

    fn finish(self) -> Vec<u8> {
        let mut hash = Sha256::new();
        hash.update(b"convex-embedded-remote-subscription-state");
        hash.update(self.count.to_be_bytes());
        hash.update(self.xor);
        hash.finalize().to_vec()
    }
}

/// What the store keeps resident of one subscription, by generation, identity and subscription:
/// its state digest, and its membership as committed, so a page diffs its members against it and
/// writes what changed without reading the whole membership back. A change to a projection head
/// drops the digest and keeps the membership; a rolled-back transaction drops both.
#[derive(Default)]
struct SubscriptionState {
    digest: Option<SubscriptionStateDigest>,
    members: Option<Arc<FxHashSet<RemoteMember>>>,
}

/// The server-confirmed state a visible local edit was made on.
struct LocalEditBase {
    root_id: Option<String>,
    node_id: Option<String>,
    projection_hash: Option<String>,
}

pub struct EmbeddedStore {
    instance: u64,
    open_id: [u8; 16],
    driver: Driver,
    identity_key: Guarded<String>,
    selector_key: String,
    commit_seq_key: Guarded<String>,
    path_key: String,
    operation_lock: Arc<Guarded<()>>,
    #[cfg(not(target_arch = "wasm32"))]
    owner_lease: Guarded<Option<Arc<lease::OwnerLease>>>,
    tables: Guarded<FxHashMap<String, Arc<documents::TableRuntime>>>,
    clock: Guarded<Clock>,
    creation_time_pending: Guarded<f64>,
    commit_seq_pending: Guarded<i64>,
    replica_id: Guarded<Option<[u8; 16]>>,
    absent_mutations: Guarded<FxHashMap<String, MutationCall>>,
    remote_state_cache: Guarded<FxHashMap<(i64, String, String), SubscriptionState>>,
    hydrated_field_cache: Guarded<crate::field::HydratedFieldCache<MergeField>>,
    /// Writer states reserved ahead of the durable record, by writer key. Authoring a group
    /// advances a field's actor counter here and writes nothing; the counter becomes durable in
    /// the transaction that appends the first effect carrying it. A counter reserved for a group
    /// that never commits is reused, which is safe because no persisted effect names it.
    merge_writer_reserved: Guarded<FxHashMap<String, MergeWriterState>>,
    /// Reserved writer states the transaction in flight replaced, with what they replaced, so a
    /// rollback returns the counter a failed group took.
    merge_writer_staged: Guarded<Vec<(String, Option<MergeWriterState>)>>,
    /// Cache entries the transaction in flight inserted for versions it is writing. They are
    /// visible to the rest of the transaction and stay if it commits; a rollback removes exactly
    /// them, so the cache only ever describes durable versions.
    hydrated_field_staged: Guarded<Vec<crate::field::HydratedFieldKey>>,
    /// The last change baseline derived, by field and version: a reader pages through one
    /// baseline in several reads, and deriving it once per page would cost the whole field each
    /// time.
    change_baseline_cache: Guarded<Option<(ChangeBaselineKey, Arc<[merge::change::ChangeItem]>)>>,
    /// Whether each field's journal holds a baseline, as the last scan of its retained versions
    /// found it. Every commit asks; scanning the window each time would charge a keystroke the
    /// window's length. An entry is dropped when the window is cut or a baseline is written.
    change_baseline_active: Guarded<FxHashMap<(String, String, String), bool>>,
    candidate_seed_source: Guarded<Option<Arc<StoreSchema>>>,
    wal_checkpoint_due: AtomicBool,
    closed: AtomicBool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ChangeBaselineKey {
    table: String,
    row_id: String,
    field: String,
    kind: crate::types::MergeFieldKind,
    epoch: i64,
    version: i64,
}

fn durable_doc_data(table: &TableDef, data: &str, keep: &[String]) -> Result<String, StorageError> {
    table.replicated_data(data)?;
    if table.merge_fields.is_empty() {
        return Ok(data.to_owned());
    }
    let mut fields = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(data)
        .map_err(|error| StorageError::Decode {
            expected: "replicated document JSON object",
            index: 0,
            got: error.to_string(),
        })?;
    for field in &table.merge_fields {
        if keep.iter().any(|kept| kept == &field.field) {
            continue;
        }
        remove_json_path(&mut fields, &field.field);
    }
    serde_json::to_string(&fields).map_err(|error| StorageError::Decode {
        expected: "durable ordinary document JSON",
        index: 0,
        got: error.to_string(),
    })
}

fn read_json_path<'a>(value: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    let mut current = value;
    for segment in path.split('.') {
        current = current.as_object()?.get(segment)?;
    }
    Some(current)
}

fn map_json_path<'a>(
    object: &'a serde_json::Map<String, serde_json::Value>,
    path: &str,
) -> Option<&'a serde_json::Value> {
    match path.split_once('.') {
        None => object.get(path),
        Some((head, rest)) => read_json_path(object.get(head)?, rest),
    }
}

fn remove_json_path(object: &mut serde_json::Map<String, serde_json::Value>, path: &str) {
    let mut segments = path.split('.').peekable();
    let Some(first) = segments.next() else {
        return;
    };
    let mut current = object;
    while let Some(segment) = segments.next() {
        if segments.peek().is_none() {
            current.remove(segment);
            return;
        }
        let Some(serde_json::Value::Object(next)) = current.get_mut(segment) else {
            return;
        };
        current = next;
    }
    current.remove(first);
}

fn set_json_path(
    object: &mut serde_json::Map<String, serde_json::Value>,
    path: &str,
    value: serde_json::Value,
) {
    match path.split_once('.') {
        None => {
            object.insert(path.to_owned(), value);
        }
        Some((head, rest)) => {
            let child = object
                .entry(head.to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
            if let serde_json::Value::Object(child) = child {
                set_json_path(child, rest, value);
            } else {
                let mut map = serde_json::Map::new();
                set_json_path(&mut map, rest, value);
                *child = serde_json::Value::Object(map);
            }
        }
    }
}

fn parse_json_row(row: &str) -> Result<serde_json::Value, StorageError> {
    serde_json::from_str(row).map_err(|error| StorageError::Decode {
        expected: "json row",
        index: 0,
        got: error.to_string(),
    })
}

pub(crate) mod codec;
pub(super) mod lineage;
mod migration;

use codec::{
    decode_base64_field, json_array_values, json_array_values_mut, json_bytes, json_decode,
    json_f64, json_i64, json_map_str, json_optional_i64, json_optional_str, json_str, json_value,
    merge_effect_id_for_intent, merge_effect_reference_encode, merge_hydrated_field_key,
    merge_hydration_effects, merge_repository_intent_json, merge_wire_op, origin_cursor_json,
    origin_disposition_decode, origin_hash, origin_key, origin_payload_references,
    origin_record_reencode, remote_member_projection_hash, remote_result_content_hash,
    resolve_pending_commit_ts, revision_checkpoint_blob_keys,
};
use writer_state::MergeWriterState;

pub(crate) use crate::driver::text_value;
use crate::row::count;
use crate::types::Ident;
use core::commit_seq_key;
use merge::bytes::hex;
use writer::replica_id_decode;
