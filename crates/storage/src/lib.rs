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
    WIRE_TRANSPORT_MODULE, WIRE_TRANSPORT_RUN,
};
pub use driver::Fence;
pub use error::{StorageError, panic_message};
pub use fields::{Cursor, Fed, Follow, Followed, Move, Stand, Tail, TailRow, Unshown};
pub use keyspace::book::{Addresses, Member};
#[cfg(feature = "counters")]
pub use keyspace::documents::keyed;
pub use keyspace::keyrings::{
    KeyringAttempt, KeyringAudience, KeyringDeleted, KeyringEntry, KeyringHeal, KeyringJoin,
    KeyringLink, KeyringMember, KeyringMint, KeyringOwed, KeyringPin, KeyringPredecessor,
    KeyringProposed, KeyringRecipient, KeyringSender, KeyringSplit, KeyringStop, KeyringUnsent,
    KeyringWrap, KeyringsHeld, SenderState,
};
pub use keyspace::schedules::SCHEDULED_FUNCTIONS;
#[cfg(feature = "counters")]
pub use keyspace::vector::dotted;
pub use lsm::STEP;
pub use objects::{Document, Objects};
pub use outbox::{
    Carried, Claim, Forward, LAID, Outcome, Restored, SealEntry, Seals, Secret, Survived, Unsure,
    marks, typed,
};
pub use owed::Owed;
pub use store::views::keyrings::{handles, stored};
/// docs/spec/storage/outbox.md, Restored
#[cfg(feature = "counters")]
pub static AHEAD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Walked
#[cfg(feature = "counters")]
pub static PAGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/mutations/revisions.yaml, Shown
#[cfg(feature = "counters")]
pub static WAS_KEPT: [std::sync::atomic::AtomicU64; 2] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];
/// docs/spec/sync/peers.yaml, Keyrings; docs/spec/principles.yaml, Cost
#[cfg(feature = "counters")]
pub static RINGED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/principles.yaml, Cost
#[cfg(feature = "counters")]
pub static GAPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/principles.yaml, Cost
#[cfg(feature = "counters")]
pub static HOSTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/principles.yaml, Cost
#[cfg(feature = "counters")]
pub static REBOUND: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/principles.yaml, Cost
#[cfg(feature = "counters")]
pub static FILED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/sync/pages.yaml, Unchanged
#[cfg(feature = "counters")]
pub static HELD_COMPARED: [std::sync::atomic::AtomicU64; 4] = [
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0),
];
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
/// docs/spec/storage/layout.md, `RoomKeys`
#[cfg(feature = "counters")]
pub static ROWED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/sync/peers.yaml, Superseded
#[cfg(feature = "counters")]
pub static FRAMED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/runtime/limits/documents.yaml, Measured
#[cfg(feature = "counters")]
pub static FETCHED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/runtime/limits/documents.yaml, Measured
#[cfg(feature = "counters")]
pub static PENDED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/runtime/limits/documents.yaml, Measured
#[cfg(feature = "counters")]
pub static KEYED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/sync/peers.yaml, Walked
#[cfg(feature = "counters")]
pub static PROJECTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// docs/spec/mutations/revisions.yaml, Archive
#[cfg(feature = "counters")]
pub static DECODED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(feature = "counters")]
thread_local! {
    /// docs/spec/storage/layout.md, `OriginLog`
    pub static WALKED: std::cell::RefCell<Walked> = const {
        std::cell::RefCell::new(Walked { walks: 0, most: 0, named: 0, open: None })
    };
}

/// docs/spec/storage/layout.md, `OriginLog`
#[cfg(feature = "counters")]
#[derive(Clone, Copy, Debug, Default)]
struct Visit {
    reads: u64,
    named: u64,
}

/// docs/spec/storage/layout.md, `OriginLog`
#[cfg(feature = "counters")]
pub struct Walked {
    pub walks: u64,
    pub most: u64,
    pub named: u64,
    open: Option<Visit>,
}

#[cfg(feature = "counters")]
impl Walked {
    pub(crate) fn read() {
        WALKED.with_borrow_mut(|walked| {
            if let Some(walk) = walked.open.as_mut() {
                walk.reads += 1;
            }
        });
    }

    pub(crate) fn named() {
        WALKED.with_borrow_mut(|walked| {
            if let Some(walk) = walked.open.as_mut() {
                walk.named += 1;
            }
        });
    }

    pub(crate) fn enter() {
        WALKED.with_borrow_mut(|walked| walked.open = Some(Visit::default()));
    }

    pub(crate) fn leave() {
        WALKED.with_borrow_mut(|walked| {
            if let Some(walk) = walked.open.take() {
                walked.walks += 1;
                walked.most = walked.most.max(walk.reads.saturating_sub(walk.named));
                walked.named = walked.named.max(walk.named);
            }
        });
    }

    #[must_use]
    pub fn take() -> (u64, u64, u64) {
        WALKED.with_borrow_mut(|walked| {
            let taken = (walked.walks, walked.most, walked.named);
            walked.walks = 0;
            walked.most = 0;
            walked.named = 0;
            taken
        })
    }
}
/// docs/spec/sync/reclaim.yaml, Wait
#[cfg(feature = "counters")]
pub static REPLICA: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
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
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn unread_error() -> StorageError {
    StorageError::Engine(lsm::Error::Io {
        file: "segment".to_owned(),
        detail: "the bench failed this read".to_owned(),
    })
}

/// docs/spec/mutations/online.yaml, Barrier; docs/spec/storage/end.md, Failed
#[cfg(feature = "counters")]
pub static OWED: std::sync::Mutex<Option<(&'static str, u32)>> = std::sync::Mutex::new(None);

/// docs/spec/mutations/online.yaml, Barrier; docs/spec/storage/end.md, Failed
#[cfg(feature = "counters")]
pub fn owed(read: &str) -> Result<(), StorageError> {
    let mut left = OWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match &mut *left {
        Some((failing, failures)) if *failing == read && *failures > 0 => {
            *failures -= 1;
            Err(unread_error())
        }
        _ => Ok(()),
    }
}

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
pub use lsm::counted::{Hooks, PHASES, Phase};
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
/// docs/spec/storage/lsm.yaml, Counted
#[cfg(feature = "counters")]
pub fn label(key: &[u8]) -> Result<String, StorageError> {
    keyspace::table::label(key)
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
            lsm::counted::Touch::Visited => continue,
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
pub use store::views::outbox::{
    Batch, Held, Maker, Opened, Quotes, Replayed, Requeued, Waited, Witness,
};
pub use store::views::replica::{Replica, ReplicaName, Rotated};
pub use store::walk;
pub use store::{
    Archived, Builds, Built, Documents, EmbeddedStore, FieldAt, HeldPlace, Holds, LeftHeld,
    MaintenanceStep, Moved, Named, Namers, Passed, PlacedHeld, Rejected, Rendered, Retaken, SEALED,
    Step, Target, Written, reference,
};
pub use store::{CALLED, REVISIONS};
pub use types::push;
pub use types::{
    AuthoritativeApplyResult, AuthoritativeRow, Birth, Borne, Bound, Budget, ColValue, ColumnDef,
    CommitOptions, CommitResult, DeleteIn, Digest, DocWrite, DocumentSize, FieldWrite,
    FileMetadata, FileSeal, FileState, FileStoreInput, Fingerprint, Forwarded, Handed, HeldRow,
    HeldWritten, HostedFile, IdMap, IdMappingContent, IndexDef, JobCompletion, Lease, Locus,
    Membership, MergeFieldDef, MergeFieldKind, MigrationCandidate, MigrationStep, MutationRecord,
    MutationStatus, Name, Namer, Order, OriginCursor, Overlay, OverlayRow, Packed, Page,
    PageLimits, PageRow, PageStand, PageTail, Paired, Pairs, Patched, PendingDownload,
    PendingUpload, Plan, PlanAnswer, Queued, QueuedPush, ReadSpec, Refusal, Rejection, RemoteFile,
    RemoteFileState, RemoteHeldPage, RemoteHeldWrite, RemoteIdMap, RemoteMember, RemotePageAttempt,
    RemotePageAttemptResolution, RemotePageReceipt, RemotePageWrite, RemotePageWriteResult,
    RemotePrint, RemoteRevisionMap, RemoteRowTarget, RemoteScheduleMap, RemoteSettlementOutcome,
    RemoteSettlementWrite, RemoteSettlementWriteResult, RemoteVerdicts, ResultEntry, ResultParts,
    ResultRow, ResultSince, RetainedRevision, RowChangeOp, RowHead, RowKey, RunCall, RunChange,
    RunEffects, RunFinish, RunFinished, RunMerged, RunPush, RunPushed, RunRoom, RunRow, RunStart,
    RunStarted, RunWrite, RunWritten, SCHEDULED_JOB_RETENTION_MS, ScheduledFunctionKind,
    ScheduledJob, ScheduledState, SealedImage, SearchHit, SearchRanked, SearchRow, SearchSpec,
    ServedFile, SettledRows, StoreContract, StoreSchema, TableDef, TablePlacement, Unreturned,
    UploadClaim, UploadClaims, UploadLeaseWrite, UploadPlace, UploadReceipt, VectorHit,
    VectorIndexDef, VectorSpec, Walk, WriteBatch, Writes,
};
pub use value::Value;
