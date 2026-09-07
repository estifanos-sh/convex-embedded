use std::collections::BTreeMap;
use std::ops::ControlFlow;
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
use crate::sql::{
    self, compile_count, compile_page_read, decode_cursor, encode_cursor, read_count_key,
    read_count_params, read_page_key, read_page_params, read_page_shape, Projection, ReadPlan,
    DEFAULT_READ_PAGE, READ_CAP,
};
#[cfg(any(test, feature = "testkit"))]
use crate::types::RevFrontier;
use crate::types::{
    origin_current_codec, origin_decode, origin_encode_current, AuthoritativeApplyResult,
    AuthoritativeRow, ColValue, CommitMutation, CommitOptions, CommitResult, CommitSource,
    CountSpec, CrdtOp, CrdtOperation, DeleteIn, DeleteResult, DirtyHeadDebug, DocWrite,
    FileMetadata, FileStore, IdMapping, IdMappingContent, MembershipRange, MigrationCandidate,
    MigrationStep, MutationCall, MutationRecord, MutationStatus, OriginCursor, OriginKind,
    OriginPage, OriginRecord, Page, PendingUpload, ReadSpec, RemoteMember, RemotePageWrite,
    RemotePageWriteResult, RemotePending, RemoteSettlementOutcome, RemoteSettlementWrite,
    RemoteSettlementWriteResult, ResultEntry, RevKey, RevState, RowChange, RowChangeOp, RowHead,
    RowKey, ScheduledJob, ScheduledState, StoreContract, StoreSchema, TableDef, TablePlacement,
    UploadLease, UploadLeaseWrite, WriteBatch, ORIGIN_FLAG_DISCARDED, ORIGIN_FLAG_QUARANTINED,
};

static PATH_LOCKS: LazyLock<Mutex<FxHashMap<String, Weak<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(FxHashMap::default()));
#[cfg(not(target_arch = "wasm32"))]
static PATH_OWNERS: LazyLock<Mutex<FxHashMap<String, Weak<OwnerLease>>>> =
    LazyLock::new(|| Mutex::new(FxHashMap::default()));
static COMMIT_SEQ_CACHE: LazyLock<Mutex<FxHashMap<String, i64>>> =
    LazyLock::new(|| Mutex::new(FxHashMap::default()));
const SCHEMA_SIGNATURE_KEY: &str = "schema_signature";
const SCHEMA_MANIFEST_KEY: &str = "schema_manifest";
const STORE_META_IDENTITY: &str = "";
const REMOTE_PUSH_ENVELOPE_PREFIX: &str = "push_envelope:";
const REMOTE_PUSH_ENVELOPE_PREFIX_END: &str = "push_envelope;";
const IDENTITY_STATE_META: &str = "identity_state";
const REMOTE_RECEIPT_PREFIX: &str = "settlement_ack:";
const REMOTE_RECEIPT_PREFIX_END: &str = "settlement_ack;";
const REMOTE_CURSOR_PREFIX: &str = "pull:";
const ORIGIN_FLAGS_NONE: i64 = 0;
/// Codec for quarantine/discard metadata. It is deliberately not any semantic record codec: a
/// future semantic codec may be binary and must never be asked to decode this JSON envelope.
const ORIGIN_DISPOSITION_CODEC: i64 = 1;
const DURABLE_STORE_EPOCH: i64 = sql::DURABLE_STORE_EPOCH;
const REMOTE_SEED_MIN_BATCH: usize = 64;
const REMOTE_SEED_PARAMETER_BUDGET: usize = 900;
/// Bounds a field's whole causal base — its checkpoint plus the effects after it. It tracks the
/// wire checkpoint ceiling because the driver accepts a checkpoint that large: a lower bound here
/// would let a checkpoint land durably that no later read of the field could hydrate.
const REPOSITORY_HYDRATE_MAX_BYTES: usize = crate::WIRE_CHECKPOINT_MAX_BYTES;

fn remote_cursor_key_encode(subscription: &str) -> String {
    format!("{REMOTE_CURSOR_PREFIX}{subscription}")
}

fn contract_matches_store_epoch(contract: &StoreContract, stored_epoch: i64) -> bool {
    stored_epoch == DURABLE_STORE_EPOCH && contract.has_exact_current_layout()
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

#[derive(Default)]
struct QueuePolicyCursor {
    origin: OriginCursor,
    /// Next derived association within `origin` to write. `None` means the origin itself is fully
    /// processed and the following page starts after it.
    association_offset: Option<usize>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CandidateCrdtCursor {
    table: String,
    row_id: String,
    field: String,
    epoch: i64,
    effect_id: String,
}

fn candidate_crdt_checkpoint_cursor(
    checkpoint: &crate::types::CrdtCheckpoint,
) -> CandidateCrdtCursor {
    CandidateCrdtCursor {
        table: checkpoint.table.clone(),
        row_id: checkpoint.row_id.clone(),
        field: checkpoint.field.clone(),
        epoch: checkpoint.epoch,
        effect_id: String::new(),
    }
}

fn candidate_crdt_manifest_cursor(
    manifest: &crate::types::CrdtFieldManifest,
) -> CandidateCrdtCursor {
    CandidateCrdtCursor {
        table: manifest.table.clone(),
        row_id: manifest.row_id.clone(),
        field: manifest.field.clone(),
        epoch: -1,
        effect_id: String::new(),
    }
}

/// Refuse to carry one field's causal state into a generation whose schema declares a different
/// kind for it. Kind is part of a CRDT field's durable identity: a `text` history is a `LoroText`
/// at the reserved value container, a `loro` history is whatever containers the application
/// authored, and neither can be read as the other. Copying the state forward would hand the target
/// generation a manifest its own schema contradicts, so the store refuses here — before anything is
/// published or discarded — instead of at the first read, where the failure is unrecoverable.
///
/// A field the target no longer declares as a CRDT field is left alone: its state stays dormant in
/// the generation, exactly as an incompatible `OriginKind::LocalField` does, so a later release can
/// declare it again and reclaim it.
fn candidate_crdt_kind_assert(
    target: &StoreSchema,
    manifest: &crate::types::CrdtFieldManifest,
    generation: i64,
) -> Result<(), StorageError> {
    let Some(declared) = target
        .tables
        .iter()
        .find(|table| table.name == manifest.table)
        .and_then(|table| {
            table
                .crdt_fields
                .iter()
                .find(|field| field.field == manifest.field)
        })
    else {
        return Ok(());
    };
    if declared.kind == manifest.kind {
        return Ok(());
    }
    Err(StorageError::IncompatibleStore(format!(
        "{}.{} on row {} holds {} CRDT state and generation {generation} declares it {}; a CRDT \
         field's kind cannot change while the field holds causal history. Declare the new kind \
         under a new field name and carry the value across in an ordinary replicated mutation \
         once the store is open, or remove this field's CRDT state first. The active store was \
         preserved.",
        manifest.table,
        manifest.field,
        manifest.row_id,
        manifest.kind.as_wire(),
        declared.kind.as_wire(),
    )))
}

fn candidate_crdt_effect_cursor(effect: &crate::types::CrdtEffectRecord) -> CandidateCrdtCursor {
    CandidateCrdtCursor {
        table: effect.table.clone(),
        row_id: effect.row_id.clone(),
        field: effect.field.clone(),
        epoch: effect.epoch,
        effect_id: effect.effect_id.clone(),
    }
}

const QUEUE_POLICY_PAGE_SIZE: usize = 256;
const QUEUE_POLICY_MAX_REQUEST_BYTES: usize = 256 * 1024;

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
        hash.update(b"convex-embedded-remote-subscription-state-v1");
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

struct OriginPayloadReference {
    row_id: i64,
    kind: i64,
    codec: i64,
    flags: i64,
    payload: Vec<u8>,
}

struct OriginPayloadMarkPage {
    hashes: Vec<Vec<u8>>,
    cursor: (i64, usize),
    touched: usize,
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
        let read_sql = sql::read_doc(&def.name);
        let update_data_sql = sql::update_doc_data(&def.name);
        let doc_write_sql = sql::write_doc(&def);
        let delete_sql = sql::delete_doc(&def.name);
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
    peer_id: Mutex<Option<u64>>,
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
        reason = "opening validates one ordered durable-baseline handshake before exposing the store"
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
        driver.run_rows(sql::LIST_TABLES, Vec::new(), |row| {
            has_tables = true;
            if text_ref_at(row, 0)? == sql::BOOTSTRAP {
                has_bootstrap = true;
            }
            Ok(())
        })?;
        let stored_epoch = if has_tables {
            let stored_epoch = driver
                .run_row(sql::READ_USER_VERSION, Vec::new(), |row| int_at(row, 0))?
                .unwrap_or(0);
            if stored_epoch < DURABLE_STORE_EPOCH {
                return Err(StorageError::PreBaselineStore {
                    found: stored_epoch,
                    minimum: DURABLE_STORE_EPOCH,
                });
            }
            if stored_epoch > DURABLE_STORE_EPOCH {
                return Err(StorageError::IncompatibleStore(format!(
                    "store epoch {stored_epoch} is newer than the supported durable baseline {DURABLE_STORE_EPOCH}; the store was preserved"
                )));
            }
            stored_epoch
        } else {
            0
        };
        if has_bootstrap {
            let bootstrap_version = bootstrap_i64_read(&driver, sql::BOOTSTRAP_VERSION_KEY)?
                .ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "bootstrap has no format version; the store was preserved".to_owned(),
                    )
                })?;
            if bootstrap_version != sql::BOOTSTRAP_VERSION {
                return Err(StorageError::IncompatibleStore(format!(
                    "unsupported bootstrap version {bootstrap_version}; the store was preserved"
                )));
            }
            let active_contract = driver
                .run_row(
                    sql::READ_BOOTSTRAP,
                    vec![text_value(sql::ACTIVE_CONTRACT_KEY.to_owned())],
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
            if !contract_matches_store_epoch(&active_contract, stored_epoch)
                || active_contract.bootstrap_version != bootstrap_version
            {
                return Err(StorageError::IncompatibleStore(format!(
                    "active contract epoch/bootstrap ({}/{}) does not match SQLite/bootstrap ({stored_epoch}/{bootstrap_version}); the store was preserved",
                    active_contract.package_epoch, active_contract.bootstrap_version
                )));
            }
            let generation =
                bootstrap_i64_read(&driver, sql::ACTIVE_GENERATION_KEY)?.ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "bootstrap has no active generation; the store was preserved".to_owned(),
                    )
                })?;
            driver.generation_write(generation);
        }
        Ok(Self {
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
            peer_id: Mutex::new(None),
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
        let meta_table = sql::generation_identifier(sql::META_TABLE, store.driver.generation());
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
        let has_origin = self.read_tables()?.iter().any(|table| table == sql::ORIGIN);
        self.transaction_unlocked(|| {
            self.write_meta_for_identity_unlocked(&self.selector_key, IDENTITY_STATE_META, &state)?;
            if has_origin {
                self.origin_write_for_identity_unlocked(
                    identity_key,
                    OriginKind::Identity,
                    self.selector_key.as_bytes(),
                    state.as_bytes(),
                )?;
            }
            Ok(())
        })?;
        if self.identity_key.clone() == identity_key {
            return Ok(());
        }
        self.identity_key.write(identity_key.to_owned());
        self.commit_seq_key
            .write(commit_seq_key(&self.path_key, identity_key));
        *lock(&self.peer_id) = None;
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
        let stored_version = self.read_user_version()?;
        let existing_tables = self.read_tables()?;
        let has_bootstrap = existing_tables.iter().any(|table| table == sql::BOOTSTRAP);
        if has_bootstrap {
            let generation = self
                .driver
                .run_row(
                    sql::READ_BOOTSTRAP,
                    vec![text_value(sql::ACTIVE_GENERATION_KEY.to_owned())],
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
            return self.activate_schema_unlocked(schema);
        }
        if stored_version < DURABLE_STORE_EPOCH {
            return Err(StorageError::PreBaselineStore {
                found: stored_version,
                minimum: DURABLE_STORE_EPOCH,
            });
        }
        if stored_version > DURABLE_STORE_EPOCH {
            return Err(StorageError::IncompatibleStore(format!(
                "unsupported store epoch {stored_version}; the existing store was preserved"
            )));
        }
        if !has_bootstrap {
            return Err(StorageError::IncompatibleStore(
                "the store has no current durable-baseline bootstrap plane; the existing store was preserved"
                    .to_owned(),
            ));
        }
        let active = self
            .bootstrap_contract_read_unlocked(sql::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active contract; the existing store was preserved".to_owned(),
                )
            })?;
        if !contract_matches_store_epoch(&active, stored_version)
            || active.bootstrap_version != sql::BOOTSTRAP_VERSION
        {
            return Err(StorageError::IncompatibleStore(
                "the active contract does not match the SQLite/bootstrap versions; the existing store was preserved"
                    .to_owned(),
            ));
        }
        let requested = StoreContract::for_schema(schema);
        self.leader_fence_validate_for_contract_unlocked(&active)?;
        let active_setup = self.setup_hash_read_unlocked(sql::ACTIVE_SETUP_HASH_KEY)?;
        let requested_setup = Self::target_setup_hash(&active_setup, schema);
        if !active.has_current_format()
            || !active.has_same_candidate_identity(&requested)
            || requested_setup != active_setup
        {
            return Err(StorageError::IncompatibleStore(
                "the store contract changed; use the device migration runner instead of direct setup"
                    .to_owned(),
            ));
        }
        self.validate_physical_schema_unlocked(schema)?;
        // Backfills the scheduler state index into stores created before it existed. It is absent
        // from the hashed generation manifest on purpose, so no contract check can install it.
        self.driver
            .execute(sql::create_schedules_state_index(), Vec::new())?;
        self.activate_schema_unlocked(schema)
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
                self.driver.execute(&sql::drop_table(table), Vec::new())?;
            }
            self.driver.execute(sql::CREATE_BOOTSTRAP, Vec::new())?;
            self.driver.execute(sql::CREATE_ORIGIN, Vec::new())?;
            self.driver
                .execute(sql::CREATE_ORIGIN_PAYLOAD, Vec::new())?;
            self.write_bootstrap_unlocked(
                sql::BOOTSTRAP_VERSION_KEY,
                sql::BOOTSTRAP_VERSION.to_string().as_bytes(),
            )?;
            self.write_bootstrap_unlocked(sql::NEXT_GENERATION_KEY, b"2")?;
            self.driver.generation_write(1);
            self.create_system_schema_unlocked()?;
            self.create_doc_schema_unlocked(schema)?;
            self.write_meta_unlocked(SCHEMA_SIGNATURE_KEY, schema_signature)?;
            self.write_meta_unlocked(SCHEMA_MANIFEST_KEY, schema_manifest)?;
            self.write_bootstrap_unlocked(sql::ACTIVE_GENERATION_KEY, b"1")?;
            self.write_bootstrap_unlocked(
                sql::ACTIVE_SETUP_HASH_KEY,
                schema.setup_hash.as_bytes(),
            )?;
            self.write_bootstrap_unlocked(sql::LEADER_FENCE_KEY, b"0")?;
            let contract = serde_json::to_vec(&StoreContract::for_schema(schema))
                .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
            self.write_bootstrap_unlocked(sql::ACTIVE_CONTRACT_KEY, &contract)?;
            self.driver
                .execute(&sql::write_user_version(DURABLE_STORE_EPOCH), Vec::new())?;
            Ok(())
        })();
        match written {
            Ok(()) => self.commit_transaction_unlocked()?,
            Err(error) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                self.driver.generation_write(previous_generation);
                return Err(combine_rollback(error, rolled));
            }
        }
        *lock(&self.peer_id) = None;
        self.reset_commit_seq_cache(0);
        self.driver.clear_statements();
        Ok(())
    }

    fn write_bootstrap_unlocked(&self, key: &str, value: &[u8]) -> Result<(), StorageError> {
        self.driver.execute(
            sql::WRITE_BOOTSTRAP,
            vec![text_value(key.to_owned()), Value::Blob(value.to_vec())],
        )
    }

    fn leader_fence_read_unlocked(&self) -> Result<i64, StorageError> {
        let bytes = self
            .bootstrap_read_unlocked(sql::LEADER_FENCE_KEY)?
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
                "active contract is outside the supported public store baseline; the store was preserved"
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
        let codec = origin_current_codec(kind);
        let kind = kind as i64;
        let payload_hash = origin_hash(
            identity_key,
            kind,
            record_key,
            codec,
            ORIGIN_FLAGS_NONE,
            payload,
        );
        self.driver.execute(
            sql::WRITE_ORIGIN,
            vec![
                Value::from_i64(generation),
                text_value(identity_key.to_owned()),
                Value::from_i64(kind),
                Value::Blob(record_key.to_vec()),
                Value::from_i64(codec),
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
            sql::DELETE_ORIGIN,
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
        self.driver.run_rows(sql::READ_ORIGIN, params, |row| {
            records.push(OriginRecord {
                identity_key: text_at(row, 0)?,
                kind: int_at(row, 1)?,
                record_key: blob_at(row, 2)?,
                codec: int_at(row, 3)?,
                flags: int_at(row, 4)?,
                payload: blob_at(row, 5)?,
                payload_hash: blob_at(row, 6)?,
            });
            Ok(())
        })?;
        for record in &records {
            let expected = origin_hash(
                &record.identity_key,
                record.kind,
                &record.record_key,
                record.codec,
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
        let (_, payload) = origin_encode_current(kind, value)?;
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
            let mut params = Vec::with_capacity(chunk.len() * 8);
            for (kind, record_key, value) in chunk {
                let codec = origin_current_codec(*kind);
                let (_, payload) = origin_encode_current(*kind, value)?;
                let payload_hash = origin_hash(
                    &identity_key,
                    *kind as i64,
                    record_key,
                    codec,
                    ORIGIN_FLAGS_NONE,
                    &payload,
                );
                params.extend([
                    Value::from_i64(generation),
                    text_value(identity_key.clone()),
                    Value::from_i64(*kind as i64),
                    Value::Blob(record_key.clone()),
                    Value::from_i64(codec),
                    Value::from_i64(ORIGIN_FLAGS_NONE),
                    Value::Blob(payload),
                    Value::Blob(payload_hash),
                ]);
            }
            self.driver
                .execute(&sql::write_origins(chunk.len()), params)?;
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
        let codec = origin_current_codec(kind);
        for chunk in members.chunks(CHUNK_SIZE) {
            let mut params = Vec::with_capacity(chunk.len() * 8);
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
                let (_, payload) = origin_encode_current(kind, &value)?;
                let payload_hash = origin_hash(
                    &identity_key,
                    kind as i64,
                    &record_key,
                    codec,
                    ORIGIN_FLAGS_NONE,
                    &payload,
                );
                params.extend([
                    Value::from_i64(generation),
                    text_value(identity_key.clone()),
                    Value::from_i64(kind as i64),
                    Value::Blob(record_key),
                    Value::from_i64(codec),
                    Value::from_i64(ORIGIN_FLAGS_NONE),
                    Value::Blob(payload),
                    Value::Blob(payload_hash),
                ]);
            }
            self.driver
                .execute(&sql::write_origins(chunk.len()), params)?;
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
        let log_hashes = state
            .log
            .iter()
            .map(|delta| self.origin_payload_write_unlocked(delta))
            .collect::<Result<Vec<_>, _>>()?;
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
                "logHashes": log_hashes.into_iter().map(base64::encode).collect::<Vec<_>>(),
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
            sql::WRITE_ORIGIN_PAYLOAD,
            vec![Value::Blob(hash.clone()), Value::Blob(bytes.to_vec())],
        )?;
        Ok(hash)
    }

    pub fn origin_payload_read(&self, hash: &[u8]) -> Result<Option<Vec<u8>>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.origin_payload_read_unlocked(hash)
    }

    fn bootstrap_read_unlocked(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver.run_row(
            sql::READ_BOOTSTRAP,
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

    /// Create or resume an isolated generation carrying the active originated ledger.
    #[allow(clippy::too_many_lines)]
    pub fn migration_prepare(
        &self,
        schema: &StoreSchema,
    ) -> Result<MigrationCandidate, StorageError> {
        validate_store_schema(schema)?;
        let target = StoreContract::for_schema(schema);
        let mut target_contract_hash = target
            .hash()
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let guard = lock(&self.operation_lock);
        let existing_tables = self.read_tables()?;
        if existing_tables.is_empty() {
            // A first-install setup action still needs an unpublished generation: seed an empty
            // active base contract, then re-enter normal candidate creation below. The action can
            // therefore fail or be interrupted without ever publishing partial seed data.
            let mut base_schema = schema.clone();
            let has_setup = !base_schema.setup_hash.is_empty();
            if has_setup {
                base_schema.setup_hash.clear();
            }
            let signature = base_schema.hash.clone();
            let manifest = serde_json::to_string(&base_schema)
                .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
            self.replace_store_unlocked(&base_schema, &signature, &manifest, &existing_tables)?;
            self.validate_physical_schema_unlocked(&base_schema)?;
            self.activate_schema_unlocked(&base_schema)?;
            if has_setup {
                drop(guard);
                return self.migration_prepare(schema);
            }
            return Ok(MigrationCandidate {
                active_generation: self.driver.generation(),
                candidate_generation: self.driver.generation(),
                cleanup_generation: None,
                source_schema: base_schema,
                setup_complete: true,
                source_contract_hash: target_contract_hash.clone(),
                target_contract_hash,
                retired_generations: Vec::new(),
                required: false,
                resumed: false,
            });
        }
        let stored_version = self.read_user_version()?;
        if stored_version < DURABLE_STORE_EPOCH {
            return Err(StorageError::PreBaselineStore {
                found: stored_version,
                minimum: DURABLE_STORE_EPOCH,
            });
        }
        if stored_version > DURABLE_STORE_EPOCH {
            return Err(StorageError::IncompatibleStore(format!(
                "store epoch {stored_version} is newer than the supported durable baseline {DURABLE_STORE_EPOCH}; the store was preserved"
            )));
        }
        if !existing_tables.iter().any(|table| table == sql::BOOTSTRAP) {
            return Err(StorageError::IncompatibleStore(
                "the store has no current durable-baseline bootstrap plane; the store was preserved"
                    .to_owned(),
            ));
        }
        let resolved_generation = self
            .bootstrap_i64_read_unlocked(sql::ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the store was preserved".to_owned(),
                )
            })?;
        self.driver.generation_write(resolved_generation);
        let active_generation = self.driver.generation();
        let source_schema = self.stored_schema_manifest_unlocked()?.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "active generation has no stored schema manifest; the store was preserved"
                    .to_owned(),
            )
        })?;
        let retired_generations = self.retired_generations_read_unlocked()?;
        let active = self
            .bootstrap_contract_read_unlocked(sql::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active contract; the store was preserved".to_owned(),
                )
            })?;
        if !contract_matches_store_epoch(&active, stored_version)
            || active.bootstrap_version != sql::BOOTSTRAP_VERSION
            || active.app_schema_hash != source_schema.hash
        {
            return Err(StorageError::IncompatibleStore(
                "the active contract does not match the supported SQLite/bootstrap/schema contract; the store was preserved"
                .to_owned(),
            ));
        }
        self.leader_fence_validate_for_contract_unlocked(&active)?;
        let active_setup_hash = self.setup_hash_read_unlocked(sql::ACTIVE_SETUP_HASH_KEY)?;
        let target_setup_hash = Self::target_setup_hash(&active_setup_hash, schema);
        target_contract_hash = target
            .hash()
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let source_contract_hash = active
            .hash()
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        if active.kernel_layout_hash != target.kernel_layout_hash {
            return Err(StorageError::IncompatibleStore(
                "the kernel layout fingerprint changed without a supported store-contract upgrade; the store was preserved"
                    .to_owned(),
            ));
        }
        if active.has_current_format()
            && active.has_same_candidate_identity(&target)
            && target_setup_hash == active_setup_hash
        {
            self.validate_physical_schema_unlocked(schema)?;
            self.activate_schema_unlocked(schema)?;
            return Ok(MigrationCandidate {
                active_generation,
                candidate_generation: active_generation,
                cleanup_generation: None,
                source_schema,
                setup_complete: true,
                source_contract_hash,
                target_contract_hash,
                retired_generations,
                required: false,
                resumed: false,
            });
        }
        if target.package_epoch < active.package_epoch {
            return Err(StorageError::IncompatibleStore(format!(
                "store contract epoch {} is newer than runtime epoch {}; the store was preserved",
                active.package_epoch, target.package_epoch
            )));
        }
        if (target.generation_layout_hash != active.generation_layout_hash
            || target.origin_writer_hash != active.origin_writer_hash)
            && target.package_epoch <= active.package_epoch
        {
            return Err(StorageError::IncompatibleStore(
                "the generation layout or origin writer changed without advancing the package epoch; the store was preserved"
                    .to_owned(),
            ));
        }
        let target_json = serde_json::to_vec(&target)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let resume = self
            .bootstrap_i64_read_unlocked(sql::CANDIDATE_GENERATION_KEY)?
            .zip(self.bootstrap_i64_read_unlocked(sql::CANDIDATE_SOURCE_KEY)?)
            .filter(|(_, source)| *source == active_generation)
            .filter(|_| {
                self.bootstrap_read_unlocked(sql::CANDIDATE_CONTRACT_KEY)
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some(target_json.as_slice())
            })
            .filter(|_| {
                self.bootstrap_read_unlocked(sql::CANDIDATE_SETUP_HASH_KEY)
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some(target_setup_hash.as_bytes())
            })
            .filter(|_| {
                self.bootstrap_read_unlocked(sql::CANDIDATE_RETIRE_STATE_KEY)
                    .ok()
                    .flatten()
                    .as_deref()
                    != Some(b"authorized")
            });
        if let Some((candidate_generation, _)) = resume {
            // A process can die while finalization is rebuilding the candidate projection. Origins
            // remain authoritative for everything they can rebuild, so discard those unpublished
            // generation tables and recreate an empty target projection before the next bind.
            // Resetting only the cursor would replay non-idempotent system records (notably
            // mutations) over their partial prior copies.
            if self
                .bootstrap_read_unlocked(sql::CANDIDATE_FINALIZE_STATE_KEY)?
                .as_deref()
                == Some(b"running")
            {
                let previous_generation = self.driver.generation();
                self.driver.generation_write(candidate_generation);
                let rebuilt =
                    self.reset_candidate_projection_unlocked(schema, candidate_generation);
                self.driver.generation_write(previous_generation);
                rebuilt?;
                self.write_bootstrap_unlocked(sql::CANDIDATE_FINALIZE_STATE_KEY, b"pending")?;
            }
            return Ok(MigrationCandidate {
                active_generation,
                candidate_generation,
                cleanup_generation: None,
                source_schema,
                setup_complete: matches!(
                    self.bootstrap_read_unlocked(sql::CANDIDATE_SETUP_STATE_KEY)?
                        .as_deref(),
                    Some(b"complete" | b"skipped")
                ),
                source_contract_hash,
                target_contract_hash,
                retired_generations,
                required: true,
                resumed: true,
            });
        }

        let stale_candidate = self.bootstrap_i64_read_unlocked(sql::CANDIDATE_GENERATION_KEY)?;
        if let Some(stale) = stale_candidate {
            if stale <= active_generation {
                return Err(StorageError::IncompatibleStore(
                    "candidate generation metadata is not ahead of the active generation; the store was preserved"
                        .to_owned(),
                ));
            }
            if self
                .bootstrap_read_unlocked(sql::CANDIDATE_RETIRE_STATE_KEY)?
                .as_deref()
                != Some(b"authorized")
            {
                self.transaction_unlocked(|| {
                    self.write_bootstrap_unlocked(sql::CANDIDATE_RETIRE_STATE_KEY, b"authorized")
                })?;
            }
            return Ok(MigrationCandidate {
                active_generation,
                candidate_generation: stale,
                cleanup_generation: Some(stale),
                source_schema,
                setup_complete: true,
                source_contract_hash,
                target_contract_hash,
                retired_generations,
                required: false,
                resumed: false,
            });
        }
        let candidate_generation = self
            .bootstrap_i64_read_unlocked(sql::NEXT_GENERATION_KEY)?
            .unwrap_or_else(|| active_generation.saturating_add(1));
        if candidate_generation <= active_generation {
            return Err(StorageError::IncompatibleStore(
                "candidate generation metadata is not ahead of the active generation; the store was preserved"
                    .to_owned(),
            ));
        }
        let schema_manifest = serde_json::to_string(schema)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let previous_generation = self.driver.generation();
        self.transaction_begin_unlocked()?;
        let written = (|| {
            self.driver.generation_write(candidate_generation);
            self.create_system_schema_unlocked()?;
            self.create_doc_schema_unlocked(schema)?;
            self.write_meta_unlocked(SCHEMA_SIGNATURE_KEY, &schema.hash)?;
            self.write_meta_unlocked(SCHEMA_MANIFEST_KEY, &schema_manifest)?;
            self.write_bootstrap_unlocked(
                sql::CANDIDATE_GENERATION_KEY,
                candidate_generation.to_string().as_bytes(),
            )?;
            self.write_bootstrap_unlocked(
                sql::CANDIDATE_SOURCE_KEY,
                active_generation.to_string().as_bytes(),
            )?;
            self.write_bootstrap_unlocked(sql::CANDIDATE_CONTRACT_KEY, &target_json)?;
            self.write_bootstrap_unlocked(
                sql::CANDIDATE_SETUP_HASH_KEY,
                target_setup_hash.as_bytes(),
            )?;
            self.write_bootstrap_unlocked(sql::CANDIDATE_COPY_STATE_KEY, b"pending")?;
            self.write_bootstrap_unlocked(sql::CANDIDATE_MATERIALIZE_STATE_KEY, b"pending")?;
            self.write_bootstrap_unlocked(
                sql::CANDIDATE_SETUP_STATE_KEY,
                if target_setup_hash.is_empty() {
                    b"skipped"
                } else {
                    b"pending"
                },
            )?;
            self.write_bootstrap_unlocked(sql::CANDIDATE_FINALIZE_STATE_KEY, b"pending")?;
            self.write_bootstrap_unlocked(sql::CANDIDATE_QUEUE_POLICY_STATE_KEY, b"collecting")?;
            self.driver.execute(
                sql::DELETE_BOOTSTRAP,
                vec![text_value(sql::CANDIDATE_RETIRE_STATE_KEY.to_owned())],
            )?;
            self.driver.execute(
                sql::DELETE_BOOTSTRAP,
                vec![text_value(sql::CANDIDATE_COPY_CURSOR_KEY.to_owned())],
            )?;
            self.driver.execute(
                sql::DELETE_BOOTSTRAP,
                vec![text_value(sql::CANDIDATE_MATERIALIZE_CURSOR_KEY.to_owned())],
            )?;
            self.driver.execute(
                sql::DELETE_BOOTSTRAP,
                vec![text_value(
                    sql::CANDIDATE_QUEUE_POLICY_CURSOR_KEY.to_owned(),
                )],
            )?;
            self.write_bootstrap_unlocked(
                sql::NEXT_GENERATION_KEY,
                candidate_generation
                    .saturating_add(1)
                    .to_string()
                    .as_bytes(),
            )?;
            Ok(())
        })();
        self.driver.generation_write(previous_generation);
        match written {
            Ok(()) => self.commit_transaction_unlocked()?,
            Err(error) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                return Err(combine_rollback(error, rolled));
            }
        }
        Ok(MigrationCandidate {
            active_generation,
            candidate_generation,
            cleanup_generation: None,
            source_schema,
            setup_complete: target_setup_hash.is_empty(),
            source_contract_hash,
            target_contract_hash,
            retired_generations,
            required: true,
            resumed: false,
        })
    }

    /// Compatibility wrapper for direct Rust callers. Production bindings use
    /// [`Self::migration_prepare`] and advance each bounded copy step explicitly.
    pub fn migration_begin(
        &self,
        schema: &StoreSchema,
    ) -> Result<MigrationCandidate, StorageError> {
        let mut candidate = self.migration_prepare(schema)?;
        while let Some(generation) = candidate.cleanup_generation {
            while !self.migration_retire_step(generation)?.done {}
            candidate = self.migration_prepare(schema)?;
        }
        if candidate.required {
            while !self
                .migration_copy_step(candidate.candidate_generation)?
                .done
            {}
        }
        Ok(candidate)
    }

    /// Bind ordinary store reads and commits to a prepared candidate generation.
    ///
    /// The caller must unbind before committing or abandoning the candidate. This is deliberately
    /// a store phase, rather than a second raw-record API: a setup runner sees the usual document
    /// store and every one of its transactions is written into the unpublished generation.
    pub fn migration_bind_prepare(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        let active_generation = self
            .bootstrap_i64_read_unlocked(sql::ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the store was preserved".to_owned(),
                )
            })?;
        if self.driver.generation() != active_generation {
            return Err(StorageError::Unsatisfiable(
                "cannot bind a candidate while another store generation is active".to_owned(),
            ));
        }
        let active_tables = lock(&self.tables).clone();
        self.driver.generation_write(generation);
        if let Err(error) = self.create_doc_schema_unlocked(schema) {
            self.driver.generation_write(active_generation);
            return Err(error);
        }
        if let Err(error) = self.activate_schema_unlocked(schema) {
            self.driver.generation_write(active_generation);
            *lock(&self.tables) = active_tables;
            return Err(error);
        }
        Ok(())
    }

    /// Compatibility wrapper for Rust callers. Production bindings call
    /// [`Self::migration_bind_prepare`] and yield after every durable materialization page.
    pub fn migration_bind(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        self.migration_bind_prepare(schema, generation)?;
        let materialized = (|| {
            while !self.migration_materialize_step(generation)?.done {}
            Ok::<_, StorageError>(())
        })();
        if let Err(error) = materialized {
            drop(self.migration_unbind());
            return Err(error);
        }
        Ok(())
    }

    /// Restore ordinary store reads and commits to the published generation after setup work.
    pub fn migration_unbind(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let bound_generation = self.driver.generation();
        let bound_tables = lock(&self.tables).clone();
        let active_generation = self
            .bootstrap_i64_read_unlocked(sql::ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the store was preserved".to_owned(),
                )
            })?;
        self.driver.generation_write(active_generation);
        let active_schema = self.stored_schema_manifest_unlocked()?.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "active generation has no stored schema manifest; the store was preserved"
                    .to_owned(),
            )
        })?;
        if let Err(error) = self.activate_schema_unlocked(&active_schema) {
            self.driver.generation_write(bound_generation);
            *lock(&self.tables) = bound_tables;
            return Err(error);
        }
        Ok(())
    }

    /// Durably records that the app setup action returned successfully for this candidate.
    /// A crash before this transition reruns the idempotent action; a crash after it resumes at
    /// target finalization without repeating already-completed application work.
    pub fn migration_setup_complete(&self, generation: i64) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        if self.driver.generation() != generation {
            return Err(StorageError::Unsatisfiable(
                "candidate setup can complete only while that generation is bound".to_owned(),
            ));
        }
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(sql::CANDIDATE_SETUP_STATE_KEY, b"complete")
        })
    }

    /// Copy at most one ledger page into an unpublished candidate.
    pub fn migration_copy_step(&self, generation: i64) -> Result<MigrationStep, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        let source_generation = self
            .bootstrap_i64_read_unlocked(sql::CANDIDATE_SOURCE_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate source generation is missing; the active store was preserved"
                        .to_owned(),
                )
            })?;
        if self
            .bootstrap_contract_read_unlocked(sql::ACTIVE_CONTRACT_KEY)?
            .is_none()
        {
            return Err(StorageError::IncompatibleStore(
                "active contract is missing; the active store was preserved".to_owned(),
            ));
        }
        if self
            .bootstrap_contract_read_unlocked(sql::CANDIDATE_CONTRACT_KEY)?
            .is_none()
        {
            return Err(StorageError::IncompatibleStore(
                "candidate contract is missing; the active store was preserved".to_owned(),
            ));
        }
        self.candidate_origin_copy_step_unlocked(source_generation, generation)
    }

    fn candidate_origin_copy_step_unlocked(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        if self
            .bootstrap_read_unlocked(sql::CANDIDATE_COPY_STATE_KEY)?
            .as_deref()
            != Some(b"origins")
            && self
                .bootstrap_read_unlocked(sql::CANDIDATE_COPY_STATE_KEY)?
                .as_deref()
                != Some(b"complete")
        {
            return self.candidate_crdt_copy_step_unlocked(source_generation, candidate_generation);
        }
        if self.candidate_origin_copy_complete_unlocked()? {
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        }
        let cursor = self.candidate_origin_copy_cursor_read_unlocked()?;
        let mut page = self.candidate_origin_copy_page_read_unlocked(source_generation, cursor)?;
        if page.is_empty() {
            self.transaction_unlocked(|| {
                self.write_bootstrap_unlocked(sql::CANDIDATE_COPY_STATE_KEY, b"complete")?;
                self.driver.execute(
                    sql::DELETE_BOOTSTRAP,
                    vec![text_value(sql::CANDIDATE_COPY_CURSOR_KEY.to_owned())],
                )
            })?;
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        }
        for record in &mut page {
            *record = origin_record_encode_current(record)?;
        }
        let next = page
            .last()
            .map(|record| OriginCursor {
                identity_key: record.identity_key.clone(),
                kind: record.kind,
                record_key: record.record_key.clone(),
            })
            .expect("non-empty candidate copy page");
        let encoded = serde_json::to_vec(&origin_cursor_json(&next))
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.transaction_unlocked(|| {
            for record in &page {
                self.driver.execute(
                    sql::WRITE_ORIGIN,
                    vec![
                        Value::from_i64(candidate_generation),
                        text_value(record.identity_key.clone()),
                        Value::from_i64(record.kind),
                        Value::Blob(record.record_key.clone()),
                        Value::from_i64(record.codec),
                        Value::from_i64(record.flags),
                        Value::Blob(record.payload.clone()),
                        Value::Blob(record.payload_hash.clone()),
                    ],
                )?;
            }
            self.write_bootstrap_unlocked(sql::CANDIDATE_COPY_CURSOR_KEY, &encoded)
        })?;
        Ok(MigrationStep {
            done: false,
            records: page.len(),
        })
    }

    fn candidate_crdt_copy_step_unlocked(
        &self,
        source_generation: i64,
        candidate_generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let phase = self
            .bootstrap_read_unlocked(sql::CANDIDATE_COPY_STATE_KEY)?
            .unwrap_or_else(|| b"pending".to_vec());
        let phase = std::str::from_utf8(&phase).map_err(|error| {
            StorageError::IncompatibleStore(format!(
                "candidate CRDT copy state is invalid: {error}"
            ))
        })?;
        let phase = match phase {
            "pending" => "checkpoints",
            "checkpoints" | "manifests" | "effects" => phase,
            other => {
                return Err(StorageError::IncompatibleStore(format!(
                    "candidate CRDT copy state is invalid: {other}"
                )));
            }
        };
        let cursor = self.candidate_crdt_copy_cursor_read_unlocked()?;
        let source = self.driver.generation();
        if source != source_generation {
            return Err(StorageError::Unsatisfiable(
                "candidate CRDT copy must read the active source generation".to_owned(),
            ));
        }
        match phase {
            "checkpoints" => {
                let page = self.candidate_crdt_checkpoints_read_unlocked(&cursor)?;
                if page.is_empty() {
                    return self.candidate_crdt_copy_phase_advance_unlocked("manifests");
                }
                let next = candidate_crdt_checkpoint_cursor(page.last().expect("non-empty page"));
                self.driver.generation_write(candidate_generation);
                let written = self.transaction_unlocked(|| {
                    for checkpoint in &page {
                        self.crdt_checkpoint_write_unlocked(checkpoint)?;
                    }
                    self.candidate_crdt_copy_cursor_write_unlocked(&next, "checkpoints")
                });
                self.driver.generation_write(source_generation);
                written?;
                Ok(MigrationStep {
                    done: false,
                    records: page.len(),
                })
            }
            "manifests" => {
                let page = self.candidate_crdt_manifests_read_unlocked(&cursor)?;
                if page.is_empty() {
                    return self.candidate_crdt_copy_phase_advance_unlocked("effects");
                }
                let next = candidate_crdt_manifest_cursor(page.last().expect("non-empty page"));
                self.driver.generation_write(candidate_generation);
                let written = (|| {
                    let target = self.stored_schema_manifest_unlocked()?.ok_or_else(|| {
                        StorageError::IncompatibleStore(
                            "the candidate generation has no stored schema manifest; the active store was preserved"
                                .to_owned(),
                        )
                    })?;
                    self.transaction_unlocked(|| {
                        for manifest in &page {
                            candidate_crdt_kind_assert(&target, manifest, candidate_generation)?;
                            self.crdt_manifest_write_unlocked(manifest)?;
                        }
                        self.candidate_crdt_copy_cursor_write_unlocked(&next, "manifests")
                    })
                })();
                self.driver.generation_write(source_generation);
                written?;
                Ok(MigrationStep {
                    done: false,
                    records: page.len(),
                })
            }
            "effects" => {
                let page = self.candidate_crdt_effects_read_unlocked(&cursor)?;
                if page.is_empty() {
                    return self.candidate_crdt_copy_phase_advance_unlocked("origins");
                }
                let next = candidate_crdt_effect_cursor(page.last().expect("non-empty page"));
                self.driver.generation_write(candidate_generation);
                let written = self.transaction_unlocked(|| {
                    for effect in &page {
                        self.crdt_effect_copy_unlocked(effect)?;
                    }
                    self.candidate_crdt_copy_cursor_write_unlocked(&next, "effects")
                });
                self.driver.generation_write(source_generation);
                written?;
                Ok(MigrationStep {
                    done: false,
                    records: page.len(),
                })
            }
            _ => unreachable!("candidate CRDT copy phase was validated"),
        }
    }

    fn candidate_crdt_copy_phase_advance_unlocked(
        &self,
        phase: &str,
    ) -> Result<MigrationStep, StorageError> {
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(sql::CANDIDATE_COPY_STATE_KEY, phase.as_bytes())?;
            self.driver.execute(
                sql::DELETE_BOOTSTRAP,
                vec![text_value(sql::CANDIDATE_COPY_CURSOR_KEY.to_owned())],
            )
        })?;
        Ok(MigrationStep {
            done: false,
            records: 0,
        })
    }

    fn candidate_crdt_copy_cursor_read_unlocked(
        &self,
    ) -> Result<CandidateCrdtCursor, StorageError> {
        self.bootstrap_read_unlocked(sql::CANDIDATE_COPY_CURSOR_KEY)?
            .map(|bytes| {
                serde_json::from_slice(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "candidate CRDT copy cursor is invalid: {error}"
                    ))
                })
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }

    fn candidate_crdt_copy_cursor_write_unlocked(
        &self,
        cursor: &CandidateCrdtCursor,
        phase: &str,
    ) -> Result<(), StorageError> {
        let bytes = serde_json::to_vec(cursor)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.write_bootstrap_unlocked(sql::CANDIDATE_COPY_STATE_KEY, phase.as_bytes())?;
        self.write_bootstrap_unlocked(sql::CANDIDATE_COPY_CURSOR_KEY, &bytes)
    }

    fn candidate_crdt_checkpoints_read_unlocked(
        &self,
        cursor: &CandidateCrdtCursor,
    ) -> Result<Vec<crate::types::CrdtCheckpoint>, StorageError> {
        let mut page = Vec::with_capacity(256);
        self.driver.run_rows(
            sql::read_crdt_checkpoints_after(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(cursor.table.clone()),
                text_value(cursor.table.clone()),
                text_value(cursor.row_id.clone()),
                text_value(cursor.row_id.clone()),
                text_value(cursor.field.clone()),
                text_value(cursor.field.clone()),
                Value::from_i64(cursor.epoch),
                Value::from_i64(256),
            ],
            |row| {
                page.push(crate::types::CrdtCheckpoint {
                    table: text_at(row, 0)?,
                    row_id: text_at(row, 1)?,
                    field: text_at(row, 2)?,
                    epoch: int_at(row, 3)?,
                    kind: crate::types::CrdtFieldKind::parse_wire(&text_at(row, 4)?)
                        .ok_or_else(|| json_decode("CRDT checkpoint kind"))?,
                    hash: text_at(row, 5)?,
                    through_cursor: optional_text_at(row, 6)?,
                    bytes: blob_at(row, 7)?,
                    created_time: int_at(row, 8)?,
                });
                Ok(())
            },
        )?;
        page.iter().try_for_each(validate_crdt_checkpoint)?;
        Ok(page)
    }

    fn candidate_crdt_manifests_read_unlocked(
        &self,
        cursor: &CandidateCrdtCursor,
    ) -> Result<Vec<crate::types::CrdtFieldManifest>, StorageError> {
        let mut page = Vec::with_capacity(256);
        self.driver.run_rows(
            sql::read_crdt_manifests_after(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(cursor.table.clone()),
                text_value(cursor.table.clone()),
                text_value(cursor.row_id.clone()),
                text_value(cursor.row_id.clone()),
                text_value(cursor.field.clone()),
                Value::from_i64(256),
            ],
            |row| {
                let hash = optional_text_at(row, 9)?;
                let through_cursor = optional_text_at(row, 10)?;
                let checkpoint = match (hash, through_cursor) {
                    (Some(hash), through_cursor) => Some(crate::types::CrdtCheckpointRef {
                        hash,
                        through_cursor,
                    }),
                    (None, None) => None,
                    (None, Some(_)) => return Err(json_decode("CRDT manifest checkpoint hash")),
                };
                page.push(crate::types::CrdtFieldManifest {
                    table: text_at(row, 0)?,
                    row_id: text_at(row, 1)?,
                    field: text_at(row, 2)?,
                    kind: crate::types::CrdtFieldKind::parse_wire(&text_at(row, 3)?)
                        .ok_or_else(|| json_decode("CRDT manifest kind"))?,
                    epoch: int_at(row, 4)?,
                    version: int_at(row, 5)?,
                    frontier: blob_at(row, 6)?,
                    accepted_frontier: blob_at(row, 7)?,
                    accepted_cursor: optional_text_at(row, 8)?,
                    checkpoint,
                });
                Ok(())
            },
        )?;
        page.iter().try_for_each(validate_crdt_manifest)?;
        Ok(page)
    }

    fn candidate_crdt_effects_read_unlocked(
        &self,
        cursor: &CandidateCrdtCursor,
    ) -> Result<Vec<crate::types::CrdtEffectRecord>, StorageError> {
        let mut page = Vec::with_capacity(256);
        self.driver.run_rows(
            sql::read_crdt_effects_after_global(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(cursor.table.clone()),
                text_value(cursor.table.clone()),
                text_value(cursor.row_id.clone()),
                text_value(cursor.row_id.clone()),
                text_value(cursor.field.clone()),
                text_value(cursor.field.clone()),
                Value::from_i64(cursor.epoch),
                Value::from_i64(cursor.epoch),
                text_value(cursor.effect_id.clone()),
                Value::from_i64(256),
            ],
            |row| {
                page.push(crate::types::CrdtEffectRecord {
                    table: text_at(row, 0)?,
                    row_id: text_at(row, 1)?,
                    field: text_at(row, 2)?,
                    epoch: int_at(row, 3)?,
                    effect_id: text_at(row, 4)?,
                    peer_id: optional_text_at(row, 5)?,
                    kind: crate::types::CrdtFieldKind::parse_wire(&text_at(row, 6)?)
                        .ok_or_else(|| json_decode("CRDT effect kind"))?,
                    hash: text_at(row, 7)?,
                    intent: optional_text_at(row, 8)?
                        .map(|intent| {
                            serde_json::from_str(&intent).map_err(|error| StorageError::Decode {
                                expected: "CRDT effect intent JSON",
                                index: 8,
                                got: error.to_string(),
                            })
                        })
                        .transpose()?,
                    status: crate::types::CrdtEffectStatus::parse_wire(&text_at(row, 9)?)
                        .ok_or_else(|| json_decode("CRDT effect status"))?,
                    append_cursor: optional_text_at(row, 10)?,
                    payload: blob_at(row, 11)?,
                    created_time: int_at(row, 12)?,
                });
                Ok(())
            },
        )?;
        page.iter().try_for_each(validate_crdt_effect)?;
        Ok(page)
    }

    fn candidate_origin_copy_complete_unlocked(&self) -> Result<bool, StorageError> {
        Ok(self
            .bootstrap_read_unlocked(sql::CANDIDATE_COPY_STATE_KEY)?
            .as_deref()
            == Some(b"complete"))
    }

    fn candidate_origin_copy_cursor_read_unlocked(&self) -> Result<OriginCursor, StorageError> {
        Ok(self
            .bootstrap_read_unlocked(sql::CANDIDATE_COPY_CURSOR_KEY)?
            .map(|bytes| -> Result<OriginCursor, StorageError> {
                let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "candidate copy cursor is corrupt: {error}"
                    ))
                })?;
                Ok(OriginCursor {
                    identity_key: json_str(&value, "identityKey")?.to_owned(),
                    kind: json_i64(&value, "kind")?,
                    record_key: decode_base64_field(&value, "recordKey")?,
                })
            })
            .transpose()?
            .unwrap_or_default())
    }

    fn candidate_origin_copy_page_read_unlocked(
        &self,
        source_generation: i64,
        cursor: OriginCursor,
    ) -> Result<Vec<OriginRecord>, StorageError> {
        let mut page = Vec::with_capacity(512);
        self.driver.run_rows(
            sql::READ_ORIGIN,
            vec![
                Value::from_i64(source_generation),
                text_value(cursor.identity_key.clone()),
                text_value(cursor.identity_key.clone()),
                Value::from_i64(cursor.kind),
                text_value(cursor.identity_key.clone()),
                Value::from_i64(cursor.kind),
                Value::Blob(cursor.record_key),
                Value::from_i64(512),
            ],
            |row| {
                page.push(OriginRecord {
                    identity_key: text_at(row, 0)?,
                    kind: int_at(row, 1)?,
                    record_key: blob_at(row, 2)?,
                    codec: int_at(row, 3)?,
                    flags: int_at(row, 4)?,
                    payload: blob_at(row, 5)?,
                    payload_hash: blob_at(row, 6)?,
                });
                Ok(())
            },
        )?;
        Ok(page)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn migration_record_disposition_write(
        &self,
        generation: i64,
        identity_key: &str,
        kind: i64,
        record_key: &[u8],
        migration_id: &str,
        reason: &str,
        discard: bool,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        self.transaction_unlocked(|| {
            self.migration_record_disposition_write_unlocked(
                generation,
                identity_key,
                kind,
                record_key,
                migration_id,
                reason,
                discard,
            )
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn migration_record_disposition_write_unlocked(
        &self,
        generation: i64,
        identity_key: &str,
        kind: i64,
        record_key: &[u8],
        migration_id: &str,
        reason: &str,
        discard: bool,
    ) -> Result<(), StorageError> {
        let record = self
            .origin_record_read_unlocked(generation, identity_key, kind, record_key)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("originated record is missing".to_owned())
            })?;
        if record.flags != ORIGIN_FLAGS_NONE {
            return Err(StorageError::Unsatisfiable(
                "originated record already has a disposition".to_owned(),
            ));
        }
        let flags = if discard {
            ORIGIN_FLAG_DISCARDED
        } else {
            ORIGIN_FLAG_QUARANTINED
        };
        OriginKind::try_from(kind).map_err(|unknown| {
            StorageError::IncompatibleStore(format!("unknown originated record kind {unknown}"))
        })?;
        let codec = ORIGIN_DISPOSITION_CODEC;
        let payload = serde_json::to_vec(&serde_json::json!({
            "migrationId": migration_id,
            "reason": reason,
            "priorCodec": record.codec,
            "priorFlags": record.flags,
            "priorPayload": if discard {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(base64::encode(&record.payload))
            },
            "priorPayloadHash": base64::encode(&record.payload_hash),
        }))
        .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        let payload_hash = origin_hash(identity_key, kind, record_key, codec, flags, &payload);
        self.driver.execute(
            sql::WRITE_ORIGIN,
            vec![
                Value::from_i64(generation),
                text_value(identity_key.to_owned()),
                Value::from_i64(kind),
                Value::Blob(record_key.to_vec()),
                Value::from_i64(codec),
                Value::from_i64(flags),
                Value::Blob(payload),
                Value::Blob(payload_hash),
            ],
        )
    }

    /// Advances one bounded page of the durable queued-mutation policy.
    ///
    /// JavaScript first contributes validator-derived causal thresholds in bounded pages, then
    /// marks collection complete. Storage persists those thresholds as temporary candidate origin
    /// records and advances association, disposition, and cleanup phases with a durable cursor.
    /// Every transaction writes at most 256 threshold or association records. Association fanout
    /// within one envelope has its own durable offset, so even an unusually large mutation cannot
    /// create an unbounded write transaction.
    pub fn migration_queue_policy_write(
        &self,
        generation: i64,
        policy_json: &str,
    ) -> Result<bool, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        if policy_json.len() > QUEUE_POLICY_MAX_REQUEST_BYTES {
            return Err(StorageError::Unsatisfiable(
                "candidate queue policy request exceeds the bounded input size".to_owned(),
            ));
        }
        let policy: serde_json::Value =
            serde_json::from_str(policy_json).map_err(|error| StorageError::Decode {
                expected: "candidate queue policy JSON",
                index: 0,
                got: error.to_string(),
            })?;
        let threshold_values = policy
            .get("thresholds")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| json_decode("candidate queue policy thresholds"))?;
        if threshold_values.len() > QUEUE_POLICY_PAGE_SIZE {
            return Err(StorageError::Unsatisfiable(format!(
                "candidate queue policy accepts at most {QUEUE_POLICY_PAGE_SIZE} thresholds per call"
            )));
        }
        let thresholds = threshold_values
            .iter()
            .map(|entry| {
                Ok((
                    json_str(entry, "identityKey")?.to_owned(),
                    json_i64(entry, "commitSeq")?,
                ))
            })
            .collect::<Result<BTreeMap<_, _>, StorageError>>()?;
        let collect_complete = policy
            .get("collectComplete")
            .and_then(serde_json::Value::as_bool)
            .ok_or_else(|| json_decode("candidate queue policy collection state"))?;
        let collection_cursor = policy
            .get("cursor")
            .filter(|cursor| !cursor.is_null())
            .map(|cursor| -> Result<OriginCursor, StorageError> {
                Ok(OriginCursor {
                    identity_key: json_str(cursor, "identityKey")?.to_owned(),
                    kind: json_i64(cursor, "kind")?,
                    record_key: decode_base64_field(cursor, "recordKey")?,
                })
            })
            .transpose()?;
        let state = self
            .bootstrap_read_unlocked(sql::CANDIDATE_QUEUE_POLICY_STATE_KEY)?
            .and_then(|value| String::from_utf8(value).ok())
            .unwrap_or_else(|| "collecting".to_owned());
        if state == "complete" {
            return Ok(true);
        }
        if state == "collecting" {
            return self.transaction_unlocked(|| {
                for (identity, commit_seq) in &thresholds {
                    self.queue_policy_threshold_write_unlocked(generation, identity, *commit_seq)?;
                }
                if let Some(cursor) = &collection_cursor {
                    self.queue_policy_cursor_write_unlocked(cursor, None)?;
                }
                if !collect_complete {
                    return Ok(false);
                }
                let has_threshold = self.driver.run_row(
                    sql::HAS_ORIGIN_KIND,
                    vec![
                        Value::from_i64(generation),
                        Value::from_i64(OriginKind::CandidatePolicy as i64),
                    ],
                    |_| Ok(()),
                )?;
                let complete = has_threshold.is_none();
                self.write_bootstrap_unlocked(
                    sql::CANDIDATE_QUEUE_POLICY_STATE_KEY,
                    if complete { b"complete" } else { b"associate" },
                )?;
                Ok(complete)
            });
        }
        if !thresholds.is_empty() || collection_cursor.is_some() {
            return Err(StorageError::IncompatibleStore(
                "candidate queue policy received collection data after collection completed"
                    .to_owned(),
            ));
        }

        match state.as_str() {
            "associate" => self.queue_policy_association_page_unlocked(generation),
            "apply" => self.queue_policy_apply_page_unlocked(generation),
            "cleanup" => self.queue_policy_cleanup_page_unlocked(generation),
            other => Err(StorageError::IncompatibleStore(format!(
                "candidate queue policy phase is invalid: {other}"
            ))),
        }
    }

    /// Read the durable queue-policy phase and validator-collection cursor.
    pub fn migration_queue_policy_state_read(
        &self,
        generation: i64,
    ) -> Result<String, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        let state = self
            .bootstrap_read_unlocked(sql::CANDIDATE_QUEUE_POLICY_STATE_KEY)?
            .and_then(|value| String::from_utf8(value).ok())
            .unwrap_or_else(|| "collecting".to_owned());
        let cursor = self.queue_policy_cursor_read_unlocked()?;
        serde_json::to_string(&serde_json::json!({
            "done": state == "complete",
            "state": state,
            "cursor": (cursor.origin != OriginCursor::default())
                .then(|| origin_cursor_json(&cursor.origin)),
        }))
        .map_err(|error| StorageError::Unsatisfiable(error.to_string()))
    }

    fn queue_policy_threshold_write_unlocked(
        &self,
        generation: i64,
        identity: &str,
        commit_seq: i64,
    ) -> Result<(), StorageError> {
        let key = origin_key(&[b"threshold"]);
        let previous = self
            .origin_record_read_unlocked(
                generation,
                identity,
                OriginKind::CandidatePolicy as i64,
                &key,
            )?
            .map(|record| -> Result<i64, StorageError> {
                let value: serde_json::Value = serde_json::from_slice(&record.payload)
                    .map_err(|error| json_decode(&error.to_string()))?;
                json_i64(&value, "commitSeq")
            })
            .transpose()?;
        let commit_seq = previous.map_or(commit_seq, |previous| previous.min(commit_seq));
        let payload = serde_json::to_vec(&serde_json::json!({ "commitSeq": commit_seq }))
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.origin_write_for_generation_identity_unlocked(
            generation,
            identity,
            OriginKind::CandidatePolicy,
            &key,
            &payload,
        )
    }

    fn queue_policy_threshold_read_unlocked(
        &self,
        generation: i64,
        identity: &str,
    ) -> Result<Option<i64>, StorageError> {
        self.origin_record_read_unlocked(
            generation,
            identity,
            OriginKind::CandidatePolicy as i64,
            &origin_key(&[b"threshold"]),
        )?
        .map(|record| {
            let value: serde_json::Value = serde_json::from_slice(&record.payload)
                .map_err(|error| json_decode(&error.to_string()))?;
            json_i64(&value, "commitSeq")
        })
        .transpose()
    }

    fn queue_policy_marker_write_unlocked(
        &self,
        generation: i64,
        identity: &str,
        parts: &[&[u8]],
    ) -> Result<(), StorageError> {
        self.origin_write_for_generation_identity_unlocked(
            generation,
            identity,
            OriginKind::CandidatePolicy,
            &origin_key(parts),
            b"{}",
        )
    }

    fn queue_policy_marker_has_unlocked(
        &self,
        generation: i64,
        identity: &str,
        parts: &[&[u8]],
    ) -> Result<bool, StorageError> {
        Ok(self
            .origin_record_read_unlocked(
                generation,
                identity,
                OriginKind::CandidatePolicy as i64,
                &origin_key(parts),
            )?
            .is_some())
    }

    fn queue_policy_cursor_read_unlocked(&self) -> Result<QueuePolicyCursor, StorageError> {
        self.bootstrap_read_unlocked(sql::CANDIDATE_QUEUE_POLICY_CURSOR_KEY)?
            .map(|bytes| {
                let value: serde_json::Value = serde_json::from_slice(&bytes)
                    .map_err(|error| json_decode(&error.to_string()))?;
                let association_offset = value
                    .get("associationOffset")
                    .map(|offset| {
                        offset
                            .as_u64()
                            .and_then(|offset| usize::try_from(offset).ok())
                            .ok_or_else(|| json_decode("associationOffset"))
                    })
                    .transpose()?;
                Ok(QueuePolicyCursor {
                    origin: OriginCursor {
                        identity_key: json_str(&value, "identityKey")?.to_owned(),
                        kind: json_i64(&value, "kind")?,
                        record_key: decode_base64_field(&value, "recordKey")?,
                    },
                    association_offset,
                })
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }

    fn queue_policy_cursor_write_unlocked(
        &self,
        cursor: &OriginCursor,
        association_offset: Option<usize>,
    ) -> Result<(), StorageError> {
        let mut value = origin_cursor_json(cursor);
        if let Some(offset) = association_offset {
            value
                .as_object_mut()
                .expect("origin cursor JSON is an object")
                .insert("associationOffset".to_owned(), serde_json::json!(offset));
        }
        let encoded = serde_json::to_vec(&value)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.write_bootstrap_unlocked(sql::CANDIDATE_QUEUE_POLICY_CURSOR_KEY, &encoded)
    }

    fn queue_policy_phase_write_unlocked(&self, phase: &str) -> Result<(), StorageError> {
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(sql::CANDIDATE_QUEUE_POLICY_STATE_KEY, phase.as_bytes())?;
            self.driver.execute(
                sql::DELETE_BOOTSTRAP,
                vec![text_value(
                    sql::CANDIDATE_QUEUE_POLICY_CURSOR_KEY.to_owned(),
                )],
            )
        })
    }

    fn queue_policy_association_page_unlocked(
        &self,
        generation: i64,
    ) -> Result<bool, StorageError> {
        let cursor = self.queue_policy_cursor_read_unlocked()?;
        if let Some(offset) = cursor.association_offset {
            let record = self
                .origin_record_read_unlocked(
                    generation,
                    &cursor.origin.identity_key,
                    cursor.origin.kind,
                    &cursor.origin.record_key,
                )?
                .ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "candidate queue association record disappeared".to_owned(),
                    )
                })?;
            return self
                .queue_policy_association_record_write_unlocked(generation, &record, offset);
        }
        let page =
            self.origin_page_read_unlocked(generation, &cursor.origin, QUEUE_POLICY_PAGE_SIZE)?;
        let Some(next) = page.last().map(|record| OriginCursor {
            identity_key: record.identity_key.clone(),
            kind: record.kind,
            record_key: record.record_key.clone(),
        }) else {
            self.queue_policy_phase_write_unlocked("apply")?;
            return Ok(false);
        };
        for record in page.iter().filter(|record| {
            record.flags == ORIGIN_FLAGS_NONE && record.kind == OriginKind::PushEnvelope as i64
        }) {
            let Some(threshold) =
                self.queue_policy_threshold_read_unlocked(generation, &record.identity_key)?
            else {
                continue;
            };
            let value: serde_json::Value = serde_json::from_slice(&record.payload)
                .map_err(|error| json_decode(&error.to_string()))?;
            if json_i64(&value, "commitSeq")? >= threshold {
                return self.queue_policy_association_record_write_unlocked(generation, record, 0);
            }
        }
        self.transaction_unlocked(|| self.queue_policy_cursor_write_unlocked(&next, None))?;
        Ok(false)
    }

    fn queue_policy_association_record_write_unlocked(
        &self,
        generation: i64,
        record: &OriginRecord,
        offset: usize,
    ) -> Result<bool, StorageError> {
        let value: serde_json::Value = serde_json::from_slice(&record.payload)
            .map_err(|error| json_decode(&error.to_string()))?;
        let origin = OriginCursor {
            identity_key: record.identity_key.clone(),
            kind: record.kind,
            record_key: record.record_key.clone(),
        };
        self.transaction_unlocked(|| {
            let mut ordinal = 0_usize;
            let mut written = 0_usize;
            let mut write = |parts: &[&[u8]]| -> Result<(), StorageError> {
                if ordinal >= offset && written < QUEUE_POLICY_PAGE_SIZE {
                    self.queue_policy_marker_write_unlocked(
                        generation,
                        &record.identity_key,
                        parts,
                    )?;
                    written += 1;
                }
                ordinal = ordinal.saturating_add(1);
                Ok(())
            };
            for entry in json_array_values(&value, "localSchedules")? {
                let id = entry
                    .as_str()
                    .ok_or_else(|| json_decode("localSchedules"))?;
                write(&[b"schedule", id.as_bytes()])?;
            }
            for entry in json_array_values(&value, "localInserts")? {
                let id = entry.as_str().ok_or_else(|| json_decode("localInserts"))?;
                write(&[b"local", id.as_bytes()])?;
            }
            for field in ["afterImages", "crdt", "revisionCheckpoints"] {
                for item in json_array_values(&value, field)? {
                    if let (Some(table), Some(id)) = (
                        item.get("table").and_then(serde_json::Value::as_str),
                        item.get("rowId").and_then(serde_json::Value::as_str),
                    ) {
                        write(&[b"row", table.as_bytes(), id.as_bytes()])?;
                        if id.starts_with("local:") {
                            write(&[b"local", id.as_bytes()])?;
                        }
                    }
                }
            }
            if offset > ordinal {
                return Err(StorageError::IncompatibleStore(
                    "candidate queue association offset exceeds its envelope".to_owned(),
                ));
            }
            let next = offset.saturating_add(written);
            self.queue_policy_cursor_write_unlocked(&origin, (next < ordinal).then_some(next))
        })?;
        Ok(false)
    }

    fn queue_policy_apply_page_unlocked(&self, generation: i64) -> Result<bool, StorageError> {
        let cursor = self.queue_policy_cursor_read_unlocked()?;
        let page =
            self.origin_page_read_unlocked(generation, &cursor.origin, QUEUE_POLICY_PAGE_SIZE)?;
        let Some(next) = page.last().map(|record| OriginCursor {
            identity_key: record.identity_key.clone(),
            kind: record.kind,
            record_key: record.record_key.clone(),
        }) else {
            self.queue_policy_phase_write_unlocked("cleanup")?;
            return Ok(false);
        };
        self.transaction_unlocked(|| {
            for record in page
                .iter()
                .filter(|record| record.flags == ORIGIN_FLAGS_NONE)
            {
                let Some(threshold) =
                    self.queue_policy_threshold_read_unlocked(generation, &record.identity_key)?
                else {
                    continue;
                };
                let kind = OriginKind::try_from(record.kind).map_err(|unknown| {
                    StorageError::IncompatibleStore(format!(
                        "unknown originated record kind {unknown}"
                    ))
                })?;
                let value = || -> Result<serde_json::Value, StorageError> {
                    serde_json::from_slice(&record.payload)
                        .map_err(|error| json_decode(&error.to_string()))
                };
                let selected = match kind {
                    OriginKind::PushEnvelope | OriginKind::CrdtEffect => {
                        json_i64(&value()?, "commitSeq")? >= threshold
                    }
                    OriginKind::Schedule => {
                        let value = value()?;
                        self.queue_policy_marker_has_unlocked(
                            generation,
                            &record.identity_key,
                            &[b"schedule", json_str(&value, "jobId")?.as_bytes()],
                        )?
                    }
                    OriginKind::IdMapping | OriginKind::LocalField => {
                        let value = value()?;
                        let field = if kind == OriginKind::IdMapping {
                            "localId"
                        } else {
                            "id"
                        };
                        self.queue_policy_marker_has_unlocked(
                            generation,
                            &record.identity_key,
                            &[b"local", json_str(&value, field)?.as_bytes()],
                        )?
                    }
                    OriginKind::Revision => {
                        let value = value()?;
                        self.queue_policy_marker_has_unlocked(
                            generation,
                            &record.identity_key,
                            &[
                                b"row",
                                json_str(&value, "table")?.as_bytes(),
                                json_str(&value, "id")?.as_bytes(),
                            ],
                        )?
                    }
                    _ => false,
                };
                if selected {
                    self.migration_record_disposition_write_unlocked(
                        generation,
                        &record.identity_key,
                        record.kind,
                        &record.record_key,
                        "__embedded_queue_contract__",
                        "queued mutation depends on state rejected by the target contract",
                        false,
                    )?;
                }
            }
            self.queue_policy_cursor_write_unlocked(&next, None)
        })?;
        Ok(false)
    }

    fn queue_policy_cleanup_page_unlocked(&self, generation: i64) -> Result<bool, StorageError> {
        let deleted = self.transaction_unlocked(|| {
            self.driver.execute(
                sql::DELETE_ORIGIN_KIND_PAGE,
                vec![
                    Value::from_i64(generation),
                    Value::from_i64(OriginKind::CandidatePolicy as i64),
                ],
            )?;
            Ok(self.driver.changes())
        })?;
        if deleted != 0 {
            return Ok(false);
        }
        self.queue_policy_phase_write_unlocked("complete")?;
        Ok(true)
    }

    fn ensure_candidate_unlocked(&self, generation: i64) -> Result<(), StorageError> {
        let active_generation = self
            .bootstrap_i64_read_unlocked(sql::ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the store was preserved".to_owned(),
                )
            })?;
        if self
            .bootstrap_read_unlocked(sql::CANDIDATE_RETIRE_STATE_KEY)?
            .as_deref()
            == Some(b"authorized")
        {
            return Err(StorageError::Unsatisfiable(
                "candidate generation is authorized only for retirement".to_owned(),
            ));
        }
        if self.bootstrap_i64_read_unlocked(sql::CANDIDATE_GENERATION_KEY)? == Some(generation)
            && self.bootstrap_i64_read_unlocked(sql::CANDIDATE_SOURCE_KEY)?
                == Some(active_generation)
        {
            return Ok(());
        }
        Err(StorageError::Unsatisfiable(
            "candidate generation is not owned by the active generation".to_owned(),
        ))
    }

    fn origin_record_read_unlocked(
        &self,
        generation: i64,
        identity_key: &str,
        kind: i64,
        record_key: &[u8],
    ) -> Result<Option<OriginRecord>, StorageError> {
        self.driver.run_row(
            sql::READ_ORIGIN_ONE,
            vec![
                Value::from_i64(generation),
                text_value(identity_key.to_owned()),
                Value::from_i64(kind),
                Value::Blob(record_key.to_vec()),
            ],
            |row| {
                Ok(OriginRecord {
                    identity_key: text_at(row, 0)?,
                    kind: int_at(row, 1)?,
                    record_key: blob_at(row, 2)?,
                    codec: int_at(row, 3)?,
                    flags: int_at(row, 4)?,
                    payload: blob_at(row, 5)?,
                    payload_hash: blob_at(row, 6)?,
                })
            },
        )
    }

    /// Reset the unpublished projection to the exact target schema in one durable transaction.
    /// Production callers then bind the target and advance bounded materialization steps.
    pub fn migration_finalize_prepare(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        validate_store_schema(schema)?;
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        if self.bootstrap_i64_read_unlocked(sql::ACTIVE_GENERATION_KEY)?
            != Some(self.driver.generation())
        {
            return Err(StorageError::Unsatisfiable(
                "candidate setup must be unbound before cutover".to_owned(),
            ));
        }
        let candidate_target = self
            .bootstrap_contract_read_unlocked(sql::CANDIDATE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate target contract is missing; the active store was preserved"
                        .to_owned(),
                )
            })?;
        let target = StoreContract::for_schema(schema);
        let active = self
            .bootstrap_contract_read_unlocked(sql::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "active contract is missing; the active store was preserved".to_owned(),
                )
            })?;
        self.leader_fence_validate_for_contract_unlocked(&active)?;
        let active_setup = self.setup_hash_read_unlocked(sql::ACTIVE_SETUP_HASH_KEY)?;
        let target_setup = Self::target_setup_hash(&active_setup, schema);
        let candidate_setup = self.setup_hash_read_unlocked(sql::CANDIDATE_SETUP_HASH_KEY)?;
        if candidate_target != target {
            return Err(StorageError::IncompatibleStore(
                "candidate contract no longer matches the target".to_owned(),
            ));
        }
        if candidate_setup != target_setup {
            return Err(StorageError::IncompatibleStore(
                "candidate setup plan no longer matches the target; the active store was preserved"
                    .to_owned(),
            ));
        }
        if !matches!(
            self.bootstrap_read_unlocked(sql::CANDIDATE_SETUP_STATE_KEY)?
                .as_deref(),
            Some(b"complete" | b"skipped")
        ) {
            return Err(StorageError::Unsatisfiable(
                "candidate app setup has not completed".to_owned(),
            ));
        }
        if self
            .bootstrap_read_unlocked(sql::CANDIDATE_QUEUE_POLICY_STATE_KEY)?
            .as_deref()
            != Some(b"complete")
        {
            return Err(StorageError::Unsatisfiable(
                "candidate queued-mutation policy has not completed".to_owned(),
            ));
        }
        let finalize_state = self
            .bootstrap_read_unlocked(sql::CANDIDATE_FINALIZE_STATE_KEY)?
            .unwrap_or_else(|| b"pending".to_vec());
        if finalize_state.as_slice() == b"running" {
            return Ok(());
        }
        if finalize_state.as_slice() != b"pending" {
            return Err(StorageError::IncompatibleStore(
                "candidate finalization state is invalid; the active store was preserved"
                    .to_owned(),
            ));
        }
        let previous_generation = self.driver.generation();
        let previous_tables = lock(&self.tables).clone();
        *lock(&self.tables) = schema
            .tables
            .iter()
            .map(|table| {
                (
                    table.name.clone(),
                    Arc::new(TableRuntime::new(table.clone())),
                )
            })
            .collect();
        self.driver.generation_write(generation);
        // Setup may have used source-only tables. Resetting, the materialization cursor, and the
        // running marker commit together, so a killed process observes either the workspace or a
        // clean target projection and never a half-reset generation.
        let reset = self.transaction_unlocked(|| {
            self.reset_candidate_projection_unlocked(schema, generation)?;
            self.write_bootstrap_unlocked(sql::CANDIDATE_FINALIZE_STATE_KEY, b"running")
        });
        self.driver.generation_write(previous_generation);
        *lock(&self.tables) = previous_tables;
        reset
    }

    /// Atomically publish a fully materialized and validated target generation.
    #[allow(clippy::too_many_lines)]
    pub fn migration_cutover(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        validate_store_schema(schema)?;
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        let active_generation = self
            .bootstrap_i64_read_unlocked(sql::ACTIVE_GENERATION_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "bootstrap has no active generation; the active store was preserved".to_owned(),
                )
            })?;
        if self.driver.generation() != active_generation {
            return Err(StorageError::Unsatisfiable(
                "candidate must be unbound before cutover".to_owned(),
            ));
        }
        if self
            .bootstrap_read_unlocked(sql::CANDIDATE_FINALIZE_STATE_KEY)?
            .as_deref()
            != Some(b"running")
            || self
                .bootstrap_read_unlocked(sql::CANDIDATE_MATERIALIZE_STATE_KEY)?
                .as_deref()
                != Some(b"complete")
        {
            return Err(StorageError::Unsatisfiable(
                "candidate target materialization has not completed".to_owned(),
            ));
        }
        let candidate_target = self
            .bootstrap_contract_read_unlocked(sql::CANDIDATE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "candidate target contract is missing; the active store was preserved"
                        .to_owned(),
                )
            })?;
        let target = StoreContract::for_schema(schema);
        let active = self
            .bootstrap_contract_read_unlocked(sql::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "active contract is missing; the active store was preserved".to_owned(),
                )
            })?;
        self.leader_fence_validate_for_contract_unlocked(&active)?;
        let active_setup = self.setup_hash_read_unlocked(sql::ACTIVE_SETUP_HASH_KEY)?;
        let target_setup = Self::target_setup_hash(&active_setup, schema);
        let candidate_setup = self.setup_hash_read_unlocked(sql::CANDIDATE_SETUP_HASH_KEY)?;
        if candidate_target != target {
            return Err(StorageError::IncompatibleStore(
                "candidate contract no longer matches the target".to_owned(),
            ));
        }
        if candidate_setup != target_setup {
            return Err(StorageError::IncompatibleStore(
                "candidate setup plan no longer matches the target; the active store was preserved"
                    .to_owned(),
            ));
        }
        let previous_generation = self.driver.generation();
        let previous_tables = lock(&self.tables).clone();
        *lock(&self.tables) = schema
            .tables
            .iter()
            .map(|table| {
                (
                    table.name.clone(),
                    Arc::new(TableRuntime::new(table.clone())),
                )
            })
            .collect();
        self.driver.generation_write(generation);
        if let Err(error) = self.validate_physical_schema_unlocked(schema) {
            self.driver.generation_write(previous_generation);
            *lock(&self.tables) = previous_tables;
            return Err(error);
        }
        // Capture every fallible activation read while the candidate is still unpublished. Once
        // the pointer transaction commits, this function must return published semantics rather
        // than an ordinary error that could be mistaken for "the old generation is still active".
        let candidate_activation = (|| {
            Ok::<_, StorageError>((
                self.commit_seq_high_unlocked()?,
                self.creation_time_high_unlocked()?,
            ))
        })();
        let (candidate_max_commit_seq, candidate_high) = match candidate_activation {
            Ok(state) => state,
            Err(error) => {
                self.driver.generation_write(previous_generation);
                *lock(&self.tables) = previous_tables;
                return Err(error);
            }
        };
        let candidate_tables = lock(&self.tables).clone();
        self.driver.generation_write(previous_generation);

        if let Err(error) = self.driver.execute("PRAGMA synchronous = FULL", Vec::new()) {
            *lock(&self.tables) = previous_tables;
            return Err(error);
        }
        let contract = match serde_json::to_vec(&target) {
            Ok(contract) => contract,
            Err(error) => {
                drop(
                    self.driver
                        .execute("PRAGMA synchronous = NORMAL", Vec::new()),
                );
                *lock(&self.tables) = previous_tables;
                return Err(StorageError::Unsatisfiable(error.to_string()));
            }
        };
        let cutover = self.transaction_unlocked(|| {
            if self.bootstrap_i64_read_unlocked(sql::ACTIVE_GENERATION_KEY)?
                != Some(active_generation)
            {
                return Err(StorageError::IncompatibleStore(
                    "active generation changed during migration".to_owned(),
                ));
            }
            self.write_bootstrap_unlocked(
                sql::ACTIVE_GENERATION_KEY,
                generation.to_string().as_bytes(),
            )?;
            self.write_bootstrap_unlocked(sql::ACTIVE_CONTRACT_KEY, &contract)?;
            self.write_bootstrap_unlocked(sql::ACTIVE_SETUP_HASH_KEY, target_setup.as_bytes())?;
            // The semantic contract and SQLite epoch describe one published store version. Keep
            // them in the same cutover transaction so a process restart can never observe the new
            // generation through the old runtime epoch (or vice versa).
            self.driver
                .execute(&sql::write_user_version(DURABLE_STORE_EPOCH), Vec::new())?;
            let mut retired = self.retired_generations_read_unlocked()?;
            if !retired.contains(&active_generation) {
                retired.push(active_generation);
            }
            self.retired_generations_write_unlocked(&retired)?;
            for key in [
                sql::CANDIDATE_GENERATION_KEY,
                sql::CANDIDATE_SOURCE_KEY,
                sql::CANDIDATE_CONTRACT_KEY,
                sql::CANDIDATE_SETUP_HASH_KEY,
                sql::CANDIDATE_COPY_STATE_KEY,
                sql::CANDIDATE_MATERIALIZE_STATE_KEY,
                sql::CANDIDATE_SETUP_STATE_KEY,
                sql::CANDIDATE_FINALIZE_STATE_KEY,
                sql::CANDIDATE_COPY_CURSOR_KEY,
                sql::CANDIDATE_MATERIALIZE_CURSOR_KEY,
                sql::CANDIDATE_QUEUE_POLICY_STATE_KEY,
                sql::CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
                sql::CANDIDATE_RETIRE_STATE_KEY,
            ] {
                self.driver
                    .execute(sql::DELETE_BOOTSTRAP, vec![text_value(key.to_owned())])?;
            }
            Ok(())
        });
        let normal = self
            .driver
            .execute("PRAGMA synchronous = NORMAL", Vec::new());
        if let Err(error) = cutover {
            *lock(&self.tables) = previous_tables;
            return Err(error);
        }
        // Durability was already provided by the FULL cutover transaction. Restoring the
        // connection's performance mode is best-effort and cannot roll publication back.
        drop(normal);
        self.driver.generation_write(generation);
        *lock(&self.tables) = candidate_tables;
        lock(&self.plans).clear();
        self.reset_commit_seq_cache(candidate_max_commit_seq);
        lock(&self.clock).observe(candidate_high);
        *lock(&self.peer_id) = None;
        self.driver.clear_statements();
        Ok(())
    }

    /// Compatibility wrapper for direct Rust callers. Production bindings use finalize-prepare,
    /// bounded materialization steps, and cutover as separate event-loop turns.
    pub fn migration_commit(
        &self,
        schema: &StoreSchema,
        generation: i64,
    ) -> Result<(), StorageError> {
        self.migration_finalize_prepare(schema, generation)?;
        self.migration_bind_prepare(schema, generation)?;
        let materialized = (|| {
            while !self.migration_materialize_step(generation)?.done {}
            Ok::<_, StorageError>(())
        })();
        let unbound = self.migration_unbind();
        materialized?;
        unbound?;
        self.migration_cutover(schema, generation)
    }

    /// Materialize at most one originated-record page into the bound candidate generation.
    pub fn migration_materialize_step(
        &self,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.ensure_candidate_unlocked(generation)?;
        if self.driver.generation() != generation {
            return Err(StorageError::Unsatisfiable(
                "candidate materialization requires that generation to be bound".to_owned(),
            ));
        }
        self.materialize_candidate_step_unlocked(generation)
    }

    fn materialize_candidate_step_unlocked(
        &self,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let materialized = self
            .bootstrap_read_unlocked(sql::CANDIDATE_MATERIALIZE_STATE_KEY)?
            .as_deref()
            == Some(b"complete");
        if materialized {
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        }
        let cursor = self
            .bootstrap_read_unlocked(sql::CANDIDATE_MATERIALIZE_CURSOR_KEY)?
            .map(|bytes| -> Result<OriginCursor, StorageError> {
                let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
                    StorageError::IncompatibleStore(format!(
                        "candidate materialization cursor is corrupt: {error}"
                    ))
                })?;
                Ok(OriginCursor {
                    identity_key: json_str(&value, "identityKey")?.to_owned(),
                    kind: json_i64(&value, "kind")?,
                    record_key: decode_base64_field(&value, "recordKey")?,
                })
            })
            .transpose()?
            .unwrap_or_default();
        let page = self.origin_page_read_unlocked(generation, &cursor, 512)?;
        if page.is_empty() {
            self.transaction_unlocked(|| {
                self.write_bootstrap_unlocked(sql::CANDIDATE_MATERIALIZE_STATE_KEY, b"complete")?;
                self.driver.execute(
                    sql::DELETE_BOOTSTRAP,
                    vec![text_value(sql::CANDIDATE_MATERIALIZE_CURSOR_KEY.to_owned())],
                )
            })?;
            return Ok(MigrationStep {
                done: true,
                records: 0,
            });
        }
        let next = page
            .last()
            .map(|record| OriginCursor {
                identity_key: record.identity_key.clone(),
                kind: record.kind,
                record_key: record.record_key.clone(),
            })
            .expect("non-empty materialization page");
        let encoded = serde_json::to_vec(&origin_cursor_json(&next))
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        *lock(&self.candidate_seed_source) = self.candidate_source_schema_unlocked(generation)?;
        let written = self.transaction_unlocked(|| {
            for record in &page {
                self.materialize_checked_origin_record_unlocked(record)?;
            }
            self.write_bootstrap_unlocked(sql::CANDIDATE_MATERIALIZE_STATE_KEY, b"running")?;
            self.write_bootstrap_unlocked(sql::CANDIDATE_MATERIALIZE_CURSOR_KEY, &encoded)
        });
        *lock(&self.candidate_seed_source) = None;
        written?;
        Ok(MigrationStep {
            done: false,
            records: page.len(),
        })
    }

    /// The schema the generation this candidate was created from publishes, read while the
    /// candidate generation is bound.
    fn candidate_source_schema_unlocked(
        &self,
        generation: i64,
    ) -> Result<Option<Arc<StoreSchema>>, StorageError> {
        let Some(source) = self.bootstrap_i64_read_unlocked(sql::CANDIDATE_SOURCE_KEY)? else {
            return Ok(None);
        };
        if source == generation {
            return Ok(None);
        }
        self.driver.generation_write(source);
        let schema = self.stored_schema_manifest_unlocked();
        self.driver.generation_write(generation);
        Ok(schema?.map(Arc::new))
    }

    /// The CRDT field paths this materialization must leave in the durable row instead of stripping.
    ///
    /// A field the target declares CRDT, the source generation declared plain, and the candidate
    /// repository holds no causal state for is a seeded conversion in progress: the envelope's
    /// after-image carries the plain value and nothing else does. Leaving it lands the row in the
    /// state a row predating the change already occupies, which `crdt_forked_field_unlocked` reads
    /// as the seed for the first local edit. Stripping it instead loses the value outright.
    fn candidate_seed_keep_unlocked(
        &self,
        table: &TableDef,
        row_id: &str,
    ) -> Result<Vec<String>, StorageError> {
        if table.placement != TablePlacement::Replicated || table.crdt_fields.is_empty() {
            return Ok(Vec::new());
        }
        let Some(source) = lock(&self.candidate_seed_source).clone() else {
            return Ok(Vec::new());
        };
        let Some(source_table) = source.tables.iter().find(|def| def.name == table.name) else {
            return Ok(Vec::new());
        };
        let mut keep = Vec::new();
        for field in &table.crdt_fields {
            let declared_plain = !source_table
                .crdt_fields
                .iter()
                .any(|def| def.field == field.field)
                && !source_table
                    .local_fields
                    .iter()
                    .any(|def| def.field == field.field);
            if declared_plain
                && self
                    .crdt_manifest_read_unlocked(&table.name, row_id, &field.field)?
                    .is_none()
            {
                keep.push(field.field.clone());
            }
        }
        Ok(keep)
    }

    fn origin_page_read_unlocked(
        &self,
        generation: i64,
        after: &OriginCursor,
        page_size: usize,
    ) -> Result<Vec<OriginRecord>, StorageError> {
        let mut records = Vec::with_capacity(page_size);
        self.driver.run_rows(
            sql::READ_ORIGIN,
            vec![
                Value::from_i64(generation),
                text_value(after.identity_key.clone()),
                text_value(after.identity_key.clone()),
                Value::from_i64(after.kind),
                text_value(after.identity_key.clone()),
                Value::from_i64(after.kind),
                Value::Blob(after.record_key.clone()),
                Value::from_i64(page_size as i64),
            ],
            |row| {
                records.push(OriginRecord {
                    identity_key: text_at(row, 0)?,
                    kind: int_at(row, 1)?,
                    record_key: blob_at(row, 2)?,
                    codec: int_at(row, 3)?,
                    flags: int_at(row, 4)?,
                    payload: blob_at(row, 5)?,
                    payload_hash: blob_at(row, 6)?,
                });
                Ok(())
            },
        )?;
        Ok(records)
    }

    fn materialize_checked_origin_record_unlocked(
        &self,
        record: &OriginRecord,
    ) -> Result<(), StorageError> {
        let expected = origin_hash(
            &record.identity_key,
            record.kind,
            &record.record_key,
            record.codec,
            record.flags,
            &record.payload,
        );
        if expected != record.payload_hash {
            return Err(StorageError::IncompatibleStore(
                "originated record checksum mismatch; candidate was not activated".to_owned(),
            ));
        }
        if record.flags & (ORIGIN_FLAG_QUARANTINED | ORIGIN_FLAG_DISCARDED) != 0 {
            origin_disposition_decode(record)?;
            return Ok(());
        }
        let (kind, value) = origin_decode(record.kind, record.codec, &record.payload)?;
        let previous_identity = self.identity_key.clone();
        self.identity_key.write(record.identity_key.clone());
        let materialized = self.materialize_origin_record_unlocked(kind, record, &value);
        self.identity_key.write(previous_identity);
        materialized
    }

    #[allow(clippy::too_many_lines)]
    fn materialize_origin_record_unlocked(
        &self,
        kind: OriginKind,
        record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        match kind {
            OriginKind::Identity => {
                let selector = std::str::from_utf8(&record.record_key).map_err(|error| {
                    StorageError::Decode {
                        expected: "identity selector key",
                        index: 0,
                        got: error.to_string(),
                    }
                })?;
                self.write_meta_for_identity_unlocked(
                    selector,
                    IDENTITY_STATE_META,
                    std::str::from_utf8(&record.payload).map_err(|error| StorageError::Decode {
                        expected: "identity state JSON",
                        index: 0,
                        got: error.to_string(),
                    })?,
                )
            }
            OriginKind::DeviceDocument => {
                let table_name = json_str(value, "table")?;
                let table = self.runtime(table_name)?;
                if table.def.placement != TablePlacement::Device {
                    return Err(StorageError::Unsatisfiable(format!(
                        "originated device document targets non-device table {table_name}"
                    )));
                }
                let data = json_str(value, "data")?;
                let object =
                    serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(data)
                        .map_err(|error| json_decode(&error.to_string()))?;
                let columns = crate::crdt::extract_cols(&table.def, &object)?;
                self.doc_write_unlocked(
                    &DocWrite {
                        table: table_name.to_owned(),
                        id: json_str(value, "id")?.to_owned(),
                        data: data.to_owned(),
                        cols: columns,
                        creation_time: json_f64(value, "creationTime")?,
                    },
                    &table,
                    false,
                )
            }
            OriginKind::LocalField => {
                let table_name = json_str(value, "table")?;
                let field = json_str(value, "field")?;
                let table = lock(&self.tables).get(table_name).cloned();
                // A local overlay is authoritative device state, but it is only a projection when
                // the target still declares that exact replicated field. Keep incompatible
                // origins dormant in the generation instead of making a removed table or field
                // impossible to open. A later release can declare the field again and reclaim it.
                let Some(table) = table else {
                    return Ok(());
                };
                if table.def.placement != TablePlacement::Replicated
                    || !table
                        .def
                        .local_fields
                        .iter()
                        .any(|candidate| candidate.field == field)
                {
                    return Ok(());
                }
                self.driver.execute(
                    sql::write_local_field(),
                    vec![
                        text_value(record.identity_key.clone()),
                        text_value(table_name.to_owned()),
                        text_value(json_str(value, "id")?.to_owned()),
                        text_value(field.to_owned()),
                        text_value(
                            serde_json::to_string(json_value(value, "value")?)
                                .map_err(|error| json_decode(&error.to_string()))?,
                        ),
                        Value::from_f64(0.0),
                    ],
                )
            }
            OriginKind::Mutation => self.materialize_mutation_unlocked(record, value),
            OriginKind::PushEnvelope => {
                let commit_seq = json_i64(value, "commitSeq")?;
                self.commit_seq_note_unlocked(commit_seq);
                let mutation_id = json_str(value, "mutationId")?;
                let mutation_time = value
                    .get("mutationTime")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                let local_inserts = value
                    .get("localInserts")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(serde_json::Value::as_str)
                    .collect::<FxHashSet<_>>();
                for after_image in value
                    .get("afterImages")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let table_name = json_str(after_image, "table")?;
                    let document_id = json_str(after_image, "rowId")?;
                    let Some(table) = lock(&self.tables).get(table_name).cloned() else {
                        continue;
                    };
                    if table.def.placement != TablePlacement::Replicated {
                        continue;
                    }
                    let content = json_str(after_image, "content")?;
                    let op = match content {
                        "value" => {
                            let data = json_value(after_image, "value")?;
                            let object = data
                                .as_object()
                                .ok_or_else(|| json_decode("push after-image value"))?;
                            let Ok(cols) = crate::crdt::extract_cols(&table.def, object) else {
                                // The queue envelope is the durable work item. Its optimistic
                                // projection is derived and may no longer fit a narrowed target
                                // schema, so omit only that projection and let normal push
                                // settlement retire the preserved envelope.
                                continue;
                            };
                            let doc_write = DocWrite {
                                table: table_name.to_owned(),
                                id: document_id.to_owned(),
                                data: serde_json::to_string(data)
                                    .map_err(|error| json_decode(&error.to_string()))?,
                                cols,
                                creation_time: after_image
                                    .get("creationTime")
                                    .and_then(serde_json::Value::as_f64)
                                    .unwrap_or(0.0),
                            };
                            self.doc_write_unlocked(&doc_write, &table, false)?;
                            RowChangeOp::Write
                        }
                        "deleted" => RowChangeOp::Delete,
                        other => {
                            return Err(StorageError::Decode {
                                expected: "push after-image content",
                                index: 0,
                                got: other.to_owned(),
                            });
                        }
                    };
                    self.write_dirty_head_unlocked(
                        &RowKey {
                            table: table_name.to_owned(),
                            document_id: document_id.to_owned(),
                        },
                        op,
                        commit_seq,
                        mutation_time as i64,
                        mutation_time,
                        local_inserts.contains(document_id),
                    )?;
                }
                self.driver.execute(
                    sql::write_remote_cursor(),
                    vec![
                        text_value(record.identity_key.clone()),
                        text_value(format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}")),
                        Value::from_i64(commit_seq),
                        text_value(
                            std::str::from_utf8(&record.payload)
                                .map_err(|error| json_decode(&error.to_string()))?
                                .to_owned(),
                        ),
                        Value::from_i64(json_optional_i64(value, "nowMs")?.unwrap_or(0)),
                    ],
                )
            }
            OriginKind::SettlementReceipt => {
                let replay_id = json_str(value, "replayId")?;
                self.driver.execute(
                    sql::write_remote_cursor(),
                    vec![
                        text_value(record.identity_key.clone()),
                        text_value(format!("{REMOTE_RECEIPT_PREFIX}{replay_id}")),
                        Value::from_i64(json_i64(value, "commitSeq")?),
                        text_value(replay_id.to_owned()),
                        Value::from_i64(0),
                    ],
                )
            }
            OriginKind::Schedule => {
                let job = ScheduledJob {
                    job_id: json_str(value, "jobId")?.to_owned(),
                    kind: crate::types::ScheduledFunctionKind::parse(json_str(value, "kind")?)
                        .ok_or_else(|| json_decode("scheduled function kind"))?,
                    name: json_str(value, "name")?.to_owned(),
                    args: json_str(value, "args")?.to_owned(),
                    due_time: json_i64(value, "dueTime")?,
                    state: ScheduledState::decode(
                        json_str(value, "state")?,
                        json_optional_i64(value, "leaseUntil")?,
                    )
                    .ok_or_else(|| json_decode("scheduled state"))?,
                    created_time: json_i64(value, "createdTime")?,
                    updated_time: json_i64(value, "updatedTime")?,
                };
                self.schedule_write_unlocked(&job)
            }
            OriginKind::Upload => {
                let lease = UploadLease::decode(
                    json_str(value, "lease")?,
                    json_optional_str(value, "owner")?.map(str::to_owned),
                    json_optional_i64(value, "leaseUntil")?,
                )
                .ok_or_else(|| json_decode("upload lease"))?;
                self.upload_write_unlocked(&PendingUpload {
                    local_storage_id: json_str(value, "localStorageId")?.to_owned(),
                    sha256: json_str(value, "sha256")?.to_owned(),
                    size: json_i64(value, "size")?,
                    content_type: json_optional_str(value, "contentType")?.map(str::to_owned),
                    lease,
                    created_time: json_i64(value, "createdTime")?,
                    updated_time: json_i64(value, "updatedTime")?,
                })
            }
            OriginKind::Blob => self.materialize_blob_unlocked(record, value),
            OriginKind::Revision => self.materialize_revision_unlocked(record, value),
            OriginKind::CrdtEffect => {
                if value.get("payload").is_some() {
                    return Err(StorageError::IncompatibleStore(
                        "legacy CRDT snapshot-origin payload requires one-way repository migration"
                            .to_owned(),
                    ));
                }
                Ok(())
            }
            OriginKind::IdMapping => {
                let convex_id = json_optional_str(value, "convexId")?.map(str::to_owned);
                let mapping = IdMappingContent::decode(json_str(value, "state")?, convex_id)
                    .ok_or_else(|| json_decode("id mapping state"))?;
                self.id_write_unlocked(&IdMapping {
                    table: json_str(value, "table")?.to_owned(),
                    local_id: json_str(value, "localId")?.to_owned(),
                    mapping,
                    created_time: json_i64(value, "createdTime")?,
                    updated_time: json_i64(value, "updatedTime")?,
                })
            }
            OriginKind::RemoteProjection => {
                let table_name = json_str(value, "table")?;
                let local_id = json_str(value, "localDocumentId")?;
                let server_id = json_str(value, "serverDocumentId")?;
                let definition = self.replicated_def(table_name)?;
                let table = self.runtime(table_name)?;
                let head = RowHead {
                    table: table_name.to_owned(),
                    local_document_id: local_id.to_owned(),
                    current_rev_id: json_str(value, "currentRevId")?.to_owned(),
                    server_document_id: server_id.to_owned(),
                    projection_hash: json_str(value, "projectionHash")?.to_owned(),
                    current_root_id: json_optional_str(value, "currentRootId")?.map(str::to_owned),
                    current_node_id: json_optional_str(value, "currentNodeId")?.map(str::to_owned),
                    server_base: json_optional_str(value, "serverBase")?.map(str::to_owned),
                    server_row: json_optional_str(value, "serverRow")?.map(str::to_owned),
                    logical_clock: json_f64(value, "logicalClock")?,
                    updated_time: json_i64(value, "updatedTime")?,
                };
                if self
                    .read_dirty_head_unlocked(table_name, local_id)?
                    .is_none()
                {
                    if let Some(row) = head.server_row.as_deref() {
                        let write =
                            remote_doc_encode(&definition, local_id, row, head.updated_time)?;
                        self.doc_write_unlocked(&write, &table, false)?;
                    }
                }
                self.remote_doc_write_unlocked(&head)
            }
            OriginKind::RemoteMembership => {
                let table_name = json_str(value, "table")?;
                let server_id = json_str(value, "serverDocumentId")?;
                self.replicated_def(table_name)?;
                if self
                    .remote_doc_id_read_unlocked(table_name, server_id)?
                    .is_none()
                {
                    return Err(StorageError::IncompatibleStore(format!(
                        "remote membership {table_name}:{server_id} has no carried projection"
                    )));
                }
                self.driver.execute(
                    sql::write_membership(),
                    vec![
                        text_value(record.identity_key.clone()),
                        text_value(json_str(value, "subscription")?.to_owned()),
                        text_value(table_name.to_owned()),
                        text_value(server_id.to_owned()),
                        json_optional_str(value, "rangeLower")?
                            .map_or(Value::Null, |item| text_value(item.to_owned())),
                        json_optional_str(value, "rangeUpper")?
                            .map_or(Value::Null, |item| text_value(item.to_owned())),
                        json_optional_str(value, "rangeOrder")?
                            .map_or(Value::Null, |item| text_value(item.to_owned())),
                    ],
                )?;
                self.remote_subscription_state_cache_invalidate_unlocked(json_str(
                    value,
                    "subscription",
                )?);
                Ok(())
            }
            OriginKind::RemoteResult => self
                .result_write_unlocked(&ResultEntry {
                    key: json_str(value, "key")?.to_owned(),
                    function: json_str(value, "function")?.to_owned(),
                    args: json_str(value, "args")?.to_owned(),
                    schema_hash: json_str(value, "schemaHash")?.to_owned(),
                    module_hash: json_str(value, "moduleHash")?.to_owned(),
                    skeleton: decode_base64_field(value, "skeleton")?,
                    paths: decode_base64_field(value, "paths")?,
                    skeleton_hash: json_str(value, "skeletonHash")?.to_owned(),
                    clock: json_f64(value, "clock")?,
                })
                .map(|_| ()),
            OriginKind::RemoteCursor => {
                let subscription = json_str(value, "subscription")?;
                let expected = decode_base64_field(value, "stateHash")?;
                let actual = self.remote_subscription_state_hash_unlocked(subscription)?;
                if expected != actual {
                    return Err(StorageError::IncompatibleStore(format!(
                        "carried pull cursor for {subscription} does not match its projections and membership"
                    )));
                }
                let result_key = json_optional_str(value, "resultKey")?;
                let result_hash = json_optional_str(value, "resultHash")?;
                let result_projection_hash = json_optional_str(value, "resultProjectionHash")?;
                if result_key.is_some() != result_hash.is_some()
                    || result_key.is_some() != result_projection_hash.is_some()
                {
                    return Err(StorageError::IncompatibleStore(format!(
                        "carried pull cursor for {subscription} has an incomplete retained-result dependency"
                    )));
                }
                if let (Some(result_key), Some(expected), Some(expected_projection)) =
                    (result_key, result_hash, result_projection_hash)
                {
                    let result = self.result_read_unlocked(result_key)?.ok_or_else(|| {
                        StorageError::IncompatibleStore(format!(
                            "carried pull cursor for {subscription} is missing retained result {result_key}"
                        ))
                    })?;
                    let expected = base64::decode(expected).map_err(|error| {
                        StorageError::IncompatibleStore(format!(
                            "carried pull cursor for {subscription} has an invalid retained-result hash: {error}"
                        ))
                    })?;
                    if expected != remote_result_content_hash(&result) {
                        return Err(StorageError::IncompatibleStore(format!(
                            "carried pull cursor for {subscription} does not match retained result {result_key}"
                        )));
                    }
                    let expected_projection = base64::decode(expected_projection)
                        .map_err(|error| {
                            StorageError::IncompatibleStore(format!(
                                "carried pull cursor for {subscription} has an invalid result projection hash: {error}"
                            ))
                        })?;
                    if expected_projection
                        != self.remote_result_projection_hash_unlocked(&result)?
                    {
                        return Err(StorageError::IncompatibleStore(format!(
                            "carried pull cursor for {subscription} does not match the retained result projections"
                        )));
                    }
                }
                self.driver.execute(
                    sql::write_remote_cursor(),
                    vec![
                        text_value(record.identity_key.clone()),
                        text_value(remote_cursor_key_encode(subscription)),
                        Value::from_i64(0),
                        json_optional_str(value, "cursor")?
                            .map_or(Value::Null, |cursor| text_value(cursor.to_owned())),
                        Value::from_i64(json_i64(value, "updatedTime")?),
                    ],
                )
            }
            OriginKind::CandidatePolicy => Err(StorageError::IncompatibleStore(
                "candidate queue policy metadata reached materialization".to_owned(),
            )),
        }
    }

    fn origin_payload_read_unlocked(&self, hash: &[u8]) -> Result<Option<Vec<u8>>, StorageError> {
        let bytes = self.driver.run_row(
            sql::READ_ORIGIN_PAYLOAD,
            vec![Value::Blob(hash.to_vec())],
            |row| blob_at(row, 0),
        )?;
        if bytes
            .as_ref()
            .is_some_and(|bytes| Sha256::digest(bytes).as_slice() != hash)
        {
            return Err(StorageError::IncompatibleStore(
                "originated payload checksum mismatch; the store was preserved".to_owned(),
            ));
        }
        Ok(bytes)
    }

    fn materialize_mutation_unlocked(
        &self,
        record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let mutation_id = json_str(value, "mutationId")?;
        let name = json_str(value, "name")?;
        let args = json_str(value, "args")?;
        let status = json_str(value, "status")?;
        match status {
            "accepted" => self.driver.execute(
                sql::write_mutation(),
                vec![
                    text_value(record.identity_key.clone()),
                    text_value(mutation_id.to_owned()),
                    text_value(name.to_owned()),
                    text_value(args.to_owned()),
                    text_value(status.to_owned()),
                ],
            ),
            "committed" => {
                let commit_seq = json_i64(value, "commitSeq")?;
                self.commit_seq_note_unlocked(commit_seq);
                self.driver.execute(
                    sql::write_committed_mutation_ok(),
                    vec![
                        text_value(record.identity_key.clone()),
                        text_value(mutation_id.to_owned()),
                        text_value(name.to_owned()),
                        text_value(args.to_owned()),
                        text_value(status.to_owned()),
                        json_optional_str(value, "result")?
                            .map_or(Value::Null, |result| text_value(result.to_owned())),
                        Value::from_i64(commit_seq),
                    ],
                )
            }
            "failed" => self.driver.execute(
                sql::write_failed_mutation(),
                vec![
                    text_value(record.identity_key.clone()),
                    text_value(mutation_id.to_owned()),
                    text_value(name.to_owned()),
                    text_value(args.to_owned()),
                    text_value(status.to_owned()),
                    Value::Null,
                    json_optional_str(value, "error")?
                        .map_or(Value::Null, |error| text_value(error.to_owned())),
                    Value::Null,
                ],
            ),
            _ => Err(json_decode("mutation status")),
        }
    }

    fn materialize_blob_unlocked(
        &self,
        record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let storage_id = json_str(value, "storageId")?;
        let bytes_hash = decode_base64_field(value, "bytesHash")?;
        let bytes = self
            .origin_payload_read_unlocked(&bytes_hash)?
            .ok_or_else(|| json_decode("blob payload"))?;
        self.driver.execute(
            sql::write_blob(),
            vec![
                text_value(record.identity_key.clone()),
                text_value(storage_id.to_owned()),
                Value::Blob(bytes),
            ],
        )?;
        self.file_meta_write_unlocked(&FileMetadata {
            storage_id: storage_id.to_owned(),
            sha256: json_str(value, "sha256")?.to_owned(),
            size: json_i64(value, "size")?,
            content_type: json_optional_str(value, "contentType")?.map(str::to_owned),
            source: json_optional_str(value, "source")?.map(str::to_owned),
            created_time: json_i64(value, "createdTime")?,
            updated_time: json_i64(value, "updatedTime")?,
        })
    }

    fn materialize_revision_unlocked(
        &self,
        _record: &OriginRecord,
        value: &serde_json::Value,
    ) -> Result<(), StorageError> {
        let snapshot_hash = decode_base64_field(value, "snapshotHash")?;
        let snapshot = self
            .origin_payload_read_unlocked(&snapshot_hash)?
            .ok_or_else(|| json_decode("revision snapshot payload"))?;
        let log = json_array(value, "logHashes")?
            .iter()
            .map(|hash| {
                let hash = hash
                    .as_str()
                    .ok_or_else(|| json_decode("revision log hash"))?;
                let hash = base64::decode(hash).map_err(|error| json_decode(&error.to_string()))?;
                self.origin_payload_read_unlocked(&hash)?
                    .ok_or_else(|| json_decode("revision log payload"))
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        let lifecycle = crate::types::RevLifecycle::decode(
            json_str(value, "lifecycle")?,
            json_optional_str(value, "parent")?.map(str::to_owned),
            json_optional_str(value, "serverRevId")?.map(str::to_owned),
            json_optional_str(value, "serverRootId")?.map(str::to_owned),
            json_optional_str(value, "serverNodeId")?.map(str::to_owned),
            json_optional_str(value, "baseRootId")?.map(str::to_owned),
            json_optional_str(value, "baseNodeId")?.map(str::to_owned),
        )
        .ok_or_else(|| json_decode("revision lifecycle"))?;
        self.rev_write_unlocked(
            &RevState {
                key: RevKey {
                    row: RowKey {
                        table: json_str(value, "table")?.to_owned(),
                        document_id: json_str(value, "id")?.to_owned(),
                    },
                    rev_id: json_str(value, "revId")?.to_owned(),
                },
                frontier: decode_base64_field(value, "frontier")?,
                snapshot,
                log,
                lifecycle,
                updated_time: json_i64(value, "updatedTime")?,
            },
            json_i64(value, "updatedTime")?,
        )
    }

    /// Remove a retired generation after a later active generation has opened successfully.
    pub fn migration_retire_step(&self, generation: i64) -> Result<MigrationStep, StorageError> {
        let _guard = lock(&self.operation_lock);
        if self.bootstrap_i64_read_unlocked(sql::ACTIVE_GENERATION_KEY)? == Some(generation) {
            return Err(StorageError::Unsatisfiable(
                "published active generation cannot be retired".to_owned(),
            ));
        }
        if generation == self.driver.generation() {
            return Err(StorageError::Unsatisfiable(
                "currently bound generation cannot be retired".to_owned(),
            ));
        }
        let stale_candidate =
            self.bootstrap_i64_read_unlocked(sql::CANDIDATE_GENERATION_KEY)? == Some(generation);
        let retired_generation = self
            .retired_generations_read_unlocked()?
            .contains(&generation);
        if !stale_candidate && !retired_generation {
            return Err(StorageError::Unsatisfiable(
                "generation is neither retired nor an authorized stale candidate".to_owned(),
            ));
        }
        if stale_candidate
            && self
                .bootstrap_read_unlocked(sql::CANDIDATE_RETIRE_STATE_KEY)?
                .as_deref()
                != Some(b"authorized")
        {
            return Err(StorageError::Unsatisfiable(
                "live candidate generation cannot be retired".to_owned(),
            ));
        }
        let has_origins = self
            .driver
            .run_row(
                sql::HAS_ORIGIN_GENERATION,
                vec![Value::from_i64(generation)],
                |_| Ok(()),
            )?
            .is_some();
        if has_origins {
            let deleted = self.transaction_unlocked(|| {
                self.driver.execute(
                    sql::DELETE_ORIGIN_GENERATION_PAGE,
                    vec![Value::from_i64(generation)],
                )?;
                Ok(self.driver.changes())
            })?;
            return Ok(MigrationStep {
                done: false,
                records: usize::try_from(deleted).unwrap_or(usize::MAX),
            });
        }
        let prefix = format!("g{generation}__");
        if let Some(table) = self
            .read_tables()?
            .into_iter()
            .find(|table| table.starts_with(&prefix))
        {
            self.transaction_unlocked(|| {
                self.driver.execute(&sql::drop_table(&table), Vec::new())
            })?;
            return Ok(MigrationStep {
                done: false,
                records: 1,
            });
        }
        let payload = self.origin_payload_cleanup_step_unlocked(generation)?;
        if !payload.done {
            return Ok(payload);
        }
        self.transaction_unlocked(|| {
            if stale_candidate {
                if self.bootstrap_i64_read_unlocked(sql::CANDIDATE_GENERATION_KEY)?
                    != Some(generation)
                {
                    return Err(StorageError::IncompatibleStore(
                        "stale candidate changed during cleanup".to_owned(),
                    ));
                }
                self.candidate_metadata_clear_unlocked()
            } else {
                let mut retired = self.retired_generations_read_unlocked()?;
                retired.retain(|candidate| *candidate != generation);
                self.retired_generations_write_unlocked(&retired)
            }?;
            for key in [
                sql::PAYLOAD_CLEANUP_GENERATION_KEY,
                sql::PAYLOAD_CLEANUP_STATE_KEY,
                sql::PAYLOAD_CLEANUP_CURSOR_KEY,
            ] {
                self.driver
                    .execute(sql::DELETE_BOOTSTRAP, vec![text_value(key.to_owned())])?;
            }
            self.driver
                .execute(sql::CLEAR_ORIGIN_PAYLOAD_REACHABLE, Vec::new())
        })?;
        Ok(MigrationStep {
            done: true,
            records: 0,
        })
    }

    pub fn migration_retire(&self, generation: i64) -> Result<(), StorageError> {
        while !self.migration_retire_step(generation)?.done {}
        Ok(())
    }

    fn candidate_metadata_clear_unlocked(&self) -> Result<(), StorageError> {
        for key in [
            sql::CANDIDATE_GENERATION_KEY,
            sql::CANDIDATE_SOURCE_KEY,
            sql::CANDIDATE_CONTRACT_KEY,
            sql::CANDIDATE_SETUP_HASH_KEY,
            sql::CANDIDATE_COPY_STATE_KEY,
            sql::CANDIDATE_MATERIALIZE_STATE_KEY,
            sql::CANDIDATE_SETUP_STATE_KEY,
            sql::CANDIDATE_FINALIZE_STATE_KEY,
            sql::CANDIDATE_COPY_CURSOR_KEY,
            sql::CANDIDATE_MATERIALIZE_CURSOR_KEY,
            sql::CANDIDATE_QUEUE_POLICY_STATE_KEY,
            sql::CANDIDATE_QUEUE_POLICY_CURSOR_KEY,
            sql::CANDIDATE_RETIRE_STATE_KEY,
        ] {
            self.driver
                .execute(sql::DELETE_BOOTSTRAP, vec![text_value(key.to_owned())])?;
        }
        Ok(())
    }

    /// Mark or delete one bounded unit of immutable-payload cleanup. Reachability lives in a temp
    /// table for speed; a sentinel proves it belongs to this connection. After a process restart
    /// the missing sentinel durably rewinds marking before any delete can run.
    fn origin_payload_cleanup_step_unlocked(
        &self,
        generation: i64,
    ) -> Result<MigrationStep, StorageError> {
        let Some(state) = self.origin_payload_cleanup_state_prepare_unlocked(generation)? else {
            return Ok(MigrationStep {
                done: false,
                records: 0,
            });
        };
        match state.as_slice() {
            b"complete" => Ok(MigrationStep {
                done: true,
                records: 0,
            }),
            b"mark" => self.origin_payload_cleanup_mark_step_unlocked(),
            b"delete" => self.origin_payload_cleanup_delete_step_unlocked(),
            _ => Err(StorageError::IncompatibleStore(
                "payload cleanup state is invalid".to_owned(),
            )),
        }
    }

    fn origin_payload_cleanup_state_prepare_unlocked(
        &self,
        generation: i64,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver
            .execute(sql::CREATE_ORIGIN_PAYLOAD_REACHABLE, Vec::new())?;
        let cleanup_generation =
            self.bootstrap_i64_read_unlocked(sql::PAYLOAD_CLEANUP_GENERATION_KEY)?;
        if let Some(active) = cleanup_generation {
            if active != generation {
                return Err(StorageError::Unsatisfiable(format!(
                    "payload cleanup for generation {active} must finish before generation {generation}"
                )));
            }
        }
        let state = self.bootstrap_read_unlocked(sql::PAYLOAD_CLEANUP_STATE_KEY)?;
        let has_sentinel = self
            .driver
            .run_row(
                sql::HAS_ORIGIN_PAYLOAD_REACHABLE_SENTINEL,
                Vec::new(),
                |_| Ok(()),
            )?
            .is_some();
        if cleanup_generation.is_none() {
            self.transaction_unlocked(|| {
                self.driver
                    .execute(sql::CLEAR_ORIGIN_PAYLOAD_REACHABLE, Vec::new())?;
                self.driver
                    .execute(sql::WRITE_ORIGIN_PAYLOAD_REACHABLE_SENTINEL, Vec::new())?;
                self.write_bootstrap_unlocked(
                    sql::PAYLOAD_CLEANUP_GENERATION_KEY,
                    generation.to_string().as_bytes(),
                )?;
                self.write_bootstrap_unlocked(sql::PAYLOAD_CLEANUP_STATE_KEY, b"mark")?;
                self.write_bootstrap_unlocked(
                    sql::PAYLOAD_CLEANUP_CURSOR_KEY,
                    br#"{"rowId":0,"offset":0}"#,
                )
            })?;
            return Ok(None);
        }

        let state = state.ok_or_else(|| {
            StorageError::IncompatibleStore(
                "payload cleanup generation has no state; the store was preserved".to_owned(),
            )
        })?;
        if state.as_slice() == b"complete" {
            return Ok(Some(state));
        }
        if !has_sentinel {
            self.transaction_unlocked(|| {
                self.driver
                    .execute(sql::CLEAR_ORIGIN_PAYLOAD_REACHABLE, Vec::new())?;
                self.driver
                    .execute(sql::WRITE_ORIGIN_PAYLOAD_REACHABLE_SENTINEL, Vec::new())?;
                self.write_bootstrap_unlocked(sql::PAYLOAD_CLEANUP_STATE_KEY, b"mark")?;
                self.write_bootstrap_unlocked(
                    sql::PAYLOAD_CLEANUP_CURSOR_KEY,
                    br#"{"rowId":0,"offset":0}"#,
                )
            })?;
            return Ok(None);
        }
        Ok(Some(state))
    }

    fn origin_payload_cleanup_mark_step_unlocked(&self) -> Result<MigrationStep, StorageError> {
        let cursor = self.origin_payload_cleanup_cursor_read_unlocked()?;
        let records = self.origin_payload_reference_page_read_unlocked(cursor)?;
        if records.is_empty() {
            self.transaction_unlocked(|| {
                self.write_bootstrap_unlocked(sql::PAYLOAD_CLEANUP_STATE_KEY, b"delete")?;
                self.driver.execute(
                    sql::DELETE_BOOTSTRAP,
                    vec![text_value(sql::PAYLOAD_CLEANUP_CURSOR_KEY.to_owned())],
                )
            })?;
            return Ok(MigrationStep {
                done: false,
                records: 0,
            });
        }
        let page = Self::origin_payload_mark_page_collect(records, cursor)?;
        let encoded = serde_json::to_vec(&serde_json::json!({
            "rowId": page.cursor.0,
            "offset": page.cursor.1,
        }))
        .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.transaction_unlocked(|| {
            for hash in &page.hashes {
                self.driver.execute(
                    sql::WRITE_ORIGIN_PAYLOAD_REACHABLE,
                    vec![Value::Blob(hash.clone())],
                )?;
            }
            self.write_bootstrap_unlocked(sql::PAYLOAD_CLEANUP_CURSOR_KEY, &encoded)
        })?;
        Ok(MigrationStep {
            done: false,
            records: page.touched,
        })
    }

    fn origin_payload_cleanup_cursor_read_unlocked(&self) -> Result<(i64, usize), StorageError> {
        Ok(self
            .bootstrap_read_unlocked(sql::PAYLOAD_CLEANUP_CURSOR_KEY)?
            .map(|bytes| {
                let value: serde_json::Value = serde_json::from_slice(&bytes)
                    .map_err(|error| json_decode(&error.to_string()))?;
                let row_id = json_i64(&value, "rowId")?;
                let offset = value
                    .get("offset")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|offset| usize::try_from(offset).ok())
                    .ok_or_else(|| json_decode("offset"))?;
                Ok::<_, StorageError>((row_id, offset))
            })
            .transpose()?
            .unwrap_or((0, 0)))
    }

    fn origin_payload_reference_page_read_unlocked(
        &self,
        cursor: (i64, usize),
    ) -> Result<Vec<OriginPayloadReference>, StorageError> {
        let mut records = Vec::with_capacity(if cursor.1 == 0 { 512 } else { 1 });
        if cursor.1 == 0 {
            self.driver.run_rows(
                sql::READ_ORIGIN_PAYLOAD_REFERENCE_PAGE,
                vec![Value::from_i64(cursor.0)],
                |row| {
                    records.push(OriginPayloadReference {
                        row_id: int_at(row, 0)?,
                        kind: int_at(row, 1)?,
                        codec: int_at(row, 2)?,
                        flags: int_at(row, 3)?,
                        payload: blob_at(row, 4)?,
                    });
                    Ok(())
                },
            )?;
        } else if let Some(record) = self.driver.run_row(
            sql::READ_ORIGIN_PAYLOAD_REFERENCE_ONE_AT,
            vec![Value::from_i64(cursor.0)],
            |row| {
                Ok(OriginPayloadReference {
                    row_id: int_at(row, 0)?,
                    kind: int_at(row, 1)?,
                    codec: int_at(row, 2)?,
                    flags: int_at(row, 3)?,
                    payload: blob_at(row, 4)?,
                })
            },
        )? {
            records.push(record);
        }
        Ok(records)
    }

    fn origin_payload_mark_page_collect(
        records: Vec<OriginPayloadReference>,
        cursor: (i64, usize),
    ) -> Result<OriginPayloadMarkPage, StorageError> {
        let mut hashes = Vec::with_capacity(512);
        let mut next = cursor;
        let mut touched = 0;
        for record in records {
            let references = origin_payload_references(
                record.kind,
                record.codec,
                record.flags,
                &record.payload,
            )?;
            let start = if record.row_id == cursor.0 {
                cursor.1
            } else {
                0
            };
            if start > references.len() {
                return Err(StorageError::IncompatibleStore(
                    "payload cleanup reference offset exceeds its origin record".to_owned(),
                ));
            }
            let take = (512 - hashes.len()).min(references.len() - start);
            hashes.extend_from_slice(&references[start..start + take]);
            touched += 1;
            next = if start + take == references.len() {
                (record.row_id, 0)
            } else {
                (record.row_id, start + take)
            };
            if hashes.len() == 512 || next.1 != 0 {
                break;
            }
        }
        Ok(OriginPayloadMarkPage {
            hashes,
            cursor: next,
            touched,
        })
    }

    /// Reclaim the content-addressed payloads a `clear` left with no origin record referencing
    /// them. Reachability is not expressible in SQL — a reference lives encoded inside a record —
    /// so the surviving records are decoded into the same temp table the retired-generation sweep
    /// marks into, unbounded rather than resumable because it runs inside the clear transaction.
    /// The sentinel is deliberately left unwritten: a retire sweep interrupted by this reads its
    /// absence as the connection restart it already rewinds marking for.
    fn origin_payload_orphan_delete_unlocked(&self) -> Result<(), StorageError> {
        self.driver
            .execute(sql::CLEAR_ORIGIN_PAYLOAD_REACHABLE, Vec::new())?;
        let mut cursor = (0_i64, 0_usize);
        loop {
            let records = self.origin_payload_reference_page_read_unlocked(cursor)?;
            if records.is_empty() {
                break;
            }
            let page = Self::origin_payload_mark_page_collect(records, cursor)?;
            for hash in &page.hashes {
                self.driver.execute(
                    sql::WRITE_ORIGIN_PAYLOAD_REACHABLE,
                    vec![Value::Blob(hash.clone())],
                )?;
            }
            cursor = page.cursor;
        }
        loop {
            self.driver
                .execute(sql::DELETE_UNREACHABLE_ORIGIN_PAYLOAD_PAGE, Vec::new())?;
            if self.driver.changes() == 0 {
                break;
            }
        }
        self.driver
            .execute(sql::CLEAR_ORIGIN_PAYLOAD_REACHABLE, Vec::new())
    }

    fn origin_payload_cleanup_delete_step_unlocked(&self) -> Result<MigrationStep, StorageError> {
        let has_unreachable = self
            .driver
            .run_row(sql::HAS_UNREACHABLE_ORIGIN_PAYLOAD, Vec::new(), |_| Ok(()))?
            .is_some();
        if has_unreachable {
            let deleted = self.transaction_unlocked(|| {
                self.driver
                    .execute(sql::DELETE_UNREACHABLE_ORIGIN_PAYLOAD_PAGE, Vec::new())?;
                Ok(self.driver.changes())
            })?;
            return Ok(MigrationStep {
                done: false,
                records: usize::try_from(deleted).unwrap_or(usize::MAX),
            });
        }
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(sql::PAYLOAD_CLEANUP_STATE_KEY, b"complete")?;
            self.driver.execute(
                sql::DELETE_BOOTSTRAP,
                vec![text_value(sql::PAYLOAD_CLEANUP_CURSOR_KEY.to_owned())],
            )
        })?;
        Ok(MigrationStep {
            done: false,
            records: 0,
        })
    }

    fn retired_generations_read_unlocked(&self) -> Result<Vec<i64>, StorageError> {
        let Some(bytes) = self.bootstrap_read_unlocked(sql::RETIRED_GENERATIONS_KEY)? else {
            return Ok(Vec::new());
        };
        let generations: Vec<i64> = serde_json::from_slice(&bytes).map_err(|error| {
            StorageError::IncompatibleStore(format!(
                "retired generation metadata is corrupt: {error}"
            ))
        })?;
        if generations.iter().any(|generation| *generation < 0) {
            return Err(StorageError::IncompatibleStore(
                "retired generation metadata contains a negative generation".to_owned(),
            ));
        }
        Ok(generations)
    }

    fn retired_generations_write_unlocked(&self, generations: &[i64]) -> Result<(), StorageError> {
        let encoded = serde_json::to_vec(generations)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.write_bootstrap_unlocked(sql::RETIRED_GENERATIONS_KEY, &encoded)
    }

    fn commit_transaction_unlocked(&self) -> Result<(), StorageError> {
        match self.transaction_commit_unlocked() {
            Ok(()) => Ok(()),
            Err(error) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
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
                    let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(error, rolled))
                }
            },
            Err(error) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(error, rolled))
            }
        }
    }

    fn create_system_schema_unlocked(&self) -> Result<(), StorageError> {
        for statement in sql::generation_layout_manifest() {
            self.driver.execute(statement, Vec::new())?;
        }
        self.driver
            .execute(sql::create_schedules_state_index(), Vec::new())?;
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
        let repository = sql::crdt_repository_tables(generation);
        for table in self.read_tables()? {
            if table.starts_with(&prefix) && !repository.contains(&table) {
                self.driver.execute(&sql::drop_table(&table), Vec::new())?;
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
        self.write_bootstrap_unlocked(sql::CANDIDATE_COPY_STATE_KEY, b"pending")?;
        self.driver.execute(
            sql::DELETE_BOOTSTRAP,
            vec![text_value(sql::CANDIDATE_COPY_CURSOR_KEY.to_owned())],
        )?;
        self.write_bootstrap_unlocked(sql::CANDIDATE_MATERIALIZE_STATE_KEY, b"pending")?;
        self.driver.execute(
            sql::DELETE_BOOTSTRAP,
            vec![text_value(sql::CANDIDATE_MATERIALIZE_CURSOR_KEY.to_owned())],
        )
    }

    fn create_doc_table_unlocked(&self, table: &TableDef) -> Result<(), StorageError> {
        self.driver
            .execute(&sql::create_doc_table(table), Vec::new())?;
        self.write_doc_indexes_unlocked(table)
    }

    fn write_doc_indexes_unlocked(&self, table: &TableDef) -> Result<(), StorageError> {
        self.driver.execute(
            &sql::create_doc_index(&table.name, "by_id", &["id".to_owned()])?,
            Vec::new(),
        )?;
        for index in &table.indexes {
            let columns = index.columns.as_ref().unwrap_or(&index.fields);
            if is_built_in_index(&index.name, columns) {
                continue;
            }
            self.driver.execute(
                &sql::create_doc_index(&table.name, &index.name, &physical_index_columns(columns))?,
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
        let stored_epoch = self.read_user_version()?;
        let active = self
            .bootstrap_contract_read_unlocked(sql::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "active contract is missing; the store was preserved".to_owned(),
                )
            })?;
        if !contract_matches_store_epoch(&active, stored_epoch) || !active.has_current_format() {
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
            self.write_bootstrap_unlocked(sql::LEADER_FENCE_KEY, encoded.as_bytes())?;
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
                sql::write_mutation(),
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
                    sql::write_failed_mutation(),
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
                sql::fail_mutation(),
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

    /// Reads the database's stored format version, defaulting to 0 for a brand-new database.
    fn read_user_version(&self) -> Result<i64, StorageError> {
        Ok(self
            .driver
            .run_row(sql::READ_USER_VERSION, Vec::new(), |row| int_at(row, 0))?
            .unwrap_or(0))
    }

    /// Lists every table name so setup can distinguish a new store from an incompatible one.
    fn read_tables(&self) -> Result<Vec<String>, StorageError> {
        let mut names = Vec::new();
        self.driver.run_rows(sql::LIST_TABLES, Vec::new(), |row| {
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
        self.driver
            .run_rows(&sql::read_doc_columns(table)?, Vec::new(), |row| {
                columns.insert(text_at(row, 1)?);
                Ok(())
            })?;
        Ok(columns)
    }

    fn read_doc_indexes_unlocked(
        &self,
        table: &TableDef,
    ) -> Result<FxHashMap<String, Vec<String>>, StorageError> {
        let prefix =
            sql::generation_identifier(&format!("ix__{}__", table.name), self.driver.generation())
                .to_ascii_lowercase();
        let mut names = Vec::new();
        self.driver
            .run_rows(&sql::read_doc_indexes(&table.name)?, Vec::new(), |row| {
                let name = text_at(row, 1)?.to_ascii_lowercase();
                if let Some(index) = name.strip_prefix(&prefix) {
                    names.push(index.to_owned());
                }
                Ok(())
            })?;
        let mut indexes = FxHashMap::default();
        for name in names {
            let mut columns = Vec::new();
            self.driver.run_rows(
                &sql::read_doc_index_columns(&table.name, &name)?,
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
            sql::read_meta(),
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
            sql::write_meta(),
            vec![
                text_value(identity_key.to_owned()),
                text_value(key.to_owned()),
                text_value(value.to_owned()),
            ],
        )
    }

    /// Forces the database's stored format version, to simulate a database written by another
    /// build in tests.
    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn force_user_version_for_test(&self, version: i64) {
        self.driver
            .execute(&format!("PRAGMA user_version = {version}"), Vec::new())
            .unwrap();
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
        self.transaction_unlocked(|| self.write_bootstrap_unlocked(sql::LEADER_FENCE_KEY, value))
    }

    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn leader_fence_debug_delete(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::DELETE_BOOTSTRAP,
                vec![text_value(sql::LEADER_FENCE_KEY.to_owned())],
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
                    let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(error, rolled))
                }
            },
            Err(error) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(error, rolled))
            }
        }
    }

    fn creation_time_floor_key(&self) -> String {
        format!(
            "{}{}",
            sql::CREATION_TIME_FLOOR_PREFIX,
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
            sql::COMMIT_SEQ_HIGH_PREFIX,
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
                sql::max_commit_seq(),
                max_commit_seq_params(&self.identity_key.clone()),
                |row| int_at(row, 0),
            )?
            .unwrap_or(0))
    }

    fn transaction_begin_unlocked(&self) -> Result<(), StorageError> {
        *lock(&self.creation_time_pending) = 0.0;
        *lock(&self.commit_seq_pending) = 0;
        self.driver.execute(sql::BEGIN_TRANSACTION, Vec::new())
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
        self.driver.execute(sql::COMMIT, Vec::new())
    }

    fn max_creation_time_unlocked(&self) -> Result<f64, StorageError> {
        let names: Vec<String> = lock(&self.tables).keys().cloned().collect();
        let mut max = 0.0_f64;
        for name in names {
            debug_assert!(is_valid_ident(&name));
            let sql = sql::doc_watermark(&name);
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
        // Every surface below the origin ledger is generation-scoped and so is cleared only in the
        // bound generation, while the ledger is store-global. Under a bound candidate the two
        // disagree: the published generation would keep its rows and lose the origins they are
        // rebuilt from, which the next migration turns into silent loss of data the user never
        // asked to clear.
        if self.bootstrap_i64_read_unlocked(sql::ACTIVE_GENERATION_KEY)?
            != Some(self.driver.generation())
        {
            return Err(StorageError::Unsatisfiable(
                "cannot clear while a candidate generation is bound".to_owned(),
            ));
        }
        self.driver
            .execute(sql::CREATE_ORIGIN_PAYLOAD_REACHABLE, Vec::new())?;
        self.transaction_begin_unlocked()?;
        let cleared: Result<(), StorageError> = (|| {
            let names: Vec<String> = lock(&self.tables).keys().cloned().collect();
            for name in names {
                debug_assert!(is_valid_ident(&name));
                self.driver.execute(
                    &sql::clear_docs(&name),
                    vec![text_value(self.identity_key.clone())],
                )?;
            }
            for sql in [
                sql::CLEAR_ORIGIN,
                sql::clear_commits(),
                sql::clear_mutations(),
                sql::clear_blobs(),
                sql::clear_revs(),
                sql::clear_rev_log(),
                sql::clear_dirty_heads(),
                sql::clear_crdt_manifest(),
                sql::clear_crdt_effects(),
                sql::clear_crdt_checkpoint(),
                sql::clear_local_fields(),
                sql::clear_projections(),
                sql::clear_memberships(),
                sql::clear_results(),
                sql::clear_peers(),
                sql::clear_files(),
                sql::clear_id_mappings(),
                sql::clear_uploads(),
                sql::clear_remote(),
                sql::clear_schedules(),
            ] {
                self.driver
                    .execute(sql, vec![text_value(self.identity_key.clone())])?;
            }
            self.origin_payload_orphan_delete_unlocked()?;
            // The one place the durable mark may fall. Every row it stood for is deleted in this
            // same transaction, so dropping the key cannot understate anything: a later open finds
            // no key, scans an empty ledger, and gets the zero the in-memory reset already assumes.
            self.driver.execute(
                sql::DELETE_BOOTSTRAP,
                vec![text_value(self.commit_seq_high_key())],
            )?;
            Ok(())
        })();
        match cleared {
            Ok(()) => match self.transaction_commit_unlocked() {
                Ok(()) => {
                    *lock(&self.peer_id) = None;
                    self.reset_commit_seq_cache(0);
                    Ok(())
                }
                Err(e) => {
                    let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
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
    /// the local replica last adopted the row at. `None` when the row has no
    /// projection or its clock is not finite; the push read-set treats that as
    /// version 0 (unversioned → the server re-reads authoritatively, §11-D1).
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
            sql::read_local_fields(),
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

    /// The per-row adoption version sidecar (§11 D1): `localId -> pull seq`, read from the
    /// projection row's `logical_clock` (the pull `seq` a `PullPage` change was adopted at).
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
                    let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                    if self.commit_has_unlocked(result.commit_seq)? {
                        Ok(result)
                    } else {
                        Err(combine_rollback(e, rolled))
                    }
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                Err(combine_rollback(e, rolled))
            }
        }
    }

    #[allow(
        clippy::needless_pass_by_value,
        reason = "FFI callers transfer the decoded write into this transaction boundary"
    )]
    pub fn commit_one_doc_write(
        &self,
        doc_write: DocWrite,
        options: &CommitOptions,
        fresh: bool,
        data_only: bool,
    ) -> Result<CommitResult, StorageError> {
        let pending_doc = doc_write.data.contains("\"$commitTs\"")
            || doc_write
                .cols
                .iter()
                .any(|(_, value)| matches!(value, ColValue::PendingCommitTs));
        if pending_doc
            || options.commit_ts
            || options.mutation_result_commit_ts
            || options
                .push
                .as_ref()
                .is_some_and(|push| push.after_images_commit_ts)
        {
            let row = RowKey {
                table: doc_write.table.clone(),
                document_id: doc_write.id.clone(),
            };
            return self.commit(
                WriteBatch {
                    doc_writes: vec![doc_write],
                    fresh_ids: fresh.then(|| row.clone()).into_iter().collect(),
                    data_only_ids: data_only.then_some(row).into_iter().collect(),
                    commit_ts_doc_writes: pending_doc.then_some(0).into_iter().collect(),
                    ..WriteBatch::default()
                },
                options,
            );
        }
        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        let written = self.commit_one_doc_write_unlocked(&doc_write, options, fresh, data_only);

        match written {
            Ok(result) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(result),
                Err(e) => {
                    let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                    if self.commit_has_unlocked(result.commit_seq)? {
                        Ok(result)
                    } else {
                        Err(combine_rollback(e, rolled))
                    }
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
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
                    let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                    if self.commit_has_unlocked(result.commit_seq)? {
                        Ok(result)
                    } else {
                        Err(combine_rollback(e, rolled))
                    }
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                Err(combine_rollback(e, rolled))
            }
        }
    }

    fn commit_one_doc_write_unlocked(
        &self,
        doc_write: &DocWrite,
        options: &CommitOptions,
        fresh: bool,
        data_only: bool,
    ) -> Result<CommitResult, StorageError> {
        let table = self.runtime(&doc_write.table)?;
        validate_table_commit_source(&table.def, options)?;
        self.doc_write_unlocked(doc_write, &table, data_only)?;
        let changes = if options.includes_changes() {
            vec![RowChange {
                op: RowChangeOp::Write,
                table: doc_write.table.clone(),
                id: doc_write.id.clone(),
                row: Some(doc_write_row(doc_write)?),
            }]
        } else {
            Vec::new()
        };
        let changed_tables = vec![doc_write.table.clone()];
        let result = self.write_commit_unlocked(changed_tables, changes, options)?;
        if options.is_local() {
            let logical_clock = lock(&self.clock).now(wall_ms()?);
            self.write_dirty_head_unlocked(
                &RowKey {
                    document_id: doc_write.id.clone(),
                    table: doc_write.table.clone(),
                },
                RowChangeOp::Write,
                result.commit_seq,
                logical_clock as i64,
                logical_clock,
                fresh,
            )?;
        }
        if table.def.placement == TablePlacement::Device {
            self.origin_device_document_write_unlocked(doc_write)?;
        }
        self.origin_committed_mutation_write_unlocked(options, &result)?;
        self.write_push_envelope_unlocked(options, &result)?;
        Ok(result)
    }

    /// Allocate a monotonic signed-i64 device timestamp in the already-open `SQLite` transaction.
    /// `synchronous=NORMAL` retains its normal `SQLite` durability envelope: a committed return is
    /// atomic in the database, while a power loss may still lose the most recent WAL frames.
    fn commit_ts_allocate_unlocked(&self) -> Result<i64, StorageError> {
        let floor = self
            .bootstrap_i64_read_unlocked(sql::COMMIT_TS_FLOOR_KEY)?
            .unwrap_or(0);
        let next =
            wall_ns()?.max(floor.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("commit timestamp overflow".to_owned())
            })?);
        self.write_bootstrap_unlocked(sql::COMMIT_TS_FLOOR_KEY, next.to_string().as_bytes())?;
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
                sql::write_local_field(),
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
                sql::delete_local_field(),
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
            let epoch = existing.as_ref().map_or_else(
                || Ok(0),
                |manifest| {
                    manifest.epoch.checked_add(1).ok_or_else(|| {
                        StorageError::Unsatisfiable("CRDT restore epoch overflow".to_owned())
                    })
                },
            )?;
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
            lock(&self.hydrated_field_cache).clear();
        }
        if options.is_local() {
            self.write_dirty_heads_for_batch_unlocked(result.commit_seq, batch)?;
            if !batch.crdt_ops.is_empty() {
                let peer_id = self.ensure_peer_id_unlocked(result.commit_seq)?;
                result.crdt_ops =
                    self.capture_initial_crdt_wire_ops_unlocked(&initial_crdt, result.commit_seq)?;
                // The ordinal an effect id is derived from is the initializer's position in
                // `initial_crdt`, not its position in the ops that survived, so an initializer
                // that authored nothing must not slide the operations behind it onto its ordinal.
                let offset = initial_crdt.len();
                result.crdt_ops.extend(self.capture_crdt_wire_ops_unlocked(
                    batch,
                    peer_id,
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
                        "peerId": op.peer_id,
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
            sql::write_remote_cursor(),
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
                sql::write_blob(),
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
            sql::read_rev_frontiers(),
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
                sql::read_document_revs(),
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
                        log: Vec::new(),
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
            sql::delete_commits(),
            vec![
                text_value(self.identity_key.clone()),
                Value::from_i64(bound),
            ],
        )?;
        let commits_deleted = self.driver.changes();
        self.driver.execute(
            sql::delete_mutations(),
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
                sql::read_remote_cursor(),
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
                sql::remote_progress_has(),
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
            sql::read_subscriptions(),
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
            sql::read_membership(),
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
                sql::write_remote_cursor(),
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

    /// Pending push envelope JSON in local commit order, bounded by `num_items` (§11 D2).
    pub fn remote_push_envelope_read(&self, num_items: usize) -> Result<Vec<String>, StorageError> {
        if num_items == 0 {
            return Ok(Vec::new());
        }
        let _guard = lock(&self.operation_lock);
        let mut envelopes = Vec::with_capacity(num_items);
        self.driver.run_rows_until(
            sql::read_remote_push_envelopes(),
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
            sql::read_remote_push_envelopes(),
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
        let peer_id = json_map_str(effect, "peerId", "peerId")?;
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
            || record.peer_id.as_deref() != Some(peer_id)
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
                sql::read_blob(),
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
                sql::read_remote_commit_seq(),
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
                sql::read_remote_cursor(),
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
            sql::write_remote_cursor(),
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
                    sql::read_remote_pending(),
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
        let settlements = range(REMOTE_RECEIPT_PREFIX, REMOTE_RECEIPT_PREFIX_END)?;
        let uploads = self
            .driver
            .run_row(
                sql::read_upload_pending(),
                vec![text_value(self.identity_key.clone())],
                |row| int_at(row, 0),
            )?
            .unwrap_or(0)
            .max(0) as usize;
        Ok(RemotePending {
            mutations,
            settlements,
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
                    let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(error, rolled))
                }
            },
            Err(error) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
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
            } => self.remote_push_reject_unlocked(
                settlement,
                commit_seq,
                schedules,
                targets,
                projections,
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
                sql::read_remote_commit_seq(),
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
                    sql::delete_local_fields_row(),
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
        self.crdt_reject_envelope_unlocked(&settlement.mutation_id, settlement.now_ms)?;
        let authoritative =
            self.remote_settle_applied_unlocked(projections, settlement.expected_commit_seq)?;
        for reroot in &mut reroots {
            if let Some(winner) = projections.iter().find(|projection| {
                projection.table == reroot.table
                    && projection.local_document_id.as_deref()
                        == Some(reroot.local_document_id.as_str())
            }) {
                reroot.server_document_id = Some(winner.server_document_id.clone());
                reroot.current_root_id.clone_from(&winner.current_root_id);
            }
        }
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
                sql::read_remote_cursor(),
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
        let replay_id = self
            .driver
            .run_row(
                sql::read_remote_cursor(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(push_watermark.clone()),
                ],
                |row| optional_text_at(row, 0),
            )?
            .flatten()
            .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
            .and_then(|value| {
                value
                    .get("replayId")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| op_id.to_owned());
        self.driver.execute(
            sql::write_remote_cursor(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(format!("{REMOTE_RECEIPT_PREFIX}{replay_id}")),
                Value::from_i64(commit_seq),
                text_value(replay_id.clone()),
                Value::from_i64(0),
            ],
        )?;
        self.origin_json_write_unlocked(
            OriginKind::SettlementReceipt,
            replay_id.as_bytes(),
            &serde_json::json!({
                "replayId": replay_id,
                "mutationId": op_id,
                "commitSeq": commit_seq,
            }),
        )?;
        self.driver.execute(
            sql::delete_remote_cursor(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(push_watermark),
            ],
        )?;
        for blob_key in revision_blob_keys.unwrap_or_default() {
            self.driver.execute(
                sql::delete_blob(),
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

    pub fn remote_receipt_read(&self, num_items: usize) -> Result<Vec<String>, StorageError> {
        if num_items == 0 {
            return Ok(Vec::new());
        }
        let _guard = lock(&self.operation_lock);
        let mut mutation_ids = Vec::with_capacity(num_items);
        self.driver.run_rows_until(
            sql::read_remote_push_envelopes(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(REMOTE_RECEIPT_PREFIX.to_owned()),
                text_value(REMOTE_RECEIPT_PREFIX_END.to_owned()),
            ],
            |row| {
                mutation_ids.push(text_at(row, 1)?);
                Ok(if mutation_ids.len() == num_items {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                })
            },
        )?;
        Ok(mutation_ids)
    }

    pub fn remote_receipt_delete(&self, mutation_ids: &[String]) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            for mutation_id in mutation_ids {
                self.driver.execute(
                    sql::delete_remote_cursor(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(format!("{REMOTE_RECEIPT_PREFIX}{mutation_id}")),
                    ],
                )?;
                self.origin_delete_unlocked(OriginKind::SettlementReceipt, mutation_id.as_bytes())?;
            }
            Ok(())
        })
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
                sql::write_remote_cursor(),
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
            sql::read_blob(),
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
            sql::write_blob(),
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
            sql::delete_blob(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(key.to_owned()),
            ],
        )
    }

    /// Point-read one retained authored-result entry by its `ResultKey` hash (§4 pull apply /
    /// cache-serve). The key is a global hash, so no partition filter is required.
    pub fn result_read(&self, key: &str) -> Result<Option<ResultEntry>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.result_read_unlocked(key)
    }

    fn result_read_unlocked(&self, key: &str) -> Result<Option<ResultEntry>, StorageError> {
        self.driver.run_row(
            sql::read_result(),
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
    /// occurred (§3/§5): the zero-write fast path skips when the stored `skeleton_hash` already
    /// equals the incoming one. The unlocked variant lets S3 call it inside the pull-page transaction.
    pub fn result_write(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| self.result_write_unlocked(entry))
    }

    pub(crate) fn result_write_unlocked(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        let stored = self.driver.run_row(
            sql::read_result_write_gate(),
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
            sql::write_result(),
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

    /// Delete one retained authored-result entry by key (watch stop / runtime-driven orphan, §6).
    pub fn result_delete(&self, key: &str) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| self.result_delete_unlocked(key))
    }

    pub(crate) fn result_delete_unlocked(&self, key: &str) -> Result<(), StorageError> {
        self.driver
            .execute(sql::delete_result(), vec![text_value(key.to_owned())])?;
        self.origin_delete_unlocked(OriginKind::RemoteResult, key.as_bytes())
    }

    /// Delete the identity's retained-result entries (§6), returning the count deleted: an entry goes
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
            sql::result_stale_read(),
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

    /// Read a subscription's stored index-range descriptor (§4.5) for S4's range-coverage check. All
    /// of a subscription's edges carry the same descriptor, so the first row answers.
    pub fn membership_range_read(
        &self,
        subscription: &str,
    ) -> Result<Option<MembershipRange>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.run_row(
            sql::read_membership_range(),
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
            self.rev_write_unlocked(state, state.updated_time)?;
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
        let peer_id = self.ensure_peer_id_unlocked(now_ms)?;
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
            peer_id,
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
        peer_id: u64,
        now_ms: i64,
        seed: Option<&serde_json::Value>,
    ) -> Result<Vec<u8>, StorageError> {
        let intent = (kind != crate::types::CrdtFieldKind::Loro)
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
            peer_id: peer_id.to_string(),
            table: table.to_owned(),
            row_id: id.to_owned(),
            field: field.to_owned(),
            kind,
            intent,
            created_time: now_ms,
        };
        let (effect, manifest, doc, bytes) =
            self.transaction_unlocked(|| self.crdt_repository_intent_apply_unlocked(&request))?;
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

    /// Snapshot each first-touch CRDT field's PRE-batch plain value so a seed reflects the value
    /// before this commit's own `doc_write` materialized the edit into the row (§8-A). A field that
    /// already has Loro state is not first-touch and needs no seed; the seed for it stays absent.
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
                .crdt_repository_intent_apply_unlocked(&crate::types::CrdtRepositoryIntent {
                    effect_id: crdt_effect_id_for_intent(
                        commit_seq,
                        ordinal,
                        &value.table,
                        &value.row_id,
                        &value.field,
                        &intent,
                    )?,
                    peer_id: crate::crdt::SEED_PEER_TEXT.to_owned(),
                    table: value.table.clone(),
                    row_id: value.row_id.clone(),
                    field: value.field.clone(),
                    kind: value.kind,
                    intent,
                    created_time: commit_seq,
                })?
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
    /// `doc__<table>.data` column, used to deterministically seed a CRDT field's first Loro op.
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
    /// push carries (§1/§8-A). Runs inside the commit transaction so a field's Loro state and its
    /// wire delta commit atomically with the row.
    fn capture_crdt_wire_ops_unlocked(
        &self,
        batch: &WriteBatch,
        peer_id: u64,
        commit_seq: i64,
        seeds: &FxHashMap<(String, String, String), serde_json::Value>,
        ordinal_offset: usize,
    ) -> Result<Vec<crate::types::CrdtWireOp>, StorageError> {
        let mut out = Vec::with_capacity(batch.crdt_ops.len());
        for (ordinal, op) in batch.crdt_ops.iter().enumerate() {
            let table = &op.row.table;
            let id = &op.row.document_id;
            let Some(kind) = self.crdt_kind_unlocked(table, &op.field)? else {
                return Err(StorageError::Unsatisfiable(format!(
                    "crdt op targets undeclared field {table}.{}",
                    op.field
                )));
            };
            let seed = (kind != crate::types::CrdtFieldKind::Loro)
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
                .crdt_repository_intent_apply_unlocked(&crate::types::CrdtRepositoryIntent {
                    effect_id: crdt_effect_id_for_intent(
                        commit_seq,
                        ordinal_offset + ordinal,
                        table,
                        id,
                        &op.field,
                        &intent,
                    )?,
                    peer_id: peer_id.to_string(),
                    table: table.clone(),
                    row_id: id.clone(),
                    field: op.field.clone(),
                    kind,
                    intent,
                    created_time: commit_seq,
                })?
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
    ) -> Result<Option<serde_json::Value>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.crdt_repository_value_unlocked(table, id, field, kind)
    }

    /// Persist byte-free metadata for one causal field repository.
    pub fn crdt_manifest_write(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| self.crdt_manifest_write_unlocked(manifest))
    }

    fn crdt_manifest_write_unlocked(
        &self,
        manifest: &crate::types::CrdtFieldManifest,
    ) -> Result<(), StorageError> {
        validate_crdt_manifest(manifest)?;
        if let Some(existing) =
            self.crdt_manifest_read_unlocked(&manifest.table, &manifest.row_id, &manifest.field)?
        {
            if existing == *manifest {
                return Ok(());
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
            sql::write_crdt_manifest(),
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
        )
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
            sql::read_crdt_manifest(),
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

    /// Delete one manifest. Its immutable repositories are retained for explicit callers.
    pub fn crdt_manifest_delete(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| self.crdt_manifest_delete_unlocked(table, row_id, field))
    }

    fn crdt_manifest_delete_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::delete_crdt_manifest(),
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
        self.transaction_unlocked(|| self.crdt_checkpoint_write_unlocked(checkpoint))
    }

    fn crdt_checkpoint_write_unlocked(
        &self,
        checkpoint: &crate::types::CrdtCheckpoint,
    ) -> Result<(), StorageError> {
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
                return Ok(());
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
            sql::write_crdt_checkpoint(),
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
        )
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
            sql::read_crdt_checkpoint(),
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

    /// Delete a checkpoint only when no current manifest references that epoch.
    pub fn crdt_checkpoint_delete(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        epoch: i64,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            if self
                .crdt_manifest_read_unlocked(table, row_id, field)?
                .is_some_and(|manifest| manifest.epoch == epoch && manifest.checkpoint.is_some())
            {
                return Err(StorageError::Unsatisfiable(
                    "CRDT checkpoint is still referenced by its manifest".to_owned(),
                ));
            }
            self.driver.execute(
                sql::delete_crdt_checkpoint(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(table.to_owned()),
                    text_value(row_id.to_owned()),
                    text_value(field.to_owned()),
                    Value::from_i64(epoch),
                ],
            )
        })
    }

    /// Append one immutable causal entry to the effect repository.
    pub fn crdt_effect_append(
        &self,
        effect: &crate::types::CrdtEffectRecord,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| self.crdt_effect_append_unlocked(effect))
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
            sql::write_crdt_effect(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(effect.table.clone()),
                text_value(effect.row_id.clone()),
                text_value(effect.field.clone()),
                Value::from_i64(effect.epoch),
                text_value(effect.effect_id.clone()),
                effect
                    .peer_id
                    .as_ref()
                    .map_or(Value::Null, |peer_id| text_value(peer_id.clone())),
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
            sql::read_crdt_effect_by_id(),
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
                    peer_id: optional_text_at(row, 1)?,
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
            sql::read_crdt_effects(),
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
                    peer_id: optional_text_at(row, 1)?,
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
        let peer_id = self.crdt_fork_peer_unlocked()?;
        let mut values = Vec::with_capacity(definition.crdt_fields.len());
        for field in &definition.crdt_fields {
            let Some(doc) = self.crdt_forked_field_unlocked(table, row_id, field, ops, peer_id)?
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
    ) -> Result<Option<serde_json::Value>, StorageError> {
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
        let peer_id = self.crdt_fork_peer_unlocked()?;
        self.crdt_forked_field_unlocked(table, row_id, definition, ops, peer_id)?
            .map(|doc| crate::crdt::crdt_doc_value(&doc, definition.kind))
            .transpose()
    }

    /// The peer a speculative fork authors under. A fork never becomes durable, so a device that
    /// has not yet allocated its peer must not allocate one here.
    fn crdt_fork_peer_unlocked(&self) -> Result<u64, StorageError> {
        Ok((*lock(&self.peer_id))
            .or(self
                .read_peer_unlocked()?
                .map(|bytes| peer_id_from_bytes(&bytes))
                .transpose()?)
            .unwrap_or(1))
    }

    /// Fork one CRDT field's repository doc and apply this row's pending operations to the fork.
    fn crdt_forked_field_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &crate::types::CrdtFieldDef,
        ops: &[CrdtOp],
        peer_id: u64,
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
            let intent = if !wrote && field.kind != crate::types::CrdtFieldKind::Loro {
                self.read_plain_field_value_unlocked(table, row_id, &field.field)?
                    .map_or_else(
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
                &peer_id.to_string(),
                &intent,
            )?;
            wrote = true;
        }
        Ok(wrote.then_some(doc))
    }

    /// Hydrate one field from its repository-owned checkpoint and effect bytes.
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
        let (effect, manifest, doc, bytes) =
            self.transaction_unlocked(|| self.crdt_repository_intent_apply_unlocked(request))?;
        lock(&self.hydrated_field_cache).insert(crdt_hydrated_field_key(&manifest), doc, bytes);
        Ok(effect)
    }

    fn crdt_repository_intent_apply_unlocked(
        &self,
        request: &crate::types::CrdtRepositoryIntent,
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
        let cache_key = crdt_hydrated_field_key(&manifest);
        let (doc, prior_bytes) = lock(&self.hydrated_field_cache)
            .get_mut_with_bytes(&cache_key)
            .map_or_else(
                || self.crdt_repository_hydrate_unlocked(&manifest),
                |(cached, bytes)| Ok((cached.fork(), bytes)),
            )?;
        // A peer is a durable spelling rather than a number: it names an actor, and hashing a
        // numbering into one is what lets an existing store keep its identities.
        let device_peer = request.peer_id.as_str();
        // A structural update is authored by an application-owned document, not by this store, so
        // the effect is attributed to the actor its own bytes name. See `update_actor`.
        let peer_id = match &request.intent {
            crate::types::CrdtRepositoryIntentKind::Operation(
                crate::types::CrdtOperation::LoroApply { update },
            ) => crate::crdt::update_actor(update)?,
            _ => device_peer.to_owned(),
        };
        let mut doc = doc;
        let payload = crate::crdt::apply_repository_intent(
            &mut doc,
            request.kind,
            &peer_id,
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
            peer_id: Some(peer_id.to_string()),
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
        let bytes = prior_bytes.saturating_add(effect.payload.len());
        Ok((Some(effect), next_manifest, doc, bytes))
    }

    fn ensure_crdt_manifest_unlocked(
        &self,
        request: &crate::types::CrdtRepositoryIntent,
    ) -> Result<crate::types::CrdtFieldManifest, StorageError> {
        if let Some(manifest) =
            self.crdt_manifest_read_unlocked(&request.table, &request.row_id, &request.field)?
        {
            if manifest.kind != request.kind {
                return Err(StorageError::Unsatisfiable(
                    "CRDT repository request kind does not match its manifest".to_owned(),
                ));
            }
            Ok(manifest)
        } else {
            let manifest = crate::types::CrdtFieldManifest {
                table: request.table.clone(),
                row_id: request.row_id.clone(),
                field: request.field.clone(),
                kind: request.kind,
                epoch: 0,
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
            sql::read_crdt_effects(),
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
                    peer_id: optional_text_at(row, 1)?,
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
        let server_document_id = projection
            .as_ref()
            .map(|state| state.server_document_id.clone());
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
                server_document_id,
                base_root_id,
                base_node_id,
                attached_node_id: None,
                current_root_id,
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
    ) -> Result<(), StorageError> {
        let payload = self
            .driver
            .run_row(
                sql::read_remote_cursor(),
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
            match effect.status {
                crate::types::CrdtEffectStatus::Pending => {
                    self.driver.execute(
                        sql::reject_crdt_effect(),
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
                        server_document_id: Some(record.server_document_id.clone()),
                        base_root_id,
                        base_node_id,
                        attached_node_id: None,
                        current_root_id: record.current_root_id.clone(),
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
                sql::remote_seed_has_state(),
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
                    // leaving it behind lets a read surface a value the field's Loro doc does not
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
                    .execute(&sql::write_docs(&table.def, chunk.len()), params)?;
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
                .execute(&sql::write_id_mappings(chunk.len()), params)?;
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
                .execute(&sql::write_projections(chunk.len()), params)?;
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
            sql::read_membership(),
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
            sql::delete_subscription_membership(),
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
                .execute(&sql::write_memberships(chunk.len()), params)?;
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
                sql::membership_has_row(),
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
            sql::read_membership(),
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
                &sql::count_table_projections(),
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
            &sql::read_table_projections(),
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
            self.driver
                .run_rows(&sql::read_result_projections(chunk.len()), params, |row| {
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
                })?;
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
            sql::read_result_paths(),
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
            sql::read_projection_by_server(),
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
                    server_document_id: Some(member.server_document_id.clone()),
                    base_root_id: dirty.base_root_id,
                    base_node_id: dirty.base_node_id,
                    attached_node_id: None,
                    current_root_id: None,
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
                    let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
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
                sql::write_blob(),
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
            sql::write_remote_cursor(),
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
                sql::delete_remote_cursor(),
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
                    let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(error, rolled))
                }
            },
            Err(error) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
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
        // state stays dormant per `law:dropped-field-dormant`, exactly as the candidate copy leaves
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
        let mut manifest = existing.unwrap_or(crate::types::CrdtFieldManifest {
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
        if is_new_manifest || replaces_epoch {
            self.crdt_manifest_write_unlocked(&manifest)?;
        }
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
            manifest.checkpoint = Some(crate::types::CrdtCheckpointRef {
                hash: checkpoint.hash.clone(),
                through_cursor: checkpoint.through_cursor.clone(),
            });
        }
        let mut previous_cursor = manifest
            .checkpoint
            .as_ref()
            .and_then(|checkpoint| checkpoint.through_cursor.as_deref());
        for effect in &change.effects {
            if effect.cursor.is_empty()
                || previous_cursor.is_some_and(|previous| effect.cursor.as_str() <= previous)
            {
                return Err(StorageError::Unsatisfiable(
                    "remote CRDT effects are not strictly ordered by append cursor".to_owned(),
                ));
            }
            self.crdt_remote_effect_write_unlocked(
                &change.table,
                &local_id,
                &change.field,
                change.kind,
                change.epoch,
                effect,
                now_ms,
            )?;
            previous_cursor = Some(effect.cursor.as_str());
        }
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
                sql::has_crdt_pending(),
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
            peer_id: None,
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
                    sql::settle_crdt_effect(),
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

    #[cfg(any(test, feature = "testkit"))]
    pub fn rev_frontiers_read(&self) -> Result<Vec<RevFrontier>, StorageError> {
        let mut out = Vec::new();
        let _guard = lock(&self.operation_lock);
        self.materialize_dirty_heads_unlocked()?;
        self.driver.run_rows(
            sql::read_rev_frontiers(),
            vec![text_value(self.identity_key.clone())],
            |row| {
                out.push(row_to_rev_frontier(row)?);
                Ok(())
            },
        )?;
        Ok(out)
    }

    /// All revs (histories) of a single application document, including archives and forks.
    pub fn rev_read(&self, row: &RowKey) -> Result<Vec<RevState>, StorageError> {
        let mut out = Vec::new();
        let table = row.table.clone();
        let document_id = row.document_id.clone();
        let _guard = lock(&self.operation_lock);
        self.materialize_dirty_heads_unlocked()?;
        self.driver.run_rows(
            sql::read_document_revs(),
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
                    log: Vec::new(),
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

    /// The per-rev log deltas as `read_rev_unlocked` reads them. `rev_read` reports the rev records
    /// alone, so this is the only way a test can see whether a rev's log outlived its record.
    #[cfg(any(test, feature = "testkit"))]
    pub fn rev_log_debug_read(&self, key: &RevKey) -> Result<Vec<Vec<u8>>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.read_rev_log_unlocked(key)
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
                for hash in origin_payload_references(
                    record.kind,
                    record.codec,
                    record.flags,
                    &record.payload,
                )? {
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
        self.bootstrap_contract_read_unlocked(sql::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| StorageError::IncompatibleStore("active contract is missing".to_owned()))
    }

    /// Reads the published setup-plan identity without exposing bootstrap internals to bindings.
    #[cfg(any(test, feature = "testkit"))]
    pub fn active_setup_hash_debug_read(&self) -> Result<String, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.bootstrap_contract_read_unlocked(sql::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore("active contract is missing".to_owned())
            })?;
        self.setup_hash_read_unlocked(sql::ACTIVE_SETUP_HASH_KEY)
    }

    /// Test-only view of the `SQLite` header epoch used to prove cutover is one transaction.
    #[cfg(any(test, feature = "testkit"))]
    pub fn store_epoch_debug_read(&self) -> Result<i64, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.read_user_version()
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

    /// Writes a checksum-consistent unsupported codec for copy/coverage tests.
    #[cfg(any(test, feature = "testkit"))]
    pub fn origin_codec_debug_write(
        &self,
        generation: i64,
        identity_key: &str,
        kind: i64,
        record_key: &[u8],
        codec: i64,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let record = self
            .origin_record_read_unlocked(generation, identity_key, kind, record_key)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("originated record is missing".to_owned())
            })?;
        let payload_hash = origin_hash(
            identity_key,
            kind,
            record_key,
            codec,
            record.flags,
            &record.payload,
        );
        self.driver.execute(
            "UPDATE __embedded_origin SET codec = ?, payload_hash = ? \
             WHERE generation = ? AND identity_key = ? AND kind = ? AND record_key = ?",
            vec![
                Value::from_i64(codec),
                Value::Blob(payload_hash),
                Value::from_i64(generation),
                text_value(identity_key.to_owned()),
                Value::from_i64(kind),
                Value::Blob(record_key.to_vec()),
            ],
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
        let payload_hash = origin_hash(
            identity_key,
            kind,
            record_key,
            record.codec,
            record.flags,
            payload,
        );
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

    /// Overrides the frozen-plane format marker so downgrade tests can prove open fails closed.
    #[cfg(any(test, feature = "testkit"))]
    pub fn bootstrap_version_debug_write(&self, version: i64) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(
                sql::BOOTSTRAP_VERSION_KEY,
                version.to_string().as_bytes(),
            )
        })
    }

    /// Overrides the active semantic contract epoch for downgrade tests.
    #[cfg(any(test, feature = "testkit"))]
    pub fn contract_epoch_debug_write(&self, epoch: i64) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let mut contract = self
            .bootstrap_contract_read_unlocked(sql::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| StorageError::Unsatisfiable("active contract is missing".to_owned()))?;
        contract.package_epoch = epoch;
        let encoded = serde_json::to_vec(&contract)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(sql::ACTIVE_CONTRACT_KEY, &encoded)
        })
    }

    /// Overrides only retained reader coverage so tests can prove it is a runtime capability and
    /// not a persisted migration trigger.
    #[cfg(any(test, feature = "testkit"))]
    pub fn contract_reader_hash_debug_write(&self, hash: &str) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let mut contract = self
            .bootstrap_contract_read_unlocked(sql::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| StorageError::Unsatisfiable("active contract is missing".to_owned()))?;
        hash.clone_into(&mut contract.origin_reader_hash);
        let encoded = serde_json::to_vec(&contract)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(sql::ACTIVE_CONTRACT_KEY, &encoded)
        })
    }

    /// Replaces the active kernel fingerprint to exercise fail-closed historical-contract admission.
    #[cfg(any(test, feature = "testkit"))]
    pub fn contract_kernel_hash_debug_write(&self, hash: &str) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        let mut contract = self
            .bootstrap_contract_read_unlocked(sql::ACTIVE_CONTRACT_KEY)?
            .ok_or_else(|| {
                StorageError::IncompatibleStore("active contract is missing".to_owned())
            })?;
        hash.clone_into(&mut contract.kernel_layout_hash);
        let encoded = serde_json::to_vec(&contract)
            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
        self.transaction_unlocked(|| {
            self.write_bootstrap_unlocked(sql::ACTIVE_CONTRACT_KEY, &encoded)
        })
    }

    /// Checkpoint and truncate WAL bytes before a release fixture is captured.
    #[cfg(any(test, feature = "testkit"))]
    pub fn fixture_checkpoint(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver
            .execute("PRAGMA wal_checkpoint(TRUNCATE)", Vec::new())
    }

    /// Removes the active contract so tests can prove it is never fabricated from the target.
    #[cfg(any(test, feature = "testkit"))]
    pub fn active_contract_debug_delete(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.execute(
            sql::DELETE_BOOTSTRAP,
            vec![text_value(sql::ACTIVE_CONTRACT_KEY.to_owned())],
        )
    }

    /// Removes the durable creation-time watermark, reproducing a store written before the
    /// watermark existed so tests can prove the one-time recovery scan still floors the clock.
    #[cfg(any(test, feature = "testkit"))]
    pub fn creation_time_floor_debug_delete(&self) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.execute(
            sql::DELETE_BOOTSTRAP,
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
            sql::DELETE_BOOTSTRAP,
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
    fn rev_write_unlocked(&self, state: &RevState, now_ms: i64) -> Result<(), StorageError> {
        if state.log.is_empty() {
            return self.rev_checkpoint_write_unlocked(state, now_ms);
        }
        let stored = self.rev_log_count_read_unlocked(&state.key)?;
        if state.log.len() > stored && self.rev_has_unlocked(&state.key)? {
            self.update_rev_meta_unlocked(&state.key, &state.frontier, now_ms)?;
            for (seq, delta) in state.log.iter().enumerate().skip(stored) {
                self.rev_log_write_unlocked(&state.key, seq, delta, now_ms)?;
            }
            Ok(())
        } else {
            self.rev_checkpoint_write_unlocked(state, now_ms)
        }
    }

    fn rev_checkpoint_write_unlocked(
        &self,
        state: &RevState,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let archived = state.lifecycle.archived();
        self.driver.execute(
            sql::write_rev(),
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
        self.rev_log_replace_unlocked(&state.key, &state.log, now_ms)
    }

    fn rev_has_unlocked(&self, key: &RevKey) -> Result<bool, StorageError> {
        Ok(self
            .driver
            .run_row(
                sql::exists_rev(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(key.row.table.clone()),
                    text_value(key.row.document_id.clone()),
                    text_value(key.rev_id.clone()),
                ],
                |row| int_at(row, 0),
            )?
            .is_some())
    }

    fn rev_log_count_read_unlocked(&self, key: &RevKey) -> Result<usize, StorageError> {
        let count = self
            .driver
            .run_row(
                sql::rev_log_count_read(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(key.row.table.clone()),
                    text_value(key.row.document_id.clone()),
                    text_value(key.rev_id.clone()),
                ],
                |row| int_at(row, 0),
            )?
            .unwrap_or(0);
        Ok(usize::try_from(count).unwrap_or(0))
    }

    fn update_rev_meta_unlocked(
        &self,
        key: &RevKey,
        frontier: &[u8],
        now_ms: i64,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::update_rev_meta(),
            vec![
                Value::Blob(frontier.to_vec()),
                Value::from_i64(now_ms),
                text_value(self.identity_key.clone()),
                text_value(key.row.table.clone()),
                text_value(key.row.document_id.clone()),
                text_value(key.rev_id.clone()),
            ],
        )
    }

    /// Replace a rev's durable update-log with `log` (the checkpoint-path write). The append-path
    /// write (`rev_log_write_unlocked`) leaves the checkpoint snapshot untouched and only inserts the
    /// new tail rows, so a high-churn commit stays O(change) instead of rewriting the whole snapshot.
    fn rev_log_replace_unlocked(
        &self,
        key: &RevKey,
        log: &[Vec<u8>],
        now_ms: i64,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::delete_rev_log(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(key.row.table.clone()),
                text_value(key.row.document_id.clone()),
                text_value(key.rev_id.clone()),
            ],
        )?;
        for (seq, delta) in log.iter().enumerate() {
            self.rev_log_write_unlocked(key, seq, delta, now_ms)?;
        }
        Ok(())
    }

    fn rev_log_write_unlocked(
        &self,
        key: &RevKey,
        seq: usize,
        delta: &[u8],
        now_ms: i64,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::write_rev_log(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(key.row.table.clone()),
                text_value(key.row.document_id.clone()),
                text_value(key.rev_id.clone()),
                Value::from_i64(seq as i64),
                Value::Blob(delta.to_vec()),
                Value::from_i64(now_ms),
            ],
        )
    }

    fn read_rev_log_unlocked(&self, key: &RevKey) -> Result<Vec<Vec<u8>>, StorageError> {
        let mut log = Vec::new();
        self.driver.run_rows(
            sql::read_rev_log(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(key.row.table.clone()),
                text_value(key.row.document_id.clone()),
                text_value(key.rev_id.clone()),
            ],
            |row| {
                log.push(blob_at(row, 0)?);
                Ok(())
            },
        )?;
        Ok(log)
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
        self.rev_write_unlocked(
            &RevState {
                key: RevKey {
                    rev_id: archive_id.clone(),
                    row: current.key.row,
                },
                snapshot: current.snapshot,
                log: current.log,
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
            sql::read_membership_subscriptions_for_row(),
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
            sql::write_projection(),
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
        if let Some(dirty) = self.read_pending_local_edit_unlocked(&record.table, stale_id)? {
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
                    server_document_id: Some(record.server_document_id.clone()),
                    base_root_id: dirty.base_root_id,
                    base_node_id: dirty.base_node_id,
                    attached_node_id: None,
                    current_root_id: record.current_root_id.clone(),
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
            sql::dirty_head_has(),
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
            sql::read_dirty_head(),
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
            sql::delete_dirty_head(),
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
            .execute(sql::delete_projection_row(), params())?;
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
        self.driver.execute(sql::delete_rev(), params())?;
        self.driver.execute(sql::delete_rev_log(), params())
    }

    fn read_rev_unlocked(&self, key: &RevKey) -> Result<Option<RevState>, StorageError> {
        let stored = self.driver.run_row(
            sql::read_rev(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(key.row.table.clone()),
                text_value(key.row.document_id.clone()),
                text_value(key.rev_id.clone()),
            ],
            row_to_rev_state,
        )?;
        if let Some(mut state) = stored {
            state.log = self.read_rev_log_unlocked(key)?;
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
            sql::read_projection(),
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
            sql::read_projection_head_by_server(),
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
                sql::read_id_mapping_by_convex_id(),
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
            self.rekey_local_fields_unlocked(table, stale_document_id, &local_id)?;
            self.driver.execute(
                sql::delete_id_mapping(),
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
            sql::rekey_local_fields(),
            vec![
                text_value(to_id.to_owned()),
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(from_id.to_owned()),
            ],
        )?;
        self.driver.execute(
            sql::delete_local_fields_row(),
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
            sql::read_deleted_id_mappings_by_convex_id(),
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

    fn read_peer_unlocked(&self) -> Result<Option<Vec<u8>>, StorageError> {
        self.driver.run_row(
            sql::read_peer(),
            vec![text_value(self.identity_key.clone())],
            |row| blob_at(row, 0),
        )
    }

    fn write_peer_unlocked(&self, peer_id: Vec<u8>, now_ms: i64) -> Result<(), StorageError> {
        let cached = peer_id_from_bytes(&peer_id).ok();
        self.driver.execute(
            sql::write_peer(),
            vec![
                text_value(self.identity_key.clone()),
                Value::Blob(peer_id),
                Value::from_i64(now_ms),
                Value::from_i64(now_ms),
            ],
        )?;
        *lock(&self.peer_id) = cached;
        Ok(())
    }

    fn ensure_peer_id_unlocked(&self, now_ms: i64) -> Result<u64, StorageError> {
        if let Some(peer_id) = *lock(&self.peer_id) {
            return Ok(peer_id);
        }
        if let Some(bytes) = self.read_peer_unlocked()? {
            let peer_id = peer_id_from_bytes(&bytes)?;
            *lock(&self.peer_id) = Some(peer_id);
            return Ok(peer_id);
        }
        let peer_id = create_peer_id();
        self.write_peer_unlocked(peer_id.to_be_bytes().to_vec(), now_ms)?;
        Ok(peer_id)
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
                sql::write_dirty_head_fresh(),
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
            sql::write_dirty_head_from_projection(),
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
            sql::read_dirty_heads(),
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
                    let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                Err(combine_rollback(e, rolled))
            }
        }
    }

    fn materialize_dirty_heads_in_tx_unlocked(&self) -> Result<(), StorageError> {
        let mut heads = Vec::new();
        self.driver.run_rows(
            sql::read_dirty_heads(),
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
            sql::dirty_heads_has(),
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
        self.rev_write_unlocked(&state, head.updated_time)?;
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
        let serde_json::Value::Object(mut row) = parse_json_row(stored)? else {
            return Err(StorageError::Decode {
                expected: "stored document JSON object",
                index: 0,
                got: stored.chars().take(16).collect(),
            });
        };
        for field in &table.crdt_fields {
            let Some(value) =
                self.crdt_repository_value_unlocked(&table.name, id, &field.field, field.kind)?
            else {
                // A required field with no causal state reads as its kind's empty value. A value
                // already at the path is the retained plain seed `law:seeded-conversion` leaves
                // behind, and overwriting it would lose the value the first local edit seeds from.
                if !field.optional && map_json_path(&row, &field.field).is_none() {
                    let empty = crate::crdt::crdt_doc_value(&CrdtField::default(), field.kind)?;
                    set_json_path(&mut row, &field.field, empty);
                }
                continue;
            };
            set_json_path(&mut row, &field.field, value);
        }
        serde_json::to_string(&serde_json::Value::Object(row)).map_err(|error| {
            StorageError::Decode {
                expected: "materialized document JSON",
                index: 0,
                got: error.to_string(),
            }
        })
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

fn result_disclosed_rows(
    result: Option<&ResultEntry>,
) -> Result<FxHashSet<RemoteMember>, StorageError> {
    let Some(entry) = result else {
        return Ok(FxHashSet::default());
    };
    result_disclosed_rows_from_paths(&entry.paths)
}

/// Every row a retained entry owns: the rows its skeleton splices back by address, plus the page
/// membership its skeleton may reference without addressing.
///
/// A row the server matched whole is spliced by address and so appears in `rows`. A row the handler
/// reshaped is inlined into the skeleton instead — its hosted `_id` is carried there and nothing
/// addresses it — so `rows` alone leaves it unowned and a later membership snapshot reclaims the
/// projection the entry still names. Membership is the shipped set, so owning it discloses nothing
/// the page did not already disclose.
fn result_disclosed_rows_from_paths(paths: &[u8]) -> Result<FxHashSet<RemoteMember>, StorageError> {
    let decoded = result_paths_decode(paths)?;
    let mut owned = FxHashSet::default();
    for value in decoded.rows.iter().chain(decoded.members.iter()) {
        if let (Some(table), Some(server_document_id)) = (
            value.get("table").and_then(serde_json::Value::as_str),
            value.get("rowId").and_then(serde_json::Value::as_str),
        ) {
            owned.insert(RemoteMember {
                table: table.to_owned(),
                server_document_id: server_document_id.to_owned(),
            });
        }
    }
    Ok(owned)
}

/// The two encodings of a retained entry's `paths` blob.
struct ResultPaths {
    rows: Vec<serde_json::Value>,
    members: Vec<serde_json::Value>,
}

/// Field order is declared rather than left to `serde_json`, whose object ordering follows a cargo
/// feature that the durable bytes — compared against the stored blob and hashed into a carried
/// cursor — must not depend on.
#[derive(serde::Serialize)]
struct ResultPathsWrite<'a> {
    rows: &'a [serde_json::Value],
    members: Vec<ResultPathsMember<'a>>,
}

#[derive(serde::Serialize)]
struct ResultPathsMember<'a> {
    table: &'a str,
    #[serde(rename = "rowId")]
    server_document_id: &'a str,
}

/// A bare array is an entry written before ownership covered projected rows: it recorded only the
/// rows the server matched whole, and that stays its complete owned set until the next pull page
/// rewrites it. [`EmbeddedStore::result_write_unlocked`] compares the stored blob as well as the
/// skeleton hash, so that rewrite happens on the next page even when the skeleton is unchanged.
fn result_paths_decode(paths: &[u8]) -> Result<ResultPaths, StorageError> {
    let decode = |got: String| StorageError::Decode {
        expected: "retained result paths",
        index: 0,
        got,
    };
    let value = serde_json::from_slice::<serde_json::Value>(paths)
        .map_err(|error| decode(error.to_string()))?;
    match value {
        serde_json::Value::Array(rows) => Ok(ResultPaths {
            rows,
            members: Vec::new(),
        }),
        serde_json::Value::Object(mut fields) => {
            let mut array = |name: &str| match fields.remove(name) {
                Some(serde_json::Value::Array(values)) => Ok(values),
                None => Ok(Vec::new()),
                Some(_) => Err(decode(format!("non-array {name}"))),
            };
            let rows = array("rows")?;
            let members = array("members")?;
            Ok(ResultPaths { rows, members })
        }
        _ => Err(decode("non-array".to_owned())),
    }
}

/// Re-encode a retained entry's `paths` blob so it owns `members` alongside the rows it addresses.
fn result_paths_encode(paths: &[u8], members: &[RemoteMember]) -> Result<Vec<u8>, StorageError> {
    let rows = result_paths_decode(paths)?.rows;
    let mut members = members.to_vec();
    members.sort_by(|left, right| {
        (&left.table, &left.server_document_id).cmp(&(&right.table, &right.server_document_id))
    });
    let members = members
        .iter()
        .map(|member| ResultPathsMember {
            table: &member.table,
            server_document_id: &member.server_document_id,
        })
        .collect::<Vec<_>>();
    serde_json::to_vec(&ResultPathsWrite {
        rows: &rows,
        members,
    })
    .map_err(|error| StorageError::Decode {
        expected: "retained result paths",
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
            sql::write_id_mapping(),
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
            sql::read_id_mapping(),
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
            sql::read_id_mappings(),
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
                sql::delete_id_mapping(),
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
            sql::write_file(),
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
            sql::read_file(),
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
            sql::read_id_mapping(),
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
                sql::delete_blob(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(storage_id.to_owned()),
                ],
            )?;
            self.driver.execute(
                sql::delete_file(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(storage_id.to_owned()),
                ],
            )?;
            self.driver.execute(
                sql::delete_upload(),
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
                    let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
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
            sql::write_upload(),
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
                sql::write_blob(),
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
                    let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                Err(combine_rollback(e, rolled))
            }
        }
    }

    pub fn upload_read(&self) -> Result<Vec<PendingUpload>, StorageError> {
        let mut out = Vec::new();
        let _guard = lock(&self.operation_lock);
        self.driver.run_rows(
            sql::read_uploads(),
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
                sql::uploads_has(),
                vec![text_value(self.identity_key.clone())],
                |_row| Ok(()),
            )?
            .is_some())
    }

    /// Write one exact upload-lease lifecycle target state.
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
                    sql::upload_lease_pending_read(),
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
                    sql::upload_lease_next_claimed_write(),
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
                    sql::upload_lease_pending_write(),
                    vec![
                        text_value(UploadLease::PENDING.to_owned()),
                        Value::from_i64(now_ms),
                        text_value(self.identity_key.clone()),
                        text_value(local_storage_id.clone()),
                        text_value(owner),
                    ],
                )?;
                if let Some(updated) = self.driver.run_row(
                    sql::read_upload(),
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
                    sql::read_upload(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(local_storage_id.clone()),
                    ],
                    row_to_pending_upload,
                )?;
                self.driver.execute(
                    sql::upload_lease_claimed_write(),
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
                sql::delete_upload(),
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
                sql::read_id_mapping(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value("_storage".to_owned()),
                    text_value(local_storage_id.to_owned()),
                ],
                row_to_id_mapping,
            )?;
            self.driver.execute(
                sql::complete_upload(),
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
                    let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::ROLLBACK, Vec::new());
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
            sql::write_schedule(),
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
            sql::schedule_lease_read(),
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
            sql::schedule_next_state_due(),
            ScheduledState::PENDING,
        )?;
        let running = self
            .schedule_next_bound_unlocked(
                sql::schedule_next_state_lease(),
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
            sql::read_schedules(),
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
                sql::schedule_lease_read(),
                schedule_lease_params(&self.identity_key.clone(), now_ms),
                |row| {
                    candidates.push(row_to_scheduled_job(row)?);
                    Ok(())
                },
            )?;
            let lease_until = now_ms.saturating_add(SCHEDULE_LEASE_MS);
            for candidate in candidates {
                self.driver.execute(
                    sql::write_schedule_lease(),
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
                sql::read_schedule(),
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
                        sql::write_schedule_state(),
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
                    sql::read_schedule(),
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
            sql::write_schedule_state(),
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
            sql::read_schedule(),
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
                sql::write_commit(),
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
                    sql::commit_mutation(),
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
                    sql::write_committed_mutation_ok(),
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
            sql::commit_has(),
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
            sql::dirty_head_commit_has(),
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
            sql::mutation_commit_has(),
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
            sql::read_mutation(),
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
            sql::read_mutation_call(),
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
            sql::read_mutation_call(),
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

fn validate_table_commit_source(
    table: &TableDef,
    options: &CommitOptions,
) -> Result<(), StorageError> {
    let valid = match table.placement {
        TablePlacement::Replicated => !options.is_device(),
        TablePlacement::Device => options.is_device(),
    };
    if valid {
        Ok(())
    } else {
        Err(StorageError::Unsatisfiable(format!(
            "{:?} commit cannot write {:?} table {}",
            options.source, table.placement, table.name
        )))
    }
}

fn require_doc_base_columns(table: &str, columns: &FxHashSet<String>) -> Result<(), StorageError> {
    for expected in ["id", "identity_key", "creation_time_ms", "data"] {
        if !columns.contains(expected) {
            return Err(StorageError::IncompatibleStore(format!(
                "the physical table for {table} is missing column {expected}; the store was preserved"
            )));
        }
    }
    Ok(())
}

fn expected_doc_indexes(table: &TableDef) -> FxHashMap<String, Vec<String>> {
    let mut indexes = FxHashMap::default();
    indexes.insert(
        "by_id".to_owned(),
        vec!["identity_key".to_owned(), "id".to_owned()],
    );
    for index in &table.indexes {
        let columns = index.columns.as_ref().unwrap_or(&index.fields);
        if is_built_in_index(&index.name, columns) {
            continue;
        }
        let mut physical = vec!["identity_key".to_owned()];
        physical.extend(physical_index_columns(columns));
        indexes.insert(index.name.to_ascii_lowercase(), physical);
    }
    indexes
}

fn validate_replicated_doc_data(table: &TableDef, data: &str) -> Result<(), StorageError> {
    if table.placement != TablePlacement::Replicated || table.local_fields.is_empty() {
        return Ok(());
    }
    let data = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(data).map_err(
        |error| StorageError::Decode {
            expected: "replicated document JSON object",
            index: 0,
            got: error.to_string(),
        },
    )?;
    if let Some(field) = table
        .local_fields
        .iter()
        .find(|field| data.contains_key(&field.field))
    {
        return Err(StorageError::Unsatisfiable(format!(
            "replicated document write contains device-only field {}.{}",
            table.name, field.field
        )));
    }
    Ok(())
}

/// Replace the public Convex JSON representation of `db.vars.commitTs` with the ordinary int64
/// representation before any durable document, extracted column, or mutation result is written.
/// This runs only after the typed `CommitOptions::commit_ts` fast-path bit was set by the JS
/// normalizer; ordinary commits do no JSON parse or recursive walk here.
fn resolve_pending_commit_ts(
    batch: &mut WriteBatch,
    options: &mut CommitOptions,
    timestamp: i64,
) -> Result<(), StorageError> {
    for index in std::mem::take(&mut batch.commit_ts_doc_writes) {
        let write = batch.doc_writes.get_mut(index).ok_or_else(|| {
            StorageError::Unsatisfiable(format!(
                "commit timestamp document payload index {index} is out of range"
            ))
        })?;
        write.data = resolve_pending_commit_ts_json(&write.data, timestamp)?;
        for (_, column) in &mut write.cols {
            if matches!(column, ColValue::PendingCommitTs) {
                *column = ColValue::Integer(timestamp);
            }
        }
    }
    for index in std::mem::take(&mut batch.commit_ts_local_field_writes) {
        let write = batch.local_field_writes.get_mut(index).ok_or_else(|| {
            StorageError::Unsatisfiable(format!(
                "commit timestamp local-field payload index {index} is out of range"
            ))
        })?;
        resolve_pending_commit_ts_value(&mut write.value, timestamp)?;
    }
    if options.mutation_result_commit_ts {
        match &mut options.mutation {
            CommitMutation::Existing {
                result: Some(result),
                ..
            } => *result = resolve_pending_commit_ts_json(result, timestamp)?,
            CommitMutation::Terminal { result, .. } => {
                *result = resolve_pending_commit_ts_json(result, timestamp)?;
            }
            CommitMutation::None | CommitMutation::Existing { result: None, .. } => {
                return Err(StorageError::Unsatisfiable(
                    "commit timestamp result flag requires an encoded mutation result".to_owned(),
                ));
            }
        }
        options.mutation_result_commit_ts = false;
    }
    if let Some(push) = &mut options.push {
        if push.after_images_commit_ts {
            push.json = resolve_push_after_images_commit_ts(&push.json, timestamp)?;
            push.after_images_commit_ts = false;
        }
    }
    options.commit_ts = false;
    Ok(())
}

fn resolve_push_after_images_commit_ts(data: &str, timestamp: i64) -> Result<String, StorageError> {
    let mut envelope =
        serde_json::from_str::<serde_json::Value>(data).map_err(|error| StorageError::Decode {
            expected: "push envelope JSON",
            index: 0,
            got: error.to_string(),
        })?;
    let after_images = envelope
        .as_object_mut()
        .and_then(|fields| fields.get_mut("afterImages"))
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| {
            StorageError::Unsatisfiable(
                "commit timestamp push flag requires an afterImages array".to_owned(),
            )
        })?;
    for image in after_images {
        let Some(fields) = image.as_object_mut() else {
            return Err(StorageError::Unsatisfiable(
                "push after-image must be an object".to_owned(),
            ));
        };
        if fields.get("content").and_then(serde_json::Value::as_str) == Some("value") {
            let value = fields.get_mut("value").ok_or_else(|| {
                StorageError::Unsatisfiable(
                    "value push after-image is missing its value".to_owned(),
                )
            })?;
            resolve_pending_commit_ts_value(value, timestamp)?;
        }
    }
    serde_json::to_string(&envelope).map_err(|error| StorageError::Decode {
        expected: "encoded push envelope",
        index: 0,
        got: error.to_string(),
    })
}

fn resolve_pending_commit_ts_json(data: &str, timestamp: i64) -> Result<String, StorageError> {
    let mut value =
        serde_json::from_str::<serde_json::Value>(data).map_err(|error| StorageError::Decode {
            expected: "commit timestamp JSON",
            index: 0,
            got: error.to_string(),
        })?;
    resolve_pending_commit_ts_value(&mut value, timestamp)?;
    serde_json::to_string(&value).map_err(|error| StorageError::Decode {
        expected: "encoded commit timestamp JSON",
        index: 0,
        got: error.to_string(),
    })
}

fn resolve_pending_commit_ts_value(
    value: &mut serde_json::Value,
    timestamp: i64,
) -> Result<(), StorageError> {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                resolve_pending_commit_ts_value(item, timestamp)?;
            }
        }
        serde_json::Value::Object(fields) => {
            if fields.len() == 1 && fields.contains_key("$commitTs") {
                if fields.get("$commitTs") != Some(&serde_json::Value::Null) {
                    return Err(StorageError::Unsatisfiable(
                        "malformed $commitTs marker in commit timestamp write".to_owned(),
                    ));
                }
                *value = serde_json::json!({
                    "$integer": base64::encode(timestamp.to_le_bytes()),
                });
                return Ok(());
            }
            for item in fields.values_mut() {
                resolve_pending_commit_ts_value(item, timestamp)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_store_schema(schema: &StoreSchema) -> Result<(), StorageError> {
    if schema.hash.len() != 64 || !schema.hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(StorageError::Unsatisfiable(
            "store schema hash must be a 64-character hexadecimal SHA-256 digest".to_owned(),
        ));
    }
    let mut tables = FxHashSet::default();
    for table in &schema.tables {
        validate_ident(&table.name)?;
        if !tables.insert(table.name.as_str()) {
            return Err(StorageError::Unsatisfiable(format!(
                "duplicate table definition {}",
                table.name
            )));
        }
        let mut columns = FxHashSet::default();
        for column in &table.columns {
            validate_ident(&column.name)?;
            if sql::RESERVED.contains(&column.name.as_str()) {
                return Err(StorageError::ReservedColumn(column.name.clone()));
            }
            if !columns.insert(column.name.as_str()) {
                return Err(StorageError::Unsatisfiable(format!(
                    "duplicate column definition {}.{}",
                    table.name, column.name
                )));
            }
        }
        let mut crdt_fields = FxHashSet::default();
        for field in &table.crdt_fields {
            if field.field.is_empty() || !crdt_fields.insert(field.field.as_str()) {
                return Err(StorageError::Unsatisfiable(format!(
                    "invalid or duplicate CRDT field definition {}.{}",
                    table.name, field.field
                )));
            }
        }
        let mut local_fields = FxHashSet::default();
        for field in &table.local_fields {
            if table.placement != TablePlacement::Replicated
                || field.field.is_empty()
                || !local_fields.insert(field.field.as_str())
                || crdt_fields.contains(field.field.as_str())
            {
                return Err(StorageError::Unsatisfiable(format!(
                    "invalid, duplicate, or conflicting device field definition {}.{}",
                    table.name, field.field
                )));
            }
        }
        if table.placement == TablePlacement::Device
            && (!table.crdt_fields.is_empty() || !table.local_fields.is_empty())
        {
            return Err(StorageError::Unsatisfiable(format!(
                "device table {} cannot declare replicated CRDT or overlay fields",
                table.name
            )));
        }
        let mut indexes = FxHashSet::default();
        for index in &table.indexes {
            validate_ident(&index.name)?;
            if !indexes.insert(index.name.as_str()) {
                return Err(StorageError::Unsatisfiable(format!(
                    "duplicate index definition {}.{}",
                    table.name, index.name
                )));
            }
            let index_columns = index.columns.as_ref().unwrap_or(&index.fields);
            if index_columns.is_empty() {
                return Err(StorageError::Unsatisfiable(format!(
                    "index {}.{} has no columns",
                    table.name, index.name
                )));
            }
            if index.name == "by_id" && !is_built_in_index(&index.name, index_columns) {
                return Err(StorageError::Unsatisfiable(format!(
                    "index {}.by_id must target only id",
                    table.name
                )));
            }
            for column in index_columns {
                validate_ident(column)?;
                if !matches!(column.as_str(), "id" | "creation_time_ms")
                    && !columns.contains(column.as_str())
                {
                    return Err(StorageError::Unsatisfiable(format!(
                        "index {}.{} references unknown column {column}",
                        table.name, index.name
                    )));
                }
            }
        }
    }
    Ok(())
}

type OriginDisposition = (serde_json::Value, Option<(i64, i64, Vec<u8>)>);

fn origin_disposition_decode(record: &OriginRecord) -> Result<OriginDisposition, StorageError> {
    if record.codec != ORIGIN_DISPOSITION_CODEC
        || !matches!(
            record.flags,
            ORIGIN_FLAG_QUARANTINED | ORIGIN_FLAG_DISCARDED
        )
    {
        return Err(StorageError::IncompatibleStore(
            "originated disposition has an unsupported codec or flags".to_owned(),
        ));
    }
    let value: serde_json::Value =
        serde_json::from_slice(&record.payload).map_err(|error| json_decode(&error.to_string()))?;
    let prior_codec = json_i64(&value, "priorCodec")?;
    let prior_flags = json_i64(&value, "priorFlags")?;
    if prior_flags != ORIGIN_FLAGS_NONE {
        return Err(StorageError::IncompatibleStore(
            "nested originated disposition is unsupported".to_owned(),
        ));
    }
    let prior = if record.flags == ORIGIN_FLAG_QUARANTINED {
        let payload = decode_base64_field(&value, "priorPayload")?;
        let stored_hash = decode_base64_field(&value, "priorPayloadHash")?;
        let actual_hash = origin_hash(
            &record.identity_key,
            record.kind,
            &record.record_key,
            prior_codec,
            prior_flags,
            &payload,
        );
        if stored_hash != actual_hash {
            return Err(StorageError::IncompatibleStore(
                "quarantined originated record prior-payload checksum mismatch".to_owned(),
            ));
        }
        Some((prior_codec, prior_flags, payload))
    } else {
        if value
            .get("priorPayload")
            .is_some_and(|payload| !payload.is_null())
        {
            return Err(StorageError::IncompatibleStore(
                "discarded originated record unexpectedly retained its payload".to_owned(),
            ));
        }
        None
    };
    Ok((value, prior))
}

fn origin_payload_references(
    kind: i64,
    codec: i64,
    flags: i64,
    payload: &[u8],
) -> Result<Vec<Vec<u8>>, StorageError> {
    if flags == ORIGIN_FLAG_DISCARDED {
        return Ok(Vec::new());
    }
    let (codec, payload) = if flags == ORIGIN_FLAG_QUARANTINED {
        let record = OriginRecord {
            identity_key: String::new(),
            kind,
            record_key: Vec::new(),
            codec,
            flags,
            payload: payload.to_vec(),
            payload_hash: Vec::new(),
        };
        // Payload reachability lacks the identity/key columns needed to verify the prior semantic
        // hash. Decode the independent envelope here; full verification occurs during copy/read.
        if record.codec != ORIGIN_DISPOSITION_CODEC {
            return Err(StorageError::IncompatibleStore(
                "originated disposition has an unsupported codec".to_owned(),
            ));
        }
        let disposition: serde_json::Value = serde_json::from_slice(&record.payload)
            .map_err(|error| json_decode(&error.to_string()))?;
        (
            json_i64(&disposition, "priorCodec")?,
            decode_base64_field(&disposition, "priorPayload")?,
        )
    } else if flags == ORIGIN_FLAGS_NONE {
        (codec, payload.to_vec())
    } else {
        return Err(StorageError::IncompatibleStore(format!(
            "unknown originated record flags {flags}; payload cleanup was skipped"
        )));
    };
    let (kind, value) = origin_decode(kind, codec, &payload)?;
    let mut references = match kind {
        OriginKind::Blob => vec![decode_base64_field(&value, "bytesHash")?],
        OriginKind::Revision => {
            let mut hashes = vec![decode_base64_field(&value, "snapshotHash")?];
            for hash in json_array(&value, "logHashes")? {
                let hash = hash
                    .as_str()
                    .ok_or_else(|| json_decode("revision log payload hash"))?;
                hashes.push(base64::decode(hash).map_err(|error| json_decode(&error.to_string()))?);
            }
            hashes
        }
        OriginKind::CrdtEffect
        | OriginKind::Identity
        | OriginKind::DeviceDocument
        | OriginKind::LocalField
        | OriginKind::Mutation
        | OriginKind::PushEnvelope
        | OriginKind::SettlementReceipt
        | OriginKind::Schedule
        | OriginKind::Upload
        | OriginKind::IdMapping
        | OriginKind::RemoteProjection
        | OriginKind::RemoteMembership
        | OriginKind::RemoteResult
        | OriginKind::RemoteCursor
        | OriginKind::CandidatePolicy => Vec::new(),
    };
    if references.iter().any(|hash| hash.len() != 32) {
        return Err(StorageError::IncompatibleStore(
            "originated payload reference is not a SHA-256 digest; payload cleanup was skipped"
                .to_owned(),
        ));
    }
    references.sort();
    references.dedup();
    Ok(references)
}

fn origin_hash(
    identity_key: &str,
    kind: i64,
    record_key: &[u8],
    codec: i64,
    flags: i64,
    payload: &[u8],
) -> Vec<u8> {
    let mut hash = Sha256::new();
    for bytes in [
        identity_key.as_bytes(),
        &kind.to_be_bytes(),
        record_key,
        &codec.to_be_bytes(),
        &flags.to_be_bytes(),
        payload,
    ] {
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    }
    hash.finalize().to_vec()
}

/// Canonical identity of every retained-result field a cursor can depend on. Length-prefixing
/// prevents ambiguity between adjacent textual and binary fields, and hashes the floating clock by
/// its exact IEEE representation so migration checks preserve the stored value byte-for-byte.
fn remote_result_content_hash(entry: &ResultEntry) -> Vec<u8> {
    let mut hash = Sha256::new();
    for bytes in [
        entry.key.as_bytes(),
        entry.function.as_bytes(),
        entry.args.as_bytes(),
        entry.schema_hash.as_bytes(),
        entry.module_hash.as_bytes(),
        entry.skeleton.as_slice(),
        entry.paths.as_slice(),
        entry.skeleton_hash.as_bytes(),
    ] {
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    }
    let clock = entry.clock.to_bits().to_be_bytes();
    hash.update((clock.len() as u64).to_be_bytes());
    hash.update(clock);
    hash.finalize().to_vec()
}

fn remote_member_projection_hash(projection: &RowHead) -> [u8; 32] {
    let mut hash = Sha256::new();
    for bytes in [
        projection.table.as_bytes(),
        projection.server_document_id.as_bytes(),
        projection.local_document_id.as_bytes(),
        projection.current_rev_id.as_bytes(),
        projection.projection_hash.as_bytes(),
        projection
            .current_root_id
            .as_deref()
            .unwrap_or_default()
            .as_bytes(),
        projection
            .current_node_id
            .as_deref()
            .unwrap_or_default()
            .as_bytes(),
        projection
            .server_base
            .as_deref()
            .unwrap_or_default()
            .as_bytes(),
        projection
            .server_row
            .as_deref()
            .unwrap_or_default()
            .as_bytes(),
    ] {
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    }
    hash.update(projection.logical_clock.to_bits().to_be_bytes());
    hash.update(projection.updated_time.to_be_bytes());
    hash.finalize().into()
}

/// Decode through the retained reader for the source codec, then write the current codec into the
/// unpublished candidate. The source ledger is never modified.
fn origin_record_encode_current(record: &OriginRecord) -> Result<OriginRecord, StorageError> {
    let expected = origin_hash(
        &record.identity_key,
        record.kind,
        &record.record_key,
        record.codec,
        record.flags,
        &record.payload,
    );
    if expected != record.payload_hash {
        return Err(StorageError::IncompatibleStore(
            "originated record checksum mismatch; candidate copy stopped".to_owned(),
        ));
    }
    OriginKind::try_from(record.kind).map_err(|unknown| {
        StorageError::IncompatibleStore(format!("unknown originated record kind {unknown}"))
    })?;
    let (codec, payload) = match record.flags {
        ORIGIN_FLAGS_NONE => {
            let (kind, value) = origin_decode(record.kind, record.codec, &record.payload)?;
            origin_encode_current(kind, &value)?
        }
        ORIGIN_FLAG_QUARANTINED => {
            let (mut disposition, prior) = origin_disposition_decode(record)?;
            let (prior_codec, prior_flags, prior_payload) = prior.ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "quarantine disposition has no retained payload; candidate copy stopped"
                        .to_owned(),
                )
            })?;
            let (kind, value) = origin_decode(record.kind, prior_codec, &prior_payload)?;
            let (prior_codec, prior_payload) = origin_encode_current(kind, &value)?;
            let prior_hash = origin_hash(
                &record.identity_key,
                record.kind,
                &record.record_key,
                prior_codec,
                prior_flags,
                &prior_payload,
            );
            let object = disposition.as_object_mut().ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "originated disposition is not an object; candidate copy stopped".to_owned(),
                )
            })?;
            object.insert("priorCodec".to_owned(), prior_codec.into());
            object.insert(
                "priorPayload".to_owned(),
                base64::encode(&prior_payload).into(),
            );
            object.insert(
                "priorPayloadHash".to_owned(),
                base64::encode(prior_hash).into(),
            );
            let payload = serde_json::to_vec(&disposition)
                .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
            (ORIGIN_DISPOSITION_CODEC, payload)
        }
        ORIGIN_FLAG_DISCARDED => {
            let (disposition, prior) = origin_disposition_decode(record)?;
            if prior.is_some() {
                return Err(StorageError::IncompatibleStore(
                    "discard disposition retained a payload; candidate copy stopped".to_owned(),
                ));
            }
            let payload = serde_json::to_vec(&disposition)
                .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?;
            (ORIGIN_DISPOSITION_CODEC, payload)
        }
        flags => {
            return Err(StorageError::IncompatibleStore(format!(
                "unknown originated record flags {flags}; candidate copy stopped"
            )));
        }
    };
    let payload_hash = origin_hash(
        &record.identity_key,
        record.kind,
        &record.record_key,
        codec,
        record.flags,
        &payload,
    );
    Ok(OriginRecord {
        identity_key: record.identity_key.clone(),
        kind: record.kind,
        record_key: record.record_key.clone(),
        codec,
        flags: record.flags,
        payload,
        payload_hash,
    })
}

fn origin_key(parts: &[&[u8]]) -> Vec<u8> {
    let capacity = parts
        .iter()
        .map(|part| std::mem::size_of::<u64>() + part.len())
        .sum();
    let mut key = Vec::with_capacity(capacity);
    for part in parts {
        key.extend_from_slice(&(part.len() as u64).to_be_bytes());
        key.extend_from_slice(part);
    }
    key
}

fn crdt_effect_id(
    commit_seq: i64,
    ordinal: usize,
    table: &str,
    row_id: &str,
    field: &str,
    payload_hash: &str,
) -> String {
    let mut digest = Sha256::new();
    digest.update(b"convex-embedded-crdt-effect-v1\0");
    digest.update(commit_seq.to_be_bytes());
    digest.update((ordinal as u64).to_be_bytes());
    for value in [table, row_id, field, payload_hash] {
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value.as_bytes());
    }
    hex(&digest.finalize())
}

fn crdt_wire_op(
    effect: crate::types::CrdtEffectRecord,
) -> Result<crate::types::CrdtWireOp, StorageError> {
    let peer_id = effect.peer_id.ok_or_else(|| {
        StorageError::Unsatisfiable("local pending CRDT effect is missing its peer id".to_owned())
    })?;
    let intent = effect.intent.ok_or_else(|| {
        StorageError::Unsatisfiable("local pending CRDT effect is missing its intent".to_owned())
    })?;
    Ok(crate::types::CrdtWireOp {
        effect_id: effect.effect_id,
        peer_id,
        table: effect.table,
        row_id: effect.row_id,
        field: effect.field,
        kind: effect.kind,
        payload: effect.payload,
        hash: effect.hash,
        intent,
    })
}

fn crdt_effect_id_for_intent(
    commit_seq: i64,
    ordinal: usize,
    table: &str,
    row_id: &str,
    field: &str,
    intent: &crate::types::CrdtRepositoryIntentKind,
) -> Result<String, StorageError> {
    let encoded = serde_json::to_vec(&crdt_repository_intent_json(intent)?).map_err(|error| {
        StorageError::Unsatisfiable(format!("CRDT effect intent JSON encode failed: {error}"))
    })?;
    Ok(crdt_effect_id(
        commit_seq,
        ordinal,
        table,
        row_id,
        field,
        &hex(&Sha256::digest(encoded)),
    ))
}

fn direct_crdt_effect_id(
    created_time: i64,
    table: &str,
    row_id: &str,
    field: &str,
    intent: &crate::types::CrdtRepositoryIntentKind,
) -> Result<String, StorageError> {
    crdt_effect_id_for_intent(created_time, 0, table, row_id, field, intent)
}

fn validate_crdt_manifest(manifest: &crate::types::CrdtFieldManifest) -> Result<(), StorageError> {
    validate_crdt_repository_key(&manifest.table, &manifest.row_id, &manifest.field)?;
    if manifest.epoch < 0 || manifest.version < 1 {
        return Err(StorageError::Unsatisfiable(
            "CRDT manifest epoch must be nonnegative and version must be positive".to_owned(),
        ));
    }
    if manifest
        .accepted_cursor
        .as_deref()
        .is_some_and(str::is_empty)
        || manifest.checkpoint.as_ref().is_some_and(|reference| {
            !is_sha256_hex(&reference.hash)
                || reference
                    .through_cursor
                    .as_deref()
                    .is_some_and(str::is_empty)
        })
    {
        return Err(StorageError::Unsatisfiable(
            "CRDT manifest has an invalid checkpoint or accepted cursor".to_owned(),
        ));
    }
    Ok(())
}

fn validate_crdt_repository_intent(
    request: &crate::types::CrdtRepositoryIntent,
) -> Result<(), StorageError> {
    validate_crdt_repository_key(&request.table, &request.row_id, &request.field)?;
    if request.effect_id.is_empty() || request.created_time < 0 {
        return Err(StorageError::Unsatisfiable(
            "CRDT repository effect id and creation time are invalid".to_owned(),
        ));
    }
    let peer_id = request.peer_id.as_str();
    match &request.intent {
        crate::types::CrdtRepositoryIntentKind::Initializer { .. }
            if peer_id != crate::crdt::SEED_PEER_TEXT =>
        {
            Err(StorageError::Unsatisfiable(
                "CRDT initializer must use the reserved seed peer".to_owned(),
            ))
        }
        crate::types::CrdtRepositoryIntentKind::Operation(_)
        | crate::types::CrdtRepositoryIntentKind::SeededOperation { .. }
            if peer_id == crate::crdt::SEED_PEER_TEXT =>
        {
            Err(StorageError::Unsatisfiable(
                "CRDT operation cannot use the reserved seed peer".to_owned(),
            ))
        }
        _ => Ok(()),
    }
}

fn validate_crdt_checkpoint(checkpoint: &crate::types::CrdtCheckpoint) -> Result<(), StorageError> {
    validate_crdt_repository_key(&checkpoint.table, &checkpoint.row_id, &checkpoint.field)?;
    // Empty bytes are a checkpoint of a field that held nothing, which a revision taken right
    // after an empty seed legitimately is. The hash below is what checks integrity; emptiness on
    // its own says only that there were no groups to fold.
    if checkpoint.epoch < 0
        || checkpoint.created_time < 0
        || !is_sha256_hex(&checkpoint.hash)
        || checkpoint
            .through_cursor
            .as_deref()
            .is_some_and(str::is_empty)
        || hex(&Sha256::digest(&checkpoint.bytes)) != checkpoint.hash
    {
        return Err(StorageError::Unsatisfiable(
            "CRDT checkpoint identity, hash, or cursor is invalid".to_owned(),
        ));
    }
    Ok(())
}

fn validate_crdt_effect(effect: &crate::types::CrdtEffectRecord) -> Result<(), StorageError> {
    validate_crdt_repository_key(&effect.table, &effect.row_id, &effect.field)?;
    if effect.epoch < 0
        || effect.effect_id.is_empty()
        || effect.created_time < 0
        || effect.payload.is_empty()
        || !is_sha256_hex(&effect.hash)
        || effect.append_cursor.as_deref().is_some_and(str::is_empty)
        || hex(&Sha256::digest(&effect.payload)) != effect.hash
        || matches!(effect.status, crate::types::CrdtEffectStatus::Applied)
            != effect.append_cursor.is_some()
    {
        return Err(StorageError::Unsatisfiable(
            "CRDT effect identity or causal payload hash is invalid".to_owned(),
        ));
    }
    let local_metadata = effect
        .peer_id
        .as_deref()
        .is_some_and(|peer_id| !peer_id.is_empty())
        && effect.intent.is_some();
    let missing_metadata = effect.peer_id.is_none() && effect.intent.is_none();
    let valid_metadata = match effect.status {
        crate::types::CrdtEffectStatus::Pending | crate::types::CrdtEffectStatus::Rejected => {
            local_metadata
        }
        crate::types::CrdtEffectStatus::Applied => local_metadata || missing_metadata,
    };
    if !valid_metadata {
        return Err(StorageError::Unsatisfiable(
            "CRDT effect metadata does not match its status".to_owned(),
        ));
    }
    Ok(())
}

/// Two checkpoints name the same fold when their kind, cursor, and bytes agree. Install time is
/// deliberately excluded so a repeated install is idempotent rather than a rewrite.
fn crdt_checkpoint_content_matches(
    existing: &crate::types::CrdtCheckpoint,
    incoming: &crate::types::CrdtCheckpoint,
) -> bool {
    existing.kind == incoming.kind
        && existing.through_cursor == incoming.through_cursor
        && existing.hash == incoming.hash
        && existing.bytes == incoming.bytes
}

/// A fold advances when it covers strictly more of the append log than the checkpoint it replaces.
/// A checkpoint with no cursor covers nothing, so any cursor advances it; nothing advances past a
/// cursor to no cursor.
fn crdt_checkpoint_fold_advances(existing: Option<&str>, incoming: Option<&str>) -> bool {
    match (existing, incoming) {
        (None, Some(_)) => true,
        (Some(existing), Some(incoming)) => incoming > existing,
        (_, None) => false,
    }
}

fn crdt_hydration_effects(
    checkpoint: Option<&crate::types::CrdtCheckpoint>,
    effects: Vec<crate::types::CrdtEffectRecord>,
) -> Result<Vec<crate::types::CrdtEffectRecord>, StorageError> {
    let checkpoint_cursor = checkpoint.and_then(|value| value.through_cursor.as_deref());
    let mut applied = Vec::new();
    let mut pending = Vec::new();
    for effect in effects {
        match effect.status {
            crate::types::CrdtEffectStatus::Applied => {
                let cursor = effect.append_cursor.as_deref().ok_or_else(|| {
                    StorageError::Unsatisfiable(
                        "applied CRDT effect has no append cursor".to_owned(),
                    )
                })?;
                if checkpoint_cursor.is_none_or(|checkpoint| cursor > checkpoint) {
                    applied.push(effect);
                }
            }
            crate::types::CrdtEffectStatus::Pending => {
                if effect.append_cursor.is_some() {
                    return Err(StorageError::Unsatisfiable(
                        "pending CRDT effect has an append cursor".to_owned(),
                    ));
                }
                pending.push(effect);
            }
            crate::types::CrdtEffectStatus::Rejected => {
                if effect.append_cursor.is_some() {
                    return Err(StorageError::Unsatisfiable(
                        "rejected CRDT effect has an append cursor".to_owned(),
                    ));
                }
            }
        }
    }
    applied.sort_by(|left, right| left.append_cursor.cmp(&right.append_cursor));
    pending.sort_by(|left, right| {
        (left.created_time, &left.effect_id).cmp(&(right.created_time, &right.effect_id))
    });
    applied.extend(pending);
    Ok(applied)
}

fn crdt_hydrated_field_key(
    manifest: &crate::types::CrdtFieldManifest,
) -> crate::crdt::HydratedFieldKey {
    crate::crdt::HydratedFieldKey {
        table: manifest.table.clone(),
        row_id: manifest.row_id.clone(),
        field: manifest.field.clone(),
        version: manifest.version,
    }
}

fn crdt_repository_intent_json(
    intent: &crate::types::CrdtRepositoryIntentKind,
) -> Result<serde_json::Value, StorageError> {
    match intent {
        crate::types::CrdtRepositoryIntentKind::Initializer { value } => {
            Ok(serde_json::json!({ "op": "initialize", "value": value }))
        }
        crate::types::CrdtRepositoryIntentKind::Operation(operation) => {
            crdt_intent_json(operation, None)
        }
        crate::types::CrdtRepositoryIntentKind::SeededOperation { operation, seed } => {
            crdt_intent_json(operation, Some(seed))
        }
    }
}

fn validate_crdt_repository_key(
    table: &str,
    row_id: &str,
    field: &str,
) -> Result<(), StorageError> {
    if table.is_empty() || row_id.is_empty() || field.is_empty() {
        return Err(StorageError::Unsatisfiable(
            "CRDT repository key cannot contain an empty component".to_owned(),
        ));
    }
    Ok(())
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn crdt_intent_json(
    operation: &CrdtOperation,
    seed: Option<&serde_json::Value>,
) -> Result<serde_json::Value, StorageError> {
    let mut intent = match operation {
        CrdtOperation::TextSplice {
            index,
            delete,
            insert,
        } => {
            serde_json::json!({ "op": "splice", "index": index, "delete": delete, "insert": insert })
        }
        CrdtOperation::CountAdd { delta } => serde_json::json!({ "op": "add", "delta": delta }),
        CrdtOperation::SetAdd { value_json } => serde_json::json!({
            "op": "add",
            "value": serde_json::from_str::<serde_json::Value>(value_json).map_err(|error| StorageError::Decode {
                expected: "set intent JSON",
                index: 0,
                got: error.to_string(),
            })?,
        }),
        CrdtOperation::SetDelete { value_json } => serde_json::json!({
            "op": "delete",
            "value": serde_json::from_str::<serde_json::Value>(value_json).map_err(|error| StorageError::Decode {
                expected: "set intent JSON",
                index: 0,
                got: error.to_string(),
            })?,
        }),
        CrdtOperation::LoroApply { update } => serde_json::json!({
            "op": "apply",
            "updateHash": hex(&Sha256::digest(update)),
        }),
    };
    if let Some(seed) = seed {
        intent
            .as_object_mut()
            .ok_or_else(|| StorageError::Unsatisfiable("CRDT intent must be an object".to_owned()))?
            .insert("seed".to_owned(), seed.clone());
    }
    Ok(intent)
}

/// `got` names the JSON field that was absent or ill-typed. This helper is shared by every JSON
/// accessor below, so the label must stay generic rather than naming one record shape.
fn json_decode(got: &str) -> StorageError {
    StorageError::Decode {
        expected: "decodable JSON field",
        index: 0,
        got: got.to_owned(),
    }
}

fn json_value<'a>(
    value: &'a serde_json::Value,
    field: &str,
) -> Result<&'a serde_json::Value, StorageError> {
    value.get(field).ok_or_else(|| json_decode(field))
}

fn json_array_values<'a>(
    value: &'a serde_json::Value,
    field: &str,
) -> Result<&'a [serde_json::Value], StorageError> {
    match value.get(field) {
        None => Ok(&[]),
        Some(value) => value
            .as_array()
            .map(Vec::as_slice)
            .ok_or_else(|| json_decode(field)),
    }
}

/// Mutable counterpart of [`json_array_values`]: an absent field is an empty array, but a field
/// that is present and not an array is still a decode failure.
fn json_array_values_mut<'a>(
    value: &'a mut serde_json::Value,
    field: &str,
) -> Result<&'a mut [serde_json::Value], StorageError> {
    match value.get_mut(field) {
        None => Ok(&mut []),
        Some(value) => value
            .as_array_mut()
            .map(Vec::as_mut_slice)
            .ok_or_else(|| json_decode(field)),
    }
}

fn json_map_str<'a>(
    fields: &'a serde_json::Map<String, serde_json::Value>,
    field: &str,
    expected: &str,
) -> Result<&'a str, StorageError> {
    fields
        .get(field)
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| json_decode(expected))
}

fn json_str<'a>(value: &'a serde_json::Value, field: &str) -> Result<&'a str, StorageError> {
    json_value(value, field)?
        .as_str()
        .ok_or_else(|| json_decode(field))
}

fn json_optional_str<'a>(
    value: &'a serde_json::Value,
    field: &str,
) -> Result<Option<&'a str>, StorageError> {
    match value.get(field) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(value) => value.as_str().map(Some).ok_or_else(|| json_decode(field)),
    }
}

fn json_i64(value: &serde_json::Value, field: &str) -> Result<i64, StorageError> {
    json_value(value, field)?
        .as_i64()
        .ok_or_else(|| json_decode(field))
}

fn json_optional_i64(value: &serde_json::Value, field: &str) -> Result<Option<i64>, StorageError> {
    match value.get(field) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(value) => value.as_i64().map(Some).ok_or_else(|| json_decode(field)),
    }
}

fn json_f64(value: &serde_json::Value, field: &str) -> Result<f64, StorageError> {
    json_value(value, field)?
        .as_f64()
        .ok_or_else(|| json_decode(field))
}

fn json_array<'a>(
    value: &'a serde_json::Value,
    field: &str,
) -> Result<&'a Vec<serde_json::Value>, StorageError> {
    json_value(value, field)?
        .as_array()
        .ok_or_else(|| json_decode(field))
}

fn json_bytes(value: Option<&serde_json::Value>, field: &str) -> Result<Vec<u8>, StorageError> {
    let encoded = value
        .and_then(serde_json::Value::as_object)
        .and_then(|value| value.get("$bytes"))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| json_decode(field))?;
    base64::decode(encoded).map_err(|error| json_decode(&error.to_string()))
}

/// Encode committed CRDT effects as envelope references. The causal bytes stay owned by the effect
/// repository and are resolved again only while a push request is being prepared.
fn crdt_effect_reference_encode(ops: &[crate::types::CrdtWireOp]) -> serde_json::Value {
    serde_json::Value::Array(
        ops.iter()
            .map(|op| {
                serde_json::json!({
                    "effectId": op.effect_id,
                    "peerId": op.peer_id,
                    "table": op.table,
                    "rowId": op.row_id,
                    "field": op.field,
                    "kind": op.kind.as_wire(),
                    "hash": op.hash,
                    "intent": op.intent,
                })
            })
            .collect(),
    )
}

fn revision_checkpoint_blob_keys(envelope_json: &str) -> Result<Vec<String>, StorageError> {
    let envelope: serde_json::Value =
        serde_json::from_str(envelope_json).map_err(|error| json_decode(&error.to_string()))?;
    let mut keys = Vec::new();
    for checkpoint in json_array_values(&envelope, "revisionCheckpoints")? {
        for snapshot in json_array_values(checkpoint, "snapshots")? {
            if let Some(key) = snapshot.get("blobKey").and_then(serde_json::Value::as_str) {
                keys.push(key.to_owned());
            }
        }
    }
    Ok(keys)
}

fn decode_base64_field(value: &serde_json::Value, field: &str) -> Result<Vec<u8>, StorageError> {
    base64::decode(json_str(value, field)?).map_err(|error| json_decode(&error.to_string()))
}

fn origin_cursor_json(cursor: &OriginCursor) -> serde_json::Value {
    serde_json::json!({
        "identityKey": cursor.identity_key,
        "kind": cursor.kind,
        "recordKey": base64::encode(&cursor.record_key),
    })
}

mod helpers;

#[cfg(any(debug_assertions, test, feature = "testkit"))]
use helpers::row_to_rev_frontier;
use helpers::{
    append_doc, append_f64, append_json_string, blob_at, changed_tables, cols_are_in_table_order,
    combine_rollback, commit_seq_key, create_peer_id, doc_write_row, hex, int_at,
    is_built_in_index, is_data_only_id, is_fresh_id, is_local_document_id_for_table,
    is_valid_ident, key_positions, lock, lock_key, materialized_row, max_commit_seq_params,
    optional_int_at, optional_text_at, order_col_value_at, path_lock, peer_id_from_bytes,
    physical_index_columns, projection_logical_clock, real_at, record_order, remote_doc_encode,
    remote_doc_id_encode, require_terminal_mutation_call, rev_lifecycle_at, row_changes,
    row_to_dirty_head, row_to_file_metadata, row_to_id_mapping, row_to_mutation_record,
    row_to_pending_upload, row_to_rev_state, row_to_scheduled_job, schedule_lease_params, text_at,
    text_ref_at, text_value, validate_ident, RecordOrder,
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
        sql::READ_BOOTSTRAP,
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
