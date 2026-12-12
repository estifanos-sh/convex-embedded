//! The device store: typed keyspaces over the log-structured engine.
//!
//! Documents, indexes, collaborative fields, search, the outbox and the replication state are
//! keyspaces of one [`lsm`] engine, reached through borrowing views that hold the store's
//! operation lock (`Txn`) or, for a few point reads, a pinned snapshot. Reads and writes of a
//! transaction commit as one batch; a query runs a caller's plan over the same keyspaces and
//! returns in order, a page at a time, at a cost of what it touches. File bytes live in arenas
//! beside the engine, and unsent writes in the frozen outbox (`outbox.rs`). The crate is
//! network-free: replication drives it from `crates/remote`.
//!
//! Architecture: `docs/content/architecture/crates/storage.md`.

mod arena;
mod chunks;
pub mod clock;
mod contract;
mod data;
mod driver;
mod error;
mod fields;
mod files;
mod guarded;
pub mod held;
pub mod json;
mod keyspace;
mod objects;
#[cfg(target_arch = "wasm32")]
pub mod opfs;
mod outbox;
pub mod query;
pub use store::room;
mod store;
mod types;
pub use contract::{
    CURRENT_HOST_BRIDGE_CONTRACT_ID, CURRENT_STORAGE_BINDING_CONTRACT_ID, CURRENT_WIRE_CONTRACT_ID,
    WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH, WIRE_REASON_CHARS, WIRE_RECORD_TAG,
};
#[cfg(feature = "counters")]
pub use driver::{
    Committed, Cuts, Filled, Misheld, Synced, Unclosed, committed, cuts, fenced, filled, misheld,
    unclosed, withdrawn,
};
pub use error::{StorageError, panic_message};
pub use fields::{Asked, Cursor, Fed, Follow, Followed, Stand, Tail, TailRow, Unshown};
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
/// Bytes one bounded step of store work moves, which a reader of many rows pages its reads by:
/// what one maintenance step of the engine does.
pub use lsm::STEP;
pub use objects::{Document, Objects};
pub use outbox::{Carried, Restored};
#[cfg(feature = "counters")]
pub use outbox::{
    FRAMES, Grown, Measure, RESERVE, Sealed, Typed, Unjoined, extents, grown, guessed, misbound,
    misjoined, misread, missed, mixed, moved, rebased, rebound, refused, rejoined, rekept,
    resynced, rewritten, rotted, sealed, tails, torn, typed, unemptied, unguarded, unjoined,
    unkept_moved, unlaid, unopened, unread_page, unretired, withdrawn_pinned,
};
/// docs/spec/storage/outbox.md, Restored
#[cfg(feature = "counters")]
pub static AHEAD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// After-images a collaborative field kept, and of them those kept while a retired writer's own
/// row of it was pending, which the bench reads (docs/spec/mutations/revisions.yaml, Shown).
#[cfg(feature = "counters")]
pub static WAS_KEPT: [std::sync::atomic::AtomicU64; 2] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];
/// docs/spec/principles.yaml, Cost
#[cfg(feature = "counters")]
pub static GAPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Comparisons a session frame's lookups of its inserts and unsets took, a commit's lookups of
/// its batch's rows, and a page landing's lookups of the files a row held, which the bench reads.
#[cfg(feature = "counters")]
pub static COMPARED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// The held views a pass rendered into their rows, and their values' encoded bytes, which the
/// bench reads.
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
/// The transactions the store committed, which the bench reads.
#[cfg(feature = "counters")]
pub static COMMITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// For the bench alone: the next held pass that keeps a refused record as a `rejected` revision
/// fails as a withdrawn commit does once it flushed its fields and wrote its revisions, rolling
/// its transaction back and ending the driver (docs/spec/storage/outbox.md, Withdrawn).
#[cfg(feature = "counters")]
pub static FAIL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// For the bench alone: the next held field's take-over of a rotation's fresh writer refuses, as
/// one no index is left to retire its writer under does (docs/spec/sync/reclaim.yaml, Rotate).
#[cfg(feature = "counters")]
pub static REFUSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// For the bench alone: the next rotation leaves the held fields under the writer it retires, as
/// a store before its rotation took its held fields over did (docs/spec/sync/reclaim.yaml,
/// Rotate).
#[cfg(feature = "counters")]
pub static UNTAKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The records and retired writers held fields' take-overs walked, which the bench reads
/// (docs/spec/sync/reclaim.yaml, Rotate).
#[cfg(feature = "counters")]
pub static STRANDED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Every file operation the store's files took, by class, which the bench reads.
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
/// The two hooks the bench installs to count the work inside a named phase of the store: entering
/// it and leaving it.
#[cfg(feature = "counters")]
pub static PHASES: std::sync::OnceLock<Hooks> = std::sync::OnceLock::new();
/// A phase's hooks: what enters it and what leaves it.
#[cfg(feature = "counters")]
pub type Hooks = (fn(&'static str), fn());
/// A named phase of the store's work, entered when built and left when dropped, for the bench alone.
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
/// The point reads and the writes `work` made, by the keyspace or table each key lies in, for the
/// bench alone: `[reads, writes]` a label.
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
/// [`touched`] with the scans `work` made as a third count, `[reads, writes, scans]` a label, a
/// scan lying in the keyspace of its lower bound.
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
pub use store::views::deployment::Epoch;
pub use store::views::fields::Fields;
pub use store::views::file::{CHUNK_ROOM, FileBody};
pub use store::views::outbox::Replayed;
pub use store::views::replica::Rotated;
pub use store::walk;
pub use store::{
    Builds, Built, Documents, EmbeddedStore, FieldAt, HeldPlace, Holds, LeftHeld, MaintenanceStep,
    Moved, PlacedHeld, Rejected, Rendered, SEALED, Target, Written, reference,
};
pub use types::push;
pub use types::{
    AuthoritativeApplyResult, AuthoritativeRow, Bound, Budget, ColValue, ColumnDef, CommitOptions,
    CommitResult, DeleteIn, Digest, DocWrite, DocumentSize, FieldWrite, FileMetadata,
    FileStoreInput, Fingerprint, HeldRow, HeldWritten, HostedFile, IdMap, IdMappingContent,
    IndexDef, JobCompletion, Lease, Locus, Membership, MergeFieldDef, MergeFieldKind,
    MigrationCandidate, MigrationStep, MutationRecord, MutationStatus, Order, OriginCursor,
    Overlay, OverlayRow, Page, PageLimits, PageRow, PageTail, PendingDownload, PendingUpload, Plan,
    PlanAnswer, Queued, QueuedPush, ReadSpec, Refusal, Rejection, RemoteFile, RemoteFileState,
    RemoteHeldPage, RemoteHeldUnit, RemoteHeldUnits, RemoteHeldWrite, RemoteIdMap, RemoteMember,
    RemotePageAttempt, RemotePageAttemptResolution, RemotePageReceipt, RemotePageWrite,
    RemotePageWriteResult, RemotePrint, RemoteRevisionMap, RemoteRowTarget, RemoteScheduleMap,
    RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult, RemoteVerdicts,
    ResultEntry, ResultRow, ResultSince, RetainedRevision, RowChangeOp, RowHead, RowKey, RunCall,
    RunChange, RunEffects, RunFinish, RunFinished, RunMerged, RunPush, RunPushed, RunRoom, RunRow,
    RunStart, RunStarted, RunWrite, RunWritten, SCHEDULED_JOB_RETENTION_MS, ScheduledFunctionKind,
    ScheduledJob, ScheduledState, SearchHit, SearchRanked, SearchRow, SearchSpec, SettledRows,
    StoreContract, StoreSchema, Swap, TableDef, TablePlacement, UploadClaim, UploadLeaseWrite,
    UploadPlace, UploadReceipt, Walk, WriteBatch, Writes,
};
pub use value::Value;
