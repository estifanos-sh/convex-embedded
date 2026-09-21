use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Weak};

use crate::field::MergeField;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use turso_core::Value;

use crate::clock::{millis, wall_ms, wall_ns, Clock};
use crate::driver::TursoDriver;
use crate::error::StorageError;
use crate::guarded::Guarded;
use crate::row::Row;
use crate::sql;
use crate::sql::documents::{
    compile_count, compile_page_read, decode_cursor, encode_cursor, read_count_key,
    read_count_params, read_page_key, read_page_params, read_page_shape, Projection, ReadPlan,
};
use crate::sql::{DEFAULT_READ_PAGE, READ_CAP};
use crate::types::{
    origin_decode, origin_encode, ArchivedRev, AuthoritativeApplyResult, AuthoritativeRow,
    ColValue, CommitMutation, CommitOptions, CommitResult, CommitSource, CountSpec, DeleteIn,
    DeleteResult, DirtyHeadDebug, DocWrite, FileMetadata, FileStore, IdMapping, IdMappingContent,
    MembershipRange, MergeOp, MergeOperation, MigrationCandidate, MigrationStep, MutationCall,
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
mod reject;
mod remote;
mod repository;
mod result;
mod revision;
mod schedule;
mod txn;
mod upload;
pub mod views;
mod writer;

pub use txn::Txn;
pub use views::FieldAt;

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
const MERGE_WRITER_KEY_PREFIX: &str = "merge_writer:";
const MERGE_WRITER_RECORD_BYTES: usize = 25;
const MERGE_WRITER_STORED_BYTES: usize = MERGE_WRITER_RECORD_BYTES + 4;
const MERGE_ACTOR_DRAW_LIMIT: usize = 16;
const MERGE_MATERIALIZED_CURSOR_KEY: &str = "merge_materialized_cursor_key";
const REMOTE_CURSOR_PREFIX: &str = "pull:";
const ORIGIN_FLAGS_NONE: i64 = 0;
const REMOTE_SEED_MIN_BATCH: usize = 64;
const REMOTE_SEED_PARAMETER_BUDGET: usize = 900;
/// Row ids per batched page-read statement. Chunking keeps the `IN` list well under the engine's
/// bound-variable limit while collapsing a page's per-row reads into a few statements.
const PAGE_READ_BATCH_IDS: usize = 256;

/// Manifests for one page's rows, keyed by row id then field.
type MergeManifestIndex = FxHashMap<String, FxHashMap<String, crate::types::MergeFieldManifest>>;
const REPOSITORY_HYDRATE_MAX_BYTES: usize = crate::WIRE_CHECKPOINT_MAX_BYTES;

#[derive(Clone)]
struct MergeWriterState {
    actor: [u8; 16],
    next_counter: Option<u64>,
}

struct MergeWriterReservation {
    actor_id: String,
    counter: u64,
    epoch: i64,
}

#[cfg(any(test, feature = "testkit"))]
pub(crate) struct MergeGroupRequest {
    pub effect_id: String,
    pub actor_id: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: crate::types::MergeFieldKind,
    pub created_time: i64,
}

#[cfg(any(test, feature = "testkit"))]
impl MergeGroupRequest {
    fn at(&self) -> FieldAt<'_> {
        FieldAt::new(&self.table, &self.row_id, &self.field)
    }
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

#[cfg(any(test, feature = "testkit"))]
struct MergeGroupPublication {
    effect_id: String,
    actor_id: String,
    created_time: i64,
}

pub(crate) struct MergeGroupDraft {
    authority: Option<MergeDraftAuthority>,
    author: merge::Author,
}

struct MergeDraftAuthority {
    field: MergeAuthorField,
    #[cfg(any(test, feature = "testkit"))]
    publication: Option<MergeGroupPublication>,
    epoch: i64,
    store_instance: u64,
    generation: i64,
}

#[cfg(any(test, feature = "testkit"))]
pub(crate) struct MergePublishedGroup {
    pub group_id: merge::GroupId,
    #[cfg(any(test, feature = "testkit"))]
    pub operation_ids: Vec<merge::OperationId>,
}

impl MergeGroupDraft {
    pub(crate) fn capsule(&self) -> Result<Vec<u8>, StorageError> {
        self.author.capsule().map_err(StorageError::from)
    }

    pub(crate) fn from_capsule(bytes: &[u8]) -> Result<Self, StorageError> {
        Ok(Self {
            authority: None,
            author: merge::Author::decode(bytes).map_err(StorageError::from)?,
        })
    }

    pub(crate) fn encode_capsule(self) -> Result<merge::AuthoredGroup, StorageError> {
        if self.authority.is_some() {
            return Err(StorageError::Unsatisfiable(
                "durable merge draft cannot encode outside its store".to_owned(),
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
            .tree_insert(Some(container), parent, after, value)
            .map_err(StorageError::from)
    }

    pub(crate) fn text_insert(
        &mut self,
        container: &merge::ContainerId,
        after: Option<&merge::ScalarId>,
        text: impl Into<String>,
    ) -> Result<merge::TextInsertion, StorageError> {
        self.author
            .text_insert(Some(container), after, text)
            .map_err(StorageError::from)
    }

    pub(crate) fn position_capture(
        &mut self,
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
        &mut self,
        container: Option<&merge::ContainerId>,
        parent: Option<&merge::NodeId>,
        kind: merge::token::PositionKind,
    ) -> Result<merge::GroupPosition, StorageError> {
        self.author
            .position_end(container, parent, kind)
            .map_err(StorageError::from)
    }

    pub(crate) fn position_relative_id(
        &mut self,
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
        &mut self,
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

fn merge_root_kind(kind: crate::types::MergeFieldKind) -> merge::protocol::ContainerKind {
    match kind {
        crate::types::MergeFieldKind::Count => merge::protocol::ContainerKind::Count,
        crate::types::MergeFieldKind::Set => merge::protocol::ContainerKind::Set,
        crate::types::MergeFieldKind::Doc => merge::protocol::ContainerKind::Map,
        crate::types::MergeFieldKind::Text => merge::protocol::ContainerKind::Text,
    }
}

#[cfg(any(test, feature = "testkit"))]
std::thread_local! {
    static FAIL_NEXT_MERGE_PUBLISH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static MERGE_ACTOR_DRAWS: std::cell::RefCell<Option<std::collections::VecDeque<[u8; 16]>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(any(test, feature = "testkit"))]
pub(crate) fn fail_next_merge_publish() {
    FAIL_NEXT_MERGE_PUBLISH.set(true);
}

#[cfg(any(test, feature = "testkit"))]
pub(crate) fn set_merge_actor_draws(draws: Vec<[u8; 16]>) {
    MERGE_ACTOR_DRAWS.with(|slot| *slot.borrow_mut() = Some(draws.into()));
}

fn remote_cursor_key_encode(subscription: &str) -> String {
    format!("{REMOTE_CURSOR_PREFIX}{subscription}")
}

fn merge_writer_key(identity_key: &str, at: &FieldAt<'_>, epoch: i64) -> String {
    let mut hasher = Sha256::new();
    for part in [
        identity_key.as_bytes(),
        at.table.as_bytes(),
        at.row_id.as_bytes(),
        at.field.as_bytes(),
    ] {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part);
    }
    hasher.update(epoch.to_be_bytes());
    format!("{MERGE_WRITER_KEY_PREFIX}{}", hex(&hasher.finalize()))
}

fn merge_actor_draw() -> [u8; 16] {
    #[cfg(any(test, feature = "testkit"))]
    if let Some(actor) = MERGE_ACTOR_DRAWS.with(|slot| {
        slot.borrow_mut()
            .as_mut()
            .map(|draws| draws.pop_front().unwrap_or([0; 16]))
    }) {
        return actor;
    }
    *uuid::Uuid::new_v4().as_bytes()
}

fn create_merge_actor() -> Result<[u8; 16], StorageError> {
    for _ in 0..MERGE_ACTOR_DRAW_LIMIT {
        let actor = merge_actor_draw();
        if actor != [0u8; 16] && actor != crate::field::SEED_ACTOR {
            return Ok(actor);
        }
    }
    Err(StorageError::Unsatisfiable(
        "merge actor entropy exhausted".to_owned(),
    ))
}

fn merge_writer_crc32(bytes: &[u8]) -> u32 {
    let mut checksum = u32::MAX;
    for byte in bytes {
        checksum ^= u32::from(*byte);
        for _ in 0..8 {
            checksum = (checksum >> 1) ^ if checksum & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
    }
    checksum ^ u32::MAX
}

fn encode_merge_writer_record(state: &MergeWriterState) -> [u8; MERGE_WRITER_STORED_BYTES] {
    let mut encoded = [0; MERGE_WRITER_STORED_BYTES];
    encoded[..16].copy_from_slice(&state.actor);
    let counter = if let Some(counter) = state.next_counter {
        counter
    } else {
        encoded[16] = 1;
        u64::MAX
    };
    encoded[17..25].copy_from_slice(&counter.to_be_bytes());
    let checksum = merge_writer_crc32(&encoded[..MERGE_WRITER_RECORD_BYTES]);
    encoded[MERGE_WRITER_RECORD_BYTES..].copy_from_slice(&checksum.to_be_bytes());
    encoded
}

fn decode_merge_writer_record(encoded: &[u8]) -> Result<MergeWriterState, StorageError> {
    let corrupt = || StorageError::Unsatisfiable("merge writer state is corrupt".to_owned());
    if encoded.len() != MERGE_WRITER_STORED_BYTES {
        return Err(corrupt());
    }
    let actor: [u8; 16] = encoded[..16].try_into().map_err(|_| corrupt())?;
    if actor == [0; 16] || actor == crate::field::SEED_ACTOR {
        return Err(corrupt());
    }
    let checksum = u32::from_be_bytes(
        encoded[MERGE_WRITER_RECORD_BYTES..]
            .try_into()
            .map_err(|_| corrupt())?,
    );
    if checksum != merge_writer_crc32(&encoded[..MERGE_WRITER_RECORD_BYTES]) {
        return Err(corrupt());
    }
    let counter = u64::from_be_bytes(encoded[17..25].try_into().map_err(|_| corrupt())?);
    let next_counter = match (encoded[16], counter) {
        (0, counter) => Some(counter),
        (1, u64::MAX) => None,
        _ => return Err(corrupt()),
    };
    Ok(MergeWriterState {
        actor,
        next_counter,
    })
}

#[cfg(any(test, feature = "testkit"))]
pub(crate) fn merge_writer_record_encode(
    actor: [u8; 16],
    next_counter: Option<u64>,
) -> (Vec<u8>, String) {
    let encoded = encode_merge_writer_record(&MergeWriterState {
        actor,
        next_counter,
    });
    let [record @ .., c0, c1, c2, c3] = encoded;
    let checksum = u32::from_be_bytes([c0, c1, c2, c3]);
    (record.to_vec(), format!("{checksum:08x}"))
}

fn merge_intent_needs_writer(intent: &crate::types::MergeRepositoryIntentKind) -> bool {
    !matches!(
        intent,
        crate::types::MergeRepositoryIntentKind::Initializer { .. }
            | crate::types::MergeRepositoryIntentKind::Operation(
                crate::types::MergeOperation::FieldMerge { .. }
            )
    )
}

fn contract_matches_current_layout(contract: &StoreContract) -> bool {
    contract.has_exact_current_layout()
}

pub const SCHEDULE_LEASE_MS: i64 = 60_000;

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
        let Some(op) = RowChangeOp::parse(&op_text) else {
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

/// The server-confirmed state a visible local edit was made on.
struct LocalEditBase {
    root_id: Option<String>,
    node_id: Option<String>,
    projection_hash: Option<String>,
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
    operation_lock: Arc<Guarded<()>>,
    #[cfg(not(target_arch = "wasm32"))]
    _owner_lease: Option<Arc<lease::OwnerLease>>,
    tables: Guarded<FxHashMap<String, Arc<documents::TableRuntime>>>,
    plans: Guarded<FxHashMap<String, Arc<ReadPlan>>>,
    clock: Guarded<Clock>,
    creation_time_pending: Guarded<f64>,
    commit_seq_pending: Guarded<i64>,
    replica_id: Guarded<Option<[u8; 16]>>,
    absent_mutations: Guarded<FxHashMap<String, MutationCall>>,
    remote_state_cache: Guarded<FxHashMap<(i64, String, String), SubscriptionStateDigest>>,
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
    change_baseline_cache:
        Guarded<Option<(ChangeBaselineKey, Arc<Vec<merge::change::ChangeItem>>)>>,
    /// Full hydrations performed, so a test can prove a path served from the cache.
    hydrations: std::sync::atomic::AtomicUsize,
    candidate_seed_source: Guarded<Option<Arc<StoreSchema>>>,
    wal_checkpoint_due: AtomicBool,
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

mod codec;
mod helpers;
pub(super) mod lineage;
mod migration;

use codec::{
    decode_base64_field, direct_merge_effect_id, json_array_values, json_array_values_mut,
    json_bytes, json_decode, json_f64, json_i64, json_map_str, json_optional_i64,
    json_optional_str, json_str, json_value, merge_effect_id_for_intent,
    merge_effect_reference_encode, merge_hydrated_field_key, merge_hydration_effects,
    merge_repository_intent_json, merge_wire_op, origin_cursor_json, origin_disposition_decode,
    origin_hash, origin_key, origin_payload_references, origin_record_reencode,
    remote_member_projection_hash, remote_result_content_hash, resolve_pending_commit_ts,
    revision_checkpoint_blob_keys,
};

#[cfg(any(debug_assertions, test, feature = "testkit"))]
pub(crate) use helpers::Ident;
pub(crate) use helpers::{append_f64, append_json_string};
use helpers::{
    changed_tables, cols_are_in_table_order, combine_rollback, commit_seq_key, count,
    create_replica_id, hex, key_positions, lock_key, materialized_row, max_commit_seq_params,
    path_lock, projection_logical_clock, record_order, remote_doc_encode, remote_doc_id_encode,
    replica_id_from_bytes, require_terminal_mutation_call, row_changes, schedule_lease_params,
    text_value, RecordOrder,
};

fn bootstrap_i64_read(driver: &TursoDriver, key: &str) -> Result<Option<i64>, StorageError> {
    driver.run_row(
        sql::bootstrap::READ_BOOTSTRAP,
        vec![text_value(key)],
        |row| {
            let bytes = row.blob(0)?;
            let text = std::str::from_utf8(bytes).map_err(|error| {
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
