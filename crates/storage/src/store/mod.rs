use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
    CommitResult, CommitSource, DeleteIn, DocWrite, FileMetadata, FileStoreInput, Holding,
    HostedFile, IdMapping, IdMappingContent, Lease, MigrationCandidate, MigrationStep,
    MutationRecord, MutationStatus, ORIGIN_FLAG_DISCARDED, ORIGIN_FLAG_QUARANTINED, OriginCursor,
    OriginKind, OriginRecord, Page, PendingDownload, PendingUpload, Queued, ReadSpec, RemoteFile,
    RemoteFileState, RemoteHeldPage, RemoteMember, RemotePageAttempt, RemotePageAttemptResolution,
    RemotePageReceipt, RemotePageWrite, RemotePageWriteResult, RemotePending,
    RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult, ResultEntry,
    ResultSince, RevKey, RevState, RowChange, RowChangeOp, RowHead, RowKey, ScheduledFunctionKind,
    ScheduledJob, ScheduledState, StoreContract, StoreSchema, TableDef, TablePlacement,
    UploadClaim, UploadLeaseWrite, UploadPlace, UploadReceipt, WriteBatch,
};

mod batch;
mod collaborative;
pub use collaborative::reference;
pub use held::{HeldPlace, Holds, Moved, Rejected, Written};
mod content;
mod core;
mod dirty;
mod documents;
mod fields;
mod file;
pub use file::SEALED;
mod held;
mod id;
#[cfg(not(target_arch = "wasm32"))]
mod lease;
mod ledger;
mod mutation;
mod origin;
mod overlay;
mod plan;
#[cfg(feature = "counters")]
mod records;
mod refs;
mod remote;
mod replica;
mod result;
mod revision;
mod run;
mod schedule;
mod search;
mod session;
mod snapshot;
mod txn;
mod upload;
pub(crate) mod views;
pub mod walk;

pub use migration::target::Target;
#[cfg(feature = "counters")]
pub use records::Samples;
pub(crate) use revision::REVISIONS;
pub use session::{Decided, Given, LeftHeld, Placed, PlacedHeld};
pub(crate) use txn::Txn;
pub use views::{FieldAt, doc::Builds, doc::Built, doc::Documents, maintenance::MaintenanceStep};

#[cfg(not(target_arch = "wasm32"))]
use lease::OwnerLease;

static PATH_LOCKS: LazyLock<Guarded<FxHashMap<String, Weak<Guarded<core::Found>>>>> =
    LazyLock::new(|| Guarded::new(FxHashMap::default()));
const SCHEMA_SIGNATURE_KEY: &str = "schema_signature";
const SCHEMA_MANIFEST_KEY: &str = "schema_manifest";
const STORE_META_IDENTITY: &str = "";
const IDENTITY_STATE_META: &str = "identity_state";
const ORIGIN_FLAGS_NONE: i64 = 0;
fn contract_matches_current_layout(contract: &StoreContract) -> bool {
    contract.has_exact_current_layout()
}

struct ProjectionRemoteIdMapping {
    local_id: String,
    stale_document_ids: FxHashSet<String>,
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

pub struct EmbeddedStore {
    entropy: Guarded<value::Entropy>,
    /// The owner of every `Lease` this instance takes: its stay in the partition it stands in.
    lease: Guarded<[u8; 16]>,
    /// This instance's Convex session: its id and the request id it numbers from.
    session: Guarded<([u8; 16], u32)>,
    /// The member index of the peer session open in the partition it stands in, once read from
    /// its head, so a run in a partition with none reads no head.
    peers: Guarded<session::Peers>,
    /// docs/spec/mutations/admission.yaml, Asked: the dots of this member's records a neighbour
    /// holds in custody, which no rewrite of the outbox may touch.
    custody: Guarded<std::collections::BTreeSet<crate::Turn>>,
    /// docs/spec/fields/conflicts.yaml, Front: the held fields this process knows landed at or
    /// past the store's registration, which an own frame's gate reads.
    landed: Guarded<session::Landed>,
    /// docs/spec/sync/peers.yaml, Return: the rows of other writers this store answered since a
    /// session's link last asked, by writer and counter: an own record standing on one looks
    /// again, and no other does. An open starts with none, its links asking each record anew.
    answered: Guarded<Vec<(sequence::Writer, u64)>>,
    /// docs/spec/sync/peers.yaml, Released: the held records a feed's or a rejection's wake placed
    /// since the driver last asked. An open starts with none, the driver reading every placed
    /// record from the held fields as its held state resumes.
    placed: Guarded<Vec<session::PlacedHeld>>,
    /// docs/spec/sync/peers.yaml, Ranked: the room records the rooms decided at their held
    /// fields' cells since the driver last asked.
    left: Guarded<Vec<session::LeftHeld>>,
    /// docs/spec/sync/peers.yaml, Released: whether a room's render stands on any row of the
    /// partition it stands in, once read, so a device that holds no room reads no row's room
    /// state.
    rowed: Guarded<Option<bool>>,
    /// docs/spec/sync/peers.yaml, Effects: what the run of the last push a commit queued wrote, by
    /// its mutation id, which the rooms frame the record by. The store keeps it beside the push
    /// (`Origin::PushWritten`) only while a room's render stands on a row of the partition, where
    /// a settle advances a row by it rather than by its after-image
    /// (docs/spec/sync/pages.yaml, Rejected).
    written: Guarded<Option<(String, crate::types::Writes)>>,
    driver: Driver,
    /// Shared, so every read is a count, never a copy of the key.
    identity_key: Guarded<std::sync::Arc<str>>,
    selector_key: String,
    /// The highest commit sequence this instance reserved or observed in the active partition,
    /// once read from its mark.
    commit_seq: Guarded<Option<i64>>,
    path_key: String,
    operation_lock: Arc<Guarded<core::Found>>,
    emptied: bool,
    #[cfg(not(target_arch = "wasm32"))]
    owner_lease: Guarded<Option<Arc<OwnerLease>>>,
    tables: Guarded<documents::Tables>,
    clock: Guarded<Clock>,
    replica_id: Guarded<Option<[u8; 16]>>,
    acks: Guarded<Vec<(String, String)>>,
    /// The sequenced fields resident in this instance (`crate::fields`).
    fields: Guarded<fields::Residents>,
    /// The held fields (`held::Holds`), which a pushed write of a held kind records into.
    held: Guarded<held::Holds>,
    gate: Guarded<views::gate::Held>,
    /// The mutation run holding the gate, from its start to its finish.
    run: Guarded<Option<run::Run>>,
    closed: AtomicBool,
    /// How many reads met a field a held page disclosed that the device has not reached yet.
    loads: AtomicU64,
    /// How many reads met a field the device does not hold, whether or not a held page disclosed
    /// it: a query that caught the refusal answers nothing online until the field lands.
    met: AtomicU64,
    /// Fields whose unlanded writes ran at head (docs/spec/fields/log.yaml, Unlanded).
    let_go: AtomicU64,
    /// How many merged writes a feed later refused (docs/spec/fields/log.yaml, Flipped).
    flipped: AtomicU64,
    /// How many seeds a device laid at an insert the feed brought back byte for byte
    /// (docs/spec/fields/log.yaml, Born).
    sown: AtomicU64,
    /// Changes to the rows the deployment may not show yet (docs/spec/mutations/online.yaml, Barrier).
    owed: AtomicU64,
    /// How many times a fold rendered a field's value, which the scale gates count.
    rendered: AtomicU64,
    replayed: AtomicU64,
    retried: AtomicU64,
    walked: AtomicU64,
    /// The frame rows a wait woke (docs/spec/sync/peers.yaml, Placed).
    #[cfg(feature = "counters")]
    woken: AtomicU64,
    /// Reads of the replica's writers, which a removal's cost counts.
    #[cfg(feature = "counters")]
    writers: AtomicU64,
    /// The file bytes this instance is streaming in, by stage handle.
    stages: Guarded<content::Stages>,
    /// Every shape a page has named, by id (`Txn::shape_id`).
    shapes: Guarded<FxHashMap<u32, Arc<[String]>>>,
    /// The commit sequence the push lane sends no queued push past, while a call the
    /// deployment answers in its place is unanswered (docs/spec/mutations/online.yaml, Barrier).
    barrier: Guarded<Option<i64>>,
}

fn durable_doc_data(table: &TableDef, data: value::Value) -> value::Value {
    let value::Value::Object(mut fields) = data else {
        return data;
    };
    for field in &table.merge_fields {
        fields.remove(&field.field);
    }
    value::Value::Object(fields)
}

pub(crate) mod codec;
mod migration;

use codec::{
    json_decode, origin_disposition_decode, origin_key, origin_record_check, push_decode,
    push_value, record_mutation, resolve_pending_commit_ts,
};

use crate::types::Ident;
