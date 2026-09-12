use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::Instant;
#[cfg(not(target_arch = "wasm32"))]
use std::{fs::OpenOptions, path::Path};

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

mod change;
mod refusal;
mod result;

use change::CrdtChangeField;
use result::{result_disclosed_rows, result_disclosed_rows_from_paths, result_paths_encode};

static PATH_LOCKS: LazyLock<Mutex<FxHashMap<String, Weak<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(FxHashMap::default()));
#[cfg(not(target_arch = "wasm32"))]
static PATH_OWNERS: LazyLock<Mutex<FxHashMap<String, Weak<OwnerLease>>>> =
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

#[cfg(not(target_arch = "wasm32"))]
struct OwnerLease {
    _file: std::fs::File,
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

struct TableRuntime {
    column_positions: FxHashMap<String, usize>,
    def: Arc<TableDef>,
    delete_sql: String,
    read_sql: String,
    update_data_sql: String,
    doc_write_sql: String,
}

impl TableRuntime {
    fn new(def: TableDef) -> Self {
        let column_positions = def
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| (column.name.clone(), index))
            .collect();
        let read_sql = sql::documents::read_doc(&def.name);
        let update_data_sql = sql::documents::update_doc_data(&def.name);
        let doc_write_sql = sql::documents::write_doc(&def);
        let delete_sql = sql::documents::delete_doc(&def.name);
        Self {
            column_positions,
            def: Arc::new(def),
            delete_sql,
            read_sql,
            update_data_sql,
            doc_write_sql,
        }
    }
}

pub struct EmbeddedStore {
    instance: u64,
    driver: TursoDriver,
    identity_key: MutableKey,
    selector_key: String,
    commit_seq_key: MutableKey,
    path_key: String,
    operation_lock: Arc<Mutex<()>>,
    #[cfg(not(target_arch = "wasm32"))]
    _owner_lease: Option<Arc<OwnerLease>>,
    tables: Mutex<FxHashMap<String, Arc<TableRuntime>>>,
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

struct MutableKey(Mutex<String>);

impl MutableKey {
    fn new(value: String) -> Self {
        Self(Mutex::new(value))
    }

    fn clone(&self) -> String {
        lock(&self.0).clone()
    }

    fn write(&self, value: String) {
        *lock(&self.0) = value;
    }
}

impl EmbeddedStore {
    pub fn open(path: &str) -> Result<Self, StorageError> {
        Self::open_with_identity_key(path, "")
    }

    #[allow(
        clippy::too_many_lines,
        reason = "opening validates the physical layout before exposing the store"
    )]
    pub fn open_with_identity_key(path: &str, identity_key: &str) -> Result<Self, StorageError> {
        let path_key = lock_key(path);
        let operation_lock = path_lock(path);
        #[cfg(not(target_arch = "wasm32"))]
        let owner_lease = owner_lease(path, &path_key)?;
        let driver = {
            let _guard = lock(&operation_lock);
            TursoDriver::open(path)?
        };
        let mut has_tables = false;
        let mut has_bootstrap = false;
        driver.run_rows(sql::bootstrap::LIST_TABLES, Vec::new(), |row| {
            has_tables = true;
            if text_ref_at(row, 0)? == sql::bootstrap::BOOTSTRAP {
                has_bootstrap = true;
            }
            Ok(())
        })?;
        if has_tables && !has_bootstrap {
            return Err(StorageError::IncompatibleStore(
                "the store has no current bootstrap layout; the store was preserved".to_owned(),
            ));
        }
        if has_bootstrap {
            let active_contract = driver
                .run_row(
                    sql::bootstrap::READ_BOOTSTRAP,
                    vec![text_value(sql::bootstrap::ACTIVE_CONTRACT_KEY.to_owned())],
                    |row| {
                        let bytes = blob_at(row, 0)?;
                        serde_json::from_slice::<StoreContract>(&bytes).map_err(|error| {
                            StorageError::IncompatibleStore(format!(
                                "bootstrap active contract is corrupt: {error}; the store was preserved"
                            ))
                        })
                    },
                )?
                .ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "bootstrap has no active contract; the store was preserved".to_owned(),
                    )
                })?;
            if !contract_matches_current_layout(&active_contract) {
                return Err(StorageError::IncompatibleStore(
                    "the active contract does not match the current exact physical layout; the store was preserved"
                        .to_owned(),
                ));
            }
            let generation = bootstrap_i64_read(&driver, sql::bootstrap::ACTIVE_GENERATION_KEY)?
                .ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "bootstrap has no active generation; the store was preserved".to_owned(),
                    )
                })?;
            driver.generation_write(generation);
        }
        Ok(Self {
            instance: NEXT_STORE_INSTANCE.fetch_add(1, Ordering::Relaxed),
            driver,
            identity_key: MutableKey::new(identity_key.to_owned()),
            selector_key: identity_key.to_owned(),
            commit_seq_key: MutableKey::new(commit_seq_key(&path_key, identity_key)),
            path_key,
            operation_lock,
            #[cfg(not(target_arch = "wasm32"))]
            _owner_lease: owner_lease,
            tables: Mutex::new(FxHashMap::default()),
            plans: Mutex::new(FxHashMap::default()),
            clock: Mutex::new(Clock::new()),
            creation_time_pending: Mutex::new(0.0),
            commit_seq_pending: Mutex::new(0),
            replica_id: Mutex::new(None),
            absent_mutations: Mutex::new(FxHashMap::default()),
            remote_state_cache: Mutex::new(FxHashMap::default()),
            hydrated_field_cache: Mutex::new(crate::crdt::HydratedFieldCache::new(
                128,
                8 * 1024 * 1024,
            )),
            candidate_seed_source: Mutex::new(None),
        })
    }

    pub fn open_with_cached_identity_key(
        path: &str,
        selector_key: &str,
        default_identity_key: &str,
    ) -> Result<Self, StorageError> {
        let opened = Instant::now();
        let mut store = Self::open_with_identity_key(path, default_identity_key)?;
        selector_key.clone_into(&mut store.selector_key);
        let listed = Instant::now();
        let tables = store.read_tables()?;
        crate::log_open_phase("read_tables", listed);
        let cached = Instant::now();
        let meta_table = sql::bootstrap::generation_identifier(
            sql::ledger::META_TABLE,
            store.driver.generation(),
        );
        if tables.iter().any(|table| table == &meta_table) {
            if let Some(state) =
                store.read_meta_for_identity_unlocked(selector_key, IDENTITY_STATE_META)?
            {
                let (identity_key, identity_json): (String, Option<String>) =
                    serde_json::from_str(&state).map_err(|error| {
                        StorageError::IncompatibleStore(format!(
                            "the cached identity state is corrupt: {error}"
                        ))
                    })?;
                store.identity_write(&identity_key, identity_json.as_deref())?;
            }
        }
        crate::log_open_phase("cached_identity", cached);
        crate::log_open_phase("open_total", opened);
        Ok(store)
    }

    pub fn identity_read(&self) -> Result<(String, Option<String>), StorageError> {
        let _guard = lock(&self.operation_lock);
        let identity_key = self.identity_key.clone();
        let state = self
            .read_meta_for_identity_unlocked(&self.selector_key, IDENTITY_STATE_META)?
            .map(|state| {
                serde_json::from_str::<(String, Option<String>)>(&state).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "the cached identity state is corrupt: {error}"
                    ))
                })
            })
            .transpose()?;
        let identity_json = match state {
            Some((stored_key, identity)) if stored_key == identity_key => identity,
            Some(_) => {
                return Err(StorageError::IncompatibleStore(
                    "the cached identity key does not match the active partition".to_owned(),
                ));
            }
            None => None,
        };
        Ok((identity_key, identity_json))
    }

    pub fn identity_write(
        &self,
        identity_key: &str,
        identity_json: Option<&str>,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let state = serde_json::to_string(&(identity_key, identity_json))
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let has_origin = self
            .read_tables()?
            .iter()
            .any(|table| table == sql::bootstrap::ORIGIN);
        let replica_id = self.transaction_unlocked(|| {
            self.write_meta_for_identity_unlocked(&self.selector_key, IDENTITY_STATE_META, &state)?;
            if has_origin {
                self.origin_write_for_identity_unlocked(
                    identity_key,
                    OriginKind::Identity,
                    self.selector_key.as_bytes(),
                    state.as_bytes(),
                )?;
                return self
                    .ensure_replica_for_identity_unlocked(identity_key)
                    .map(Some);
            }
            Ok(None)
        })?;
        if self.identity_key.clone() == identity_key {
            if let Some(replica_id) = replica_id {
                *lock(&self.replica_id) = Some(replica_id);
            }
            return Ok(());
        }
        self.identity_key.write(identity_key.to_owned());
        self.commit_seq_key
            .write(commit_seq_key(&self.path_key, identity_key));
        *lock(&self.replica_id) = replica_id;
        lock(&self.absent_mutations).clear();
        *lock(&self.clock) = Clock::new();
        self.reset_commit_seq_cache(self.commit_seq_high_unlocked()?);
        let high = self.creation_time_high_unlocked()?;
        lock(&self.clock).observe(high);
        Ok(())
    }

    pub fn setup(&self, schema: &StoreSchema) -> Result<(), StorageError> {
        let started = Instant::now();
        let result = self.setup_inner(schema);
        crate::log_open_phase("setup", started);
        result
    }

    fn setup_inner(&self, schema: &StoreSchema) -> Result<(), StorageError> {
        validate_store_schema(schema)?;
        let current_signature = schema.hash.clone();
        let schema_manifest = serde_json::to_string(schema)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let _guard = lock(&self.operation_lock);
        let existing_tables = self.read_tables()?;
        let has_bootstrap = existing_tables
            .iter()
            .any(|table| table == sql::bootstrap::BOOTSTRAP);
        if has_bootstrap {
            let generation = self
                .driver
                .run_row(
                    sql::bootstrap::READ_BOOTSTRAP,
                    vec![text_value(sql::bootstrap::ACTIVE_GENERATION_KEY.to_owned())],
                    |row| {
                        let bytes = blob_at(row, 0)?;
                        let text = std::str::from_utf8(&bytes).map_err(|error| {
                            StorageError::IncompatibleStore(format!(
                                "active generation is not UTF-8: {error}"
                            ))
                        })?;
                        text.parse::<i64>().map_err(|error| {
                            StorageError::IncompatibleStore(format!(
                                "active generation is invalid: {error}"
                            ))
                        })
                    },
                )?
                .ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "bootstrap has no active generation; the store was preserved".to_owned(),
                    )
                })?;
            self.driver.generation_write(generation);
        }
        if existing_tables.is_empty() {
            self.replace_store_unlocked(
                schema,
                &current_signature,
                &schema_manifest,
                &existing_tables,
            )?;
            self.activate_schema_unlocked(schema)?;
            self.ensure_replica_id_unlocked()?;
            return Ok(());
        }
        if !has_bootstrap {
            return Err(StorageError::IncompatibleStore(
                "the store has no current bootstrap layout; the existing store was preserved"
                    .to_owned(),
            ));
        }
        let active = self
            .bootstrap_contract_read_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active contract; the existing store was preserved".to_owned(),
                )
            })?;
        if !contract_matches_current_layout(&active) {
            return Err(StorageError::IncompatibleStore(
                "the active contract does not match the current exact physical layout; the existing store was preserved"
                    .to_owned(),
            ));
        }
        let requested = StoreContract::for_schema(schema);
        self.leader_fence_validate_for_contract_unlocked(&active)?;
        let active_setup = self.setup_hash_read_unlocked(sql::bootstrap::ACTIVE_SETUP_HASH_KEY)?;
        let requested_setup = Self::target_setup_hash(&active_setup, schema);
        if !active.has_same_candidate_identity(&requested) || requested_setup != active_setup {
            return Err(StorageError::IncompatibleStore(
                "the store contract changed; use the device migration runner instead of direct setup"
                    .to_owned(),
            ));
        }
        self.validate_physical_schema_unlocked(schema)?;
        self.activate_schema_unlocked(schema)?;
        self.ensure_replica_id_unlocked()?;
        Ok(())
    }

    fn stored_schema_manifest_unlocked(&self) -> Result<Option<StoreSchema>, StorageError> {
        self.read_meta_unlocked(SCHEMA_MANIFEST_KEY)?
            .map(|manifest| {
                serde_json::from_str(&manifest).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "the stored schema manifest is corrupt: {error}; the existing store was preserved"
                    ))
                })
            })
            .transpose()
    }

    fn replace_store_unlocked(
        &self,
        schema: &StoreSchema,
        schema_signature: &str,
        schema_manifest: &str,
        existing_tables: &[String],
    ) -> Result<(), StorageError> {
        let previous_generation = self.driver.generation();
        self.transaction_begin_unlocked()?;
        let written = (|| {
            for table in existing_tables {
                self.driver
                    .execute(&sql::core::drop_table(table), Vec::new())?;
            }
            self.driver
                .execute(sql::bootstrap::CREATE_BOOTSTRAP, Vec::new())?;
            self.driver
                .execute(sql::bootstrap::CREATE_ORIGIN, Vec::new())?;
            self.driver
                .execute(sql::bootstrap::CREATE_ORIGIN_PAYLOAD, Vec::new())?;
            self.write_bootstrap_unlocked(sql::bootstrap::NEXT_GENERATION_KEY, b"2")?;
            self.driver.generation_write(1);
            self.create_system_schema_unlocked()?;
            self.create_doc_schema_unlocked(schema)?;
            self.write_meta_unlocked(SCHEMA_SIGNATURE_KEY, schema_signature)?;
            self.write_meta_unlocked(SCHEMA_MANIFEST_KEY, schema_manifest)?;
            self.write_bootstrap_unlocked(sql::bootstrap::ACTIVE_GENERATION_KEY, b"1")?;
            self.write_bootstrap_unlocked(
                sql::bootstrap::ACTIVE_SETUP_HASH_KEY,
                schema.setup_hash.as_bytes(),
            )?;
            self.write_bootstrap_unlocked(sql::bootstrap::LEADER_FENCE_KEY, b"0")?;
            let contract = serde_json::to_vec(&StoreContract::for_schema(schema))
                .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
            self.write_bootstrap_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY, &contract)?;
            Ok(())
        })();
        match written {
            Ok(()) => self.commit_transaction_unlocked()?,
            Err(error) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.driver.generation_write(previous_generation);
                return Err(combine_rollback(error, rolled));
            }
        }
        *lock(&self.replica_id) = None;
        self.reset_commit_seq_cache(0);
        self.driver.clear_statements();
        Ok(())
    }

    fn write_bootstrap_unlocked(&self, key: &str, value: &[u8]) -> Result<(), StorageError> {
        self.driver.execute(
            sql::bootstrap::WRITE_BOOTSTRAP,
            vec![text_value(key.to_owned()), Value::Blob(value.to_vec())],
        )
    }

    fn leader_fence_read_unlocked(&self) -> Result<i64, StorageError> {
        let bytes = self
            .bootstrap_read_unlocked(sql::bootstrap::LEADER_FENCE_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "leader fence is missing; the store was preserved".to_owned(),
                )
            })?;
        let value = std::str::from_utf8(&bytes).map_err(|error| {
            StorageError::IncompatibleStore(format!(
                "leader fence is not UTF-8: {error}; the store was preserved"
            ))
        })?;
        let canonical = value == "0"
            || value
                .as_bytes()
                .first()
                .is_some_and(|first| first.is_ascii_digit() && *first != b'0')
                && value.as_bytes()[1..].iter().all(u8::is_ascii_digit);
        if !canonical {
            return Err(StorageError::IncompatibleStore(
                "leader fence is not a canonical nonnegative integer; the store was preserved"
                    .to_owned(),
            ));
        }
        value.parse::<i64>().map_err(|error| {
            StorageError::IncompatibleStore(format!(
                "leader fence is outside the signed integer range: {error}; the store was preserved"
            ))
        })
    }

    fn leader_fence_validate_for_contract_unlocked(
        &self,
        contract: &StoreContract,
    ) -> Result<(), StorageError> {
        if !contract.has_exact_current_layout() {
            return Err(StorageError::IncompatibleStore(
                "active contract does not match the current exact physical layout; the store was preserved"
                    .to_owned(),
            ));
        }
        self.leader_fence_read_unlocked().map(|_| ())
    }

    /// Writes one originated semantic record in the caller's transaction.
    fn origin_write_unlocked(
        &self,
        kind: OriginKind,
        record_key: &[u8],
        payload: &[u8],
    ) -> Result<(), StorageError> {
        self.origin_write_for_identity_unlocked(
            &self.identity_key.clone(),
            kind,
            record_key,
            payload,
        )
    }

    fn origin_write_for_identity_unlocked(
        &self,
        identity_key: &str,
        kind: OriginKind,
        record_key: &[u8],
        payload: &[u8],
    ) -> Result<(), StorageError> {
        self.origin_write_for_generation_identity_unlocked(
            self.driver.generation(),
            identity_key,
            kind,
            record_key,
            payload,
        )
    }

    fn origin_write_for_generation_identity_unlocked(
        &self,
        generation: i64,
        identity_key: &str,
        kind: OriginKind,
        record_key: &[u8],
        payload: &[u8],
    ) -> Result<(), StorageError> {
        let kind = kind as i64;
        let payload_hash = origin_hash(identity_key, kind, record_key, ORIGIN_FLAGS_NONE, payload);
        self.driver.execute(
            sql::bootstrap::WRITE_ORIGIN,
            vec![
                Value::from_i64(generation),
                text_value(identity_key.to_owned()),
                Value::from_i64(kind),
                Value::Blob(record_key.to_vec()),
                Value::from_i64(ORIGIN_FLAGS_NONE),
                Value::Blob(payload.to_vec()),
                Value::Blob(payload_hash),
            ],
        )
    }

    fn origin_delete_unlocked(
        &self,
        kind: OriginKind,
        record_key: &[u8],
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::bootstrap::DELETE_ORIGIN,
            vec![
                Value::from_i64(self.driver.generation()),
                text_value(self.identity_key.clone()),
                Value::from_i64(kind as i64),
                Value::Blob(record_key.to_vec()),
            ],
        )
    }

    /// Bounded frozen-ledger read used by the dedicated migration runner.
    pub fn origin_page_read(
        &self,
        generation: i64,
        after: Option<&OriginCursor>,
        page_size: usize,
    ) -> Result<OriginPage, StorageError> {
        if page_size == 0 || page_size > READ_CAP {
            return Err(StorageError::Unsatisfiable(format!(
                "origin page size {page_size} outside 1..={READ_CAP}"
            )));
        }
        let after = after.cloned().unwrap_or_default();
        let mut records = Vec::with_capacity(page_size);
        let _guard = lock(&self.operation_lock);
        let params = vec![
            Value::from_i64(generation),
            text_value(after.identity_key.clone()),
            text_value(after.identity_key.clone()),
            Value::from_i64(after.kind),
            text_value(after.identity_key),
            Value::from_i64(after.kind),
            Value::Blob(after.record_key),
            Value::from_i64(page_size as i64),
        ];
        self.driver
            .run_rows(sql::bootstrap::READ_ORIGIN, params, |row| {
                records.push(OriginRecord {
                    identity_key: text_at(row, 0)?,
                    kind: int_at(row, 1)?,
                    record_key: blob_at(row, 2)?,
                    flags: int_at(row, 3)?,
                    payload: blob_at(row, 4)?,
                    payload_hash: blob_at(row, 5)?,
                });
                Ok(())
            })?;
        for record in &records {
            let expected = origin_hash(
                &record.identity_key,
                record.kind,
                &record.record_key,
                record.flags,
                &record.payload,
            );
            if record.payload_hash != expected {
                return Err(StorageError::IncompatibleStore(
                    "originated record checksum mismatch; the store was preserved".to_owned(),
                ));
            }
        }
        let cursor = records.last().map(|record| OriginCursor {
            identity_key: record.identity_key.clone(),
            kind: record.kind,
            record_key: record.record_key.clone(),
        });
        Ok(OriginPage { records, cursor })
    }

    fn origin_json_write_unlocked(
        &self,
        kind: OriginKind,
        record_key: &[u8],
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let payload = origin_encode(kind, value)?;
        self.origin_write_unlocked(kind, record_key, &payload)
    }

    fn origin_json_batch_write_unlocked(
        &self,
        records: &[(OriginKind, Vec<u8>, serde_json::Value)],
    ) -> Result<(), StorageError> {
        const CHUNK_SIZE: usize = 256;
        let generation = self.driver.generation();
        let identity_key = self.identity_key.clone();
        for chunk in records.chunks(CHUNK_SIZE) {
            let mut params = Vec::with_capacity(chunk.len() * 7);
            for (kind, record_key, value) in chunk {
                let payload = origin_encode(*kind, value)?;
                let payload_hash = origin_hash(
                    &identity_key,
                    *kind as i64,
                    record_key,
                    ORIGIN_FLAGS_NONE,
                    &payload,
                );
                params.extend([
                    Value::from_i64(generation),
                    text_value(identity_key.clone()),
                    Value::from_i64(*kind as i64),
                    Value::Blob(record_key.clone()),
                    Value::from_i64(ORIGIN_FLAGS_NONE),
                    Value::Blob(payload),
                    Value::Blob(payload_hash),
                ]);
            }
            self.driver
                .execute(&sql::bootstrap::write_origins(chunk.len()), params)?;
        }
        Ok(())
    }

    fn origin_remote_projection_write_unlocked(&self, head: &RowHead) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::RemoteProjection,
            &origin_key(&[head.table.as_bytes(), head.local_document_id.as_bytes()]),
            &serde_json::json!({
                "table": head.table,
                "localDocumentId": head.local_document_id,
                "currentRevId": head.current_rev_id,
                "serverDocumentId": head.server_document_id,
                "projectionHash": head.projection_hash,
                "currentRootId": head.current_root_id,
                "currentNodeId": head.current_node_id,
                "serverBase": head.server_base,
                "serverRow": head.server_row,
                "logicalClock": head.logical_clock,
                "updatedTime": head.updated_time,
            }),
        )
    }

    fn origin_remote_memberships_write_unlocked(
        &self,
        subscription: &str,
        members: &[RemoteMember],
    ) -> Result<(), StorageError> {
        const CHUNK_SIZE: usize = 256;
        let generation = self.driver.generation();
        let identity_key = self.identity_key.clone();
        let kind = OriginKind::RemoteMembership;
        for chunk in members.chunks(CHUNK_SIZE) {
            let mut params = Vec::with_capacity(chunk.len() * 7);
            for member in chunk {
                let record_key = origin_key(&[
                    subscription.as_bytes(),
                    member.table.as_bytes(),
                    member.server_document_id.as_bytes(),
                ]);
                let value = serde_json::json!({
                    "subscription": subscription,
                    "table": member.table,
                    "serverDocumentId": member.server_document_id,
                    "rangeLower": null,
                    "rangeUpper": null,
                    "rangeOrder": null,
                });
                let payload = origin_encode(kind, &value)?;
                let payload_hash = origin_hash(
                    &identity_key,
                    kind as i64,
                    &record_key,
                    ORIGIN_FLAGS_NONE,
                    &payload,
                );
                params.extend([
                    Value::from_i64(generation),
                    text_value(identity_key.clone()),
                    Value::from_i64(kind as i64),
                    Value::Blob(record_key),
                    Value::from_i64(ORIGIN_FLAGS_NONE),
                    Value::Blob(payload),
                    Value::Blob(payload_hash),
                ]);
            }
            self.driver
                .execute(&sql::bootstrap::write_origins(chunk.len()), params)?;
        }
        Ok(())
    }

    fn origin_remote_result_write_unlocked(&self, entry: &ResultEntry) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::RemoteResult,
            entry.key.as_bytes(),
            &serde_json::json!({
                "key": entry.key,
                "function": entry.function,
                "args": entry.args,
                "schemaHash": entry.schema_hash,
                "moduleHash": entry.module_hash,
                "skeleton": base64::encode(&entry.skeleton),
                "paths": base64::encode(&entry.paths),
                "skeletonHash": entry.skeleton_hash,
                "clock": entry.clock,
            }),
        )
    }

    fn origin_remote_cursor_write_unlocked(
        &self,
        subscription: &str,
        cursor: Option<&str>,
        result_key: Option<&str>,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let state_hash = self.remote_subscription_state_hash_unlocked(subscription)?;
        // A result received before its first cursor is only a cache entry. Its paths may describe
        // null skeleton positions and therefore need not have local projection rows yet. It cannot
        // authorize a carried projection state until a concrete cursor publishes both together.
        let result_key = cursor.and(result_key);
        let result_hash = result_key
            .map(|key| {
                self.result_read_unlocked(key)?
                    .as_ref()
                    .map(remote_result_content_hash)
                    .ok_or_else(|| {
                        StorageError::IncompatibleStore(format!(
                            "retained result {key} is missing; cursor was not written"
                        ))
                    })
            })
            .transpose()?;
        let result_projection_hash = result_key
            .map(|key| {
                let result = self.result_read_unlocked(key)?.ok_or_else(|| {
                    StorageError::IncompatibleStore(format!(
                        "retained result {key} is missing; cursor was not written"
                    ))
                })?;
                self.remote_result_projection_hash_unlocked(&result)
            })
            .transpose()?;
        self.origin_json_write_unlocked(
            OriginKind::RemoteCursor,
            subscription.as_bytes(),
            &serde_json::json!({
                "subscription": subscription,
                "cursor": cursor,
                "resultKey": result_key,
                "resultHash": result_hash.map(base64::encode),
                "resultProjectionHash": result_projection_hash.map(base64::encode),
                "stateHash": base64::encode(state_hash),
                "updatedTime": now_ms,
            }),
        )
    }

    fn origin_device_document_write_unlocked(&self, write: &DocWrite) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::DeviceDocument,
            &origin_key(&[write.table.as_bytes(), write.id.as_bytes()]),
            &serde_json::json!({
                "table": write.table,
                "id": write.id,
                "data": write.data,
                "columns": write.cols.iter().map(|(name, value)| {
                    serde_json::json!([name, base64::encode(value.encode_key())])
                }).collect::<Vec<_>>(),
                "creationTime": write.creation_time,
            }),
        )
    }

    fn origin_local_field_write_unlocked(
        &self,
        table: &str,
        id: &str,
        field: &str,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::LocalField,
            &origin_key(&[table.as_bytes(), id.as_bytes(), field.as_bytes()]),
            &serde_json::json!({
                "table": table,
                "id": id,
                "field": field,
                "value": value,
            }),
        )
    }

    fn origin_id_mapping_write_unlocked(&self, mapping: &IdMapping) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::IdMapping,
            &origin_key(&[mapping.table.as_bytes(), mapping.local_id.as_bytes()]),
            &serde_json::json!({
                "table": mapping.table,
                "localId": mapping.local_id,
                "state": mapping.mapping.as_str(),
                "convexId": mapping.convex_id(),
                "createdTime": mapping.created_time,
                "updatedTime": mapping.updated_time,
            }),
        )
    }

    fn origin_schedule_write_unlocked(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::Schedule,
            job.job_id.as_bytes(),
            &serde_json::json!({
                "jobId": job.job_id,
                "kind": job.kind.as_str(),
                "name": job.name,
                "args": job.args,
                "dueTime": job.due_time,
                "state": job.state.as_str(),
                "leaseUntil": job.state.lease_until(),
                "createdTime": job.created_time,
                "updatedTime": job.updated_time,
            }),
        )
    }

    fn origin_upload_write_unlocked(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::Upload,
            upload.local_storage_id.as_bytes(),
            &serde_json::json!({
                "localStorageId": upload.local_storage_id,
                "sha256": upload.sha256,
                "size": upload.size,
                "contentType": upload.content_type,
                "lease": upload.lease.as_str(),
                "owner": upload.lease.owner(),
                "leaseUntil": upload.lease.lease_until(),
                "createdTime": upload.created_time,
                "updatedTime": upload.updated_time,
            }),
        )
    }

    fn origin_revision_write_unlocked(&self, state: &RevState) -> Result<(), StorageError> {
        let snapshot_hash = self.origin_payload_write_unlocked(&state.snapshot)?;
        let archived = state.lifecycle.archived();
        self.origin_json_write_unlocked(
            OriginKind::Revision,
            &origin_key(&[
                state.key.row.table.as_bytes(),
                state.key.row.document_id.as_bytes(),
                state.key.rev_id.as_bytes(),
            ]),
            &serde_json::json!({
                "table": state.key.row.table,
                "id": state.key.row.document_id,
                "revId": state.key.rev_id,
                "frontier": base64::encode(&state.frontier),
                "snapshotHash": base64::encode(snapshot_hash),
                "lifecycle": state.lifecycle.as_str(),
                "parent": archived.map(|value| value.parent.as_str()),
                "serverRevId": archived.and_then(|value| value.server_rev_id.as_deref()),
                "serverRootId": archived.and_then(|value| value.server_root_id.as_deref()),
                "serverNodeId": archived.and_then(|value| value.server_node_id.as_deref()),
                "baseRootId": archived.and_then(|value| value.base_root_id.as_deref()),
                "baseNodeId": archived.and_then(|value| value.base_node_id.as_deref()),
                "updatedTime": state.updated_time,
            }),
        )
    }

    fn origin_blob_write_unlocked(&self, input: &FileStore) -> Result<(), StorageError> {
        let bytes_hash = self.origin_payload_write_unlocked(&input.bytes)?;
        self.origin_json_write_unlocked(
            OriginKind::Blob,
            input.metadata.storage_id.as_bytes(),
            &serde_json::json!({
                "storageId": input.metadata.storage_id,
                "sha256": input.metadata.sha256,
                "size": input.metadata.size,
                "contentType": input.metadata.content_type,
                "source": input.metadata.source,
                "createdTime": input.metadata.created_time,
                "updatedTime": input.metadata.updated_time,
                "bytesHash": base64::encode(bytes_hash),
            }),
        )
    }

    fn origin_mutation_write_unlocked(
        &self,
        call: &MutationCall,
        status: MutationStatus,
        result: Option<&str>,
        error: Option<&str>,
        commit_seq: Option<i64>,
    ) -> Result<(), StorageError> {
        self.origin_json_write_unlocked(
            OriginKind::Mutation,
            call.mutation_id.as_bytes(),
            &serde_json::json!({
                "mutationId": call.mutation_id,
                "name": call.name,
                "args": call.args,
                "status": status.as_str(),
                "result": result,
                "error": error,
                "commitSeq": commit_seq,
            }),
        )
    }

    fn origin_committed_mutation_write_unlocked(
        &self,
        options: &CommitOptions,
        result: &CommitResult,
    ) -> Result<(), StorageError> {
        let Some(mutation_id) = options.mutation_id() else {
            return Ok(());
        };
        let call = self.mutation_call_unlocked(mutation_id)?.ok_or_else(|| {
            StorageError::Unsatisfiable("committed mutation call missing".to_owned())
        })?;
        self.origin_mutation_write_unlocked(
            &call,
            MutationStatus::Committed,
            options.mutation_result(),
            None,
            Some(result.commit_seq),
        )
    }

    fn origin_payload_write_unlocked(&self, bytes: &[u8]) -> Result<Vec<u8>, StorageError> {
        let hash = Sha256::digest(bytes).to_vec();
        self.driver.execute(
            sql::bootstrap::WRITE_ORIGIN_PAYLOAD,
            vec![Value::Blob(hash.clone()), Value::Blob(bytes.to_vec())],
        )?;
        Ok(hash)
    }

    fn bootstrap_read_unlocked(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver.run_row(
            sql::bootstrap::READ_BOOTSTRAP,
            vec![text_value(key.to_owned())],
            |row| blob_at(row, 0),
        )
    }

    fn bootstrap_i64_read_unlocked(&self, key: &str) -> Result<Option<i64>, StorageError> {
        self.bootstrap_read_unlocked(key)?
            .map(|bytes| {
                std::str::from_utf8(&bytes)
                    .map_err(|error| {
                        StorageError::IncompatibleStore(format!(
                            "bootstrap {key} is not UTF-8: {error}"
                        ))
                    })?
                    .parse::<i64>()
                    .map_err(|error| {
                        StorageError::IncompatibleStore(format!(
                            "bootstrap {key} is not an integer: {error}"
                        ))
                    })
            })
            .transpose()
    }

    fn bootstrap_contract_read_unlocked(
        &self,
        key: &str,
    ) -> Result<Option<StoreContract>, StorageError> {
        self.bootstrap_read_unlocked(key)?
            .map(|bytes| {
                serde_json::from_slice(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "bootstrap {key} contract is corrupt: {error}"
                    ))
                })
            })
            .transpose()
    }

    /// Reads the setup-plan identity without conflating it with the durable layout contract.
    fn setup_hash_read_unlocked(&self, key: &str) -> Result<String, StorageError> {
        if let Some(bytes) = self.bootstrap_read_unlocked(key)? {
            return String::from_utf8(bytes).map_err(|error| {
                StorageError::IncompatibleStore(format!(
                    "bootstrap {key} setup identity is not UTF-8: {error}"
                ))
            });
        }
        Err(StorageError::IncompatibleStore(format!(
            "bootstrap {key} setup identity is missing; the store was preserved"
        )))
    }

    fn target_setup_hash(active_setup_hash: &str, schema: &StoreSchema) -> String {
        if schema.setup_hash.is_empty() {
            active_setup_hash.to_owned()
        } else {
            schema.setup_hash.clone()
        }
    }

    fn commit_transaction_unlocked(&self) -> Result<(), StorageError> {
        match self.transaction_commit_unlocked() {
            Ok(()) => Ok(()),
            Err(error) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(error, rolled))
            }
        }
    }

    fn transaction_unlocked<T>(
        &self,
        write: impl FnOnce() -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.transaction_begin_unlocked()?;
        match write() {
            Ok(value) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(value),
                Err(error) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(error, rolled))
                }
            },
            Err(error) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(error, rolled))
            }
        }
    }

    fn create_system_schema_unlocked(&self) -> Result<(), StorageError> {
        for statement in sql::bootstrap::generation_layout_manifest() {
            self.driver.execute(statement, Vec::new())?;
        }
        Ok(())
    }

    fn create_doc_schema_unlocked(&self, schema: &StoreSchema) -> Result<(), StorageError> {
        for table in &schema.tables {
            self.create_doc_table_unlocked(table)?;
        }
        Ok(())
    }

    fn reset_candidate_projection_unlocked(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        let prefix = format!("g{generation}__");
        // The CRDT repository is copied from the source generation, not rebuilt from origins, so
        // the reset must leave it standing or the target projection loses every CRDT field value.
        let repository = sql::bootstrap::crdt_repository_tables(generation);
        let replicas = sql::bootstrap::replica_table(generation);
        for table in self.read_tables()? {
            if table.starts_with(&prefix) && !repository.contains(&table) && table != replicas {
                self.driver
                    .execute(&sql::core::drop_table(&table), Vec::new())?;
            }
        }
        self.create_system_schema_unlocked()?;
        self.create_doc_schema_unlocked(schema)?;
        let manifest = serde_json::to_string(schema)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.write_meta_unlocked(SCHEMA_SIGNATURE_KEY, &schema.hash)?;
        self.write_meta_unlocked(SCHEMA_MANIFEST_KEY, &manifest)?;
        // A completed copy is only a claim about tables that still exist. Rewinding it here keeps
        // the claim honest across every reset, including one that inherits a generation whose
        // repository an earlier release dropped. A replayed copy must therefore rewrite a
        // repository that survived, so every copy write is idempotent: manifests and checkpoints
        // upsert, and effects transplant through `crdt_effect_copy_unlocked` rather than through the
        // append whose primary key would reject the surviving rows.
        self.write_bootstrap_unlocked(sql::bootstrap::CANDIDATE_COPY_STATE_KEY, b"pending")?;
        self.driver.execute(
            sql::bootstrap::DELETE_BOOTSTRAP,
            vec![text_value(
                sql::bootstrap::CANDIDATE_COPY_CURSOR_KEY.to_owned(),
            )],
        )?;
        self.write_bootstrap_unlocked(sql::bootstrap::CANDIDATE_MATERIALIZE_STATE_KEY, b"pending")?;
        self.driver.execute(
            sql::bootstrap::DELETE_BOOTSTRAP,
            vec![text_value(
                sql::bootstrap::CANDIDATE_MATERIALIZE_CURSOR_KEY.to_owned(),
            )],
        )
    }

    fn create_doc_table_unlocked(&self, table: &TableDef) -> Result<(), StorageError> {
        self.driver
            .execute(&sql::documents::create_doc_table(table), Vec::new())?;
        self.write_doc_indexes_unlocked(table)
    }

    fn write_doc_indexes_unlocked(&self, table: &TableDef) -> Result<(), StorageError> {
        self.driver.execute(
            &sql::documents::create_doc_index(&table.name, "by_id", &["id".to_owned()])?,
            Vec::new(),
        )?;
        for index in &table.indexes {
            let columns = index.columns.as_ref().unwrap_or(&index.fields);
            if is_built_in_index(&index.name, columns) {
                continue;
            }
            self.driver.execute(
                &sql::documents::create_doc_index(
                    &table.name,
                    &index.name,
                    &physical_index_columns(columns),
                )?,
                Vec::new(),
            )?;
        }
        Ok(())
    }

    fn activate_schema_unlocked(&self, schema: &StoreSchema) -> Result<(), StorageError> {
        self.reset_commit_seq_cache(self.commit_seq_high_unlocked()?);

        let tables = schema
            .tables
            .iter()
            .map(|table| {
                (
                    table.name.clone(),
                    Arc::new(TableRuntime::new(table.clone())),
                )
            })
            .collect();
        *lock(&self.tables) = tables;
        lock(&self.plans).clear();
        let high = self.creation_time_high_unlocked()?;
        lock(&self.clock).observe(high);
        Ok(())
    }

    /// The next monotonic creation time. Mirrors `clock.read()`.
    /// Calling this consumes a clock tick immediately, even if no commit follows.
    pub fn clock_read(&self) -> Result<f64, StorageError> {
        let wall = wall_ms()?;
        Ok(lock(&self.clock).now(wall))
    }

    /// Advance the private browser-coordinator leadership fence and return its exact decimal
    /// representation. The counter is a string at the binding boundary so JavaScript never rounds
    /// values above `Number.MAX_SAFE_INTEGER`.
    pub fn leader_fence_write(&self) -> Result<String, StorageError> {
        let _guard = lock(&self.operation_lock);
        let active = self
            .bootstrap_contract_read_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "active contract is missing; the store was preserved".to_owned(),
                )
            })?;
        if !contract_matches_current_layout(&active) {
            return Err(StorageError::IncompatibleStore(
                "leader fence requires the public store contract; the store was preserved"
                    .to_owned(),
            ));
        }
        self.leader_fence_validate_for_contract_unlocked(&active)?;
        self.driver
            .execute("PRAGMA synchronous = FULL", Vec::new())?;
        let advanced = self.transaction_unlocked(|| {
            let next = self
                .leader_fence_read_unlocked()?
                .checked_add(1)
                .ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "leader fence overflow; the store was preserved".to_owned(),
                    )
                })?;
            let encoded = next.to_string();
            self.write_bootstrap_unlocked(sql::bootstrap::LEADER_FENCE_KEY, encoded.as_bytes())?;
            Ok(encoded)
        });
        let restored = self
            .driver
            .execute("PRAGMA synchronous = NORMAL", Vec::new());
        match advanced {
            Ok(value) => {
                // The fence transaction has already published this term. Restoring the connection
                // performance mode cannot change ownership, so it must not turn a successful claim
                // into an apparent failure.
                drop(restored);
                Ok(value)
            }
            Err(error) => {
                drop(restored);
                Err(error)
            }
        }
    }

    pub fn mutation_write(&self, call: &MutationCall) -> Result<MutationRecord, StorageError> {
        let _guard = lock(&self.operation_lock);
        if let Some(record) = self.mutation_record_unlocked(&call.mutation_id)? {
            self.clear_absent_mutation(&call.mutation_id);
            self.ensure_mutation_call_matches_unlocked(call)?;
            return Ok(record);
        }
        self.clear_absent_mutation(&call.mutation_id);
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::ledger::write_mutation(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(call.mutation_id.clone()),
                    text_value(call.name.clone()),
                    text_value(call.args.clone()),
                    text_value(MutationStatus::Accepted.as_str().to_owned()),
                ],
            )?;
            self.origin_mutation_write_unlocked(call, MutationStatus::Accepted, None, None, None)?;
            Ok(MutationRecord {
                commit_seq: None,
                error: None,
                mutation_id: call.mutation_id.clone(),
                result: None,
                status: MutationStatus::Accepted,
            })
        })
    }

    pub fn mutation_cache_read(&self, call: &MutationCall) -> Result<MutationRecord, StorageError> {
        let _guard = lock(&self.operation_lock);
        if let Some(record) = self.mutation_record_unlocked(&call.mutation_id)? {
            self.clear_absent_mutation(&call.mutation_id);
            self.ensure_mutation_call_matches_unlocked(call)?;
            return Ok(record);
        }
        self.remember_absent_mutation(call)?;
        Ok(MutationRecord {
            commit_seq: None,
            error: None,
            mutation_id: call.mutation_id.clone(),
            result: None,
            status: MutationStatus::Accepted,
        })
    }

    pub fn mutation_cache_write(
        &self,
        call: &MutationCall,
    ) -> Result<MutationRecord, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.remember_absent_mutation(call)?;
        Ok(MutationRecord {
            commit_seq: None,
            error: None,
            mutation_id: call.mutation_id.clone(),
            result: None,
            status: MutationStatus::Accepted,
        })
    }

    pub fn mutation_fail(&self, mutation_id: &str, error: &str) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        if let Some((name, args)) = self.take_absent_mutation_call_for_fail(mutation_id) {
            return self.transaction_unlocked(|| {
                self.driver.execute(
                    sql::ledger::write_failed_mutation(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(mutation_id.to_owned()),
                        text_value(name),
                        text_value(args),
                        text_value(MutationStatus::Failed.as_str().to_owned()),
                        Value::Null,
                        text_value(error.to_owned()),
                        Value::Null,
                    ],
                )?;
                self.origin_delete_unlocked(OriginKind::Mutation, mutation_id.as_bytes())
            });
        }
        self.clear_absent_mutation(mutation_id);
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::ledger::fail_mutation(),
                vec![
                    text_value(MutationStatus::Failed.as_str().to_owned()),
                    text_value(error.to_owned()),
                    text_value(self.identity_key.clone()),
                    text_value(mutation_id.to_owned()),
                    text_value(MutationStatus::Committed.as_str().to_owned()),
                ],
            )?;
            self.origin_delete_unlocked(OriginKind::Mutation, mutation_id.as_bytes())
        })
    }

    /// Lists every table name so setup can distinguish a new store from an incompatible one.
    fn read_tables(&self) -> Result<Vec<String>, StorageError> {
        let mut names = Vec::new();
        self.driver
            .run_rows(sql::bootstrap::LIST_TABLES, Vec::new(), |row| {
                names.push(text_at(row, 0)?);
                Ok(())
            })?;
        Ok(names)
    }

    fn validate_physical_schema_unlocked(&self, schema: &StoreSchema) -> Result<(), StorageError> {
        for table in &schema.tables {
            let columns = self.read_doc_columns_unlocked(&table.name)?;
            require_doc_base_columns(&table.name, &columns)?;
            let mut expected = ["id", "identity_key", "creation_time_ms", "data"]
                .into_iter()
                .collect::<FxHashSet<_>>();
            expected.extend(table.columns.iter().map(|column| column.name.as_str()));
            if columns.iter().map(String::as_str).collect::<FxHashSet<_>>() != expected {
                return Err(StorageError::IncompatibleStore(format!(
                    "the physical columns for {} do not match the active contract; the store was preserved",
                    table.name
                )));
            }
            if self.read_doc_indexes_unlocked(table)? != expected_doc_indexes(table) {
                return Err(StorageError::IncompatibleStore(format!(
                    "the physical indexes for {} do not match the active contract; the store was preserved",
                    table.name
                )));
            }
        }
        Ok(())
    }

    fn read_doc_columns_unlocked(&self, table: &str) -> Result<FxHashSet<String>, StorageError> {
        let mut columns = FxHashSet::default();
        self.driver.run_rows(
            &sql::documents::read_doc_columns(table)?,
            Vec::new(),
            |row| {
                columns.insert(text_at(row, 1)?);
                Ok(())
            },
        )?;
        Ok(columns)
    }

    fn read_doc_indexes_unlocked(
        &self,
        table: &TableDef,
    ) -> Result<FxHashMap<String, Vec<String>>, StorageError> {
        let prefix = sql::bootstrap::generation_identifier(
            &format!("ix__{}__", table.name),
            self.driver.generation(),
        )
        .to_ascii_lowercase();
        let mut names = Vec::new();
        self.driver.run_rows(
            &sql::documents::read_doc_indexes(&table.name)?,
            Vec::new(),
            |row| {
                let name = text_at(row, 1)?.to_ascii_lowercase();
                if let Some(index) = name.strip_prefix(&prefix) {
                    names.push(index.to_owned());
                }
                Ok(())
            },
        )?;
        let mut indexes = FxHashMap::default();
        for name in names {
            let mut columns = Vec::new();
            self.driver.run_rows(
                &sql::documents::read_doc_index_columns(&table.name, &name)?,
                Vec::new(),
                |row| {
                    columns.push(text_at(row, 2)?);
                    Ok(())
                },
            )?;
            indexes.insert(name, columns);
        }
        Ok(indexes)
    }

    fn read_meta_unlocked(&self, key: &str) -> Result<Option<String>, StorageError> {
        self.read_meta_for_identity_unlocked(STORE_META_IDENTITY, key)
    }

    fn read_meta_for_identity_unlocked(
        &self,
        identity_key: &str,
        key: &str,
    ) -> Result<Option<String>, StorageError> {
        self.driver.run_row(
            sql::ledger::read_meta(),
            vec![
                text_value(identity_key.to_owned()),
                text_value(key.to_owned()),
            ],
            |row| text_at(row, 0),
        )
    }

    fn write_meta_unlocked(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.write_meta_for_identity_unlocked(STORE_META_IDENTITY, key, value)
    }

    fn write_meta_for_identity_unlocked(
        &self,
        identity_key: &str,
        key: &str,
        value: &str,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::ledger::write_meta(),
            vec![
                text_value(identity_key.to_owned()),
                text_value(key.to_owned()),
                text_value(value.to_owned()),
            ],
        )
    }

    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn execute_sql_for_test(&self, sql: &str) {
        self.driver.execute(sql, Vec::new()).unwrap();
        self.driver.clear_statements();
    }

    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn leader_fence_debug_write(&self, value: &[u8]) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(sql::bootstrap::LEADER_FENCE_KEY, value)
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn leader_fence_debug_delete(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(sql::bootstrap::LEADER_FENCE_KEY.to_owned())],
            )
        })
    }

    /// Test-only: write a retained-result entry inside an explicit transaction, mirroring the
    /// pull-page envelope S3 will call `result_write_unlocked` within, so rollback and the
    /// atomic-ride property can be exercised (with [`crate::testkit::fail_next_commit`]).
    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn result_write_in_page_for_test(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        match self.result_write_unlocked(entry) {
            Ok(written) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(written),
                Err(error) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(error, rolled))
                }
            },
            Err(error) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(error, rolled))
            }
        }
    }

    fn creation_time_floor_key(&self) -> String {
        format!(
            "{}{}",
            sql::bootstrap::CREATION_TIME_FLOOR_PREFIX,
            self.identity_key.clone()
        )
    }

    fn creation_time_floor_read_unlocked(&self) -> Result<Option<f64>, StorageError> {
        let key = self.creation_time_floor_key();
        self.bootstrap_read_unlocked(&key)?
            .map(|bytes| {
                let text = std::str::from_utf8(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "bootstrap {key} is not UTF-8: {error}"
                    ))
                })?;
                let value = text.parse::<f64>().map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "bootstrap {key} is not a creation time: {error}"
                    ))
                })?;
                if value.is_finite() {
                    Ok(value)
                } else {
                    Err(StorageError::IncompatibleStore(format!(
                        "bootstrap {key} is not a finite creation time: {text}"
                    )))
                }
            })
            .transpose()
    }

    /// Raise the durable floor to `value`, writing only when it actually advances. `f64`'s
    /// `Display` is the shortest form that parses back to the same bits, so the stored decimal
    /// recovers the exact tick — an understated floor would let the clock re-mint a
    /// `creation_time_ms` a live row already holds.
    fn creation_time_floor_raise_unlocked(&self, value: f64) -> Result<(), StorageError> {
        if !value.is_finite() || value <= 0.0 {
            return Ok(());
        }
        let stored = self.creation_time_floor_read_unlocked()?.unwrap_or(0.0);
        if value <= stored {
            return Ok(());
        }
        self.write_bootstrap_unlocked(
            &self.creation_time_floor_key(),
            value.to_string().as_bytes(),
        )
    }

    /// Note a `creation_time_ms` about to be bound into a document row. Held in memory until the
    /// enclosing transaction commits.
    fn creation_time_note_unlocked(&self, value: f64) {
        if !value.is_finite() {
            return;
        }
        let mut pending = lock(&self.creation_time_pending);
        if value > *pending {
            *pending = value;
        }
    }

    /// The clock floor to seed on open. Reads the durable watermark; a store written before this
    /// build has no watermark yet, so it pays the old partition walk exactly once and persists the
    /// result. An empty scan is left unpersisted so an unpublished candidate generation, whose doc
    /// tables are still empty, cannot pin the floor below the published generation's rows.
    fn creation_time_high_unlocked(&self) -> Result<f64, StorageError> {
        if let Some(floor) = self.creation_time_floor_read_unlocked()? {
            return Ok(floor);
        }
        let scanned = self.max_creation_time_unlocked()?;
        self.creation_time_floor_raise_unlocked(scanned)?;
        Ok(scanned)
    }

    fn commit_seq_high_key(&self) -> String {
        format!(
            "{}{}",
            sql::bootstrap::COMMIT_SEQ_HIGH_PREFIX,
            self.identity_key.clone()
        )
    }

    fn commit_seq_high_read_unlocked(&self) -> Result<Option<i64>, StorageError> {
        let key = self.commit_seq_high_key();
        self.bootstrap_read_unlocked(&key)?
            .map(|bytes| {
                let text = std::str::from_utf8(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "bootstrap {key} is not UTF-8: {error}"
                    ))
                })?;
                text.parse::<i64>().map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "bootstrap {key} is not a commit sequence: {error}"
                    ))
                })
            })
            .transpose()
    }

    /// Raise the durable mark to `value`, writing only when it actually advances. Raise-only in
    /// both directions of the comparison: a caller holding a stale or candidate-local view can
    /// never lower a mark the published rows already justify.
    fn commit_seq_high_raise_unlocked(&self, value: i64) -> Result<(), StorageError> {
        if value <= 0 {
            return Ok(());
        }
        if value <= self.commit_seq_high_read_unlocked()?.unwrap_or(0) {
            return Ok(());
        }
        self.write_bootstrap_unlocked(&self.commit_seq_high_key(), value.to_string().as_bytes())
    }

    /// Note a commit sequence that has been allocated, or is about to be bound into a ledger row.
    /// Held in memory until the enclosing transaction commits.
    fn commit_seq_note_unlocked(&self, value: i64) {
        let mut pending = lock(&self.commit_seq_pending);
        if value > *pending {
            *pending = value;
        }
    }

    /// The commit sequence to seed the process cache with. Reads the durable mark; a store written
    /// before this build has none yet, so it pays the old four-way aggregate exactly once and
    /// persists the result. A zero scan is left unpersisted, so an unpublished candidate
    /// generation whose ledger tables are still empty cannot pin the mark below the published
    /// generation's rows — and, because the mark only ever raises, neither can a candidate whose
    /// replay is merely incomplete.
    fn commit_seq_high_unlocked(&self) -> Result<i64, StorageError> {
        if let Some(high) = self.commit_seq_high_read_unlocked()? {
            return Ok(high);
        }
        let scanned = self.max_commit_seq_unlocked()?;
        self.commit_seq_high_raise_unlocked(scanned)?;
        Ok(scanned)
    }

    /// The `MAX(commit_seq)` union the durable mark replaced. Still the answer to "what is the
    /// highest sequence a row currently holds", which is a different question from "what is the
    /// highest sequence this store has handed out" and is what [`Self::ledger_delete`] needs.
    fn max_commit_seq_unlocked(&self) -> Result<i64, StorageError> {
        Ok(self
            .driver
            .run_row(
                sql::ledger::max_commit_seq(),
                max_commit_seq_params(&self.identity_key.clone()),
                |row| int_at(row, 0),
            )?
            .unwrap_or(0))
    }

    fn transaction_begin_unlocked(&self) -> Result<(), StorageError> {
        *lock(&self.creation_time_pending) = 0.0;
        *lock(&self.commit_seq_pending) = 0;
        self.driver
            .execute(sql::bootstrap::BEGIN_TRANSACTION, Vec::new())
    }

    /// Flush the creation-time floor and the commit-sequence mark into the open transaction, then
    /// commit. Each mark and the rows it covers are made durable atomically: a crash between them
    /// would leave a store whose clock re-mints times its own rows already hold, or whose next
    /// commit claims a sequence an existing commit already carries.
    fn transaction_commit_unlocked(&self) -> Result<(), StorageError> {
        let creation_time = *lock(&self.creation_time_pending);
        self.creation_time_floor_raise_unlocked(creation_time)?;
        let commit_seq = *lock(&self.commit_seq_pending);
        self.commit_seq_high_raise_unlocked(commit_seq)?;
        self.driver.execute(sql::bootstrap::COMMIT, Vec::new())
    }

    fn max_creation_time_unlocked(&self) -> Result<f64, StorageError> {
        let names: Vec<String> = lock(&self.tables).keys().cloned().collect();
        let mut max = 0.0_f64;
        for name in names {
            debug_assert!(is_valid_ident(&name));
            let sql = sql::documents::doc_watermark(&name);
            let params = vec![text_value(self.identity_key.clone())];
            let m = self
                .driver
                .run_row(&sql, params, |row| match row.get_value(0) {
                    Value::Null => Ok(None),
                    _ => real_at(row, 0).map(Some),
                })?;
            if let Some(Some(m)) = m {
                if m > max {
                    max = m;
                }
            }
        }
        Ok(max)
    }

    pub fn clear(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let identity_key = self.identity_key.clone();
        // Every surface below the origin ledger is generation-scoped and so is cleared only in the
        // bound generation, while the ledger is store-global. Under a bound candidate the two
        // disagree: the published generation would keep its rows and lose the origins they are
        // rebuilt from, which the next migration turns into silent loss of data the user never
        // asked to clear.
        if self.bootstrap_i64_read_unlocked(sql::bootstrap::ACTIVE_GENERATION_KEY)?
            != Some(self.driver.generation())
        {
            return Err(StorageError::Unsatisfiable(
                "cannot clear while a candidate generation is bound".to_owned(),
            ));
        }
        let replica_id = create_replica_id()?;
        self.driver
            .execute(sql::bootstrap::CREATE_ORIGIN_PAYLOAD_REACHABLE, Vec::new())?;
        self.transaction_begin_unlocked()?;
        let cleared: Result<(), StorageError> = (|| {
            let names: Vec<String> = lock(&self.tables).keys().cloned().collect();
            for name in names {
                debug_assert!(is_valid_ident(&name));
                self.driver.execute(
                    &sql::documents::clear_docs(&name),
                    vec![text_value(self.identity_key.clone())],
                )?;
            }
            for sql in [
                sql::bootstrap::CLEAR_ORIGIN,
                sql::ledger::clear_commits(),
                sql::ledger::clear_mutations(),
                sql::ledger::clear_blobs(),
                sql::revisions::clear_revs(),
                sql::revisions::clear_dirty_heads(),
                sql::crdt_state::clear_crdt_manifest(),
                sql::crdt_state::clear_crdt_change_versions(),
                sql::crdt_state::clear_crdt_refusals(),
                sql::crdt_state::clear_crdt_effects(),
                sql::crdt_state::clear_crdt_checkpoint(),
                sql::crdt_state::clear_local_fields(),
                sql::projections::clear_projections(),
                sql::projections::clear_memberships(),
                sql::projections::clear_results(),
                sql::replication::clear_replicas(),
                sql::assets::clear_files(),
                sql::replication::clear_id_mappings(),
                sql::assets::clear_uploads(),
                sql::replication::clear_remote(),
                sql::schedules::clear_schedules(),
            ] {
                self.driver
                    .execute(sql, vec![text_value(self.identity_key.clone())])?;
            }
            self.origin_payload_orphan_delete_unlocked()?;
            // The one place the durable mark may fall. Every row it stood for is deleted in this
            // same transaction, so dropping the key cannot understate anything: a later open finds
            // no key, scans an empty ledger, and gets the zero the in-memory reset already assumes.
            self.driver.execute(
                sql::bootstrap::DELETE_BOOTSTRAP,
                vec![text_value(self.commit_seq_high_key())],
            )?;
            self.write_replica_for_identity_unlocked(&identity_key, replica_id)?;
            Ok(())
        })();
        match cleared {
            Ok(()) => match self.transaction_commit_unlocked() {
                Ok(()) => {
                    *lock(&self.replica_id) = Some(replica_id);
                    self.reset_commit_seq_cache(0);
                    Ok(())
                }
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(e, rolled))
            }
        }
    }

    /// Read one document by id, as one materialized JSON object text
    /// (`{"_id":…,"_creationTime":…,…fields}`).
    pub fn doc_read(&self, table: &str, id: &str) -> Result<Option<String>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.doc_read_unlocked(table, id)
    }

    /// Test-only inspection of an ordinary row before the CRDT read boundary materializes it.
    #[cfg(any(test, feature = "testkit"))]
    pub fn doc_data_read(&self, table: &str, id: &str) -> Result<Option<String>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let table = self.runtime(table)?;
        self.driver.run_row(
            &table.read_sql,
            vec![
                text_value(self.identity_key.clone()),
                text_value(id.to_owned()),
            ],
            |row| text_at(row, 2),
        )
    }

    fn doc_read_unlocked(&self, table: &str, id: &str) -> Result<Option<String>, StorageError> {
        let table = self.runtime(table)?;
        debug_assert!(is_valid_ident(&table.def.name));
        let params = vec![
            text_value(self.identity_key.clone()),
            text_value(id.to_owned()),
        ];
        let stored = self.driver.run_row(&table.read_sql, params, |row| {
            let mut text = String::new();
            append_doc(&mut text, row)?;
            Ok(text)
        })?;
        stored
            .as_deref()
            .map(|row| self.materialize_crdt_row_unlocked(&table.def, id, row))
            .transpose()
    }

    /// The adoption version of one row (the point-read counterpart of the page
    /// `versions` sidecar): the projection's `logical_clock`, i.e. the pull `seq`
    /// the local replica last adopted the row at. `None` makes the push read-set
    /// re-read the row authoritatively.
    pub fn doc_version_read(&self, table: &str, id: &str) -> Result<Option<i64>, StorageError> {
        validate_ident(table)?;
        let _guard = lock(&self.operation_lock);
        Ok(self.remote_doc_read_unlocked(table, id)?.and_then(|state| {
            state
                .logical_clock
                .is_finite()
                .then_some(state.logical_clock as i64)
        }))
    }

    /// One page of documents as a single JSON array text. Scans are total: any bounds the SQL
    /// layer cannot represent exactly were widened at compile time, so callers re-check exact
    /// order/bounds.
    pub fn doc_page_read(&self, spec: &ReadSpec) -> Result<Page, StorageError> {
        self.read_page(spec, Projection::Docs)
    }

    /// One page of document keys as `{"ids":[…],"cts":[…]}`; the `data` payload never leaves
    /// `SQLite`.
    pub fn key_page_read(&self, spec: &ReadSpec) -> Result<Page, StorageError> {
        self.read_page(spec, Projection::Keys)
    }

    /// Count documents. `None` means the bounds were widened (a widened count would over-count),
    /// so the caller must count through `key_page_read` with its exact re-check instead.
    pub fn doc_count_read(&self, spec: &CountSpec) -> Result<Option<i64>, StorageError> {
        let table = self.def(&spec.table)?;
        let plan = self.plan(read_count_key(spec), || compile_count(spec, &table))?;
        if !plan.exact {
            return Ok(None);
        }
        let mut params = vec![text_value(self.identity_key.clone())];
        params.extend(read_count_params(spec, &table)?);
        let _guard = lock(&self.operation_lock);
        let n = self
            .driver
            .run_row(&plan.sql, params, |row| int_at(row, 0))?;
        Ok(Some(n.unwrap_or(0)))
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the bounded SQL scan and its cursor/result assembly share one transaction boundary"
    )]
    fn read_page(&self, spec: &ReadSpec, projection: Projection) -> Result<Page, StorageError> {
        let table = self.def(&spec.table)?;
        let page_size = spec.page_size.unwrap_or(DEFAULT_READ_PAGE);
        if page_size == 0 || page_size > READ_CAP {
            return Err(StorageError::Unsatisfiable(format!(
                "scan: page size {page_size} outside 1..={READ_CAP}"
            )));
        }
        let shape = read_page_shape(spec);
        let cursor_values = match (&spec.cursor, &spec.resume_after_key) {
            (Some(_), Some(_)) => {
                return Err(StorageError::InvalidCursor(
                    "cursor and resume_after_key are mutually exclusive".to_owned(),
                ));
            }
            (Some(cursor), None) => Some(decode_cursor(cursor, &shape)?),
            (None, Some(key)) => Some(key.clone()),
            (None, None) => None,
        };
        let resume = cursor_values.is_some();
        let plan = self.plan(read_page_key(spec, projection, resume), || {
            compile_page_read(spec, &table, projection, resume)
        })?;
        let positions = key_positions(&plan.columns, projection);

        let mut params = vec![text_value(self.identity_key.clone())];
        params.extend(read_page_params(
            spec,
            &table,
            cursor_values.as_deref(),
            page_size,
        )?);

        let mut count = 0usize;
        let mut last_keys: Option<Vec<ColValue>> = None;
        let mut docs = Vec::new();
        let mut ids = String::from("[");
        let mut cts = String::from("[");
        let mut page_local_ids: Vec<String> = Vec::new();
        {
            let _guard = lock(&self.operation_lock);
            self.driver.run_rows(&plan.sql, params, |row| {
                if count + 1 == page_size {
                    last_keys = Some(
                        plan.columns
                            .iter()
                            .zip(&positions)
                            .map(|(col, &i)| order_col_value_at(row, i, col))
                            .collect::<Result<_, _>>()?,
                    );
                }
                if count < page_size {
                    match projection {
                        Projection::Docs => {
                            let id = text_ref_at(row, 0)?.to_owned();
                            let mut stored = String::new();
                            append_doc(&mut stored, row)?;
                            page_local_ids.push(id.clone());
                            docs.push((id, stored));
                        }
                        Projection::Keys => {
                            if count > 0 {
                                ids.push(',');
                                cts.push(',');
                            }
                            append_json_string(&mut ids, text_ref_at(row, 0)?);
                            append_f64(&mut cts, real_at(row, 1)?)?;
                        }
                    }
                }
                count += 1;
                Ok(())
            })?;
        }

        let text = match projection {
            Projection::Docs => {
                let mut text = String::from("[");
                for (index, (id, stored)) in docs.iter().enumerate() {
                    if index > 0 {
                        text.push(',');
                    }
                    text.push_str(&self.materialize_crdt_row_unlocked(&table, id, stored)?);
                }
                text.push(']');
                text
            }
            Projection::Keys => {
                ids.push(']');
                cts.push(']');
                format!("{{\"ids\":{ids},\"cts\":{cts}}}")
            }
        };
        let cursor = if count > page_size {
            let keys = last_keys.ok_or(StorageError::Decode {
                expected: "cursor key values",
                index: 0,
                got: "missing last page row".to_owned(),
            })?;
            Some(encode_cursor(&shape, &keys))
        } else {
            None
        };
        let versions = self.page_versions(&spec.table, &page_local_ids)?;
        let local_fields = self.page_local_fields(&spec.table, &page_local_ids)?;
        Ok(Page {
            text,
            cursor,
            versions,
            local_fields,
        })
    }

    fn page_local_fields(
        &self,
        table: &str,
        local_ids: &[String],
    ) -> Result<
        std::collections::BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
        StorageError,
    > {
        let mut fields = std::collections::BTreeMap::new();
        let _guard = lock(&self.operation_lock);
        for local_id in local_ids {
            let row = self.local_fields_read_unlocked(table, local_id)?;
            if !row.is_empty() {
                fields.insert(local_id.clone(), row);
            }
        }
        Ok(fields)
    }

    /// Read the device-only overlay for one replicated row. The base document is deliberately not
    /// merged here so replicated execution cannot accidentally observe device state.
    pub fn local_fields_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<serde_json::Map<String, serde_json::Value>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.local_fields_read_unlocked(table, id)
    }

    fn local_fields_read_unlocked(
        &self,
        table: &str,
        id: &str,
    ) -> Result<serde_json::Map<String, serde_json::Value>, StorageError> {
        validate_ident(table)?;
        let definition = self.def(table)?;
        if definition.placement != TablePlacement::Replicated {
            return Ok(serde_json::Map::new());
        }
        let mut fields = serde_json::Map::new();
        self.driver.run_rows(
            sql::crdt_state::read_local_fields(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(id.to_owned()),
            ],
            |row| {
                let field = text_at(row, 0)?;
                let value = serde_json::from_str(&text_at(row, 1)?).map_err(|error| {
                    StorageError::Decode {
                        expected: "device field JSON",
                        index: 1,
                        got: error.to_string(),
                    }
                })?;
                fields.insert(field, value);
                Ok(())
            },
        )?;
        Ok(fields)
    }

    /// The per-row adoption version sidecar maps each local ID to the pull sequence recorded in
    /// its projection row's `logical_clock`.
    fn page_versions(
        &self,
        table: &str,
        local_ids: &[String],
    ) -> Result<std::collections::BTreeMap<String, i64>, StorageError> {
        let mut versions = std::collections::BTreeMap::new();
        for local_id in local_ids {
            if let Some(state) = self.remote_doc_read(table, local_id)? {
                if state.logical_clock.is_finite() {
                    versions.insert(local_id.clone(), state.logical_clock as i64);
                }
            }
        }
        Ok(versions)
    }

    #[allow(
        clippy::needless_pass_by_value,
        reason = "FFI callers transfer the decoded batch into this transaction boundary"
    )]
    pub fn commit(
        &self,
        batch: WriteBatch,
        options: &CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        // The bootstrap floor is deliberately the first write in the same SQLite transaction as
        // every document/index/result mutation. It is store-global, so identity changes and an
        // unpublished candidate generation cannot fork the device timestamp domain.
        // Keep the ordinary commit path allocation- and parse-free. `options.commit_ts` is set
        // by the normalized TS batch bit, so only an actual `db.vars.commitTs` mutation pays for
        // cloning exact commit metadata and walking the affected JSON trees.
        let written = (|| {
            let requires_commit_ts = options.commit_ts
                || options.mutation_result_commit_ts
                || options
                    .push
                    .as_ref()
                    .is_some_and(|push| push.after_images_commit_ts)
                || !batch.commit_ts_doc_writes.is_empty()
                || !batch.commit_ts_local_field_writes.is_empty();
            if requires_commit_ts {
                let mut batch = batch;
                let mut options = options.clone();
                let timestamp = self.commit_ts_allocate_unlocked()?;
                resolve_pending_commit_ts(&mut batch, &mut options, timestamp)?;
                self.commit_unlocked(&batch, &options).map(|mut result| {
                    result.commit_ts = Some(timestamp);
                    result
                })
            } else {
                self.commit_unlocked(&batch, options)
            }
        })();

        match written {
            Ok(result) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(result),
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    if self.commit_has_unlocked(result.commit_seq)? {
                        Ok(result)
                    } else {
                        Err(combine_rollback(e, rolled))
                    }
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                Err(combine_rollback(e, rolled))
            }
        }
    }

    #[allow(
        clippy::too_many_arguments,
        clippy::needless_pass_by_value,
        reason = "the zero-copy FFI entry mirrors the fixed encoded write wire shape"
    )]
    pub fn commit_one_doc_write_encoded(
        &self,
        table: String,
        id: String,
        data: String,
        encoded_cols: Vec<Vec<u8>>,
        creation_time: f64,
        options: &CommitOptions,
        fresh: bool,
        data_only: bool,
    ) -> Result<CommitResult, StorageError> {
        if data.contains("\"$commitTs\"")
            || options.commit_ts
            || options.mutation_result_commit_ts
            || options
                .push
                .as_ref()
                .is_some_and(|push| push.after_images_commit_ts)
        {
            return Err(StorageError::Unsatisfiable(
                "encoded one-document commits cannot carry db.vars.commitTs".to_owned(),
            ));
        }
        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        let written = self.commit_one_doc_write_encoded_unlocked(
            &table,
            &id,
            &data,
            &encoded_cols,
            creation_time,
            options,
            fresh,
            data_only,
        );

        match written {
            Ok(result) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(result),
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    if self.commit_has_unlocked(result.commit_seq)? {
                        Ok(result)
                    } else {
                        Err(combine_rollback(e, rolled))
                    }
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                Err(combine_rollback(e, rolled))
            }
        }
    }

    /// Allocate a monotonic signed-i64 device timestamp in the already-open `SQLite` transaction.
    /// `synchronous=NORMAL` retains its normal `SQLite` durability envelope: a committed return is
    /// atomic in the database, while a power loss may still lose the most recent WAL frames.
    fn commit_ts_allocate_unlocked(&self) -> Result<i64, StorageError> {
        let floor = self
            .bootstrap_i64_read_unlocked(sql::bootstrap::COMMIT_TS_FLOOR_KEY)?
            .unwrap_or(0);
        let next =
            wall_ns()?.max(floor.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("commit timestamp overflow".to_owned())
            })?);
        self.write_bootstrap_unlocked(
            sql::bootstrap::COMMIT_TS_FLOOR_KEY,
            next.to_string().as_bytes(),
        )?;
        Ok(next)
    }

    #[allow(clippy::too_many_arguments)]
    fn commit_one_doc_write_encoded_unlocked(
        &self,
        table_name: &str,
        id: &str,
        data: &str,
        encoded_cols: &[Vec<u8>],
        creation_time: f64,
        options: &CommitOptions,
        fresh: bool,
        data_only: bool,
    ) -> Result<CommitResult, StorageError> {
        let table = self.runtime(table_name)?;
        validate_table_commit_source(&table.def, options)?;
        if fresh {
            self.crdt_capture_insert_provenance_unlocked(
                &WriteBatch {
                    fresh_ids: vec![RowKey {
                        document_id: id.to_owned(),
                        table: table_name.to_owned(),
                    }],
                    ..WriteBatch::default()
                },
                options,
            )?;
        }
        self.doc_write_encoded_unlocked(
            table_name,
            id,
            data,
            encoded_cols,
            creation_time,
            &table,
            data_only,
        )?;
        let changes = if options.includes_changes() {
            vec![RowChange {
                op: RowChangeOp::Write,
                table: table_name.to_owned(),
                id: id.to_owned(),
                row: Some(materialized_row(id, creation_time, data)?),
            }]
        } else {
            Vec::new()
        };
        let result = self.write_commit_unlocked(vec![table_name.to_owned()], changes, options)?;
        if options.is_local() {
            let logical_clock = lock(&self.clock).now(wall_ms()?);
            self.write_dirty_head_unlocked(
                &RowKey {
                    document_id: id.to_owned(),
                    table: table_name.to_owned(),
                },
                RowChangeOp::Write,
                result.commit_seq,
                logical_clock as i64,
                logical_clock,
                fresh,
            )?;
        }
        if table.def.placement == TablePlacement::Device {
            self.origin_json_write_unlocked(
                OriginKind::DeviceDocument,
                &origin_key(&[table_name.as_bytes(), id.as_bytes()]),
                &serde_json::json!({
                    "table": table_name,
                    "id": id,
                    "data": data,
                    "columns": encoded_cols.iter().map(base64::encode).collect::<Vec<_>>(),
                    "creationTime": creation_time,
                }),
            )?;
        }
        self.origin_committed_mutation_write_unlocked(options, &result)?;
        self.write_push_envelope_unlocked(options, &result)?;
        Ok(result)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "the transaction stages one ordered commit and must remain visibly atomic"
    )]
    fn commit_unlocked(
        &self,
        batch: &WriteBatch,
        options: &CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        self.validate_batch_placement(batch, options)?;
        self.crdt_capture_insert_provenance_unlocked(batch, options)?;
        let changed_tables = changed_tables(batch);
        let changes = if options.includes_changes() {
            row_changes(batch)?
        } else {
            Vec::new()
        };
        for mapping in &batch.id_mappings {
            validate_ident(&mapping.table)?;
        }

        let crdt_seeds = if options.is_local() && !batch.crdt_ops.is_empty() {
            self.pre_capture_crdt_seeds_unlocked(batch)?
        } else {
            FxHashMap::default()
        };
        let initial_crdt = if options.is_local() {
            self.initial_crdt_values_unlocked(batch)?
        } else {
            Vec::new()
        };

        if batch.deletes.is_empty() && batch.doc_writes.len() == 1 {
            let doc_write = &batch.doc_writes[0];
            let table = self.runtime(&doc_write.table)?;
            let data_only = is_data_only_id(&batch.data_only_ids, &doc_write.table, &doc_write.id);
            self.doc_write_unlocked(doc_write, &table, data_only)?;
        } else if batch.doc_writes.is_empty() && batch.deletes.len() == 1 {
            let delete = &batch.deletes[0];
            let table = self.runtime(&delete.table)?;
            self.write_delete_unlocked(delete, &table)?;
        } else {
            let mut doc_write_tables: FxHashMap<String, Arc<TableRuntime>> = FxHashMap::default();
            for up in &batch.doc_writes {
                if !doc_write_tables.contains_key(&up.table) {
                    let table = self.runtime(&up.table)?;
                    doc_write_tables.insert(up.table.clone(), table);
                }
            }
            let mut delete_tables: FxHashMap<String, Arc<TableRuntime>> = FxHashMap::default();
            for del in &batch.deletes {
                if !delete_tables.contains_key(&del.table) {
                    let table = self.runtime(&del.table)?;
                    delete_tables.insert(del.table.clone(), table);
                }
            }

            for doc_write in &batch.doc_writes {
                let table = &doc_write_tables[&doc_write.table];
                let data_only =
                    is_data_only_id(&batch.data_only_ids, &doc_write.table, &doc_write.id);
                self.doc_write_unlocked(doc_write, table, data_only)?;
            }
            for delete in &batch.deletes {
                let table = &delete_tables[&delete.table];
                self.write_delete_unlocked(delete, table)?;
            }
        }
        for mapping in &batch.id_mappings {
            self.id_write_unlocked(mapping)?;
            self.origin_id_mapping_write_unlocked(mapping)?;
        }
        let logical_clock = if batch.local_field_writes.is_empty() {
            0.0
        } else {
            lock(&self.clock).now(wall_ms()?)
        };
        for write in &batch.local_field_writes {
            let value_json =
                serde_json::to_string(&write.value).map_err(|error| StorageError::Decode {
                    expected: "device field JSON value",
                    index: 0,
                    got: error.to_string(),
                })?;
            self.driver.execute(
                sql::crdt_state::write_local_field(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(write.table.clone()),
                    text_value(write.id.clone()),
                    text_value(write.field.clone()),
                    text_value(value_json),
                    Value::from_f64(logical_clock),
                ],
            )?;
            self.origin_local_field_write_unlocked(
                &write.table,
                &write.id,
                &write.field,
                &write.value,
            )?;
        }
        for delete in &batch.local_field_deletes {
            self.driver.execute(
                sql::crdt_state::delete_local_field(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(delete.table.clone()),
                    text_value(delete.id.clone()),
                    text_value(delete.field.clone()),
                ],
            )?;
            self.origin_delete_unlocked(
                OriginKind::LocalField,
                &origin_key(&[
                    delete.table.as_bytes(),
                    delete.id.as_bytes(),
                    delete.field.as_bytes(),
                ]),
            )?;
        }
        for job in &batch.schedules {
            self.schedule_write_unlocked(job)?;
            self.origin_schedule_write_unlocked(job)?;
        }
        let mut result = self.write_commit_unlocked(changed_tables, changes, options)?;
        for restore in &batch.crdt_restores {
            let definition = self.def(&restore.row.table)?;
            let field = definition
                .crdt_fields
                .iter()
                .find(|field| field.field == restore.field)
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(format!(
                        "CRDT restore targets undeclared field {}.{}",
                        restore.row.table, restore.field
                    ))
                })?;
            if field.kind != restore.kind {
                return Err(StorageError::Unsatisfiable(format!(
                    "CRDT restore kind changed for {}.{}",
                    restore.row.table, restore.field
                )));
            }
            if restore.clear {
                let existing = self.crdt_manifest_read_unlocked(
                    &restore.row.table,
                    &restore.row.document_id,
                    &restore.field,
                )?;
                let before = existing
                    .as_ref()
                    .map(|manifest| {
                        self.crdt_repository_hydrate_unlocked(manifest)
                            .map(|(field, _)| field)
                    })
                    .transpose()?;
                let lineage = self.crdt_lineage_advance_unlocked(
                    &restore.row.table,
                    &restore.row.document_id,
                    &restore.field,
                    true,
                )?;
                if let (Some(existing), Some(before)) = (existing, before) {
                    let epoch = lineage.map_or_else(
                        || {
                            existing.epoch.checked_add(1).ok_or_else(|| {
                                StorageError::Unsatisfiable(
                                    "CRDT restore epoch overflow".to_owned(),
                                )
                            })
                        },
                        |scope| {
                            i64::try_from(scope.epoch).map_err(|_| {
                                StorageError::Unsatisfiable(
                                    "CRDT lineage epoch exceeds storage range".to_owned(),
                                )
                            })
                        },
                    )?;
                    let version = existing.version.checked_add(1).ok_or_else(|| {
                        StorageError::Unsatisfiable(
                            "CRDT restore manifest version overflow".to_owned(),
                        )
                    })?;
                    let change = crate::crdt::CrdtChangeVersion::tombstone(
                        &before,
                        restore.kind,
                        epoch,
                        version,
                        merge::change::ChangeOrigin::Restore(merge::change::RestoreOrigin {
                            tag: merge::change::RestoreTag::Restore,
                            previous_epoch: existing.epoch.to_string(),
                            epoch: epoch.to_string(),
                        }),
                    )?;
                    self.crdt_change_version_write_unlocked(
                        &restore.row.table,
                        &restore.row.document_id,
                        &restore.field,
                        restore.kind,
                        &change,
                    )?;
                }
                self.crdt_manifest_delete_unlocked(
                    &restore.row.table,
                    &restore.row.document_id,
                    &restore.field,
                )?;
                lock(&self.hydrated_field_cache).clear();
                continue;
            }
            let bytes = restore.bytes.as_deref().ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT restore is missing checkpoint bytes".to_owned())
            })?;
            let hash = restore.hash.as_deref().ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT restore is missing checkpoint hash".to_owned())
            })?;
            let mut hasher = Sha256::new();
            hasher.update(bytes);
            if hex(&hasher.finalize()) != hash {
                return Err(StorageError::Unsatisfiable(
                    "CRDT restore checkpoint hash mismatch".to_owned(),
                ));
            }
            let mut doc = CrdtField::default();
            doc.admit_checkpoint(bytes)?;
            let existing = self.crdt_manifest_read_unlocked(
                &restore.row.table,
                &restore.row.document_id,
                &restore.field,
            )?;
            let before = existing
                .as_ref()
                .map(|manifest| {
                    self.crdt_repository_hydrate_unlocked(manifest)
                        .map(|(field, _)| field)
                })
                .transpose()?
                .unwrap_or_default();
            let lineage = self.crdt_lineage_advance_unlocked(
                &restore.row.table,
                &restore.row.document_id,
                &restore.field,
                false,
            )?;
            let epoch = if let Some(scope) = lineage {
                i64::try_from(scope.epoch).map_err(|_| {
                    StorageError::Unsatisfiable("CRDT lineage epoch exceeds storage range".into())
                })?
            } else {
                existing.as_ref().map_or_else(
                    || Ok(0),
                    |manifest| {
                        manifest.epoch.checked_add(1).ok_or_else(|| {
                            StorageError::Unsatisfiable("CRDT restore epoch overflow".to_owned())
                        })
                    },
                )?
            };
            let version = existing.as_ref().map_or_else(
                || Ok(1),
                |manifest| {
                    manifest.version.checked_add(1).ok_or_else(|| {
                        StorageError::Unsatisfiable(
                            "CRDT restore manifest version overflow".to_owned(),
                        )
                    })
                },
            )?;
            let checkpoint = crate::types::CrdtCheckpoint {
                table: restore.row.table.clone(),
                row_id: restore.row.document_id.clone(),
                field: restore.field.clone(),
                kind: restore.kind,
                epoch,
                hash: hash.to_owned(),
                through_cursor: None,
                bytes: bytes.to_vec(),
                created_time: result.commit_seq,
            };
            self.crdt_checkpoint_write_unlocked(&checkpoint)?;
            let frontier = doc.frontier();
            let manifest = crate::types::CrdtFieldManifest {
                table: restore.row.table.clone(),
                row_id: restore.row.document_id.clone(),
                field: restore.field.clone(),
                kind: restore.kind,
                epoch,
                version,
                frontier: frontier.clone(),
                accepted_frontier: frontier,
                accepted_cursor: None,
                checkpoint: Some(crate::types::CrdtCheckpointRef {
                    hash: hash.to_owned(),
                    through_cursor: None,
                }),
            };
            self.crdt_manifest_write_unlocked(&manifest)?;
            let change = crate::crdt::CrdtChangeVersion::derive(
                &before,
                &doc,
                restore.kind,
                epoch,
                version,
                merge::change::ChangeOrigin::Restore(merge::change::RestoreOrigin {
                    tag: merge::change::RestoreTag::Restore,
                    previous_epoch: existing.as_ref().map_or(0, |value| value.epoch).to_string(),
                    epoch: epoch.to_string(),
                }),
            )?;
            self.crdt_change_version_write_unlocked(
                &restore.row.table,
                &restore.row.document_id,
                &restore.field,
                restore.kind,
                &change,
            )?;
            self.crdt_writer_rotate_unlocked(
                &restore.row.table,
                &restore.row.document_id,
                &restore.field,
                epoch,
            )?;
            lock(&self.hydrated_field_cache).clear();
        }
        if options.is_local() {
            self.write_dirty_heads_for_batch_unlocked(result.commit_seq, batch)?;
            if !batch.crdt_ops.is_empty() {
                let replica_id = self.ensure_replica_id_unlocked()?;
                result.crdt_ops =
                    self.capture_initial_crdt_wire_ops_unlocked(&initial_crdt, result.commit_seq)?;
                // The ordinal an effect id is derived from is the initializer's position in
                // `initial_crdt`, not its position in the ops that survived, so an initializer
                // that authored nothing must not slide the operations behind it onto its ordinal.
                let offset = initial_crdt.len();
                result.crdt_ops.extend(self.capture_crdt_wire_ops_unlocked(
                    batch,
                    replica_id,
                    result.commit_seq,
                    &crdt_seeds,
                    offset,
                )?);
            } else if !initial_crdt.is_empty() {
                result.crdt_ops =
                    self.capture_initial_crdt_wire_ops_unlocked(&initial_crdt, result.commit_seq)?;
            }
        }
        for write in &batch.doc_writes {
            if self.def(&write.table)?.placement == TablePlacement::Device {
                self.origin_device_document_write_unlocked(write)?;
            }
        }
        for delete in &batch.deletes {
            if self.def(&delete.table)?.placement == TablePlacement::Device {
                self.origin_delete_unlocked(
                    OriginKind::DeviceDocument,
                    &origin_key(&[delete.table.as_bytes(), delete.id.as_bytes()]),
                )?;
            }
        }
        if options.is_local() {
            for op in &result.crdt_ops {
                self.origin_json_write_unlocked(
                    OriginKind::CrdtEffect,
                    &origin_key(&[
                        result.commit_seq.to_be_bytes().as_slice(),
                        op.table.as_bytes(),
                        op.row_id.as_bytes(),
                        op.field.as_bytes(),
                        op.effect_id.as_bytes(),
                    ]),
                    &serde_json::json!({
                        "commitSeq": result.commit_seq,
                        "effectId": op.effect_id,
                        "table": op.table,
                        "rowId": op.row_id,
                        "field": op.field,
                        "kind": op.kind.as_wire(),
                        "actorId": op.actor_id,
                        "hash": op.hash,
                        "intent": op.intent,
                    }),
                )?;
            }
        }
        self.origin_committed_mutation_write_unlocked(options, &result)?;
        self.write_push_envelope_unlocked(options, &result)?;
        #[cfg(debug_assertions)]
        self.debug_assert_rev_invariants();
        Ok(result)
    }

    fn validate_batch_placement(
        &self,
        batch: &WriteBatch,
        options: &CommitOptions,
    ) -> Result<(), StorageError> {
        if options.is_device()
            && (!batch.crdt_ops.is_empty()
                || !batch.crdt_restores.is_empty()
                || !batch.fresh_ids.is_empty()
                || !batch.data_only_ids.is_empty()
                || !batch.id_mappings.is_empty()
                || !batch.schedules.is_empty())
        {
            return Err(StorageError::Unsatisfiable(
                "device commits cannot contain replication metadata".to_owned(),
            ));
        }
        if !options.is_device()
            && (!batch.local_field_writes.is_empty() || !batch.local_field_deletes.is_empty())
        {
            return Err(StorageError::Unsatisfiable(
                "device field writes require a device commit".to_owned(),
            ));
        }
        for mapping in &batch.id_mappings {
            self.validate_id_mapping_table(&mapping.table)?;
        }
        for table_name in batch
            .doc_writes
            .iter()
            .map(|write| write.table.as_str())
            .chain(batch.deletes.iter().map(|delete| delete.table.as_str()))
        {
            let definition = self.def(table_name)?;
            validate_table_commit_source(&definition, options)?;
        }
        for (table_name, field) in batch
            .local_field_writes
            .iter()
            .map(|write| (write.table.as_str(), write.field.as_str()))
            .chain(
                batch
                    .local_field_deletes
                    .iter()
                    .map(|delete| (delete.table.as_str(), delete.field.as_str())),
            )
        {
            let definition = self.def(table_name)?;
            if definition.placement != TablePlacement::Replicated
                || !definition
                    .local_fields
                    .iter()
                    .any(|candidate| candidate.field == field)
            {
                return Err(StorageError::Unsatisfiable(format!(
                    "device field write targets undeclared field {table_name}.{field}"
                )));
            }
        }
        Ok(())
    }

    fn write_push_envelope_unlocked(
        &self,
        options: &CommitOptions,
        result: &CommitResult,
    ) -> Result<(), StorageError> {
        let Some(push) = options.push() else {
            return Ok(());
        };
        let envelope_json = push.json.as_str();
        let now_ms = push.now_ms;
        let mutation_id = push.mutation_id.as_str();
        let mut envelope: serde_json::Value =
            serde_json::from_str(envelope_json).map_err(|error| StorageError::Decode {
                expected: "push envelope JSON",
                index: 0,
                got: error.to_string(),
            })?;
        let object = envelope
            .as_object_mut()
            .ok_or_else(|| StorageError::Decode {
                expected: "push envelope object",
                index: 0,
                got: envelope_json.chars().take(32).collect(),
            })?;
        if object.get("mutationId").and_then(serde_json::Value::as_str) != Some(mutation_id) {
            return Err(StorageError::Unsatisfiable(
                "push envelope mutation id does not match commit".to_owned(),
            ));
        }
        object.insert(
            "commitSeq".to_owned(),
            serde_json::Value::from(result.commit_seq),
        );
        if !object.get("crdt").is_some_and(serde_json::Value::is_array) {
            return Err(StorageError::Decode {
                expected: "push envelope crdt array",
                index: 0,
                got: "missing crdt".to_owned(),
            });
        }
        object.insert(
            "crdt".to_owned(),
            crdt_effect_reference_encode(&result.crdt_ops),
        );
        for checkpoint in json_array_values_mut(&mut envelope, "revisionCheckpoints")? {
            self.revision_checkpoint_blob_write_unlocked(mutation_id, checkpoint)?;
        }
        let envelope_json =
            serde_json::to_string(&envelope).map_err(|error| StorageError::Decode {
                expected: "encoded push envelope",
                index: 0,
                got: error.to_string(),
            })?;
        self.driver.execute(
            sql::replication::write_remote_cursor(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}")),
                Value::from_i64(result.commit_seq),
                text_value(envelope_json.clone()),
                Value::from_i64(now_ms),
            ],
        )?;
        self.origin_write_unlocked(
            OriginKind::PushEnvelope,
            mutation_id.as_bytes(),
            envelope_json.as_bytes(),
        )
    }

    /// Move one checkpoint's inline snapshot bytes into local blob storage and leave a `blobKey`
    /// reference behind, so the durable envelope never carries a second copy of causal bytes.
    fn revision_checkpoint_blob_write_unlocked(
        &self,
        mutation_id: &str,
        checkpoint: &mut serde_json::Value,
    ) -> Result<(), StorageError> {
        let ordinal = checkpoint
            .get("ordinal")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| json_decode("revision checkpoint ordinal"))?;
        for snapshot in json_array_values_mut(checkpoint, "snapshots")? {
            let snapshot = snapshot
                .as_object_mut()
                .ok_or_else(|| json_decode("revision checkpoint snapshot"))?;
            let field = json_map_str(snapshot, "field", "revision checkpoint field")?;
            let hash = json_map_str(snapshot, "hash", "revision checkpoint hash")?;
            let bytes = json_bytes(snapshot.get("bytes"), "revision checkpoint bytes")?;
            if hex(&Sha256::digest(&bytes)) != hash {
                return Err(StorageError::Unsatisfiable(
                    "revision checkpoint hash does not match its bytes".to_owned(),
                ));
            }
            let blob_key = format!("revision-checkpoint/{mutation_id}/{ordinal}/{field}/{hash}");
            self.driver.execute(
                sql::ledger::write_blob(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(blob_key.clone()),
                    Value::Blob(bytes),
                ],
            )?;
            snapshot.remove("bytes");
            snapshot.insert("blobKey".to_owned(), serde_json::Value::String(blob_key));
        }
        Ok(())
    }

    fn doc_write_unlocked(
        &self,
        doc_write: &DocWrite,
        table: &TableRuntime,
        data_only: bool,
    ) -> Result<(), StorageError> {
        let keep = self.candidate_seed_keep_unlocked(&table.def, &doc_write.id)?;
        let data = durable_doc_data(&table.def, &doc_write.data, &keep)?;
        if data_only {
            self.driver.execute(
                &table.update_data_sql,
                [
                    text_value(data),
                    text_value(self.identity_key.clone()),
                    text_value(doc_write.id.clone()),
                ],
            )?;
            if self.driver.changes() == 0 {
                return Err(StorageError::Unsatisfiable(format!(
                    "data-only update target was missing: {} {}",
                    doc_write.table, doc_write.id
                )));
            }
            return Ok(());
        }
        let mut params = Vec::with_capacity(4 + table.def.columns.len());
        params.push(text_value(doc_write.id.clone()));
        params.push(text_value(self.identity_key.clone()));
        self.creation_time_note_unlocked(doc_write.creation_time);
        params.push(Value::from_f64(doc_write.creation_time));
        params.push(text_value(data));
        if cols_are_in_table_order(doc_write, table) {
            for (_, value) in &doc_write.cols {
                params.push(Value::Blob(value.encode_key()));
            }
        } else {
            let mut cols = vec![ColValue::Undefined; table.def.columns.len()];
            for (name, value) in &doc_write.cols {
                if let Some(&index) = table.column_positions.get(name) {
                    cols[index] = value.clone();
                }
            }
            for value in cols {
                params.push(Value::Blob(value.encode_key()));
            }
        }
        self.driver.execute(&table.doc_write_sql, params)
    }

    #[allow(clippy::too_many_arguments)]
    fn doc_write_encoded_unlocked(
        &self,
        table_name: &str,
        id: &str,
        data: &str,
        encoded_cols: &[Vec<u8>],
        creation_time: f64,
        table: &TableRuntime,
        data_only: bool,
    ) -> Result<(), StorageError> {
        let data = durable_doc_data(&table.def, data, &[])?;
        if data_only {
            self.driver.execute(
                &table.update_data_sql,
                [
                    text_value(data),
                    text_value(self.identity_key.clone()),
                    text_value(id.to_owned()),
                ],
            )?;
            if self.driver.changes() == 0 {
                return Err(StorageError::Unsatisfiable(format!(
                    "data-only update target was missing: {table_name} {id}"
                )));
            }
            return Ok(());
        }
        if encoded_cols.len() != table.def.columns.len() {
            return Err(StorageError::Decode {
                expected: "one encoded key per table column",
                index: encoded_cols.len(),
                got: format!("{} columns for {}", table.def.columns.len(), table_name),
            });
        }
        let mut params = Vec::with_capacity(4 + encoded_cols.len());
        params.push(text_value(id.to_owned()));
        params.push(text_value(self.identity_key.clone()));
        self.creation_time_note_unlocked(creation_time);
        params.push(Value::from_f64(creation_time));
        params.push(text_value(data));
        for value in encoded_cols {
            params.push(Value::Blob(value.clone()));
        }
        self.driver.execute(&table.doc_write_sql, params)
    }

    fn write_delete_unlocked(
        &self,
        delete: &DeleteIn,
        table: &TableRuntime,
    ) -> Result<(), StorageError> {
        debug_assert!(is_valid_ident(&delete.table));
        self.driver.execute(
            &table.delete_sql,
            [
                text_value(self.identity_key.clone()),
                text_value(delete.id.clone()),
            ],
        )
    }

    /// Walk every row's rev set and panic if a universal structural invariant (≤1 `Current`,
    /// acyclic parents) is violated. Debug-only (compiled out of release) and unlocked — callers
    /// hold `operation_lock`. Best-effort: a read error here must not mask the real operation, so it
    /// returns quietly rather than reporting a false failure.
    #[cfg(debug_assertions)]
    fn debug_assert_rev_invariants(&self) {
        let mut rows: Vec<RowKey> = Vec::new();
        let mut seen: FxHashSet<RowKey> = FxHashSet::default();
        let collected = self.driver.run_rows(
            sql::revisions::read_rev_frontiers(),
            vec![text_value(self.identity_key.clone())],
            |row| {
                let frontier = row_to_rev_frontier(row)?;
                if seen.insert(frontier.key.row.clone()) {
                    rows.push(frontier.key.row);
                }
                Ok(())
            },
        );
        if collected.is_err() {
            return;
        }
        for row in &rows {
            let mut revs: Vec<RevState> = Vec::new();
            let read = self.driver.run_rows(
                sql::revisions::read_document_revs(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(row.table.clone()),
                    text_value(row.document_id.clone()),
                ],
                |data| {
                    revs.push(RevState {
                        key: RevKey {
                            rev_id: text_at(data, 0)?,
                            row: row.clone(),
                        },
                        snapshot: blob_at(data, 1)?,
                        frontier: blob_at(data, 2)?,
                        lifecycle: rev_lifecycle_at(data, 3)?,
                        updated_time: int_at(data, 10)?,
                    });
                    Ok(())
                },
            );
            if read.is_err() {
                return;
            }
            if let Err(violation) = crate::invariant::check_rev_set(&revs) {
                panic!("rev-graph invariant violated: {violation}");
            }
        }
    }

    /// Delete ledger rows at or below `up_to_seq`, a consumer watermark. The newest commit row
    /// is always retained so `commit_seq` stays monotonic across deletion; mutations that never
    /// committed (accepted/failed) are never touched. Remote delivery can pass its delivered
    /// watermark as `up_to_seq`; this method remains a generic consumer-watermark deletion.
    pub fn ledger_delete(&self, up_to_seq: i64) -> Result<DeleteResult, StorageError> {
        let _guard = lock(&self.operation_lock);
        // Deliberately the live aggregate rather than the durable mark: the bound exists to retain
        // the newest row that exists, and the mark can legitimately stand above it — it also
        // covers allocations that never wrote a commit row and rows a later generation replaced.
        let max_seq = self.max_commit_seq_unlocked()?;
        let bound = up_to_seq.min(max_seq - 1);
        if bound < 1 {
            return Ok(DeleteResult::default());
        }
        self.driver.execute(
            sql::ledger::delete_commits(),
            vec![
                text_value(self.identity_key.clone()),
                Value::from_i64(bound),
            ],
        )?;
        let commits_deleted = self.driver.changes();
        self.driver.execute(
            sql::ledger::delete_mutations(),
            vec![
                text_value(self.identity_key.clone()),
                Value::from_i64(bound),
            ],
        )?;
        let mutations_deleted = self.driver.changes();
        Ok(DeleteResult {
            commits_deleted,
            mutations_deleted,
        })
    }

    pub fn remote_cursor_read(&self, subscription: &str) -> Result<Option<String>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver
            .run_row(
                sql::replication::read_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(remote_cursor_key_encode(subscription)),
                ],
                |row| optional_text_at(row, 0),
            )
            .map(Option::flatten)
    }

    pub fn remote_progress_has(&self) -> Result<bool, StorageError> {
        let _guard = lock(&self.operation_lock);
        Ok(self
            .driver
            .run_row(
                sql::replication::remote_progress_has(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(format!("{REMOTE_CURSOR_PREFIX}%")),
                ],
                |_row| Ok(()),
            )?
            .is_some())
    }

    pub fn remote_subscription_read(&self) -> Result<Vec<String>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let mut subscriptions = Vec::new();
        self.driver.run_rows(
            sql::projections::read_subscriptions(),
            vec![text_value(self.identity_key.clone())],
            |row| {
                subscriptions.push(text_at(row, 0)?);
                Ok(())
            },
        )?;
        subscriptions.sort();
        Ok(subscriptions)
    }

    pub fn remote_member_read(
        &self,
        subscription: &str,
    ) -> Result<Vec<RemoteMember>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let mut members = Vec::new();
        self.driver.run_rows(
            sql::projections::read_membership(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(subscription.to_owned()),
            ],
            |row| {
                members.push(RemoteMember {
                    table: text_at(row, 0)?,
                    server_document_id: text_at(row, 1)?,
                });
                Ok(())
            },
        )?;
        members.sort_by(|left, right| {
            (&left.table, &left.server_document_id).cmp(&(&right.table, &right.server_document_id))
        });
        Ok(members)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn subscription_membership_read(
        &self,
        subscription: &str,
    ) -> Result<Vec<RemoteMember>, StorageError> {
        self.remote_member_read(subscription)
    }

    /// Inject a queued envelope for protocol tests that need a server-authored or malformed state.
    /// Production callers can enqueue only through [`Self::commit`].
    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn remote_push_envelope_write(
        &self,
        op_id: &str,
        ordinal: i64,
        envelope_json: &str,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.commit_seq_note_unlocked(ordinal);
            self.driver.execute(
                sql::replication::write_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{op_id}")),
                    Value::from_i64(ordinal),
                    text_value(envelope_json.to_owned()),
                    Value::from_i64(now_ms),
                ],
            )?;
            self.origin_write_unlocked(
                OriginKind::PushEnvelope,
                op_id.as_bytes(),
                envelope_json.as_bytes(),
            )
        })
    }

    /// Pending push envelope JSON in local commit order, bounded by `num_items`.
    pub fn remote_push_envelope_read(&self, num_items: usize) -> Result<Vec<String>, StorageError> {
        if num_items == 0 {
            return Ok(Vec::new());
        }
        let _guard = lock(&self.operation_lock);
        let mut envelopes = Vec::with_capacity(num_items);
        self.driver.run_rows_until(
            sql::replication::read_remote_push_envelopes(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX.to_owned()),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX_END.to_owned()),
            ],
            |row| {
                envelopes.push(self.hydrate_push_envelope_unlocked(&text_at(row, 1)?)?);
                Ok(if envelopes.len() == num_items {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                })
            },
        )?;
        Ok(envelopes)
    }

    #[doc(hidden)]
    pub fn remote_consumed_seq(&self) -> Result<i64, StorageError> {
        let _guard = lock(&self.operation_lock);
        let first = self.driver.run_row(
            sql::replication::read_remote_push_envelopes(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX.to_owned()),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX_END.to_owned()),
            ],
            |row| self.hydrate_push_envelope_unlocked(&text_at(row, 1)?),
        )?;
        match first {
            Some(envelope) => {
                let commit_seq = serde_json::from_str::<serde_json::Value>(&envelope)
                    .ok()
                    .and_then(|value| value.get("commitSeq")?.as_i64())
                    .filter(|commit_seq| *commit_seq > 0)
                    .ok_or_else(|| {
                        StorageError::IncompatibleStore(
                            "queued push envelope has no positive commit sequence".to_owned(),
                        )
                    })?;
                Ok(commit_seq - 1)
            }
            None => self.commit_seq_high_unlocked(),
        }
    }

    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn remote_push_envelope_raw_read(
        &self,
        num_items: usize,
    ) -> Result<Vec<String>, StorageError> {
        if num_items == 0 {
            return Ok(Vec::new());
        }
        let _guard = lock(&self.operation_lock);
        let mut envelopes = Vec::with_capacity(num_items);
        self.driver.run_rows_until(
            sql::replication::read_remote_push_envelopes(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX.to_owned()),
                text_value(REMOTE_PUSH_ENVELOPE_PREFIX_END.to_owned()),
            ],
            |row| {
                envelopes.push(text_at(row, 1)?);
                Ok(if envelopes.len() == num_items {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                })
            },
        )?;
        Ok(envelopes)
    }

    /// Rebuild a queued envelope into the transient, byte-carrying form the push request needs.
    /// The durable row keeps references only; the resolved bytes never go back to storage.
    fn hydrate_push_envelope_unlocked(&self, envelope_json: &str) -> Result<String, StorageError> {
        let mut envelope =
            serde_json::from_str::<serde_json::Value>(envelope_json).map_err(|error| {
                StorageError::Decode {
                    expected: "queued push envelope JSON",
                    index: 0,
                    got: error.to_string(),
                }
            })?;
        for effect in json_array_values_mut(&mut envelope, "crdt")? {
            let effect = effect.as_object_mut().ok_or_else(|| StorageError::Decode {
                expected: "queued push CRDT effect",
                index: 0,
                got: "non-object effect".to_owned(),
            })?;
            let payload = self.crdt_effect_payload_read_unlocked(effect)?;
            effect.insert(
                "payload".to_owned(),
                serde_json::json!({ "$bytes": base64::encode(payload) }),
            );
        }
        for checkpoint in json_array_values_mut(&mut envelope, "revisionCheckpoints")? {
            for snapshot in json_array_values_mut(checkpoint, "snapshots")? {
                let snapshot = snapshot
                    .as_object_mut()
                    .ok_or_else(|| json_decode("queued revision checkpoint snapshot"))?;
                let bytes = self.revision_checkpoint_blob_read_unlocked(snapshot)?;
                snapshot.insert(
                    "bytes".to_owned(),
                    serde_json::json!({ "$bytes": base64::encode(bytes) }),
                );
                snapshot.remove("blobKey");
            }
        }
        serde_json::to_string(&envelope).map_err(|error| StorageError::Decode {
            expected: "hydrated push envelope JSON",
            index: 0,
            got: error.to_string(),
        })
    }

    /// Resolve one queued CRDT reference back to the causal bytes owned by the effect repository,
    /// rejecting any reference whose metadata disagrees with that repository entry.
    fn crdt_effect_payload_read_unlocked(
        &self,
        effect: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<Vec<u8>, StorageError> {
        if effect.contains_key("payload") {
            return Err(StorageError::Unsatisfiable(
                "queued push CRDT effect retained causal bytes".to_owned(),
            ));
        }
        let table = json_map_str(effect, "table", "table")?;
        let row_id = json_map_str(effect, "rowId", "rowId")?;
        let field = json_map_str(effect, "field", "field")?;
        let effect_id = json_map_str(effect, "effectId", "effectId")?;
        let hash = json_map_str(effect, "hash", "hash")?;
        let actor_id = json_map_str(effect, "actorId", "actorId")?;
        let kind = crate::types::CrdtFieldKind::parse_wire(json_map_str(effect, "kind", "kind")?)
            .ok_or_else(|| json_decode("kind"))?;
        let intent = effect.get("intent").ok_or_else(|| json_decode("intent"))?;
        let record = self
            .crdt_effect_read_unlocked(table, row_id, field, effect_id)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "queued CRDT effect id is absent from the effect repository: {table}.{field}:{row_id}"
                ))
            })?;
        if !matches!(
            record.status,
            crate::types::CrdtEffectStatus::Pending | crate::types::CrdtEffectStatus::Applied
        ) || record.table != table
            || record.row_id != row_id
            || record.field != field
            || record.kind != kind
            || record.hash != hash
            || record.actor_id.as_deref() != Some(actor_id)
            || record.intent.as_ref() != Some(intent)
        {
            return Err(StorageError::Unsatisfiable(format!(
                "queued CRDT effect reference does not match its causal entry: {table}.{field}:{row_id}"
            )));
        }
        Ok(record.payload)
    }

    /// Read one staged revision-checkpoint snapshot back out of local blob storage, rejecting a
    /// queued snapshot that kept its bytes and a blob that no longer matches its reference hash.
    fn revision_checkpoint_blob_read_unlocked(
        &self,
        snapshot: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<Vec<u8>, StorageError> {
        if snapshot.contains_key("bytes") {
            return Err(StorageError::Unsatisfiable(
                "queued revision checkpoint retained snapshot bytes".to_owned(),
            ));
        }
        let blob_key = json_map_str(snapshot, "blobKey", "queued revision checkpoint blobKey")?;
        let expected_hash = json_map_str(snapshot, "hash", "queued revision checkpoint hash")?;
        let bytes = self
            .driver
            .run_row(
                sql::ledger::read_blob(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(blob_key.to_owned()),
                ],
                |row| blob_at(row, 0),
            )?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("queued revision checkpoint blob is absent".to_owned())
            })?;
        if hex(&Sha256::digest(&bytes)) != expected_hash {
            return Err(StorageError::Unsatisfiable(
                "queued revision checkpoint blob hash does not match its reference".to_owned(),
            ));
        }
        Ok(bytes)
    }

    /// Atomically rotate only the hosted replay-attempt id for an exact queued mutation.
    ///
    /// The logical mutation id, commit sequence, CRDT payloads, and every local document row stay
    /// unchanged. This is intentionally compare-and-swap shaped so a crashed recovery retries the
    /// already-persisted attempt instead of creating another one.
    pub fn remote_push_replay_write(
        &self,
        mutation_id: &str,
        expected_commit_seq: i64,
        expected_replay_id: &str,
        replay_id: &str,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        if replay_id.is_empty() || replay_id == expected_replay_id {
            return Err(StorageError::Unsatisfiable(
                "remote replay id rotation requires a distinct non-empty id".to_owned(),
            ));
        }
        let _guard = lock(&self.operation_lock);
        let watermark = format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}");
        let commit_seq = self
            .driver
            .run_row(
                sql::replication::read_remote_commit_seq(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(watermark.clone()),
                ],
                |row| int_at(row, 0),
            )?
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "push envelope {mutation_id} must exist before replay rotation"
                ))
            })?;
        if commit_seq != expected_commit_seq {
            return Err(StorageError::Unsatisfiable(format!(
                "push replay commit sequence {expected_commit_seq} does not match queued sequence {commit_seq}"
            )));
        }
        let envelope_json = self
            .driver
            .run_row(
                sql::replication::read_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(watermark.clone()),
                ],
                |row| optional_text_at(row, 0),
            )?
            .flatten()
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "push envelope {mutation_id} has no replay payload"
                ))
            })?;
        let mut envelope: serde_json::Value =
            serde_json::from_str(&envelope_json).map_err(|error| StorageError::Decode {
                expected: "push envelope JSON",
                index: 0,
                got: error.to_string(),
            })?;
        let object = envelope
            .as_object_mut()
            .ok_or_else(|| StorageError::Decode {
                expected: "push envelope object",
                index: 0,
                got: "non-object".to_owned(),
            })?;
        if object.get("mutationId").and_then(serde_json::Value::as_str) != Some(mutation_id) {
            return Err(StorageError::Unsatisfiable(
                "rotated replay does not match its logical mutation id".to_owned(),
            ));
        }
        let current_replay_id = object
            .get("replayId")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(mutation_id);
        if current_replay_id != expected_replay_id {
            return Err(StorageError::Unsatisfiable(format!(
                "push replay id changed from expected {expected_replay_id}"
            )));
        }
        object.insert(
            "replayId".to_owned(),
            serde_json::Value::String(replay_id.to_owned()),
        );
        let encoded = serde_json::to_string(&envelope).map_err(|error| StorageError::Decode {
            expected: "encoded push envelope",
            index: 0,
            got: error.to_string(),
        })?;
        self.driver.execute(
            sql::replication::write_remote_cursor(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(watermark),
                Value::from_i64(commit_seq),
                text_value(encoded.clone()),
                Value::from_i64(now_ms),
            ],
        )?;
        self.origin_write_unlocked(
            OriginKind::PushEnvelope,
            mutation_id.as_bytes(),
            encoded.as_bytes(),
        )
    }

    /// Exact durable work counts used by the remote actor's convergence snapshot.
    pub fn remote_pending_read(&self) -> Result<RemotePending, StorageError> {
        let _guard = lock(&self.operation_lock);
        let range = |start: &str, end: &str| {
            self.driver
                .run_row(
                    sql::replication::read_remote_pending(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(start.to_owned()),
                        text_value(end.to_owned()),
                    ],
                    |row| int_at(row, 0),
                )
                .map(|value| value.unwrap_or(0).max(0) as usize)
        };
        let mutations = range(REMOTE_PUSH_ENVELOPE_PREFIX, REMOTE_PUSH_ENVELOPE_PREFIX_END)?;
        let uploads = self
            .driver
            .run_row(
                sql::assets::read_upload_pending(),
                vec![text_value(self.identity_key.clone())],
                |row| int_at(row, 0),
            )?
            .unwrap_or(0)
            .max(0) as usize;
        Ok(RemotePending {
            mutations,
            settlements: 0,
            uploads,
        })
    }

    /// Apply every local consequence of one terminal hosted push verdict in one transaction.
    pub fn remote_settlement_write(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<RemoteSettlementWriteResult, StorageError> {
        self.validate_remote_push_settlement(settlement)?;
        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        let written = self.remote_settlement_write_unlocked(settlement);
        match written {
            Ok(result) => match self.transaction_commit_unlocked() {
                Ok(()) => {
                    lock(&self.hydrated_field_cache).clear();
                    self.observe_commit_results(&result.projection.committed);
                    let projections = match &settlement.outcome {
                        RemoteSettlementOutcome::Applied { projections, .. }
                        | RemoteSettlementOutcome::Rejected { projections, .. } => projections,
                    };
                    self.observe_authoritative_clocks(projections);
                    Ok(result)
                }
                Err(error) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(error, rolled))
                }
            },
            Err(error) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(error, rolled))
            }
        }
    }

    fn remote_settlement_write_unlocked(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<RemoteSettlementWriteResult, StorageError> {
        let commit_seq = self.remote_push_commit_seq_unlocked(settlement)?;
        let projection = match &settlement.outcome {
            RemoteSettlementOutcome::Applied {
                ids,
                schedules,
                projections,
                crdt,
            } => self.remote_push_apply_unlocked(
                settlement,
                commit_seq,
                ids,
                schedules,
                projections,
                crdt,
            )?,
            RemoteSettlementOutcome::Rejected {
                schedules,
                targets,
                projections,
                crdt,
            } => self.remote_push_reject_unlocked(
                settlement,
                commit_seq,
                schedules,
                targets,
                projections,
                crdt.as_ref(),
            )?,
        };
        Ok(RemoteSettlementWriteResult { projection })
    }

    fn remote_push_commit_seq_unlocked(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<i64, StorageError> {
        let watermark = format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{}", settlement.mutation_id);
        let commit_seq = self
            .driver
            .run_row(
                sql::replication::read_remote_commit_seq(),
                vec![text_value(self.identity_key.clone()), text_value(watermark)],
                |row| int_at(row, 0),
            )?
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "push envelope {} must exist before settlement",
                    settlement.mutation_id
                ))
            })?;
        if commit_seq != settlement.expected_commit_seq {
            return Err(StorageError::Unsatisfiable(format!(
                "push settlement commit sequence {} does not match queued sequence {commit_seq}",
                settlement.expected_commit_seq
            )));
        }
        Ok(commit_seq)
    }

    fn remote_push_apply_unlocked(
        &self,
        settlement: &RemoteSettlementWrite,
        commit_seq: i64,
        ids: &[crate::types::RemoteIdMapping],
        schedules: &[crate::types::RemoteScheduleMapping],
        projections: &[AuthoritativeRow],
        crdt: &[crate::types::CrdtRemoteWrite],
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        self.schedule_remote_complete_unlocked(schedules, settlement.now_ms)?;
        for mapping in ids {
            self.projection_map_remote_id_unlocked(
                &mapping.table,
                &mapping.server_document_id,
                Some(&mapping.local_document_id),
                settlement.now_ms,
            )?;
        }
        for projection in projections
            .iter()
            .filter(|projection| projection.row.is_none())
        {
            let mapping = self.projection_map_remote_id_unlocked(
                &projection.table,
                &projection.server_document_id,
                projection.local_document_id.as_deref(),
                settlement.now_ms,
            )?;
            let confirmed_own_delete = self
                .read_dirty_head_unlocked(&projection.table, &mapping.local_id)?
                .is_some_and(|head| {
                    head.updated_commit_seq == settlement.expected_commit_seq
                        && head.change.op == RowChangeOp::Delete
                });
            if confirmed_own_delete {
                self.driver.execute(
                    sql::crdt_state::delete_local_fields_row(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(projection.table.clone()),
                        text_value(mapping.local_id),
                    ],
                )?;
            }
        }
        let projection =
            self.remote_settle_applied_unlocked(projections, settlement.expected_commit_seq)?;
        self.remote_push_complete_unlocked(
            &settlement.mutation_id,
            crdt,
            settlement.now_ms,
            commit_seq,
        )?;
        Ok(projection)
    }

    fn remote_push_reject_unlocked(
        &self,
        settlement: &RemoteSettlementWrite,
        commit_seq: i64,
        schedules: &[String],
        targets: &[crate::types::RemoteRowTarget],
        projections: &[AuthoritativeRow],
        crdt: Option<&crate::crdt::CrdtRejection>,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        for job_id in schedules {
            self.schedule_fail_unlocked(job_id, settlement.now_ms)?;
        }
        let mut committed = Vec::new();
        let mut reroots = Vec::new();
        for target in targets {
            let (reroot, commit) = self.remote_settle_rejected_dirty_unlocked(
                &target.table,
                &target.local_document_id,
                target.server_rev_id.as_deref(),
                target.retain,
                settlement.expected_commit_seq,
                settlement.now_ms,
            )?;
            reroots.extend(reroot);
            committed.extend(commit);
        }
        self.crdt_reject_envelope_unlocked(&settlement.mutation_id, settlement.now_ms, crdt)?;
        let authoritative =
            self.remote_settle_applied_unlocked(projections, settlement.expected_commit_seq)?;
        committed.extend(authoritative.committed);
        reroots.extend(authoritative.reroots);
        self.remote_push_complete_unlocked(
            &settlement.mutation_id,
            &[],
            settlement.now_ms,
            commit_seq,
        )?;
        Ok(AuthoritativeApplyResult { committed, reroots })
    }

    #[allow(clippy::too_many_lines)]
    fn remote_push_complete_unlocked(
        &self,
        op_id: &str,
        crdt: &[crate::types::CrdtRemoteWrite],
        now_ms: i64,
        commit_seq: i64,
    ) -> Result<(), StorageError> {
        let push_watermark = format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{op_id}");
        let revision_blob_keys = self
            .driver
            .run_row(
                sql::replication::read_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(push_watermark.clone()),
                ],
                |row| optional_text_at(row, 0),
            )?
            .flatten()
            .map(|json| revision_checkpoint_blob_keys(&json))
            .transpose()?;
        for write in crdt {
            let mut manifest = self
                .crdt_manifest_read_unlocked(&write.table, &write.id, &write.field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(format!(
                        "settled CRDT field is missing: {}.{}:{}",
                        write.table, write.field, write.id
                    ))
                })?;
            if manifest.kind != write.kind {
                return Err(StorageError::Unsatisfiable(
                    "settled CRDT effect changed its field kind".to_owned(),
                ));
            }
            self.crdt_remote_effect_write_unlocked(
                &write.table,
                &write.id,
                &write.field,
                write.kind,
                manifest.epoch,
                &crate::types::RemoteCrdtEffect {
                    effect_id: write.effect_id.clone(),
                    cursor: write.cursor.clone(),
                    payload: write.payload.clone(),
                    hash: write.hash.clone(),
                },
                now_ms,
            )?;
            if manifest
                .accepted_cursor
                .as_deref()
                .is_none_or(|cursor| cursor < write.cursor.as_str())
            {
                manifest.accepted_cursor = Some(write.cursor.clone());
            }
            manifest.version = manifest.version.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT manifest version overflow".to_owned())
            })?;
            let (accepted, _) = self.crdt_repository_hydrate_accepted_unlocked(&manifest)?;
            let (hydrated, bytes) = self.crdt_repository_hydrate_unlocked(&manifest)?;
            manifest.accepted_frontier = accepted.frontier();
            manifest.frontier = hydrated.frontier();
            self.crdt_manifest_write_unlocked(&manifest)?;
            lock(&self.hydrated_field_cache).insert(
                crdt_hydrated_field_key(&manifest),
                hydrated,
                bytes,
            );
        }
        self.driver.execute(
            sql::replication::delete_remote_cursor(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(push_watermark),
            ],
        )?;
        for blob_key in revision_blob_keys.unwrap_or_default() {
            self.driver.execute(
                sql::ledger::delete_blob(),
                vec![text_value(self.identity_key.clone()), text_value(blob_key)],
            )?;
        }
        self.origin_delete_unlocked(OriginKind::PushEnvelope, op_id.as_bytes())?;
        self.origin_delete_unlocked(OriginKind::Mutation, op_id.as_bytes())?;
        for write in crdt {
            self.origin_delete_unlocked(
                OriginKind::CrdtEffect,
                &origin_key(&[
                    commit_seq.to_be_bytes().as_slice(),
                    write.table.as_bytes(),
                    write.id.as_bytes(),
                    write.field.as_bytes(),
                    write.effect_id.as_bytes(),
                ]),
            )?;
        }
        Ok(())
    }

    #[cfg(any(test, feature = "testkit"))]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "testkit mirrors the owned binding cursor shape"
    )]
    pub fn remote_cursor_write(
        &self,
        subscription: &str,
        cursor: Option<String>,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::replication::write_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(remote_cursor_key_encode(subscription)),
                    Value::from_i64(0),
                    cursor.clone().map_or(Value::Null, text_value),
                    Value::from_i64(now_ms),
                ],
            )?;
            self.origin_remote_cursor_write_unlocked(subscription, cursor.as_deref(), None, now_ms)
        })
    }

    /// Read a binary blob by key.
    pub fn blob_read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.run_row(
            sql::ledger::read_blob(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(key.to_owned()),
            ],
            |row| blob_at(row, 0),
        )
    }

    /// Write (insert or replace) a binary blob.
    pub fn blob_write(&self, key: &str, bytes: Vec<u8>) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.execute(
            sql::ledger::write_blob(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(key.to_owned()),
                Value::Blob(bytes),
            ],
        )
    }

    /// Delete a binary blob.
    pub fn blob_delete(&self, key: &str) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.execute(
            sql::ledger::delete_blob(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(key.to_owned()),
            ],
        )
    }

    /// Point-read one retained authored-result entry by its `ResultKey` hash. The key is global,
    /// so no partition filter is required.
    pub fn result_read(&self, key: &str) -> Result<Option<ResultEntry>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.result_read_unlocked(key)
    }

    fn result_read_unlocked(&self, key: &str) -> Result<Option<ResultEntry>, StorageError> {
        self.driver.run_row(
            sql::projections::read_result(),
            vec![text_value(key.to_owned())],
            |row| {
                Ok(ResultEntry {
                    key: key.to_owned(),
                    function: text_at(row, 0)?,
                    args: text_at(row, 1)?,
                    schema_hash: text_at(row, 2)?,
                    module_hash: text_at(row, 3)?,
                    skeleton: blob_at(row, 4)?,
                    paths: blob_at(row, 5)?,
                    skeleton_hash: text_at(row, 6)?,
                    clock: real_at(row, 7)?,
                })
            },
        )
    }

    /// Write (`doc_write`) one retained authored-result entry, returning `true` iff a durable write
    /// occurred: the zero-write fast path skips when the stored `skeleton_hash` already
    /// equals the incoming one. The unlocked variant lets S3 call it inside the pull-page transaction.
    pub fn result_write(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| self.result_write_unlocked(entry))
    }

    pub(crate) fn result_write_unlocked(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        let stored = self.driver.run_row(
            sql::projections::read_result_write_gate(),
            vec![text_value(entry.key.clone())],
            |row| Ok((text_at(row, 0)?, blob_at(row, 1)?)),
        )?;
        // The runtime hashes only the skeleton and the addressed rows, so an entry whose ownership
        // widened without changing either would otherwise keep the blob it was written with.
        let stored_gate = stored
            .as_ref()
            .map(|(hash, paths)| (hash.as_str(), paths.as_slice()));
        if stored_gate == Some((entry.skeleton_hash.as_str(), entry.paths.as_slice())) {
            // `skeleton_hash` is the runtime's durable no-op key. Preserve the complete stored
            // value in both planes: the incoming entry may carry different bytes or a newer clock
            // even though this write is intentionally skipped.
            let stored = self.result_read_unlocked(&entry.key)?.ok_or_else(|| {
                StorageError::IncompatibleStore(format!(
                    "retained result {} vanished during its no-op write",
                    entry.key
                ))
            })?;
            self.origin_remote_result_write_unlocked(&stored)?;
            return Ok(false);
        }
        self.driver.execute(
            sql::projections::write_result(),
            vec![
                text_value(entry.key.clone()),
                text_value(entry.function.clone()),
                text_value(entry.args.clone()),
                text_value(self.identity_key.clone()),
                text_value(entry.schema_hash.clone()),
                text_value(entry.module_hash.clone()),
                Value::Blob(entry.skeleton.clone()),
                Value::Blob(entry.paths.clone()),
                text_value(entry.skeleton_hash.clone()),
                Value::from_f64(entry.clock),
            ],
        )?;
        self.origin_remote_result_write_unlocked(entry)?;
        Ok(true)
    }

    /// Delete one retained authored-result entry by key.
    pub fn result_delete(&self, key: &str) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| self.result_delete_unlocked(key))
    }

    pub(crate) fn result_delete_unlocked(&self, key: &str) -> Result<(), StorageError> {
        self.driver.execute(
            sql::projections::delete_result(),
            vec![text_value(key.to_owned())],
        )?;
        self.origin_delete_unlocked(OriginKind::RemoteResult, key.as_bytes())
    }

    /// Delete the identity's retained-result entries, returning the count deleted: an entry goes
    /// if its key is absent from the live-watch `keep` set (edge-orphan) OR its runtime identity no
    /// longer matches the current `schema_hash`/`module_hash` (release rotation).
    pub fn result_stale_delete(
        &self,
        keep: &FxHashSet<String>,
        schema_hash: &str,
        module_hash: &str,
    ) -> Result<usize, StorageError> {
        let _guard = lock(&self.operation_lock);
        let mut stale = Vec::new();
        self.driver.run_rows(
            sql::projections::result_stale_read(),
            vec![text_value(self.identity_key.clone())],
            |row| {
                let key = text_at(row, 0)?;
                let entry_schema = text_at(row, 1)?;
                let entry_module = text_at(row, 2)?;
                if !keep.contains(&key)
                    || entry_schema != schema_hash
                    || entry_module != module_hash
                {
                    stale.push(key);
                }
                Ok(())
            },
        )?;
        self.transaction_unlocked(|| {
            for key in &stale {
                self.result_delete_unlocked(key)?;
            }
            Ok(())
        })?;
        Ok(stale.len())
    }

    /// Read a subscription's stored index-range descriptor for range-coverage checks. All
    /// of a subscription's edges carry the same descriptor, so the first row answers.
    pub fn membership_range_read(
        &self,
        subscription: &str,
    ) -> Result<Option<MembershipRange>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.run_row(
            sql::projections::read_membership_range(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(subscription.to_owned()),
            ],
            |row| {
                Ok(MembershipRange {
                    lower: optional_text_at(row, 0)?,
                    upper: optional_text_at(row, 1)?,
                    order: optional_text_at(row, 2)?,
                })
            },
        )
    }

    pub fn rev_write(&self, state: &RevState) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.rev_checkpoint_write_unlocked(state, state.updated_time)?;
            self.origin_revision_write_unlocked(state)
        })
    }

    /// Apply one local CRDT intent and return its immutable causal bytes.
    pub fn crdt_field_intent_write(
        &self,
        table: &str,
        id: &str,
        field: &str,
        kind: crate::types::CrdtFieldKind,
        op: &CrdtOperation,
        now_ms: i64,
    ) -> Result<Vec<u8>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let replica_id = self.ensure_replica_id_unlocked()?;
        let seed = if self
            .crdt_manifest_read_unlocked(table, id, field)?
            .is_none()
        {
            self.read_plain_field_value_unlocked(table, id, field)?
        } else {
            None
        };
        self.crdt_field_intent_write_unlocked(
            table,
            id,
            field,
            kind,
            op,
            replica_id,
            now_ms,
            seed.as_ref(),
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the parameters are the complete identity and causal state of one CRDT field write"
    )]
    fn crdt_field_intent_write_unlocked(
        &self,
        table: &str,
        id: &str,
        field: &str,
        kind: crate::types::CrdtFieldKind,
        op: &CrdtOperation,
        replica_id: [u8; 16],
        now_ms: i64,
        seed: Option<&serde_json::Value>,
    ) -> Result<Vec<u8>, StorageError> {
        let intent = (kind != crate::types::CrdtFieldKind::Doc)
            .then_some(seed)
            .flatten()
            .map_or_else(
                || crate::types::CrdtRepositoryIntentKind::Operation(op.clone()),
                |seed| crate::types::CrdtRepositoryIntentKind::SeededOperation {
                    operation: op.clone(),
                    seed: seed.clone(),
                },
            );
        let request = crate::types::CrdtRepositoryIntent {
            effect_id: direct_crdt_effect_id(now_ms, table, id, field, &intent)?,
            actor_id: hex(&replica_id),
            table: table.to_owned(),
            row_id: id.to_owned(),
            field: field.to_owned(),
            kind,
            intent,
            created_time: now_ms,
        };
        let reservation = crdt_intent_needs_writer(&request.intent)
            .then(|| self.crdt_writer_reserve_unlocked(&request))
            .transpose()?;
        Self::crdt_publish_fault_inject_unlocked();
        let (effect, manifest, doc, bytes) = self.transaction_unlocked(|| {
            self.crdt_repository_intent_apply_unlocked(&request, reservation.as_ref())
        })?;
        lock(&self.hydrated_field_cache).insert(crdt_hydrated_field_key(&manifest), doc, bytes);
        // This path carries an operation, and an operation the caller asked for that contributes
        // nothing — an empty splice — is the caller's own no-op rather than a write to report.
        let effect = effect.ok_or_else(|| {
            StorageError::Unsatisfiable(
                "CRDT repository intent produced an empty update".to_owned(),
            )
        })?;
        Ok(effect.payload)
    }

    /// The runtime supplies the pre-operation value for each authored operation. The durable read
    /// is retained for direct storage callers that do not carry a seed.
    fn pre_capture_crdt_seeds_unlocked(
        &self,
        batch: &WriteBatch,
    ) -> Result<FxHashMap<(String, String, String), serde_json::Value>, StorageError> {
        let mut seeds = FxHashMap::default();
        for op in &batch.crdt_ops {
            let key = (
                op.row.table.clone(),
                op.row.document_id.clone(),
                op.field.clone(),
            );
            if seeds.contains_key(&key) {
                continue;
            }
            if self
                .crdt_manifest_read_unlocked(&op.row.table, &op.row.document_id, &op.field)?
                .is_some()
            {
                continue;
            }
            if let Some(seed) = &op.seed {
                seeds.insert(key, seed.clone());
                continue;
            }
            if let Some(value) =
                self.read_plain_field_value_unlocked(&op.row.table, &op.row.document_id, &op.field)?
            {
                seeds.insert(key, value);
                continue;
            }
            // A row created in this same batch has no PRE-batch durable value; its staged
            // document carries the only initial value the seed can come from.
            if let Some(write) = batch
                .doc_writes
                .iter()
                .find(|write| write.table == op.row.table && write.id == op.row.document_id)
            {
                let row =
                    serde_json::from_str::<serde_json::Value>(&write.data).map_err(|error| {
                        StorageError::Decode {
                            expected: "CRDT seed document JSON",
                            index: 0,
                            got: error.to_string(),
                        }
                    })?;
                if let Some(value) = read_json_path(&row, &op.field) {
                    seeds.insert(key, value.clone());
                }
            }
        }
        Ok(seeds)
    }

    fn initial_crdt_values_unlocked(
        &self,
        batch: &WriteBatch,
    ) -> Result<Vec<InitialCrdtValue>, StorageError> {
        let mut values = Vec::new();
        for write in &batch.doc_writes {
            if !is_fresh_id(&batch.fresh_ids, &write.table, &write.id) {
                continue;
            }
            let row = serde_json::from_str::<serde_json::Value>(&write.data).map_err(|error| {
                StorageError::Decode {
                    expected: "fresh document JSON",
                    index: 0,
                    got: error.to_string(),
                }
            })?;
            for field in &self.def(&write.table)?.crdt_fields {
                if batch.crdt_ops.iter().any(|op| {
                    op.row.table == write.table
                        && op.row.document_id == write.id
                        && op.field == field.field
                }) {
                    continue;
                }
                let Some(value) = read_json_path(&row, &field.field) else {
                    continue;
                };
                values.push(InitialCrdtValue {
                    table: write.table.clone(),
                    row_id: write.id.clone(),
                    field: field.field.clone(),
                    kind: field.kind,
                    value: value.clone(),
                });
            }
        }
        Ok(values)
    }

    fn capture_initial_crdt_wire_ops_unlocked(
        &self,
        values: &[InitialCrdtValue],
        commit_seq: i64,
    ) -> Result<Vec<crate::types::CrdtWireOp>, StorageError> {
        let mut out = Vec::with_capacity(values.len());
        for (ordinal, value) in values.iter().enumerate() {
            let intent = crate::types::CrdtRepositoryIntentKind::Initializer {
                value: value.value.clone(),
            };
            let effect = self
                .crdt_repository_intent_apply_unlocked(
                    &crate::types::CrdtRepositoryIntent {
                        effect_id: crdt_effect_id_for_intent(
                            commit_seq,
                            ordinal,
                            &value.table,
                            &value.row_id,
                            &value.field,
                            &intent,
                        )?,
                        actor_id: crate::crdt::SEED_ACTOR_ID.to_owned(),
                        table: value.table.clone(),
                        row_id: value.row_id.clone(),
                        field: value.field.clone(),
                        kind: value.kind,
                        intent,
                        created_time: commit_seq,
                    },
                    None,
                )?
                .0;
            // A seed that is already the kind's empty value authors nothing, so the field's
            // manifest is the whole of this initializer and the push carries no wire op for it.
            if let Some(effect) = effect {
                out.push(crdt_wire_op(effect)?);
            }
        }
        Ok(out)
    }

    /// Read the row's current plain value for a (possibly nested) field from the durable
    /// `doc__<table>.data` column, used to deterministically seed a CRDT field's first Doc op.
    fn read_plain_field_value_unlocked(
        &self,
        table: &str,
        id: &str,
        field: &str,
    ) -> Result<Option<serde_json::Value>, StorageError> {
        let Some(row_json) = self.doc_read_unlocked(table, id)? else {
            return Ok(None);
        };
        let value = parse_json_row(&row_json)?;
        Ok(read_json_path(&value, field).cloned())
    }

    /// Resolve a declared CRDT field's kind from the table schema, or `None` when the field is not a
    /// collaborative field.
    fn crdt_kind_unlocked(
        &self,
        table: &str,
        field: &str,
    ) -> Result<Option<crate::types::CrdtFieldKind>, StorageError> {
        Ok(self
            .def(table)?
            .crdt_fields
            .iter()
            .find(|declared| declared.field == field)
            .map(|declared| declared.kind))
    }

    /// Apply this batch's CRDT intents to their per-field docs and collect the update deltas the
    /// push carries. Runs inside the commit transaction so a field's Doc state and its
    /// wire delta commit atomically with the row.
    fn capture_crdt_wire_ops_unlocked(
        &self,
        batch: &WriteBatch,
        replica_id: [u8; 16],
        commit_seq: i64,
        seeds: &FxHashMap<(String, String, String), serde_json::Value>,
        ordinal_offset: usize,
    ) -> Result<Vec<crate::types::CrdtWireOp>, StorageError> {
        let mut out = Vec::with_capacity(batch.crdt_ops.len());
        let mut consumed_seeds = FxHashSet::default();
        for (ordinal, op) in batch.crdt_ops.iter().enumerate() {
            let table = &op.row.table;
            let id = &op.row.document_id;
            let Some(kind) = self.crdt_kind_unlocked(table, &op.field)? else {
                return Err(StorageError::Unsatisfiable(format!(
                    "crdt op targets undeclared field {table}.{}",
                    op.field
                )));
            };
            let key = (table.clone(), id.clone(), op.field.clone());
            let seed = (kind != crate::types::CrdtFieldKind::Doc && consumed_seeds.insert(key))
                .then(|| seeds.get(&(table.clone(), id.clone(), op.field.clone())))
                .flatten();
            let intent = seed.map_or_else(
                || crate::types::CrdtRepositoryIntentKind::Operation(op.operation.clone()),
                |seed| crate::types::CrdtRepositoryIntentKind::SeededOperation {
                    operation: op.operation.clone(),
                    seed: seed.clone(),
                },
            );
            let effect = self
                .crdt_repository_intent_apply_unlocked(
                    &crate::types::CrdtRepositoryIntent {
                        effect_id: crdt_effect_id_for_intent(
                            commit_seq,
                            ordinal_offset + ordinal,
                            table,
                            id,
                            &op.field,
                            &intent,
                        )?,
                        actor_id: hex(&replica_id),
                        table: table.clone(),
                        row_id: id.clone(),
                        field: op.field.clone(),
                        kind,
                        intent,
                        created_time: commit_seq,
                    },
                    None,
                )?
                .0
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(
                        "CRDT repository intent produced an empty update".to_owned(),
                    )
                })?;
            out.push(crdt_wire_op(effect)?);
        }
        Ok(out)
    }

    /// Read one CRDT field's merged materialized value, or `None` when the field has no ops yet.
    pub fn crdt_field_value(
        &self,
        table: &str,
        id: &str,
        field: &str,
        kind: crate::types::CrdtFieldKind,
    ) -> Result<Option<crate::types::CrdtProjectedValue>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.crdt_repository_value_unlocked(table, id, field, kind)
            .map(|value| value.map(crate::types::CrdtProjectedValue::from_json))
    }

    /// Persist byte-free metadata for one causal field repository.
    pub fn crdt_manifest_write(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        if self.transaction_unlocked(|| self.crdt_manifest_write_unlocked(manifest))? {
            lock(&self.hydrated_field_cache).remove_field(
                &manifest.table,
                &manifest.row_id,
                &manifest.field,
            );
        }
        Ok(())
    }

    fn crdt_manifest_write_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<bool, StorageError> {
        validate_crdt_manifest(manifest)?;
        if let Some(existing) =
            self.crdt_manifest_read_unlocked(&manifest.table, &manifest.row_id, &manifest.field)?
        {
            if existing == *manifest {
                return Ok(false);
            }
            if manifest.version <= existing.version {
                return Err(StorageError::Unsatisfiable(
                    "CRDT manifest version must advance when its contents change".to_owned(),
                ));
            }
        }
        if let Some(reference) = &manifest.checkpoint {
            let checkpoint = self
                .crdt_checkpoint_read_unlocked(
                    &manifest.table,
                    &manifest.row_id,
                    &manifest.field,
                    manifest.epoch,
                )?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(
                        "CRDT manifest references a missing checkpoint".to_owned(),
                    )
                })?;
            if checkpoint.kind != manifest.kind
                || checkpoint.hash != reference.hash
                || checkpoint.through_cursor != reference.through_cursor
            {
                return Err(StorageError::Unsatisfiable(
                    "CRDT manifest checkpoint reference does not match its epoch and kind"
                        .to_owned(),
                ));
            }
        }
        self.driver.execute(
            sql::crdt_state::write_crdt_manifest(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(manifest.table.clone()),
                text_value(manifest.row_id.clone()),
                text_value(manifest.field.clone()),
                text_value(manifest.kind.as_wire().to_owned()),
                Value::from_i64(manifest.epoch),
                Value::from_i64(manifest.version),
                Value::Blob(manifest.frontier.clone()),
                Value::Blob(manifest.accepted_frontier.clone()),
                manifest
                    .accepted_cursor
                    .as_ref()
                    .map_or(Value::Null, |cursor| text_value(cursor.clone())),
                manifest
                    .checkpoint
                    .as_ref()
                    .map_or(Value::Null, |reference| text_value(reference.hash.clone())),
                manifest
                    .checkpoint
                    .as_ref()
                    .map_or(Value::Null, |reference| {
                        reference
                            .through_cursor
                            .as_ref()
                            .map_or(Value::Null, |cursor| text_value(cursor.clone()))
                    }),
                Value::from_i64(wall_ms()? as i64),
            ],
        )?;
        Ok(true)
    }

    /// Read one causal field manifest without loading its payload bytes.
    pub fn crdt_manifest_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<Option<crate::types::CrdtFieldManifest>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.crdt_manifest_read_unlocked(table, row_id, field)
    }

    fn crdt_manifest_read_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<Option<crate::types::CrdtFieldManifest>, StorageError> {
        self.driver.run_row(
            sql::crdt_state::read_crdt_manifest(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(row_id.to_owned()),
                text_value(field.to_owned()),
            ],
            |row| {
                let kind = crate::types::CrdtFieldKind::parse_wire(&text_at(row, 0)?)
                    .ok_or_else(|| json_decode("CRDT manifest kind"))?;
                let epoch = int_at(row, 1)?;
                let version = int_at(row, 2)?;
                let checkpoint_hash = optional_text_at(row, 6)?;
                let checkpoint_cursor = optional_text_at(row, 7)?;
                let checkpoint = match (checkpoint_hash, checkpoint_cursor) {
                    (None, None) => None,
                    (Some(hash), cursor) => Some(crate::types::CrdtCheckpointRef {
                        hash,
                        through_cursor: cursor,
                    }),
                    (None, Some(_)) => {
                        return Err(StorageError::Decode {
                            expected: "CRDT manifest checkpoint hash",
                            index: 7,
                            got: "cursor without hash".to_owned(),
                        });
                    }
                };
                let manifest = crate::types::CrdtFieldManifest {
                    table: table.to_owned(),
                    row_id: row_id.to_owned(),
                    field: field.to_owned(),
                    kind,
                    epoch,
                    version,
                    frontier: blob_at(row, 3)?,
                    accepted_frontier: blob_at(row, 4)?,
                    accepted_cursor: optional_text_at(row, 5)?,
                    checkpoint,
                };
                validate_crdt_manifest(&manifest)?;
                Ok(manifest)
            },
        )
    }

    fn crdt_manifest_delete_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::crdt_state::delete_crdt_manifest(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(row_id.to_owned()),
                text_value(field.to_owned()),
            ],
        )
    }

    /// Persist one checkpoint payload before a manifest may reference it.
    ///
    /// A checkpoint is identified by `(epoch, through_cursor)`, matching the host, where an
    /// in-push fold rewrites a field's checkpoint within one epoch and reads resolve the highest
    /// cursor. A same-epoch checkpoint whose fold advances replaces the stored one; a cursor
    /// regression, a rewrite at an unchanged cursor, or a kind change is still refused.
    pub fn crdt_checkpoint_write(
        &self,
        checkpoint: &crate::types::CrdtCheckpoint,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        if self.transaction_unlocked(|| self.crdt_checkpoint_write_unlocked(checkpoint))? {
            lock(&self.hydrated_field_cache).remove_field(
                &checkpoint.table,
                &checkpoint.row_id,
                &checkpoint.field,
            );
        }
        Ok(())
    }

    fn crdt_checkpoint_write_unlocked(
        &self,
        checkpoint: &crate::types::CrdtCheckpoint,
    ) -> Result<bool, StorageError> {
        validate_crdt_checkpoint(checkpoint)?;
        if let Some(existing) = self.crdt_checkpoint_read_unlocked(
            &checkpoint.table,
            &checkpoint.row_id,
            &checkpoint.field,
            checkpoint.epoch,
        )? {
            // Install time is not part of a checkpoint's identity: two pulls that resolve the same
            // fold carry different `created_time`, and re-installing that fold is a no-op.
            if crdt_checkpoint_content_matches(&existing, checkpoint) {
                return Ok(false);
            }
            if existing.kind != checkpoint.kind {
                return Err(StorageError::Unsatisfiable(
                    "CRDT checkpoint kind is immutable within one epoch".to_owned(),
                ));
            }
            if !crdt_checkpoint_fold_advances(
                existing.through_cursor.as_deref(),
                checkpoint.through_cursor.as_deref(),
            ) {
                return Err(StorageError::Unsatisfiable(
                    "CRDT checkpoint epoch is immutable unless its fold advances".to_owned(),
                ));
            }
        }
        if let Some(manifest) = self.crdt_manifest_read_unlocked(
            &checkpoint.table,
            &checkpoint.row_id,
            &checkpoint.field,
        )? {
            if manifest.epoch == checkpoint.epoch {
                if manifest.kind != checkpoint.kind {
                    return Err(StorageError::Unsatisfiable(
                        "CRDT checkpoint kind does not match its manifest epoch".to_owned(),
                    ));
                }
                // The caller must re-point the manifest in this same transaction; a manifest write
                // and hydration both refuse a reference that no longer names the stored checkpoint.
                if let Some(reference) = manifest.checkpoint {
                    if (reference.hash != checkpoint.hash
                        || reference.through_cursor != checkpoint.through_cursor)
                        && !crdt_checkpoint_fold_advances(
                            reference.through_cursor.as_deref(),
                            checkpoint.through_cursor.as_deref(),
                        )
                    {
                        return Err(StorageError::Unsatisfiable(
                            "CRDT checkpoint would invalidate its manifest reference".to_owned(),
                        ));
                    }
                }
            }
        }
        self.driver.execute(
            sql::crdt_state::write_crdt_checkpoint(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(checkpoint.table.clone()),
                text_value(checkpoint.row_id.clone()),
                text_value(checkpoint.field.clone()),
                Value::from_i64(checkpoint.epoch),
                text_value(checkpoint.kind.as_wire().to_owned()),
                text_value(checkpoint.hash.clone()),
                checkpoint
                    .through_cursor
                    .as_ref()
                    .map_or(Value::Null, |cursor| text_value(cursor.clone())),
                Value::Blob(checkpoint.bytes.clone()),
                Value::from_i64(checkpoint.created_time),
            ],
        )?;
        Ok(true)
    }

    /// Read one checkpoint payload by its manifest epoch.
    pub fn crdt_checkpoint_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<Option<crate::types::CrdtCheckpoint>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.crdt_checkpoint_read_unlocked(table, row_id, field, epoch)
    }

    fn crdt_checkpoint_read_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<Option<crate::types::CrdtCheckpoint>, StorageError> {
        if epoch < 0 {
            return Err(StorageError::Unsatisfiable(
                "CRDT checkpoint epoch cannot be negative".to_owned(),
            ));
        }
        self.driver.run_row(
            sql::crdt_state::read_crdt_checkpoint(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(row_id.to_owned()),
                text_value(field.to_owned()),
                Value::from_i64(epoch),
            ],
            |row| {
                let checkpoint = crate::types::CrdtCheckpoint {
                    table: table.to_owned(),
                    row_id: row_id.to_owned(),
                    field: field.to_owned(),
                    kind: crate::types::CrdtFieldKind::parse_wire(&text_at(row, 0)?)
                        .ok_or_else(|| json_decode("CRDT checkpoint kind"))?,
                    epoch,
                    hash: text_at(row, 1)?,
                    through_cursor: optional_text_at(row, 2)?,
                    bytes: blob_at(row, 3)?,
                    created_time: int_at(row, 4)?,
                };
                validate_crdt_checkpoint(&checkpoint)?;
                Ok(checkpoint)
            },
        )
    }

    /// Append one immutable causal entry to the effect repository.
    pub fn crdt_effect_append(
        &self,
        effect: &crate::types::CrdtEffectRecord,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| self.crdt_effect_append_unlocked(effect))?;
        lock(&self.hydrated_field_cache).remove_field(&effect.table, &effect.row_id, &effect.field);
        Ok(())
    }

    fn crdt_effect_append_unlocked(
        &self,
        effect: &crate::types::CrdtEffectRecord,
    ) -> Result<(), StorageError> {
        validate_crdt_effect(effect)?;
        let manifest = self
            .crdt_manifest_read_unlocked(&effect.table, &effect.row_id, &effect.field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT effect has no field manifest".to_owned())
            })?;
        if manifest.kind != effect.kind || manifest.epoch != effect.epoch {
            return Err(StorageError::Unsatisfiable(
                "CRDT effect kind or epoch does not match its manifest".to_owned(),
            ));
        }
        let intent = effect
            .intent
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.driver.execute(
            sql::crdt_state::write_crdt_effect(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(effect.table.clone()),
                text_value(effect.row_id.clone()),
                text_value(effect.field.clone()),
                Value::from_i64(effect.epoch),
                text_value(effect.effect_id.clone()),
                effect
                    .actor_id
                    .as_ref()
                    .map_or(Value::Null, |actor_id| text_value(actor_id.clone())),
                text_value(effect.kind.as_wire().to_owned()),
                text_value(effect.hash.clone()),
                intent.map_or(Value::Null, text_value),
                text_value(effect.status.as_wire().to_owned()),
                effect
                    .append_cursor
                    .as_ref()
                    .map_or(Value::Null, |cursor| text_value(cursor.clone())),
                Value::Blob(effect.payload.clone()),
                Value::from_i64(effect.created_time),
            ],
        )
    }

    /// Transplant one effect into a candidate generation. Unlike an append, this is replayed: a
    /// candidate projection reset deliberately leaves the CRDT repository standing and rewinds the
    /// copy that produced it, so the identical entry must land as a no-op rather than as a
    /// primary-key violation. An effect is immutable, so the same id under different causal bytes is
    /// a different effect and stays refused.
    fn crdt_effect_copy_unlocked(
        &self,
        effect: &crate::types::CrdtEffectRecord,
    ) -> Result<(), StorageError> {
        if let Some(existing) = self.crdt_effect_row_read_unlocked(
            &effect.table,
            &effect.row_id,
            &effect.field,
            effect.epoch,
            &effect.effect_id,
        )? {
            if existing == *effect {
                return Ok(());
            }
            return Err(StorageError::Unsatisfiable(
                "CRDT effect id was reused with different causal bytes".to_owned(),
            ));
        }
        self.crdt_effect_append_unlocked(effect)
    }

    fn crdt_effect_read_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        effect_id: &str,
    ) -> Result<Option<crate::types::CrdtEffectRecord>, StorageError> {
        let manifest = self
            .crdt_manifest_read_unlocked(table, row_id, field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT effect read has no field manifest".to_owned())
            })?;
        let effect =
            self.crdt_effect_row_read_unlocked(table, row_id, field, manifest.epoch, effect_id)?;
        if effect
            .as_ref()
            .is_some_and(|effect| effect.kind != manifest.kind)
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT effect repository kind does not match its manifest".to_owned(),
            ));
        }
        Ok(effect)
    }

    /// Read one stored effect by its own epoch, without consulting the field manifest. The manifest
    /// names only the field's current epoch, so a superseded epoch is unreachable through it.
    fn crdt_effect_row_read_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        effect_id: &str,
    ) -> Result<Option<crate::types::CrdtEffectRecord>, StorageError> {
        self.driver.run_row(
            sql::crdt_state::read_crdt_effect_by_id(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(row_id.to_owned()),
                text_value(field.to_owned()),
                Value::from_i64(epoch),
                text_value(effect_id.to_owned()),
            ],
            |row| {
                let kind = crate::types::CrdtFieldKind::parse_wire(&text_at(row, 2)?)
                    .ok_or_else(|| json_decode("CRDT effect kind"))?;
                let status = crate::types::CrdtEffectStatus::parse_wire(&text_at(row, 5)?)
                    .ok_or_else(|| json_decode("CRDT effect status"))?;
                let effect = crate::types::CrdtEffectRecord {
                    effect_id: text_at(row, 0)?,
                    actor_id: optional_text_at(row, 1)?,
                    table: table.to_owned(),
                    row_id: row_id.to_owned(),
                    field: field.to_owned(),
                    kind,
                    epoch,
                    hash: text_at(row, 3)?,
                    intent: optional_text_at(row, 4)?
                        .map(|intent| {
                            serde_json::from_str(&intent).map_err(|error| StorageError::Decode {
                                expected: "CRDT effect intent JSON",
                                index: 4,
                                got: error.to_string(),
                            })
                        })
                        .transpose()?,
                    status,
                    append_cursor: optional_text_at(row, 6)?,
                    payload: blob_at(row, 7)?,
                    created_time: int_at(row, 8)?,
                };
                validate_crdt_effect(&effect)?;
                Ok(effect)
            },
        )
    }

    pub fn crdt_effect_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        effect_id: &str,
    ) -> Result<Option<crate::types::CrdtEffectRecord>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.crdt_effect_read_unlocked(table, row_id, field, effect_id)
    }

    /// Read the immutable causal entries for one field in append order. This bounded repository
    /// API is intentionally separate from the current field-state implementation during slice 1.
    pub fn crdt_effect_page_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        limit: usize,
    ) -> Result<Vec<crate::types::CrdtEffectRecord>, StorageError> {
        Ok(self
            .crdt_effect_page_read_after(table, row_id, field, 0, None, limit)?
            .entries)
    }

    /// Read one bounded page of server-appended effects after an append cursor.
    pub fn crdt_effect_page_read_after(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        after: Option<&crate::types::CrdtEffectCursor>,
        limit: usize,
    ) -> Result<crate::types::CrdtEffectPage, StorageError> {
        if limit == 0 || limit > READ_CAP {
            return Err(StorageError::Unsatisfiable(format!(
                "CRDT effect page size {limit} outside 1..={READ_CAP}"
            )));
        }
        if epoch < 0 {
            return Err(StorageError::Unsatisfiable(
                "CRDT effect epoch cannot be negative".to_owned(),
            ));
        }
        let _guard = lock(&self.operation_lock);
        let manifest = self
            .crdt_manifest_read_unlocked(table, row_id, field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT effect page has no manifest".to_owned())
            })?;
        if manifest.epoch != epoch {
            return Err(StorageError::Unsatisfiable(
                "CRDT effect page epoch does not match its manifest".to_owned(),
            ));
        }
        let mut effects = Vec::with_capacity(limit.saturating_add(1));
        self.driver.run_rows(
            sql::crdt_state::read_crdt_effects(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(row_id.to_owned()),
                text_value(field.to_owned()),
                Value::from_i64(epoch),
                Value::from_i64(after.map_or(0, |cursor| cursor.created_time)),
                Value::from_i64(after.map_or(0, |cursor| cursor.created_time)),
                text_value(after.map_or_else(String::new, |cursor| cursor.effect_id.clone())),
                Value::from_i64(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX)),
            ],
            |row| {
                let kind = crate::types::CrdtFieldKind::parse_wire(&text_at(row, 2)?)
                    .ok_or_else(|| json_decode("CRDT effect kind"))?;
                let status = crate::types::CrdtEffectStatus::parse_wire(&text_at(row, 5)?)
                    .ok_or_else(|| json_decode("CRDT effect status"))?;
                let intent = optional_text_at(row, 4)?
                    .map(|intent| {
                        serde_json::from_str(&intent).map_err(|error| StorageError::Decode {
                            expected: "CRDT effect intent JSON",
                            index: 4,
                            got: error.to_string(),
                        })
                    })
                    .transpose()?;
                let effect = crate::types::CrdtEffectRecord {
                    effect_id: text_at(row, 0)?,
                    actor_id: optional_text_at(row, 1)?,
                    table: table.to_owned(),
                    row_id: row_id.to_owned(),
                    field: field.to_owned(),
                    kind,
                    epoch,
                    payload: blob_at(row, 7)?,
                    hash: text_at(row, 3)?,
                    intent,
                    status,
                    append_cursor: optional_text_at(row, 6)?,
                    created_time: int_at(row, 8)?,
                };
                validate_crdt_effect(&effect)?;
                if effect.kind != manifest.kind {
                    return Err(StorageError::Unsatisfiable(
                        "CRDT effect repository kind does not match its manifest".to_owned(),
                    ));
                }
                effects.push(effect);
                Ok(())
            },
        )?;
        let is_done = effects.len() <= limit;
        if !is_done {
            effects.pop();
        }
        let cursor = (!is_done).then(|| crate::types::CrdtEffectCursor {
            created_time: effects.last().map_or(0, |effect| effect.created_time),
            effect_id: effects
                .last()
                .map_or_else(String::new, |effect| effect.effect_id.clone()),
            cursor: effects
                .last()
                .and_then(|effect| effect.append_cursor.clone())
                .unwrap_or_default(),
        });
        Ok(crate::types::CrdtEffectPage {
            entries: effects,
            cursor,
            is_done,
        })
    }

    /// Export causal fields from their repository state without persisting an active projection.
    /// Optional operations are applied only to the fork so a revision captured inside a mutation
    /// observes that mutation's in-flight CRDT writes.
    pub fn crdt_materialize_read(
        &self,
        table: &str,
        row_id: &str,
        ops: &[CrdtOp],
    ) -> Result<Vec<crate::types::CrdtMaterialization>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let definition = self.def(table)?;
        let replica_id = self.crdt_fork_replica_unlocked()?;
        let mut values = Vec::with_capacity(definition.crdt_fields.len());
        for field in &definition.crdt_fields {
            let Some(doc) =
                self.crdt_forked_field_unlocked(table, row_id, field, ops, &replica_id)?
            else {
                continue;
            };
            let bytes = doc.checkpoint_bytes();
            values.push(crate::types::CrdtMaterialization {
                field: field.field.clone(),
                kind: field.kind,
                hash: hex(&Sha256::digest(&bytes)),
                bytes,
            });
        }
        Ok(values)
    }

    /// Materialize one CRDT field's projection as JSON without persisting anything. Optional
    /// operations are applied only to the fork, so a mutation that has staged but not committed a
    /// CRDT write reads the value that write will produce. Returns `None` when the field has
    /// neither repository state nor a pending operation.
    pub fn crdt_value_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        ops: &[CrdtOp],
    ) -> Result<Option<crate::types::CrdtProjectedValue>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let definition = self.def(table)?;
        let Some(definition) = definition
            .crdt_fields
            .iter()
            .find(|candidate| candidate.field == field)
        else {
            return Err(StorageError::Unsatisfiable(format!(
                "{table}.{field} is not a CRDT field"
            )));
        };
        let replica_id = self.crdt_fork_replica_unlocked()?;
        self.crdt_forked_field_unlocked(table, row_id, definition, ops, &replica_id)?
            .map(|doc| {
                crate::crdt::crdt_doc_value(&doc, definition.kind)
                    .map(crate::types::CrdtProjectedValue::from_json)
            })
            .transpose()
    }

    pub fn crdt_observation_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<Option<crate::types::CrdtObservation>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let definition = self.def(table)?;
        let Some(definition) = definition
            .crdt_fields
            .iter()
            .find(|candidate| candidate.field == field)
        else {
            return Err(StorageError::Unsatisfiable(format!(
                "{table}.{field} is not a CRDT field"
            )));
        };
        let manifest = self.crdt_manifest_read_unlocked(table, row_id, field)?;
        let replica_id = self.crdt_fork_replica_unlocked()?;
        self.crdt_forked_field_unlocked(table, row_id, definition, &[], &replica_id)?
            .map(|doc| {
                Ok(crate::types::CrdtObservation {
                    kind: definition.kind,
                    epoch: manifest.as_ref().map_or(0, |value| value.epoch),
                    version: manifest.as_ref().map_or(0, |value| value.version),
                    observation: doc.observation(definition.kind)?,
                })
            })
            .transpose()
    }

    pub fn crdt_change_page_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<crate::CrdtChangePage, StorageError> {
        validate_crdt_repository_key(table, row_id, field)?;
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.crdt_change_page_read_unlocked(table, row_id, field, limit, cursor)
        })
    }

    pub fn crdt_tokenized_change_page_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<crate::CrdtTokenizedChangePage, StorageError> {
        validate_crdt_repository_key(table, row_id, field)?;
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.crdt_tokenized_change_page_read_unlocked(table, row_id, field, limit, cursor)
        })
    }

    pub fn crdt_materialized_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        request: crate::CrdtMaterializedReadRequest,
    ) -> Result<Option<crate::CrdtMaterializedReadResult>, StorageError> {
        validate_crdt_repository_key(table, row_id, field)?;
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            let definition = self.def(table)?;
            let definition = definition
                .crdt_fields
                .iter()
                .find(|candidate| candidate.field == field)
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(format!("{table}.{field} is not a CRDT field"))
                })?;
            let Some(manifest) = self.crdt_manifest_read_unlocked(table, row_id, field)? else {
                return Ok(None);
            };
            if manifest.kind != definition.kind {
                return Err(StorageError::Unsatisfiable(
                    "CRDT field kind does not match its manifest".to_owned(),
                ));
            }
            let scope = self
                .crdt_lineage_scope_unlocked(table, row_id, field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(
                        "CRDT materialized read has no durable lineage".to_owned(),
                    )
                })?;
            if i64::try_from(scope.epoch).ok() != Some(manifest.epoch) {
                return Err(StorageError::Unsatisfiable(
                    "CRDT lineage epoch does not match its manifest".to_owned(),
                ));
            }
            let cursor_key = self.crdt_materialized_cursor_key_unlocked()?;
            let cache_key = crdt_hydrated_field_key(&manifest);
            if let Some(result) =
                lock(&self.hydrated_field_cache)
                    .get_mut(&cache_key)
                    .map(|cached| {
                        crate::crdt::CrdtMaterializedReader::new(
                            cached,
                            definition.kind,
                            scope,
                            manifest.version,
                            cursor_key,
                        )
                        .execute(request.clone())
                    })
            {
                return result.map(Some);
            }
            let (doc, bytes) = self.crdt_repository_hydrate_unlocked(&manifest)?;
            lock(&self.hydrated_field_cache).insert(cache_key, doc.fork(), bytes);
            crate::crdt::CrdtMaterializedReader::new(
                &doc,
                definition.kind,
                scope,
                manifest.version,
                cursor_key,
            )
            .execute(request)
            .map(Some)
        })
    }

    fn crdt_materialized_cursor_key_unlocked(&self) -> Result<[u8; 32], StorageError> {
        if let Some(bytes) = self.bootstrap_read_unlocked(CRDT_MATERIALIZED_CURSOR_KEY)? {
            return bytes.try_into().map_err(|_| {
                StorageError::IncompatibleStore(
                    "materialized CRDT cursor key has invalid width".to_owned(),
                )
            });
        }
        let mut key = [0; 32];
        key[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        key[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        self.write_bootstrap_unlocked(CRDT_MATERIALIZED_CURSOR_KEY, &key)?;
        Ok(key)
    }

    fn crdt_fork_replica_unlocked(&self) -> Result<String, StorageError> {
        if let Some(replica_id) = *lock(&self.replica_id) {
            return Ok(hex(&replica_id));
        }
        let bytes = self.read_replica_unlocked()?.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "durable replica identity is missing; the store was preserved".to_owned(),
            )
        })?;
        Ok(hex(&replica_id_from_bytes(&bytes)?))
    }

    /// Fork one CRDT field's repository doc and apply this row's pending operations to the fork.
    fn crdt_forked_field_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &crate::types::CrdtFieldDef,
        ops: &[CrdtOp],
        replica_id: &str,
    ) -> Result<Option<CrdtField>, StorageError> {
        let field_ops = ops.iter().filter(|op| {
            op.row.table == table && op.row.document_id == row_id && op.field == field.field
        });
        let manifest = self.crdt_manifest_read_unlocked(table, row_id, &field.field)?;
        if manifest
            .as_ref()
            .is_some_and(|manifest| manifest.kind != field.kind)
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT field kind does not match its manifest".to_owned(),
            ));
        }
        let doc = match manifest.as_ref() {
            Some(manifest) => {
                let cache_key = crdt_hydrated_field_key(manifest);
                lock(&self.hydrated_field_cache)
                    .get_mut(&cache_key)
                    .map_or_else(
                        || {
                            self.crdt_repository_hydrate_unlocked(manifest)
                                .map(|(doc, _)| doc)
                        },
                        |cached| Ok(cached.fork()),
                    )?
            }
            None => CrdtField::default(),
        };
        let mut doc = doc;
        let mut wrote = manifest.is_some();
        for op in field_ops {
            let intent = if !wrote && field.kind != crate::types::CrdtFieldKind::Doc {
                let seed = match &op.seed {
                    Some(seed) => Some(seed.clone()),
                    None => self.read_plain_field_value_unlocked(table, row_id, &field.field)?,
                };
                seed.map_or_else(
                    || crate::types::CrdtRepositoryIntentKind::Operation(op.operation.clone()),
                    |seed| crate::types::CrdtRepositoryIntentKind::SeededOperation {
                        operation: op.operation.clone(),
                        seed,
                    },
                )
            } else {
                crate::types::CrdtRepositoryIntentKind::Operation(op.operation.clone())
            };
            // The fork keeps the merged document, not the group bytes: nothing durable is written
            // here, so an intent that authored nothing still leaves a materializable fork.
            let _ = crate::crdt::apply_repository_intent(
                &mut doc,
                field.kind,
                replica_id,
                manifest.as_ref().map_or(0, |value| value.epoch) as u64,
                None,
                &intent,
            )?;
            wrote = true;
        }
        Ok(wrote.then_some(doc))
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_hydrated_cache_clear_for_testkit(&self) {
        lock(&self.hydrated_field_cache).clear();
    }

    #[doc(hidden)]
    pub fn replica_id(&self) -> Result<[u8; 16], StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_replica_id_unlocked()
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn replica_raw_read_for_testkit(&self) -> Result<Option<Vec<u8>>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.read_replica_unlocked()
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn replica_raw_write_for_testkit(&self, bytes: &[u8]) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let identity_key = self.identity_key.clone();
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::replication::write_replica(),
                vec![text_value(identity_key), Value::Blob(bytes.to_vec())],
            )
        })?;
        *lock(&self.replica_id) = None;
        Ok(())
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn replica_raw_delete_for_testkit(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let identity_key = self.identity_key.clone();
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::replication::clear_replicas(),
                vec![text_value(identity_key)],
            )
        })?;
        *lock(&self.replica_id) = None;
        Ok(())
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_hydrated_cache_len_for_testkit(&self) -> usize {
        lock(&self.hydrated_field_cache).len()
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_read_transaction_for_testkit(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| Ok(()))
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_read_metadata_for_testkit(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.crdt_fork_replica_unlocked()?;
            self.crdt_materialized_cursor_key_unlocked()?;
            Ok(())
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_forked_field_for_testkit(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<Option<CrdtField>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            let definition = self.def(table)?;
            let definition = definition
                .crdt_fields
                .iter()
                .find(|candidate| candidate.field == field)
                .ok_or_else(|| {
                    StorageError::Unsatisfiable(format!("{table}.{field} is not a CRDT field"))
                })?;
            let replica_id = self.crdt_fork_replica_unlocked()?;
            self.crdt_forked_field_unlocked(table, row_id, definition, &[], &replica_id)
        })
    }

    /// Hydrate one field from its repository-owned checkpoint and effect bytes.
    #[cfg(any(test, feature = "testkit"))]
    pub fn crdt_field_hydrate(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        max_effects: usize,
        max_bytes: usize,
    ) -> Result<Option<CrdtField>, StorageError> {
        if max_effects == 0 || max_effects > READ_CAP || max_bytes == 0 {
            return Err(StorageError::Unsatisfiable(
                "CRDT hydration bounds must be positive and within the repository page limit"
                    .to_owned(),
            ));
        }
        let Some(manifest) = self.crdt_manifest_read(table, row_id, field)? else {
            return Ok(None);
        };
        let cache_key = crate::crdt::HydratedFieldKey {
            table: table.to_owned(),
            row_id: row_id.to_owned(),
            field: field.to_owned(),
            version: manifest.version,
        };
        if let Some(doc) = lock(&self.hydrated_field_cache).get_mut(&cache_key) {
            return Ok(Some(doc.fork()));
        }
        let checkpoint = match &manifest.checkpoint {
            Some(reference) => {
                let checkpoint = self
                    .crdt_checkpoint_read(table, row_id, field, manifest.epoch)?
                    .ok_or_else(|| {
                        StorageError::Unsatisfiable(
                            "CRDT manifest references a missing checkpoint".to_owned(),
                        )
                    })?;
                if checkpoint.kind != manifest.kind
                    || checkpoint.hash != reference.hash
                    || checkpoint.through_cursor != reference.through_cursor
                {
                    return Err(StorageError::Unsatisfiable(
                        "CRDT checkpoint no longer matches its manifest reference".to_owned(),
                    ));
                }
                Some(checkpoint)
            }
            None => None,
        };
        let effects = self.crdt_effect_page_read_after(
            table,
            row_id,
            field,
            manifest.epoch,
            None,
            max_effects,
        )?;
        if !effects.is_done {
            return Err(StorageError::Unsatisfiable(
                "CRDT hydration exceeds its effect bound".to_owned(),
            ));
        }
        let hydration_effects = crdt_hydration_effects(checkpoint.as_ref(), effects.entries)?;
        let bytes = checkpoint.as_ref().map_or(0, |value| value.bytes.len())
            + hydration_effects
                .iter()
                .map(|effect| effect.payload.len())
                .sum::<usize>();
        let doc = crate::crdt::hydrate_field(
            &manifest,
            checkpoint.as_ref(),
            &hydration_effects,
            max_effects,
            max_bytes,
        )?;
        lock(&self.hydrated_field_cache).insert(cache_key, doc.fork(), bytes);
        Ok(Some(doc))
    }

    fn crdt_writer_state_read_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<Option<CrdtWriterState>, StorageError> {
        self.bootstrap_read_unlocked(&crdt_writer_key(
            &self.identity_key.clone(),
            table,
            row_id,
            field,
            epoch,
        ))?
        .map(|encoded| decode_crdt_writer_record(&encoded))
        .transpose()
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_writer_record_read_for_testkit(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<Option<(Vec<u8>, String)>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.bootstrap_read_unlocked(&crdt_writer_key(
            &self.identity_key.clone(),
            table,
            row_id,
            field,
            epoch,
        ))?
        .map(|encoded| {
            decode_crdt_writer_record(&encoded)?;
            let checksum =
                u32::from_be_bytes(encoded[CRDT_WRITER_RECORD_BYTES..].try_into().map_err(
                    |_| StorageError::Unsatisfiable("CRDT writer state is corrupt".to_owned()),
                )?);
            Ok((
                encoded[..CRDT_WRITER_RECORD_BYTES].to_vec(),
                format!("{checksum:08x}"),
            ))
        })
        .transpose()
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_writer_record_write_for_testkit(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        actor: [u8; 16],
        next_counter: Option<u64>,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.crdt_writer_state_write_unlocked(
                table,
                row_id,
                field,
                epoch,
                &CrdtWriterState {
                    actor,
                    next_counter,
                },
            )
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_writer_record_raw_read_for_testkit(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.bootstrap_read_unlocked(&crdt_writer_key(
            &self.identity_key.clone(),
            table,
            row_id,
            field,
            epoch,
        ))
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_writer_record_raw_write_for_testkit(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        encoded: &[u8],
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(
                &crdt_writer_key(&self.identity_key.clone(), table, row_id, field, epoch),
                encoded,
            )
        })
    }

    fn crdt_writer_state_write_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
        state: &CrdtWriterState,
    ) -> Result<(), StorageError> {
        let encoded = encode_crdt_writer_record(state);
        self.write_bootstrap_unlocked(
            &crdt_writer_key(&self.identity_key.clone(), table, row_id, field, epoch),
            &encoded,
        )
    }

    fn crdt_writer_rotate_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<(), StorageError> {
        self.crdt_writer_state_write_unlocked(
            table,
            row_id,
            field,
            epoch,
            &CrdtWriterState {
                actor: create_crdt_actor()?,
                next_counter: Some(0),
            },
        )
    }

    fn crdt_writer_reserve_unlocked(
        &self,
        request: &crate::types::CrdtRepositoryIntent,
    ) -> Result<CrdtWriterReservation, StorageError> {
        self.crdt_writer_reserve_field_unlocked(
            &request.table,
            &request.row_id,
            &request.field,
            request.kind,
        )
    }

    fn crdt_writer_reserve_field_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        kind: crate::types::CrdtFieldKind,
    ) -> Result<CrdtWriterReservation, StorageError> {
        self.transaction_unlocked(|| {
            self.crdt_writer_reserve_field_in_transaction_unlocked(table, row_id, field, kind)
        })
    }

    fn crdt_writer_reserve_field_in_transaction_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        kind: crate::types::CrdtFieldKind,
    ) -> Result<CrdtWriterReservation, StorageError> {
        let manifest = self.ensure_crdt_manifest_for_unlocked(table, row_id, field, kind)?;
        let mut state =
            match self.crdt_writer_state_read_unlocked(table, row_id, field, manifest.epoch)? {
                Some(state) => state,
                None => CrdtWriterState {
                    actor: create_crdt_actor()?,
                    next_counter: Some(0),
                },
            };
        let counter = state.next_counter.ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT actor counter exhausted".to_owned())
        })?;
        state.next_counter = counter.checked_add(1);
        self.crdt_writer_state_write_unlocked(table, row_id, field, manifest.epoch, &state)?;
        Ok(CrdtWriterReservation {
            actor_id: hex(&state.actor),
            counter,
            epoch: manifest.epoch,
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    fn crdt_publish_fault_inject_unlocked() {
        if FAIL_NEXT_CRDT_PUBLISH.replace(false) {
            crate::driver::fail_next_commit();
        }
    }

    #[cfg(not(any(test, feature = "testkit")))]
    fn crdt_publish_fault_inject_unlocked() {}

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_group_begin(
        &self,
        request: CrdtGroupRequest,
    ) -> Result<CrdtGroupDraft, StorageError> {
        self.validate_crdt_group_request(&request)?;
        let _guard = lock(&self.operation_lock);
        self.crdt_group_begin_unlocked(request)
    }

    #[cfg(any(test, feature = "testkit"))]
    fn validate_crdt_group_request(&self, request: &CrdtGroupRequest) -> Result<(), StorageError> {
        validate_crdt_repository_key(&request.table, &request.row_id, &request.field)?;
        if request.effect_id.is_empty()
            || crate::crdt::actor_id_bytes(&request.actor_id).is_none()
            || request.actor_id == crate::crdt::SEED_ACTOR_ID
            || request.created_time < 0
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT group request metadata is invalid".to_owned(),
            ));
        }
        let definition = self.def(&request.table)?;
        if definition
            .crdt_fields
            .iter()
            .find(|field| field.field == request.field)
            .is_none_or(|field| field.kind != request.kind)
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT group request does not match the field schema".to_owned(),
            ));
        }
        Ok(())
    }

    #[cfg(any(test, feature = "testkit"))]
    fn crdt_group_begin_unlocked(
        &self,
        request: CrdtGroupRequest,
    ) -> Result<CrdtGroupDraft, StorageError> {
        let field = CrdtAuthorField {
            table: request.table,
            row_id: request.row_id,
            field: request.field,
            kind: request.kind,
        };
        let publication = CrdtGroupPublication {
            effect_id: request.effect_id,
            actor_id: request.actor_id,
            created_time: request.created_time,
        };
        let mut draft = self.crdt_field_author_open_unlocked(field)?;
        draft
            .authority
            .as_mut()
            .expect("field author open retains store authority")
            .publication = Some(publication);
        Ok(draft)
    }

    fn crdt_field_author_open_unlocked(
        &self,
        field: CrdtAuthorField,
    ) -> Result<CrdtGroupDraft, StorageError> {
        let reservation = self.crdt_writer_reserve_field_unlocked(
            &field.table,
            &field.row_id,
            &field.field,
            field.kind,
        )?;
        self.crdt_field_author_open_reserved_unlocked(field, &reservation, true)
    }

    fn crdt_field_author_open_reserved_unlocked(
        &self,
        field: CrdtAuthorField,
        reservation: &CrdtWriterReservation,
        retain_capsule: bool,
    ) -> Result<CrdtGroupDraft, StorageError> {
        let manifest = self
            .crdt_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT group reservation has no manifest".to_owned())
            })?;
        if manifest.epoch != reservation.epoch {
            return Err(StorageError::Unsatisfiable(
                "CRDT writer reservation epoch changed before authoring".to_owned(),
            ));
        }
        let (doc, _) = self.crdt_repository_hydrate_unlocked(&manifest)?;
        let observation = doc.author_observation(field.kind)?;
        let view = if retain_capsule {
            merge::GroupAuthorView::from_observation(crdt_root_kind(field.kind), &observation)
        } else {
            merge::GroupAuthorView::from_execution_observation(
                crdt_root_kind(field.kind),
                &observation,
            )
        }
        .map_err(StorageError::from)?;
        let actor = crate::crdt::actor_id_bytes(&reservation.actor_id).ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT writer reservation actor is invalid".to_owned())
        })?;
        let author = merge::GroupAuthor::new(
            merge::GroupHeader {
                actor,
                counter: reservation.counter,
                epoch: doc.authoring_epoch(u64::try_from(reservation.epoch).map_err(|_| {
                    StorageError::Unsatisfiable("CRDT manifest epoch is invalid".to_owned())
                })?)?,
                context_root: doc.author_context_root(field.kind),
            },
            view,
        )
        .map_err(StorageError::from)?;
        Ok(CrdtGroupDraft {
            authority: Some(CrdtDraftAuthority {
                field,
                #[cfg(any(test, feature = "testkit"))]
                publication: None,
                epoch: reservation.epoch,
                store_instance: self.instance,
                generation: self.driver.generation(),
            }),
            author,
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn crdt_group_publish(
        &self,
        draft: CrdtGroupDraft,
    ) -> Result<CrdtPublishedGroup, StorageError> {
        let CrdtGroupDraft { authority, author } = draft;
        let CrdtDraftAuthority {
            field,
            publication,
            epoch,
            store_instance,
            generation,
        } = authority.ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT draft capsule has no store authority".to_owned())
        })?;
        let publication = publication.ok_or_else(|| {
            StorageError::Unsatisfiable(
                "encoded CRDT author drafts cannot publish outside a mutation".to_owned(),
            )
        })?;
        let authored = author.finish().map_err(StorageError::from)?;
        let frame = authored.frame().to_vec();
        let group_id = authored.group_id;
        #[cfg(any(test, feature = "testkit"))]
        let operation_ids = authored.operation_ids;
        let _guard = lock(&self.operation_lock);
        Self::crdt_publish_fault_inject_unlocked();
        let (manifest, doc, bytes) = self.transaction_unlocked(|| {
            if store_instance != self.instance || generation != self.driver.generation() {
                return Err(StorageError::Unsatisfiable(
                    "CRDT group draft belongs to another store generation".to_owned(),
                ));
            }
            let manifest = self
                .crdt_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("CRDT group publication has no manifest".to_owned())
                })?;
            if manifest.kind != field.kind || manifest.epoch != epoch {
                return Err(StorageError::Unsatisfiable(
                    "CRDT group publication no longer matches its field epoch".to_owned(),
                ));
            }
            let cache_key = crdt_hydrated_field_key(&manifest);
            let (mut doc, prior_bytes) = lock(&self.hydrated_field_cache)
                .get_mut_with_bytes(&cache_key)
                .map_or_else(
                    || self.crdt_repository_hydrate_unlocked(&manifest),
                    |(cached, bytes)| Ok((cached.fork(), bytes)),
                )?;
            let before = doc.fork();
            doc.admit(&frame)?;
            let effect = crate::types::CrdtEffectRecord {
                effect_id: publication.effect_id.clone(),
                actor_id: Some(publication.actor_id.clone()),
                table: field.table.clone(),
                row_id: field.row_id.clone(),
                field: field.field.clone(),
                kind: field.kind,
                epoch,
                payload: frame.clone(),
                hash: hex(&Sha256::digest(&frame)),
                intent: Some(serde_json::json!({ "op": "group" })),
                status: crate::types::CrdtEffectStatus::Pending,
                append_cursor: None,
                created_time: publication.created_time,
            };
            self.crdt_effect_append_unlocked(&effect)?;
            let mut next_manifest = manifest;
            next_manifest.version = next_manifest.version.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT manifest version overflow".to_owned())
            })?;
            next_manifest.frontier = doc.frontier();
            self.crdt_manifest_write_unlocked(&next_manifest)?;
            let change = crate::crdt::CrdtChangeVersion::derive(
                &before,
                &doc,
                field.kind,
                next_manifest.epoch,
                next_manifest.version,
                crate::crdt::update_change_origin(&frame, merge::change::OriginSource::Authoring)?,
            )?;
            self.crdt_change_version_write_unlocked(
                &field.table,
                &field.row_id,
                &field.field,
                field.kind,
                &change,
            )?;
            Ok((next_manifest, doc, prior_bytes.saturating_add(frame.len())))
        })?;
        lock(&self.hydrated_field_cache).insert(crdt_hydrated_field_key(&manifest), doc, bytes);
        Ok(CrdtPublishedGroup {
            group_id,
            #[cfg(any(test, feature = "testkit"))]
            operation_ids,
        })
    }

    pub fn crdt_field_author_open(
        &self,
        request: crate::crdt::CrdtFieldAuthorRequest,
    ) -> Result<crate::crdt::CrdtFieldDraft, StorageError> {
        let field = self.crdt_author_field(request)?;
        let _guard = lock(&self.operation_lock);
        let scope = self.transaction_unlocked(|| {
            self.crdt_lineage_ensure_unlocked(&field.table, &field.row_id, &field.field)
        })?;
        let inner = self.crdt_field_author_open_unlocked(field)?;
        if i64::try_from(scope.epoch).ok()
            != inner.authority.as_ref().map(|authority| authority.epoch)
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT field lineage epoch changed during reservation".to_owned(),
            ));
        }
        crate::crdt::CrdtFieldDraft::new(scope, inner)
    }

    pub fn crdt_field_has_pending(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<bool, StorageError> {
        let Some(manifest) = self.crdt_manifest_read(table, row_id, field)? else {
            return Ok(false);
        };
        self.crdt_repository_has_pending_unlocked(&manifest)
    }

    pub fn crdt_field_author_execute(
        &self,
        request: crate::crdt::CrdtFieldAuthorRequest,
        plan: crate::crdt::CrdtAuthorPlan,
    ) -> Result<crate::crdt::CrdtAuthorExecution, StorageError> {
        let field = self.crdt_author_field(request)?;
        let _guard = lock(&self.operation_lock);
        let (result, encoded) = self.transaction_unlocked(|| {
            let scope =
                self.crdt_lineage_ensure_unlocked(&field.table, &field.row_id, &field.field)?;
            let reservation = self.crdt_writer_reserve_field_in_transaction_unlocked(
                &field.table,
                &field.row_id,
                &field.field,
                field.kind,
            )?;
            let inner =
                self.crdt_field_author_open_reserved_unlocked(field, &reservation, false)?;
            if i64::try_from(scope.epoch).ok()
                != inner.authority.as_ref().map(|authority| authority.epoch)
            {
                return Err(StorageError::Unsatisfiable(
                    "CRDT field lineage epoch changed during reservation".to_owned(),
                ));
            }
            let mut draft = crate::crdt::CrdtFieldDraft::for_execution(scope, inner);
            let result = draft.execute_plan(plan)?;
            let (scope, inner) = draft.into_parts();
            let CrdtGroupDraft {
                authority, author, ..
            } = inner;
            let CrdtDraftAuthority {
                field,
                epoch,
                store_instance,
                generation,
                ..
            } = authority.ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT draft capsule has no store authority".to_owned())
            })?;
            if store_instance != self.instance || generation != self.driver.generation() {
                return Err(StorageError::Unsatisfiable(
                    "CRDT group draft belongs to another store generation".to_owned(),
                ));
            }
            let manifest = self
                .crdt_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("CRDT group encoding has no manifest".to_owned())
                })?;
            if manifest.kind != field.kind || manifest.epoch != epoch {
                return Err(StorageError::Unsatisfiable(
                    "CRDT group encoding no longer matches its field epoch".to_owned(),
                ));
            }
            let authored = author.finish().map_err(StorageError::from)?;
            let encoded = crate::crdt::CrdtEncodedGroup::new(
                crate::crdt::group_token(scope, &authored.group_id)?,
                authored.frame().to_vec(),
            );
            Ok((result, encoded))
        })?;
        let group_id = encoded.group_id.clone();
        let update = encoded.into_update();
        Ok(crate::crdt::CrdtAuthorExecution {
            group_id,
            result,
            update,
        })
    }

    fn crdt_author_field(
        &self,
        request: crate::crdt::CrdtFieldAuthorRequest,
    ) -> Result<CrdtAuthorField, StorageError> {
        let field = CrdtAuthorField {
            table: request.table,
            row_id: request.row_id,
            field: request.field,
            kind: request.kind,
        };
        validate_crdt_repository_key(&field.table, &field.row_id, &field.field)?;
        let definition = self.def(&field.table)?;
        if definition
            .crdt_fields
            .iter()
            .find(|candidate| candidate.field == field.field)
            .is_none_or(|candidate| candidate.kind != field.kind)
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT field author does not match the field schema".to_owned(),
            ));
        }
        Ok(field)
    }

    pub fn crdt_field_visibility_encode(
        &self,
        request: crate::crdt::CrdtFieldAuthorRequest,
        target_group: &crate::crdt::CrdtToken,
        visible: bool,
    ) -> Result<crate::crdt::CrdtVisibilityGroup, StorageError> {
        let field = self.crdt_author_field(request)?;
        let _guard = lock(&self.operation_lock);
        let scope = self.transaction_unlocked(|| {
            self.crdt_lineage_ensure_unlocked(&field.table, &field.row_id, &field.field)
        })?;
        let reservation = self.crdt_writer_reserve_field_unlocked(
            &field.table,
            &field.row_id,
            &field.field,
            field.kind,
        )?;
        let manifest = self
            .crdt_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable(
                    "CRDT visibility reservation has no manifest".to_owned(),
                )
            })?;
        if manifest.epoch != reservation.epoch
            || i64::try_from(scope.epoch).ok() != Some(manifest.epoch)
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT visibility reservation no longer matches its field epoch".to_owned(),
            ));
        }
        if merge::token::group_token_key(&target_group.bytes) != target_group.key {
            return Err(StorageError::Unsatisfiable(
                "CRDT visibility target token is forged".to_owned(),
            ));
        }
        let decoded = merge::token::decode_group_token(&target_group.bytes)
            .map_err(StorageError::Unsatisfiable)?;
        if decoded.field_lineage_key != scope.lineage_key || decoded.epoch != scope.epoch {
            return Err(StorageError::Unsatisfiable(
                "CRDT visibility target belongs to another field scope".to_owned(),
            ));
        }
        let target = decoded.group_id().map_err(StorageError::Unsatisfiable)?;
        let (doc, _) = self.crdt_repository_hydrate_unlocked(&manifest)?;
        doc.with_materialized_engine(field.kind, |engine| {
            if engine.contains_ordinary_group(&target) {
                Ok(())
            } else {
                Err(StorageError::Unsatisfiable(
                    "CRDT visibility target is not a prior ordinary group".to_owned(),
                ))
            }
        })?;
        let actor = crate::crdt::actor_id_bytes(&reservation.actor_id).ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT writer reservation actor is invalid".to_owned())
        })?;
        let authored = merge::author_visibility_group(
            merge::GroupHeader {
                actor,
                counter: reservation.counter,
                epoch: doc.authoring_epoch(scope.epoch)?,
                context_root: doc.author_context_root(field.kind),
            },
            &target,
            visible,
        )
        .map_err(StorageError::from)?;
        doc.validate_group(field.kind, authored.frame())?;
        let operation_id = authored.operation_ids.first().ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT visibility group is empty".to_owned())
        })?;
        Ok(crate::crdt::CrdtVisibilityGroup::new(
            crate::crdt::group_token(scope, &authored.group_id)?,
            crate::crdt::operation_token(scope, operation_id)?,
            authored.frame().to_vec(),
        ))
    }

    pub fn crdt_field_author_encode(
        &self,
        draft: crate::crdt::CrdtFieldDraft,
    ) -> Result<crate::crdt::CrdtEncodedGroup, StorageError> {
        let (scope, inner) = draft.into_parts();
        let CrdtGroupDraft { authority, author } = inner;
        let CrdtDraftAuthority {
            field,
            epoch,
            store_instance,
            generation,
            ..
        } = authority.ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT draft capsule has no store authority".to_owned())
        })?;
        let authored = author.finish().map_err(StorageError::from)?;
        let _guard = lock(&self.operation_lock);
        if store_instance != self.instance || generation != self.driver.generation() {
            return Err(StorageError::Unsatisfiable(
                "CRDT group draft belongs to another store generation".to_owned(),
            ));
        }
        let manifest = self
            .crdt_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT group encoding has no manifest".to_owned())
            })?;
        if manifest.kind != field.kind || manifest.epoch != epoch {
            return Err(StorageError::Unsatisfiable(
                "CRDT group encoding no longer matches its field epoch".to_owned(),
            ));
        }
        Ok(crate::crdt::CrdtEncodedGroup::new(
            crate::crdt::group_token(scope, &authored.group_id)?,
            authored.frame().to_vec(),
        ))
    }

    pub fn crdt_field_author_validate(
        &self,
        draft: crate::crdt::CrdtFieldDraft,
        encoded: crate::crdt::CrdtEncodedGroup,
    ) -> Result<crate::crdt::CrdtEncodedGroup, StorageError> {
        let (scope, inner) = draft.into_parts();
        let CrdtGroupDraft { authority, author } = inner;
        let CrdtDraftAuthority {
            field,
            epoch,
            store_instance,
            generation,
            ..
        } = authority.ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT draft capsule has no store authority".to_owned())
        })?;
        let (group_token, frame) = encoded.into_parts();
        if merge::token::group_token_key(&group_token.bytes) != group_token.key {
            return Err(StorageError::Unsatisfiable(
                "CRDT encoded group token is forged".to_owned(),
            ));
        }
        let token = merge::token::decode_group_token(&group_token.bytes)
            .map_err(|error| StorageError::Unsatisfiable(error.clone()))?;
        let expected_group_token = crate::crdt::group_token(scope, author.group_id())?;
        if group_token != expected_group_token
            || token.field_lineage_key != scope.lineage_key
            || token.epoch != scope.epoch
        {
            return Err(StorageError::Unsatisfiable(
                "CRDT encoded group does not match its reserved scope".to_owned(),
            ));
        }
        let authored = author.validate_frame(&frame).map_err(StorageError::from)?;
        let _guard = lock(&self.operation_lock);
        if store_instance != self.instance || generation != self.driver.generation() {
            return Err(StorageError::Unsatisfiable(
                "CRDT group draft belongs to another store generation".to_owned(),
            ));
        }
        let manifest = self
            .crdt_manifest_read_unlocked(&field.table, &field.row_id, &field.field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT group validation has no manifest".to_owned())
            })?;
        if manifest.kind != field.kind || manifest.epoch != epoch {
            return Err(StorageError::Unsatisfiable(
                "CRDT group validation no longer matches its field epoch".to_owned(),
            ));
        }
        Ok(crate::crdt::CrdtEncodedGroup::new(
            crate::crdt::group_token(scope, &authored.group_id)?,
            authored.frame().to_vec(),
        ))
    }

    /// Apply exactly one canonical intent through the immutable repository.
    ///
    /// The effect is `None` when the intent authored no operations. The manifest is still written,
    /// because the field is collaborative from that point on; there is simply no group to record.
    pub fn crdt_repository_intent_apply(
        &self,
        request: &crate::types::CrdtRepositoryIntent,
    ) -> Result<Option<crate::types::CrdtEffectRecord>, StorageError> {
        validate_crdt_repository_intent(request)?;
        let _guard = lock(&self.operation_lock);
        let reservation = crdt_intent_needs_writer(&request.intent)
            .then(|| self.crdt_writer_reserve_unlocked(request))
            .transpose()?;
        Self::crdt_publish_fault_inject_unlocked();
        let (effect, manifest, doc, bytes) = self.transaction_unlocked(|| {
            self.crdt_repository_intent_apply_unlocked(request, reservation.as_ref())
        })?;
        lock(&self.hydrated_field_cache).insert(crdt_hydrated_field_key(&manifest), doc, bytes);
        Ok(effect)
    }

    fn crdt_repository_intent_apply_unlocked(
        &self,
        request: &crate::types::CrdtRepositoryIntent,
        reservation: Option<&CrdtWriterReservation>,
    ) -> Result<
        (
            Option<crate::types::CrdtEffectRecord>,
            crate::types::CrdtFieldManifest,
            CrdtField,
            usize,
        ),
        StorageError,
    > {
        validate_crdt_repository_intent(request)?;
        let manifest = self.ensure_crdt_manifest_unlocked(request)?;
        if reservation.is_some_and(|reservation| reservation.epoch != manifest.epoch) {
            return Err(StorageError::Unsatisfiable(
                "CRDT writer reservation epoch changed before publication".to_owned(),
            ));
        }
        let change_baseline_active = self.crdt_change_baseline_active_unlocked(
            &request.table,
            &request.row_id,
            &request.field,
        )?;
        let cache_key = crdt_hydrated_field_key(&manifest);
        let (doc, prior_bytes) = lock(&self.hydrated_field_cache)
            .remove(&cache_key)
            .map_or_else(|| self.crdt_repository_hydrate_unlocked(&manifest), Ok)?;
        let before = change_baseline_active.then(|| doc.fork());
        let author_actor_id =
            reservation.map_or(request.actor_id.as_str(), |value| value.actor_id.as_str());
        let effect_actor_id = match &request.intent {
            crate::types::CrdtRepositoryIntentKind::Operation(
                crate::types::CrdtOperation::MergeApply { update },
            ) => crate::crdt::update_actor(update)?,
            _ => request.actor_id.clone(),
        };
        let mut doc = doc;
        let payload = crate::crdt::apply_repository_intent(
            &mut doc,
            request.kind,
            author_actor_id,
            u64::try_from(manifest.epoch).map_err(|_| {
                StorageError::Unsatisfiable("CRDT manifest epoch is invalid".to_owned())
            })?,
            reservation.map(|value| value.counter),
            &request.intent,
        )?;
        // Nothing was authored, so there is no effect and the manifest describes the same state it
        // did before. Advancing its version would invalidate every hydration cached against it and
        // claim a transition that did not happen.
        let Some(payload) = payload else {
            return Ok((None, manifest, doc, prior_bytes));
        };
        if payload.is_empty() {
            return Err(StorageError::Unsatisfiable(
                "CRDT repository intent produced an empty update".to_owned(),
            ));
        }
        let effect = crate::types::CrdtEffectRecord {
            effect_id: request.effect_id.clone(),
            actor_id: Some(effect_actor_id),
            table: request.table.clone(),
            row_id: request.row_id.clone(),
            field: request.field.clone(),
            kind: request.kind,
            epoch: manifest.epoch,
            hash: hex(&Sha256::digest(&payload)),
            payload,
            intent: Some(crdt_repository_intent_json(&request.intent)?),
            status: crate::types::CrdtEffectStatus::Pending,
            append_cursor: None,
            created_time: request.created_time,
        };
        self.crdt_effect_append_unlocked(&effect)?;
        let mut next_manifest = manifest;
        next_manifest.version = next_manifest.version.checked_add(1).ok_or_else(|| {
            StorageError::Unsatisfiable("CRDT manifest version overflow".to_owned())
        })?;
        next_manifest.frontier = doc.frontier();
        self.crdt_manifest_write_unlocked(&next_manifest)?;
        let change = before.map_or_else(
            || crate::crdt::CrdtChangeVersion::deferred(next_manifest.epoch, next_manifest.version),
            |before| {
                crate::crdt::CrdtChangeVersion::derive(
                    &before,
                    &doc,
                    request.kind,
                    next_manifest.epoch,
                    next_manifest.version,
                    crate::crdt::update_change_origin(
                        &effect.payload,
                        merge::change::OriginSource::Authoring,
                    )?,
                )
            },
        )?;
        self.crdt_change_version_write_unlocked(
            &request.table,
            &request.row_id,
            &request.field,
            request.kind,
            &change,
        )?;
        let bytes = prior_bytes.saturating_add(effect.payload.len());
        Ok((Some(effect), next_manifest, doc, bytes))
    }

    fn ensure_crdt_manifest_unlocked(
        &self,
        request: &crate::types::CrdtRepositoryIntent,
    ) -> Result<crate::types::CrdtFieldManifest, StorageError> {
        self.ensure_crdt_manifest_for_unlocked(
            &request.table,
            &request.row_id,
            &request.field,
            request.kind,
        )
    }

    fn ensure_crdt_manifest_for_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        kind: crate::types::CrdtFieldKind,
    ) -> Result<crate::types::CrdtFieldManifest, StorageError> {
        if let Some(manifest) = self.crdt_manifest_read_unlocked(table, row_id, field)? {
            if manifest.kind != kind {
                return Err(StorageError::Unsatisfiable(
                    "CRDT repository request kind does not match its manifest".to_owned(),
                ));
            }
            Ok(manifest)
        } else {
            let manifest = crate::types::CrdtFieldManifest {
                table: table.to_owned(),
                row_id: row_id.to_owned(),
                field: field.to_owned(),
                kind,
                epoch: self
                    .crdt_lineage_epoch_unlocked(table, row_id, field)?
                    .unwrap_or(0),
                version: 1,
                frontier: Vec::new(),
                accepted_frontier: Vec::new(),
                accepted_cursor: None,
                checkpoint: None,
            };
            self.crdt_manifest_write_unlocked(&manifest)?;
            Ok(manifest)
        }
    }

    fn crdt_repository_hydrate_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<(CrdtField, usize), StorageError> {
        self.crdt_repository_hydrate_filtered_unlocked(manifest, true)
    }

    fn crdt_repository_hydrate_accepted_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<(CrdtField, usize), StorageError> {
        self.crdt_repository_hydrate_filtered_unlocked(manifest, false)
    }

    fn crdt_repository_hydrate_filtered_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
        include_pending: bool,
    ) -> Result<(CrdtField, usize), StorageError> {
        let checkpoint = match &manifest.checkpoint {
            Some(reference) => {
                let checkpoint = self
                    .crdt_checkpoint_read_unlocked(
                        &manifest.table,
                        &manifest.row_id,
                        &manifest.field,
                        manifest.epoch,
                    )?
                    .ok_or_else(|| {
                        StorageError::Unsatisfiable(
                            "CRDT manifest references a missing checkpoint".to_owned(),
                        )
                    })?;
                if checkpoint.kind != manifest.kind
                    || checkpoint.hash != reference.hash
                    || checkpoint.through_cursor != reference.through_cursor
                {
                    return Err(StorageError::Unsatisfiable(
                        "CRDT checkpoint no longer matches its manifest reference".to_owned(),
                    ));
                }
                Some(checkpoint)
            }
            None => None,
        };
        let mut effects = Vec::new();
        self.driver.run_rows(
            sql::crdt_state::read_crdt_effects(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(manifest.table.clone()),
                text_value(manifest.row_id.clone()),
                text_value(manifest.field.clone()),
                Value::from_i64(manifest.epoch),
                Value::from_i64(i64::MIN),
                Value::from_i64(i64::MIN),
                text_value(String::new()),
                Value::from_i64(i64::try_from(READ_CAP.saturating_add(1)).unwrap_or(i64::MAX)),
            ],
            |row| {
                let kind = crate::types::CrdtFieldKind::parse_wire(&text_at(row, 2)?)
                    .ok_or_else(|| json_decode("CRDT effect kind"))?;
                let status = crate::types::CrdtEffectStatus::parse_wire(&text_at(row, 5)?)
                    .ok_or_else(|| json_decode("CRDT effect status"))?;
                let effect = crate::types::CrdtEffectRecord {
                    effect_id: text_at(row, 0)?,
                    actor_id: optional_text_at(row, 1)?,
                    table: manifest.table.clone(),
                    row_id: manifest.row_id.clone(),
                    field: manifest.field.clone(),
                    kind,
                    epoch: manifest.epoch,
                    hash: text_at(row, 3)?,
                    intent: optional_text_at(row, 4)?
                        .map(|intent| {
                            serde_json::from_str(&intent).map_err(|error| StorageError::Decode {
                                expected: "CRDT effect intent JSON",
                                index: 4,
                                got: error.to_string(),
                            })
                        })
                        .transpose()?,
                    status,
                    append_cursor: optional_text_at(row, 6)?,
                    payload: blob_at(row, 7)?,
                    created_time: int_at(row, 8)?,
                };
                validate_crdt_effect(&effect)?;
                effects.push(effect);
                Ok(())
            },
        )?;
        if effects.len() > READ_CAP {
            return Err(StorageError::Unsatisfiable(
                "CRDT repository hydration exceeds its effect bound".to_owned(),
            ));
        }
        if !include_pending {
            effects.retain(|effect| effect.status == crate::types::CrdtEffectStatus::Applied);
        }
        let bytes = checkpoint.as_ref().map_or(0, |value| value.bytes.len())
            + effects
                .iter()
                .map(|effect| effect.payload.len())
                .sum::<usize>();
        let effects = crdt_hydration_effects(checkpoint.as_ref(), effects)?;
        let doc = crate::crdt::hydrate_field(
            manifest,
            checkpoint.as_ref(),
            &effects,
            READ_CAP,
            REPOSITORY_HYDRATE_MAX_BYTES,
        )?;
        Ok((doc, bytes))
    }

    pub fn remote_doc_read(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        validate_ident(table)?;
        let _guard = lock(&self.operation_lock);
        self.remote_doc_read_unlocked(table, local_document_id)
    }

    /// Point-read one durable projection by the server id the deployment discloses. Acceptance of a
    /// delivered pull change is a statement about what this store currently holds, never about the
    /// last wire message a driver saw, so the decision must resolve through this read.
    pub fn remote_projection_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        validate_ident(table)?;
        let _guard = lock(&self.operation_lock);
        self.remote_projection_read_unlocked(table, server_document_id)
    }

    fn remote_settle_rejected_dirty_unlocked(
        &self,
        table: &str,
        local_id: &str,
        server_rev_id: Option<&str>,
        retain: bool,
        expected_commit_seq: i64,
        now_ms: i64,
    ) -> Result<(Option<crate::types::RetainedRevision>, Option<CommitResult>), StorageError> {
        validate_ident(table)?;
        if self
            .read_dirty_head_unlocked(table, local_id)?
            .is_some_and(|head| head.updated_commit_seq != expected_commit_seq)
        {
            return Ok((None, None));
        }
        let Some(dirty) = self.read_pending_local_edit_unlocked(table, local_id)? else {
            return Ok((None, None));
        };
        let projection = self.remote_doc_read_unlocked(table, local_id)?;
        let accepted_row = projection
            .as_ref()
            .and_then(|state| state.server_row.clone());
        let current_root_id = projection
            .as_ref()
            .and_then(|state| state.current_root_id.clone());
        let base_root_id = dirty.base_root_id.or_else(|| current_root_id.clone());
        let base_node_id = dirty.base_node_id;
        let reroot = if retain {
            self.materialize_dirty_head_for_row_unlocked(table, local_id)?;
            self.archive_current_rev_unlocked(
                table,
                local_id,
                ArchiveServerIds {
                    server_rev_id: server_rev_id.map(str::to_owned),
                    server_root_id: None,
                    server_node_id: None,
                    base_root_id: base_root_id.clone(),
                    base_node_id: base_node_id.clone(),
                },
                now_ms,
            )?
            .map(|archived_rev_id| crate::types::RetainedRevision {
                table: table.to_owned(),
                local_document_id: local_id.to_owned(),
                archived_rev_id,
                server_rev_id: server_rev_id.map(str::to_owned),
            })
        } else {
            None
        };
        let batch = match accepted_row.as_ref() {
            Some(row) => WriteBatch {
                doc_writes: vec![remote_doc_encode(
                    self.def(table)?.as_ref(),
                    local_id,
                    row,
                    now_ms,
                )?],
                ..WriteBatch::default()
            },
            None => WriteBatch {
                deletes: vec![DeleteIn {
                    table: table.to_owned(),
                    id: local_id.to_owned(),
                }],
                ..WriteBatch::default()
            },
        };
        let restored = self.commit_unlocked(
            &batch,
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )?;
        if accepted_row.is_some() {
            self.clear_current_rev_unlocked(table, local_id)?;
        } else {
            self.rev_delete_current_unlocked(table, local_id)?;
            self.origin_delete_unlocked(
                OriginKind::RemoteProjection,
                &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            )?;
        }
        self.clear_pending_row_unlocked(table, local_id)?;
        Ok((reroot, Some(restored)))
    }

    fn crdt_reject_envelope_unlocked(
        &self,
        mutation_id: &str,
        now_ms: i64,
        rejection: Option<&crate::crdt::CrdtRejection>,
    ) -> Result<(), StorageError> {
        let payload = self
            .driver
            .run_row(
                sql::replication::read_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}")),
                ],
                |row| optional_text_at(row, 0),
            )?
            .flatten()
            .ok_or_else(|| {
                StorageError::Unsatisfiable("rejected push envelope is missing".to_owned())
            })?;
        let envelope = serde_json::from_str::<serde_json::Value>(&payload)
            .map_err(|error| json_decode(&error.to_string()))?;
        let mut changed = FxHashSet::default();
        for reference in envelope
            .get("crdt")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let table = json_str(reference, "table")?;
            let row_id = json_str(reference, "rowId")?;
            let field = json_str(reference, "field")?;
            let effect_id = json_str(reference, "effectId")?;
            let hash = json_str(reference, "hash")?;
            let manifest = self
                .crdt_manifest_read_unlocked(table, row_id, field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("rejected CRDT field is missing".to_owned())
                })?;
            let effect = self
                .crdt_effect_read_unlocked(table, row_id, field, effect_id)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("rejected CRDT effect is missing".to_owned())
                })?;
            if effect.hash != hash {
                return Err(StorageError::Unsatisfiable(
                    "rejected CRDT effect hash does not match its queued reference".to_owned(),
                ));
            }
            if let Some(rejection) = rejection {
                self.crdt_refusal_retain_unlocked(table, row_id, field, effect_id, rejection)?;
                changed.insert((table.to_owned(), row_id.to_owned(), field.to_owned()));
            }
            match effect.status {
                crate::types::CrdtEffectStatus::Pending => {
                    self.driver.execute(
                        sql::crdt_state::reject_crdt_effect(),
                        vec![
                            text_value(self.identity_key.clone()),
                            text_value(table.to_owned()),
                            text_value(row_id.to_owned()),
                            text_value(field.to_owned()),
                            Value::from_i64(manifest.epoch),
                            text_value(effect_id.to_owned()),
                        ],
                    )?;
                    changed.insert((table.to_owned(), row_id.to_owned(), field.to_owned()));
                }
                crate::types::CrdtEffectStatus::Rejected => {}
                crate::types::CrdtEffectStatus::Applied => {
                    return Err(StorageError::Unsatisfiable(
                        "rejected CRDT effect was already accepted".to_owned(),
                    ));
                }
            }
        }
        for (table, row_id, field) in changed {
            let mut manifest = self
                .crdt_manifest_read_unlocked(&table, &row_id, &field)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("rejected CRDT manifest is missing".to_owned())
                })?;
            manifest.version = manifest.version.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("CRDT manifest version overflow".to_owned())
            })?;
            let (accepted, _) = self.crdt_repository_hydrate_accepted_unlocked(&manifest)?;
            let (hydrated, bytes) = self.crdt_repository_hydrate_unlocked(&manifest)?;
            manifest.accepted_frontier = accepted.frontier();
            manifest.frontier = hydrated.frontier();
            self.crdt_manifest_write_unlocked(&manifest)?;
            lock(&self.hydrated_field_cache).insert(
                crdt_hydrated_field_key(&manifest),
                hydrated,
                bytes,
            );
        }
        let _ = now_ms;
        Ok(())
    }

    pub fn schema_table_names(&self) -> Vec<String> {
        let mut names: Vec<_> = lock(&self.tables).keys().cloned().collect();
        names.sort();
        names
    }

    #[allow(clippy::too_many_lines)]
    fn remote_doc_page_write_unlocked(
        &self,
        records: &[AuthoritativeRow],
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        if let Some(seed) = self.remote_doc_page_seed_unlocked(records)? {
            return Ok(seed);
        }
        let mut committed = Vec::new();
        let mut reroots = Vec::new();
        let mut archived_current_local_ids = FxHashSet::default();
        for record in records {
            let table = self.def(&record.table)?;
            let mapping = self.projection_map_remote_id_unlocked(
                &record.table,
                &record.server_document_id,
                record.local_document_id.as_deref(),
                record.received_time,
            )?;
            let local_id = mapping.local_id;
            let stale_document_ids = mapping.stale_document_ids;
            for stale_id in &stale_document_ids {
                self.detach_stale_projection_document_unlocked(record, stale_id, &mut reroots)?;
            }
            let existing_projection = self.remote_doc_read_unlocked(&record.table, &local_id)?;
            let dirty_current = self.read_pending_local_edit_unlocked(&record.table, &local_id)?;
            let remote_matches_dirty_base = dirty_current.as_ref().is_some_and(|dirty| {
                dirty.base_projection_hash.as_deref() == Some(record.plain_hash.as_str())
            });
            let order = if remote_matches_dirty_base {
                RecordOrder::Stale
            } else {
                record_order(record, existing_projection.as_ref())
            };
            // Membership exit deliberately retains the authoritative projection metadata while
            // removing the materialized document. If the same row later re-enters a subscription,
            // an equal projection hash is not a zero-write duplicate: the document must be
            // materialized again. Treat `Known` as a no-op only while its physical row exists.
            let order = if matches!(order, RecordOrder::Known)
                && record.row.is_some()
                && self.doc_read_unlocked(&record.table, &local_id)?.is_none()
            {
                RecordOrder::Adopt
            } else {
                order
            };
            match order {
                RecordOrder::Stale => {
                    if let Some(commit) = self
                        .delete_stale_projection_rows_unlocked(&record.table, &stale_document_ids)?
                    {
                        committed.push(commit);
                    }
                    continue;
                }
                RecordOrder::Known => {
                    let head = RowHead {
                        current_rev_id: existing_projection.as_ref().map_or_else(
                            || "main".to_owned(),
                            |state| state.current_rev_id.clone(),
                        ),
                        server_base: Some(record.plain_hash.clone()),
                        server_row: record.row.clone(),
                        current_node_id: record.current_node_id.clone(),
                        current_root_id: record.current_root_id.clone(),
                        local_document_id: local_id.clone(),
                        projection_hash: record.projection_hash.clone(),
                        server_document_id: record.server_document_id.clone(),
                        table: record.table.clone(),
                        updated_time: record.received_time,
                        logical_clock: projection_logical_clock(
                            record,
                            existing_projection.as_ref(),
                        ),
                    };
                    self.remote_doc_write_unlocked(&head)?;
                    self.origin_remote_projection_write_unlocked(&head)?;
                    self.clear_current_rev_unlocked(&record.table, &local_id)?;
                    if let Some(commit) = self
                        .delete_stale_projection_rows_unlocked(&record.table, &stale_document_ids)?
                    {
                        committed.push(commit);
                    }
                    continue;
                }
                RecordOrder::Adopt => {}
            }
            let batch = match &record.row {
                Some(row) => WriteBatch {
                    doc_writes: vec![remote_doc_encode(
                        &table,
                        &local_id,
                        row,
                        record.received_time,
                    )?],
                    local_field_writes: vec![],
                    local_field_deletes: vec![],
                    crdt_ops: vec![],
                    crdt_restores: vec![],
                    fresh_ids: vec![],
                    data_only_ids: vec![],
                    commit_ts_doc_writes: vec![],
                    commit_ts_local_field_writes: vec![],
                    schedules: vec![],
                    id_mappings: vec![IdMapping {
                        created_time: record.received_time,
                        local_id: local_id.clone(),
                        mapping: IdMappingContent::Mapped {
                            convex_id: record.server_document_id.clone(),
                        },
                        table: record.table.clone(),
                        updated_time: record.received_time,
                    }],
                    deletes: stale_document_ids
                        .iter()
                        .map(|id| crate::types::DeleteIn {
                            id: id.clone(),
                            table: record.table.clone(),
                        })
                        .collect(),
                },
                None => WriteBatch {
                    doc_writes: Vec::new(),
                    local_field_writes: vec![],
                    local_field_deletes: vec![],
                    crdt_ops: vec![],
                    crdt_restores: vec![],
                    fresh_ids: vec![],
                    data_only_ids: vec![],
                    commit_ts_doc_writes: vec![],
                    commit_ts_local_field_writes: vec![],
                    schedules: vec![],
                    id_mappings: vec![IdMapping {
                        created_time: record.received_time,
                        local_id: local_id.clone(),
                        mapping: IdMappingContent::Deleted {
                            convex_id: Some(record.server_document_id.clone()),
                        },
                        table: record.table.clone(),
                        updated_time: record.received_time,
                    }],
                    deletes: std::iter::once(local_id.clone())
                        .chain(stale_document_ids.iter().cloned())
                        .collect::<FxHashSet<_>>()
                        .into_iter()
                        .map(|id| crate::types::DeleteIn {
                            id,
                            table: record.table.clone(),
                        })
                        .collect(),
                },
            };
            if let Some(dirty) =
                dirty_current.filter(|_| archived_current_local_ids.insert(local_id.clone()))
            {
                self.materialize_dirty_head_for_row_unlocked(&record.table, &local_id)?;
                let base_root_id = dirty
                    .base_root_id
                    .or_else(|| record.current_root_id.clone());
                let base_node_id = dirty.base_node_id;
                if let Some(archived_rev_id) = self.archive_current_rev_unlocked(
                    &record.table,
                    &local_id,
                    ArchiveServerIds {
                        server_rev_id: None,
                        server_root_id: None,
                        server_node_id: None,
                        base_root_id: base_root_id.clone(),
                        base_node_id: base_node_id.clone(),
                    },
                    record.received_time,
                )? {
                    reroots.push(crate::types::RetainedRevision {
                        table: record.table.clone(),
                        local_document_id: local_id.clone(),
                        archived_rev_id,
                        server_rev_id: None,
                    });
                }
                self.clear_pending_row_unlocked(&record.table, &local_id)?;
            }
            let commit = self.commit_unlocked(
                &batch,
                &CommitOptions {
                    source: CommitSource::Remote,
                    ..CommitOptions::default()
                },
            )?;
            if record.row.is_some() {
                let head = RowHead {
                    current_rev_id: "main".to_owned(),
                    server_base: Some(record.plain_hash.clone()),
                    server_row: record.row.clone(),
                    current_node_id: record.current_node_id.clone(),
                    current_root_id: record.current_root_id.clone(),
                    local_document_id: local_id.clone(),
                    projection_hash: record.projection_hash.clone(),
                    server_document_id: record.server_document_id.clone(),
                    table: record.table.clone(),
                    updated_time: record.received_time,
                    logical_clock: projection_logical_clock(record, existing_projection.as_ref()),
                };
                self.remote_doc_write_unlocked(&head)?;
                self.origin_remote_projection_write_unlocked(&head)?;
            } else {
                self.rev_delete_current_unlocked(&record.table, &local_id)?;
                let head = RowHead {
                    current_rev_id: "main".to_owned(),
                    server_base: Some(record.plain_hash.clone()),
                    server_row: None,
                    current_node_id: record.current_node_id.clone(),
                    current_root_id: record.current_root_id.clone(),
                    local_document_id: local_id.clone(),
                    projection_hash: record.projection_hash.clone(),
                    server_document_id: record.server_document_id.clone(),
                    table: record.table.clone(),
                    updated_time: record.received_time,
                    logical_clock: projection_logical_clock(record, existing_projection.as_ref()),
                };
                self.remote_doc_write_unlocked(&head)?;
                self.origin_remote_projection_write_unlocked(&head)?;
            }
            self.clear_current_rev_unlocked(&record.table, &local_id)?;
            committed.push(commit);
        }
        Ok(AuthoritativeApplyResult { committed, reroots })
    }

    /// Cold pulls contain no local conflicts, retained revisions, or prior ID choices. Treat the
    /// page as one logical remote commit and batch its physical rows, while the general per-record
    /// path above remains responsible for merges and re-roots.
    fn remote_doc_page_seed_unlocked(
        &self,
        records: &[AuthoritativeRow],
    ) -> Result<Option<AuthoritativeApplyResult>, StorageError> {
        if !self.remote_seed_is_eligible_unlocked(records)? {
            return Ok(None);
        }
        let prepared = self.remote_seed_records_prepare_unlocked(records)?;
        let mut by_table = BTreeMap::<String, Vec<usize>>::new();
        for (index, record) in prepared.iter().enumerate() {
            by_table
                .entry(record.doc.table.clone())
                .or_default()
                .push(index);
        }
        self.remote_seed_docs_write_unlocked(&prepared, &by_table)?;
        self.remote_seed_mappings_write_unlocked(&prepared)?;

        let changed_tables = by_table.keys().cloned().collect::<Vec<_>>();
        let commit = self.write_commit_unlocked(
            changed_tables,
            Vec::new(),
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default().omit_changes()
            },
        )?;

        self.remote_seed_projections_write_unlocked(&prepared)?;
        self.remote_seed_origins_write_unlocked(&prepared)?;
        Ok(Some(AuthoritativeApplyResult {
            committed: std::iter::repeat_n(commit, records.len()).collect(),
            reroots: Vec::new(),
        }))
    }

    fn remote_seed_is_eligible_unlocked(
        &self,
        records: &[AuthoritativeRow],
    ) -> Result<bool, StorageError> {
        if records.len() < REMOTE_SEED_MIN_BATCH
            || records
                .iter()
                .any(|record| record.row.is_none() || record.local_document_id.is_some())
        {
            return Ok(false);
        }
        let identity_key = self.identity_key.clone();
        let has_state = self
            .driver
            .run_row(
                sql::replication::remote_seed_has_state(),
                vec![
                    text_value(identity_key.clone()),
                    text_value(identity_key.clone()),
                    text_value(identity_key.clone()),
                ],
                |row| int_at(row, 0),
            )?
            .unwrap_or(0)
            != 0;
        Ok(!has_state)
    }

    fn remote_seed_records_prepare_unlocked(
        &self,
        records: &[AuthoritativeRow],
    ) -> Result<Vec<RemoteSeedRecord>, StorageError> {
        let mut unique = FxHashSet::default();
        let mut prepared = Vec::with_capacity(records.len());
        for record in records {
            if !unique.insert((record.table.clone(), record.server_document_id.clone())) {
                return Err(StorageError::Unsatisfiable(
                    "remote projection page contains a duplicate row".to_owned(),
                ));
            }
            let table = self.runtime(&record.table)?;
            let local_id = remote_doc_id_encode(&record.table, &record.server_document_id);
            let row = record.row.as_deref().ok_or_else(|| {
                StorageError::Unsatisfiable("cold remote seed row is missing".to_owned())
            })?;
            let doc = remote_doc_encode(&table.def, &local_id, row, record.received_time)?;
            let mapping = IdMapping {
                created_time: record.received_time,
                local_id: local_id.clone(),
                mapping: IdMappingContent::Mapped {
                    convex_id: record.server_document_id.clone(),
                },
                table: record.table.clone(),
                updated_time: record.received_time,
            };
            let head = RowHead {
                current_rev_id: "main".to_owned(),
                server_base: Some(record.plain_hash.clone()),
                server_row: record.row.clone(),
                current_node_id: record.current_node_id.clone(),
                current_root_id: record.current_root_id.clone(),
                local_document_id: local_id,
                projection_hash: record.projection_hash.clone(),
                server_document_id: record.server_document_id.clone(),
                table: record.table.clone(),
                updated_time: record.received_time,
                logical_clock: projection_logical_clock(record, None),
            };
            prepared.push(RemoteSeedRecord { doc, mapping, head });
        }
        Ok(prepared)
    }

    fn remote_seed_docs_write_unlocked(
        &self,
        prepared: &[RemoteSeedRecord],
        by_table: &BTreeMap<String, Vec<usize>>,
    ) -> Result<(), StorageError> {
        let identity_key = self.identity_key.clone();
        for (table_name, indexes) in by_table {
            let table = self.runtime(table_name)?;
            let width = 4 + table.def.columns.len();
            let chunk_size = (REMOTE_SEED_PARAMETER_BUDGET / width).max(1);
            for chunk in indexes.chunks(chunk_size) {
                let mut params = Vec::with_capacity(chunk.len() * width);
                for &index in chunk {
                    let doc = &prepared[index].doc;
                    // The batched cold-pull seed is still an ordinary durable row write. An
                    // authoritative row carries a CRDT field's plain projection, never its causal
                    // state, so it must be stripped here exactly as `doc_write_unlocked` does;
                    // leaving it behind lets a read surface a value the field's Doc doc does not
                    // contain. `durable_doc_data` validates the row on the way through.
                    let data = durable_doc_data(&table.def, &doc.data, &[])?;
                    self.creation_time_note_unlocked(doc.creation_time);
                    params.extend([
                        text_value(doc.id.clone()),
                        text_value(identity_key.clone()),
                        Value::from_f64(doc.creation_time),
                        text_value(data),
                    ]);
                    if cols_are_in_table_order(doc, &table) {
                        for (_, value) in &doc.cols {
                            params.push(Value::Blob(value.encode_key()));
                        }
                    } else {
                        let mut columns = vec![ColValue::Undefined; table.def.columns.len()];
                        for (name, value) in &doc.cols {
                            if let Some(&position) = table.column_positions.get(name) {
                                columns[position] = value.clone();
                            }
                        }
                        params.extend(
                            columns
                                .into_iter()
                                .map(|value| Value::Blob(value.encode_key())),
                        );
                    }
                }
                self.driver
                    .execute(&sql::documents::write_docs(&table.def, chunk.len()), params)?;
            }
        }
        Ok(())
    }

    fn remote_seed_mappings_write_unlocked(
        &self,
        prepared: &[RemoteSeedRecord],
    ) -> Result<(), StorageError> {
        let identity_key = self.identity_key.clone();
        for chunk in prepared.chunks(REMOTE_SEED_PARAMETER_BUDGET / 7) {
            let mut params = Vec::with_capacity(chunk.len() * 7);
            for record in chunk {
                params.extend([
                    text_value(identity_key.clone()),
                    text_value(record.mapping.table.clone()),
                    text_value(record.mapping.local_id.clone()),
                    record
                        .mapping
                        .convex_id()
                        .map_or(Value::Null, |id| text_value(id.to_owned())),
                    text_value(record.mapping.mapping.as_str().to_owned()),
                    Value::from_i64(record.mapping.created_time),
                    Value::from_i64(record.mapping.updated_time),
                ]);
            }
            self.driver
                .execute(&sql::replication::write_id_mappings(chunk.len()), params)?;
        }
        Ok(())
    }

    fn remote_seed_projections_write_unlocked(
        &self,
        prepared: &[RemoteSeedRecord],
    ) -> Result<(), StorageError> {
        let identity_key = self.identity_key.clone();
        for chunk in prepared.chunks(REMOTE_SEED_PARAMETER_BUDGET / 12) {
            let mut params = Vec::with_capacity(chunk.len() * 12);
            for record in chunk {
                let head = &record.head;
                params.extend([
                    text_value(identity_key.clone()),
                    text_value(head.table.clone()),
                    text_value(head.local_document_id.clone()),
                    text_value(head.current_rev_id.clone()),
                    text_value(head.server_document_id.clone()),
                    text_value(head.projection_hash.clone()),
                    head.current_root_id.clone().map_or(Value::Null, text_value),
                    head.current_node_id.clone().map_or(Value::Null, text_value),
                    head.server_base.clone().map_or(Value::Null, text_value),
                    head.server_row.clone().map_or(Value::Null, text_value),
                    Value::from_i64(head.updated_time),
                    Value::from_f64(head.logical_clock),
                ]);
            }
            self.driver
                .execute(&sql::projections::write_projections(chunk.len()), params)?;
        }
        Ok(())
    }

    fn remote_seed_origins_write_unlocked(
        &self,
        prepared: &[RemoteSeedRecord],
    ) -> Result<(), StorageError> {
        let mut origins = Vec::with_capacity(prepared.len() * 2);
        for record in prepared {
            origins.push((
                OriginKind::IdMapping,
                origin_key(&[
                    record.mapping.table.as_bytes(),
                    record.mapping.local_id.as_bytes(),
                ]),
                serde_json::json!({
                    "table": record.mapping.table,
                    "localId": record.mapping.local_id,
                    "state": record.mapping.mapping.as_str(),
                    "convexId": record.mapping.convex_id(),
                    "createdTime": record.mapping.created_time,
                    "updatedTime": record.mapping.updated_time,
                }),
            ));
            origins.push((
                OriginKind::RemoteProjection,
                origin_key(&[
                    record.head.table.as_bytes(),
                    record.head.local_document_id.as_bytes(),
                ]),
                serde_json::json!({
                    "table": record.head.table,
                    "localDocumentId": record.head.local_document_id,
                    "currentRevId": record.head.current_rev_id,
                    "serverDocumentId": record.head.server_document_id,
                    "projectionHash": record.head.projection_hash,
                    "currentRootId": record.head.current_root_id,
                    "currentNodeId": record.head.current_node_id,
                    "serverBase": record.head.server_base,
                    "serverRow": record.head.server_row,
                    "logicalClock": record.head.logical_clock,
                    "updatedTime": record.head.updated_time,
                }),
            ));
        }
        self.origin_json_batch_write_unlocked(&origins)?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn membership_snapshot_write_unlocked(
        &self,
        subscription: &str,
        members: &[RemoteMember],
        retained: &FxHashSet<RemoteMember>,
        released: &FxHashSet<RemoteMember>,
        replacing_result_key: Option<&str>,
        now_ms: i64,
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<usize, StorageError> {
        let mut previous = FxHashSet::default();
        self.driver.run_rows(
            sql::projections::read_membership(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(subscription.to_owned()),
            ],
            |row| {
                previous.insert(RemoteMember {
                    table: text_at(row, 0)?,
                    server_document_id: text_at(row, 1)?,
                });
                Ok(())
            },
        )?;

        let current = members.iter().cloned().collect::<FxHashSet<_>>();
        if current.len() != members.len() {
            return Err(StorageError::Unsatisfiable(
                "remote pull membership contains a duplicate row".to_owned(),
            ));
        }
        let mut current = current.into_iter().collect::<Vec<_>>();
        current.sort_by(|left, right| {
            (&left.table, &left.server_document_id).cmp(&(&right.table, &right.server_document_id))
        });
        for member in &current {
            self.def(&member.table)?;
        }
        if previous.len() == current.len()
            && previous.iter().all(|member| {
                current
                    .binary_search_by(|candidate| {
                        (&candidate.table, &candidate.server_document_id)
                            .cmp(&(&member.table, &member.server_document_id))
                    })
                    .is_ok()
            })
            && released.is_empty()
        {
            return Ok(0);
        }

        self.remote_subscription_state_cache_invalidate_unlocked(subscription);

        self.driver.execute(
            sql::projections::delete_subscription_membership(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(subscription.to_owned()),
            ],
        )?;
        for member in &previous {
            self.origin_delete_unlocked(
                OriginKind::RemoteMembership,
                &origin_key(&[
                    subscription.as_bytes(),
                    member.table.as_bytes(),
                    member.server_document_id.as_bytes(),
                ]),
            )?;
        }
        for chunk in current.chunks(256) {
            let mut params = Vec::with_capacity(chunk.len() * 4);
            for member in chunk {
                params.extend([
                    text_value(self.identity_key.clone()),
                    text_value(subscription.to_owned()),
                    text_value(member.table.clone()),
                    text_value(member.server_document_id.clone()),
                ]);
            }
            self.driver
                .execute(&sql::projections::write_memberships(chunk.len()), params)?;
        }
        self.origin_remote_memberships_write_unlocked(subscription, &current)?;

        let mut projection_deleted = 0;
        let current = current.into_iter().collect::<FxHashSet<_>>();
        let mut exited = previous
            .difference(&current)
            .cloned()
            .collect::<FxHashSet<_>>();
        exited.extend(released.iter().cloned());
        let result_edges = if exited.is_empty() {
            FxHashSet::default()
        } else {
            self.result_edges_read_unlocked(replacing_result_key)?
        };
        for exited in &exited {
            if retained.contains(exited)
                || self.membership_row_has_edge_unlocked(exited)?
                || result_edges.contains(exited)
            {
                continue;
            }
            if self.membership_projection_delete_unlocked(exited, now_ms, projection)? {
                projection_deleted += 1;
            }
        }
        Ok(projection_deleted)
    }

    fn membership_row_has_edge_unlocked(
        &self,
        member: &RemoteMember,
    ) -> Result<bool, StorageError> {
        Ok(self
            .driver
            .run_row(
                sql::projections::membership_has_row(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(member.table.clone()),
                    text_value(member.server_document_id.clone()),
                ],
                |_| Ok(()),
            )?
            .is_some())
    }

    /// Content identity of every row a pull cursor authorizes. A cursor is carried only with this
    /// digest, and candidate materialization recomputes it after projections and membership edges
    /// have been restored. This makes "old cursor + empty projection" an invalid state rather than
    /// a possible partial migration outcome.
    fn remote_subscription_state_hash_unlocked(
        &self,
        subscription: &str,
    ) -> Result<Vec<u8>, StorageError> {
        let cache_key = (
            self.driver.generation(),
            self.identity_key.clone(),
            subscription.to_owned(),
        );
        if let Some(cached) = lock(&self.remote_state_cache).get(&cache_key).copied() {
            return Ok(cached.finish());
        }
        let mut members = Vec::new();
        self.driver.run_rows(
            sql::projections::read_membership(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(subscription.to_owned()),
            ],
            |row| {
                members.push(RemoteMember {
                    table: text_at(row, 0)?,
                    server_document_id: text_at(row, 1)?,
                });
                Ok(())
            },
        )?;
        let digest = self.remote_members_projection_digest_unlocked(
            members,
            &format!("remote subscription {subscription}"),
        )?;
        lock(&self.remote_state_cache).insert(cache_key, digest);
        Ok(digest.finish())
    }

    fn remote_subscription_state_cache_invalidate_unlocked(&self, subscription: &str) {
        let generation = self.driver.generation();
        let identity = self.identity_key.clone();
        lock(&self.remote_state_cache).remove(&(generation, identity, subscription.to_owned()));
    }

    fn remote_subscription_state_cache_clear_unlocked(&self) {
        lock(&self.remote_state_cache).clear();
    }

    fn remote_result_projection_hash_unlocked(
        &self,
        result: &ResultEntry,
    ) -> Result<Vec<u8>, StorageError> {
        let members = result_disclosed_rows_from_paths(&result.paths)?
            .into_iter()
            .collect::<Vec<_>>();
        Ok(self
            .remote_members_projection_digest_unlocked(
                members,
                &format!("retained result {}", result.key),
            )?
            .finish())
    }

    fn remote_members_projection_digest_unlocked(
        &self,
        mut members: Vec<RemoteMember>,
        owner: &str,
    ) -> Result<SubscriptionStateDigest, StorageError> {
        members.sort_by(|left, right| {
            (&left.table, &left.server_document_id).cmp(&(&right.table, &right.server_document_id))
        });
        let mut digest = SubscriptionStateDigest::default();
        let mut table_start = 0;
        while table_start < members.len() {
            let table = members[table_start].table.clone();
            let table_end = members[table_start..]
                .iter()
                .position(|member| member.table != table)
                .map_or(members.len(), |offset| table_start + offset);
            let table_members = &members[table_start..table_end];
            self.remote_table_projection_digest_write_unlocked(
                &table,
                table_members,
                owner,
                &mut digest,
            )?;
            table_start = table_end;
        }
        Ok(digest)
    }

    fn remote_table_projection_digest_write_unlocked(
        &self,
        table: &str,
        members: &[RemoteMember],
        owner: &str,
        digest: &mut SubscriptionStateDigest,
    ) -> Result<(), StorageError> {
        let total = self
            .driver
            .run_row(
                &sql::projections::count_table_projections(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                ],
                |row| int_at(row, 0),
            )?
            .unwrap_or(0) as usize;
        if !members.is_empty() && members.len().saturating_mul(4) >= total {
            return self
                .remote_table_projection_full_digest_write_unlocked(table, members, owner, digest);
        }
        self.remote_table_projection_members_digest_write_unlocked(table, members, owner, digest)
    }

    fn remote_table_projection_full_digest_write_unlocked(
        &self,
        table: &str,
        members: &[RemoteMember],
        owner: &str,
        digest: &mut SubscriptionStateDigest,
    ) -> Result<(), StorageError> {
        let requested = members
            .iter()
            .map(|member| member.server_document_id.as_str())
            .collect::<FxHashSet<_>>();
        let mut missing = members
            .iter()
            .map(|member| member.server_document_id.clone())
            .collect::<FxHashSet<_>>();
        let mut found = 0;
        self.driver.run_rows(
            &sql::projections::read_table_projections(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
            ],
            |row| {
                let server_document_id = text_at(row, 1)?;
                if !requested.contains(server_document_id.as_str()) {
                    return Ok(());
                }
                missing.remove(&server_document_id);
                let projection = RowHead {
                    table: text_at(row, 0)?,
                    server_document_id,
                    local_document_id: text_at(row, 2)?,
                    current_rev_id: text_at(row, 3)?,
                    projection_hash: text_at(row, 4)?,
                    current_root_id: optional_text_at(row, 5)?,
                    current_node_id: optional_text_at(row, 6)?,
                    server_base: optional_text_at(row, 7)?,
                    server_row: optional_text_at(row, 8)?,
                    logical_clock: real_at(row, 9)?,
                    updated_time: int_at(row, 10)?,
                };
                digest.write(&remote_member_projection_hash(&projection));
                digest.count += 1;
                found += 1;
                Ok(())
            },
        )?;
        if let Some(server_document_id) = missing.into_iter().next() {
            return Err(StorageError::IncompatibleStore(format!(
                "{owner} references missing projection {table}:{server_document_id}"
            )));
        }
        if found != members.len() {
            return Err(StorageError::IncompatibleStore(format!(
                "{owner} references an ambiguous projection in table {table}"
            )));
        }
        Ok(())
    }

    fn remote_table_projection_members_digest_write_unlocked(
        &self,
        table: &str,
        members: &[RemoteMember],
        owner: &str,
        digest: &mut SubscriptionStateDigest,
    ) -> Result<(), StorageError> {
        for chunk in members.chunks(896) {
            let mut params = Vec::with_capacity(chunk.len().saturating_add(2));
            params.push(text_value(self.identity_key.clone()));
            params.push(text_value(table.to_owned()));
            for member in chunk {
                params.push(text_value(member.server_document_id.clone()));
            }
            let mut missing = chunk
                .iter()
                .map(|member| member.server_document_id.clone())
                .collect::<FxHashSet<_>>();
            let mut found = 0;
            self.driver.run_rows(
                &sql::projections::read_result_projections(chunk.len()),
                params,
                |row| {
                    let table = text_at(row, 0)?;
                    let server_document_id = text_at(row, 1)?;
                    missing.remove(&server_document_id);
                    let local_document_id = text_at(row, 2)?;
                    let projection = RowHead {
                        table,
                        server_document_id,
                        local_document_id,
                        current_rev_id: text_at(row, 3)?,
                        projection_hash: text_at(row, 4)?,
                        current_root_id: optional_text_at(row, 5)?,
                        current_node_id: optional_text_at(row, 6)?,
                        server_base: optional_text_at(row, 7)?,
                        server_row: optional_text_at(row, 8)?,
                        logical_clock: real_at(row, 9)?,
                        updated_time: int_at(row, 10)?,
                    };
                    digest.write(&remote_member_projection_hash(&projection));
                    digest.count += 1;
                    found += 1;
                    Ok(())
                },
            )?;
            if let Some(server_document_id) = missing.into_iter().next() {
                return Err(StorageError::IncompatibleStore(format!(
                    "{owner} references missing projection {table}:{server_document_id}"
                )));
            }
            if found != chunk.len() {
                return Err(StorageError::IncompatibleStore(format!(
                    "{owner} references an ambiguous projection in table {table}"
                )));
            }
        }
        Ok(())
    }

    /// Rows disclosed by other retained authored results. Result disclosures are durable ownership
    /// edges just like subscription membership: one subscription can observe a deletion before a
    /// point-result subscription receives its corresponding `null` result. Read the union once per
    /// membership page so releasing many rows does not rescan every retained result for every row.
    /// Ignore the result currently being replaced because its incoming paths are represented by
    /// `retained`; otherwise its stale stored paths would keep the row alive forever.
    fn result_edges_read_unlocked(
        &self,
        replacing_result_key: Option<&str>,
    ) -> Result<FxHashSet<RemoteMember>, StorageError> {
        let mut edges = FxHashSet::default();
        self.driver.run_rows(
            sql::projections::read_result_paths(),
            vec![text_value(self.identity_key.clone())],
            |row| {
                let key = text_at(row, 0)?;
                if replacing_result_key == Some(key.as_str()) {
                    return Ok(());
                }
                let paths = blob_at(row, 1)?;
                edges.extend(result_disclosed_rows_from_paths(&paths)?);
                Ok(())
            },
        )?;
        Ok(edges)
    }

    fn remote_doc_id_read_unlocked(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        self.driver.run_row(
            sql::projections::read_projection_by_server(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(server_document_id.to_owned()),
            ],
            |row| text_at(row, 0),
        )
    }

    fn membership_projection_delete_unlocked(
        &self,
        member: &RemoteMember,
        now_ms: i64,
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<bool, StorageError> {
        let Some(local_id) =
            self.remote_doc_id_read_unlocked(&member.table, &member.server_document_id)?
        else {
            return Ok(false);
        };
        if let Some(dirty) = self.read_pending_local_edit_unlocked(&member.table, &local_id)? {
            self.materialize_dirty_head_for_row_unlocked(&member.table, &local_id)?;
            if let Some(archived_rev_id) = self.archive_current_rev_unlocked(
                &member.table,
                &local_id,
                ArchiveServerIds {
                    base_root_id: dirty.base_root_id.clone(),
                    base_node_id: dirty.base_node_id.clone(),
                    ..ArchiveServerIds::default()
                },
                now_ms,
            )? {
                projection.reroots.push(crate::types::RetainedRevision {
                    table: member.table.clone(),
                    local_document_id: local_id.clone(),
                    archived_rev_id,
                    server_rev_id: None,
                });
            }
            self.clear_pending_row_unlocked(&member.table, &local_id)?;
        }
        let commit = self.commit_unlocked(
            &WriteBatch {
                deletes: vec![DeleteIn {
                    table: member.table.clone(),
                    id: local_id.clone(),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )?;
        self.rev_delete_current_unlocked(&member.table, &local_id)?;
        self.origin_delete_unlocked(
            OriginKind::RemoteProjection,
            &origin_key(&[member.table.as_bytes(), local_id.as_bytes()]),
        )?;
        projection.committed.push(commit);
        Ok(true)
    }

    #[allow(clippy::too_many_lines)]
    fn validate_remote_pull_unlocked(&self, pull: &RemotePageWrite) -> Result<(), StorageError> {
        let mut members = FxHashSet::default();
        for member in &pull.members {
            self.replicated_def(&member.table)?;
            if !members.insert((member.table.clone(), member.server_document_id.clone())) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull membership contains a duplicate row".to_owned(),
                ));
            }
        }

        let mut projections = FxHashSet::default();
        for projection in &pull.projections {
            self.replicated_def(&projection.table)?;
            if projection.row.is_none() {
                return Err(StorageError::Unsatisfiable(
                    "complete remote pull pages cannot contain projection tombstones".to_owned(),
                ));
            }
            if !projections.insert((
                projection.table.clone(),
                projection.server_document_id.clone(),
            )) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull contains a duplicate authoritative projection".to_owned(),
                ));
            }
        }
        // A retained result discloses its rows by address rather than by membership, and the page
        // retains them exactly as it retains members. A projection for one of those rows is
        // therefore in scope: without it a result-channel-only page could never rematerialize the
        // very row its own skeleton splices back, and every read of that row would resolve against
        // server ids the local store does not hold.
        let disclosed = result_disclosed_rows(pull.result.as_deref())?
            .into_iter()
            .map(|member| (member.table, member.server_document_id))
            .chain(members.iter().cloned())
            .collect::<FxHashSet<_>>();
        if !projections.is_subset(&disclosed) {
            return Err(StorageError::Unsatisfiable(
                "remote pull projections must belong to complete membership".to_owned(),
            ));
        }

        let mut crdt_fields = FxHashSet::default();
        for change in &pull.crdt {
            if !members.contains(&(change.table.clone(), change.document_id.clone())) {
                return Err(StorageError::Unsatisfiable(format!(
                    "remote pull CRDT field {}:{} is outside complete membership",
                    change.table, change.document_id
                )));
            }
            if change.epoch < 0 {
                return Err(StorageError::Unsatisfiable(
                    "remote pull CRDT epoch must be nonnegative".to_owned(),
                ));
            }
            if let Some(checkpoint) = &change.checkpoint {
                if checkpoint.bytes.is_empty()
                    || !is_sha256_hex(&checkpoint.hash)
                    || checkpoint
                        .through_cursor
                        .as_deref()
                        .is_some_and(str::is_empty)
                    || hex(&Sha256::digest(&checkpoint.bytes)) != checkpoint.hash
                {
                    return Err(StorageError::Unsatisfiable(
                        "remote checkpoint is invalid".to_owned(),
                    ));
                }
            }
            let mut previous = change
                .checkpoint
                .as_ref()
                .and_then(|checkpoint| checkpoint.through_cursor.as_deref());
            let mut effect_ids = FxHashSet::default();
            for effect in &change.effects {
                if effect.effect_id.is_empty()
                    || effect.cursor.is_empty()
                    || effect.payload.is_empty()
                    || !is_sha256_hex(&effect.hash)
                    || hex(&Sha256::digest(&effect.payload)) != effect.hash
                    || !effect_ids.insert(effect.effect_id.clone())
                    || previous.is_some_and(|cursor| effect.cursor.as_str() <= cursor)
                {
                    return Err(StorageError::Unsatisfiable(
                        "remote pull contains an invalid causal effect page".to_owned(),
                    ));
                }
                previous = Some(effect.cursor.as_str());
            }
            if change.accepted_cursor.as_deref().is_some_and(|cursor| {
                cursor.is_empty() || previous.is_some_and(|last| last > cursor)
            }) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull accepted cursor does not cover its causal page".to_owned(),
                ));
            }
            if !crdt_fields.insert((
                change.table.clone(),
                change.document_id.clone(),
                change.field.clone(),
            )) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull contains a duplicate CRDT field".to_owned(),
                ));
            }
        }
        let mut blob_keys = FxHashSet::default();
        for blob in &pull.blobs {
            if blob.key.is_empty() || !blob_keys.insert(blob.key.clone()) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull contains an invalid or duplicate blob".to_owned(),
                ));
            }
        }
        Ok(())
    }

    fn validate_remote_push_settlement(
        &self,
        settlement: &RemoteSettlementWrite,
    ) -> Result<(), StorageError> {
        if settlement.mutation_id.is_empty() || settlement.expected_commit_seq < 0 {
            return Err(StorageError::Unsatisfiable(
                "remote push settlement requires a mutation ID and commit sequence".to_owned(),
            ));
        }
        match &settlement.outcome {
            RemoteSettlementOutcome::Applied {
                ids,
                schedules,
                projections,
                crdt,
            } => self.validate_remote_push_applied(ids, schedules, projections, crdt)?,
            RemoteSettlementOutcome::Rejected {
                schedules,
                targets,
                projections,
                ..
            } => self.validate_remote_push_rejected(schedules, targets, projections)?,
        }
        Ok(())
    }

    fn validate_remote_push_applied(
        &self,
        ids: &[crate::types::RemoteIdMapping],
        schedules: &[crate::types::RemoteScheduleMapping],
        projections: &[AuthoritativeRow],
        crdt: &[crate::types::CrdtRemoteWrite],
    ) -> Result<(), StorageError> {
        let mut local_ids = FxHashSet::default();
        let mut server_ids = FxHashSet::default();
        for mapping in ids {
            self.replicated_def(&mapping.table)?;
            if mapping.local_document_id.is_empty()
                || mapping.server_document_id.is_empty()
                || !local_ids.insert((mapping.table.clone(), mapping.local_document_id.clone()))
                || !server_ids.insert((mapping.table.clone(), mapping.server_document_id.clone()))
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push settlement contains an invalid or duplicate ID mapping".to_owned(),
                ));
            }
        }
        Self::validate_remote_schedule_mappings(schedules)?;
        for projection in projections {
            self.replicated_def(&projection.table)?;
        }
        let mut effect_ids: FxHashSet<(&str, &str, &str, &str)> = FxHashSet::default();
        let mut field_cursors: FxHashMap<(&str, &str, &str), &str> = FxHashMap::default();
        for write in crdt {
            self.replicated_def(&write.table)?;
            if write.id.is_empty()
                || write.field.is_empty()
                || write.effect_id.is_empty()
                || write.cursor.is_empty()
                || write.payload.is_empty()
                || !is_sha256_hex(&write.hash)
                || hex(&Sha256::digest(&write.payload)) != write.hash
                || !effect_ids.insert((
                    write.table.as_str(),
                    write.id.as_str(),
                    write.field.as_str(),
                    write.effect_id.as_str(),
                ))
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push settlement contains an invalid or duplicate CRDT effect"
                        .to_owned(),
                ));
            }
            // One mutation may batch several effects into one field; the server appends them in
            // request order, so their cursors must strictly increase within that field.
            if field_cursors
                .insert(
                    (
                        write.table.as_str(),
                        write.id.as_str(),
                        write.field.as_str(),
                    ),
                    write.cursor.as_str(),
                )
                .is_some_and(|previous| write.cursor.as_str() <= previous)
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push settlement batches CRDT effects out of append order".to_owned(),
                ));
            }
        }
        Ok(())
    }

    fn validate_remote_schedule_mappings(
        schedules: &[crate::types::RemoteScheduleMapping],
    ) -> Result<(), StorageError> {
        let mut local_ids = FxHashSet::default();
        let mut server_ids = FxHashSet::default();
        for mapping in schedules {
            if mapping.local_id.is_empty()
                || mapping.server_id.is_empty()
                || !local_ids.insert(mapping.local_id.clone())
                || !server_ids.insert(mapping.server_id.clone())
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push settlement contains an invalid or duplicate schedule mapping"
                        .to_owned(),
                ));
            }
        }
        Ok(())
    }

    fn validate_remote_push_rejected(
        &self,
        schedules: &[String],
        targets: &[crate::types::RemoteRowTarget],
        projections: &[AuthoritativeRow],
    ) -> Result<(), StorageError> {
        let mut schedule_ids = FxHashSet::default();
        for job_id in schedules {
            if job_id.is_empty() || !schedule_ids.insert(job_id.clone()) {
                return Err(StorageError::Unsatisfiable(
                    "remote push rejection contains an invalid or duplicate schedule".to_owned(),
                ));
            }
        }
        let mut row_ids = FxHashSet::default();
        let mut server_rev_ids = FxHashSet::default();
        for target in targets {
            self.replicated_def(&target.table)?;
            if target.local_document_id.is_empty()
                || !row_ids.insert((target.table.clone(), target.local_document_id.clone()))
                || target.server_rev_id.as_ref().is_some_and(|rev_id| {
                    rev_id.is_empty() || !server_rev_ids.insert(rev_id.clone())
                })
            {
                return Err(StorageError::Unsatisfiable(
                    "remote push rejection contains an invalid or duplicate row or rev".to_owned(),
                ));
            }
        }
        for projection in projections {
            self.replicated_def(&projection.table)?;
        }
        Ok(())
    }

    fn observe_authoritative_clocks(&self, records: &[AuthoritativeRow]) {
        let mut clock = lock(&self.clock);
        for value in records
            .iter()
            .filter_map(|record| record.logical_clock)
            .filter(|value| value.is_finite())
        {
            clock.observe(value);
        }
    }

    pub fn remote_page_write(
        &self,
        pull: &RemotePageWrite,
    ) -> Result<RemotePageWriteResult, StorageError> {
        if pull.subscription.is_empty() {
            return Err(StorageError::Unsatisfiable(
                "remote pull subscription must not be empty".to_owned(),
            ));
        }
        let _guard = lock(&self.operation_lock);
        self.validate_remote_pull_unlocked(pull)?;
        self.transaction_begin_unlocked()?;
        let applied = self.remote_page_write_unlocked(pull);
        match applied {
            Ok(result) => match self.transaction_commit_unlocked() {
                Ok(()) => {
                    lock(&self.hydrated_field_cache).clear();
                    self.observe_commit_results(&result.projection.committed);
                    self.observe_authoritative_clocks(&pull.projections);
                    #[cfg(debug_assertions)]
                    self.debug_assert_rev_invariants();
                    Ok(result)
                }
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(e, rolled))
            }
        }
    }

    fn remote_page_write_unlocked(
        &self,
        pull: &RemotePageWrite,
    ) -> Result<RemotePageWriteResult, StorageError> {
        self.materialize_dirty_heads_in_tx_unlocked()?;
        let mut projection = self.remote_doc_page_write_unlocked(&pull.projections)?;

        let owning = pull
            .result
            .as_deref()
            .map(|entry| {
                Ok::<_, StorageError>(ResultEntry {
                    paths: result_paths_encode(&entry.paths, &pull.members)?,
                    ..entry.clone()
                })
            })
            .transpose()?;
        let retained = result_disclosed_rows(owning.as_ref())?;
        let (released, replacing_result_key) = match owning.as_ref() {
            Some(entry) => {
                let previous = self
                    .result_read_unlocked(&entry.key)?
                    .as_ref()
                    .map(|entry| result_disclosed_rows(Some(entry)))
                    .transpose()?
                    .unwrap_or_default();
                (
                    previous
                        .difference(&retained)
                        .cloned()
                        .collect::<FxHashSet<_>>(),
                    Some(entry.key.as_str()),
                )
            }
            None => (FxHashSet::default(), None),
        };
        let projection_deleted = self.membership_snapshot_write_unlocked(
            &pull.subscription,
            &pull.members,
            &retained,
            &released,
            replacing_result_key,
            pull.received_time,
            &mut projection,
        )?;
        self.remote_page_disclosure_verify_unlocked(pull)?;
        let crdt = self.remote_pull_crdt_unlocked(&pull.crdt, pull.received_time)?;

        for blob in &pull.blobs {
            self.driver.execute(
                sql::ledger::write_blob(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(blob.key.clone()),
                    Value::Blob(blob.bytes.clone()),
                ],
            )?;
        }

        let result_changed = match &owning {
            Some(entry) if self.result_write_unlocked(entry)? => Some(entry.key.clone()),
            _ => None,
        };

        self.driver.execute(
            sql::replication::write_remote_cursor(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(remote_cursor_key_encode(&pull.subscription)),
                Value::from_i64(0),
                pull.cursor.clone().map_or(Value::Null, text_value),
                Value::from_i64(pull.received_time),
            ],
        )?;
        self.origin_remote_cursor_write_unlocked(
            &pull.subscription,
            pull.cursor.as_deref(),
            pull.result.as_deref().map(|entry| entry.key.as_str()),
            pull.received_time,
        )?;
        Ok(RemotePageWriteResult {
            projection,
            projection_deleted,
            crdt,
            result_changed,
        })
    }

    /// The page-commit invariant: every row this page disclosed resolves locally once the page
    /// commits. A row resolves when its server id maps to a local id and that local id carries a
    /// projection, or when the client itself holds an unpushed local edit for it.
    ///
    /// The disclosed set is the page's membership plus the rows it wrote projections for — which,
    /// through [`Self::validate_remote_pull_unlocked`], is exactly the result-addressed rows this
    /// page also carried. A result received before its first cursor stays cache-only and claims no
    /// projection dependency, so a retained address the page carried nothing for is not disclosure.
    ///
    /// This runs inside the page transaction, so a violation rolls the page back and is
    /// attributable to the write that created it rather than surfacing layers later as a document
    /// missing under a server id. It is bounded by the page's own row count.
    fn remote_page_disclosure_verify_unlocked(
        &self,
        pull: &RemotePageWrite,
    ) -> Result<(), StorageError> {
        let disclosed = pull
            .members
            .iter()
            .map(|member| (&member.table, &member.server_document_id))
            .chain(
                pull.projections
                    .iter()
                    .map(|record| (&record.table, &record.server_document_id)),
            );
        for (table, server_document_id) in disclosed {
            let desync = || StorageError::Desync {
                table: table.clone(),
                row_id: server_document_id.clone(),
            };
            let Some(local_id) = self.local_id_for_server_unlocked(table, server_document_id)?
            else {
                return Err(desync());
            };
            if self.remote_doc_read_unlocked(table, &local_id)?.is_none() {
                return Err(desync());
            }
            // A row the client itself deleted and has not pushed yet is resolved: reads answer from
            // its retained base until the push settles.
            if self.doc_read_unlocked(table, &local_id)?.is_none()
                && self
                    .read_pending_local_edit_unlocked(table, &local_id)?
                    .is_none()
            {
                return Err(desync());
            }
        }
        Ok(())
    }

    pub fn remote_subscription_delete(
        &self,
        subscription: &str,
        now_ms: i64,
    ) -> Result<RemotePageWriteResult, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        let removed: Result<RemotePageWriteResult, StorageError> = (|| {
            self.materialize_dirty_heads_in_tx_unlocked()?;
            let mut projection = AuthoritativeApplyResult {
                committed: Vec::new(),
                reroots: Vec::new(),
            };
            let projection_deleted = self.membership_snapshot_write_unlocked(
                subscription,
                &[],
                &FxHashSet::default(),
                &FxHashSet::default(),
                None,
                now_ms,
                &mut projection,
            )?;
            self.driver.execute(
                sql::replication::delete_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(remote_cursor_key_encode(subscription)),
                ],
            )?;
            self.origin_delete_unlocked(OriginKind::RemoteCursor, subscription.as_bytes())?;
            Ok(RemotePageWriteResult {
                projection,
                projection_deleted,
                crdt: Vec::new(),
                result_changed: None,
            })
        })();
        match removed {
            Ok(result) => match self.transaction_commit_unlocked() {
                Ok(()) => {
                    self.observe_commit_results(&result.projection.committed);
                    Ok(result)
                }
                Err(error) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(error, rolled))
                }
            },
            Err(error) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(error, rolled))
            }
        }
    }

    fn remote_settle_applied_unlocked(
        &self,
        projections: &[AuthoritativeRow],
        expected_commit_seq: i64,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let mut applicable = Vec::with_capacity(projections.len());
        for projection in projections {
            self.def(&projection.table)?;
            let local_id = self
                .projection_map_remote_id_unlocked(
                    &projection.table,
                    &projection.server_document_id,
                    projection.local_document_id.as_deref(),
                    projection.received_time,
                )?
                .local_id;
            if self
                .read_dirty_head_unlocked(&projection.table, &local_id)?
                .is_some_and(|head| head.updated_commit_seq != expected_commit_seq)
            {
                self.remote_doc_base_write_unlocked(projection, &local_id)?;
                continue;
            }
            if self
                .read_pending_local_edit_unlocked(&projection.table, &local_id)?
                .is_some()
            {
                self.clear_pending_row_unlocked(&projection.table, &local_id)?;
            }
            applicable.push(projection.clone());
        }
        self.remote_doc_page_write_unlocked(&applicable)
    }

    fn remote_doc_base_write_unlocked(
        &self,
        record: &AuthoritativeRow,
        local_id: &str,
    ) -> Result<(), StorageError> {
        let existing = self.remote_doc_read_unlocked(&record.table, local_id)?;
        let logical_clock = projection_logical_clock(record, existing.as_ref());
        let head = RowHead {
            table: record.table.clone(),
            local_document_id: local_id.to_owned(),
            current_rev_id: existing
                .as_ref()
                .map_or_else(|| "main".to_owned(), |state| state.current_rev_id.clone()),
            server_document_id: record.server_document_id.clone(),
            projection_hash: existing.as_ref().map_or_else(
                || record.projection_hash.clone(),
                |state| state.projection_hash.clone(),
            ),
            current_root_id: record.current_root_id.clone(),
            current_node_id: record.current_node_id.clone(),
            server_base: Some(record.plain_hash.clone()),
            server_row: record.row.clone(),
            logical_clock,
            updated_time: record.received_time,
        };
        self.remote_doc_write_unlocked(&head)?;
        self.origin_remote_projection_write_unlocked(&head)
    }

    fn remote_pull_crdt_unlocked(
        &self,
        changes: &[crate::types::RemoteCrdtChange],
        now_ms: i64,
    ) -> Result<Vec<RowChange>, StorageError> {
        let mut out = Vec::new();
        for change in changes {
            if let Some(row) = self.remote_pull_crdt_change_unlocked(change, now_ms)? {
                out.push(row);
            }
        }
        Ok(out)
    }

    #[allow(clippy::too_many_lines)]
    fn remote_pull_crdt_change_unlocked(
        &self,
        change: &crate::types::RemoteCrdtChange,
        now_ms: i64,
    ) -> Result<Option<RowChange>, StorageError> {
        let definition = self.def(&change.table)?;
        // A page's CRDT disclosure is computed from the deployment's schema, and the pull scope is
        // bounded by table rather than by field, so a device whose bundle dropped a field — or has
        // not yet added one the deployment gained — is handed state it has nowhere to put. That
        // state stays dormant per the rule, exactly as the candidate copy leaves
        // it and as the hosted query already answers `stale` for it. Skipping the change keeps the
        // page: refusing it would roll back every other row's projection, membership, and cursor,
        // and `record_pull_failure` would then hold the subscription until the manifest moved.
        let Some(field) = definition
            .crdt_fields
            .iter()
            .find(|field| field.field == change.field)
        else {
            return Ok(None);
        };
        if field.kind != change.kind {
            return Err(StorageError::Unsatisfiable(format!(
                "remote pull changed CRDT kind for {}.{}",
                change.table, change.field
            )));
        }
        let local_id = self
            .projection_map_remote_id_unlocked(&change.table, &change.document_id, None, now_ms)?
            .local_id;
        let _projection = self
            .remote_doc_read_unlocked(&change.table, &local_id)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "remote pull CRDT field {}.{} has no authoritative projection",
                    change.table, change.document_id
                ))
            })?;
        let local_row = self.doc_read_unlocked(&change.table, &local_id)?;
        let pending_delete = local_row.is_none()
            && self
                .read_dirty_head_unlocked(&change.table, &local_id)?
                .is_some_and(|head| head.change.op == RowChangeOp::Delete);
        if local_row.is_none() && !pending_delete {
            return Err(StorageError::Unsatisfiable(format!(
                "remote pull CRDT field {}.{} has no authoritative projection",
                change.table, change.document_id
            )));
        }
        let existing = self.crdt_manifest_read_unlocked(&change.table, &local_id, &change.field)?;
        if let Some(existing) = &existing {
            if existing.kind != change.kind {
                return Err(StorageError::Unsatisfiable(
                    "remote pull changed CRDT manifest kind".to_owned(),
                ));
            }
            if existing.epoch > change.epoch {
                return Ok(None);
            }
            if existing.epoch < change.epoch
                && self.crdt_repository_has_pending_unlocked(existing)?
            {
                return Err(StorageError::Unsatisfiable(
                    "remote pull cannot replace an epoch with pending local effects".to_owned(),
                ));
            }
        }
        let is_new_manifest = existing.is_none();
        let previous_epoch = existing.as_ref().map_or(change.epoch, |value| value.epoch);
        let mut materialized = existing
            .as_ref()
            .filter(|value| value.epoch == change.epoch)
            .map(|value| {
                self.crdt_repository_hydrate_unlocked(value)
                    .map(|(field, _)| field)
            })
            .transpose()?
            .unwrap_or_default();
        let mut accepted = existing
            .as_ref()
            .filter(|value| value.epoch == change.epoch)
            .map(|value| {
                self.crdt_repository_hydrate_accepted_unlocked(value)
                    .map(|(field, _)| field)
            })
            .transpose()?
            .unwrap_or_default();
        let mut manifest = existing.clone().unwrap_or(crate::types::CrdtFieldManifest {
            table: change.table.clone(),
            row_id: local_id.clone(),
            field: change.field.clone(),
            kind: change.kind,
            epoch: change.epoch,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
        });
        let replaces_epoch = manifest.epoch != change.epoch;
        if replaces_epoch {
            manifest.epoch = change.epoch;
            manifest.frontier.clear();
            manifest.accepted_frontier.clear();
            manifest.accepted_cursor = None;
            manifest.checkpoint = None;
        }
        let mut checkpoint_wrote_manifest = false;
        if let Some(checkpoint) = &change.checkpoint {
            let checkpoint = crate::types::CrdtCheckpoint {
                table: change.table.clone(),
                row_id: local_id.clone(),
                field: change.field.clone(),
                kind: change.kind,
                epoch: change.epoch,
                hash: checkpoint.hash.clone(),
                through_cursor: checkpoint.through_cursor.clone(),
                bytes: checkpoint.bytes.clone(),
                created_time: now_ms,
            };
            self.crdt_checkpoint_write_unlocked(&checkpoint)?;
            let reference = crate::types::CrdtCheckpointRef {
                hash: checkpoint.hash.clone(),
                through_cursor: checkpoint.through_cursor.clone(),
            };
            if manifest.checkpoint.as_ref() != Some(&reference) {
                let before = materialized.fork();
                materialized.admit_checkpoint(&checkpoint.bytes)?;
                accepted.admit_checkpoint(&checkpoint.bytes)?;
                manifest.checkpoint = Some(reference);
                if !is_new_manifest {
                    manifest.version = manifest.version.checked_add(1).ok_or_else(|| {
                        StorageError::Unsatisfiable("CRDT manifest version overflow".to_owned())
                    })?;
                }
                manifest.frontier = materialized.frontier();
                manifest.accepted_frontier = accepted.frontier();
                self.crdt_manifest_write_unlocked(&manifest)?;
                let origin = if is_new_manifest {
                    merge::change::ChangeOrigin::Baseline(merge::change::BaselineOrigin {
                        tag: merge::change::BaselineTag::Baseline,
                    })
                } else {
                    merge::change::ChangeOrigin::Restore(merge::change::RestoreOrigin {
                        tag: merge::change::RestoreTag::Restore,
                        previous_epoch: previous_epoch.to_string(),
                        epoch: change.epoch.to_string(),
                    })
                };
                let journal = crate::crdt::CrdtChangeVersion::derive(
                    &before,
                    &materialized,
                    change.kind,
                    change.epoch,
                    manifest.version,
                    origin,
                )?;
                if !journal.items.is_empty() {
                    self.crdt_change_version_write_unlocked(
                        &change.table,
                        &local_id,
                        &change.field,
                        change.kind,
                        &journal,
                    )?;
                }
                checkpoint_wrote_manifest = true;
            }
        }
        let mut previous_cursor = manifest
            .checkpoint
            .as_ref()
            .and_then(|checkpoint| checkpoint.through_cursor.as_deref());
        if !checkpoint_wrote_manifest
            && !change.effects.is_empty()
            && (is_new_manifest || replaces_epoch)
        {
            if replaces_epoch && !is_new_manifest {
                manifest.version = manifest.version.checked_add(1).ok_or_else(|| {
                    StorageError::Unsatisfiable("CRDT manifest version overflow".to_owned())
                })?;
            }
            self.crdt_manifest_write_unlocked(&manifest)?;
        }
        let mut admit_effect = Vec::with_capacity(change.effects.len());
        for effect in &change.effects {
            if effect.cursor.is_empty()
                || previous_cursor.is_some_and(|previous| effect.cursor.as_str() <= previous)
            {
                return Err(StorageError::Unsatisfiable(
                    "remote CRDT effects are not strictly ordered by append cursor".to_owned(),
                ));
            }
            let already_applied = self
                .crdt_effect_read_unlocked(
                    &change.table,
                    &local_id,
                    &change.field,
                    &effect.effect_id,
                )?
                .is_some_and(|value| value.status == crate::types::CrdtEffectStatus::Applied);
            self.crdt_remote_effect_write_unlocked(
                &change.table,
                &local_id,
                &change.field,
                change.kind,
                change.epoch,
                effect,
                now_ms,
            )?;
            admit_effect.push(!already_applied);
            previous_cursor = Some(effect.cursor.as_str());
        }
        let prior_accepted_cursor = manifest.accepted_cursor.clone();
        if let Some(cursor) = &change.accepted_cursor {
            if cursor.is_empty()
                || previous_cursor.is_some_and(|previous| previous > cursor.as_str())
            {
                return Err(StorageError::Unsatisfiable(
                    "remote CRDT accepted cursor does not cover its checkpoint and effects"
                        .to_owned(),
                ));
            }
            if manifest
                .accepted_cursor
                .as_deref()
                .is_some_and(|previous| previous > cursor.as_str())
            {
                return Ok(None);
            }
            manifest.accepted_cursor = Some(cursor.clone());
        }
        let accepted_cursor_changed = manifest.accepted_cursor != prior_accepted_cursor;
        let mut wrote_import_group = false;
        for (effect, admit) in change.effects.iter().zip(admit_effect) {
            if !admit {
                continue;
            }
            wrote_import_group |= self.crdt_import_update_changes_unlocked(
                CrdtChangeField {
                    table: &change.table,
                    row_id: &local_id,
                    field: &change.field,
                    kind: change.kind,
                    epoch: change.epoch,
                },
                &mut manifest,
                &mut materialized,
                &mut accepted,
                &effect.payload,
            )?;
        }
        if !wrote_import_group
            && ((!checkpoint_wrote_manifest && (is_new_manifest || replaces_epoch))
                || accepted_cursor_changed)
        {
            if !is_new_manifest || checkpoint_wrote_manifest {
                manifest.version = manifest.version.checked_add(1).ok_or_else(|| {
                    StorageError::Unsatisfiable("CRDT manifest version overflow".to_owned())
                })?;
            }
            manifest.accepted_frontier = accepted.frontier();
            manifest.frontier = materialized.frontier();
            self.crdt_manifest_write_unlocked(&manifest)?;
        }
        if is_new_manifest
            && change.checkpoint.is_none()
            && change.effects.is_empty()
            && change.accepted_cursor.is_none()
        {
            self.crdt_manifest_write_unlocked(&manifest)?;
        }
        if is_new_manifest || replaces_epoch {
            let scope = if is_new_manifest {
                self.crdt_lineage_ensure_unlocked(&change.table, &local_id, &change.field)?
            } else {
                self.crdt_lineage_transition_unlocked(
                    &change.table,
                    &local_id,
                    &change.field,
                    previous_epoch,
                    manifest.epoch,
                )?
            };
            if i64::try_from(scope.epoch).ok() != Some(manifest.epoch) {
                return Err(StorageError::Unsatisfiable(
                    "remote CRDT lineage epoch does not match its manifest".to_owned(),
                ));
            }
        }
        let (hydrated, bytes) = self.crdt_repository_hydrate_unlocked(&manifest)?;
        lock(&self.hydrated_field_cache).insert(
            crdt_hydrated_field_key(&manifest),
            hydrated,
            bytes,
        );
        if pending_delete {
            return Ok(None);
        }
        let Some(row) = self.doc_read_unlocked(&change.table, &local_id)? else {
            return Ok(None);
        };
        Ok(Some(RowChange {
            op: RowChangeOp::Write,
            table: change.table.clone(),
            id: local_id,
            row: Some(row),
        }))
    }

    fn crdt_repository_has_pending_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<bool, StorageError> {
        self.driver
            .run_row(
                sql::crdt_state::has_crdt_pending(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(manifest.table.clone()),
                    text_value(manifest.row_id.clone()),
                    text_value(manifest.field.clone()),
                    Value::from_i64(manifest.epoch),
                ],
                |_| Ok(true),
            )
            .map(|pending| pending.unwrap_or(false))
    }

    #[allow(clippy::too_many_arguments)]
    fn crdt_remote_effect_write_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        kind: crate::types::CrdtFieldKind,
        epoch: i64,
        incoming: &crate::types::RemoteCrdtEffect,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let record = crate::types::CrdtEffectRecord {
            effect_id: incoming.effect_id.clone(),
            actor_id: None,
            table: table.to_owned(),
            row_id: row_id.to_owned(),
            field: field.to_owned(),
            kind,
            epoch,
            payload: incoming.payload.clone(),
            hash: incoming.hash.clone(),
            intent: None,
            status: crate::types::CrdtEffectStatus::Applied,
            append_cursor: Some(incoming.cursor.clone()),
            created_time: now_ms,
        };
        validate_crdt_effect(&record)?;
        let existing = self.crdt_effect_read_unlocked(table, row_id, field, &incoming.effect_id)?;
        match existing {
            None => self.crdt_effect_append_unlocked(&record),
            Some(existing)
                if existing.kind != kind
                    || existing.epoch != epoch
                    || existing.hash != incoming.hash
                    || existing.payload != incoming.payload =>
            {
                Err(StorageError::Unsatisfiable(
                    "remote CRDT effect ID was reused with different causal bytes".to_owned(),
                ))
            }
            Some(existing) if existing.status == crate::types::CrdtEffectStatus::Applied => {
                if existing.append_cursor.as_deref() != Some(incoming.cursor.as_str()) {
                    return Err(StorageError::Unsatisfiable(
                        "remote CRDT effect ID was reused with a different append cursor"
                            .to_owned(),
                    ));
                }
                Ok(())
            }
            Some(existing) if existing.status == crate::types::CrdtEffectStatus::Pending => {
                self.driver.execute(
                    sql::crdt_state::settle_crdt_effect(),
                    vec![
                        text_value(crate::types::CrdtEffectStatus::Applied.as_wire().to_owned()),
                        text_value(incoming.cursor.clone()),
                        text_value(self.identity_key.clone()),
                        text_value(table.to_owned()),
                        text_value(row_id.to_owned()),
                        text_value(field.to_owned()),
                        Value::from_i64(epoch),
                        text_value(existing.effect_id),
                    ],
                )
            }
            Some(_) => Err(StorageError::Unsatisfiable(
                "remote CRDT effect was already rejected locally".to_owned(),
            )),
        }
    }

    /// All revs (histories) of a single application document, including archives and forks.
    pub fn rev_read(&self, row: &RowKey) -> Result<Vec<RevState>, StorageError> {
        let mut out = Vec::new();
        let table = row.table.clone();
        let document_id = row.document_id.clone();
        let _guard = lock(&self.operation_lock);
        self.materialize_dirty_heads_unlocked()?;
        self.driver.run_rows(
            sql::revisions::read_document_revs(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.clone()),
                text_value(document_id.clone()),
            ],
            |data| {
                out.push(RevState {
                    key: RevKey {
                        rev_id: text_at(data, 0)?,
                        row: RowKey {
                            table: table.clone(),
                            document_id: document_id.clone(),
                        },
                    },
                    snapshot: blob_at(data, 1)?,
                    frontier: blob_at(data, 2)?,
                    lifecycle: rev_lifecycle_at(data, 3)?,
                    updated_time: int_at(data, 10)?,
                });
                Ok(())
            },
        )?;
        if !out.iter().any(|state| state.key.rev_id == "main") {
            if let Some(current) = self.read_rev_unlocked(&RevKey {
                rev_id: "main".to_owned(),
                row: row.clone(),
            })? {
                out.push(current);
            }
        }
        Ok(out)
    }

    /// Fold the WAL into the main database file and truncate it, so the next open replays nothing.
    pub fn wal_write(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.wal_write()
    }

    /// Run a `PRAGMA` and return its first integer column, for the memory harness to read back the
    /// tuned page-cache bound and to model the wasm ceiling on native hardware.
    #[cfg(any(test, feature = "testkit"))]
    pub fn pragma_read(&self, sql: &str) -> Result<Option<i64>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver
            .run_row(sql, Vec::new(), |row| match row.get_value(0) {
                turso_core::Value::Numeric(turso_core::Numeric::Integer(value)) => Ok(*value),
                _ => Ok(0),
            })
    }

    /// Counts immutable originated payloads for reachability-cleanup tests.
    #[cfg(any(test, feature = "testkit"))]
    pub fn origin_payload_count_debug_read(&self) -> Result<i64, StorageError> {
        let _guard = lock(&self.operation_lock);
        Ok(self
            .driver
            .run_row(
                "SELECT COUNT(*) FROM __embedded_origin_payload",
                Vec::new(),
                |row| int_at(row, 0),
            )?
            .unwrap_or(0))
    }

    /// Validates every content-addressed payload referenced by the active originated ledger and
    /// returns the number of distinct references.
    #[cfg(any(test, feature = "testkit"))]
    pub fn origin_payload_references_debug_validate(&self) -> Result<usize, StorageError> {
        let _guard = lock(&self.operation_lock);
        let generation = self.driver.generation();
        let mut cursor = OriginCursor::default();
        let mut references = FxHashSet::default();
        loop {
            let page = self.origin_page_read_unlocked(generation, &cursor, 512)?;
            if page.is_empty() {
                break;
            }
            for record in &page {
                for hash in origin_payload_references(record.kind, record.flags, &record.payload)? {
                    self.origin_payload_read_unlocked(&hash)?.ok_or_else(|| {
                        StorageError::IncompatibleStore(
                            "originated payload reference is missing".to_owned(),
                        )
                    })?;
                    references.insert(hash);
                }
            }
            cursor = page
                .last()
                .map_or_else(OriginCursor::default, |record| OriginCursor {
                    identity_key: record.identity_key.clone(),
                    kind: record.kind,
                    record_key: record.record_key.clone(),
                });
        }
        Ok(references.len())
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn active_contract_debug_read(&self) -> Result<StoreContract, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.bootstrap_contract_read_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| StorageError::IncompatibleStore("active contract is missing".to_owned()))
    }

    /// Reads the published setup-plan identity without exposing bootstrap internals to bindings.
    #[cfg(any(test, feature = "testkit"))]
    pub fn active_setup_hash_debug_read(&self) -> Result<String, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.bootstrap_contract_read_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore("active contract is missing".to_owned())
            })?;
        self.setup_hash_read_unlocked(sql::bootstrap::ACTIVE_SETUP_HASH_KEY)
    }

    /// Corrupts one immutable payload row without changing its content address.
    #[cfg(any(test, feature = "testkit"))]
    pub fn origin_payload_corrupt_debug_write(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.execute(
            "UPDATE __embedded_origin_payload SET bytes = X'00' \
             WHERE rowid = (SELECT rowid FROM __embedded_origin_payload LIMIT 1)",
            Vec::new(),
        )
    }

    /// Replaces one originated payload while keeping its checksum internally consistent. This is
    /// intentionally testkit-only: candidate tests use it to prove cross-record dependency guards
    /// reject semantically inconsistent, individually valid records.
    #[cfg(any(test, feature = "testkit"))]
    pub fn origin_payload_debug_write(
        &self,
        generation: i64,
        identity_key: &str,
        kind: i64,
        record_key: &[u8],
        payload: &[u8],
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let record = self
            .origin_record_read_unlocked(generation, identity_key, kind, record_key)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("originated record is missing".to_owned())
            })?;
        let payload_hash = origin_hash(identity_key, kind, record_key, record.flags, payload);
        self.driver.execute(
            "UPDATE __embedded_origin SET payload = ?, payload_hash = ? \
             WHERE generation = ? AND identity_key = ? AND kind = ? AND record_key = ?",
            vec![
                Value::Blob(payload.to_vec()),
                Value::Blob(payload_hash),
                Value::from_i64(generation),
                text_value(identity_key.to_owned()),
                Value::from_i64(kind),
                Value::Blob(record_key.to_vec()),
            ],
        )
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn contract_layout_hash_debug_write(&self, hash: &str) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let mut contract = self
            .bootstrap_contract_read_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| StorageError::Unsatisfiable("active contract is missing".to_owned()))?;
        hash.clone_into(&mut contract.bootstrap_layout_hash);
        let encoded = serde_json::to_vec(&contract)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(sql::bootstrap::ACTIVE_CONTRACT_KEY, &encoded)
        })
    }

    /// Removes the active contract so tests can prove it is never fabricated from the target.
    #[cfg(any(test, feature = "testkit"))]
    pub fn active_contract_debug_delete(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.execute(
            sql::bootstrap::DELETE_BOOTSTRAP,
            vec![text_value(sql::bootstrap::ACTIVE_CONTRACT_KEY.to_owned())],
        )
    }

    /// Removes the durable creation-time watermark, reproducing a store written before the
    /// watermark existed so tests can prove the one-time recovery scan still floors the clock.
    #[cfg(any(test, feature = "testkit"))]
    pub fn creation_time_floor_debug_delete(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.execute(
            sql::bootstrap::DELETE_BOOTSTRAP,
            vec![text_value(self.creation_time_floor_key())],
        )
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn creation_time_floor_debug_read(&self) -> Result<Option<f64>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.creation_time_floor_read_unlocked()
    }

    /// The `MAX(creation_time_ms)` partition walk the durable watermark replaced, kept as the
    /// oracle tests compare the watermark against.
    #[cfg(any(test, feature = "testkit"))]
    pub fn max_creation_time_debug_scan(&self) -> Result<f64, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.max_creation_time_unlocked()
    }

    /// Removes the durable commit-sequence mark, reproducing a store written before the mark
    /// existed so tests can prove the one-time recovery aggregate still seeds the sequence.
    #[cfg(any(test, feature = "testkit"))]
    pub fn commit_seq_high_debug_delete(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.execute(
            sql::bootstrap::DELETE_BOOTSTRAP,
            vec![text_value(self.commit_seq_high_key())],
        )
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn commit_seq_high_debug_read(&self) -> Result<Option<i64>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.commit_seq_high_read_unlocked()
    }

    /// The four-way `MAX(commit_seq)` union the durable mark replaced on the open path, kept as
    /// the oracle tests compare the mark against.
    #[cfg(any(test, feature = "testkit"))]
    pub fn max_commit_seq_debug_scan(&self) -> Result<i64, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.max_commit_seq_unlocked()
    }

    /// The SQL every statement prepared since the last statement-cache clear, so a test can assert
    /// what a code path issued rather than how long it took.
    #[cfg(any(test, feature = "testkit"))]
    pub fn statement_sql_debug(&self) -> Vec<String> {
        self.driver.statement_sql_debug()
    }

    /// Persist a rev. An empty log is always a full-snapshot checkpoint (every insert and every
    /// checkpoint commit), taking the fast path with no append-detection probes. A non-empty log that
    /// extends an existing `main` rev is appended O(change) — the checkpoint snapshot on disk is left
    /// untouched, only the advanced frontier and the new tail deltas are written. Everything else
    /// (forks, archives, imports, log resets) rewrites the full snapshot via the checkpoint path.
    fn rev_checkpoint_write_unlocked(
        &self,
        state: &RevState,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let archived = state.lifecycle.archived();
        self.driver.execute(
            sql::revisions::write_rev(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(state.key.row.table.clone()),
                text_value(state.key.row.document_id.clone()),
                text_value(state.key.rev_id.clone()),
                Value::Blob(state.snapshot.clone()),
                Value::Blob(state.frontier.clone()),
                text_value(state.lifecycle.as_str().to_owned()),
                archived.map_or(Value::Null, |value| text_value(value.parent.clone())),
                archived
                    .and_then(|value| value.server_rev_id.clone())
                    .map_or(Value::Null, text_value),
                archived
                    .and_then(|value| value.server_root_id.clone())
                    .map_or(Value::Null, text_value),
                archived
                    .and_then(|value| value.server_node_id.clone())
                    .map_or(Value::Null, text_value),
                archived
                    .and_then(|value| value.base_root_id.clone())
                    .map_or(Value::Null, text_value),
                archived
                    .and_then(|value| value.base_node_id.clone())
                    .map_or(Value::Null, text_value),
                Value::from_i64(now_ms),
                Value::from_i64(now_ms),
            ],
        )?;
        Ok(())
    }

    /// Copy the current rev to a new content-addressed archived rev (status=Archived,
    /// origin=Reset, parent=current) so a server re-root never destroys the local edit. Idempotent.
    ///
    /// `server_ids.server_rev_id` is the hosted revision receipt returned for this exact row.
    /// `base_root_id`/`base_node_id` retain the dirty base metadata when present.
    fn archive_current_rev_unlocked(
        &self,
        table: &str,
        local_id: &str,
        server_ids: ArchiveServerIds,
        now_ms: i64,
    ) -> Result<Option<String>, StorageError> {
        let current_key = RevKey {
            rev_id: "main".to_owned(),
            row: RowKey {
                table: table.to_owned(),
                document_id: local_id.to_owned(),
            },
        };
        let Some(current) = self.read_rev_unlocked(&current_key)? else {
            return Ok(None);
        };
        let archive_id = crate::crdt::archive_rev_id(&current.frontier);
        self.rev_checkpoint_write_unlocked(
            &RevState {
                key: RevKey {
                    rev_id: archive_id.clone(),
                    row: current.key.row,
                },
                snapshot: current.snapshot,
                frontier: current.frontier,
                lifecycle: crate::types::RevLifecycle::Archived(crate::types::ArchivedRev {
                    parent: current.key.rev_id,
                    server_rev_id: server_ids.server_rev_id,
                    server_root_id: server_ids.server_root_id,
                    server_node_id: server_ids.server_node_id,
                    base_root_id: server_ids.base_root_id,
                    base_node_id: server_ids.base_node_id,
                }),
                updated_time: now_ms,
            },
            now_ms,
        )?;
        Ok(Some(archive_id))
    }

    fn remote_doc_write_unlocked(&self, state: &RowHead) -> Result<(), StorageError> {
        let previous = self.remote_doc_read_unlocked(&state.table, &state.local_document_id)?;
        let mut subscriptions = Vec::new();
        self.driver.run_rows(
            sql::projections::read_membership_subscriptions_for_row(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(state.table.clone()),
                text_value(state.server_document_id.clone()),
            ],
            |row| {
                subscriptions.push(text_at(row, 0)?);
                Ok(())
            },
        )?;
        self.driver.execute(
            sql::projections::write_projection(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(state.table.clone()),
                text_value(state.local_document_id.clone()),
                text_value(state.current_rev_id.clone()),
                text_value(state.server_document_id.clone()),
                text_value(state.projection_hash.clone()),
                state
                    .current_root_id
                    .clone()
                    .map_or(Value::Null, text_value),
                state
                    .current_node_id
                    .clone()
                    .map_or(Value::Null, text_value),
                state.server_base.clone().map_or(Value::Null, text_value),
                state.server_row.clone().map_or(Value::Null, text_value),
                Value::from_i64(state.updated_time),
                Value::from_f64(state.logical_clock),
            ],
        )?;
        if previous.is_none() && !subscriptions.is_empty()
            || previous
                .as_ref()
                .is_some_and(|head| head.server_document_id != state.server_document_id)
        {
            self.remote_subscription_state_cache_clear_unlocked();
        } else if !subscriptions.is_empty() {
            let generation = self.driver.generation();
            let identity = self.identity_key.clone();
            let previous_hash = previous.as_ref().map(remote_member_projection_hash);
            let next_hash = remote_member_projection_hash(state);
            let mut cache = lock(&self.remote_state_cache);
            for subscription in subscriptions {
                if let Some(digest) = cache.get_mut(&(generation, identity.clone(), subscription)) {
                    if let Some(previous_hash) = previous_hash.as_ref() {
                        digest.write(previous_hash);
                    }
                    digest.write(&next_hash);
                }
            }
        }
        Ok(())
    }

    fn detach_stale_projection_document_unlocked(
        &self,
        record: &AuthoritativeRow,
        stale_id: &str,
        reroots: &mut Vec<crate::types::RetainedRevision>,
    ) -> Result<(), StorageError> {
        if self
            .read_pending_local_edit_unlocked(&record.table, stale_id)?
            .is_some()
        {
            self.materialize_dirty_head_for_row_unlocked(&record.table, stale_id)?;
            if let Some(archived_rev_id) = self.archive_current_rev_unlocked(
                &record.table,
                stale_id,
                ArchiveServerIds::default(),
                record.received_time,
            )? {
                reroots.push(crate::types::RetainedRevision {
                    table: record.table.clone(),
                    local_document_id: stale_id.to_owned(),
                    archived_rev_id,
                    server_rev_id: None,
                });
            }
        }
        self.rev_delete_current_unlocked(&record.table, stale_id)?;
        self.origin_delete_unlocked(
            OriginKind::RemoteProjection,
            &origin_key(&[record.table.as_bytes(), stale_id.as_bytes()]),
        )
    }

    /// Delete remap records that do not adopt: rows left under ids the mapping just detached
    /// are deleted (the same stale deletes an adopting record's batch carries).
    fn delete_stale_projection_rows_unlocked(
        &self,
        table: &str,
        stale_document_ids: &FxHashSet<String>,
    ) -> Result<Option<CommitResult>, StorageError> {
        if stale_document_ids.is_empty() {
            return Ok(None);
        }
        let runtime = self.runtime(table)?;
        let mut deletes = Vec::new();
        for stale_id in stale_document_ids {
            if self.row_has_pending_edit_unlocked(table, stale_id)? {
                continue;
            }
            let exists = self.driver.run_row(
                &runtime.read_sql,
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(stale_id.clone()),
                ],
                |_| Ok(()),
            )?;
            if exists.is_some() {
                deletes.push(crate::types::DeleteIn {
                    id: stale_id.clone(),
                    table: table.to_owned(),
                });
            }
        }
        if deletes.is_empty() {
            return Ok(None);
        }
        deletes.sort_by(|a, b| a.id.cmp(&b.id));
        let commit = self.commit_unlocked(
            &WriteBatch {
                deletes,
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )?;
        Ok(Some(commit))
    }

    /// True if the row has an un-pushed local edit. Such rows are dirty and must never be
    /// `projection_deleted`.
    fn row_has_pending_edit_unlocked(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<bool, StorageError> {
        let dirty = self.driver.run_row(
            sql::revisions::dirty_head_has(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(document_id.to_owned()),
            ],
            |_| Ok(()),
        )?;
        Ok(dirty.is_some())
    }

    fn read_pending_local_edit_unlocked(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<Option<PendingLocalEdit>, StorageError> {
        let head = self.read_dirty_head_unlocked(table, document_id)?;
        Ok(head.map(|head| PendingLocalEdit {
            base_root_id: head.base_root_id,
            base_node_id: head.base_node_id,
            base_projection_hash: head.base_projection_hash,
        }))
    }

    fn materialize_dirty_head_for_row_unlocked(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        let Some(head) = self.read_dirty_head_unlocked(table, document_id)? else {
            return Ok(());
        };
        self.materialize_dirty_head_state_unlocked(&head)
    }

    fn read_dirty_head_unlocked(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<Option<DirtyHead>, StorageError> {
        self.driver.run_row(
            sql::revisions::read_dirty_head(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(document_id.to_owned()),
            ],
            row_to_dirty_head,
        )
    }

    fn clear_pending_row_unlocked(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::revisions::delete_dirty_head(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(document_id.to_owned()),
            ],
        )?;
        Ok(())
    }

    /// Tombstone a server-deleted document: drop the current rev and projection,
    /// but KEEP archived/fork revs (inspectable until GC). Rev-scoped (BUG-3).
    fn rev_delete_current_unlocked(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        self.clear_current_rev_unlocked(table, document_id)?;
        self.clear_pending_row_unlocked(table, document_id)?;
        let params = || {
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(document_id.to_owned()),
            ]
        };
        self.driver
            .execute(sql::projections::delete_projection_row(), params())?;
        self.remote_subscription_state_cache_clear_unlocked();
        Ok(())
    }

    fn clear_current_rev_unlocked(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        let params = || {
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(document_id.to_owned()),
                text_value("main".to_owned()),
            ]
        };
        self.driver.execute(sql::revisions::delete_rev(), params())
    }

    fn read_rev_unlocked(&self, key: &RevKey) -> Result<Option<RevState>, StorageError> {
        let stored = self.driver.run_row(
            sql::revisions::read_rev(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(key.row.table.clone()),
                text_value(key.row.document_id.clone()),
                text_value(key.rev_id.clone()),
            ],
            row_to_rev_state,
        )?;
        if let Some(state) = stored {
            return Ok(Some(state));
        }
        if key.rev_id != "main" {
            return Ok(None);
        }
        let Some(projection) =
            self.remote_doc_read_unlocked(&key.row.table, &key.row.document_id)?
        else {
            return Ok(None);
        };
        if projection.current_rev_id != key.rev_id {
            return Ok(None);
        }
        let row = self.materialized_doc_row_unlocked(&key.row)?;
        let table = self.def(&key.row.table)?;
        Ok(Some(crate::crdt::projection_to_state(
            &key.row,
            Some(table.as_ref()),
            row.as_deref(),
            projection.updated_time,
        )?))
    }

    fn remote_doc_read_unlocked(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        self.driver.run_row(
            sql::projections::read_projection(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(local_document_id.to_owned()),
            ],
            |row| {
                Ok(RowHead {
                    local_document_id: local_document_id.to_owned(),
                    current_rev_id: text_at(row, 0)?,
                    projection_hash: text_at(row, 2)?,
                    server_document_id: text_at(row, 1)?,
                    current_root_id: optional_text_at(row, 3)?,
                    current_node_id: optional_text_at(row, 4)?,
                    server_base: optional_text_at(row, 5)?,
                    table: table.to_owned(),
                    server_row: optional_text_at(row, 6)?,
                    updated_time: int_at(row, 7)?,
                    logical_clock: real_at(row, 8)?,
                })
            },
        )
    }

    fn remote_projection_read_unlocked(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        self.driver.run_row(
            sql::projections::read_projection_head_by_server(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(server_document_id.to_owned()),
            ],
            |row| {
                Ok(RowHead {
                    table: table.to_owned(),
                    server_document_id: server_document_id.to_owned(),
                    local_document_id: text_at(row, 0)?,
                    current_rev_id: text_at(row, 1)?,
                    projection_hash: text_at(row, 2)?,
                    current_root_id: optional_text_at(row, 3)?,
                    current_node_id: optional_text_at(row, 4)?,
                    server_base: optional_text_at(row, 5)?,
                    server_row: optional_text_at(row, 6)?,
                    updated_time: int_at(row, 7)?,
                    logical_clock: real_at(row, 8)?,
                })
            },
        )
    }

    fn local_id_for_server_unlocked(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        Ok(self
            .driver
            .run_row(
                sql::replication::read_id_mapping_by_convex_id(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                    text_value(server_document_id.to_owned()),
                    text_value(
                        IdMappingContent::Deleted { convex_id: None }
                            .as_str()
                            .to_owned(),
                    ),
                ],
                |row| {
                    let mapping = row_to_id_mapping(row)?;
                    if is_local_document_id_for_table(table, &mapping.local_id)
                        && mapping.local_id != server_document_id
                    {
                        Ok(Some(mapping.local_id))
                    } else {
                        Ok(None)
                    }
                },
            )?
            .flatten())
    }

    fn projection_map_remote_id_unlocked(
        &self,
        table: &str,
        server_document_id: &str,
        proposed_local_document_id: Option<&str>,
        now_ms: i64,
    ) -> Result<ProjectionRemoteIdMapping, StorageError> {
        validate_ident(table)?;
        let (mapped_local_id, mapped_is_deleted) =
            match self.local_id_for_server_unlocked(table, server_document_id)? {
                Some(local_id) => (Some(local_id), false),
                None => (
                    self.deleted_local_id_for_server_unlocked(table, server_document_id)?,
                    true,
                ),
            };
        let proposed_local_id = proposed_local_document_id
            .filter(|id| is_local_document_id_for_table(table, id))
            .filter(|id| *id != server_document_id);
        let generated_local_id = remote_doc_id_encode(table, server_document_id);
        let local_id = match (mapped_local_id.as_deref(), proposed_local_id) {
            (Some(mapped), Some(proposed)) if mapped == generated_local_id => proposed.to_owned(),
            (Some(mapped), _) => mapped.to_owned(),
            (None, Some(proposed)) => proposed.to_owned(),
            (None, None) => generated_local_id,
        };
        let mut stale_document_ids = FxHashSet::default();
        if server_document_id != local_id {
            stale_document_ids.insert(server_document_id.to_owned());
        }
        for candidate in [mapped_local_id.as_deref(), proposed_local_document_id]
            .into_iter()
            .flatten()
        {
            if candidate != local_id {
                stale_document_ids.insert(candidate.to_owned());
            }
        }
        for stale_document_id in &stale_document_ids {
            self.crdt_lineage_rekey_unlocked(table, stale_document_id, &local_id)?;
            self.rekey_local_fields_unlocked(table, stale_document_id, &local_id)?;
            self.driver.execute(
                sql::replication::delete_id_mapping(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                    text_value(stale_document_id.clone()),
                ],
            )?;
        }
        let mapping = match mapped_local_id.as_deref() {
            Some(mapped) if mapped == local_id && mapped_is_deleted => IdMappingContent::Deleted {
                convex_id: Some(server_document_id.to_owned()),
            },
            _ => IdMappingContent::Mapped {
                convex_id: server_document_id.to_owned(),
            },
        };
        self.id_write_unlocked(&IdMapping {
            created_time: now_ms,
            local_id: local_id.clone(),
            mapping,
            table: table.to_owned(),
            updated_time: now_ms,
        })?;
        Ok(ProjectionRemoteIdMapping {
            local_id,
            stale_document_ids,
        })
    }

    fn rekey_local_fields_unlocked(
        &self,
        table: &str,
        from_id: &str,
        to_id: &str,
    ) -> Result<(), StorageError> {
        if from_id == to_id {
            return Ok(());
        }
        self.driver.execute(
            sql::crdt_state::rekey_local_fields(),
            vec![
                text_value(to_id.to_owned()),
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(from_id.to_owned()),
            ],
        )?;
        self.driver.execute(
            sql::crdt_state::delete_local_fields_row(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(from_id.to_owned()),
            ],
        )
    }

    fn deleted_local_id_for_server_unlocked(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        let mut local_id = None;
        self.driver.run_rows(
            sql::replication::read_deleted_id_mappings_by_convex_id(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(server_document_id.to_owned()),
            ],
            |row| {
                let mapping = row_to_id_mapping(row)?;
                if is_local_document_id_for_table(table, &mapping.local_id)
                    && mapping.local_id != server_document_id
                    && local_id.is_none()
                {
                    local_id = Some(mapping.local_id);
                }
                Ok(())
            },
        )?;
        Ok(local_id)
    }

    fn read_replica_for_identity_unlocked(
        &self,
        identity_key: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver.run_row(
            sql::replication::read_replica(),
            vec![text_value(identity_key.to_owned())],
            |row| blob_at(row, 0),
        )
    }

    fn read_replica_unlocked(&self) -> Result<Option<Vec<u8>>, StorageError> {
        self.read_replica_for_identity_unlocked(&self.identity_key.clone())
    }

    fn write_replica_for_identity_unlocked(
        &self,
        identity_key: &str,
        replica_id: [u8; 16],
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::replication::write_replica(),
            vec![
                text_value(identity_key.to_owned()),
                Value::Blob(replica_id.to_vec()),
            ],
        )
    }

    fn ensure_replica_for_identity_unlocked(
        &self,
        identity_key: &str,
    ) -> Result<[u8; 16], StorageError> {
        if let Some(bytes) = self.read_replica_for_identity_unlocked(identity_key)? {
            let replica_id = replica_id_from_bytes(&bytes)?;
            return Ok(replica_id);
        }
        let replica_id = create_replica_id()?;
        self.write_replica_for_identity_unlocked(identity_key, replica_id)?;
        Ok(replica_id)
    }

    fn ensure_replica_id_unlocked(&self) -> Result<[u8; 16], StorageError> {
        if let Some(replica_id) = *lock(&self.replica_id) {
            return Ok(replica_id);
        }
        let replica_id = self.ensure_replica_for_identity_unlocked(&self.identity_key.clone())?;
        *lock(&self.replica_id) = Some(replica_id);
        Ok(replica_id)
    }

    fn write_dirty_heads_for_batch_unlocked(
        &self,
        commit_seq: i64,
        batch: &WriteBatch,
    ) -> Result<(), StorageError> {
        let logical_clock = lock(&self.clock).now(wall_ms()?);
        let now_ms = logical_clock as i64;
        for doc_write in &batch.doc_writes {
            self.write_dirty_head_unlocked(
                &RowKey {
                    document_id: doc_write.id.clone(),
                    table: doc_write.table.clone(),
                },
                RowChangeOp::Write,
                commit_seq,
                now_ms,
                logical_clock,
                is_fresh_id(&batch.fresh_ids, &doc_write.table, &doc_write.id),
            )?;
        }
        for delete in &batch.deletes {
            self.write_dirty_head_unlocked(
                &RowKey {
                    document_id: delete.id.clone(),
                    table: delete.table.clone(),
                },
                RowChangeOp::Delete,
                commit_seq,
                now_ms,
                logical_clock,
                false,
            )?;
        }
        Ok(())
    }

    fn write_dirty_head_unlocked(
        &self,
        row: &RowKey,
        op: RowChangeOp,
        commit_seq: i64,
        now_ms: i64,
        logical_clock: f64,
        fresh: bool,
    ) -> Result<(), StorageError> {
        // The single funnel for both dirty-head statements, and the only writer of
        // `updated_commit_seq` — the term `max_commit_seq` takes from this table. Origin replay
        // reaches it with a sequence the allocator never handed out, so the note belongs here
        // rather than being inferred from the allocator.
        self.commit_seq_note_unlocked(commit_seq);
        if fresh {
            let result = self.driver.execute(
                sql::revisions::write_dirty_head_fresh(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(row.table.clone()),
                    text_value(row.document_id.clone()),
                    text_value(op.as_str().to_owned()),
                    Value::from_i64(commit_seq),
                    Value::from_i64(commit_seq),
                    Value::from_i64(now_ms),
                    Value::from_i64(now_ms),
                    Value::from_f64(logical_clock),
                ],
            );
            return result;
        }
        self.driver.execute(
            sql::revisions::write_dirty_head_from_projection(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(row.table.clone()),
                text_value(row.document_id.clone()),
                text_value(op.as_str().to_owned()),
                Value::from_i64(commit_seq),
                Value::from_i64(commit_seq),
                Value::from_i64(now_ms),
                Value::from_i64(now_ms),
                Value::from_f64(logical_clock),
                text_value(self.identity_key.clone()),
                text_value(row.table.clone()),
                text_value(row.document_id.clone()),
            ],
        )
    }

    pub fn dirty_heads_debug_read(&self) -> Result<Vec<DirtyHeadDebug>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let mut heads = Vec::new();
        self.driver.run_rows(
            sql::revisions::read_dirty_heads(),
            vec![text_value(self.identity_key.clone())],
            |row| {
                let head = row_to_dirty_head(row)?;
                heads.push(DirtyHeadDebug {
                    row: head.row,
                    op: head.change.op,
                    first_commit_seq: head.first_commit_seq,
                    updated_commit_seq: head.updated_commit_seq,
                    created_time: head.created_time,
                    updated_time: head.updated_time,
                    server_document_id: head.server_document_id,
                    base_projection_hash: head.base_projection_hash,
                    base_root_id: head.base_root_id,
                    base_node_id: head.base_node_id,
                    logical_clock: head.logical_clock,
                });
                Ok(())
            },
        )?;
        Ok(heads)
    }

    fn materialize_dirty_heads_unlocked(&self) -> Result<(), StorageError> {
        if !self.dirty_heads_has_unlocked()? {
            return Ok(());
        }
        self.transaction_begin_unlocked()?;
        let materialized = self.materialize_dirty_heads_in_tx_unlocked();
        match materialized {
            Ok(()) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(()),
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                Err(combine_rollback(e, rolled))
            }
        }
    }

    fn materialize_dirty_heads_in_tx_unlocked(&self) -> Result<(), StorageError> {
        let mut heads = Vec::new();
        self.driver.run_rows(
            sql::revisions::read_dirty_heads(),
            vec![text_value(self.identity_key.clone())],
            |row| {
                heads.push(row_to_dirty_head(row)?);
                Ok(())
            },
        )?;
        let mut start = 0usize;
        while start < heads.len() {
            let commit_seq = heads[start].first_commit_seq;
            let mut end = start + 1;
            while end < heads.len() && heads[end].first_commit_seq == commit_seq {
                end += 1;
            }
            self.materialize_dirty_head_commit_unlocked(&heads[start..end])?;
            start = end;
        }
        Ok(())
    }

    fn dirty_heads_has_unlocked(&self) -> Result<bool, StorageError> {
        let mut found = false;
        self.driver.run_rows_until(
            sql::revisions::dirty_heads_has(),
            vec![text_value(self.identity_key.clone())],
            |_| {
                found = true;
                Ok(ControlFlow::Break(()))
            },
        )?;
        Ok(found)
    }

    fn materialize_dirty_head_commit_unlocked(
        &self,
        heads: &[DirtyHead],
    ) -> Result<(), StorageError> {
        for head in heads {
            self.materialize_dirty_head_state_unlocked(head)?;
        }
        Ok(())
    }

    fn materialize_dirty_head_state_unlocked(&self, head: &DirtyHead) -> Result<(), StorageError> {
        let table_def = self.def(&head.row.table)?;
        let key = RevKey {
            rev_id: "main".to_owned(),
            row: head.row.clone(),
        };
        let projection = match head.change.op {
            RowChangeOp::Write => {
                let Some(row) = self.materialized_doc_row_unlocked(&head.row)? else {
                    return Ok(());
                };
                Some(durable_doc_data(&table_def, &row, &[])?)
            }
            RowChangeOp::Delete => None,
        };
        let existing = self.read_rev_unlocked(&key)?;
        if let Some(existing) = existing.as_ref() {
            let current = crate::crdt::rev_doc_read(existing, &head.row.document_id)?;
            if current == projection {
                return Ok(());
            }
        }
        let state = crate::crdt::projection_to_state(
            &head.row,
            Some(table_def.as_ref()),
            projection.as_deref(),
            head.updated_time,
        )?;
        self.rev_checkpoint_write_unlocked(&state, head.updated_time)?;
        Ok(())
    }

    fn materialized_doc_row_unlocked(&self, row: &RowKey) -> Result<Option<String>, StorageError> {
        self.doc_read_unlocked(&row.table, &row.document_id)
    }

    /// Build an application row at the read boundary from ordinary row fields and causal bytes.
    fn materialize_crdt_row_unlocked(
        &self,
        table: &TableDef,
        id: &str,
        stored: &str,
    ) -> Result<String, StorageError> {
        if table.crdt_fields.is_empty() {
            return Ok(stored.to_owned());
        }
        let row = parse_json_row(stored)?;
        if !row.is_object() {
            return Err(StorageError::Decode {
                expected: "stored document JSON object",
                index: 0,
                got: stored.chars().take(16).collect(),
            });
        }
        let mut row = crate::types::CrdtProjectedValue::from_json(row);
        for field in &table.crdt_fields {
            let Some(value) =
                self.crdt_repository_value_unlocked(&table.name, id, &field.field, field.kind)?
            else {
                // A required field with no causal state reads as its kind's empty value. A value
                // already at the path is the retained plain seed the rule leaves
                // behind, and overwriting it would lose the value the first local edit seeds from.
                let object = row.as_json().as_object().expect("row was checked");
                if !field.optional && map_json_path(object, &field.field).is_none() {
                    let empty = crate::crdt::crdt_doc_value(&CrdtField::default(), field.kind)?;
                    let object = row.as_json_mut().as_object_mut().expect("row was checked");
                    set_json_path(object, &field.field, empty);
                }
                continue;
            };
            let object = row.as_json_mut().as_object_mut().expect("row was checked");
            set_json_path(object, &field.field, value);
        }
        Ok(row.into_json())
    }

    fn crdt_repository_value_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        kind: crate::types::CrdtFieldKind,
    ) -> Result<Option<serde_json::Value>, StorageError> {
        let Some(manifest) = self.crdt_manifest_read_unlocked(table, row_id, field)? else {
            return Ok(None);
        };
        if manifest.kind != kind {
            return Err(StorageError::Unsatisfiable(
                "CRDT field kind does not match its manifest".to_owned(),
            ));
        }
        let key = crdt_hydrated_field_key(&manifest);
        if let Some(doc) = lock(&self.hydrated_field_cache).get_mut(&key) {
            return crate::crdt::crdt_doc_value(doc, kind).map(Some);
        }
        let (doc, bytes) = self.crdt_repository_hydrate_unlocked(&manifest)?;
        let value = crate::crdt::crdt_doc_value(&doc, kind)?;
        lock(&self.hydrated_field_cache).insert(key, doc, bytes);
        Ok(Some(value))
    }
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

impl EmbeddedStore {
    pub fn id_write(&self, mapping: &IdMapping) -> Result<(), StorageError> {
        validate_ident(&mapping.table)?;
        let _guard = lock(&self.operation_lock);
        self.validate_id_mapping_table(&mapping.table)?;
        self.transaction_unlocked(|| {
            self.id_write_unlocked(mapping)?;
            self.origin_id_mapping_write_unlocked(mapping)
        })
    }

    fn id_write_unlocked(&self, mapping: &IdMapping) -> Result<(), StorageError> {
        self.driver.execute(
            sql::replication::write_id_mapping(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(mapping.table.clone()),
                text_value(mapping.local_id.clone()),
                mapping
                    .convex_id()
                    .map_or(Value::Null, |id| text_value(id.to_owned())),
                text_value(mapping.mapping.as_str().to_owned()),
                Value::from_i64(mapping.created_time),
                Value::from_i64(mapping.updated_time),
            ],
        )
    }

    pub fn id_read(&self, table: &str, local_id: &str) -> Result<Option<IdMapping>, StorageError> {
        validate_ident(table)?;
        let _guard = lock(&self.operation_lock);
        self.validate_id_mapping_table(table)?;
        self.id_read_unlocked(table, local_id)
    }

    pub fn id_local_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        validate_ident(table)?;
        let _guard = lock(&self.operation_lock);
        self.validate_id_mapping_table(table)?;
        self.local_id_for_server_unlocked(table, server_document_id)
    }

    fn id_read_unlocked(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMapping>, StorageError> {
        self.driver.run_row(
            sql::replication::read_id_mapping(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(local_id.to_owned()),
            ],
            row_to_id_mapping,
        )
    }

    pub fn id_page_read(&self, table: &str) -> Result<Vec<IdMapping>, StorageError> {
        validate_ident(table)?;
        let mut out = Vec::new();
        let _guard = lock(&self.operation_lock);
        self.validate_id_mapping_table(table)?;
        self.driver.run_rows(
            sql::replication::read_id_mappings(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
            ],
            |row| {
                out.push(row_to_id_mapping(row)?);
                Ok(())
            },
        )?;
        Ok(out)
    }

    pub fn id_delete(&self, table: &str, local_id: &str) -> Result<(), StorageError> {
        validate_ident(table)?;
        let _guard = lock(&self.operation_lock);
        self.validate_id_mapping_table(table)?;
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::replication::delete_id_mapping(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                    text_value(local_id.to_owned()),
                ],
            )?;
            self.origin_delete_unlocked(
                OriginKind::IdMapping,
                &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
            )
        })
    }

    pub fn file_meta_write(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.file_meta_write_unlocked(metadata)
    }

    fn file_meta_write_unlocked(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        self.driver.execute(
            sql::assets::write_file(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(metadata.storage_id.clone()),
                text_value(metadata.sha256.clone()),
                Value::from_i64(metadata.size),
                metadata
                    .content_type
                    .clone()
                    .map_or(Value::Null, text_value),
                metadata.source.clone().map_or(Value::Null, text_value),
                Value::from_i64(metadata.created_time),
                Value::from_i64(metadata.updated_time),
            ],
        )
    }

    pub fn file_read(&self, storage_id: &str) -> Result<Option<FileMetadata>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.run_row(
            sql::assets::read_file(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(storage_id.to_owned()),
            ],
            row_to_file_metadata,
        )
    }

    pub fn file_delete(&self, storage_id: &str) -> Result<(), StorageError> {
        let now = wall_ms()? as i64;
        let _guard = lock(&self.operation_lock);
        let existing = self.driver.run_row(
            sql::replication::read_id_mapping(),
            vec![
                text_value(self.identity_key.clone()),
                text_value("_storage".to_owned()),
                text_value(storage_id.to_owned()),
            ],
            row_to_id_mapping,
        )?;
        let deleted = IdMapping {
            table: "_storage".to_owned(),
            local_id: storage_id.to_owned(),
            mapping: IdMappingContent::Deleted {
                convex_id: existing
                    .as_ref()
                    .and_then(|mapping| mapping.convex_id().map(str::to_owned)),
            },
            created_time: existing
                .as_ref()
                .map_or(now, |mapping| mapping.created_time),
            updated_time: now,
        };
        self.transaction_begin_unlocked()?;
        let written: Result<(), StorageError> = (|| {
            self.driver.execute(
                sql::ledger::delete_blob(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(storage_id.to_owned()),
                ],
            )?;
            self.driver.execute(
                sql::assets::delete_file(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(storage_id.to_owned()),
                ],
            )?;
            self.driver.execute(
                sql::assets::delete_upload(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(storage_id.to_owned()),
                ],
            )?;
            self.id_write_unlocked(&deleted)?;
            self.origin_delete_unlocked(OriginKind::Blob, storage_id.as_bytes())?;
            self.origin_delete_unlocked(OriginKind::Upload, storage_id.as_bytes())?;
            self.origin_id_mapping_write_unlocked(&deleted)
        })();
        match written {
            Ok(()) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(()),
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                Err(combine_rollback(e, rolled))
            }
        }
    }

    pub fn upload_write(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.upload_write_unlocked(upload)?;
            self.origin_upload_write_unlocked(upload)
        })
    }

    fn upload_write_unlocked(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        self.driver.execute(
            sql::assets::write_upload(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(upload.local_storage_id.clone()),
                text_value(upload.sha256.clone()),
                Value::from_i64(upload.size),
                upload.content_type.clone().map_or(Value::Null, text_value),
                text_value(upload.lease.as_str().to_owned()),
                upload
                    .lease
                    .owner()
                    .map_or(Value::Null, |owner| text_value(owner.to_owned())),
                upload
                    .lease
                    .lease_until()
                    .map_or(Value::Null, Value::from_i64),
                Value::from_i64(upload.created_time),
                Value::from_i64(upload.updated_time),
            ],
        )
    }

    pub fn file_write(&self, input: &FileStore) -> Result<(), StorageError> {
        let now = input.metadata.updated_time;
        let mapping = IdMapping {
            table: "_storage".to_owned(),
            local_id: input.metadata.storage_id.clone(),
            mapping: IdMappingContent::Local,
            created_time: input.metadata.created_time,
            updated_time: now,
        };
        let upload = PendingUpload {
            local_storage_id: input.metadata.storage_id.clone(),
            sha256: input.metadata.sha256.clone(),
            size: input.metadata.size,
            content_type: input.metadata.content_type.clone(),
            lease: UploadLease::Pending,
            created_time: input.metadata.created_time,
            updated_time: now,
        };

        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        let written: Result<(), StorageError> = (|| {
            self.driver.execute(
                sql::ledger::write_blob(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(input.metadata.storage_id.clone()),
                    Value::Blob(input.bytes.clone()),
                ],
            )?;
            self.file_meta_write_unlocked(&input.metadata)?;
            self.id_write_unlocked(&mapping)?;
            self.upload_write_unlocked(&upload)?;
            self.origin_blob_write_unlocked(input)?;
            self.origin_id_mapping_write_unlocked(&mapping)?;
            self.origin_upload_write_unlocked(&upload)
        })();
        match written {
            Ok(()) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(()),
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                Err(combine_rollback(e, rolled))
            }
        }
    }

    pub fn upload_read(&self) -> Result<Vec<PendingUpload>, StorageError> {
        let mut out = Vec::new();
        let _guard = lock(&self.operation_lock);
        self.driver.run_rows(
            sql::assets::read_uploads(),
            vec![text_value(self.identity_key.clone())],
            |row| {
                out.push(row_to_pending_upload(row)?);
                Ok(())
            },
        )?;
        Ok(out)
    }

    pub fn upload_has_pending(&self) -> Result<bool, StorageError> {
        let _guard = lock(&self.operation_lock);
        Ok(self
            .driver
            .run_row(
                sql::assets::uploads_has(),
                vec![text_value(self.identity_key.clone())],
                |_row| Ok(()),
            )?
            .is_some())
    }

    #[allow(clippy::too_many_lines)]
    pub fn upload_lease_write(
        &self,
        args: UploadLeaseWrite,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| match args {
            UploadLeaseWrite::Claimed {
                local_storage_id: None,
                owner,
                now_ms,
                lease_until,
            } => {
                let candidate = self.driver.run_row(
                    sql::assets::upload_lease_pending_read(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(UploadLease::PENDING.to_owned()),
                        Value::from_i64(now_ms),
                        Value::from_i64(1),
                    ],
                    row_to_pending_upload,
                )?;
                let Some(candidate) = candidate else {
                    return Ok(None);
                };
                self.driver.execute(
                    sql::assets::upload_lease_next_claimed_write(),
                    vec![
                        text_value(UploadLease::CLAIMED.to_owned()),
                        text_value(owner.clone()),
                        Value::from_i64(lease_until),
                        Value::from_i64(now_ms),
                        text_value(self.identity_key.clone()),
                        text_value(candidate.local_storage_id.clone()),
                        text_value(UploadLease::PENDING.to_owned()),
                        Value::from_i64(now_ms),
                    ],
                )?;
                if self.driver.changes() == 0 {
                    return Ok(None);
                }
                let updated = PendingUpload {
                    lease: UploadLease::Claimed { owner, lease_until },
                    updated_time: now_ms,
                    ..candidate
                };
                self.origin_upload_write_unlocked(&updated)?;
                Ok(Some(updated))
            }
            UploadLeaseWrite::Pending {
                local_storage_id,
                owner,
                now_ms,
            } => {
                self.driver.execute(
                    sql::assets::upload_lease_pending_write(),
                    vec![
                        text_value(UploadLease::PENDING.to_owned()),
                        Value::from_i64(now_ms),
                        text_value(self.identity_key.clone()),
                        text_value(local_storage_id.clone()),
                        text_value(owner),
                    ],
                )?;
                if let Some(updated) = self.driver.run_row(
                    sql::assets::read_upload(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(local_storage_id),
                    ],
                    row_to_pending_upload,
                )? {
                    self.origin_upload_write_unlocked(&updated)?;
                }
                Ok(None)
            }
            UploadLeaseWrite::Claimed {
                local_storage_id: Some(local_storage_id),
                owner,
                now_ms,
                lease_until,
            } => {
                let row = self.driver.run_row(
                    sql::assets::read_upload(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(local_storage_id.clone()),
                    ],
                    row_to_pending_upload,
                )?;
                self.driver.execute(
                    sql::assets::upload_lease_claimed_write(),
                    vec![
                        Value::from_i64(lease_until),
                        Value::from_i64(now_ms),
                        text_value(self.identity_key.clone()),
                        text_value(local_storage_id),
                        text_value(owner.clone()),
                        text_value(UploadLease::CLAIMED.to_owned()),
                    ],
                )?;
                if self.driver.changes() == 0 {
                    return Ok(None);
                }
                let updated = row.map(|row| PendingUpload {
                    lease: UploadLease::Claimed { owner, lease_until },
                    updated_time: now_ms,
                    ..row
                });
                if let Some(updated) = &updated {
                    self.origin_upload_write_unlocked(updated)?;
                }
                Ok(updated)
            }
        })
    }

    pub fn upload_delete(&self, local_storage_id: &str) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::assets::delete_upload(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(local_storage_id.to_owned()),
                ],
            )?;
            self.origin_delete_unlocked(OriginKind::Upload, local_storage_id.as_bytes())
        })
    }

    pub fn upload_complete(
        &self,
        local_storage_id: &str,
        owner: &str,
        convex_id: &str,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        if convex_id.is_empty() {
            return Err(StorageError::Unsatisfiable(
                "upload completion requires a hosted _storage id".to_owned(),
            ));
        }

        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        let written: Result<bool, StorageError> = (|| {
            let existing = self.driver.run_row(
                sql::replication::read_id_mapping(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value("_storage".to_owned()),
                    text_value(local_storage_id.to_owned()),
                ],
                row_to_id_mapping,
            )?;
            self.driver.execute(
                sql::assets::complete_upload(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(local_storage_id.to_owned()),
                    text_value(owner.to_owned()),
                    text_value(UploadLease::CLAIMED.to_owned()),
                ],
            )?;
            let completed = self.driver.changes() > 0;
            if completed {
                let mapping = IdMapping {
                    table: "_storage".to_owned(),
                    local_id: local_storage_id.to_owned(),
                    mapping: IdMappingContent::Mapped {
                        convex_id: convex_id.to_owned(),
                    },
                    created_time: existing
                        .as_ref()
                        .map_or(now_ms, |mapping| mapping.created_time),
                    updated_time: now_ms,
                };
                self.id_write_unlocked(&mapping)?;
                self.origin_id_mapping_write_unlocked(&mapping)?;
                self.origin_delete_unlocked(OriginKind::Upload, local_storage_id.as_bytes())?;
            }
            Ok(completed)
        })();
        match written {
            Ok(completed) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(completed),
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                Err(combine_rollback(e, rolled))
            }
        }
    }

    pub fn schedule_write(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.schedule_write_unlocked(job)?;
            self.origin_schedule_write_unlocked(job)
        })
    }

    fn schedule_write_unlocked(&self, job: &ScheduledJob) -> Result<(), StorageError> {
        self.driver.execute(
            sql::schedules::write_schedule(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(job.job_id.clone()),
                text_value(job.kind.as_str().to_owned()),
                text_value(job.name.clone()),
                text_value(job.args.clone()),
                Value::from_i64(job.due_time),
                text_value(job.state.as_str().to_owned()),
                job.state.lease_until().map_or(Value::Null, Value::from_i64),
                Value::from_i64(job.created_time),
                Value::from_i64(job.updated_time),
            ],
        )
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn schedule_lease_read(&self, now_ms: i64) -> Result<Vec<ScheduledJob>, StorageError> {
        let mut out = Vec::new();
        let _guard = lock(&self.operation_lock);
        self.driver.run_rows(
            sql::schedules::schedule_lease_read(),
            schedule_lease_params(&self.identity_key.clone(), now_ms),
            |row| {
                out.push(row_to_scheduled_job(row)?);
                Ok(())
            },
        )?;
        Ok(out)
    }

    /// The next instant the scheduler pump has anything to do: the earliest `due_time` still
    /// pending, or the earliest expiring lease of a running job, whichever comes first. `None`
    /// means no job is actionable and the pump can park.
    ///
    /// This exists so the pump stops reading the whole table to learn one timestamp. Terminal rows
    /// are never removed — they are durable status the devtools scheduler view and the remote
    /// completion path both read — so the table only grows, and a full read made every pump cycle
    /// cost the store's whole scheduling history while holding the global operation lock.
    /// Both statements seek `ix__embedded_schedules__by_state_due`, so the cost tracks the
    /// actionable set rather than the lifetime job count.
    ///
    /// A running lease answers one millisecond after it expires, matching `schedule_lease_read`,
    /// which reclaims a lease only once `lease_until_ms` is strictly behind the clock.
    pub fn schedule_wake_read(&self) -> Result<Option<i64>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let pending = self.schedule_next_bound_unlocked(
            sql::schedules::schedule_next_state_due(),
            ScheduledState::PENDING,
        )?;
        let running = self
            .schedule_next_bound_unlocked(
                sql::schedules::schedule_next_state_lease(),
                ScheduledState::RUNNING,
            )?
            .map(|lease| lease.saturating_add(1));
        Ok(match (pending, running) {
            (Some(pending), Some(running)) => Some(pending.min(running)),
            (pending, running) => pending.or(running),
        })
    }

    fn schedule_next_bound_unlocked(
        &self,
        statement: &str,
        state: &str,
    ) -> Result<Option<i64>, StorageError> {
        self.driver
            .run_row(
                statement,
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(state.to_owned()),
                ],
                |row| optional_int_at(row, 0),
            )
            .map(Option::flatten)
    }

    pub fn schedule_read(&self) -> Result<Vec<ScheduledJob>, StorageError> {
        let mut out = Vec::new();
        let _guard = lock(&self.operation_lock);
        self.driver.run_rows(
            sql::schedules::read_schedules(),
            vec![text_value(self.identity_key.clone())],
            |row| {
                out.push(row_to_scheduled_job(row)?);
                Ok(())
            },
        )?;
        Ok(out)
    }

    pub fn schedule_lease_write(&self, now_ms: i64) -> Result<Option<ScheduledJob>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            let mut candidates = Vec::new();
            self.driver.run_rows(
                sql::schedules::schedule_lease_read(),
                schedule_lease_params(&self.identity_key.clone(), now_ms),
                |row| {
                    candidates.push(row_to_scheduled_job(row)?);
                    Ok(())
                },
            )?;
            let lease_until = now_ms.saturating_add(SCHEDULE_LEASE_MS);
            for candidate in candidates {
                self.driver.execute(
                    sql::schedules::write_schedule_lease(),
                    vec![
                        text_value(ScheduledState::RUNNING.to_owned()),
                        Value::from_i64(now_ms),
                        Value::from_i64(lease_until),
                        text_value(self.identity_key.clone()),
                        text_value(candidate.job_id.clone()),
                        text_value(ScheduledState::PENDING.to_owned()),
                        Value::from_i64(now_ms),
                        text_value(ScheduledState::RUNNING.to_owned()),
                        Value::from_i64(now_ms),
                    ],
                )?;
                if self.driver.changes() > 0 {
                    let updated = ScheduledJob {
                        state: ScheduledState::Running { lease_until },
                        updated_time: now_ms,
                        ..candidate
                    };
                    self.origin_schedule_write_unlocked(&updated)?;
                    return Ok(Some(updated));
                }
            }
            Ok(None)
        })
    }

    pub fn schedule_complete(
        &self,
        job_id: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        if let Some(job) = self.schedule_state(
            job_id,
            ScheduledState::RUNNING,
            ScheduledState::Complete,
            now_ms,
        )? {
            return Ok(Some(job));
        }
        self.schedule_state(
            job_id,
            ScheduledState::PENDING,
            ScheduledState::Complete,
            now_ms,
        )
    }

    fn schedule_remote_complete_unlocked(
        &self,
        mappings: &[crate::types::RemoteScheduleMapping],
        now_ms: i64,
    ) -> Result<Vec<ScheduledJob>, StorageError> {
        let table = "_scheduled_functions";
        let mut completed = Vec::with_capacity(mappings.len());
        for mapping in mappings {
            let job_id = &mapping.local_id;
            let convex_id = &mapping.server_id;
            let existing_mapping = self.id_read_unlocked(table, job_id)?;
            if let Some(mapping) = &existing_mapping {
                if mapping.convex_id() != Some(convex_id) {
                    return Err(StorageError::Unsatisfiable(
                        "local schedule id is already bound to a different hosted id".to_owned(),
                    ));
                }
            }

            let current = self.driver.run_row(
                sql::schedules::read_schedule(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(job_id.clone()),
                ],
                row_to_scheduled_job,
            )?;
            let Some(current) = current else {
                return Err(StorageError::Unsatisfiable(
                    "remote schedule completion references an unknown local job".to_owned(),
                ));
            };
            match &current.state {
                ScheduledState::Pending | ScheduledState::Running { .. } => {
                    self.driver.execute(
                        sql::schedules::write_schedule_state(),
                        vec![
                            text_value(ScheduledState::Complete.as_str().to_owned()),
                            Value::from_i64(now_ms),
                            Value::Null,
                            text_value(self.identity_key.clone()),
                            text_value(job_id.clone()),
                            text_value(current.state.as_str().to_owned()),
                        ],
                    )?;
                    if self.driver.changes() == 0 {
                        return Err(StorageError::Unsatisfiable(
                            "remote schedule state changed during completion".to_owned(),
                        ));
                    }
                }
                ScheduledState::Complete if existing_mapping.is_some() => {}
                ScheduledState::Canceled => {}
                _ => {
                    return Err(StorageError::Unsatisfiable(format!(
                        "cannot remotely complete schedule in {} state",
                        current.state.as_str()
                    )));
                }
            }

            if existing_mapping.is_none() {
                let mapping = IdMapping {
                    table: table.to_owned(),
                    local_id: job_id.clone(),
                    mapping: IdMappingContent::Mapped {
                        convex_id: convex_id.clone(),
                    },
                    created_time: now_ms,
                    updated_time: now_ms,
                };
                self.id_write_unlocked(&mapping)?;
                self.origin_id_mapping_write_unlocked(&mapping)?;
            }
            let job = self
                .driver
                .run_row(
                    sql::schedules::read_schedule(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(job_id.clone()),
                    ],
                    row_to_scheduled_job,
                )?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("completed remote schedule disappeared".to_owned())
                })?;
            self.origin_schedule_write_unlocked(&job)?;
            completed.push(job);
        }
        Ok(completed)
    }

    pub fn schedule_fail(
        &self,
        job_id: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        if let Some(job) = self.schedule_state(
            job_id,
            ScheduledState::RUNNING,
            ScheduledState::Failed,
            now_ms,
        )? {
            return Ok(Some(job));
        }
        self.schedule_state(
            job_id,
            ScheduledState::PENDING,
            ScheduledState::Failed,
            now_ms,
        )
    }

    fn schedule_fail_unlocked(
        &self,
        job_id: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        if let Some(job) = self.schedule_state_unlocked(
            job_id,
            ScheduledState::RUNNING,
            ScheduledState::Failed,
            now_ms,
        )? {
            self.origin_schedule_write_unlocked(&job)?;
            return Ok(Some(job));
        }
        let job = self.schedule_state_unlocked(
            job_id,
            ScheduledState::PENDING,
            ScheduledState::Failed,
            now_ms,
        )?;
        if let Some(job) = &job {
            self.origin_schedule_write_unlocked(job)?;
        }
        Ok(job)
    }

    pub fn schedule_cancel(
        &self,
        job_id: &str,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        if let Some(job) = self.schedule_state(
            job_id,
            ScheduledState::PENDING,
            ScheduledState::Canceled,
            now_ms,
        )? {
            return Ok(Some(job));
        }
        if self
            .id_read("_scheduled_functions", job_id)?
            .and_then(|mapping| mapping.convex_id().map(str::to_owned))
            .is_some()
        {
            return self.schedule_state(
                job_id,
                ScheduledState::COMPLETE,
                ScheduledState::Canceled,
                now_ms,
            );
        }
        Ok(None)
    }

    fn schedule_state(
        &self,
        job_id: &str,
        expected: &str,
        state: ScheduledState,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            let updated = self.schedule_state_unlocked(job_id, expected, state, now_ms)?;
            if let Some(updated) = &updated {
                self.origin_schedule_write_unlocked(updated)?;
            }
            Ok(updated)
        })
    }

    fn schedule_state_unlocked(
        &self,
        job_id: &str,
        expected: &str,
        state: ScheduledState,
        now_ms: i64,
    ) -> Result<Option<ScheduledJob>, StorageError> {
        self.driver.execute(
            sql::schedules::write_schedule_state(),
            vec![
                text_value(state.as_str().to_owned()),
                Value::from_i64(now_ms),
                Value::Null,
                text_value(self.identity_key.clone()),
                text_value(job_id.to_owned()),
                text_value(expected.to_owned()),
            ],
        )?;
        if self.driver.changes() == 0 {
            return Ok(None);
        }
        self.driver.run_row(
            sql::schedules::read_schedule(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(job_id.to_owned()),
            ],
            row_to_scheduled_job,
        )
    }

    /// The sole allocator of a commit sequence. Every sequence it hands out is noted, so the
    /// durable mark covers what was allocated rather than only what reached a row: an allocation
    /// whose commit row is suppressed (`CommitOptions::is_local`) still names a position the
    /// dirty head and any later ledger row refer to.
    fn reserve_commit_seq_unlocked(&self) -> Result<i64, StorageError> {
        let key = self.commit_seq_key.clone();
        let next = if let Some(max_seq) = lock(&COMMIT_SEQ_CACHE).get_mut(&key) {
            *max_seq += 1;
            *max_seq
        } else {
            let next = self.commit_seq_high_unlocked()? + 1;
            lock(&COMMIT_SEQ_CACHE).insert(key, next);
            next
        };
        self.commit_seq_note_unlocked(next);
        Ok(next)
    }

    fn observe_commit_seq(&self, commit_seq: i64) {
        let mut cache = lock(&COMMIT_SEQ_CACHE);
        let entry = cache.entry(self.commit_seq_key.clone()).or_insert(0);
        if commit_seq > *entry {
            *entry = commit_seq;
        }
    }

    fn observe_commit_results(&self, commits: &[CommitResult]) {
        if let Some(max_seq) = commits.iter().map(|commit| commit.commit_seq).max() {
            self.observe_commit_seq(max_seq);
        }
    }

    fn reset_commit_seq_cache(&self, max_seq: i64) {
        lock(&COMMIT_SEQ_CACHE).insert(self.commit_seq_key.clone(), max_seq);
    }

    fn write_commit_unlocked(
        &self,
        changed_tables: Vec<String>,
        changes: Vec<RowChange>,
        options: &CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        let commit_seq = self.reserve_commit_seq_unlocked()?;
        let mut commit_existing_mutation = false;
        let mut terminal_mutation_call = None;
        if let Some(mutation_id) = options.mutation_id() {
            if let Some(call) = self.take_absent_mutation_call(mutation_id, options) {
                terminal_mutation_call = Some(call);
            } else if options.mutation_is_fresh() {
                terminal_mutation_call =
                    Some(require_terminal_mutation_call(options, mutation_id)?);
            } else {
                match self.mutation_record_unlocked(mutation_id)? {
                    Some(record) if record.status == MutationStatus::Accepted => {
                        commit_existing_mutation = true;
                    }
                    Some(record) => {
                        return Err(StorageError::Unsatisfiable(format!(
                            "mutation id {mutation_id} cannot commit from {:?}",
                            record.status
                        )));
                    }
                    None => {
                        terminal_mutation_call =
                            Some(require_terminal_mutation_call(options, mutation_id)?);
                    }
                }
            }
        }
        let write_commit_row = !options.is_local();
        if write_commit_row {
            self.driver.execute(
                sql::ledger::write_commit(),
                [
                    text_value(self.identity_key.clone()),
                    Value::from_i64(commit_seq),
                    text_value(
                        match options.source {
                            CommitSource::Remote => "remote",
                            CommitSource::Device => "device",
                            CommitSource::Local => "local",
                        }
                        .to_owned(),
                    ),
                    options
                        .mutation_id()
                        .map_or(Value::Null, |value| text_value(value.to_owned())),
                    text_value(changed_tables.join("\n")),
                ],
            )?;
        }
        if let Some(mutation_id) = options.mutation_id() {
            if commit_existing_mutation {
                self.driver.execute(
                    sql::ledger::commit_mutation(),
                    [
                        text_value(MutationStatus::Committed.as_str().to_owned()),
                        options
                            .mutation_result()
                            .map_or(Value::Null, |value| text_value(value.to_owned())),
                        Value::from_i64(commit_seq),
                        text_value(self.identity_key.clone()),
                        text_value(mutation_id.to_owned()),
                        text_value(MutationStatus::Accepted.as_str().to_owned()),
                    ],
                )?;
                if self.driver.changes() == 0 {
                    return Err(StorageError::Unsatisfiable(format!(
                        "mutation id {mutation_id} was not accepted when committed"
                    )));
                }
            } else {
                let (name, args) = terminal_mutation_call.take().ok_or_else(|| {
                    StorageError::Unsatisfiable(format!(
                        "mutation id {mutation_id} was committed before mutation_write"
                    ))
                })?;
                self.driver.execute(
                    sql::ledger::write_committed_mutation_ok(),
                    [
                        text_value(self.identity_key.clone()),
                        text_value(mutation_id.to_owned()),
                        text_value(name),
                        text_value(args),
                        text_value(MutationStatus::Committed.as_str().to_owned()),
                        options
                            .mutation_result()
                            .map_or(Value::Null, |value| text_value(value.to_owned())),
                        Value::from_i64(commit_seq),
                    ],
                )?;
            }
        }
        Ok(CommitResult {
            commit_seq,
            commit_ts: None,
            changed_tables,
            changes,
            crdt_ops: Vec::new(),
        })
    }

    fn commit_has_unlocked(&self, commit_seq: i64) -> Result<bool, StorageError> {
        let found = self.driver.run_row(
            sql::ledger::commit_has(),
            vec![
                text_value(self.identity_key.clone()),
                Value::from_i64(commit_seq),
            ],
            |_| Ok(()),
        )?;
        if found.is_some() {
            return Ok(true);
        }
        let dirty = self.driver.run_row(
            sql::ledger::dirty_head_commit_has(),
            vec![
                text_value(self.identity_key.clone()),
                Value::from_i64(commit_seq),
            ],
            |_| Ok(()),
        )?;
        if dirty.is_some() {
            return Ok(true);
        }
        let mutation = self.driver.run_row(
            sql::ledger::mutation_commit_has(),
            vec![
                text_value(self.identity_key.clone()),
                Value::from_i64(commit_seq),
            ],
            |_| Ok(()),
        )?;
        Ok(mutation.is_some())
    }

    fn mutation_record_unlocked(
        &self,
        mutation_id: &str,
    ) -> Result<Option<MutationRecord>, StorageError> {
        self.driver.run_row(
            sql::ledger::read_mutation(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(mutation_id.to_owned()),
            ],
            row_to_mutation_record,
        )
    }

    fn mutation_call_unlocked(
        &self,
        mutation_id: &str,
    ) -> Result<Option<MutationCall>, StorageError> {
        self.driver.run_row(
            sql::ledger::read_mutation_call(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(mutation_id.to_owned()),
            ],
            |row| {
                Ok(MutationCall {
                    mutation_id: mutation_id.to_owned(),
                    name: text_at(row, 0)?,
                    args: text_at(row, 1)?,
                })
            },
        )
    }

    fn remember_absent_mutation(&self, call: &MutationCall) -> Result<(), StorageError> {
        let mut absent = lock(&self.absent_mutations);
        if let Some(existing) = absent.get(&call.mutation_id) {
            if existing.name != call.name || existing.args != call.args {
                return Err(StorageError::Unsatisfiable(format!(
                    "mutation id {} was reused with a different call",
                    call.mutation_id
                )));
            }
            return Ok(());
        }
        absent.insert(call.mutation_id.clone(), call.clone());
        Ok(())
    }

    fn clear_absent_mutation(&self, mutation_id: &str) {
        lock(&self.absent_mutations).remove(mutation_id);
    }

    fn take_absent_mutation_call(
        &self,
        mutation_id: &str,
        options: &CommitOptions,
    ) -> Option<(String, String)> {
        let mut absent = lock(&self.absent_mutations);
        let absent_call = absent.get(mutation_id)?;
        let terminal_call = options.terminal_call()?;
        if absent_call.name != terminal_call.name || absent_call.args != terminal_call.args {
            return None;
        }
        let call = absent.remove(mutation_id)?;
        Some((call.name, call.args))
    }

    fn take_absent_mutation_call_for_fail(&self, mutation_id: &str) -> Option<(String, String)> {
        let mut absent = lock(&self.absent_mutations);
        let call = absent.remove(mutation_id)?;
        Some((call.name, call.args))
    }

    fn ensure_mutation_call_matches_unlocked(
        &self,
        call: &MutationCall,
    ) -> Result<(), StorageError> {
        let existing = self.driver.run_row(
            sql::ledger::read_mutation_call(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(call.mutation_id.clone()),
            ],
            |row| Ok((text_at(row, 0)?, text_at(row, 1)?)),
        )?;
        let Some((existing_name, existing_args)) = existing else {
            return Err(StorageError::Decode {
                expected: "mutation call",
                index: 0,
                got: "missing row".to_owned(),
            });
        };
        if existing_name == call.name && existing_args == call.args {
            return Ok(());
        }
        Err(StorageError::Unsatisfiable(format!(
            "mutation id {} was reused with a different call",
            call.mutation_id
        )))
    }

    fn def(&self, table: &str) -> Result<Arc<TableDef>, StorageError> {
        self.runtime(table).map(|table| table.def.clone())
    }

    fn replicated_def(&self, table: &str) -> Result<Arc<TableDef>, StorageError> {
        let definition = self.def(table)?;
        if definition.placement != TablePlacement::Replicated {
            return Err(StorageError::Unsatisfiable(format!(
                "remote operation targets device table {table}"
            )));
        }
        Ok(definition)
    }

    fn validate_id_mapping_table(&self, table: &str) -> Result<(), StorageError> {
        if matches!(table, "_storage" | "_scheduled_functions") {
            return Ok(());
        }
        self.replicated_def(table).map(|_| ())
    }

    fn runtime(&self, table: &str) -> Result<Arc<TableRuntime>, StorageError> {
        lock(&self.tables)
            .get(table)
            .cloned()
            .ok_or_else(|| StorageError::InvalidIdent(table.to_owned()))
    }

    fn plan(
        &self,
        key: String,
        build: impl FnOnce() -> Result<ReadPlan, StorageError>,
    ) -> Result<Arc<ReadPlan>, StorageError> {
        if let Some(plan) = lock(&self.plans).get(&key) {
            return Ok(plan.clone());
        }
        let plan = Arc::new(build()?);
        lock(&self.plans).insert(key, plan.clone());
        Ok(plan)
    }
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

#[cfg(not(target_arch = "wasm32"))]
fn owner_lease(path: &str, path_key: &str) -> Result<Option<Arc<OwnerLease>>, StorageError> {
    if path == ":memory:" || path.starts_with("file::memory:") {
        return Ok(None);
    }
    let mut owners = lock(&PATH_OWNERS);
    if owners.get(path_key).and_then(Weak::upgrade).is_some() {
        return Err(StorageError::Owner(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "this process already owns the physical store",
        )));
    }
    let owner_extension = Path::new(path_key).extension().map_or_else(
        || "owner".to_owned(),
        |extension| format!("{}.owner", extension.to_string_lossy()),
    );
    let owner_path = Path::new(path_key).with_extension(owner_extension);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(owner_path)?;
    file.try_lock()
        .map_err(|error| StorageError::Owner(error.into()))?;
    let lease = Arc::new(OwnerLease { _file: file });
    owners.insert(path_key.to_owned(), Arc::downgrade(&lease));
    Ok(Some(lease))
}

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
