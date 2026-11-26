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
mod guarded;
pub mod held;
pub mod json;
mod keyspace;
mod objects;
#[cfg(target_arch = "wasm32")]
pub mod opfs;
mod outbox;
pub mod query;
mod store;
mod types;
pub use contract::{
    CURRENT_HOST_BRIDGE_CONTRACT_ID, CURRENT_STORAGE_BINDING_CONTRACT_ID, CURRENT_WIRE_CONTRACT_ID,
    WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH, WIRE_REASON_CHARS, WIRE_RECORD_TAG,
};
#[cfg(feature = "bench")]
pub use driver::{Cuts, Filled, cuts, fenced, filled, withdrawn};
pub use error::{StorageError, panic_message};
#[cfg(feature = "bench")]
pub use fields::Kinds;
pub use fields::{Asked, Cursor, Fed, Follow, Followed, Tail, TailRow, Unshown};
pub use keyspace::book::{Addresses, Member};
#[cfg(feature = "bench")]
pub use keyspace::documents::keyed;
pub use keyspace::keyrings::{
    KeyringDeleted, KeyringEntry, KeyringMember, KeyringOwed, KeyringPin, KeyringProposed,
    KeyringRecipient, KeyringSender, KeyringUnsent, KeyringWrap, KeyringsHeld,
};
pub use keyspace::schedules::SCHEDULED_FUNCTIONS;
pub use keyspace::session::{Chain, Prior, Rank, Signature};
/// Bytes one bounded step of store work moves, which a reader of many rows pages its reads by:
/// what one maintenance step of the engine does.
pub use lsm::STEP;
pub use objects::{Document, Objects};
#[cfg(feature = "bench")]
pub use outbox::{
    Appends, COPY, Extents, FRAMES, Grown, RESERVE, Rebound, Relaid, Reupgraded, Rotted, Rotted7,
    Sealed, Typed, Unjoined, Unlaid, Unopened, Unread7, Upgraded, appended, compacted, early,
    extents, grown, guessed, misbound, misjoined, misread, missed, mixed, moved, rebased, rebound,
    refused, rejoined, rekept, relaid, reopened, resynced, reupgraded, rewritten, rotted, rotted7,
    sealed, torn, typed, unemptied, unguarded, unjoined, unkept_moved, unlaid, unmoved, unopened,
    unread_page, unread7, unretired, upgraded, withdrawn_pinned,
};
pub use outbox::{Carried, Restored};
/// docs/spec/storage/outbox.md, Restored
#[cfg(feature = "bench")]
pub static AHEAD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Comparisons a session frame's lookups of its inserts and unsets took, which the bench reads.
#[cfg(feature = "bench")]
pub static COMPARED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Session entries the unfiled-rows lookup visited, which the bench reads.
#[cfg(feature = "bench")]
pub static UNFILED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Deletes of a session's unfiled-row entries, which the bench reads.
#[cfg(feature = "bench")]
pub static UNFILED_DELETES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Every file operation the store's files took, by class, which the bench reads.
#[cfg(feature = "bench")]
pub static FILES: lsm::counted::Counts = lsm::counted::Counts::new();
/// The point reads and the writes `work` made, by the keyspace or table each key lies in, for the
/// bench alone: `[reads, writes]` a label.
#[cfg(feature = "bench")]
pub fn touched(
    work: &mut dyn FnMut() -> Result<(), StorageError>,
) -> Result<std::collections::BTreeMap<String, [u64; 2]>, StorageError> {
    lsm::counted::TOUCHED.record();
    let done = work();
    let keys = lsm::counted::TOUCHED.take();
    done?;
    let mut out = std::collections::BTreeMap::<String, [u64; 2]>::new();
    for (touch, key) in keys {
        let slot = usize::from(touch == lsm::counted::Touch::Write);
        out.entry(keyspace::table::label(&key)?).or_default()[slot] += 1;
    }
    Ok(out)
}
#[cfg(feature = "bench")]
pub use store::Ranked;
#[cfg(feature = "bench")]
pub use store::Samples;
pub use store::views::deployment::Epoch;
pub use store::views::fields::Fields;
pub use store::views::file::{CHUNK_ROOM, FileBody};
pub use store::views::outbox::Replayed;
pub use store::walk;
pub use store::{
    Builds, Built, Documents, EmbeddedStore, FieldAt, Given, HeldPlace, Holds, MaintenanceStep,
    Moved, Placed, PlacedHeld, Rejected, SEALED, Target, Written, reference,
};
pub use types::push;
pub use types::{
    AuthoritativeApplyResult, AuthoritativeRow, Bound, Budget, ColValue, ColumnDef, CommitOptions,
    CommitResult, DeleteIn, Digest, DocWrite, DocumentSize, FieldAnswer, FieldWrite, FileMetadata,
    FileStoreInput, Filing, Fingerprint, HeldRow, HeldWritten, Holding, HostedFile, IdMapping,
    IdMappingContent, IndexDef, JobCompletion, Lease, Membership, MergeFieldDef, MergeFieldKind,
    MigrationCandidate, MigrationStep, MutationRecord, MutationStatus, Order, OriginCursor,
    Overlay, OverlayRow, Page, PageLimits, PageTail, PendingDownload, PendingUpload, Plan,
    PlanAnswer, Queued, QueuedPush, ReadSpec, Refusal, Rejection, RemoteFile, RemoteFileState,
    RemoteHeldPage, RemoteHeldWrite, RemoteIdMapping, RemoteMember, RemotePageAttempt,
    RemotePageAttemptResolution, RemotePageReceipt, RemotePageWrite, RemotePageWriteResult,
    RemotePrint, RemoteRevisionMapping, RemoteRowTarget, RemoteScheduleMapping,
    RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult, ResultEntry,
    ResultRow, ResultSince, RetainedRevision, RowChange, RowChangeOp, RowHead, RowKey, RunCall,
    RunChange, RunEffects, RunFinish, RunFinished, RunMerged, RunPush, RunPushed, RunRoom, RunRow,
    RunStart, RunStarted, RunWrite, RunWritten, SCHEDULED_JOB_RETENTION_MS, ScheduledFunctionKind,
    ScheduledJob, ScheduledState, SearchRanked, SearchRow, SearchSpec, SettledRows, StoreContract,
    StoreSchema, TableDef, TablePlacement, UploadClaim, UploadLeaseWrite, UploadPlace,
    UploadReceipt, Walk, WriteBatch,
};
pub use value::Value;
