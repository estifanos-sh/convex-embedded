use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::Instant;

use crate::crdt::CrdtField;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use turso_core::Value;

use crate::clock::{wall_ms, wall_ns, Clock};
use crate::driver::TursoDriver;
use crate::error::StorageError;
use crate::sql;
use crate::sql::documents::{
    compile_count, compile_page_read, decode_cursor, encode_cursor, read_count_key,
    read_count_params, read_page_key, read_page_params, read_page_shape, Projection, ReadPlan,
};
use crate::sql::{DEFAULT_READ_PAGE, READ_CAP};
use crate::types::{
    origin_decode, origin_encode, AuthoritativeApplyResult, AuthoritativeRow, ColValue,
    CommitMutation, CommitOptions, CommitResult, CommitSource, CountSpec, CrdtOp, CrdtOperation,
    DeleteIn, DeleteResult, DirtyHeadDebug, DocWrite, FileMetadata, FileStore, IdMapping,
    IdMappingContent, MembershipRange, MigrationCandidate, MigrationStep, MutationCall,
    MutationRecord, MutationStatus, OriginCursor, OriginKind, OriginPage, OriginRecord, Page,
    PendingUpload, ReadSpec, RemoteMember, RemotePageWrite, RemotePageWriteResult, RemotePending,
    RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult, ResultEntry,
    RevKey, RevState, RowChange, RowChangeOp, RowHead, RowKey, ScheduledJob, ScheduledState,
    StoreContract, StoreSchema, TableDef, TablePlacement, UploadLease, UploadLeaseWrite,
    WriteBatch, ORIGIN_FLAG_DISCARDED, ORIGIN_FLAG_QUARANTINED,
};

mod author;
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
mod refusal;
mod remote;
mod repository;
mod result;
mod revision;
mod schedule;
mod upload;
mod writer;

use change::CrdtChangeField;
#[cfg(not(target_arch = "wasm32"))]
use lease::owner_lease;
use result::{result_disclosed_rows, result_disclosed_rows_from_paths, result_paths_encode};

static PATH_LOCKS: LazyLock<Mutex<FxHashMap<String, Weak<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(FxHashMap::default()));
static COMMIT_SEQ_CACHE: LazyLock<Mutex<FxHashMap<String, i64>>> =
    LazyLock::new(|| Mutex::new(FxHashMap::default()));
static NEXT_STORE_INSTANCE: AtomicU64 = AtomicU64::new(1);
const SCHEMA_SIGNATURE_KEY: &str = "schema_signature";
const SCHEMA_MANIFEST_KEY: &str = "schema_manifest";
const STORE_META_IDENTITY: &str = "";
const REMOTE_PUSH_ENVELOPE_PREFIX: &str = "push_envelope:";
const REMOTE_PUSH_ENVELOPE_PREFIX_END: &str = "push_envelope;";
const IDENTITY_STATE_META: &str = "identity_state";
const CRDT_WRITER_KEY_PREFIX: &str = "crdt_writer:";
const CRDT_WRITER_RECORD_BYTES: usize = 25;
const CRDT_WRITER_STORED_BYTES: usize = CRDT_WRITER_RECORD_BYTES + 4;
const CRDT_ACTOR_DRAW_LIMIT: usize = 16;
const CRDT_MATERIALIZED_CURSOR_KEY: &str = "crdt_materialized_cursor_key";
const REMOTE_CURSOR_PREFIX: &str = "pull:";
const ORIGIN_FLAGS_NONE: i64 = 0;
const REMOTE_SEED_MIN_BATCH: usize = 64;
const REMOTE_SEED_PARAMETER_BUDGET: usize = 900;
/// Bounds a field's whole causal base — its checkpoint plus the effects after it. It tracks the
/// wire checkpoint ceiling because the driver accepts a checkpoint that large: a lower bound here
/// would let a checkpoint land durably that no later read of the field could hydrate.
const REPOSITORY_HYDRATE_MAX_BYTES: usize = crate::WIRE_CHECKPOINT_MAX_BYTES;

struct CrdtWriterState {
    actor: [u8; 16],
    next_counter: Option<u64>,
}

struct CrdtWriterReservation {
    actor_id: String,
    counter: u64,
    epoch: i64,
}

#[cfg(any(test, feature = "testkit"))]
pub(crate) struct CrdtGroupRequest {
    pub effect_id: String,
    pub actor_id: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: crate::types::CrdtFieldKind,
    pub created_time: i64,
}

struct CrdtAuthorField {
    table: String,
    row_id: String,
    field: String,
    kind: crate::types::CrdtFieldKind,
}

#[cfg(any(test, feature = "testkit"))]
struct CrdtGroupPublication {
    effect_id: String,
    actor_id: String,
    created_time: i64,
}

pub(crate) struct CrdtGroupDraft {
    authority: Option<CrdtDraftAuthority>,
    author: merge::GroupAuthor,
}

struct CrdtDraftAuthority {
    field: CrdtAuthorField,
    #[cfg(any(test, feature = "testkit"))]
    publication: Option<CrdtGroupPublication>,
    epoch: i64,
    store_instance: u64,
    generation: i64,
}

#[cfg(any(test, feature = "testkit"))]
pub(crate) struct CrdtPublishedGroup {
    pub group_id: merge::GroupId,
    #[cfg(any(test, feature = "testkit"))]
    pub operation_ids: Vec<merge::OperationId>,
}

impl CrdtGroupDraft {
    pub(crate) fn capsule(&self) -> Result<Vec<u8>, StorageError> {
        self.author.capsule().map_err(StorageError::from)
    }

    pub(crate) fn from_capsule(bytes: &[u8]) -> Result<Self, StorageError> {
        Ok(Self {
            authority: None,
            author: merge::GroupAuthor::from_capsule(bytes).map_err(StorageError::from)?,
        })
    }

    pub(crate) fn encode_capsule(self) -> Result<merge::AuthoredGroup, StorageError> {
        if self.authority.is_some() {
            return Err(StorageError::Unsatisfiable(
                "durable CRDT draft cannot encode outside its store".to_owned(),
            ));
        }
        self.author.finish().map_err(StorageError::from)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) const fn group_id(&self) -> &merge::GroupId {
        self.author.group_id()
    }

    pub(crate) fn container_create(
        &mut self,
        kind: merge::protocol::ContainerKind,
    ) -> Result<merge::ContainerId, StorageError> {
        self.author
            .container_create(kind)
            .map_err(StorageError::from)
    }

    pub(crate) fn container_value(
        &self,
        container: &merge::ContainerId,
    ) -> Result<merge::protocol::CanonicalValue, StorageError> {
        self.author
            .container_value(container)
            .map_err(StorageError::from)
    }

    pub(crate) fn map_assign(
        &mut self,
        container: Option<&merge::ContainerId>,
        key: impl Into<String>,
        value: merge::protocol::CanonicalValue,
    ) -> Result<merge::OperationId, StorageError> {
        self.author
            .map_assign(container, key, value)
            .map_err(StorageError::from)
    }

    pub(crate) fn register_assign(
        &mut self,
        container: Option<&merge::ContainerId>,
        value: merge::protocol::CanonicalValue,
    ) -> Result<merge::OperationId, StorageError> {
        self.author
            .register_assign(container, value)
            .map_err(StorageError::from)
    }

    pub(crate) fn count_add(
        &mut self,
        container: Option<&merge::ContainerId>,
        delta: impl Into<String>,
    ) -> Result<merge::OperationId, StorageError> {
        self.author
            .count_add(container, delta)
            .map_err(StorageError::from)
    }

    pub(crate) fn set_add(
        &mut self,
        container: Option<&merge::ContainerId>,
        value: merge::protocol::CanonicalValue,
    ) -> Result<merge::OperationId, StorageError> {
        self.author
            .set_add(container, value)
            .map_err(StorageError::from)
    }

    pub(crate) fn set_retract(
        &mut self,
        container: Option<&merge::ContainerId>,
        value: merge::protocol::CanonicalValue,
    ) -> Result<merge::OperationId, StorageError> {
        self.author
            .set_retract(container, value)
            .map_err(StorageError::from)
    }

    pub(crate) fn map_retract(
        &mut self,
        container: Option<&merge::ContainerId>,
        key: impl Into<String>,
    ) -> Result<merge::OperationId, StorageError> {
        self.author
            .map_retract(container, key)
            .map_err(StorageError::from)
    }

    pub(crate) fn tree_insert(
        &mut self,
        container: &merge::ContainerId,
        parent: Option<&merge::NodeId>,
        after: Option<&merge::NodeId>,
        value: merge::protocol::CanonicalValue,
    ) -> Result<merge::NodeId, StorageError> {
        self.author
            .tree_insert(container, parent, after, value)
            .map_err(StorageError::from)
    }

    pub(crate) fn text_insert(
        &mut self,
        container: &merge::ContainerId,
        after: Option<&merge::ScalarId>,
        text: impl Into<String>,
    ) -> Result<merge::TextInsertion, StorageError> {
        self.author
            .text_insert(container, after, text)
            .map_err(StorageError::from)
    }

    pub(crate) fn position_capture(
        &self,
        container: Option<&merge::ContainerId>,
        parent: Option<&merge::NodeId>,
        index: u64,
        affinity: merge::token::PositionAffinity,
    ) -> Result<merge::GroupPosition, StorageError> {
        self.author
            .position_capture(container, parent, index, affinity)
            .map_err(StorageError::from)
    }

    pub(crate) fn position_end(
        &self,
        container: Option<&merge::ContainerId>,
        parent: Option<&merge::NodeId>,
        kind: merge::token::PositionKind,
    ) -> Result<merge::GroupPosition, StorageError> {
        self.author
            .position_end(container, parent, kind)
            .map_err(StorageError::from)
    }

    pub(crate) fn position_relative_id(
        &self,
        container: Option<&merge::ContainerId>,
        parent: Option<&merge::NodeId>,
        kind: merge::token::PositionKind,
        position: &merge::PositionId,
        affinity: merge::token::PositionAffinity,
    ) -> Result<merge::GroupPosition, StorageError> {
        self.author
            .position_relative_id(container, parent, kind, position, affinity)
            .map_err(StorageError::from)
    }

    pub(crate) fn position_relative_scalar(
        &self,
        container: Option<&merge::ContainerId>,
        scalar: &merge::ScalarId,
        affinity: merge::token::PositionAffinity,
    ) -> Result<merge::GroupPosition, StorageError> {
        self.author
            .position_relative_scalar(container, scalar, affinity)
            .map_err(StorageError::from)
    }

    pub(crate) fn text_insert_at(
        &mut self,
        container: Option<&merge::ContainerId>,
        position: &merge::GroupPosition,
        text: impl Into<String>,
    ) -> Result<merge::TextInsertion, StorageError> {
        self.author
            .text_insert_at(container, position, text)
            .map_err(StorageError::from)
    }

    pub(crate) fn sequence_insert_at(
        &mut self,
        container: Option<&merge::ContainerId>,
        position: &merge::GroupPosition,
        value: merge::protocol::CanonicalValue,
    ) -> Result<merge::ElementId, StorageError> {
        self.author
            .sequence_insert_at(container, position, value)
            .map_err(StorageError::from)
    }

    pub(crate) fn sequence_move_at(
        &mut self,
        container: Option<&merge::ContainerId>,
        element: &merge::ElementId,
        position: &merge::GroupPosition,
    ) -> Result<merge::OperationId, StorageError> {
        self.author
            .sequence_move_at(container, element, position)
            .map_err(StorageError::from)
    }

    pub(crate) fn sequence_retract(
        &mut self,
        container: Option<&merge::ContainerId>,
        element: &merge::ElementId,
    ) -> Result<merge::OperationId, StorageError> {
        self.author
            .sequence_retract(container, element)
            .map_err(StorageError::from)
    }

    pub(crate) fn tree_insert_at(
        &mut self,
        container: Option<&merge::ContainerId>,
        position: &merge::GroupPosition,
        value: merge::protocol::CanonicalValue,
    ) -> Result<merge::NodeId, StorageError> {
        self.author
            .tree_insert_at(container, position, value)
            .map_err(StorageError::from)
    }

    pub(crate) fn text_mark_assign(
        &mut self,
        container: Option<&merge::ContainerId>,
        scalars: &[merge::ScalarId],
        key: impl Into<String>,
        value: merge::protocol::CanonicalValue,
        affinity: merge::protocol::TextMarkAffinity,
    ) -> Result<merge::OperationId, StorageError> {
        self.author
            .text_mark_assign(container, scalars, key, value, affinity)
            .map_err(StorageError::from)
    }

    pub(crate) fn tree_move_at(
        &mut self,
        container: Option<&merge::ContainerId>,
        node: &merge::NodeId,
        position: &merge::GroupPosition,
    ) -> Result<merge::OperationId, StorageError> {
        self.author
            .tree_move_at(container, node, position)
            .map_err(StorageError::from)
    }

    pub(crate) fn tree_retract(
        &mut self,
        container: Option<&merge::ContainerId>,
        node: &merge::NodeId,
    ) -> Result<merge::OperationId, StorageError> {
        self.author
            .tree_retract(container, node)
            .map_err(StorageError::from)
    }

    pub(crate) fn text_mark_retract(
        &mut self,
        container: Option<&merge::ContainerId>,
        scalars: &[merge::ScalarId],
        key: impl Into<String>,
        affinity: merge::protocol::TextMarkAffinity,
    ) -> Result<merge::OperationId, StorageError> {
        self.author
            .text_mark_retract(container, scalars, key, affinity)
            .map_err(StorageError::from)
    }

    pub(crate) fn text_retract(
        &mut self,
        container: Option<&merge::ContainerId>,
        scalars: &[merge::ScalarId],
    ) -> Result<merge::OperationId, StorageError> {
        self.author
            .text_retract(container, scalars)
            .map_err(StorageError::from)
    }
}

fn crdt_root_kind(kind: crate::types::CrdtFieldKind) -> merge::protocol::ContainerKind {
    match kind {
        crate::types::CrdtFieldKind::Count => merge::protocol::ContainerKind::Count,
        crate::types::CrdtFieldKind::Set => merge::protocol::ContainerKind::Set,
        crate::types::CrdtFieldKind::Doc => merge::protocol::ContainerKind::Map,
        crate::types::CrdtFieldKind::Text => merge::protocol::ContainerKind::Text,
    }
}

#[cfg(any(test, feature = "testkit"))]
std::thread_local! {
    static FAIL_NEXT_CRDT_PUBLISH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static CRDT_ACTOR_DRAWS: std::cell::RefCell<Option<std::collections::VecDeque<[u8; 16]>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(any(test, feature = "testkit"))]
pub(crate) fn fail_next_crdt_publish() {
    FAIL_NEXT_CRDT_PUBLISH.set(true);
}

#[cfg(any(test, feature = "testkit"))]
pub(crate) fn set_crdt_actor_draws(draws: Vec<[u8; 16]>) {
    CRDT_ACTOR_DRAWS.with(|slot| *slot.borrow_mut() = Some(draws.into()));
}

fn remote_cursor_key_encode(subscription: &str) -> String {
    format!("{REMOTE_CURSOR_PREFIX}{subscription}")
}

fn crdt_writer_key(
    identity_key: &str,
    table: &str,
    row_id: &str,
    field: &str,
    epoch: i64,
) -> String {
    let mut hasher = Sha256::new();
    for part in [
        identity_key.as_bytes(),
        table.as_bytes(),
        row_id.as_bytes(),
        field.as_bytes(),
    ] {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part);
    }
    hasher.update(epoch.to_be_bytes());
    format!("{CRDT_WRITER_KEY_PREFIX}{}", hex(&hasher.finalize()))
}

fn crdt_actor_draw() -> [u8; 16] {
    #[cfg(any(test, feature = "testkit"))]
    if let Some(actor) = CRDT_ACTOR_DRAWS.with(|slot| {
        slot.borrow_mut()
            .as_mut()
            .map(|draws| draws.pop_front().unwrap_or([0; 16]))
    }) {
        return actor;
    }
    *uuid::Uuid::new_v4().as_bytes()
}

fn create_crdt_actor() -> Result<[u8; 16], StorageError> {
    for _ in 0..CRDT_ACTOR_DRAW_LIMIT {
        let actor = crdt_actor_draw();
        if actor != [0u8; 16] && actor != crate::crdt::SEED_ACTOR {
            return Ok(actor);
        }
    }
    Err(StorageError::Unsatisfiable(
        "CRDT actor entropy exhausted".to_owned(),
    ))
}

fn crdt_writer_crc32(bytes: &[u8]) -> u32 {
    let mut checksum = u32::MAX;
    for byte in bytes {
        checksum ^= u32::from(*byte);
        for _ in 0..8 {
            checksum = (checksum >> 1) ^ if checksum & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
    }
    checksum ^ u32::MAX
}

fn encode_crdt_writer_record(state: &CrdtWriterState) -> [u8; CRDT_WRITER_STORED_BYTES] {
    let mut encoded = [0; CRDT_WRITER_STORED_BYTES];
    encoded[..16].copy_from_slice(&state.actor);
    let counter = if let Some(counter) = state.next_counter {
        counter
    } else {
        encoded[16] = 1;
        u64::MAX
    };
    encoded[17..25].copy_from_slice(&counter.to_be_bytes());
    let checksum = crdt_writer_crc32(&encoded[..CRDT_WRITER_RECORD_BYTES]);
    encoded[CRDT_WRITER_RECORD_BYTES..].copy_from_slice(&checksum.to_be_bytes());
    encoded
}

fn decode_crdt_writer_record(encoded: &[u8]) -> Result<CrdtWriterState, StorageError> {
    let corrupt = || StorageError::Unsatisfiable("CRDT writer state is corrupt".to_owned());
    if encoded.len() != CRDT_WRITER_STORED_BYTES {
        return Err(corrupt());
    }
    let actor: [u8; 16] = encoded[..16].try_into().map_err(|_| corrupt())?;
    if actor == [0; 16] || actor == crate::crdt::SEED_ACTOR {
        return Err(corrupt());
    }
    let checksum = u32::from_be_bytes(
        encoded[CRDT_WRITER_RECORD_BYTES..]
            .try_into()
            .map_err(|_| corrupt())?,
    );
    if checksum != crdt_writer_crc32(&encoded[..CRDT_WRITER_RECORD_BYTES]) {
        return Err(corrupt());
    }
    let counter = u64::from_be_bytes(encoded[17..25].try_into().map_err(|_| corrupt())?);
    let next_counter = match (encoded[16], counter) {
        (0, counter) => Some(counter),
        (1, u64::MAX) => None,
        _ => return Err(corrupt()),
    };
    Ok(CrdtWriterState {
        actor,
        next_counter,
    })
}

#[cfg(any(test, feature = "testkit"))]
pub(crate) fn crdt_writer_record_encode(
    actor: [u8; 16],
    next_counter: Option<u64>,
) -> (Vec<u8>, String) {
    let encoded = encode_crdt_writer_record(&CrdtWriterState {
        actor,
        next_counter,
    });
    let checksum = u32::from_be_bytes(
        encoded[CRDT_WRITER_RECORD_BYTES..]
            .try_into()
            .expect("writer checksum has four bytes"),
    );
    (
        encoded[..CRDT_WRITER_RECORD_BYTES].to_vec(),
        format!("{checksum:08x}"),
    )
}

fn crdt_intent_needs_writer(intent: &crate::types::CrdtRepositoryIntentKind) -> bool {
    !matches!(
        intent,
        crate::types::CrdtRepositoryIntentKind::Initializer { .. }
            | crate::types::CrdtRepositoryIntentKind::Operation(
                crate::types::CrdtOperation::MergeApply { .. }
            )
    )
}

fn contract_matches_current_layout(contract: &StoreContract) -> bool {
    contract.has_exact_current_layout()
}

/// How long a claimed scheduled job holds its lease before another worker may reclaim it. A worker
/// that claims a job stamps `lease_until_ms = now_ms + SCHEDULE_LEASE_MS`; if it dies before
/// completing/failing/canceling, the job stays `Running` but becomes reclaimable once the lease
/// expires. Reclaim re-runs the job (at-least-once, matching Convex scheduler semantics) since the
/// prior attempt's outcome is unknown — scheduled functions must be idempotent.
pub const SCHEDULE_LEASE_MS: i64 = 60_000;

struct ProjectionRemoteIdMapping {
    local_id: String,
    stale_document_ids: FxHashSet<String>,
}

struct InitialCrdtValue {
    table: String,
    row_id: String,
    field: String,
    kind: crate::types::CrdtFieldKind,
    value: serde_json::Value,
}

/// Server rev identity stamped onto an archived conflict rev by `archive_current_rev_unlocked`.
/// `Default` (all `None`) is what the pull dirty-archive and stale-detach callers pass; the push
/// CAS-reject caller fills it from the values it already gathers for the `RetainedRevision`.
/// The shared `_id` postfix mirrors the `RetainedRevision`/`RevState` field names this struct carries
/// verbatim; renaming for the lint would break that one-to-one mapping.
#[allow(clippy::struct_field_names)]
#[derive(Default)]
struct ArchiveServerIds {
    server_rev_id: Option<String>,
    server_root_id: Option<String>,
    server_node_id: Option<String>,
    base_root_id: Option<String>,
    base_node_id: Option<String>,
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

#[allow(
    clippy::struct_field_names,
    reason = "the base prefix distinguishes server-confirmed state from the visible local edit"
)]
struct PendingLocalEdit {
    base_root_id: Option<String>,
    base_node_id: Option<String>,
    base_projection_hash: Option<String>,
}

struct RemoteSeedRecord {
    doc: DocWrite,
    mapping: IdMapping,
    head: RowHead,
}

pub struct EmbeddedStore {
    instance: u64,
    driver: TursoDriver,
    identity_key: core::MutableKey,
    selector_key: String,
    commit_seq_key: core::MutableKey,
    path_key: String,
    operation_lock: Arc<Mutex<()>>,
    #[cfg(not(target_arch = "wasm32"))]
    _owner_lease: Option<Arc<lease::OwnerLease>>,
    tables: Mutex<FxHashMap<String, Arc<documents::TableRuntime>>>,
    plans: Mutex<FxHashMap<String, Arc<ReadPlan>>>,
    clock: Mutex<Clock>,
    /// Highest `creation_time_ms` bound into a document row since the open transaction began.
    /// Reset by [`Self::transaction_begin_unlocked`] and flushed to the durable floor by
    /// [`Self::transaction_commit_unlocked`], so a rolled-back batch can never raise the floor.
    creation_time_pending: Mutex<f64>,
    /// Highest commit sequence allocated or bound into a ledger row since the open transaction
    /// began. Reset by [`Self::transaction_begin_unlocked`] and flushed to the durable mark by
    /// [`Self::transaction_commit_unlocked`], so a rejected pull cannot pin the sequence above
    /// every value it will ever hand out — the same reason authoritative results are observed
    /// after commit rather than during.
    commit_seq_pending: Mutex<i64>,
    replica_id: Mutex<Option<[u8; 16]>>,
    absent_mutations: Mutex<FxHashMap<String, MutationCall>>,
    remote_state_cache: Mutex<FxHashMap<(i64, String, String), SubscriptionStateDigest>>,
    hydrated_field_cache: Mutex<crate::crdt::HydratedFieldCache<CrdtField>>,
    /// Set only while a candidate materialization page is being written, and read only by
    /// [`Self::candidate_seed_keep_unlocked`].
    candidate_seed_source: Mutex<Option<Arc<StoreSchema>>>,
}

/// Remove CRDT values from a document before it crosses a durable ordinary-row boundary.
/// Materialized values are intentionally reconstructed only by `materialize_crdt_row_unlocked`.
///
/// `keep` names the field paths this one write must leave in place: the plain seed of a field the
/// target generation newly declares CRDT, on a row whose causal state does not exist yet. Only
/// candidate materialization supplies it, through [`EmbeddedStore::candidate_seed_keep_unlocked`].
fn durable_doc_data(table: &TableDef, data: &str, keep: &[String]) -> Result<String, StorageError> {
    validate_replicated_doc_data(table, data)?;
    if table.crdt_fields.is_empty() {
        return Ok(data.to_owned());
    }
    let mut fields = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(data)
        .map_err(|error| StorageError::Decode {
            expected: "replicated document JSON object",
            index: 0,
            got: error.to_string(),
        })?;
    for field in &table.crdt_fields {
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

/// Read a (possibly dotted) field path out of a materialized row's JSON, or `None` if absent.
fn read_json_path<'a>(value: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    let mut current = value;
    for segment in path.split('.') {
        current = current.as_object()?.get(segment)?;
    }
    Some(current)
}

/// [`read_json_path`] rooted at a row's field map rather than at a whole JSON value.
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

mod codec;
mod helpers;
mod lineage;
mod migration;
mod validate;

use codec::{
    crdt_effect_id_for_intent, crdt_effect_reference_encode, crdt_hydrated_field_key,
    crdt_hydration_effects, crdt_repository_intent_json, crdt_wire_op, decode_base64_field,
    direct_crdt_effect_id, json_array_values, json_array_values_mut, json_bytes, json_decode,
    json_f64, json_i64, json_map_str, json_optional_i64, json_optional_str, json_str, json_value,
    origin_cursor_json, origin_disposition_decode, origin_hash, origin_key,
    origin_payload_references, origin_record_reencode, remote_member_projection_hash,
    remote_result_content_hash, resolve_pending_commit_ts, revision_checkpoint_blob_keys,
};
use validate::{
    crdt_checkpoint_content_matches, crdt_checkpoint_fold_advances, expected_doc_indexes,
    is_sha256_hex, require_doc_base_columns, validate_crdt_checkpoint, validate_crdt_effect,
    validate_crdt_manifest, validate_crdt_repository_intent, validate_crdt_repository_key,
    validate_replicated_doc_data, validate_store_schema, validate_table_commit_source,
};

#[cfg(any(debug_assertions, test, feature = "testkit"))]
use helpers::row_to_rev_frontier;
use helpers::{
    append_doc, append_f64, append_json_string, blob_at, changed_tables, cols_are_in_table_order,
    combine_rollback, commit_seq_key, create_replica_id, hex, int_at, is_built_in_index,
    is_data_only_id, is_fresh_id, is_local_document_id_for_table, is_valid_ident, key_positions,
    lock, lock_key, materialized_row, max_commit_seq_params, optional_int_at, optional_text_at,
    order_col_value_at, path_lock, physical_index_columns, projection_logical_clock, real_at,
    record_order, remote_doc_encode, remote_doc_id_encode, replica_id_from_bytes,
    require_terminal_mutation_call, rev_lifecycle_at, row_changes, row_to_dirty_head,
    row_to_file_metadata, row_to_id_mapping, row_to_mutation_record, row_to_pending_upload,
    row_to_rev_state, row_to_scheduled_job, schedule_lease_params, text_at, text_ref_at,
    text_value, validate_ident, RecordOrder,
};

fn bootstrap_i64_read(driver: &TursoDriver, key: &str) -> Result<Option<i64>, StorageError> {
    driver.run_row(
        sql::bootstrap::READ_BOOTSTRAP,
        vec![text_value(key.to_owned())],
        |row| {
            let bytes = blob_at(row, 0)?;
            let text = std::str::from_utf8(&bytes).map_err(|error| {
                StorageError::IncompatibleStore(format!(
                    "bootstrap value {key} is not UTF-8: {error}"
                ))
            })?;
            text.parse::<i64>().map_err(|error| {
                StorageError::IncompatibleStore(format!(
                    "bootstrap value {key} is not an integer: {error}"
                ))
            })
        },
    )
}
