//! Single-tenant, turso-backed plain-document store, kept byte-parity with the TS `storage` layer.
//! Each table is a `doc__<name>` STRICT table keyed by `(identity_key, id)`, holding a float-ms
//! `creation_time_ms`, a `json` `data` blob, and any user-declared extracted columns; secondary
//! indexes are `ix__<table>__<name> (identity_key, <fields...>, creation_time_ms, id)`. A batch
//! commits inside one explicit `BEGIN` transaction and rolls back explicitly on error — there are
//! no version counters or `_meta` table. Creation times come from a monotonic [`clock`] whose
//! high-water mark is recovered on `setup`. `open` tunes the connection to WAL with a busy timeout.
//!
//! Reads are total and paged: [`sql`] compiles every scan shape (widening bounds it cannot
//! represent exactly), rows stream straight off the statement into documents, and pages resume
//! through keyset cursors. Commit and mutation ledger rows are deleted by consumer watermark, and a
//! `__embedded_blobs` table stores binary payloads without any text encoding. Local-first service
//! metadata lives beside those document tables: id mappings, file metadata, pending upload leases,
//! and scheduled jobs are all identity-scoped.

pub mod clock;
pub mod contract;
pub mod field;
mod driver;
pub mod error;
/// The structural oracle: used by the in-flight `debug_assert` (debug builds) and by `testkit`
/// (whole-store checks). Excluded from release builds with the feature off, so it never ships.
#[cfg(any(test, feature = "testkit", debug_assertions))]
mod invariant;
#[cfg(target_arch = "wasm32")]
pub mod opfs;
mod sql;
pub mod store;
pub mod types;

/// Internal test support (oracle + fixtures + fault injection) for this crate's integration tests
/// and the model simulator. `#[doc(hidden)]` and behind the `testkit` feature, so it never enters
/// the shipped binary. Tests run with `--features testkit`.
#[cfg(any(test, feature = "testkit"))]
#[doc(hidden)]
pub mod testkit;

/// Emit one cold-open phase duration to the iOS unified log for on-device boot profiling. Compiled
/// into the iOS build only; a no-op on every other target so tests, wasm, and node stay silent.
#[cfg(target_os = "ios")]
#[inline]
pub(crate) fn log_open_phase(phase: &str, start: std::time::Instant) {
    eprintln!("cem.open {phase}={}us", start.elapsed().as_micros());
}

#[cfg(not(target_os = "ios"))]
#[inline]
pub(crate) fn log_open_phase(_phase: &str, _start: std::time::Instant) {}

pub use contract::{
    CURRENT_MOBILE_BRIDGE_CONTRACT_ID, CURRENT_STORAGE_BINDING_CONTRACT_ID,
    CURRENT_WIRE_CONTRACT_ID, WIRE_BLOB_CHUNK_BYTES, WIRE_CHECKPOINT_MAX_BYTES, WIRE_ENDPOINT_PULL,
    WIRE_ENDPOINT_PUSH, WIRE_ENDPOINT_UPLOAD,
};
pub use field::{
    MergeAuthorExecution, MergeAuthorPlan, MergeAuthorValue, MergeChangeAddress, MergeChangeData,
    MergeChangeItem, MergeChangeKind, MergeChangeMapEntry, MergeChangeOrigin, MergeChangePage,
    MergeChangeScalar, MergeChangeSequenceEntry, MergeChangeTextRun, MergeChangeTreeEntry,
    MergeChangeValueEntry, MergeContainerKind, MergeCreatedContainer, MergeEncodedGroup,
    MergeFieldAuthorRequest, MergeFieldDraft, MergeGroupRejectionCode, MergeMarkBoundaryAffinity,
    MergeMaterializedReadRequest, MergeMaterializedReadResult, MergePositionAffinity,
    MergePositionKind, MergePositionWrite, MergeReadObjectEntry, MergeReadValue, MergeRecoveryCause,
    MergeRefusal, MergeRefusalPage, MergeRejection, MergeScalarSelector, MergeSequenceInsertion,
    MergeTextInsertion, MergeTextMarkAffinity, MergeToken, MergeTokenizedChangePage, MergeTreeInsertion,
    MergeVisibilityGroup,
};
pub use error::StorageError;

/// WAL length at which a commit reports [`CommitResult::wal_checkpoint_due`]. With 4 KiB pages
/// this is 8 MiB of frames; a document keystroke commit appends roughly 50, so under sustained
/// typing the host checkpoints every few seconds as its own store job instead of inside a commit.
pub const WAL_CHECKPOINT_FRAMES: u64 = 2_048;
pub use sql::{DEFAULT_READ_PAGE, READ_CAP};
pub use store::EmbeddedStore;
pub use types::{
    ArchivedRev, AuthoritativeApplyResult, AuthoritativeChange, AuthoritativeRow, BaseVersion,
    Bound, ColValue, ColumnDef, CommitChanges, CommitMutation, CommitOptions, CommitPush,
    CommitResult, CommitSource, CountSpec, MergeCheckpoint, MergeCheckpointRef, MergeEffect,
    MergeEffectCursor, MergeEffectPage, MergeEffectRecord, MergeEffectStatus, MergeFieldDef,
    MergeFieldKind, MergeFieldManifest, MergeMaterialization, MergeObservation, MergeOp, MergeOperation,
    MergeProjectedValue, MergeReadWitness, MergeRemoteWrite, MergeRepositoryIntent,
    MergeRepositoryIntentKind, MergeRestore, MergeWireOp, DeleteIn, DeleteResult, DirtyHeadDebug,
    DocWrite, FileMetadata, FileStore, IdMapping, IdMappingContent, IndexDef, InsertRef,
    LocalFieldDef, LocalFieldDelete, LocalFieldWrite, MembershipRange, MigrationCandidate,
    MigrationStep, MutationCall, MutationRecord, MutationStatus, Order, OriginCursor, OriginKind,
    OriginPage, OriginRecord, Page, PendingUpload, PushEnvelope, PushOutcome, PushResponse,
    PushVerdict, RangeVersion, ReadBound, ReadEquality, ReadSpec, RejectionCode, RemoteBlob,
    RemoteMergeChange, RemoteMergeCheckpoint, RemoteMergeEffect, RemoteIdMapping, RemoteMember,
    RemotePageWrite, RemotePageWriteResult, RemotePending, RemoteRowTarget, RemoteScheduleMapping,
    RemoteSettlementOutcome, RemoteSettlementWrite, RemoteSettlementWriteResult, ResultEntry,
    RetainedRevision, RevFrontier, RevKey, RevLifecycle, RevState, RevisionCandidate,
    RevisionCheckpoint, RevisionCheckpointOperation, RevisionContent, RowChange, RowChangeOp,
    RowHead, RowKey, RuntimeWireIdentity, ScheduleRef, ScheduledFunctionKind, ScheduledJob,
    ScheduledState, SettledMerge, SettledInsert, SettledRevision, SettledSchedule, SettledUpload,
    StoreContract, StoreSchema, TableDef, TablePlacement, UploadLease, UploadLeaseWrite, UploadRef,
    WriteBatch,
};
pub use types::{ORIGIN_FLAG_DISCARDED, ORIGIN_FLAG_QUARANTINED};
