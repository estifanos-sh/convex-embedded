//! napi bindings exposing the Rust `EmbeddedStore` to the Node package. Convex function
//! execution stays in JavaScript; this binding provides the storage backend. `_creationTime`
//! crosses the boundary as `f64` (its native type); other integers above 2^53 would lose
//! precision.
//!
//! On native targets a dedicated storage thread owns all database work: every method posts a
//! job and awaits its result, so `SQLite` I/O never runs on the JS event loop, calls stay FIFO
//! (a commit is visible to the read awaited after it), and the process-global per-path lock can
//! never park the JS thread. On wasm the methods run inline — the OPFS worker is the dedicated
//! thread in that architecture. `clockRead` is the one synchronous method: it touches
//! only the in-memory clock, never the database.

use std::{
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    time::{Duration, Instant},
};

use convex::AuthenticationToken;
#[cfg(target_arch = "wasm32")]
use futures_util::future::{BoxFuture, FutureExt};
#[cfg(target_arch = "wasm32")]
use napi::Status;
use napi::{
    bindgen_prelude::{Promise, Uint8Array},
    threadsafe_function::{ErrorStrategy, ThreadsafeFunction, ThreadsafeFunctionCallMode},
    Env, JsFunction, JsObject,
};
use napi_derive::napi;
#[cfg(not(target_arch = "wasm32"))]
use remote::RemoteClient;
use remote::RemoteStore;
#[cfg(target_arch = "wasm32")]
use remote::{
    host_ingress,
    transport::{ConnectRequest, TransportEvent},
    upload::{RemoteUploadFuture, RemoteUploadReceipt, RemoteUploadRequest, RemoteUploader},
    HostIngress, HostIngressReceiver, RemoteClock, RemoteResult, RemoteTransport,
};
#[cfg(target_arch = "wasm32")]
use remote::{remote_command_channel, RemoteCommands, RemoteDriver, RemoteHandle};
use remote::{
    DeploymentUrl, RemoteAuth, RemoteConfig, RemoteCursor, RemoteError, RemoteScope,
    RemoteSubscription, RemoteTiming,
};
use storage::RemotePageWriteResult;
use storage::{
    Bound, ColValue, ColumnDef, CommitOptions, CommitResult, CountSpec, DeleteIn, DeleteResult,
    DirtyHeadDebug, DocWrite, EmbeddedStore, FileMetadata, FileStore, IdMapping, IdMappingContent,
    IndexDef, LocalFieldDef, LocalFieldDelete, LocalFieldWrite, MergeCheckpoint, MergeEffectCursor,
    MergeEffectPage, MergeEffectRecord, MergeFieldAuthorRequest, MergeFieldDef, MergeFieldKind,
    MergeFieldManifest, MergeMaterialization, MergeMaterializedReadRequest, MergeObservation,
    MergeOp, MergeOperation, MergeProjectedValue, MergeRefusal, MergeRefusalPage, MergeRestore,
    MergeToken, MergeVisibilityGroup, MergeWireOp, MigrationCandidate, MigrationStep, MutationCall,
    MutationRecord, MutationStatus, Order, OriginCursor, OriginPage, Page, PendingUpload, ReadSpec,
    ResultEntry, RowChange, RowHead, RowKey, ScheduledFunctionKind, ScheduledJob, ScheduledState,
    StorageError, StoreSchema, TableDef, TablePlacement, UploadLease, UploadLeaseWrite, WriteBatch,
};

#[napi(js_name = "bindingContractId")]
#[must_use]
pub fn binding_contract_id() -> String {
    storage::CURRENT_STORAGE_BINDING_CONTRACT_ID.to_owned()
}

#[napi(js_name = "contractId")]
#[must_use]
pub fn contract_id() -> String {
    storage::CURRENT_WIRE_CONTRACT_ID.to_owned()
}

/// A user-declared index column. Index columns store an order-preserving key (any value type),
/// so they carry no affinity.
#[napi(object)]
pub struct JsColumn {
    pub name: String,
    pub field: Option<String>,
}

#[napi(object)]
pub struct JsIndex {
    pub name: String,
    pub fields: Vec<String>,
    pub columns: Option<Vec<String>>,
}

#[napi(object)]
pub struct JsTable {
    pub name: String,
    pub placement: String,
    pub columns: Vec<JsColumn>,
    pub merge_fields: Option<Vec<JsMergeField>>,
    pub local_fields: Option<Vec<JsLocalField>>,
    /// The declared `ValidatorJSON` for the table's document. The store never reads it; it is
    /// carried so the schema a candidate reports back is the schema TypeScript declared.
    pub document: Option<serde_json::Value>,
    pub indexes: Vec<JsIndex>,
}

#[napi(object)]
pub struct JsLocalField {
    pub field: String,
    pub validator: Option<serde_json::Value>,
}

#[napi(object)]
pub struct JsMergeField {
    pub field: String,
    pub kind: String,
    pub optional: Option<bool>,
}

#[napi(object)]
pub struct JsSchema {
    pub hash: String,
    pub setup_hash: Option<String>,
    pub tables: Vec<JsTable>,
}

/// An extracted column value, tagged by which field is set. At most one of
/// `text`/`real`/`int`/`bool`/`commitTs` may be present; `undef = true` means the field was absent
/// (Convex `undefined`); all absent means SQL `null`.
#[napi(object)]
pub struct JsColValue {
    pub name: String,
    pub text: Option<String>,
    pub real: Option<f64>,
    pub int: Option<String>,
    pub r#bool: Option<bool>,
    pub undef: Option<bool>,
    pub commit_ts: Option<bool>,
}

/// A tagged scalar value for bounds and cursor keys. At most one of `text`/`real`/`int`/`bool`
/// /`commitTs` may be present; `undef = true` means Convex `undefined`; all absent means `null`.
#[napi(object)]
pub struct JsScalar {
    pub text: Option<String>,
    pub real: Option<f64>,
    pub int: Option<String>,
    pub r#bool: Option<bool>,
    pub undef: Option<bool>,
    pub commit_ts: Option<bool>,
}

#[napi(object)]
pub struct JsBound {
    pub kind: String,
    pub value: Option<JsScalar>,
    pub lower: Option<JsScalar>,
    pub lower_inclusive: Option<bool>,
    pub upper: Option<JsScalar>,
    pub upper_inclusive: Option<bool>,
}

#[napi(object)]
pub struct JsReadSpec {
    pub table: String,
    pub index: Option<String>,
    pub bounds: Option<Vec<JsBound>>,
    pub order: String,
    /// Max rows in this page, `1..=READ_CAP`. Defaults to `DEFAULT_READ_PAGE`.
    pub page_size: Option<u32>,
    /// Opaque continuation token from a prior page of the same plan shape.
    pub cursor: Option<String>,
    /// Alternative to `cursor`: resume strictly after this explicit key tuple, one value per
    /// physical order column (`index columns…, creationTimeMs, id`).
    pub resume_after_key: Option<Vec<JsScalar>>,
    /// merge field paths the caller discloses; absent materialises every declared field.
    pub merge: Option<Vec<String>>,
}

#[napi(object)]
pub struct JsCountSpec {
    pub table: String,
    pub index: Option<String>,
    pub bounds: Option<Vec<JsBound>>,
}

#[napi(object)]
pub struct JsDocWrite {
    pub table: String,
    pub id: String,
    pub data: String,
    pub cols: Vec<JsColValue>,
    pub creation_time: f64,
    pub pending_commit_ts: Option<bool>,
}

#[napi(object)]
pub struct JsDelete {
    pub table: String,
    pub id: String,
}

#[napi(object)]
pub struct JsWriteBatch {
    pub doc_writes: Vec<JsDocWrite>,
    pub deletes: Vec<JsDelete>,
    pub local_field_writes: Option<Vec<JsLocalFieldWrite>>,
    pub local_field_deletes: Option<Vec<JsLocalFieldDelete>>,
    pub merge_ops: Option<Vec<JsMergeOp>>,
    pub merge_restores: Option<Vec<JsMergeRestore>>,
    pub fresh_ids: Option<Vec<JsDelete>>,
    pub data_only_ids: Option<Vec<JsDelete>>,
    pub id_mappings: Option<Vec<JsIdMapping>>,
    pub schedules: Option<Vec<JsScheduledJob>>,
}

#[napi(object)]
pub struct JsLocalFieldWrite {
    pub table: String,
    pub id: String,
    pub field: String,
    pub value_json: String,
    pub pending_commit_ts: Option<bool>,
}

#[napi(object)]
pub struct JsLocalFieldDelete {
    pub table: String,
    pub id: String,
    pub field: String,
}

#[napi(object)]
pub struct JsMergeRestore {
    pub table: String,
    pub id: String,
    pub field: String,
    pub kind: String,
    pub clear: Option<bool>,
    pub bytes: Option<Uint8Array>,
    pub hash: Option<String>,
}

#[napi(object)]
pub struct JsMergeOp {
    pub table: String,
    pub id: String,
    pub field: String,
    pub seed_json: Option<String>,
    pub kind: String,
    pub delta: Option<f64>,
    pub update: Option<Uint8Array>,
    pub value_json: Option<String>,
    pub index: Option<i64>,
    pub delete: Option<i64>,
    pub insert: Option<String>,
}

#[napi(object)]
pub struct JsCommitOptions {
    pub commit_ts: Option<bool>,
    pub source: Option<String>,
    pub mutation_id: Option<String>,
    pub mutation_name: Option<String>,
    pub mutation_args: Option<String>,
    pub mutation_result: Option<String>,
    pub mutation_result_commit_ts: Option<bool>,
    pub push_envelope_json: Option<String>,
    pub push_envelope_now_ms: Option<f64>,
    pub push_after_images_commit_ts: Option<bool>,
    pub mutation_is_fresh: Option<bool>,
    pub include_changes: Option<bool>,
}

#[napi(object)]
pub struct JsCommitResult {
    pub changed_tables: Vec<String>,
    pub changes: Vec<JsRowChange>,
    pub commit_seq: i64,
    /// The store asks the host to run `walWrite` as its next store job.
    pub wal_checkpoint_due: bool,
    /// Decimal signed int64 allocated atomically for a commit that used `db.vars.commitTs`.
    pub commit_ts: Option<String>,
    /// merge-field edits this commit produced (§1/§8-A). `update` is base64 Doc bytes; the client
    /// carries them on the one push (`mergeOps`) — a pure-merge commit forms a `fn:""` push call.
    pub merge_ops: Vec<JsMergeWireOp>,
}

#[napi(object)]
pub struct JsMergeWireOp {
    pub effect_id: String,
    pub actor_id: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: String,
    pub payload: String,
    pub hash: String,
    pub intent_json: String,
}

#[napi(object)]
pub struct JsMergeFieldRef {
    pub table: String,
    pub row_id: String,
    pub field: String,
}

#[napi(object)]
pub struct JsMergeCheckpointRef {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub epoch: i64,
}

#[napi(object)]
pub struct JsMergeEffectRef {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub effect_id: String,
}

#[napi(object)]
pub struct JsMergeEffectCursor {
    pub created_time: i64,
    pub effect_id: String,
    pub cursor: String,
}

#[napi(object)]
pub struct JsMergeEffectPageRead {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub epoch: i64,
    pub cursor: Option<JsMergeEffectCursor>,
    pub limit: i64,
}

#[napi(object)]
pub struct JsMergeManifest {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: String,
    pub epoch: i64,
    pub version: i64,
    pub frontier: Uint8Array,
    pub accepted_frontier: Uint8Array,
    pub accepted_cursor: Option<String>,
    pub checkpoint_hash: Option<String>,
    pub checkpoint_through_cursor: Option<String>,
}

#[napi(object)]
pub struct JsMergeCheckpoint {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: String,
    pub epoch: i64,
    pub hash: String,
    pub through_cursor: Option<String>,
    pub created_time: i64,
    pub bytes: Uint8Array,
}

#[napi(object)]
pub struct JsMergeEffect {
    pub effect_id: String,
    pub actor_id: Option<String>,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: String,
    pub epoch: i64,
    pub hash: String,
    pub intent_json: Option<String>,
    pub status: String,
    pub cursor: Option<String>,
    pub created_time: i64,
    pub bytes: Uint8Array,
}

#[napi(object)]
pub struct JsMergeEffectPage {
    pub entries: Vec<JsMergeEffect>,
    pub cursor: Option<JsMergeEffectCursor>,
    pub is_done: bool,
}

#[napi(object)]
pub struct JsMergeRefusalRef {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub id: JsMergeToken,
}

#[napi(object)]
pub struct JsMergeFieldPageRead {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub limit: i64,
    pub cursor: Option<String>,
}

#[napi(object)]
pub struct JsMergeRefusalCause {
    pub code: Option<String>,
    pub message: String,
}

#[napi(object)]
pub struct JsMergeRefusal {
    pub id: JsMergeToken,
    pub code: String,
    pub cause: JsMergeRefusalCause,
}

#[napi(object)]
pub struct JsMergeRefusalPage {
    pub page: Vec<JsMergeRefusal>,
    pub is_done: bool,
    pub continue_cursor: String,
}

#[napi(object)]
pub struct JsMergeChangePage {
    pub page: Vec<serde_json::Value>,
    pub is_done: bool,
    pub continue_cursor: String,
}

#[napi(object)]
pub struct JsMergeMaterialization {
    pub field: String,
    pub kind: String,
    pub bytes: Uint8Array,
    pub hash: String,
}

#[napi(object)]
pub struct JsRowChange {
    pub op: String,
    pub table: String,
    pub id: String,
    pub row: Option<String>,
}

#[napi(object)]
pub struct JsDirtyHeadDebug {
    pub table: String,
    pub id: String,
    pub op: String,
    pub first_commit_seq: i64,
    pub updated_commit_seq: i64,
    pub created_time: i64,
    pub updated_time: i64,
    pub server_document_id: Option<String>,
    pub base_projection_hash: Option<String>,
    pub base_root_id: Option<String>,
    pub base_node_id: Option<String>,
    pub logical_clock: f64,
}

#[napi(object)]
pub struct JsRemoteDocDebug {
    pub table: String,
    pub local_document_id: String,
    pub current_rev_id: String,
    pub server_document_id: String,
    pub projection_hash: String,
    pub current_root_id: Option<String>,
    pub current_node_id: Option<String>,
    pub server_base: Option<String>,
    pub logical_clock: f64,
    pub updated_time: i64,
}

#[napi(object)]
pub struct JsMutationCall {
    pub args: String,
    pub mutation_id: String,
    pub name: String,
}

#[napi(object)]
pub struct JsMutationRecord {
    pub commit_seq: Option<i64>,
    pub error: Option<String>,
    pub mutation_id: String,
    pub result: Option<String>,
    pub status: String,
}

/// One scan page as a single JSON text (see `storage::Page`): one string crossing and one
/// `JSON.parse` per page instead of one per document.
#[napi(object)]
pub struct JsPage {
    pub text: String,
    /// `null` when the scan is exhausted.
    pub cursor: Option<String>,
    /// Sidecar per-row adoption version (`localId -> pull seq`) for §11 D1 read-set capture; empty
    /// for key pages. Absent id => version `0`.
    pub versions: std::collections::HashMap<String, i64>,
    /// JSON object keyed by local row id, then local field name.
    pub local_fields_json: Option<String>,
}

#[napi(object)]
pub struct JsDeleteResult {
    pub commits_deleted: i64,
    pub mutations_deleted: i64,
}

#[napi(object)]
pub struct JsIdMapping {
    pub table: String,
    pub local_id: String,
    pub convex_id: Option<String>,
    pub state: String,
    pub created_time: i64,
    pub updated_time: i64,
}

/// One retained authored-result cache entry crossing the FFI (Cut 7 §3). `skeleton`/`paths` are the
/// stored codec bytes the runtime reconstructs from; the scalar fields carry the rest of the row.
#[napi(object)]
pub struct JsResultEntry {
    pub key: String,
    pub function: String,
    pub args: String,
    pub schema_hash: String,
    pub module_hash: String,
    pub skeleton: Uint8Array,
    pub paths: Uint8Array,
    pub skeleton_hash: String,
    pub clock: f64,
}

#[napi(object)]
pub struct JsFileMetadata {
    pub storage_id: String,
    pub sha256: String,
    pub size: i64,
    pub content_type: Option<String>,
    pub source: Option<String>,
    pub created_time: i64,
    pub updated_time: i64,
}

#[napi(object)]
pub struct JsFileStore {
    pub bytes: Uint8Array,
    pub metadata: JsFileMetadata,
}

#[napi(object)]
pub struct JsPendingUpload {
    pub local_storage_id: String,
    pub sha256: String,
    pub size: i64,
    pub content_type: Option<String>,
    pub state: String,
    pub owner: Option<String>,
    pub lease_until: Option<i64>,
    pub created_time: i64,
    pub updated_time: i64,
}

#[napi(object)]
pub struct JsUploadLeaseWrite {
    pub lease: String,
    pub local_storage_id: Option<String>,
    pub owner: String,
    pub now_ms: i64,
    pub lease_until: Option<i64>,
}

#[napi(object)]
pub struct JsScheduledJob {
    pub job_id: String,
    pub kind: String,
    pub name: String,
    pub args: String,
    pub due_time: i64,
    pub state: String,
    pub lease_until: Option<i64>,
    pub created_time: i64,
    pub updated_time: i64,
}

#[napi(object)]
pub struct JsRemoteStartOptions {
    pub auth: Option<JsFunction>,
    pub convex_client_header: Option<String>,
    pub module_graph_hash: String,
    pub notify: Option<JsFunction>,
    pub operation_timeout_ms: Option<u32>,
    pub contract_id: String,
    pub receive_timeout_ms: Option<u32>,
    pub schema_hash: String,
    pub transport: Option<JsObject>,
    pub url: String,
}

#[napi(object)]
pub struct JsRemoteConnect {
    pub url: String,
}

#[napi(object)]
pub struct JsRemoteSend {
    pub message: String,
}

#[napi(object)]
pub struct JsRemoteSleep {
    pub timeout_ms: u32,
}

#[napi(object)]
pub struct JsRemoteArmWake {
    pub delay_ms: u32,
}

#[napi(object)]
pub struct JsRemoteUpload {
    pub bytes: Uint8Array,
    pub content_type: Option<String>,
    pub local_storage_id: String,
    pub sha256: String,
    pub size: f64,
    pub upload_url: String,
}

#[napi(object)]
pub struct JsRemoteUploadReceipt {
    pub storage_id: String,
}

#[napi(object)]
pub struct JsReroot {
    pub table: String,
    pub id: String,
    pub rev_id: String,
}

/// Bounded, live-only reason a replay was rejected. Never persisted; the durable disposition
/// stays the closed settlement `code`.
#[napi(object)]
pub struct JsRemoteMutationCause {
    /// Convex application error code the failure carried, when it had one.
    pub code: Option<String>,
    pub message: String,
}

#[napi(object)]
pub struct JsRemoteMutationSettlement {
    pub mutation_id: String,
    pub function_name: String,
    pub outcome: String,
    pub code: Option<String>,
    pub cause: Option<JsRemoteMutationCause>,
    pub retained_revisions: Vec<JsReroot>,
    pub hosted_ms: f64,
}

#[napi(object)]
pub struct JsRemotePending {
    pub inflight: u32,
    pub mutations: u32,
    pub scope: u32,
    pub settlements: u32,
    pub uploads: u32,
}

#[napi(object)]
pub struct JsRemoteTick {
    pub connected: Option<bool>,
    pub changed_tables: Vec<String>,
    pub rows_applied: u32,
    pub pull_attempted: u32,
    pub push_accepted: u32,
    pub push_attempted: u32,
    pub received: u32,
    pub reconnected: bool,
    pub pushed: u32,
    pub push_failed: u32,
    pub push_conflicts: u32,
    pub push_rebases: u32,
    pub retained_revisions: Vec<JsReroot>,
    pub settlements: Vec<JsRemoteMutationSettlement>,
    pub sent: u32,
    pub store_jobs: u32,
    pub store_writes: u32,
    pub store_wait_ms: f64,
    pub turn_ms: f64,
    pub push_hosted_ms_max: f64,
    pub receive_ms: f64,
    pub settle_ms: f64,
    pub dispatch_ms: f64,
    pub plan_ms: f64,
    pub page_write_ms: f64,
    pub hosted_wait_ms: f64,
    pub pull_changes_applied: u32,
    pub pull_snapshots: u32,
    pub pull_diagnostics: u32,
    pub pull_error: Option<String>,
    pub push_error: Option<String>,
    pub changed_results: Vec<String>,
    pub pending: Option<JsRemotePending>,
}

#[napi(object)]
pub struct JsRemoteDocPush {
    pub state: String,
    pub tick: JsRemoteTick,
}

/// A job posted to the dedicated storage thread.
#[cfg(not(target_arch = "wasm32"))]
type Job = Box<dyn FnOnce(&EmbeddedStore) + Send>;

struct Inner {
    /// Shared so `clockRead` (clock-only, no I/O) can stay synchronous on the JS thread.
    /// No database call may run through this handle outside the storage thread.
    store: Arc<EmbeddedStore>,
    #[cfg(not(target_arch = "wasm32"))]
    jobs: std::sync::mpsc::Sender<Job>,
    #[cfg(not(target_arch = "wasm32"))]
    remote: Option<RemoteClient>,
    #[cfg(target_arch = "wasm32")]
    remote: Option<WasmRemoteHandle>,
    #[cfg(not(target_arch = "wasm32"))]
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
struct WasmRemoteHandle {
    ingress: Arc<HostIngress>,
    state: Arc<Mutex<WasmRemoteState>>,
}

/// Bounds the browser transport's queued actor frames and bytes before it refuses more.
#[cfg(target_arch = "wasm32")]
const REMOTE_INGRESS_FRAMES: usize = 128;
#[cfg(target_arch = "wasm32")]
const REMOTE_INGRESS_BYTES: usize = 32 * 1024 * 1024;

#[cfg(target_arch = "wasm32")]
type WasmRemoteDriver =
    RemoteDriver<NapiBrowserTransport, WasmRemoteStore, NapiRemoteClock, NapiBrowserUploader>;

#[cfg(target_arch = "wasm32")]
struct WasmRemoteState {
    /// The command stream the resident actor has not claimed yet. `remote_run` takes it once.
    commands: Option<RemoteCommands>,
    /// The driver until `remote_run` claims it; `None` once the actor owns it.
    driver: Option<WasmRemoteDriver>,
    handle: Option<RemoteHandle>,
    notify: Option<ThreadsafeFunction<JsRemoteTick, ErrorStrategy::Fatal>>,
}

#[cfg(target_arch = "wasm32")]
struct WasmStoreJob {
    work: Box<dyn FnOnce(&EmbeddedStore) + Send>,
}

#[cfg(target_arch = "wasm32")]
struct WasmRemoteStore {
    dispatch: ThreadsafeFunction<WasmStoreJob, ErrorStrategy::Fatal>,
    job_count: Arc<AtomicUsize>,
    write_count: Arc<AtomicUsize>,
    wait_ms: Arc<AtomicU64>,
}

#[cfg(target_arch = "wasm32")]
impl WasmRemoteStore {
    fn new(dispatch: ThreadsafeFunction<WasmStoreJob, ErrorStrategy::Fatal>) -> Self {
        Self {
            dispatch,
            job_count: Arc::new(AtomicUsize::new(0)),
            write_count: Arc::new(AtomicUsize::new(0)),
            wait_ms: Arc::new(AtomicU64::new(0)),
        }
    }

    /// The non-generic core of `run` and `queue`. Both post through here so the dispatch,
    /// status-check, and error-formatting code is emitted once instead of once per result type —
    /// the wasm artifact holds dozens of instantiations of each caller.
    #[inline(never)]
    fn post(
        &self,
        mode: ThreadsafeFunctionCallMode,
        work: Box<dyn FnOnce(&EmbeddedStore) + Send>,
    ) -> Result<(), StorageError> {
        let status = self.dispatch.call(WasmStoreJob { work }, mode);
        if status != Status::Ok {
            return Err(StorageError::Unsatisfiable(format!(
                "browser storage lane rejected remote job: {status:?}"
            )));
        }
        self.job_count.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn run<T, F>(&self, work: F) -> Result<T, StorageError>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        let slot = Arc::new(Mutex::new(None));
        let done = Arc::clone(&slot);
        let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
        let started = Instant::now();
        self.post(
            ThreadsafeFunctionCallMode::Blocking,
            Box::new(move |store| {
                *lock(&done) = Some(work(store));
                tx.send(()).ok();
            }),
        )?;
        let received = rx.recv();
        self.wait_ms
            .fetch_add(elapsed_ms(started), Ordering::Relaxed);
        received.map_err(|_| lane_terminated())?;
        let result = lock(&slot).take();
        result.ok_or_else(lane_terminated)?
    }

    fn run_write<T, F>(&self, work: F) -> Result<T, StorageError>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        let write_count = Arc::clone(&self.write_count);
        self.run(move |store| {
            let result = work(store);
            if result.is_ok() {
                write_count.fetch_add(1, Ordering::Relaxed);
            }
            result
        })
    }

    fn queue<T, F>(&self, work: F) -> remote::RemoteStoreFuture<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        let slot = Arc::new(Mutex::new(None));
        let done = Arc::clone(&slot);
        let (tx, rx) = futures_channel::oneshot::channel::<()>();
        if let Err(error) = self.post(
            ThreadsafeFunctionCallMode::NonBlocking,
            Box::new(move |store| {
                *lock(&done) = Some(work(store));
                tx.send(()).ok();
            }),
        ) {
            return Box::pin(std::future::ready(Err(error)));
        }
        Box::pin(async move {
            rx.await.map_err(|_| lane_terminated())?;
            let result = lock(&slot).take();
            result.ok_or_else(lane_terminated)?
        })
    }

    fn queue_write<T, F>(&self, work: F) -> remote::RemoteStoreFuture<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        let write_count = Arc::clone(&self.write_count);
        self.queue(move |store| {
            let result = work(store);
            if result.is_ok() {
                write_count.fetch_add(1, Ordering::Relaxed);
            }
            result
        })
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(target_arch = "wasm32")]
fn lane_terminated() -> StorageError {
    StorageError::Unsatisfiable("browser storage lane terminated".to_owned())
}

#[napi]
pub struct Store {
    inner: Arc<Mutex<Option<Inner>>>,
}

#[napi(object)]
pub struct JsMergeToken {
    pub bytes: Uint8Array,
    pub key: String,
}

#[napi(object)]
pub struct JsMergeVisibilityGroup {
    pub group_id: JsMergeToken,
    pub operation_id: JsMergeToken,
    pub update: Uint8Array,
}

#[napi(object)]
pub struct JsMergeFieldAuthorRequest {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: String,
}

#[napi(object)]
pub struct JsMergeAuthorExecution {
    pub group_id: JsMergeToken,
    pub result: String,
    pub update: Uint8Array,
}

/// The database methods whose two binding surfaces differ only in how the storage job is
/// awaited: the native form posts it to the dedicated storage thread and awaits the result, the
/// wasm form runs it inline on the calling worker. Both are emitted from this one body so a
/// change to a method cannot reach one surface without the other. A method whose two forms
/// differ in anything else — a different transport, a different receiver, a different argument
/// list — stays hand-written in the per-target blocks below.
macro_rules! store_shared_impl {
    (
        cfg: $cfg:meta,
        asyncness: [$($asyncness:tt)*],
        awaiting: [$($awaiting:tt)*],
        capture: [$($capture:tt)*],
    ) => {
        #[$cfg]
        #[napi]
        #[allow(clippy::needless_pass_by_value)]
        impl Store {
            #[napi]
            pub $($asyncness)* fn leader_fence_write(&self) -> napi::Result<String> {
                self.run(storage::EmbeddedStore::leader_fence_write)$($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn setup(&self, schema: JsSchema) -> napi::Result<()> {
                let schema = to_schema(schema)?;
                self.run($($capture)* |store| store.setup(&schema))$($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn migration_prepare(&self, schema: JsSchema) -> napi::Result<String> {
                let schema = to_schema(schema)?;
                self.run($($capture)* |store| {
                    let candidate = store.migration_prepare(&schema)?;
                    migration_candidate_json(&candidate)
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn migration_copy_step(&self, generation: i64) -> napi::Result<String> {
                self.run($($capture)* |store| migration_step_json(store.migration_copy_step(generation)?))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn migration_bind_prepare(&self, schema: JsSchema, generation: i64) -> napi::Result<()> {
                let schema = to_schema(schema)?;
                self.run($($capture)* |store| store.migration_bind_prepare(&schema, generation))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn migration_materialize_step(&self, generation: i64) -> napi::Result<String> {
                self.run($($capture)* |store| migration_step_json(store.migration_materialize_step(generation)?))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn migration_setup_complete(&self, generation: i64) -> napi::Result<()> {
                self.run($($capture)* |store| store.migration_setup_complete(generation))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn origin_page_read(
                &self,
                generation: i64,
                cursor_json: Option<String>,
                page_size: u32,
            ) -> napi::Result<String> {
                let cursor = cursor_json
                    .as_deref()
                    .map(origin_cursor_from_json)
                    .transpose()?;
                self.run($($capture)* |store| {
                    let page = store.origin_page_read(generation, cursor.as_ref(), page_size as usize)?;
                    origin_page_json(&page)
                })
                $($awaiting)*
            }

            #[napi]
            #[allow(clippy::too_many_arguments)]
            pub $($asyncness)* fn migration_record_disposition_write(
                &self,
                generation: i64,
                identity_key: String,
                kind: i64,
                record_key: Uint8Array,
                migration_id: String,
                reason: String,
                discard: bool,
            ) -> napi::Result<()> {
                self.run($($capture)* |store| {
                    store.migration_record_disposition_write(
                        generation,
                        &identity_key,
                        kind,
                        record_key.as_ref(),
                        &migration_id,
                        &reason,
                        discard,
                    )
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn migration_queue_policy_state_read(&self, generation: i64) -> napi::Result<String> {
                self.run($($capture)* |store| store.migration_queue_policy_state_read(generation))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn migration_queue_policy_write(
                &self,
                generation: i64,
                policy_json: String,
            ) -> napi::Result<bool> {
                self.run($($capture)* |store| store.migration_queue_policy_write(generation, &policy_json))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn migration_finalize_prepare(
                &self,
                schema: JsSchema,
                generation: i64,
            ) -> napi::Result<()> {
                let schema = to_schema(schema)?;
                self.run($($capture)* |store| store.migration_finalize_prepare(&schema, generation))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn migration_cutover(&self, schema: JsSchema, generation: i64) -> napi::Result<()> {
                let schema = to_schema(schema)?;
                self.run($($capture)* |store| store.migration_cutover(&schema, generation))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn migration_delete_step(&self, generation: i64) -> napi::Result<String> {
                self.run($($capture)* |store| migration_step_json(store.migration_delete_step(generation)?))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn identity_read(&self) -> napi::Result<String> {
                self.run(|store| {
                    let (identity_key, identity) = store.identity_read()?;
                    serde_json::to_string(&serde_json::json!({
                        "identity": identity
                            .as_deref()
                            .map(serde_json::from_str::<serde_json::Value>)
                            .transpose()
                            .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?
                            .unwrap_or(serde_json::Value::Null),
                        "identityKey": identity_key,
                    }))
                    .map_err(|error| StorageError::Unsatisfiable(error.to_string()))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn identity_write(
                &self,
                identity_key: String,
                identity_json: Option<String>,
            ) -> napi::Result<()> {
                self.run($($capture)* |store| store.identity_write(&identity_key, identity_json.as_deref()))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn mutation_cache_read(
                &self,
                call: JsMutationCall,
            ) -> napi::Result<JsMutationRecord> {
                let call = to_mutation_call(call);
                self.run($($capture)* |store| store.mutation_cache_read(&call).map(js_mutation_record))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn mutation_cache_write(
                &self,
                call: JsMutationCall,
            ) -> napi::Result<JsMutationRecord> {
                let call = to_mutation_call(call);
                self.run($($capture)* |store| store.mutation_cache_write(&call).map(js_mutation_record))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn mutation_fail(&self, mutation_id: String, error: String) -> napi::Result<()> {
                self.run($($capture)* |store| store.mutation_fail(&mutation_id, &error))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn commit(
                &self,
                batch: JsWriteBatch,
                options: Option<JsCommitOptions>,
            ) -> napi::Result<JsCommitResult> {
                let batch = to_write_batch(batch)?;
                let include_changes = commit_include_changes(options.as_ref());
                let options = to_commit_options(options)?;
                self.run($($capture)* |store| {
                    store
                        .commit(batch, &options)
                        .map(|result| js_commit_result(result, include_changes))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn doc_read(&self, table: String, id: String, merge: Option<Vec<String>>) -> napi::Result<Option<String>> {
                self.run($($capture)* |store| store.doc_read_fields(&table, &id, merge.as_deref()))$($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn local_fields_read(&self, table: String, id: String) -> napi::Result<String> {
                self.run($($capture)* |store| {
                    serde_json::to_string(&store.local_fields_read(&table, &id)?).map_err(|error| {
                        StorageError::Decode {
                            expected: "device fields JSON",
                            index: 0,
                            got: error.to_string(),
                        }
                    })
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn doc_version_read(&self, table: String, id: String) -> napi::Result<Option<i64>> {
                self.run($($capture)* |store| store.doc_version_read(&table, &id))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn merge_field_has_pending(
                &self,
                field: JsMergeFieldRef,
            ) -> napi::Result<bool> {
                self.run($($capture)* |store| {
                    store.merge_field_has_pending(&field.table, &field.row_id, &field.field)
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn merge_manifest_read(
                &self,
                field: JsMergeFieldRef,
            ) -> napi::Result<Option<JsMergeManifest>> {
                self.run($($capture)* |store| {
                    store
                        .merge_manifest_read(&field.table, &field.row_id, &field.field)
                        .map(|value| value.map(js_merge_manifest))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn merge_checkpoint_read(
                &self,
                field: JsMergeCheckpointRef,
            ) -> napi::Result<Option<JsMergeCheckpoint>> {
                self.run($($capture)* |store| {
                    store
                        .merge_checkpoint_read(&field.table, &field.row_id, &field.field, field.epoch)
                        .map(|value| value.map(js_merge_checkpoint))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn merge_effect_read(
                &self,
                field: JsMergeEffectRef,
            ) -> napi::Result<Option<JsMergeEffect>> {
                self.run($($capture)* |store| {
                    store
                        .merge_effect_read(&field.table, &field.row_id, &field.field, &field.effect_id)
                        .map(|value| value.map(js_merge_effect))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn merge_effect_page_read(
                &self,
                request: JsMergeEffectPageRead,
            ) -> napi::Result<JsMergeEffectPage> {
                let limit = usize::try_from(request.limit)
                    .map_err(|_| napi::Error::from_reason("merge effect page limit must be nonnegative"))?;
                let cursor = request.cursor.map(js_merge_effect_cursor_into);
                self.run($($capture)* |store| {
                    store
                        .merge_effect_page_read_after(
                            &request.table,
                            &request.row_id,
                            &request.field,
                            request.epoch,
                            cursor.as_ref(),
                            limit,
                        )
                        .map(js_merge_effect_page)
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn merge_refusal_count(
                &self,
                field: JsMergeFieldRef,
            ) -> napi::Result<i64> {
                self.run($($capture)* |store| {
                    store
                        .merge_refusal_count(&field.table, &field.row_id, &field.field)
                        .and_then(|count| {
                            i64::try_from(count).map_err(|_| {
                                StorageError::Unsatisfiable(
                                    "merge refusal count exceeds JavaScript integer range".into(),
                                )
                            })
                        })
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn merge_refusal_get(
                &self,
                field: JsMergeRefusalRef,
            ) -> napi::Result<Option<JsMergeRefusal>> {
                let id = merge_token(field.id);
                self.run($($capture)* |store| {
                    store
                        .merge_refusal_get(&field.table, &field.row_id, &field.field, &id)
                        .map(|value| value.map(js_merge_refusal))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn merge_refusal_list(
                &self,
                request: JsMergeFieldPageRead,
            ) -> napi::Result<JsMergeRefusalPage> {
                let limit = usize::try_from(request.limit).map_err(|_| {
                    napi::Error::from_reason("merge refusal page limit must be nonnegative")
                })?;
                self.run($($capture)* |store| {
                    store
                        .merge_refusal_page_read(
                            &request.table,
                            &request.row_id,
                            &request.field,
                            limit,
                            request.cursor.as_deref(),
                        )
                        .map(js_merge_refusal_page)
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn merge_refusal_remove(
                &self,
                field: JsMergeRefusalRef,
            ) -> napi::Result<bool> {
                let id = merge_token(field.id);
                self.run($($capture)* |store| {
                    store.merge_refusal_remove(&field.table, &field.row_id, &field.field, &id)
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn merge_change_list(
                &self,
                request: JsMergeFieldPageRead,
            ) -> napi::Result<JsMergeChangePage> {
                let limit = usize::try_from(request.limit).map_err(|_| napi::Error::from_reason("merge change page limit must be nonnegative"))?;
                self.run($($capture)* |store| {
                    store.merge_tokenized_change_page_read(
                        &request.table, &request.row_id, &request.field, limit, request.cursor.as_deref(),
                    ).map(js_merge_change_page)
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn merge_materialize_read(
                &self,
                table: String,
                row_id: String,
                ops: Option<Vec<JsMergeOp>>,
            ) -> napi::Result<Vec<JsMergeMaterialization>> {
                let ops = ops
                    .unwrap_or_default()
                    .into_iter()
                    .map(to_merge_op)
                    .collect::<napi::Result<Vec<_>>>()?;
                self.run($($capture)* |store| store.merge_materialize_read(&table, &row_id, &ops))
                    $($awaiting)*
                    .map(|values| values.into_iter().map(js_merge_materialization).collect())
            }

            #[napi]
            pub $($asyncness)* fn merge_value_read(
                &self,
                table: String,
                row_id: String,
                field: String,
                ops: Option<Vec<JsMergeOp>>,
            ) -> napi::Result<Option<String>> {
                let ops = ops
                    .unwrap_or_default()
                    .into_iter()
                    .map(to_merge_op)
                    .collect::<napi::Result<Vec<_>>>()?;
                self.run($($capture)* |store| store.merge_value_read(&table, &row_id, &field, &ops))
                    $($awaiting)*
                    .and_then(merge_value_json)
            }

            #[napi]
            pub $($asyncness)* fn merge_observation_read(
                &self,
                table: String,
                row_id: String,
                field: String,
            ) -> napi::Result<Option<String>> {
                self.run($($capture)* |store| store.merge_observation_read(&table, &row_id, &field))
                    $($awaiting)*
                    .and_then(merge_observation_json)
            }

            #[napi]
            pub $($asyncness)* fn merge_materialized_read(
                &self,
                table: String,
                row_id: String,
                field: String,
                request_json: String,
            ) -> napi::Result<Option<String>> {
                let request = MergeMaterializedReadRequest::from_json(&request_json).map_err(map_err)?;
                self.run($($capture)* |store| {
                    store
                        .merge_materialized_read(&table, &row_id, &field, request)
                        .map(|result| result.map(storage::MergeMaterializedReadResult::into_json))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn merge_field_visibility_encode(
                &self,
                request: JsMergeFieldAuthorRequest,
                target_group: JsMergeToken,
                visible: bool,
            ) -> napi::Result<JsMergeVisibilityGroup> {
                let request = merge_field_author_request(request)?;
                let target_group = merge_token(target_group);
                self.run($($capture)* |store| {
                    store.merge_field_visibility_encode(request, &target_group, visible)
                })
                $($awaiting)*
                .map(js_merge_visibility_group)
            }

            #[napi]
            pub $($asyncness)* fn merge_field_author_execute(
                &self,
                request: JsMergeFieldAuthorRequest,
                plan: String,
            ) -> napi::Result<JsMergeAuthorExecution> {
                let request = merge_field_author_request(request)?;
                let plan = storage::MergeAuthorPlan::from_json(&plan).map_err(map_err)?;
                self.run($($capture)* |store| store.merge_field_author_execute(request, plan))
                    $($awaiting)*
                    .map(js_merge_author_execution)
            }

            #[napi]
            pub $($asyncness)* fn doc_page_read(&self, spec: JsReadSpec) -> napi::Result<JsPage> {
                let spec = to_read_spec(spec)?;
                self.run($($capture)* |store| store.doc_page_read(&spec).map(js_page))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn key_page_read(&self, spec: JsReadSpec) -> napi::Result<JsPage> {
                let spec = to_read_spec(spec)?;
                self.run($($capture)* |store| store.key_page_read(&spec).map(js_page))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn doc_count_read(&self, spec: JsCountSpec) -> napi::Result<Option<i64>> {
                let spec = to_count_spec(spec)?;
                self.run($($capture)* |store| store.doc_count_read(&spec))$($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn ledger_delete(&self, up_to_seq: i64) -> napi::Result<JsDeleteResult> {
                self.run($($capture)* |store| store.ledger_delete(up_to_seq).map(js_delete_result))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn blob_read(&self, key: String) -> napi::Result<Option<Uint8Array>> {
                let bytes = self.run($($capture)* |store| store.blob_read(&key))$($awaiting)*?;
                Ok(bytes.map(Uint8Array::from))
            }

            #[napi]
            pub $($asyncness)* fn blob_write(&self, key: String, bytes: Uint8Array) -> napi::Result<()> {
                let bytes = bytes.to_vec();
                self.run($($capture)* |store| store.blob_write(&key, bytes))$($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn blob_delete(&self, key: String) -> napi::Result<()> {
                self.run($($capture)* |store| store.blob_delete(&key))$($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn result_read(&self, key: String) -> napi::Result<Option<JsResultEntry>> {
                self.run($($capture)* |store| {
                    store
                        .result_read(&key)
                        .map(|entry| entry.map(js_result_entry))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn result_write(&self, entry: JsResultEntry) -> napi::Result<bool> {
                let entry = to_result_entry(entry);
                self.run($($capture)* |store| store.result_write(&entry))$($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn result_delete(&self, key: String) -> napi::Result<()> {
                self.run($($capture)* |store| store.result_delete(&key))$($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn doc_base_read(&self, table: String, id: String) -> napi::Result<Option<String>> {
                self.run($($capture)* |store| store.remote_doc_read(&table, &id).map(base_row_of))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn id_write(&self, mapping: JsIdMapping) -> napi::Result<()> {
                let mapping = to_id_mapping(mapping)?;
                self.run($($capture)* |store| store.id_write(&mapping))$($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn id_read(
                &self,
                table: String,
                local_id: String,
            ) -> napi::Result<Option<JsIdMapping>> {
                self.run($($capture)* |store| {
                    store
                        .id_read(&table, &local_id)
                        .map(|m| m.map(js_id_mapping))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn id_page_read(&self, table: String) -> napi::Result<Vec<JsIdMapping>> {
                self.run($($capture)* |store| {
                    store
                        .id_page_read(&table)
                        .map(|rows| rows.into_iter().map(js_id_mapping).collect())
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn dirty_heads_debug_read(&self) -> napi::Result<Vec<JsDirtyHeadDebug>> {
                self.run($($capture)* |store| {
                    store
                        .dirty_heads_debug_read()
                        .map(|rows| rows.into_iter().map(js_dirty_head_debug).collect())
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn remote_doc_debug_read(
                &self,
                table: String,
                local_id: String,
            ) -> napi::Result<Option<JsRemoteDocDebug>> {
                self.run($($capture)* |store| {
                    store
                        .remote_doc_read(&table, &local_id)
                        .map(|row| row.map(js_remote_doc_debug))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn remote_cursor_debug_read(
                &self,
                subscription: String,
            ) -> napi::Result<Option<String>> {
                self.run($($capture)* |store| store.remote_cursor_read(&subscription))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn remote_member_debug_read(&self, subscription: String) -> napi::Result<String> {
                self.run($($capture)* |store| {
                    let members = store.remote_member_read(&subscription)?;
                    serde_json::to_string(
                        &members
                            .iter()
                            .map(|member| {
                                serde_json::json!({
                                    "table": member.table,
                                    "serverDocumentId": member.server_document_id,
                                })
                            })
                            .collect::<Vec<_>>(),
                    )
                    .map_err(|error| StorageError::Unsatisfiable(error.to_string()))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn id_delete(&self, table: String, local_id: String) -> napi::Result<()> {
                self.run($($capture)* |store| store.id_delete(&table, &local_id))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn file_meta_write(&self, metadata: JsFileMetadata) -> napi::Result<()> {
                let metadata = to_file_metadata(metadata);
                self.run($($capture)* |store| store.file_meta_write(&metadata))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn file_read(&self, storage_id: String) -> napi::Result<Option<JsFileMetadata>> {
                self.run($($capture)* |store| {
                    store
                        .file_read(&storage_id)
                        .map(|m| m.map(js_file_metadata))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn file_delete(&self, storage_id: String) -> napi::Result<()> {
                self.run($($capture)* |store| store.file_delete(&storage_id))$($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn file_write(&self, input: JsFileStore) -> napi::Result<()> {
                let input = to_file_store(input);
                self.run($($capture)* |store| store.file_write(&input))$($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn upload_write(&self, upload: JsPendingUpload) -> napi::Result<()> {
                let upload = to_pending_upload(upload)?;
                self.run($($capture)* |store| store.upload_write(&upload))$($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn upload_read(&self) -> napi::Result<Vec<JsPendingUpload>> {
                self.run($($capture)* |store| {
                    store
                        .upload_read()
                        .map(|rows| rows.into_iter().map(js_pending_upload).collect())
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn upload_lease_write(
                &self,
                args: JsUploadLeaseWrite,
            ) -> napi::Result<Option<JsPendingUpload>> {
                let args = to_upload_lease_write(args)?;
                self.run($($capture)* |store| {
                    store
                        .upload_lease_write(args)
                        .map(|row| row.map(js_pending_upload))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn upload_complete(
                &self,
                local_storage_id: String,
                owner: String,
                convex_id: String,
                now_ms: i64,
            ) -> napi::Result<bool> {
                self.run($($capture)* |store| store.upload_complete(&local_storage_id, &owner, &convex_id, now_ms))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn upload_delete(&self, local_storage_id: String) -> napi::Result<()> {
                self.run($($capture)* |store| store.upload_delete(&local_storage_id))
                    $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn schedule_write(&self, job: JsScheduledJob) -> napi::Result<()> {
                let job = to_scheduled_job(job)?;
                self.run($($capture)* |store| store.schedule_write(&job))$($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn schedule_read(&self) -> napi::Result<Vec<JsScheduledJob>> {
                self.run($($capture)* |store| {
                    store
                        .schedule_read()
                        .map(|rows| rows.into_iter().map(js_scheduled_job).collect())
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn schedule_wake_read(&self) -> napi::Result<Option<i64>> {
                self.run(storage::EmbeddedStore::schedule_wake_read)$($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn schedule_lease_write(&self, now_ms: i64) -> napi::Result<Option<JsScheduledJob>> {
                self.run($($capture)* |store| {
                    store
                        .schedule_lease_write(now_ms)
                        .map(|row| row.map(js_scheduled_job))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn schedule_complete(
                &self,
                job_id: String,
                now_ms: i64,
            ) -> napi::Result<Option<JsScheduledJob>> {
                self.run($($capture)* |store| {
                    store
                        .schedule_complete(&job_id, now_ms)
                        .map(|row| row.map(js_scheduled_job))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn schedule_fail(
                &self,
                job_id: String,
                now_ms: i64,
            ) -> napi::Result<Option<JsScheduledJob>> {
                self.run($($capture)* |store| {
                    store
                        .schedule_fail(&job_id, now_ms)
                        .map(|row| row.map(js_scheduled_job))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn schedule_cancel(
                &self,
                job_id: String,
                now_ms: i64,
            ) -> napi::Result<Option<JsScheduledJob>> {
                self.run($($capture)* |store| {
                    store
                        .schedule_cancel(&job_id, now_ms)
                        .map(|row| row.map(js_scheduled_job))
                })
                $($awaiting)*
            }

            #[napi]
            pub $($asyncness)* fn clear(&self) -> napi::Result<()> {
                self.run(EmbeddedStore::clear)$($awaiting)*
            }
        }
    };
}

store_shared_impl! {
    cfg: cfg(not(target_arch = "wasm32")),
    asyncness: [async],
    awaiting: [.await],
    capture: [move],
}

store_shared_impl! {
    cfg: cfg(target_arch = "wasm32"),
    asyncness: [],
    awaiting: [],
    capture: [],
}

/// Native surface: every database method is `async` and posts a job to the dedicated storage
/// thread, so `SQLite` I/O never runs on the JS event loop and calls stay FIFO. Only the methods
/// `store_shared_impl!` cannot emit are written here; the rest of the surface comes from it.
#[cfg(not(target_arch = "wasm32"))]
#[napi]
#[allow(clippy::needless_pass_by_value)]
impl Store {
    #[napi]
    pub async fn open(
        path: String,
        selector_key: Option<String>,
        default_identity_key: Option<String>,
    ) -> napi::Result<Store> {
        let selector_key = selector_key.unwrap_or_default();
        let default_identity_key = default_identity_key.unwrap_or_else(|| selector_key.clone());
        let inner = open_inner(path, selector_key, default_identity_key).await?;
        Ok(Store {
            inner: Arc::new(Mutex::new(Some(inner))),
        })
    }

    /// The next monotonic creation time. Synchronous by design: it touches only the in-memory
    /// clock, never the database.
    #[napi]
    pub fn clock_read(&self) -> napi::Result<f64> {
        self.store()?.clock_read().map_err(map_err)
    }

    /// Whether the last commit left the WAL past the store's checkpoint bound. Synchronous: it
    /// reads one in-memory flag, never the database.
    #[napi]
    pub fn wal_checkpoint_due(&self) -> napi::Result<bool> {
        Ok(self.store()?.wal_checkpoint_due())
    }

    #[napi]
    pub async fn migration_unbind(&self) -> napi::Result<()> {
        self.run(storage::EmbeddedStore::migration_unbind).await
    }

    #[napi]
    #[allow(clippy::too_many_arguments)]
    pub fn commit_one_doc_write_encoded(
        &self,
        env: Env,
        table: String,
        id: String,
        data: String,
        encoded_cols: Uint8Array,
        creation_time: f64,
        source: Option<String>,
        mutation_id: Option<String>,
        mutation_name: Option<String>,
        mutation_args: Option<String>,
        mutation_result: Option<String>,
        fresh: Option<bool>,
        data_only: Option<bool>,
        mutation_is_fresh: Option<bool>,
    ) -> napi::Result<JsObject> {
        let encoded_cols = decode_encoded_col_keys(&encoded_cols)?;
        let options = decode_commit_options(
            source.as_deref(),
            mutation_id,
            mutation_name,
            mutation_args,
            mutation_result,
            None,
            None,
            mutation_is_fresh,
            Some(false),
        )?;
        let fresh = fresh.unwrap_or(false);
        let data_only = data_only.unwrap_or(false);
        let jobs = lock(&self.inner)
            .as_ref()
            .map(|inner| inner.jobs.clone())
            .ok_or_else(store_closed)?;
        let (deferred, promise) = env.create_deferred::<i64, _>()?;
        jobs.send(Box::new(move |store| {
            let result = store
                .commit_one_doc_write_encoded(
                    table,
                    id,
                    data,
                    encoded_cols,
                    creation_time,
                    &options,
                    fresh,
                    data_only,
                )
                .map(|commit| commit.commit_seq);
            match result {
                Ok(commit_seq) => deferred.resolve(move |_| Ok(commit_seq)),
                Err(error) => deferred.reject(map_err(error)),
            }
        }))
        .map_err(|_| napi::Error::from_reason("storage thread terminated"))?;
        Ok(promise)
    }

    #[napi]
    pub async fn wal_write(&self) -> napi::Result<()> {
        self.run(storage::EmbeddedStore::wal_write).await
    }

    #[napi]
    pub fn remote_start(&self, mut options: JsRemoteStartOptions) -> napi::Result<()> {
        let notify = options
            .notify
            .take()
            .map(|notify| {
                notify.create_threadsafe_function::<
                    JsRemoteTick,
                    JsRemoteTick,
                    _,
                    ErrorStrategy::Fatal,
                >(0, |ctx| Ok(vec![ctx.value]))
            })
            .transpose()?;
        let config = remote_config(options)?;
        let mut inner = lock(&self.inner);
        let inner = inner.as_mut().ok_or_else(store_closed)?;
        if inner.remote.is_some() {
            return Err(napi::Error::from_reason("remote client is already started"));
        }
        let remote = RemoteClient::open_with_store(
            config,
            Box::new(NativeRemoteStore {
                jobs: inner.jobs.clone(),
                job_count: Arc::new(AtomicUsize::new(0)),
                write_count: Arc::new(AtomicUsize::new(0)),
                wait_ms: Arc::new(AtomicU64::new(0)),
            }),
        )
        .map_err(map_remote_err)?;
        napi::bindgen_prelude::within_runtime_if_available(|| {
            if let Some(notify) = notify {
                remote.start_with_observer(move |tick| {
                    notify.call(
                        js_remote_tick(tick),
                        ThreadsafeFunctionCallMode::NonBlocking,
                    );
                })
            } else {
                remote.start()
            }
        })
        .map_err(map_remote_err)?;
        inner.remote = Some(remote);
        Ok(())
    }

    #[napi]
    pub async fn remote_close(&self) -> napi::Result<()> {
        let remote = lock(&self.inner)
            .as_mut()
            .and_then(|inner| inner.remote.take());
        if let Some(remote) = remote {
            remote.close().await.map_err(map_remote_err)?;
        }
        Ok(())
    }

    #[napi]
    pub async fn remote_pull(&self, _local_progress: bool) -> napi::Result<JsRemoteTick> {
        let remote = lock(&self.inner)
            .as_ref()
            .and_then(|inner| inner.remote.clone())
            .ok_or_else(|| napi::Error::from_reason("remote client is not started"))?;
        remote
            .pull()
            .await
            .map(js_remote_tick)
            .map_err(map_remote_err)
    }

    #[napi]
    pub async fn remote_identity(&self) -> napi::Result<String> {
        let remote = self.remote_client()?;
        remote.identity().await.map_err(map_remote_err)
    }

    #[napi]
    pub async fn remote_doc_push(&self) -> napi::Result<JsRemoteDocPush> {
        let remote = lock(&self.inner)
            .as_ref()
            .and_then(|inner| inner.remote.clone())
            .ok_or_else(|| napi::Error::from_reason("remote client is not started"))?;
        remote
            .doc_push()
            .await
            .map(js_remote_doc_push)
            .map_err(map_remote_err)
    }

    #[napi]
    pub async fn remote_scope_write(&self, scope_json: String) -> napi::Result<()> {
        let scope = parse_remote_scope(&scope_json)?;
        let remote = self.remote_client()?;
        remote.scope_write(scope).await.map_err(map_remote_err)
    }

    /// Close the store. Jobs already posted drain first, then the storage thread is joined.
    #[napi]
    #[allow(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "async keeps close() a Promise like every other method, and the body runs (and \
                  joins the storage thread) on the async runtime rather than the JS thread"
    )]
    pub async fn close(&self) -> napi::Result<()> {
        let inner = { lock(&self.inner).take() };
        if let Some(inner) = inner {
            let mut inner = inner;
            let remote_result = if let Some(remote) = inner.remote.take() {
                remote.close().await.map_err(map_remote_err)
            } else {
                Ok(())
            };
            let Inner {
                store,
                jobs,
                thread,
                remote: _,
            } = inner;
            drop(jobs);
            drop(store);
            if let Some(thread) = thread {
                thread.join().ok();
            }
            remote_result?;
        }
        Ok(())
    }
}

/// Wasm surface: the OPFS runtime worker that instantiated the module is the dedicated storage
/// thread — its sync-access handles are unreachable from napi's async-work child threads, so
/// every method is synchronous and runs inline on the calling worker. The TS adapter awaits
/// plain values the same as Promises. Only the methods `store_shared_impl!` cannot emit are
/// written here; the rest of the surface comes from it.
#[cfg(target_arch = "wasm32")]
#[napi]
#[allow(clippy::needless_pass_by_value)]
impl Store {
    #[napi]
    pub fn open(
        path: String,
        selector_key: Option<String>,
        default_identity_key: Option<String>,
    ) -> napi::Result<Store> {
        let selector_key = selector_key.unwrap_or_default();
        let default_identity_key = default_identity_key.unwrap_or_else(|| selector_key.clone());
        let store = EmbeddedStore::open_with_cached_identity_key(
            &path,
            &selector_key,
            &default_identity_key,
        )
        .map_err(map_err)?;
        Ok(Store {
            inner: Arc::new(Mutex::new(Some(Inner {
                store: Arc::new(store),
                remote: None,
            }))),
        })
    }

    /// The next monotonic creation time. It touches only the in-memory clock, never the database.
    #[napi]
    pub fn clock_read(&self) -> napi::Result<f64> {
        self.store()?.clock_read().map_err(map_err)
    }

    /// Whether the last commit left the WAL past the store's checkpoint bound. It reads one
    /// in-memory flag, never the database.
    #[napi]
    pub fn wal_checkpoint_due(&self) -> napi::Result<bool> {
        Ok(self.store()?.wal_checkpoint_due())
    }

    #[napi]
    pub fn migration_unbind(&self) -> napi::Result<()> {
        self.run(|store| store.migration_unbind())
    }

    #[napi]
    pub fn wal_write(&self) -> napi::Result<()> {
        self.run(|store| store.wal_write())
    }

    #[napi]
    #[allow(clippy::too_many_arguments)]
    pub fn commit_one_doc_write_encoded(
        &self,
        table: String,
        id: String,
        data: String,
        encoded_cols: Uint8Array,
        creation_time: f64,
        source: Option<String>,
        mutation_id: Option<String>,
        mutation_name: Option<String>,
        mutation_args: Option<String>,
        mutation_result: Option<String>,
        fresh: Option<bool>,
        data_only: Option<bool>,
        mutation_is_fresh: Option<bool>,
    ) -> napi::Result<i64> {
        let encoded_cols = decode_encoded_col_keys(&encoded_cols)?;
        let options = decode_commit_options(
            source.as_deref(),
            mutation_id,
            mutation_name,
            mutation_args,
            mutation_result,
            None,
            None,
            mutation_is_fresh,
            Some(false),
        )?;
        self.run(|store| {
            store
                .commit_one_doc_write_encoded(
                    table,
                    id,
                    data,
                    encoded_cols,
                    creation_time,
                    &options,
                    fresh.unwrap_or(false),
                    data_only.unwrap_or(false),
                )
                .map(|result| result.commit_seq)
        })
    }

    #[napi]
    pub fn remote_start(&self, _env: Env, mut options: JsRemoteStartOptions) -> napi::Result<()> {
        let transport = options.transport.take().ok_or_else(|| {
            napi::Error::from_reason("browser remote requires an internal transport")
        })?;
        let notify = options
            .notify
            .take()
            .map(|notify| {
                notify.create_threadsafe_function::<
                    JsRemoteTick,
                    JsRemoteTick,
                    _,
                    ErrorStrategy::Fatal,
                >(0, |ctx| Ok(vec![ctx.value]))
            })
            .transpose()?;
        let arm_wake: JsFunction = transport.get_named_property("armWake")?;
        let close: JsFunction = transport.get_named_property("close")?;
        let connect: JsFunction = transport.get_named_property("connect")?;
        let run_store_job: JsFunction = transport.get_named_property("runStoreJob")?;
        let send: JsFunction = transport.get_named_property("send")?;
        let sleep: JsFunction = transport.get_named_property("sleep")?;
        let upload: JsFunction = transport.get_named_property("upload")?;
        let arm_wake = arm_wake.create_threadsafe_function::<
            JsRemoteArmWake,
            JsRemoteArmWake,
            _,
            ErrorStrategy::Fatal,
        >(0, |ctx| Ok(vec![ctx.value]))?;
        let close = close
            .create_threadsafe_function::<(), (), _, ErrorStrategy::Fatal>(0, |_| {
                Ok(Vec::<()>::new())
            })?;
        let connect = connect.create_threadsafe_function::<
            JsRemoteConnect,
            JsRemoteConnect,
            _,
            ErrorStrategy::Fatal,
        >(0, |ctx| Ok(vec![ctx.value]))?;
        let sleep = sleep
            .create_threadsafe_function::<JsRemoteSleep, JsRemoteSleep, _, ErrorStrategy::Fatal>(
                0,
                |ctx| Ok(vec![ctx.value]),
            )?;
        let send = send
            .create_threadsafe_function::<JsRemoteSend, JsRemoteSend, _, ErrorStrategy::Fatal>(
                0,
                |ctx| Ok(vec![ctx.value]),
            )?;
        let upload = upload
            .create_threadsafe_function::<JsRemoteUpload, JsRemoteUpload, _, ErrorStrategy::Fatal>(
                0,
                |ctx| Ok(vec![ctx.value]),
            )?;
        let config = remote_config(options)?;
        let mut inner = lock(&self.inner);
        let inner = inner.as_mut().ok_or_else(store_closed)?;
        if inner.remote.is_some() {
            return Err(napi::Error::from_reason("remote client is already started"));
        }
        let store = inner.store.clone();
        let store_lane = run_store_job
            .create_threadsafe_function::<WasmStoreJob, (), _, ErrorStrategy::Fatal>(
                0,
                move |ctx| {
                    (ctx.value.work)(&store);
                    Ok(Vec::<()>::new())
                },
            )?;
        let (ingress, signals) = host_ingress(REMOTE_INGRESS_FRAMES, REMOTE_INGRESS_BYTES);
        let socket = NapiBrowserTransport::new(arm_wake, close, connect, send, signals, sleep);
        let clock = NapiRemoteClock::new();
        let uploader = NapiBrowserUploader::new(upload);
        let driver = RemoteDriver::open_with_store_and_uploader(
            config,
            WasmRemoteStore::new(store_lane),
            socket,
            clock,
            uploader,
        );
        inner.remote = Some(start_wasm_remote_actor(driver, ingress, notify));
        Ok(())
    }

    /// Run the browser remote driver as a resident actor for the store's lifetime.
    ///
    /// `execute_boxed_future` puts the future on its own thread with a `block_on`, exactly as
    /// napi's wasm codegen does for an `async fn`; this one simply never resolves until the actor
    /// is closed, so the driver stays alive across calls instead of being rebuilt for each one.
    #[napi]
    pub fn remote_run(&self, env: Env) -> napi::Result<JsObject> {
        let remote = self.wasm_remote()?;
        let (driver, commands, notify) = {
            let mut state = lock(&remote.state);
            let Some(commands) = state.commands.take() else {
                return Err(napi::Error::from_reason(
                    "browser remote actor is not resident",
                ));
            };
            let Some(driver) = state.driver.take() else {
                return Err(napi::Error::from_reason(
                    "browser remote actor is already running",
                ));
            };
            (driver, commands, state.notify.take())
        };
        execute_boxed_future(
            env,
            driver
                .run(commands, move |tick| {
                    if let Some(notify) = notify.as_ref() {
                        notify.call(
                            js_remote_tick(tick),
                            ThreadsafeFunctionCallMode::NonBlocking,
                        );
                    }
                })
                .map(|result| result.map_err(map_remote_err))
                .boxed(),
        )
    }

    #[napi]
    pub fn remote_close(&self, env: Env) -> napi::Result<JsObject> {
        let remote = lock(&self.inner)
            .as_mut()
            .and_then(|inner| inner.remote.take());
        execute_boxed_future(
            env,
            async move {
                if let Some(remote) = remote {
                    close_wasm_remote(remote).await.map_err(map_remote_err)?;
                }
                Ok(())
            }
            .boxed(),
        )
    }

    #[napi]
    pub fn remote_pull(&self, env: Env, local_progress: bool) -> napi::Result<JsObject> {
        let handle = self.wasm_handle()?;
        execute_boxed_future(
            env,
            async move {
                handle
                    .pull_ready(local_progress)
                    .await
                    .map(js_remote_tick)
                    .map_err(map_remote_err)
            }
            .boxed(),
        )
    }

    #[napi]
    pub fn remote_identity(&self, env: Env) -> napi::Result<JsObject> {
        let handle = self.wasm_handle()?;
        execute_boxed_future(
            env,
            async move { handle.identity().await.map_err(map_remote_err) }.boxed(),
        )
    }

    #[napi]
    pub fn remote_doc_push(&self, env: Env) -> napi::Result<JsObject> {
        let handle = self.wasm_handle()?;
        execute_boxed_future(
            env,
            async move {
                handle
                    .doc_push()
                    .await
                    .map(js_remote_doc_push)
                    .map_err(map_remote_err)
            }
            .boxed(),
        )
    }

    #[napi]
    pub fn remote_scope_write(&self, scope_json: String) -> napi::Result<()> {
        let scope = parse_remote_scope(&scope_json)?;
        self.wasm_handle()?
            .queue_scope_write(scope)
            .map_err(map_remote_err)
    }

    /// Offers one socket frame to the remote actor, reporting whether the channel took it.
    ///
    /// The host calls this from the worker thread the actor's store jobs run on, so it may never
    /// wait on the actor: ingress into the channel is non-blocking in this direction, and only the
    /// actor ever calls back the other way. `false` is the host's cue to fail its own input.
    #[napi]
    #[must_use]
    pub fn remote_transport_frame(&self, message: String) -> bool {
        self.wasm_ingress()
            .is_none_or(|ingress| ingress.frame(message))
    }

    #[napi]
    pub fn remote_transport_closed(&self, reason: String) {
        if let Some(ingress) = self.wasm_ingress() {
            ingress.closed(reason);
        }
    }

    #[napi]
    pub fn remote_transport_wake(&self) {
        if let Some(ingress) = self.wasm_ingress() {
            ingress.wake();
        }
    }

    #[napi]
    pub fn close(&self, env: Env) -> napi::Result<JsObject> {
        if lock(&self.inner).is_some() {
            let _ = self.run(|store| store.wal_write());
        }
        let inner = lock(&self.inner).take();
        execute_boxed_future(
            env,
            async move {
                if let Some(mut inner) = inner {
                    let close_result = if let Some(remote) = inner.remote.take() {
                        close_wasm_remote(remote).await
                    } else {
                        Ok(())
                    };
                    close_result.map_err(map_remote_err)?;
                }
                Ok(())
            }
            .boxed(),
        )
    }
}

/// One shared `execute_tokio_future` instantiation per result type: every promise-returning wasm
/// method boxes its future through here instead of instantiating the spawn machinery per method.
#[cfg(target_arch = "wasm32")]
fn execute_boxed_future<T>(
    env: Env,
    future: BoxFuture<'static, napi::Result<T>>,
) -> napi::Result<JsObject>
where
    T: napi::bindgen_prelude::ToNapiValue + Send + 'static,
{
    env.execute_tokio_future(future, |_, value| Ok(value))
}

impl Store {
    fn store(&self) -> napi::Result<Arc<EmbeddedStore>> {
        lock(&self.inner)
            .as_ref()
            .map(|inner| inner.store.clone())
            .ok_or_else(store_closed)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn remote_client(&self) -> napi::Result<RemoteClient> {
        lock(&self.inner)
            .as_ref()
            .and_then(|inner| inner.remote.clone())
            .ok_or_else(|| napi::Error::from_reason("remote client is not started"))
    }

    #[cfg(target_arch = "wasm32")]
    fn wasm_remote(&self) -> napi::Result<WasmRemoteHandle> {
        lock(&self.inner)
            .as_ref()
            .and_then(|inner| inner.remote.as_ref().map(WasmRemoteHandle::clone))
            .ok_or_else(|| napi::Error::from_reason("remote client is not started"))
    }

    /// The command end of the resident actor, or the error a not-started remote reports.
    #[cfg(target_arch = "wasm32")]
    fn wasm_handle(&self) -> napi::Result<RemoteHandle> {
        lock(&self.wasm_remote()?.state)
            .handle
            .clone()
            .ok_or_else(|| napi::Error::from_reason("browser remote actor is closed"))
    }

    #[cfg(target_arch = "wasm32")]
    fn wasm_ingress(&self) -> Option<Arc<HostIngress>> {
        lock(&self.inner)
            .as_ref()
            .and_then(|inner| inner.remote.as_ref())
            .map(|remote| Arc::clone(&remote.ingress))
    }

    /// Run database work off the JS thread: post a job to the storage thread and await it.
    #[cfg(not(target_arch = "wasm32"))]
    async fn run<T, F>(&self, work: F) -> napi::Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        let jobs = lock(&self.inner)
            .as_ref()
            .map(|inner| inner.jobs.clone())
            .ok_or_else(store_closed)?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        jobs.send(Box::new(move |store| {
            tx.send(work(store)).ok();
        }))
        .map_err(|_| napi::Error::from_reason("storage thread terminated"))?;
        rx.await
            .map_err(|_| napi::Error::from_reason("storage thread terminated"))?
            .map_err(map_err)
    }

    /// Run database work inline on the OPFS runtime worker.
    #[cfg(target_arch = "wasm32")]
    fn run<T, F>(&self, work: F) -> napi::Result<T>
    where
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError>,
    {
        let store = self.store()?;
        work(&store).map_err(map_err)
    }
}

#[cfg(not(target_arch = "wasm32"))]
async fn open_inner(
    path: String,
    selector_key: String,
    default_identity_key: String,
) -> napi::Result<Inner> {
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let (jobs_tx, jobs_rx) = std::sync::mpsc::channel::<Job>();
    let thread = std::thread::Builder::new()
        .name("convex-embedded-storage".to_owned())
        .spawn(move || {
            let store = match EmbeddedStore::open_with_cached_identity_key(
                &path,
                &selector_key,
                &default_identity_key,
            ) {
                Ok(store) => Arc::new(store),
                Err(error) => {
                    ready_tx.send(Err(error)).ok();
                    return;
                }
            };
            ready_tx.send(Ok(store.clone())).ok();
            while let Ok(job) = jobs_rx.recv() {
                job(&store);
            }
        })
        .map_err(|e| napi::Error::from_reason(format!("failed to spawn storage thread: {e}")))?;
    let store = ready_rx
        .await
        .map_err(|_| napi::Error::from_reason("storage thread terminated during open"))?
        .map_err(map_err)?;
    Ok(Inner {
        store,
        jobs: jobs_tx,
        remote: None,
        thread: Some(thread),
    })
}

fn store_closed() -> napi::Error {
    napi::Error::from_reason("Store is closed")
}

#[cfg(not(target_arch = "wasm32"))]
struct NativeRemoteStore {
    jobs: std::sync::mpsc::Sender<Job>,
    job_count: Arc<AtomicUsize>,
    write_count: Arc<AtomicUsize>,
    wait_ms: Arc<AtomicU64>,
}

#[cfg(not(target_arch = "wasm32"))]
impl NativeRemoteStore {
    fn run<T, F>(&self, work: F) -> Result<T, StorageError>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let started = Instant::now();
        self.jobs
            .send(Box::new(move |store| {
                tx.send(work(store)).ok();
            }))
            .map_err(|_| StorageError::Unsatisfiable("storage thread terminated".to_owned()))?;
        self.job_count.fetch_add(1, Ordering::Relaxed);
        let received = rx.recv();
        self.wait_ms
            .fetch_add(elapsed_ms(started), Ordering::Relaxed);
        received.map_err(|_| StorageError::Unsatisfiable("storage thread terminated".to_owned()))?
    }

    fn run_write<T, F>(&self, work: F) -> Result<T, StorageError>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        let write_count = Arc::clone(&self.write_count);
        self.run(move |store| {
            let result = work(store);
            if result.is_ok() {
                write_count.fetch_add(1, Ordering::Relaxed);
            }
            result
        })
    }

    fn queue<T, F>(&self, work: F) -> remote::RemoteStoreFuture<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let sent = self.jobs.send(Box::new(move |store| {
            tx.send(work(store)).ok();
        }));
        if sent.is_err() {
            return Box::pin(std::future::ready(Err(StorageError::Unsatisfiable(
                "storage thread terminated".to_owned(),
            ))));
        }
        self.job_count.fetch_add(1, Ordering::Relaxed);
        Box::pin(async move {
            rx.await
                .map_err(|_| StorageError::Unsatisfiable("storage thread terminated".to_owned()))?
        })
    }

    fn queue_write<T, F>(&self, work: F) -> remote::RemoteStoreFuture<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        let write_count = Arc::clone(&self.write_count);
        self.queue(move |store| {
            let result = work(store);
            if result.is_ok() {
                write_count.fetch_add(1, Ordering::Relaxed);
            }
            result
        })
    }
}

/// The two lanes differ only in how a job reaches the store — a channel served by the
/// storage thread, a threadsafe function served by the browser lane — so the `RemoteStore`
/// surface is written once against whichever lane the target compiles.
#[cfg(not(target_arch = "wasm32"))]
type NapiRemoteStore = NativeRemoteStore;
#[cfg(target_arch = "wasm32")]
type NapiRemoteStore = WasmRemoteStore;

impl RemoteStore for NapiRemoteStore {
    fn store_job_count(&self) -> usize {
        self.job_count.load(Ordering::Relaxed)
    }

    fn store_write_count(&self) -> usize {
        self.write_count.load(Ordering::Relaxed)
    }

    fn store_wait_ms(&self) -> u64 {
        self.wait_ms.load(Ordering::Relaxed)
    }

    fn identity_write(
        &self,
        identity_key: &str,
        identity_json: Option<&str>,
    ) -> Result<(), StorageError> {
        let identity_key = identity_key.to_owned();
        let identity_json = identity_json.map(str::to_owned);
        self.run_write(move |store| store.identity_write(&identity_key, identity_json.as_deref()))
    }
    fn replica_id(&self) -> Result<[u8; 16], StorageError> {
        self.run(EmbeddedStore::replica_id)
    }
    fn remote_consumed_seq(&self) -> Result<i64, StorageError> {
        self.run(EmbeddedStore::remote_consumed_seq)
    }

    fn upload_has_pending(&self) -> Result<bool, StorageError> {
        self.run(EmbeddedStore::upload_has_pending)
    }

    fn upload_lease_write(
        &self,
        args: UploadLeaseWrite,
    ) -> Result<Option<PendingUpload>, StorageError> {
        self.run_write(move |store| store.upload_lease_write(args))
    }

    fn upload_complete(
        &self,
        local_storage_id: &str,
        owner: &str,
        convex_id: &str,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        let local_storage_id = local_storage_id.to_owned();
        let owner = owner.to_owned();
        let convex_id = convex_id.to_owned();
        self.run_write(move |store| {
            store.upload_complete(&local_storage_id, &owner, &convex_id, now_ms)
        })
    }

    fn blob_read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let key = key.to_owned();
        self.run(move |store| store.blob_read(&key))
    }

    fn blob_write(&self, key: &str, bytes: Vec<u8>) -> Result<(), StorageError> {
        let key = key.to_owned();
        self.run_write(move |store| store.blob_write(&key, bytes))
    }

    fn id_read(&self, table: &str, local_id: &str) -> Result<Option<IdMapping>, StorageError> {
        let table = table.to_owned();
        let local_id = local_id.to_owned();
        self.run(move |store| store.id_read(&table, &local_id))
    }

    fn id_local_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        let table = table.to_owned();
        let server_document_id = server_document_id.to_owned();
        self.run(move |store| store.id_local_read(&table, &server_document_id))
    }

    fn doc_read(&self, table: &str, local_id: &str) -> Result<Option<String>, StorageError> {
        let table = table.to_owned();
        let local_id = local_id.to_owned();
        self.run(move |store| store.doc_read(&table, &local_id))
    }

    fn remote_doc_read(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<storage::RowHead>, StorageError> {
        let table = table.to_owned();
        let local_id = local_id.to_owned();
        self.run(move |store| store.remote_doc_read(&table, &local_id))
    }

    fn remote_projection_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<storage::RowHead>, StorageError> {
        let table = table.to_owned();
        let server_document_id = server_document_id.to_owned();
        self.run(move |store| store.remote_projection_read(&table, &server_document_id))
    }

    fn remote_cursor_read(&self, subscription: &str) -> Result<Option<String>, StorageError> {
        let subscription = subscription.to_owned();
        self.run(move |store| store.remote_cursor_read(&subscription))
    }

    fn remote_progress_has(&self) -> Result<bool, StorageError> {
        self.run(EmbeddedStore::remote_progress_has)
    }

    fn remote_subscription_read(&self) -> Result<Vec<String>, StorageError> {
        self.run(EmbeddedStore::remote_subscription_read)
    }

    fn remote_pending_read(&self) -> Result<storage::RemotePending, StorageError> {
        self.run(EmbeddedStore::remote_pending_read)
    }

    fn remote_push_envelope_read(&self, num_items: usize) -> Result<Vec<String>, StorageError> {
        self.run(move |store| store.remote_push_envelope_read(num_items))
    }

    fn remote_push_replay_write(
        &self,
        mutation_id: &str,
        expected_commit_seq: i64,
        expected_replay_id: &str,
        replay_id: &str,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let mutation_id = mutation_id.to_owned();
        let expected_replay_id = expected_replay_id.to_owned();
        let replay_id = replay_id.to_owned();
        self.run_write(move |store| {
            store.remote_push_replay_write(
                &mutation_id,
                expected_commit_seq,
                &expected_replay_id,
                &replay_id,
                now_ms,
            )
        })
    }

    fn remote_settlement_write(
        &self,
        settlement: &storage::RemoteSettlementWrite,
    ) -> Result<storage::RemoteSettlementWriteResult, StorageError> {
        let settlement = settlement.clone();
        self.run_write(move |store| store.remote_settlement_write(&settlement))
    }

    fn merge_manifest_read(
        &self,
        table: &str,
        id: &str,
        field: &str,
    ) -> Result<Option<storage::MergeFieldManifest>, StorageError> {
        let table = table.to_owned();
        let id = id.to_owned();
        let field = field.to_owned();
        self.run(move |store| store.merge_manifest_read(&table, &id, &field))
    }

    fn merge_materialize_read(
        &self,
        table: &str,
        id: &str,
    ) -> Result<Vec<storage::MergeMaterialization>, StorageError> {
        let table = table.to_owned();
        let id = id.to_owned();
        self.run(move |store| store.merge_materialize_read(&table, &id, &[]))
    }

    fn remote_page_write(
        &self,
        pull: storage::RemotePageWrite,
    ) -> remote::RemoteStoreFuture<RemotePageWriteResult> {
        self.queue_write(move |store| store.remote_page_write(&pull))
    }

    fn remote_subscription_delete_queue(
        &self,
        subscription: String,
        now_ms: i64,
    ) -> remote::RemoteStoreFuture<RemotePageWriteResult> {
        self.queue_write(move |store| store.remote_subscription_delete(&subscription, now_ms))
    }
}

#[cfg(target_arch = "wasm32")]
struct NapiBrowserTransport {
    arm_wake: ThreadsafeFunction<JsRemoteArmWake, ErrorStrategy::Fatal>,
    close: ThreadsafeFunction<(), ErrorStrategy::Fatal>,
    connect: ThreadsafeFunction<JsRemoteConnect, ErrorStrategy::Fatal>,
    send: ThreadsafeFunction<JsRemoteSend, ErrorStrategy::Fatal>,
    signals: HostIngressReceiver,
    sleep: ThreadsafeFunction<JsRemoteSleep, ErrorStrategy::Fatal>,
}

#[cfg(target_arch = "wasm32")]
impl NapiBrowserTransport {
    fn new(
        arm_wake: ThreadsafeFunction<JsRemoteArmWake, ErrorStrategy::Fatal>,
        close: ThreadsafeFunction<(), ErrorStrategy::Fatal>,
        connect: ThreadsafeFunction<JsRemoteConnect, ErrorStrategy::Fatal>,
        send: ThreadsafeFunction<JsRemoteSend, ErrorStrategy::Fatal>,
        signals: HostIngressReceiver,
        sleep: ThreadsafeFunction<JsRemoteSleep, ErrorStrategy::Fatal>,
    ) -> Self {
        Self {
            arm_wake,
            close,
            connect,
            send,
            signals,
            sleep,
        }
    }

    async fn host_sleep(
        sleep: ThreadsafeFunction<JsRemoteSleep, ErrorStrategy::Fatal>,
        timeout_ms: u32,
    ) -> RemoteResult<()> {
        let promise: Promise<()> = sleep
            .call_async(JsRemoteSleep { timeout_ms })
            .await
            .map_err(|e| RemoteError::Transport(e.to_string()))?;
        promise
            .await
            .map_err(|e| RemoteError::Transport(e.to_string()))
    }

    async fn send_message(&self, message: convex_sync_types::ClientMessage) -> RemoteResult<()> {
        let json = serde_json::Value::try_from(message)
            .map_err(|e| RemoteError::Protocol(e.to_string()))?;
        self.call_send(json.to_string()).await
    }

    async fn call_send(&self, message: String) -> RemoteResult<()> {
        let promise: Promise<()> = self
            .send
            .call_async(JsRemoteSend { message })
            .await
            .map_err(|e| RemoteError::Transport(e.to_string()))?;
        promise
            .await
            .map_err(|e| RemoteError::Transport(e.to_string()))
    }
}

#[cfg(target_arch = "wasm32")]
impl RemoteTransport for NapiBrowserTransport {
    type Connect<'a> = BoxFuture<'a, RemoteResult<()>>;
    type SendMessage<'a> = BoxFuture<'a, RemoteResult<()>>;
    type Receive<'a> = BoxFuture<'a, RemoteResult<TransportEvent>>;
    type Close<'a> = BoxFuture<'a, RemoteResult<()>>;

    fn connect(&mut self, request: ConnectRequest) -> Self::Connect<'_> {
        async move {
            let promise: Promise<()> = self
                .connect
                .call_async(JsRemoteConnect {
                    url: request.sync_url.to_string(),
                })
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))?;
            promise
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))?;
            self.signals.reset();
            let connect = convex_sync_types::ClientMessage::Connect {
                session_id: request.session_id,
                connection_count: request.connection_count,
                last_close_reason: request.last_close_reason,
                max_observed_timestamp: request.max_observed_timestamp,
                client_ts: request.client_ts,
            };
            self.send_message(connect).await
        }
        .boxed()
    }

    fn send(&mut self, message: convex_sync_types::ClientMessage) -> Self::SendMessage<'_> {
        async move { self.send_message(message).await }.boxed()
    }

    /// The bounded foreground read: the same ingress channel, given up on once the host reports
    /// that `timeout` has elapsed.
    fn receive(&mut self, timeout: Duration) -> Self::Receive<'_> {
        let timeout_ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        let sleep = Self::host_sleep(self.sleep.clone(), timeout_ms);
        async move {
            if let Some(event) = self.signals.try_next_event() {
                return event;
            }
            let waited = std::pin::pin!(self.signals.next_event());
            match futures_util::future::select(waited, std::pin::pin!(sleep)).await {
                futures_util::future::Either::Left((event, _)) => event,
                futures_util::future::Either::Right((slept, _)) => {
                    slept.map(|()| TransportEvent::Timeout)
                }
            }
        }
        .boxed()
    }

    fn receive_wait(&mut self) -> Self::Receive<'_> {
        async move { self.signals.next_event().await }.boxed()
    }

    fn arm_wake(&mut self, delay: Duration) {
        let delay_ms = u32::try_from(delay.as_millis()).unwrap_or(u32::MAX);
        let _ = self.arm_wake.call(
            JsRemoteArmWake { delay_ms },
            ThreadsafeFunctionCallMode::NonBlocking,
        );
    }

    fn close(&mut self) -> Self::Close<'_> {
        async move {
            self.signals.reset();
            let promise: Promise<()> = self
                .close
                .call_async(())
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))?;
            promise
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))
        }
        .boxed()
    }
}

/// Browser remote uploader bridge. The WASM driver's `drain_uploads` claims a pending upload,
/// resolves an upload URL through the `embedded:upload` mutation, then routes the blob transfer
/// back to the worker host through this callback. The host POSTs the bytes (or, in tests, loops
/// them straight into the local upload path) and returns the hosted storage id.
#[cfg(target_arch = "wasm32")]
struct NapiBrowserUploader {
    upload: ThreadsafeFunction<JsRemoteUpload, ErrorStrategy::Fatal>,
}

#[cfg(target_arch = "wasm32")]
impl NapiBrowserUploader {
    fn new(upload: ThreadsafeFunction<JsRemoteUpload, ErrorStrategy::Fatal>) -> Self {
        Self { upload }
    }
}

#[cfg(target_arch = "wasm32")]
impl RemoteUploader for NapiBrowserUploader {
    fn upload(&mut self, request: RemoteUploadRequest) -> RemoteUploadFuture<'_> {
        async move {
            let args = JsRemoteUpload {
                bytes: Uint8Array::new(request.bytes),
                content_type: request.content_type,
                local_storage_id: request.local_storage_id,
                sha256: request.sha256,
                size: request.size as f64,
                upload_url: request.upload_url,
            };
            let promise: Promise<JsRemoteUploadReceipt> = self
                .upload
                .call_async(args)
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))?;
            let receipt = promise
                .await
                .map_err(|e| RemoteError::Transport(e.to_string()))?;
            Ok(RemoteUploadReceipt {
                storage_id: receipt.storage_id,
            })
        }
        .boxed()
    }
}

#[cfg(target_arch = "wasm32")]
struct NapiRemoteClock {
    origin: Instant,
}

#[cfg(target_arch = "wasm32")]
impl NapiRemoteClock {
    fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl RemoteClock for NapiRemoteClock {
    fn monotonic_ms(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn now_ms(&self) -> RemoteResult<i64> {
        let wall = storage::clock::wall_ms()
            .map_err(|e| RemoteError::Protocol(format!("host wall clock unavailable: {e}")))?;
        if wall.is_finite() && wall >= 0.0 {
            Ok((wall as i64).min(i64::MAX))
        } else {
            Ok(0)
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn start_wasm_remote_actor(
    driver: WasmRemoteDriver,
    ingress: HostIngress,
    notify: Option<ThreadsafeFunction<JsRemoteTick, ErrorStrategy::Fatal>>,
) -> WasmRemoteHandle {
    let (handle, commands) = remote_command_channel();
    WasmRemoteHandle {
        ingress: Arc::new(ingress),
        state: Arc::new(Mutex::new(WasmRemoteState {
            commands: Some(commands),
            driver: Some(driver),
            handle: Some(handle),
            notify,
        })),
    }
}

#[cfg(target_arch = "wasm32")]
async fn close_wasm_remote(remote: WasmRemoteHandle) -> RemoteResult<()> {
    let (handle, driver) = {
        let mut state = lock(&remote.state);
        // A driver still in state is an actor that never claimed it: dropping the command stream
        // retires the handle, and this close owns the driver itself.
        (state.handle.take(), state.driver.take())
    };
    if let Some(mut driver) = driver {
        lock(&remote.state).commands = None;
        return driver.close().await;
    }
    match handle {
        Some(handle) => handle.close().await,
        None => Ok(()),
    }
}

fn remote_config(options: JsRemoteStartOptions) -> napi::Result<RemoteConfig> {
    let deployment_url = DeploymentUrl::parse(&options.url).map_err(map_remote_err)?;
    let mut config = RemoteConfig::new(deployment_url);
    if let Some(header) = options.convex_client_header {
        config.convex_client_header =
            remote::ConvexClientHeader::new(header).map_err(map_remote_err)?;
    }
    if let Some(auth) = options.auth {
        config.auth = remote_auth_fetcher(&auth)?;
    }
    config.runtime = storage::RuntimeWireIdentity {
        schema_hash: options.schema_hash,
        module_graph_hash: options.module_graph_hash,
        contract_id: options.contract_id,
    };
    config.timing = RemoteTiming {
        receive_timeout: options
            .receive_timeout_ms
            .map_or_else(|| RemoteTiming::default().receive_timeout, millis),
        operation_timeout: options
            .operation_timeout_ms
            .map_or_else(|| RemoteTiming::default().operation_timeout, millis),
    };
    Ok(config)
}

fn remote_auth_fetcher(function: &JsFunction) -> napi::Result<RemoteAuth> {
    let tsfn: ThreadsafeFunction<bool, ErrorStrategy::Fatal> = function
        .create_threadsafe_function(0, |ctx| {
            let mut request = ctx.env.create_object()?;
            request.set_named_property("forceRefreshToken", ctx.value)?;
            Ok::<Vec<JsObject>, napi::Error>(vec![request])
        })?;
    Ok(RemoteAuth::Fetcher(Arc::new(Box::new(
        move |force_refresh| {
            let tsfn = tsfn.clone();
            Box::pin(async move {
                let promise: Promise<Option<String>> = tsfn
                    .call_async(force_refresh)
                    .await
                    .map_err(|e| anyhow::anyhow!("auth.fetchToken failed to call: {e}"))?;
                let token = promise
                    .await
                    .map_err(|e| anyhow::anyhow!("auth.fetchToken rejected: {e}"))?;
                Ok(token.map_or(AuthenticationToken::None, AuthenticationToken::User))
            })
        },
    ))))
}

fn millis(value: u32) -> Duration {
    Duration::from_millis(u64::from(value))
}

fn js_remote_tick(tick: remote::RemoteTick) -> JsRemoteTick {
    JsRemoteTick {
        connected: tick.connected,
        changed_tables: tick.changed_tables,
        rows_applied: saturating_u32(tick.rows_applied),
        pull_attempted: saturating_u32(tick.pull_attempted),
        push_accepted: saturating_u32(tick.push_accepted),
        push_attempted: saturating_u32(tick.push_attempted),
        received: saturating_u32(tick.received),
        reconnected: tick.reconnected,
        pushed: saturating_u32(tick.pushed),
        push_failed: saturating_u32(tick.push_failed),
        push_conflicts: saturating_u32(tick.push_conflicts),
        push_rebases: saturating_u32(tick.push_rebases),
        retained_revisions: tick.retained_revisions.into_iter().map(js_reroot).collect(),
        settlements: tick
            .settlements
            .into_iter()
            .map(js_remote_mutation_settlement)
            .collect(),
        sent: saturating_u32(tick.sent),
        store_jobs: saturating_u32(tick.store_jobs),
        store_writes: saturating_u32(tick.store_writes),
        store_wait_ms: js_ms(tick.store_wait_ms),
        turn_ms: js_ms(tick.turn_ms),
        push_hosted_ms_max: js_ms(tick.push_hosted_ms_max),
        receive_ms: js_ms(tick.receive_ms),
        settle_ms: js_ms(tick.settle_ms),
        dispatch_ms: js_ms(tick.dispatch_ms),
        plan_ms: js_ms(tick.plan_ms),
        page_write_ms: js_ms(tick.page_write_ms),
        hosted_wait_ms: js_ms(tick.hosted_wait_ms),
        pull_changes_applied: saturating_u32(tick.pull_changes_applied),
        pull_snapshots: saturating_u32(tick.pull_snapshots),
        pull_diagnostics: saturating_u32(tick.pull_diagnostics),
        pull_error: tick.pull_error,
        push_error: tick.push_error,
        changed_results: tick.changed_results,
        pending: tick.pending.map(|pending| JsRemotePending {
            inflight: saturating_u32(pending.inflight),
            mutations: saturating_u32(pending.mutations),
            scope: saturating_u32(pending.scope),
            settlements: saturating_u32(pending.settlements),
            uploads: saturating_u32(pending.uploads),
        }),
    }
}

fn js_reroot(reroot: storage::RetainedRevision) -> JsReroot {
    JsReroot {
        table: reroot.table,
        id: reroot.local_document_id,
        rev_id: reroot.server_rev_id.unwrap_or(reroot.archived_rev_id),
    }
}

fn js_remote_mutation_settlement(
    settlement: remote::RemoteMutationSettlement,
) -> JsRemoteMutationSettlement {
    let hosted_ms = js_ms(settlement.hosted_ms());
    let (mutation_id, function_name, outcome, cause, retained_revisions) = settlement.into_parts();
    JsRemoteMutationSettlement {
        mutation_id,
        function_name,
        outcome: outcome.as_str().to_owned(),
        code: outcome.code().map(str::to_owned),
        cause: cause.map(|cause| {
            let (code, message) = cause.into_parts();
            JsRemoteMutationCause { code, message }
        }),
        retained_revisions: retained_revisions.into_iter().map(js_reroot).collect(),
        hosted_ms,
    }
}

fn js_remote_doc_push(pushed: remote::driver::RemoteDocPush) -> JsRemoteDocPush {
    JsRemoteDocPush {
        state: match pushed.state {
            remote::driver::RemoteDocPushState::Blocked => "blocked",
            remote::driver::RemoteDocPushState::Settled => "settled",
            remote::driver::RemoteDocPushState::Stale => "stale",
        }
        .to_owned(),
        tick: js_remote_tick(pushed.tick),
    }
}

fn saturating_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// A duration for JavaScript: exact below 49 days, the saturated bound beyond.
fn js_ms(value: u64) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}

/// Integral milliseconds from JavaScript, or the error a fraction or an out-of-range double is.
fn js_integral_ms(value: f64) -> napi::Result<i64> {
    remote::integral(value)
        .ok_or_else(|| napi::Error::from_reason("pushEnvelopeNowMs must be integral milliseconds"))
}

/// The guarded state is an Option swap; a poisoned guard is safe to recover.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn merge_field_kind(kind: &str) -> napi::Result<MergeFieldKind> {
    match kind {
        "count" => Ok(MergeFieldKind::Count),
        "doc" => Ok(MergeFieldKind::Doc),
        "set" => Ok(MergeFieldKind::Set),
        "text" => Ok(MergeFieldKind::Text),
        _ => Err(napi::Error::from_reason("unknown merge field kind")),
    }
}

fn merge_field_author_request(
    request: JsMergeFieldAuthorRequest,
) -> napi::Result<MergeFieldAuthorRequest> {
    Ok(MergeFieldAuthorRequest {
        table: request.table,
        row_id: request.row_id,
        field: request.field,
        kind: merge_field_kind(&request.kind)?,
    })
}

fn merge_token(value: JsMergeToken) -> MergeToken {
    MergeToken {
        bytes: value.bytes.to_vec(),
        key: value.key,
    }
}

fn js_merge_token(value: MergeToken) -> JsMergeToken {
    JsMergeToken {
        bytes: Uint8Array::from(value.bytes),
        key: value.key,
    }
}

fn js_merge_author_execution(value: storage::MergeAuthorExecution) -> JsMergeAuthorExecution {
    JsMergeAuthorExecution {
        group_id: js_merge_token(value.group_id),
        result: value.result.to_string(),
        update: value.update.into(),
    }
}

fn js_merge_visibility_group(group: MergeVisibilityGroup) -> JsMergeVisibilityGroup {
    let group_id = group.group_id.clone();
    let operation_id = group.operation_id.clone();
    JsMergeVisibilityGroup {
        group_id: js_merge_token(group_id),
        operation_id: js_merge_token(operation_id),
        update: group.into_update().into(),
    }
}

fn to_schema(schema: JsSchema) -> napi::Result<StoreSchema> {
    let hash = schema.hash;
    let setup_hash = schema.setup_hash.unwrap_or_default();
    let mut tables = Vec::with_capacity(schema.tables.len());
    for t in schema.tables {
        let mut columns = Vec::with_capacity(t.columns.len());
        for c in t.columns {
            columns.push(ColumnDef {
                name: c.name,
                field: c.field,
            });
        }
        tables.push(TableDef {
            name: t.name,
            placement: match t.placement.as_str() {
                "replicated" => TablePlacement::Replicated,
                "device" => TablePlacement::Device,
                other => {
                    return Err(napi::Error::from_reason(format!(
                        "unknown embedded table placement {other}"
                    )));
                }
            },
            columns,
            merge_fields: t
                .merge_fields
                .unwrap_or_default()
                .into_iter()
                .map(to_merge_field)
                .collect::<napi::Result<Vec<_>>>()?,
            local_fields: t
                .local_fields
                .unwrap_or_default()
                .into_iter()
                .map(|field| LocalFieldDef {
                    field: field.field,
                    validator: field.validator,
                })
                .collect(),
            document: t.document,
            indexes: t
                .indexes
                .into_iter()
                .map(to_index)
                .collect::<napi::Result<Vec<_>>>()?,
        });
    }
    Ok(StoreSchema {
        hash,
        setup_hash,
        tables,
    })
}

fn migration_candidate_json(candidate: &MigrationCandidate) -> Result<String, StorageError> {
    serde_json::to_string(&serde_json::json!({
        "activeGeneration": candidate.active_generation,
        "candidateGeneration": candidate.candidate_generation,
        "cleanupGeneration": candidate.cleanup_generation,
        "sourceSchema": candidate.source_schema,
        "setupComplete": candidate.setup_complete,
        "sourceContractHash": candidate.source_contract_hash,
        "targetContractHash": candidate.target_contract_hash,
        "deletedGenerations": candidate.deleted_generations,
        "required": candidate.required,
        "resumed": candidate.resumed,
    }))
    .map_err(|error| StorageError::Unsatisfiable(error.to_string()))
}

fn migration_step_json(step: MigrationStep) -> Result<String, StorageError> {
    serde_json::to_string(&serde_json::json!({
        "done": step.done,
        "records": step.records,
    }))
    .map_err(|error| StorageError::Unsatisfiable(error.to_string()))
}

fn origin_page_json(page: &OriginPage) -> Result<String, StorageError> {
    serde_json::to_string(&serde_json::json!({
        "records": page.records.iter().map(|record| serde_json::json!({
            "identityKey": record.identity_key,
            "kind": record.kind,
            "recordKey": base64::encode(&record.record_key),
            "flags": record.flags,
            "payload": base64::encode(&record.payload),
            "payloadHash": base64::encode(&record.payload_hash),
        })).collect::<Vec<_>>(),
        "cursor": page.cursor.as_ref().map(|cursor| serde_json::json!({
            "identityKey": cursor.identity_key,
            "kind": cursor.kind,
            "recordKey": base64::encode(&cursor.record_key),
        })),
    }))
    .map_err(|error| StorageError::Unsatisfiable(error.to_string()))
}

fn origin_cursor_from_json(json: &str) -> napi::Result<OriginCursor> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|error| napi::Error::from_reason(error.to_string()))?;
    Ok(OriginCursor {
        identity_key: json_string(&value, "identityKey")?,
        kind: json_i64(&value, "kind")?,
        record_key: base64::decode(json_str(&value, "recordKey")?)
            .map_err(|error| napi::Error::from_reason(error.to_string()))?,
    })
}

fn json_str<'a>(value: &'a serde_json::Value, field: &str) -> napi::Result<&'a str> {
    value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| napi::Error::from_reason(format!("missing string field {field}")))
}

fn json_string(value: &serde_json::Value, field: &str) -> napi::Result<String> {
    json_str(value, field).map(str::to_owned)
}

fn json_i64(value: &serde_json::Value, field: &str) -> napi::Result<i64> {
    value
        .get(field)
        .and_then(serde_json::Value::as_i64)
        .ok_or_else(|| napi::Error::from_reason(format!("missing integer field {field}")))
}

fn to_merge_field(field: JsMergeField) -> napi::Result<MergeFieldDef> {
    let kind = merge_field_kind(&field.kind)?;
    Ok(MergeFieldDef {
        field: field.field,
        kind,
        optional: field.optional.unwrap_or(false),
    })
}

fn to_index(i: JsIndex) -> napi::Result<IndexDef> {
    if let Some(columns) = &i.columns {
        if columns.len() != i.fields.len() {
            return Err(napi::Error::from_reason(format!(
                "index {} has {} fields but {} storage columns",
                i.name,
                i.fields.len(),
                columns.len(),
            )));
        }
    }
    Ok(IndexDef {
        name: i.name,
        fields: i.fields,
        columns: i.columns,
    })
}

fn parse_order(s: &str) -> napi::Result<Order> {
    match s {
        "asc" => Ok(Order::Asc),
        "desc" => Ok(Order::Desc),
        other => Err(napi::Error::from_reason(format!("invalid order: {other}"))),
    }
}

fn to_read_spec(spec: JsReadSpec) -> napi::Result<ReadSpec> {
    Ok(ReadSpec {
        table: spec.table,
        index: spec.index,
        bounds: spec.bounds.map(to_bounds).transpose()?,
        order: parse_order(&spec.order)?,
        page_size: spec.page_size.map(|n| n as usize),
        cursor: spec.cursor,
        resume_after_key: spec
            .resume_after_key
            .map(|values| values.into_iter().map(to_value).collect())
            .transpose()?,
        merge: spec.merge,
    })
}

fn to_count_spec(spec: JsCountSpec) -> napi::Result<CountSpec> {
    Ok(CountSpec {
        table: spec.table,
        index: spec.index,
        bounds: spec.bounds.map(to_bounds).transpose()?,
    })
}

fn to_bounds(bounds: Vec<JsBound>) -> napi::Result<Vec<Bound>> {
    bounds.into_iter().map(to_bound).collect()
}

fn to_bound(bound: JsBound) -> napi::Result<Bound> {
    match bound.kind.as_str() {
        "eq" => Ok(Bound::Eq {
            value: bound
                .value
                .map(to_value)
                .transpose()?
                .unwrap_or(ColValue::Null),
        }),
        "range" => Ok(Bound::Range {
            lower: bound.lower.map(to_value).transpose()?,
            lower_inclusive: bound.lower_inclusive.unwrap_or(false),
            upper: bound.upper.map(to_value).transpose()?,
            upper_inclusive: bound.upper_inclusive.unwrap_or(false),
        }),
        other => Err(napi::Error::from_reason(format!(
            "invalid bound kind: {other}"
        ))),
    }
}

fn to_write_batch(batch: JsWriteBatch) -> napi::Result<WriteBatch> {
    let JsWriteBatch {
        merge_ops,
        merge_restores,
        data_only_ids,
        deletes,
        local_field_writes,
        local_field_deletes,
        fresh_ids,
        id_mappings,
        schedules,
        doc_writes,
    } = batch;

    let commit_ts_doc_writes = doc_writes
        .iter()
        .enumerate()
        .filter_map(|(index, write)| (write.pending_commit_ts == Some(true)).then_some(index))
        .collect();
    let local_field_writes = local_field_writes.unwrap_or_default();
    let commit_ts_local_field_writes = local_field_writes
        .iter()
        .enumerate()
        .filter_map(|(index, write)| (write.pending_commit_ts == Some(true)).then_some(index))
        .collect();

    Ok(WriteBatch {
        doc_writes: doc_writes
            .into_iter()
            .map(to_upsert)
            .collect::<napi::Result<Vec<_>>>()?,
        deletes: deletes
            .into_iter()
            .map(|delete| DeleteIn {
                id: delete.id,
                table: delete.table,
            })
            .collect(),
        local_field_writes: local_field_writes
            .into_iter()
            .map(|write| {
                Ok(LocalFieldWrite {
                    table: write.table,
                    id: write.id,
                    field: write.field,
                    value: serde_json::from_str(&write.value_json).map_err(|error| {
                        napi::Error::from_reason(format!("invalid device field JSON: {error}"))
                    })?,
                })
            })
            .collect::<napi::Result<Vec<_>>>()?,
        local_field_deletes: local_field_deletes
            .unwrap_or_default()
            .into_iter()
            .map(|delete| LocalFieldDelete {
                table: delete.table,
                id: delete.id,
                field: delete.field,
            })
            .collect(),
        merge_ops: merge_ops
            .unwrap_or_default()
            .into_iter()
            .map(to_merge_op)
            .collect::<napi::Result<Vec<_>>>()?,
        merge_restores: merge_restores
            .unwrap_or_default()
            .into_iter()
            .map(to_merge_restore)
            .collect::<napi::Result<Vec<_>>>()?,
        fresh_ids: fresh_ids
            .unwrap_or_default()
            .into_iter()
            .map(|fresh| storage::RowKey {
                table: fresh.table,
                document_id: fresh.id,
            })
            .collect(),
        data_only_ids: data_only_ids
            .unwrap_or_default()
            .into_iter()
            .map(|row| storage::RowKey {
                table: row.table,
                document_id: row.id,
            })
            .collect(),
        id_mappings: id_mappings
            .unwrap_or_default()
            .into_iter()
            .map(to_id_mapping)
            .collect::<napi::Result<Vec<_>>>()?,
        schedules: schedules
            .unwrap_or_default()
            .into_iter()
            .map(to_scheduled_job)
            .collect::<napi::Result<Vec<_>>>()?,
        commit_ts_doc_writes,
        commit_ts_local_field_writes,
    })
}

fn to_merge_op(op: JsMergeOp) -> napi::Result<MergeOp> {
    let operation = match op.kind.as_str() {
        "count.add" => MergeOperation::CountAdd {
            delta: op
                .delta
                .ok_or_else(|| napi::Error::from_reason("count.add merge op missing delta"))?,
        },
        "field.merge" => MergeOperation::FieldMerge {
            update: op
                .update
                .ok_or_else(|| napi::Error::from_reason("field.merge merge op missing update"))?
                .to_vec(),
        },
        "set.add" => MergeOperation::SetAdd {
            value_json: op
                .value_json
                .ok_or_else(|| napi::Error::from_reason("set.add merge op missing valueJson"))?,
        },
        "set.delete" => MergeOperation::SetDelete {
            value_json: op
                .value_json
                .ok_or_else(|| napi::Error::from_reason("set.delete merge op missing valueJson"))?,
        },
        "text.splice" => MergeOperation::TextSplice {
            index: op
                .index
                .ok_or_else(|| napi::Error::from_reason("text.splice merge op missing index"))?,
            delete: op
                .delete
                .ok_or_else(|| napi::Error::from_reason("text.splice merge op missing delete"))?,
            insert: op
                .insert
                .ok_or_else(|| napi::Error::from_reason("text.splice merge op missing insert"))?,
        },
        other => {
            return Err(napi::Error::from_reason(format!(
                "invalid merge op kind: {other}"
            )));
        }
    };
    Ok(MergeOp {
        field: op.field,
        seed: op
            .seed_json
            .map(|seed| serde_json::from_str(&seed))
            .transpose()
            .map_err(|error| {
                napi::Error::from_reason(format!("invalid merge seed JSON: {error}"))
            })?,
        operation,
        row: RowKey {
            document_id: op.id,
            table: op.table,
        },
    })
}

fn to_merge_restore(restore: JsMergeRestore) -> napi::Result<MergeRestore> {
    let kind = MergeFieldKind::parse_wire(&restore.kind).ok_or_else(|| {
        napi::Error::from_reason(format!("invalid merge restore kind: {}", restore.kind))
    })?;
    let clear = restore.clear.unwrap_or(false);
    if clear && (restore.bytes.is_some() || restore.hash.is_some()) {
        return Err(napi::Error::from_reason(
            "cleared merge restore cannot include checkpoint bytes",
        ));
    }
    if !clear && (restore.bytes.is_none() || restore.hash.is_none()) {
        return Err(napi::Error::from_reason(
            "merge restore requires checkpoint bytes and hash",
        ));
    }
    Ok(MergeRestore {
        row: RowKey {
            table: restore.table,
            document_id: restore.id,
        },
        field: restore.field,
        kind,
        clear,
        bytes: restore.bytes.map(|bytes| bytes.to_vec()),
        hash: restore.hash,
    })
}

fn to_commit_options(options: Option<JsCommitOptions>) -> napi::Result<CommitOptions> {
    match options {
        Some(options) => {
            let commit_ts = options.commit_ts.unwrap_or(false);
            let mutation_result_commit_ts = options.mutation_result_commit_ts.unwrap_or(false);
            let push_after_images_commit_ts = options.push_after_images_commit_ts.unwrap_or(false);
            let mut decoded = decode_commit_options(
                options.source.as_deref(),
                options.mutation_id,
                options.mutation_name,
                options.mutation_args,
                options.mutation_result,
                options.push_envelope_json,
                options
                    .push_envelope_now_ms
                    .map(js_integral_ms)
                    .transpose()?,
                options.mutation_is_fresh,
                options.include_changes,
            )?;
            decoded.commit_ts = commit_ts;
            decoded.mutation_result_commit_ts = mutation_result_commit_ts;
            if let Some(push) = &mut decoded.push {
                push.after_images_commit_ts = push_after_images_commit_ts;
            }
            Ok(decoded)
        }
        None => Ok(CommitOptions::default()),
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_commit_options(
    source: Option<&str>,
    mutation_id: Option<String>,
    mutation_name: Option<String>,
    mutation_args: Option<String>,
    mutation_result: Option<String>,
    push_json: Option<String>,
    push_now_ms: Option<i64>,
    mutation_is_fresh: Option<bool>,
    include_changes: Option<bool>,
) -> napi::Result<CommitOptions> {
    CommitOptions::decode(
        source,
        mutation_id,
        mutation_name,
        mutation_args,
        mutation_result,
        push_json,
        push_now_ms,
        mutation_is_fresh.unwrap_or(false),
        include_changes.unwrap_or(true),
    )
    .ok_or_else(|| napi::Error::from_reason("invalid exact commit metadata"))
}

fn commit_include_changes(options: Option<&JsCommitOptions>) -> bool {
    options
        .and_then(|options| options.include_changes)
        .unwrap_or(true)
}

fn to_upsert(u: JsDocWrite) -> napi::Result<DocWrite> {
    Ok(DocWrite {
        table: u.table,
        id: u.id,
        data: u.data,
        cols: u
            .cols
            .into_iter()
            .map(to_col)
            .collect::<napi::Result<Vec<_>>>()?,
        creation_time: u.creation_time,
    })
}

fn to_col(c: JsColValue) -> napi::Result<(String, ColValue)> {
    let name = c.name;
    let value = to_value(JsScalar {
        text: c.text,
        real: c.real,
        int: c.int,
        r#bool: c.r#bool,
        undef: c.undef,
        commit_ts: c.commit_ts,
    })
    .map_err(|e| napi::Error::from_reason(format!("column value {name}: {e}")))?;
    Ok((name, value))
}

fn decode_encoded_col_keys(bytes: &Uint8Array) -> napi::Result<Vec<Vec<u8>>> {
    let bytes = bytes.to_vec();
    if bytes.len() < 4 {
        return Err(napi::Error::from_reason(
            "encoded column key payload missing count",
        ));
    }
    let mut cursor = 0usize;
    let count = read_u32_le(&bytes, &mut cursor, "encoded column key count")? as usize;
    let mut cols = Vec::with_capacity(count);
    for index in 0..count {
        let len = read_u32_le(&bytes, &mut cursor, "encoded column key length")? as usize;
        let end = cursor.checked_add(len).ok_or_else(|| {
            napi::Error::from_reason(format!("encoded column key {index} length overflow"))
        })?;
        let value = bytes.get(cursor..end).ok_or_else(|| {
            napi::Error::from_reason(format!("encoded column key {index} truncated"))
        })?;
        cols.push(value.to_vec());
        cursor = end;
    }
    if cursor != bytes.len() {
        return Err(napi::Error::from_reason(format!(
            "encoded column key payload has {} trailing bytes",
            bytes.len() - cursor
        )));
    }
    Ok(cols)
}

fn read_u32_le(bytes: &[u8], cursor: &mut usize, label: &str) -> napi::Result<u32> {
    let end = cursor
        .checked_add(4)
        .ok_or_else(|| napi::Error::from_reason(format!("{label} overflow")))?;
    let chunk = bytes
        .get(*cursor..end)
        .ok_or_else(|| napi::Error::from_reason(format!("{label} truncated")))?;
    *cursor = end;
    Ok(u32::from_le_bytes(chunk.try_into().map_err(|_| {
        napi::Error::from_reason(format!("{label} truncated"))
    })?))
}

fn to_value(v: JsScalar) -> napi::Result<ColValue> {
    let set = usize::from(v.text.is_some())
        + usize::from(v.real.is_some())
        + usize::from(v.int.is_some())
        + usize::from(v.r#bool.is_some())
        + usize::from(v.commit_ts.is_some());
    if set > 1 || (set == 1 && v.undef == Some(true)) {
        return Err(napi::Error::from_reason("multiple value tags set"));
    }
    if v.undef == Some(true) {
        return Ok(ColValue::Undefined);
    }
    let value = match (v.text, v.real, v.int, v.r#bool, v.commit_ts) {
        (Some(t), None, None, None, None) => ColValue::Text(t),
        (None, Some(r), None, None, None) => ColValue::Real(r),
        (None, None, Some(i), None, None) => ColValue::Integer(
            i.parse()
                .map_err(|_| napi::Error::from_reason(format!("invalid i64 value: {i}")))?,
        ),
        (None, None, None, Some(b), None) => ColValue::Bool(b),
        (None, None, None, None, Some(true)) => ColValue::PendingCommitTs,
        (None, None, None, None, None) => ColValue::Null,
        (None, None, None, None, Some(false)) => {
            return Err(napi::Error::from_reason("commitTs marker must be true"));
        }
        _ => unreachable!("multiple JsColValue tags already rejected"),
    };
    Ok(value)
}

fn to_mutation_call(call: JsMutationCall) -> MutationCall {
    MutationCall {
        args: call.args,
        mutation_id: call.mutation_id,
        name: call.name,
    }
}

fn js_page(page: Page) -> JsPage {
    JsPage {
        text: page.text,
        cursor: page.cursor,
        versions: page.versions.into_iter().collect(),
        local_fields_json: (!page.local_fields.is_empty())
            .then(|| serde_json::to_string(&page.local_fields))
            .transpose()
            .expect("device field values were decoded from JSON"),
    }
}

fn js_commit_result(result: CommitResult, include_changes: bool) -> JsCommitResult {
    JsCommitResult {
        changed_tables: result.changed_tables,
        changes: if include_changes {
            result.changes.into_iter().map(js_row_change).collect()
        } else {
            Vec::new()
        },
        commit_seq: result.commit_seq,
        wal_checkpoint_due: result.wal_checkpoint_due,
        commit_ts: result.commit_ts.map(|timestamp| timestamp.to_string()),
        merge_ops: result.merge_ops.into_iter().map(js_merge_wire_op).collect(),
    }
}

fn js_merge_wire_op(op: MergeWireOp) -> JsMergeWireOp {
    JsMergeWireOp {
        effect_id: op.effect_id,
        actor_id: op.actor_id,
        table: op.table,
        row_id: op.row_id,
        field: op.field,
        kind: op.kind.as_wire().to_owned(),
        payload: base64::encode(&op.payload),
        hash: op.hash,
        intent_json: op.intent.to_string(),
    }
}

fn js_merge_manifest(value: MergeFieldManifest) -> JsMergeManifest {
    JsMergeManifest {
        table: value.table,
        row_id: value.row_id,
        field: value.field,
        kind: value.kind.as_wire().to_owned(),
        epoch: value.epoch,
        version: value.version,
        frontier: value.frontier.into(),
        accepted_frontier: value.accepted_frontier.into(),
        accepted_cursor: value.accepted_cursor,
        checkpoint_hash: value
            .checkpoint
            .as_ref()
            .map(|checkpoint| checkpoint.hash.clone()),
        checkpoint_through_cursor: value
            .checkpoint
            .and_then(|checkpoint| checkpoint.through_cursor),
    }
}

fn js_merge_checkpoint(value: MergeCheckpoint) -> JsMergeCheckpoint {
    JsMergeCheckpoint {
        table: value.table,
        row_id: value.row_id,
        field: value.field,
        kind: value.kind.as_wire().to_owned(),
        epoch: value.epoch,
        hash: value.hash,
        through_cursor: value.through_cursor,
        created_time: value.created_time,
        bytes: value.bytes.into(),
    }
}

fn js_merge_effect(value: MergeEffectRecord) -> JsMergeEffect {
    JsMergeEffect {
        effect_id: value.effect_id,
        actor_id: value.actor_id,
        table: value.table,
        row_id: value.row_id,
        field: value.field,
        kind: value.kind.as_wire().to_owned(),
        epoch: value.epoch,
        hash: value.hash,
        intent_json: value.intent.map(|intent| intent.to_string()),
        status: value.status.as_wire().to_owned(),
        cursor: value.append_cursor,
        created_time: value.created_time,
        bytes: value.payload.into(),
    }
}

fn js_merge_effect_cursor(value: MergeEffectCursor) -> JsMergeEffectCursor {
    JsMergeEffectCursor {
        created_time: value.created_time,
        effect_id: value.effect_id,
        cursor: value.cursor,
    }
}

fn js_merge_effect_cursor_into(value: JsMergeEffectCursor) -> MergeEffectCursor {
    MergeEffectCursor {
        created_time: value.created_time,
        effect_id: value.effect_id,
        cursor: value.cursor,
    }
}

fn js_merge_effect_page(value: MergeEffectPage) -> JsMergeEffectPage {
    JsMergeEffectPage {
        entries: value.entries.into_iter().map(js_merge_effect).collect(),
        cursor: value.cursor.map(js_merge_effect_cursor),
        is_done: value.is_done,
    }
}

fn js_merge_refusal(value: MergeRefusal) -> JsMergeRefusal {
    JsMergeRefusal {
        id: js_merge_token(value.id),
        code: value.code.as_wire().to_owned(),
        cause: JsMergeRefusalCause {
            code: value.cause.code,
            message: value.cause.message,
        },
    }
}

fn js_merge_refusal_page(value: MergeRefusalPage) -> JsMergeRefusalPage {
    JsMergeRefusalPage {
        page: value.page.into_iter().map(js_merge_refusal).collect(),
        is_done: value.is_done,
        continue_cursor: value.continue_cursor,
    }
}

fn js_merge_change_page(value: storage::MergeTokenizedChangePage) -> JsMergeChangePage {
    JsMergeChangePage {
        page: value
            .page
            .into_iter()
            .map(|item| serde_json::to_value(item).expect("tokenized merge change serializes"))
            .collect(),
        is_done: value.is_done,
        continue_cursor: value.continue_cursor,
    }
}

fn js_merge_materialization(value: MergeMaterialization) -> JsMergeMaterialization {
    JsMergeMaterialization {
        field: value.field,
        kind: value.kind.as_wire().to_owned(),
        bytes: value.bytes.into(),
        hash: value.hash,
    }
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the shared native and wasm method body composes storage results with this converter"
)]
fn merge_value_json(value: Option<MergeProjectedValue>) -> napi::Result<Option<String>> {
    Ok(value.map(MergeProjectedValue::into_json))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the shared native and wasm method body composes storage results with this converter"
)]
fn merge_observation_json(value: Option<MergeObservation>) -> napi::Result<Option<String>> {
    Ok(value.map(MergeObservation::into_json))
}

fn js_row_change(change: RowChange) -> JsRowChange {
    JsRowChange {
        op: change.op.as_str().to_owned(),
        table: change.table,
        id: change.id,
        row: change.row,
    }
}

fn js_dirty_head_debug(head: DirtyHeadDebug) -> JsDirtyHeadDebug {
    JsDirtyHeadDebug {
        table: head.row.table,
        id: head.row.document_id,
        op: head.op.as_str().to_owned(),
        first_commit_seq: head.first_commit_seq,
        updated_commit_seq: head.updated_commit_seq,
        created_time: head.created_time,
        updated_time: head.updated_time,
        server_document_id: head.server_document_id,
        base_projection_hash: head.base_projection_hash,
        base_root_id: head.base_root_id,
        base_node_id: head.base_node_id,
        logical_clock: head.logical_clock,
    }
}

fn js_remote_doc_debug(state: RowHead) -> JsRemoteDocDebug {
    JsRemoteDocDebug {
        table: state.table,
        local_document_id: state.local_document_id,
        current_rev_id: state.current_rev_id,
        server_document_id: state.server_document_id,
        projection_hash: state.projection_hash,
        current_root_id: state.current_root_id,
        current_node_id: state.current_node_id,
        server_base: state.server_base,
        logical_clock: state.logical_clock,
        updated_time: state.updated_time,
    }
}

fn js_delete_result(result: DeleteResult) -> JsDeleteResult {
    JsDeleteResult {
        commits_deleted: result.commits_deleted,
        mutations_deleted: result.mutations_deleted,
    }
}

fn js_mutation_record(record: MutationRecord) -> JsMutationRecord {
    JsMutationRecord {
        commit_seq: record.commit_seq,
        error: record.error,
        mutation_id: record.mutation_id,
        result: record.result,
        status: match record.status {
            MutationStatus::Accepted => "accepted",
            MutationStatus::Committed => "committed",
            MutationStatus::Failed => "failed",
        }
        .to_owned(),
    }
}

fn to_id_mapping(mapping: JsIdMapping) -> napi::Result<IdMapping> {
    let content = IdMappingContent::decode(&mapping.state, mapping.convex_id).ok_or_else(|| {
        napi::Error::from_reason(format!(
            "invalid id mapping content for state {}",
            mapping.state
        ))
    })?;
    Ok(IdMapping {
        table: mapping.table,
        local_id: mapping.local_id,
        mapping: content,
        created_time: mapping.created_time,
        updated_time: mapping.updated_time,
    })
}

/// The last accepted authoritative row JSON a projection retains (`server_row`), for reconstructing
/// a locally dirty-deleted referenced row from its base (Cut 7 §4.3).
fn base_row_of(head: Option<RowHead>) -> Option<String> {
    head.and_then(|state| state.server_row)
}

fn js_result_entry(entry: ResultEntry) -> JsResultEntry {
    JsResultEntry {
        key: entry.key,
        function: entry.function,
        args: entry.args,
        schema_hash: entry.schema_hash,
        module_hash: entry.module_hash,
        skeleton: Uint8Array::from(entry.skeleton),
        paths: Uint8Array::from(entry.paths),
        skeleton_hash: entry.skeleton_hash,
        clock: entry.clock,
    }
}

fn to_result_entry(entry: JsResultEntry) -> ResultEntry {
    ResultEntry {
        key: entry.key,
        function: entry.function,
        args: entry.args,
        schema_hash: entry.schema_hash,
        module_hash: entry.module_hash,
        skeleton: entry.skeleton.to_vec(),
        paths: entry.paths.to_vec(),
        skeleton_hash: entry.skeleton_hash,
        clock: entry.clock,
    }
}

fn js_id_mapping(mapping: IdMapping) -> JsIdMapping {
    let convex_id = mapping.convex_id().map(str::to_owned);
    let state = mapping.mapping.as_str().to_owned();
    JsIdMapping {
        table: mapping.table,
        local_id: mapping.local_id,
        convex_id,
        state,
        created_time: mapping.created_time,
        updated_time: mapping.updated_time,
    }
}

fn to_file_metadata(metadata: JsFileMetadata) -> FileMetadata {
    FileMetadata {
        storage_id: metadata.storage_id,
        sha256: metadata.sha256,
        size: metadata.size,
        content_type: metadata.content_type,
        source: metadata.source,
        created_time: metadata.created_time,
        updated_time: metadata.updated_time,
    }
}

fn to_file_store(input: JsFileStore) -> FileStore {
    FileStore {
        bytes: input.bytes.to_vec(),
        metadata: to_file_metadata(input.metadata),
    }
}

fn js_file_metadata(metadata: FileMetadata) -> JsFileMetadata {
    JsFileMetadata {
        storage_id: metadata.storage_id,
        sha256: metadata.sha256,
        size: metadata.size,
        content_type: metadata.content_type,
        source: metadata.source,
        created_time: metadata.created_time,
        updated_time: metadata.updated_time,
    }
}

fn to_pending_upload(upload: JsPendingUpload) -> napi::Result<PendingUpload> {
    let lease =
        UploadLease::decode(&upload.state, upload.owner, upload.lease_until).ok_or_else(|| {
            napi::Error::from_reason(format!("invalid upload lease for state {}", upload.state))
        })?;
    Ok(PendingUpload {
        local_storage_id: upload.local_storage_id,
        sha256: upload.sha256,
        size: upload.size,
        content_type: upload.content_type,
        lease,
        created_time: upload.created_time,
        updated_time: upload.updated_time,
    })
}

fn to_upload_lease_write(args: JsUploadLeaseWrite) -> napi::Result<UploadLeaseWrite> {
    match (args.lease.as_str(), args.local_storage_id, args.lease_until) {
        ("claimed", local_storage_id, Some(lease_until)) => Ok(UploadLeaseWrite::Claimed {
            local_storage_id,
            owner: args.owner,
            now_ms: args.now_ms,
            lease_until,
        }),
        ("pending", Some(local_storage_id), None) => Ok(UploadLeaseWrite::Pending {
            local_storage_id,
            owner: args.owner,
            now_ms: args.now_ms,
        }),
        _ => Err(napi::Error::from_reason(format!(
            "invalid upload lease {} command payload",
            args.lease
        ))),
    }
}

fn js_pending_upload(upload: PendingUpload) -> JsPendingUpload {
    let state = upload.lease.as_str().to_owned();
    let owner = upload.lease.owner().map(str::to_owned);
    let lease_until = upload.lease.lease_until();
    JsPendingUpload {
        local_storage_id: upload.local_storage_id,
        sha256: upload.sha256,
        size: upload.size,
        content_type: upload.content_type,
        state,
        owner,
        lease_until,
        created_time: upload.created_time,
        updated_time: upload.updated_time,
    }
}

fn to_scheduled_job(job: JsScheduledJob) -> napi::Result<ScheduledJob> {
    let state = ScheduledState::decode(&job.state, job.lease_until).ok_or_else(|| {
        napi::Error::from_reason(format!("invalid scheduled job state: {}", job.state))
    })?;
    let kind = to_scheduled_kind(&job.kind)?;
    Ok(ScheduledJob {
        job_id: job.job_id,
        kind,
        name: job.name,
        args: job.args,
        due_time: job.due_time,
        state,
        created_time: job.created_time,
        updated_time: job.updated_time,
    })
}

fn to_scheduled_kind(value: &str) -> napi::Result<ScheduledFunctionKind> {
    ScheduledFunctionKind::parse(value).ok_or_else(|| {
        napi::Error::from_reason(format!("invalid scheduled function kind: {value}"))
    })
}

fn js_scheduled_job(job: ScheduledJob) -> JsScheduledJob {
    let lease_until = job.state.lease_until();
    JsScheduledJob {
        job_id: job.job_id,
        kind: job.kind.as_str().to_owned(),
        name: job.name,
        args: job.args,
        due_time: job.due_time,
        state: job.state.as_str().to_owned(),
        lease_until,
        created_time: job.created_time,
        updated_time: job.updated_time,
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "passed as a fn item to Result::map_err, which hands over the error by value"
)]
fn map_err(e: StorageError) -> napi::Error {
    napi::Error::from_reason(format!("[convex-embedded:{}] {e}", e.code()))
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "passed as a fn item to Result::map_err, which hands over the error by value"
)]
fn map_remote_err(e: RemoteError) -> napi::Error {
    napi::Error::from_reason(e.to_string())
}

/// Decode the exact set of hosted query subscriptions published by the JS runtime.
fn parse_remote_scope(scope_json: &str) -> napi::Result<RemoteScope> {
    let parsed: serde_json::Value = serde_json::from_str(scope_json)
        .map_err(|error| napi::Error::from_reason(format!("scope was not JSON: {error}")))?;
    let serde_json::Value::Object(fields) = parsed else {
        return Err(napi::Error::from_reason("scope must be a JSON object"));
    };
    let Some(serde_json::Value::Array(values)) = fields.get("subscriptions") else {
        return Err(napi::Error::from_reason(
            "scope subscriptions must be an array",
        ));
    };
    let subscriptions = values
        .iter()
        .map(|value| {
            let serde_json::Value::Object(subscription) = value else {
                return Err(napi::Error::from_reason(
                    "scope subscription must be an object",
                ));
            };
            let Some(pull_fn) = subscription.get("fn").and_then(serde_json::Value::as_str) else {
                return Err(napi::Error::from_reason(
                    "scope subscription fn must be a string",
                ));
            };
            let Some(pull_args) = subscription.get("args") else {
                return Err(napi::Error::from_reason(
                    "scope subscription args are required",
                ));
            };
            let cursor = match subscription.get("cursor") {
                None => None,
                Some(serde_json::Value::Object(cursor)) => {
                    let Some(path) = cursor.get("path").and_then(serde_json::Value::as_str) else {
                        return Err(napi::Error::from_reason(
                            "scope subscription cursor path must be a string",
                        ));
                    };
                    let Some(boundary) = cursor.get("boundary") else {
                        return Err(napi::Error::from_reason(
                            "scope subscription cursor boundary is required",
                        ));
                    };
                    Some(RemoteCursor {
                        path: path.to_owned(),
                        boundary: boundary.clone(),
                    })
                }
                Some(_) => {
                    return Err(napi::Error::from_reason(
                        "scope subscription cursor must be an object",
                    ));
                }
            };
            let result_cache_key = match subscription.get("resultCacheKey") {
                Some(serde_json::Value::String(key)) => Some(key.clone()),
                _ => {
                    return Err(napi::Error::from_reason(
                        "scope subscription resultCacheKey must be a string",
                    ));
                }
            };
            Ok(RemoteSubscription {
                pull_fn: pull_fn.to_owned(),
                pull_args: pull_args.clone(),
                result_cache_key,
                cursor,
            })
        })
        .collect::<napi::Result<Vec<_>>>()?;
    Ok(RemoteScope { subscriptions })
}

#[cfg(test)]
mod tests {
    use napi::bindgen_prelude::Uint8Array;
    use storage::{
        AuthoritativeRow, ColValue, ColumnDef, CommitOptions, DocWrite, EmbeddedStore, IndexDef,
        Order, ReadSpec, RevLifecycle, RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
    };

    fn deep_tree(depth: usize) -> serde_json::Value {
        let mut node = None;
        for level in (0..depth).rev() {
            let mut fields = serde_json::Map::new();
            fields.insert(
                "children".to_owned(),
                serde_json::Value::Array(node.into_iter().collect()),
            );
            fields.insert(
                "id".to_owned(),
                serde_json::Value::String(format!("generated:{level}")),
            );
            fields.insert(
                "value".to_owned(),
                serde_json::Value::String(level.to_string()),
            );
            node = Some(serde_json::Value::Object(fields));
        }
        serde_json::Value::Array(node.into_iter().collect())
    }

    #[test]
    fn node_serializes_a_deep_projected_tree_without_recursive_serde() {
        let encoded = super::merge_value_json(Some(storage::MergeProjectedValue::from_json(
            deep_tree(2048),
        )))
        .expect("serialization succeeds")
        .expect("value exists");
        assert_eq!(encoded.matches("\"id\":").count(), 2048);
        assert!(encoded.contains("generated:0"));
        assert!(encoded.contains("generated:2047"));

        let mut table = serde_json::Map::new();
        table.insert("generated".to_owned(), deep_tree(2048));
        let observation = super::merge_observation_json(Some(storage::MergeObservation {
            kind: storage::MergeFieldKind::Doc,
            epoch: 7,
            version: 11,
            observation: serde_json::Value::Object(table),
        }))
        .expect("serialization succeeds")
        .expect("observation exists");
        assert_eq!(observation.matches("\"id\":").count(), 2048);
        assert!(observation.contains("\"epoch\":7"));
        assert!(observation.contains("\"version\":11"));
    }

    /// A `JsWriteBatch` carries `Uint8Array`, whose drop glue references the N-API C ABI, so
    /// merely calling `to_write_batch` from a unit test fails to link against a test binary that
    /// embeds no Node runtime. These satisfy the linker and nothing else. Every one of them is
    /// unreachable — `Uint8Array::new` keeps its bytes in an owned `Vec` and holds no JS reference,
    /// so the drop path that would call one is never taken — and each panics rather than returning
    /// a status a caller could mistake for a real N-API call.
    macro_rules! unlinked_napi {
        ($($symbol:ident),* $(,)?) => {
            $(
                #[no_mangle]
                extern "C" fn $symbol() -> i32 {
                    unreachable!("the test binary embeds no Node runtime");
                }
            )*
        };
    }

    unlinked_napi!(
        napi_call_threadsafe_function,
        napi_create_error,
        napi_create_string_utf8,
        napi_delete_reference,
        napi_get_and_clear_last_exception,
        napi_get_reference_value,
        napi_is_error,
        napi_is_exception_pending,
        napi_reference_unref,
        napi_throw,
    );

    #[tokio::test]
    async fn native_remote_store_counts_only_successful_write_jobs() {
        use remote::RemoteStore as _;

        let path = storage::testkit::tmp_path("node_remote_store_write_count.db");
        let thread_path = path.clone();
        let (jobs, work) = std::sync::mpsc::channel::<super::Job>();
        let thread = std::thread::spawn(move || {
            let store = EmbeddedStore::open(thread_path.to_str().expect("temporary path is UTF-8"))
                .expect("test store should open");
            while let Ok(job) = work.recv() {
                job(&store);
            }
        });
        let remote = super::NativeRemoteStore {
            jobs,
            job_count: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            write_count: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            wait_ms: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        };

        assert_eq!(
            remote.run(|_| Ok::<_, storage::StorageError>(())).unwrap(),
            ()
        );
        assert_eq!(remote.store_write_count(), 0);
        remote
            .run_write(|_| Ok::<_, storage::StorageError>(()))
            .unwrap();
        assert_eq!(remote.store_write_count(), 1);
        assert!(remote
            .run_write(|_| Err::<(), _>(storage::StorageError::Unsatisfiable(
                "expected failure".to_owned(),
            )))
            .is_err());
        assert_eq!(remote.store_write_count(), 1);
        remote
            .queue_write(|_| Ok::<_, storage::StorageError>(()))
            .await
            .unwrap();
        assert_eq!(remote.store_write_count(), 2);
        assert!(remote
            .queue_write(|_| Err::<(), _>(storage::StorageError::Unsatisfiable(
                "expected failure".to_owned(),
            )))
            .await
            .is_err());
        assert_eq!(remote.store_write_count(), 2);

        drop(remote);
        thread.join().expect("storage thread should stop");
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn native_remote_store_reads_a_merge_manifest_from_storage() {
        use remote::RemoteStore as _;

        let path = storage::testkit::tmp_path("node_remote_merge_manifest.db");
        let thread_path = path.clone();
        let (jobs, work) = std::sync::mpsc::channel::<super::Job>();
        let thread = std::thread::spawn(move || {
            let store = EmbeddedStore::open(thread_path.to_str().expect("temporary path is UTF-8"))
                .expect("test store should open");
            while let Ok(job) = work.recv() {
                job(&store);
            }
        });
        let remote = super::NativeRemoteStore {
            jobs,
            job_count: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            write_count: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            wait_ms: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        };
        remote
            .run(|store| {
                store.setup(&storage::testkit::schema())?;
                let _ = store.merge_repository_intent_apply(&storage::MergeRepositoryIntent {
                    effect_id: "seed".to_owned(),
                    actor_id: storage::field::SEED_ACTOR_ID.to_owned(),
                    table: "issues".to_owned(),
                    row_id: "row-1".to_owned(),
                    field: "body".to_owned(),
                    kind: storage::MergeFieldKind::Text,
                    intent: storage::MergeRepositoryIntentKind::Initializer {
                        value: serde_json::json!("hello"),
                    },
                    created_time: 1,
                })?;
                Ok(())
            })
            .expect("test field repository should initialize");

        let manifest = remote
            .merge_manifest_read("issues", "row-1", "body")
            .expect("native remote store should read merge manifests")
            .expect("the seeded field has a manifest");

        assert_eq!(manifest.kind, storage::MergeFieldKind::Text);

        drop(remote);
        thread.join().expect("storage thread should stop");
        std::fs::remove_file(path).ok();
    }

    fn reroot_schema() -> StoreSchema {
        StoreSchema {
            hash: "0".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                name: "issues".into(),
                placement: TablePlacement::Replicated,
                local_fields: vec![],
                columns: vec![ColumnDef {
                    name: "status".into(),
                    field: None,
                }],
                merge_fields: Vec::new(),
                document: None,
                indexes: vec![IndexDef {
                    name: "by_status".into(),
                    fields: vec!["status".into()],
                    columns: None,
                }],
            }],
        }
    }

    fn parse_docs(text: &str) -> Vec<serde_json::Value> {
        serde_json::from_str(text).unwrap()
    }

    fn pull(projections: Vec<AuthoritativeRow>, received_time: i64) -> storage::RemotePageWrite {
        let members = projections
            .iter()
            .filter(|projection| projection.row.is_some())
            .map(|projection| storage::RemoteMember {
                table: projection.table.clone(),
                server_document_id: projection.server_document_id.clone(),
            })
            .collect();
        storage::RemotePageWrite {
            subscription: "issues:list:{}".into(),
            members,
            projections,
            merge: Vec::new(),
            blobs: Vec::new(),
            cursor: None,
            received_time,
            result: None,
        }
    }

    /// Drives one authoritative rejection settlement through storage. The hosted winner, local
    /// archive, and hosted rev receipt commit together before the resulting conflict crosses the
    /// `js_remote_tick` -> `JsReroot` boundary.
    #[test]
    #[allow(clippy::too_many_lines)]
    fn js_remote_tick_maps_a_revision_produced_by_real_rejection_settlement() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!(
            "node_real_pull_reroot_{}.db",
            u64::from(std::process::id()) * 1_000
                + u64::try_from(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_millis()
                        % 1_000,
                )
                .unwrap()
        ));
        let store = EmbeddedStore::open(path.to_str().unwrap()).unwrap();
        store.setup(&reroot_schema()).unwrap();
        let server_id = "j575pnjjhzf95ze91djp5v26b188xreb";

        store
            .remote_page_write(&pull(
                vec![AuthoritativeRow {
                    current_node_id: Some("node:server-current".into()),
                    current_root_id: Some("root:server-current".into()),
                    local_document_id: None,
                    plain_hash: "plain:server-current".into(),
                    projection_hash: "sha256:server-current".into(),
                    logical_clock: Some(0.0),
                    received_time: 5,
                    row: Some(format!(
                        r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"server current"}}"#
                    )),
                    server_document_id: server_id.into(),
                    table: "issues".into(),
                }],
                5,
            ))
            .unwrap();
        let docs = parse_docs(
            &store
                .doc_page_read(&ReadSpec {
                    table: "issues".into(),
                    order: Order::Asc,
                    ..Default::default()
                })
                .unwrap()
                .text,
        );
        let local_id = docs[0]["_id"].as_str().unwrap().to_owned();

        let local_commit = store
            .commit(
                WriteBatch {
                    doc_writes: vec![DocWrite {
                        cols: vec![("status".into(), ColValue::Text("local".into()))],
                        creation_time: store.clock_read().unwrap(),
                        data: r#"{"title":"local dirty"}"#.into(),
                        id: local_id.clone(),
                        table: "issues".into(),
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .unwrap();

        store
            .remote_push_envelope_write("rejected-dirty", local_commit.commit_seq, "{}", 10)
            .unwrap();
        let produced = store
            .remote_settlement_write(&storage::RemoteSettlementWrite {
                mutation_id: "rejected-dirty".to_owned(),
                expected_commit_seq: local_commit.commit_seq,
                now_ms: 10,
                outcome: storage::RemoteSettlementOutcome::Rejected {
                    schedules: Vec::new(),
                    targets: vec![storage::RemoteRowTarget {
                        table: "issues".to_owned(),
                        local_document_id: local_id.clone(),
                        server_rev_id: Some("rev:server-retained".to_owned()),
                        retain: true,
                    }],
                    projections: vec![AuthoritativeRow {
                        current_node_id: Some("node:server-current".into()),
                        current_root_id: Some("root:server-current".into()),
                        local_document_id: Some(local_id.clone()),
                        plain_hash: "plain:server-current".into(),
                        projection_hash: "sha256:server-current".into(),
                        logical_clock: storage::testkit::dominating_clock(),
                        received_time: 10,
                        row: Some(format!(
                            r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"server current"}}"#
                        )),
                        server_document_id: server_id.into(),
                        table: "issues".into(),
                    }],
                    merge: None,
                },
            })
            .unwrap()
            .projection
            .reroots
            .into_iter()
            .next()
            .expect("a rejected dirty edit must retain one revision");
        let revs = store
            .rev_read(&RowKey {
                table: "issues".into(),
                document_id: local_id.clone(),
            })
            .unwrap();
        let archived = revs
            .iter()
            .find(|entry| entry.key.rev_id == produced.archived_rev_id)
            .expect("dirty rev should be archived");
        assert!(matches!(
            &archived.lifecycle,
            RevLifecycle::Archived(metadata)
                if metadata.server_rev_id.as_deref() == Some("rev:server-retained")
        ));

        let tick = remote::RemoteTick {
            retained_revisions: vec![produced.clone()],
            ..remote::RemoteTick::default()
        };
        let js = super::js_remote_tick(tick);

        assert_eq!(js.retained_revisions.len(), 1);
        let mapped = &js.retained_revisions[0];
        assert_eq!(mapped.table, produced.table);
        assert_eq!(mapped.id, produced.local_document_id);
        assert_eq!(mapped.rev_id, "rev:server-retained");
        assert_eq!(mapped.id, local_id);

        drop(store);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn js_remote_tick_maps_rev_reroots() {
        let tick = remote::RemoteTick {
            retained_revisions: vec![storage::RetainedRevision {
                table: "todos".to_owned(),
                local_document_id: "todos|local".to_owned(),
                archived_rev_id: "archive:lost".to_owned(),
                server_rev_id: Some("rev:server".to_owned()),
            }],
            ..remote::RemoteTick::default()
        };

        let js = super::js_remote_tick(tick);

        assert_eq!(js.retained_revisions.len(), 1);
        let reroot = &js.retained_revisions[0];
        assert_eq!(reroot.table, "todos");
        assert_eq!(reroot.id, "todos|local");
        assert_eq!(reroot.rev_id, "rev:server");
    }

    #[test]
    fn js_remote_tick_keeps_store_write_count_internal() {
        let js = super::js_remote_tick(remote::RemoteTick {
            store_writes: 3,
            ..remote::RemoteTick::default()
        });

        assert_eq!(js.store_writes, 3);
    }

    #[test]
    fn js_remote_tick_keeps_the_required_settlement_vector() {
        let js = super::js_remote_tick(remote::RemoteTick::default());

        assert!(js.settlements.is_empty());
    }

    /// The same files `crates/mobile` deserializes, decoded here into the objects napi hands the
    /// `to_*` converters. Building them from that JSON rather than from a second set of literals is
    /// what makes the two sides comparable at all: one file, two converter families, and every
    /// `Option` resolved as napi resolves an absent or null JS property.
    const SCHEMA_FIXTURE: &str = include_str!("../../fixtures/schema.json");
    const SCALAR_FIXTURE: &str = include_str!("../../fixtures/scalar.json");
    const READ_FIXTURE: &str = include_str!("../../fixtures/read.json");
    const WRITE_FIXTURE: &str = include_str!("../../fixtures/write.json");

    #[test]
    fn resolves_every_shared_schema_fixture_case_to_its_recorded_golden() {
        compare(SCHEMA_FIXTURE, |case| {
            outcome(js_schema(&case["schema"]).and_then(super::to_schema))
        });
    }

    #[test]
    fn resolves_every_shared_scalar_fixture_case_to_its_recorded_golden() {
        compare(SCALAR_FIXTURE, |case| {
            outcome(super::to_value(js_scalar(&case["scalar"])))
        });
    }

    #[test]
    fn resolves_every_shared_read_fixture_case_to_its_recorded_golden() {
        compare(READ_FIXTURE, |case| {
            let spec = &case["spec"];
            match case["kind"].as_str().expect("case declares a shape") {
                "read" => outcome(js_read_spec(spec).and_then(super::to_read_spec)),
                _ => outcome(js_count_spec(spec).and_then(super::to_count_spec)),
            }
        });
    }

    #[test]
    fn resolves_every_shared_write_fixture_case_to_its_recorded_golden() {
        compare(WRITE_FIXTURE, |case| {
            outcome(js_write_batch(&case["batch"]).and_then(super::to_write_batch))
        });
    }

    fn compare(fixture: &str, resolve: impl Fn(&serde_json::Value) -> (&'static str, String)) {
        let fixture: serde_json::Value = serde_json::from_str(fixture).expect("fixture parses");
        let cases = fixture["cases"].as_array().expect("fixture declares cases");
        assert!(!cases.is_empty());
        // Every case is compared before anything is asserted: a differential fixture that stops at
        // its first divergence reports one drift and hides the rest.
        let mut drift = Vec::new();
        for case in cases {
            let name = case["name"].as_str().expect("case declares a name");
            let expected = &case["node"];
            let (key, actual) = resolve(case);
            if expected[key].as_str() != Some(actual.as_str()) {
                drift.push(format!(
                    "{name}\n  recorded {expected}\n  actual   {{\"{key}\": {actual:?}}}"
                ));
            }
        }
        assert!(drift.is_empty(), "\n{}", drift.join("\n"));
    }

    fn outcome<T: std::fmt::Debug>(result: napi::Result<T>) -> (&'static str, String) {
        match result {
            Ok(value) => ("value", format!("{value:?}")),
            Err(error) => ("error", error.reason),
        }
    }

    fn js_scalar(value: &serde_json::Value) -> super::JsScalar {
        super::JsScalar {
            text: optional_text(value, "text"),
            real: optional_real(value, "real"),
            int: optional_text(value, "int"),
            r#bool: optional_bool(value, "bool"),
            undef: optional_bool(value, "undef"),
            commit_ts: optional_bool(value, "commitTs"),
        }
    }

    fn js_bound(value: &serde_json::Value) -> super::JsBound {
        super::JsBound {
            kind: value
                .get("kind")
                .and_then(serde_json::Value::as_str)
                .expect("bound declares a kind")
                .to_owned(),
            value: value.get("value").map(js_scalar),
            lower: value.get("lower").map(js_scalar),
            lower_inclusive: optional_bool(value, "lowerInclusive"),
            upper: value.get("upper").map(js_scalar),
            upper_inclusive: optional_bool(value, "upperInclusive"),
        }
    }

    fn js_bounds(value: &serde_json::Value) -> Option<Vec<super::JsBound>> {
        optional_list(value, "bounds").map(|bounds| bounds.iter().map(js_bound).collect::<Vec<_>>())
    }

    fn js_read_spec(value: &serde_json::Value) -> napi::Result<super::JsReadSpec> {
        Ok(super::JsReadSpec {
            table: text(value, "table")?,
            index: optional_text(value, "index"),
            bounds: js_bounds(value),
            order: text(value, "order")?,
            page_size: value
                .get("pageSize")
                .and_then(serde_json::Value::as_u64)
                .map(|size| u32::try_from(size).unwrap()),
            cursor: optional_text(value, "cursor"),
            resume_after_key: optional_list(value, "resumeAfterKey")
                .map(|values| values.iter().map(js_scalar).collect()),
            merge: optional_list(value, "merge").map(|values| {
                values
                    .iter()
                    .filter_map(|entry| entry.as_str().map(str::to_owned))
                    .collect()
            }),
        })
    }

    fn js_count_spec(value: &serde_json::Value) -> napi::Result<super::JsCountSpec> {
        Ok(super::JsCountSpec {
            table: text(value, "table")?,
            index: optional_text(value, "index"),
            bounds: js_bounds(value),
        })
    }

    fn js_write_batch(value: &serde_json::Value) -> napi::Result<super::JsWriteBatch> {
        Ok(super::JsWriteBatch {
            doc_writes: map(list(value, "docWrites")?, js_doc_write)?,
            deletes: map(list(value, "deletes")?, js_delete)?,
            local_field_writes: optional_map(value, "localFieldWrites", js_local_field_write)?,
            local_field_deletes: optional_map(value, "localFieldDeletes", js_local_field_delete)?,
            merge_ops: optional_map(value, "mergeOps", js_merge_op)?,
            merge_restores: optional_map(value, "mergeRestores", js_merge_restore)?,
            fresh_ids: optional_map(value, "freshIds", js_delete)?,
            data_only_ids: optional_map(value, "dataOnlyIds", js_delete)?,
            id_mappings: optional_map(value, "idMappings", js_id_mapping)?,
            schedules: optional_map(value, "schedules", js_scheduled_job)?,
        })
    }

    fn js_doc_write(value: &serde_json::Value) -> napi::Result<super::JsDocWrite> {
        Ok(super::JsDocWrite {
            table: text(value, "table")?,
            id: text(value, "id")?,
            data: text(value, "data")?,
            cols: map(list(value, "cols")?, js_col_value)?,
            creation_time: real(value, "creationTime")?,
            pending_commit_ts: optional_bool(value, "pendingCommitTs"),
        })
    }

    fn js_col_value(value: &serde_json::Value) -> napi::Result<super::JsColValue> {
        Ok(super::JsColValue {
            name: text(value, "name")?,
            text: optional_text(value, "text"),
            real: optional_real(value, "real"),
            int: optional_text(value, "int"),
            r#bool: optional_bool(value, "bool"),
            undef: optional_bool(value, "undef"),
            commit_ts: optional_bool(value, "commitTs"),
        })
    }

    fn js_delete(value: &serde_json::Value) -> napi::Result<super::JsDelete> {
        Ok(super::JsDelete {
            table: text(value, "table")?,
            id: text(value, "id")?,
        })
    }

    fn js_local_field_write(value: &serde_json::Value) -> napi::Result<super::JsLocalFieldWrite> {
        Ok(super::JsLocalFieldWrite {
            table: text(value, "table")?,
            id: text(value, "id")?,
            field: text(value, "field")?,
            value_json: text(value, "valueJson")?,
            pending_commit_ts: optional_bool(value, "pendingCommitTs"),
        })
    }

    fn js_local_field_delete(value: &serde_json::Value) -> napi::Result<super::JsLocalFieldDelete> {
        Ok(super::JsLocalFieldDelete {
            table: text(value, "table")?,
            id: text(value, "id")?,
            field: text(value, "field")?,
        })
    }

    fn js_merge_op(value: &serde_json::Value) -> napi::Result<super::JsMergeOp> {
        Ok(super::JsMergeOp {
            table: text(value, "table")?,
            id: text(value, "id")?,
            field: text(value, "field")?,
            seed_json: optional_text(value, "seedJson"),
            kind: text(value, "kind")?,
            delta: optional_real(value, "delta"),
            update: optional_bytes(value, "update"),
            value_json: optional_text(value, "valueJson"),
            index: optional_integer(value, "index"),
            delete: optional_integer(value, "delete"),
            insert: optional_text(value, "insert"),
        })
    }

    fn js_merge_restore(value: &serde_json::Value) -> napi::Result<super::JsMergeRestore> {
        Ok(super::JsMergeRestore {
            table: text(value, "table")?,
            id: text(value, "id")?,
            field: text(value, "field")?,
            kind: text(value, "kind")?,
            clear: optional_bool(value, "clear"),
            bytes: optional_bytes(value, "bytes"),
            hash: optional_text(value, "hash"),
        })
    }

    fn js_id_mapping(value: &serde_json::Value) -> napi::Result<super::JsIdMapping> {
        Ok(super::JsIdMapping {
            table: text(value, "table")?,
            local_id: text(value, "localId")?,
            convex_id: optional_text(value, "convexId"),
            state: text(value, "state")?,
            created_time: integer(value, "createdTime")?,
            updated_time: integer(value, "updatedTime")?,
        })
    }

    fn js_scheduled_job(value: &serde_json::Value) -> napi::Result<super::JsScheduledJob> {
        Ok(super::JsScheduledJob {
            job_id: text(value, "jobId")?,
            kind: text(value, "kind")?,
            name: text(value, "name")?,
            args: text(value, "args")?,
            due_time: integer(value, "dueTime")?,
            state: text(value, "state")?,
            lease_until: optional_integer(value, "leaseUntil"),
            created_time: integer(value, "createdTime")?,
            updated_time: integer(value, "updatedTime")?,
        })
    }

    fn js_schema(value: &serde_json::Value) -> napi::Result<super::JsSchema> {
        Ok(super::JsSchema {
            hash: text(value, "hash")?,
            setup_hash: optional_text(value, "setupHash"),
            tables: map(list(value, "tables")?, js_table)?,
        })
    }

    fn js_table(value: &serde_json::Value) -> napi::Result<super::JsTable> {
        Ok(super::JsTable {
            name: text(value, "name")?,
            placement: text(value, "placement")?,
            columns: map(list(value, "columns")?, js_column)?,
            merge_fields: optional_list(value, "mergeFields")
                .map(|values| map(values, js_merge_field))
                .transpose()?,
            local_fields: optional_list(value, "localFields")
                .map(|values| map(values, js_local_field))
                .transpose()?,
            document: optional_json(value, "document"),
            indexes: map(list(value, "indexes")?, js_index)?,
        })
    }

    fn js_column(value: &serde_json::Value) -> napi::Result<super::JsColumn> {
        Ok(super::JsColumn {
            name: text(value, "name")?,
            field: optional_text(value, "field"),
        })
    }

    fn js_local_field(value: &serde_json::Value) -> napi::Result<super::JsLocalField> {
        Ok(super::JsLocalField {
            field: text(value, "field")?,
            validator: optional_json(value, "validator"),
        })
    }

    fn js_merge_field(value: &serde_json::Value) -> napi::Result<super::JsMergeField> {
        Ok(super::JsMergeField {
            field: text(value, "field")?,
            kind: text(value, "kind")?,
            optional: value.get("optional").and_then(serde_json::Value::as_bool),
        })
    }

    fn js_index(value: &serde_json::Value) -> napi::Result<super::JsIndex> {
        Ok(super::JsIndex {
            name: text(value, "name")?,
            fields: list(value, "fields")?.iter().map(as_text).collect(),
            columns: optional_list(value, "columns")
                .map(|values| values.iter().map(as_text).collect()),
        })
    }

    fn map<T>(
        values: &[serde_json::Value],
        build: fn(&serde_json::Value) -> napi::Result<T>,
    ) -> napi::Result<Vec<T>> {
        values.iter().map(build).collect()
    }

    fn as_text(value: &serde_json::Value) -> String {
        value.as_str().expect("string element").to_owned()
    }

    /// A required napi property. An absent one is the refusal `#[napi(object)]` generates rather
    /// than a fixture-authoring mistake, so it is returned instead of panicking: it is the only
    /// way the node side can record what it does with a payload that omits a required field.
    fn text(value: &serde_json::Value, key: &str) -> napi::Result<String> {
        match value.get(key) {
            Some(found) => Ok(found.as_str().expect("string field").to_owned()),
            None => Err(napi::Error::from_reason(format!("Missing field `{key}`"))),
        }
    }

    fn optional_text(value: &serde_json::Value, key: &str) -> Option<String> {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    }

    /// napi resolves an absent property and an explicit `null` alike to `None`.
    fn optional_json(value: &serde_json::Value, key: &str) -> Option<serde_json::Value> {
        value.get(key).filter(|value| !value.is_null()).cloned()
    }

    fn list<'a>(value: &'a serde_json::Value, key: &str) -> napi::Result<&'a [serde_json::Value]> {
        match value.get(key) {
            Some(found) => Ok(found.as_array().expect("array field").as_slice()),
            None => Err(napi::Error::from_reason(format!("Missing field `{key}`"))),
        }
    }

    fn optional_list<'a>(
        value: &'a serde_json::Value,
        key: &str,
    ) -> Option<&'a [serde_json::Value]> {
        value
            .get(key)
            .and_then(serde_json::Value::as_array)
            .map(Vec::as_slice)
    }

    fn optional_map<T>(
        value: &serde_json::Value,
        key: &str,
        build: fn(&serde_json::Value) -> napi::Result<T>,
    ) -> napi::Result<Option<Vec<T>>> {
        optional_list(value, key)
            .map(|values| map(values, build))
            .transpose()
    }

    fn optional_bool(value: &serde_json::Value, key: &str) -> Option<bool> {
        value.get(key).and_then(serde_json::Value::as_bool)
    }

    fn optional_integer(value: &serde_json::Value, key: &str) -> Option<i64> {
        value.get(key).and_then(serde_json::Value::as_i64)
    }

    fn integer(value: &serde_json::Value, key: &str) -> napi::Result<i64> {
        optional_integer(value, key)
            .ok_or_else(|| napi::Error::from_reason(format!("Missing field `{key}`")))
    }

    fn real(value: &serde_json::Value, key: &str) -> napi::Result<f64> {
        optional_real(value, key)
            .ok_or_else(|| napi::Error::from_reason(format!("Missing field `{key}`")))
    }

    /// JSON text cannot spell NaN, ±Infinity, or −0, so the fixture escapes such a double as
    /// `{"$float":"<16 hex>"}` — the same escape the mobile transport carries, because both sides
    /// read the file as JSON. The difference the fixture exists to hold is which side unescapes:
    /// `crates/mobile` deserializes the marker in product code, while napi hands this binding a
    /// real `f64`, so the harness resolves it here. Both must land on the same `ColValue::Real`.
    fn optional_real(value: &serde_json::Value, key: &str) -> Option<f64> {
        match value.get(key)? {
            serde_json::Value::Number(number) => number.as_f64(),
            serde_json::Value::Object(marker) => {
                let bits = marker
                    .get("$float")
                    .and_then(serde_json::Value::as_str)
                    .expect("float marker");
                Some(f64::from_bits(
                    u64::from_str_radix(bits, 16).expect("16 hexadecimal digits"),
                ))
            }
            _ => None,
        }
    }

    fn optional_bytes(value: &serde_json::Value, key: &str) -> Option<Uint8Array> {
        match value.get(key)? {
            serde_json::Value::Array(bytes) => Some(Uint8Array::new(
                bytes
                    .iter()
                    .map(|byte| u8::try_from(byte.as_u64().expect("byte")).unwrap())
                    .collect(),
            )),
            serde_json::Value::Object(marker) => marker
                .get("$bytes")
                .and_then(serde_json::Value::as_str)
                .map(base64::decode)
                .transpose()
                .expect("base64 bytes marker")
                .map(Uint8Array::new),
            _ => None,
        }
    }

    #[test]
    fn storage_binding_parity_corpus_reaches_the_shared_napi_converters() {
        let corpus: serde_json::Value =
            serde_json::from_str(include_str!("../../../protocol/storage/binding.json"))
                .expect("storage binding corpus parses");
        assert_eq!(
            corpus["bindingContractId"],
            storage::CURRENT_STORAGE_BINDING_CONTRACT_ID
        );
        assert_eq!(corpus["wireContractId"], storage::CURRENT_WIRE_CONTRACT_ID);
        assert_storage_input_converters(&corpus);
        assert_commit_result_converter(&corpus);
        assert_manifest_converter(&corpus);
        assert_effect_converter(&corpus);
        assert_refusal_and_materialization_converters(&corpus);
    }

    fn assert_storage_input_converters(corpus: &serde_json::Value) {
        super::to_schema(js_schema(&corpus["schema"]).expect("schema shape"))
            .expect("schema reaches binding converter");
        for scalar in corpus["scalars"].as_array().expect("scalar cases") {
            super::to_value(js_scalar(&scalar["value"]))
                .unwrap_or_else(|error| panic!("{}: {error}", scalar["name"]));
        }
        super::to_write_batch(
            js_write_batch(&corpus["commit"]["batch"]).expect("write batch shape"),
        )
        .expect("write batch reaches binding converter");

        let decode = |name: &str| {
            let hex = corpus["encodedColumns"][name]
                .as_str()
                .expect("encoded column vector");
            let bytes = (0..hex.len())
                .step_by(2)
                .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).expect("hex"))
                .collect();
            super::decode_encoded_col_keys(&Uint8Array::new(bytes))
        };
        assert!(decode("valid").is_ok());
        assert_eq!(
            decode("trailing")
                .expect_err("trailing payload rejects")
                .reason,
            "encoded column key payload has 1 trailing bytes"
        );
        assert_eq!(
            decode("truncated")
                .expect_err("truncated payload rejects")
                .reason,
            "encoded column key 0 truncated"
        );

        let mut missing = corpus["commit"]["batch"].clone();
        missing["docWrites"][0]
            .as_object_mut()
            .expect("doc write")
            .remove("id");
        assert_eq!(
            js_write_batch(&missing)
                .and_then(super::to_write_batch)
                .expect_err("missing document id rejects")
                .reason,
            "Missing field `id`"
        );
    }

    fn assert_commit_result_converter(corpus: &serde_json::Value) {
        let intent = corpus["commit"]["result"]["mergeOps"][0]["intentJson"]
            .as_str()
            .expect("intent JSON");
        let commit = super::js_commit_result(
            storage::CommitResult {
                commit_seq: 2,
                commit_ts: Some(2),
                changed_tables: vec!["documents".to_owned()],
                changes: Vec::new(),
                wal_checkpoint_due: false,
                merge_ops: vec![storage::MergeWireOp {
                    effect_id: "effect:1".to_owned(),
                    actor_id: "00000000000000000000000000000001".to_owned(),
                    table: "documents".to_owned(),
                    row_id: "documents:1".to_owned(),
                    field: "body".to_owned(),
                    kind: storage::MergeFieldKind::Text,
                    payload: vec![1, 2, 3],
                    hash: "hash:1".to_owned(),
                    intent: serde_json::from_str(intent).expect("intent is JSON"),
                }],
            },
            true,
        );
        assert_eq!(
            commit.changed_tables,
            corpus["commit"]["result"]["changedTables"]
                .as_array()
                .expect("changed tables")
                .iter()
                .map(|table| table.as_str().expect("table name").to_owned())
                .collect::<Vec<_>>()
        );
        assert_eq!(commit.commit_seq, 2);
        assert_eq!(commit.commit_ts.as_deref(), Some("2"));
        assert_eq!(commit.merge_ops[0].kind, "text");
        assert_eq!(commit.merge_ops[0].payload, "AQID");
        assert_eq!(commit.merge_ops[0].hash, "hash:1");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&commit.merge_ops[0].intent_json)
                .expect("native intent JSON"),
            serde_json::from_str::<serde_json::Value>(intent).expect("fixture intent is JSON")
        );
    }

    fn assert_manifest_converter(corpus: &serde_json::Value) {
        let manifest = super::js_merge_manifest(storage::MergeFieldManifest {
            table: "documents".to_owned(),
            row_id: "documents:1".to_owned(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            epoch: 2,
            version: 2,
            frontier: vec![1, 2],
            accepted_frontier: vec![3],
            accepted_cursor: None,
            checkpoint: Some(storage::MergeCheckpointRef {
                hash: "checkpoint:1".to_owned(),
                through_cursor: None,
            }),
        });
        assert_eq!(manifest.table, "documents");
        assert_eq!(manifest.row_id, "documents:1");
        assert_eq!(manifest.field, "body");
        assert_eq!(
            manifest.kind,
            corpus["merge"]["manifest"]["kind"]
                .as_str()
                .expect("manifest kind")
        );
        assert_eq!(manifest.epoch, 2);
        assert_eq!(manifest.version, 2);
        assert_eq!(manifest.frontier.to_vec(), [1, 2]);
        assert_eq!(manifest.accepted_frontier.to_vec(), [3]);
        assert_eq!(
            manifest.checkpoint_hash.as_deref(),
            corpus["merge"]["manifest"]["checkpoint"]["hash"].as_str()
        );
    }

    fn assert_effect_converter(corpus: &serde_json::Value) {
        let intent = corpus["merge"]["effect"]["intentJson"]
            .as_str()
            .expect("effect intent JSON");
        let effect = super::js_merge_effect(storage::MergeEffectRecord {
            effect_id: "effect:1".to_owned(),
            actor_id: None,
            table: "documents".to_owned(),
            row_id: "documents:1".to_owned(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            epoch: 2,
            payload: vec![1, 2, 3],
            hash: "hash:1".to_owned(),
            intent: Some(serde_json::from_str(intent).expect("effect intent is JSON")),
            status: storage::MergeEffectStatus::Applied,
            append_cursor: None,
            created_time: 3,
        });
        assert_eq!(effect.table, "documents");
        assert_eq!(effect.row_id, "documents:1");
        assert_eq!(effect.field, "body");
        assert_eq!(effect.actor_id, None);
        assert_eq!(
            effect.status,
            corpus["merge"]["effect"]["status"]
                .as_str()
                .expect("effect status")
        );
        assert_eq!(effect.bytes.to_vec(), [1, 2, 3]);
        assert_eq!(effect.created_time, 3);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(
                effect
                    .intent_json
                    .as_deref()
                    .expect("native effect intent JSON"),
            )
            .expect("native effect intent is JSON"),
            serde_json::from_str::<serde_json::Value>(intent)
                .expect("fixture effect intent is JSON")
        );
    }

    fn assert_refusal_and_materialization_converters(corpus: &serde_json::Value) {
        let refusal = super::js_merge_refusal(storage::MergeRefusal {
            id: storage::MergeToken {
                bytes: vec![4, 5],
                key: "group:1".to_owned(),
            },
            code: storage::MergeGroupRejectionCode::StaleEpoch,
            cause: storage::MergeRecoveryCause {
                code: None,
                message: "stale epoch".to_owned(),
            },
        });
        assert_eq!(refusal.id.bytes.to_vec(), [4, 5]);
        assert_eq!(refusal.id.key, "group:1");
        assert_eq!(
            refusal.code,
            corpus["merge"]["refusal"]["code"]
                .as_str()
                .expect("refusal code")
        );
        assert_eq!(
            refusal.cause.message,
            corpus["merge"]["refusal"]["cause"]["message"]
                .as_str()
                .expect("refusal message")
        );

        let materialized = super::js_merge_materialization(storage::MergeMaterialization {
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            bytes: vec![1, 2],
            hash: "materialized:1".to_owned(),
        });
        assert_eq!(materialized.field, "body");
        assert_eq!(
            materialized.kind,
            corpus["merge"]["materialization"][0]["kind"]
                .as_str()
                .expect("materialized kind")
        );
        assert_eq!(materialized.bytes.to_vec(), [1, 2]);
        assert_eq!(
            materialized.hash,
            corpus["merge"]["materialization"][0]["hash"]
                .as_str()
                .expect("materialized hash")
        );
    }
}
