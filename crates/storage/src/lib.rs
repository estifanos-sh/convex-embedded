//! docs/spec/storage/layout.md, Keyspaces, Plan

mod arena;
mod chunks;
pub mod clock;
mod contract;
mod data;
#[cfg(feature = "counters")]
pub mod driver;
#[cfg(not(feature = "counters"))]
mod driver;
mod error;
mod fields;
mod files;
#[cfg(feature = "counters")]
pub mod guarded;
#[cfg(not(feature = "counters"))]
mod guarded;
pub mod held;
pub mod json;
mod keyspace;
mod objects;
#[cfg(target_arch = "wasm32")]
pub mod opfs;
#[cfg(feature = "counters")]
pub mod outbox;
#[cfg(not(feature = "counters"))]
mod outbox;
mod owed;
pub mod query;
pub use store::room;
mod store;
mod types;
pub use contract::{
    CURRENT_HOST_BRIDGE_CONTRACT_ID, CURRENT_LINK_CONTRACT_ID, CURRENT_STORAGE_BINDING_CONTRACT_ID,
    CURRENT_WIRE_CONTRACT_ID, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH, WIRE_READ_ARGS,
    WIRE_READ_ARGUMENT, WIRE_READ_MODULE, WIRE_REASON_CHARS, WIRE_RECORD_TAG,
};
pub use driver::Fence;
#[cfg(feature = "counters")]
pub use driver::{Misheld, asks_forgotten, misheld};
pub use error::{StorageError, panic_message};
pub use fields::{Asked, Cursor, Fed, Follow, Followed, Move, Stand, Tail, TailRow, Unshown};
pub use keyspace::book::{Addresses, Member};
#[cfg(feature = "counters")]
pub use keyspace::documents::keyed;
pub use keyspace::keyrings::{
    KeyringAudience, KeyringDeleted, KeyringEntry, KeyringHeal, KeyringJoin, KeyringLink,
    KeyringMember, KeyringMint, KeyringOwed, KeyringPin, KeyringPredecessor, KeyringProposed,
    KeyringRecipient, KeyringSender, KeyringSplit, KeyringStop, KeyringUnsent, KeyringWrap,
    KeyringsHeld,
};
pub use keyspace::schedules::SCHEDULED_FUNCTIONS;
#[cfg(feature = "counters")]
pub use keyspace::vector::dotted;
pub use lsm::STEP;
pub use objects::{Document, Objects};
pub use outbox::{Carried, Claim, Forward, Outcome, Restored, Survived, Unsure};
pub use owed::Owed;
/// docs/spec/storage/outbox.md, Restored
#[cfg(feature = "counters")]
pub static AHEAD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/mutations/revisions.yaml, Shown
#[cfg(feature = "counters")]
pub static WAS_KEPT: [std::sync::atomic::AtomicU64; 2] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];
/// docs/spec/principles.yaml, Cost
#[cfg(feature = "counters")]
pub static GAPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(feature = "counters")]
pub static COMPARED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(feature = "counters")]
pub static HELD_SHOWN: [std::sync::atomic::AtomicU64; 2] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];
/// docs/spec/search/cost.yaml, Search
#[cfg(feature = "counters")]
pub static SEARCHED: [std::sync::atomic::AtomicU64; 2] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];
/// docs/spec/search/cost.yaml, Search
#[cfg(feature = "counters")]
pub static VECTORED: [std::sync::atomic::AtomicU64; 2] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];
/// docs/spec/mutations/revisions.yaml, Archive
#[cfg(feature = "counters")]
pub static DECODED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(feature = "counters")]
pub static COMMITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/search/cost.yaml, Write
#[cfg(feature = "counters")]
pub static STAGED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/storage/outbox.md, Withdrawn
#[cfg(feature = "counters")]
pub static FAIL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// docs/spec/sync/reclaim.yaml, Rotate
#[cfg(feature = "counters")]
pub static REFUSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// docs/spec/sync/reclaim.yaml, Rotate
#[cfg(feature = "counters")]
pub static UNTAKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// docs/spec/sync/reclaim.yaml, Rotate
#[cfg(feature = "counters")]
pub static STRANDED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(feature = "counters")]
pub static FILES: lsm::counted::Counts = lsm::counted::Counts::new();
/// docs/spec/storage/end.md, Failed
#[cfg(feature = "counters")]
pub static TRANSACTIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/storage/end.md, Failed
#[cfg(feature = "counters")]
pub static UNREAD: std::sync::Mutex<Option<(u64, u64)>> = std::sync::Mutex::new(None);

/// docs/spec/storage/end.md, Failed
#[cfg(feature = "counters")]
pub(crate) fn unread() -> bool {
    TRANSACTIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut left = UNREAD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match *left {
        Some((0, failures)) => {
            *left = (failures > 1).then(|| (0, failures - 1));
            true
        }
        Some((more, failures)) => {
            *left = Some((more - 1, failures));
            false
        }
        None => false,
    }
}
#[cfg(feature = "counters")]
pub static PHASES: std::sync::OnceLock<Hooks> = std::sync::OnceLock::new();
#[cfg(feature = "counters")]
pub type Hooks = (fn(&'static str), fn());
#[cfg(feature = "counters")]
#[must_use]
pub struct Phase;
#[cfg(feature = "counters")]
impl Phase {
    pub fn enter(label: &'static str) -> Self {
        if let Some((enter, _)) = PHASES.get() {
            enter(label);
        }
        Self
    }
}
#[cfg(feature = "counters")]
impl Drop for Phase {
    fn drop(&mut self) {
        if let Some((_, leave)) = PHASES.get() {
            leave();
        }
    }
}
#[cfg(feature = "counters")]
pub fn touched(
    work: &mut dyn FnMut() -> Result<(), StorageError>,
) -> Result<std::collections::BTreeMap<String, [u64; 2]>, StorageError> {
    Ok(operated(work)?
        .into_iter()
        .map(|(label, [reads, writes, _])| (label, [reads, writes]))
        .filter(|(_, counts)| *counts != [0, 0])
        .collect())
}
#[cfg(feature = "counters")]
pub fn operated(
    work: &mut dyn FnMut() -> Result<(), StorageError>,
) -> Result<std::collections::BTreeMap<String, [u64; 3]>, StorageError> {
    lsm::counted::TOUCHED.record();
    let done = work();
    let keys = lsm::counted::TOUCHED.take();
    done?;
    let mut out = std::collections::BTreeMap::<String, [u64; 3]>::new();
    for (touch, key) in keys {
        let slot = match touch {
            lsm::counted::Touch::Read => 0,
            lsm::counted::Touch::Write => 1,
            lsm::counted::Touch::Scan => 2,
        };
        let label = keyspace::table::label(&key).unwrap_or_else(|_| "unbounded".to_owned());
        out.entry(label).or_default()[slot] += 1;
    }
    Ok(out)
}
#[cfg(feature = "counters")]
pub use store::Samples;
#[cfg(feature = "counters")]
pub use store::archived_nested;
pub use store::views::deployment::Epoch;
pub use store::views::fields::Fields;
pub use store::views::file::{CHUNK_BYTES, CHUNK_ROOM, FileBody};
pub use store::views::outbox::{Batch, Opened, Replayed, Requeued};
pub use store::views::replica::{Admitted, Replica, Rotated};
pub use store::walk;
pub use store::{
    Archived, Builds, Built, Documents, EmbeddedStore, FieldAt, HeldPlace, Holds, LeftHeld,
    MaintenanceStep, Moved, Passed, PlacedHeld, Rejected, Rendered, Retaken, SEALED, Step, Target,
    Written, reference,
};
pub use types::push;
pub use types::{
    AuthoritativeApplyResult, AuthoritativeRow, Bound, Budget, ColValue, ColumnDef, CommitOptions,
    CommitResult, DeleteIn, Digest, DocWrite, DocumentSize, FieldWrite, FileMetadata,
    FileStoreInput, Fingerprint, Forwarded, HeldRow, HeldWritten, HostedFile, IdMap,
    IdMappingContent, IndexDef, JobCompletion, Lease, Locus, Membership, MergeFieldDef,
    MergeFieldKind, MigrationCandidate, MigrationStep, MutationRecord, MutationStatus, Order,
    OriginCursor, Overlay, OverlayRow, Page, PageLimits, PageRow, PageTail, Paired, Pairs,
    PendingDownload, PendingUpload, Plan, PlanAnswer, Queued, QueuedPush, ReadSpec, Refusal,
    Rejection, RemoteFile, RemoteFileState, RemoteHeldPage, RemoteHeldWrite, RemoteIdMap,
    RemoteMember, RemotePageAttempt, RemotePageAttemptResolution, RemotePageReceipt,
    RemotePageWrite, RemotePageWriteResult, RemotePrint, RemoteRevisionMap, RemoteRowTarget,
    RemoteScheduleMap, RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult,
    RemoteVerdicts, ResultEntry, ResultRow, ResultSince, RetainedRevision, RowChangeOp, RowHead,
    RowKey, RunCall, RunChange, RunEffects, RunFinish, RunFinished, RunMerged, RunPush, RunPushed,
    RunRoom, RunRow, RunStart, RunStarted, RunWrite, RunWritten, SCHEDULED_JOB_RETENTION_MS,
    ScheduledFunctionKind, ScheduledJob, ScheduledState, SealedImage, SearchHit, SearchRanked,
    SearchRow, SearchSpec, SettledRows, StoreContract, StoreSchema, TableDef, TablePlacement,
    UploadClaim, UploadLeaseWrite, UploadPlace, UploadReceipt, VectorHit, VectorIndexDef,
    VectorSpec, Walk, WriteBatch, Writes,
};
pub use value::Value;
