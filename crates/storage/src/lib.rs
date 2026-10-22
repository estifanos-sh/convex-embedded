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
//! Architecture: `docs/content/architecture/crates/storage/+page.md`.

mod arena;
mod chunks;
pub mod clock;
mod contract;
mod data;
mod driver;
mod error;
mod fields;
mod guarded;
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
    WIRE_ENDPOINT_PAGE, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH, WIRE_INBOX_PAGES, WIRE_PAGE_BATCH,
    WIRE_PAGE_ROWS, WIRE_REASON_CHARS,
};
pub use error::{panic_message, StorageError};
#[cfg(feature = "parity")]
pub use fields::Parity;
pub use fields::{Authored, Disclosed, Fed, Field, Kinds, Pinned, Replica};
/// Bytes one bounded step of store work moves, which a reader of many rows pages its reads by:
/// what one maintenance step of the engine does.
pub use lsm::STEP;
pub use objects::{Document, Objects};
pub use outbox::Carried;
pub use store::remote_doc_id_encode;
pub use store::views::fields::Fields;
pub use store::views::file::{FileBody, CHUNK_ROOM};
pub use store::views::outbox::Replayed;
pub use store::walk;
pub use store::{Check, EmbeddedStore, FieldAt, MaintenanceStep, MaintenanceWake, Samples, Target};
pub use types::push;
pub use types::{
    AuthoritativeApplyResult, AuthoritativeRow, Bound, Budget, ColValue, ColumnDef, CommitOptions,
    CommitResult, DeleteIn, Digest, Disposition, DocWrite, DocumentSize, FieldWrite, FileMetadata,
    FileStoreInput, HeldRow, HostedFile, IdMapping, IdMappingContent, IndexDef, JobCompletion,
    Lease, Membership, MergeFieldDef, MergeFieldKind, MigrationCandidate, MigrationStep,
    MutationCall, MutationRecord, MutationStatus, Order, OriginCursor, OriginPage, Overlay,
    OverlayRow, Page, PageLimits, PendingDownload, PendingUpload, Plan, PlanAnswer, QueuePolicy,
    QueuePolicyState, Queued, QueuedPush, ReadSpec, Refusal, Rejection, RemoteFile,
    RemoteFileState, RemoteHeldPage, RemoteIdMapping, RemoteMember, RemotePageAttempt,
    RemotePageAttemptResolution, RemotePageReceipt, RemotePageWrite, RemotePageWriteResult,
    RemoteRevisionMapping, RemoteRowTarget, RemoteScheduleMapping, RemoteSettlementOutcome,
    RemoteSettlementWrite, RemoteSettlementWriteResult, ResultEntry, ResultField, ResultRow,
    ResultSince, RetainedRevision, Row, RowChange, RowChangeOp, RowHead, RowKey, RunCall,
    RunChange, RunEffects, RunFinish, RunFinished, RunPush, RunRoom, RunRow, RunStart, RunStarted,
    RunWrite, RunWritten, ScheduledFunctionKind, ScheduledJob, ScheduledState, SearchKey,
    SearchRanked, SearchRow, SearchSpec, StoreContract, StoreSchema, TableDef, TablePlacement,
    UploadClaim, UploadLeaseWrite, UploadPlace, UploadReceipt, Walk, WriteBatch,
    SCHEDULED_JOB_RETENTION_MS,
};
pub use value::Value;
