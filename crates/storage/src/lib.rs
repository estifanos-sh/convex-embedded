#[cfg_attr(
    not(feature = "testkit"),
    expect(unreachable_pub, reason = "reachable only as storage::testkit::Cell")
)]
mod cell;
pub mod clock;
mod contract;
mod data;
mod driver;
mod error;
mod field;
mod guarded;
pub mod json;
mod keyspace;
mod kv;
#[cfg(target_arch = "wasm32")]
pub mod opfs;
mod row;
mod sql;
mod store;
mod types;
pub use clock::{wall_ms, wall_ns};
pub use field::SEED_ACTOR_ID;
pub use merge::Refusal;
#[cfg(feature = "testkit")]
#[doc(hidden)]
pub use store::testkit;
pub const WAL_CHECKPOINT_FRAMES: u64 = 2_048;
pub use contract::{
    CURRENT_MOBILE_BRIDGE_CONTRACT_ID, CURRENT_STORAGE_BINDING_CONTRACT_ID,
    CURRENT_WIRE_CONTRACT_ID, WIRE_BLOB_CHUNK_BYTES, WIRE_CHECKPOINT_MAX_BYTES, WIRE_ENDPOINT_PULL,
    WIRE_ENDPOINT_PUSH, WIRE_ENDPOINT_UPLOAD, WIRE_REPLAY_WINDOW_MS,
};
pub use error::StorageError;
pub use field::{
    MergeAuthorExecution, MergeAuthorPlan, MergeFieldAuthorRequest, MergeMaterializedReadRequest,
    MergeMaterializedReadResult, MergeToken, MergeTokenizedChangePage, MergeVisibilityGroup,
};
pub use store::{EmbeddedStore, FieldAt, WalWrite};
pub use types::{
    AuthoritativeApplyResult, AuthoritativeRow, Bound, ColValue, ColumnDef, CommitOptions,
    CommitResult, CountSpec, DeleteIn, DeleteResult, DirtyHeadDebug, Disposition, DocAnswer,
    DocRead, DocWrite, FileMetadata, FileStore, HeldRow, IdMapping, IdMappingContent, IndexDef,
    LocalFieldDef, LocalFieldDelete, LocalFieldWrite, MergeCheckpoint, MergeCheckpointRef,
    MergeEffectCursor, MergeEffectPage, MergeEffectRecord, MergeEffectStatus, MergeFieldDef,
    MergeFieldKind, MergeFieldManifest, MergeMaterialization, MergeObservation, MergeOp,
    MergeOperation, MergeProjectedValue, MergeRemoteWrite, MergeRepositoryIntent,
    MergeRepositoryIntentKind, MergeRestore, MergeWireOp, MigrationCandidate, MigrationStep,
    MutationCall, MutationRecord, MutationStatus, Order, OriginCursor, OriginPage, Page,
    PendingUpload, ReadSpec, Rejection, RemoteIdMapping, RemoteMember, RemoteMergeChange,
    RemoteMergeCheckpoint, RemoteMergeEffect, RemotePageAttempt, RemotePageAttemptResolution,
    RemotePageReceipt, RemotePageWrite, RemotePageWriteResult, RemoteRowTarget,
    RemoteScheduleMapping, RemoteSettlementOutcome, RemoteSettlementWrite,
    RemoteSettlementWriteResult, ResultEntry, RetainedRevision, Row, RowChange, RowChangeOp,
    RowHead, RowKey, ScheduledFunctionKind, ScheduledJob, ScheduledState, StoreContract,
    StoreSchema, TableDef, TablePlacement, UploadLease, UploadLeaseWrite, WriteBatch,
};
pub use value::Value;
