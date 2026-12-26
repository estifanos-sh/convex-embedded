use std::sync::atomic::AtomicU64;
use std::sync::{Arc, LazyLock, Weak};

use rustc_hash::{FxHashMap, FxHashSet};

use crate::clock::{Clock, millis};
use crate::driver::Driver;
use crate::error::StorageError;
use crate::guarded::Guarded;

pub(crate) const READ_CAP: usize = 32_768;

pub(crate) const DEFAULT_READ_PAGE: usize = 1_024;
use crate::types::{
    AuthoritativeApplyResult, AuthoritativeRow, ColValue, CommitMutation, CommitOptions,
    CommitResult, CommitSource, DeleteIn, DocWrite, FileMetadata, FileSeal, FileState,
    FileStoreInput, HostedFile, IdMap, IdMappingContent, Lease, MigrationCandidate, MigrationStep,
    MutationRecord, MutationStatus, OriginCursor, OriginKind, OriginRecord, Page, PendingDownload,
    PendingUpload, Queued, ReadSpec, RemoteFile, RemoteFileState, RemoteHeldPage, RemoteMember,
    RemotePageAttempt, RemotePageAttemptResolution, RemotePageReceipt, RemotePageWrite,
    RemotePageWriteResult, RemoteSettlementOutcome, RemoteSettlementWrite,
    RemoteSettlementWriteResult, RemoteWork, ResultEntry, ResultSince, RevKey, RevState,
    RowChangeOp, RowHead, RowKey, ScheduledFunctionKind, ScheduledJob, ScheduledState, ServedFile,
    StoreContract, StoreSchema, TableDef, TablePlacement, UploadClaim, UploadClaims,
    UploadLeaseWrite, UploadPlace, UploadReceipt, WriteBatch,
};

mod batch;
mod collaborative;
pub use collaborative::reference;
pub(crate) use collaborative::spelled_reference;
pub use held::{Archived, HeldPlace, Holds, Moved, Passed, Rejected, Retaken, Written};
mod content;
mod core;
mod dirty;
pub(crate) mod documents;
pub(crate) use documents::Token;
pub(crate) mod fields;
pub(crate) mod file;
pub use file::SEALED;
pub(crate) mod held;
pub(crate) mod id;
#[cfg(not(target_arch = "wasm32"))]
mod lease;
mod ledger;
pub(crate) mod mutation;
pub(crate) mod order;
mod origin;
mod overlay;
mod plan;
#[cfg(feature = "counters")]
mod records;
mod refs;
pub(crate) mod remote;
mod replaced;
pub use replaced::{Named, Namers};
pub(crate) mod book;
pub(crate) mod clock;
pub(crate) mod deployment;
pub(crate) mod download;
pub(crate) mod fence;
pub(crate) mod gate;
pub(crate) mod identity;
pub(crate) mod keyrings;
pub(crate) mod maintenance;
pub(crate) mod outbox;
mod receivers;
pub(crate) mod replica;
pub(crate) mod result;
mod revision;
pub mod room;
pub(crate) mod run;
pub(crate) mod schedule;
mod search;
mod snapshot;
pub(crate) mod stage;
mod txn;
pub(crate) mod upload;
mod vector;
pub(crate) mod wal;
pub mod walk;

pub use documents::view::{Builds, Built, Documents};
pub use held::{LeftHeld, PlacedHeld, Rendered};
pub use maintenance::MaintenanceStep;
pub use migration::target::Target;
pub use receivers::FieldAt;
#[cfg(feature = "counters")]
pub use records::Samples;
pub(crate) use revision::SETTLED;
#[cfg(feature = "counters")]
pub use revision::archived_nested;
use revision::devices_own;
pub use revision::{CALLED, REVISIONS};
pub(crate) use txn::Txn;

#[cfg(not(target_arch = "wasm32"))]
use lease::OwnerLease;

static PATH_LOCKS: LazyLock<Guarded<FxHashMap<String, Weak<Guarded<core::Found>>>>> =
    LazyLock::new(|| Guarded::new(FxHashMap::default()));
const SCHEMA_SIGNATURE_KEY: &str = "schema_signature";
const SCHEMA_MANIFEST_KEY: &str = "schema_manifest";
const STORE_META_IDENTITY: &str = "";
const IDENTITY_STATE_META: &str = "identity_state";
fn contract_matches_current_layout(contract: &StoreContract) -> bool {
    contract.has_exact_current_layout()
}

struct ProjectionRemoteIdMap {
    local_id: String,
    stale_document_ids: FxHashSet<String>,
    /// docs/spec/storage/ids.md, First
    hosted: bool,
    filing: MapEntry,
    /// docs/spec/storage/ids.md, First
    head: Option<RowHead>,
}

impl ProjectionRemoteIdMap {
    /// docs/spec/storage/ids.md, First
    fn stands(&self, hosted: &str) -> bool {
        self.stale_document_ids.is_empty()
            && self
                .head
                .as_ref()
                .is_none_or(|head| head.server_document_id == hosted)
            && !matches!(self.filing, MapEntry::Unfiled(_))
            && value::Minted::decode(&self.local_id).is_some()
    }
}

/// docs/spec/storage/ids.md, First, Kept
enum MapEntry {
    Owed,
    Filed,
    Unfiled(IdMap),
}

struct DirtyHead {
    row: RowKey,
    op: RowChangeOp,
    updated_time: i64,
    committed_at: Option<i64>,
}

impl DirtyHead {
    fn new(dirty: crate::keyspace::revisions::Dirty) -> Self {
        Self {
            op: dirty.op,
            row: dirty.row,
            updated_time: dirty.updated_time,
            committed_at: dirty.committed_at,
        }
    }
}

/// docs/spec/storage/lifecycle.yaml, Stepped
pub struct Step<'a> {
    store: &'a EmbeddedStore,
    scope: crate::driver::Scope,
}

impl<'a> Step<'a> {
    pub(crate) const fn new(store: &'a EmbeddedStore, scope: crate::driver::Scope) -> Self {
        Self { store, scope }
    }

    /// docs/spec/storage/lifecycle.yaml, Stepped
    #[must_use]
    pub const fn joined(&self) -> bool {
        matches!(self.scope, crate::driver::Scope::Nested)
    }

    /// docs/spec/storage/lifecycle.yaml, Stepped
    #[must_use]
    pub const fn embedded(&self) -> &'a EmbeddedStore {
        self.store
    }
}

/// docs/spec/storage/durability.md, Marker
#[derive(Clone, Copy, Default)]
struct Sent {
    sends: u32,
    lift: u32,
}

pub struct EmbeddedStore {
    entropy: Guarded<value::Entropy>,
    lease: Guarded<[u8; 16]>,
    session: Guarded<([u8; 16], u32)>,
    /// docs/spec/sync/peers.yaml, Walked
    rowed: Guarded<Option<bool>>,
    driver: Driver,
    identity_key: Guarded<std::sync::Arc<str>>,
    selector_key: String,
    commit_seq: Guarded<Option<i64>>,
    path_key: String,
    operation_lock: Arc<Guarded<core::Found>>,
    /// docs/spec/storage/durability.md, Marker
    emptied: Option<Sent>,
    #[cfg(not(target_arch = "wasm32"))]
    owner_lease: Guarded<Option<Arc<OwnerLease>>>,
    tables: Guarded<documents::Tables>,
    clock: Guarded<Clock>,
    replica_id: Guarded<Option<crate::Replica>>,
    acks: Guarded<Vec<(String, String)>>,
    fields: Guarded<fields::Residents>,
    held: Guarded<held::Holds>,
    /// docs/spec/sync/peers.yaml, Room
    rooms: Guarded<order::Orders>,
    run: Guarded<Option<run::Run>>,
    spare: Guarded<run::Spare>,
    names: Guarded<value::Names>,
    met: AtomicU64,
    /// docs/spec/fields/log.yaml, Lapsed
    let_go: AtomicU64,
    /// docs/spec/fields/log.yaml, Flipped
    flipped: AtomicU64,
    /// docs/spec/fields/log.yaml, Born
    sown: AtomicU64,
    /// docs/spec/mutations/online.yaml, Barrier
    owed: AtomicU64,
    rendered: AtomicU64,
    replayed: AtomicU64,
    retried: AtomicU64,
    walked: AtomicU64,
    #[cfg(feature = "counters")]
    writers: AtomicU64,
    stages: Guarded<content::Stages>,
    shapes: Guarded<FxHashMap<u32, Arc<[String]>>>,
    /// docs/spec/mutations/online.yaml, Barrier
    barrier: Guarded<Option<i64>>,
}

fn durable_doc_data(table: &TableDef, data: value::Value) -> value::Value {
    let value::Value::Object(mut fields) = data else {
        return data;
    };
    for field in &table.merge_fields {
        if !run::veiled(fields.get(&field.field)) {
            fields.remove(&field.field);
        }
    }
    value::Value::Object(fields)
}

pub(crate) mod codec;
pub(crate) mod migration;

use codec::{origin_key, push_decode, push_record, record_mutation, resolve_pending_commit_ts};

use crate::types::Ident;
