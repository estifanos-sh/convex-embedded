use std::sync::Mutex;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    fmt::Write as _,
    future::Future as _,
    sync::Arc,
    task::Poll,
    time::Duration,
};

use convex::{
    base_client::{AuthTokenFetcher, BaseConvexClient, FunctionResult},
    AuthenticationToken, Value,
};
use convex_sync_types::SessionId;
use sha2::{Digest, Sha256};
use storage::{
    AuthoritativeRow, IdMappingContent, PendingUpload, PushEnvelope, PushOutcome, PushResponse,
    UploadLeaseWrite, CURRENT_WIRE_CONTRACT_ID, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH,
    WIRE_ENDPOINT_UPLOAD,
};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::{
    codec,
    config::{RemoteAuth, RemoteConfig, RemoteFunction, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY},
    protocol, pull, push,
    store::{RemoteClock, RemoteStore, RemoteStoreFuture},
    tick::RemoteMutationSettlementProducer,
    transport::{ConnectRequest, RemoteTransport, TransportEvent},
    upload,
    upload::{RemoteUploadRequest, RemoteUploader},
    ConvexArgs, RemoteError, RemoteMutationCause, RemotePending, RemoteResult, RemoteTick,
};

const RECEIVE_DRAIN_LIMIT: usize = 4;
const REPLAY_INFLIGHT_LIMIT: usize = RECEIVE_DRAIN_LIMIT;
const UPLOAD_DRAIN_LIMIT: usize = 4;
/// How long the push lane stays idle before a standalone consumed-progress report is sent. Every
/// push carries the sequence itself, so a report only prunes what the last push left behind.
const PROGRESS_IDLE_MS: u64 = 1_000;
/// A replica must accept every checkpoint the deployment is entitled to write, so this tracks the
/// wire ceiling the server's fold clamps its export to and is never set below it. The fold rewrites
/// one field's whole history into each checkpoint, so a checkpoint only grows; refusing one is
/// therefore permanent, and it latches the entire pull lane rather than the single field. A bound
/// below the ceiling would not delay that field's history, it would strand it.
const MAX_CHECKPOINT_BYTES: usize = storage::WIRE_CHECKPOINT_MAX_BYTES;
const MAX_CHECKPOINT_CHUNK_BYTES: usize = storage::WIRE_BLOB_CHUNK_BYTES;
const MAX_CHECKPOINT_CHUNKS: usize = MAX_CHECKPOINT_BYTES.div_ceil(MAX_CHECKPOINT_CHUNK_BYTES);
const MAX_CHECKPOINT_PAYLOADS: usize = 512;
const _: () = assert!(MAX_CHECKPOINT_CHUNKS * MAX_CHECKPOINT_CHUNK_BYTES >= MAX_CHECKPOINT_BYTES);
/// How many merge history pulls a single page may hold open at once. Serially a page costs one
/// hosted round trip per field, so a fresh replica's first pull could not finish inside any tick.
const MAX_CONCURRENT_HISTORY_REQUESTS: usize = 8;
const RECONNECT_RETRY_DELAY: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteDocPushState {
    Blocked,
    Settled,
    Stale,
}

#[derive(Debug, PartialEq, Eq)]
enum AuthoritativeLocalAddress {
    Matched(String),
    SoleDurable(String),
    AdoptHosted,
}

#[derive(Debug, Clone)]
pub struct RemoteDocPush {
    pub state: RemoteDocPushState,
    pub tick: RemoteTick,
}

/// The pull subscription a client publishes (§11 D3): the query `fn(args)` the server re-runs to
/// authorize, scope, and pull initial state. The server, not the client, computes each read-set, so the
/// client publishes exact query descriptors rather than a client-computed range.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteSubscription {
    /// The `FunctionReference` path of the app query the server re-runs for this subscription.
    pub pull_fn: String,
    /// The query's args after validator-derived local ids have been translated to hosted ids.
    pub pull_args: serde_json::Value,
    /// TS-authoritative retained-result cache key (Cut 7 §1/§14), stored verbatim by the pull apply;
    /// `None` when the publishing caller carries no retained-result key.
    pub result_cache_key: Option<String>,
    pub cursor: Option<RemoteCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCursor {
    pub path: String,
    pub boundary: serde_json::Value,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteScope {
    pub subscriptions: Vec<RemoteSubscription>,
}

/// What resolving one subscription's hosted cursor boundary produced.
///
/// `Missing` is a status, not a fault of the turn: the wire already reports it as `CursorPage.found`,
/// and an evicted boundary is gone for good. Carrying it as a value rather than an error is what lets
/// the pull settle this one subscription and leave every other subscription, the settlement write,
/// and the push lane to finish the turn.
enum CursorResolution {
    Resolved {
        pull_args: serde_json::Value,
        cursor: Option<String>,
    },
    Missing,
}

fn remote_subscription_key(subscription: &RemoteSubscription) -> RemoteResult<String> {
    serde_json::to_string(&(
        &subscription.pull_fn,
        &subscription.pull_args,
        subscription
            .cursor
            .as_ref()
            .map(|cursor| (&cursor.path, &cursor.boundary)),
    ))
    .map_err(|error| {
        RemoteError::Protocol(format!("pull subscription could not be encoded: {error}"))
    })
}

pub(crate) enum RemoteCommand {
    /// Only [`crate::RemoteClient`] sends this, and that client is native-only: a browser host has
    /// no executor to await a convergence pull on, so it drives the actor with `PullReady`.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    PullOnce {
        response: oneshot::Sender<RemoteResult<RemoteTick>>,
    },
    PullReady {
        local_progress: bool,
        response: oneshot::Sender<RemoteResult<RemoteTick>>,
    },
    DocPush {
        response: oneshot::Sender<RemoteResult<RemoteDocPush>>,
    },
    ScopeWrite {
        scope: RemoteScope,
        response: oneshot::Sender<RemoteResult<()>>,
    },
    Identity {
        response: oneshot::Sender<RemoteResult<String>>,
    },
    Close {
        response: oneshot::Sender<RemoteResult<()>>,
    },
}

const REMOTE_COMMAND_CAPACITY: usize = 64;

/// Host end of a resident actor.
///
/// Every operation is a command the running driver serializes against its own socket work, so a
/// host holding this never borrows the driver and never has to own an executor of its own.
#[derive(Clone)]
pub struct RemoteHandle {
    commands: mpsc::Sender<RemoteCommand>,
}

/// The command stream a resident actor consumes, paired with the [`RemoteHandle`] that feeds it.
pub struct RemoteCommands {
    receiver: mpsc::Receiver<RemoteCommand>,
}

#[must_use]
pub fn remote_command_channel() -> (RemoteHandle, RemoteCommands) {
    let (sender, receiver) = mpsc::channel(REMOTE_COMMAND_CAPACITY);
    (
        RemoteHandle { commands: sender },
        RemoteCommands { receiver },
    )
}

impl RemoteHandle {
    /// Drain the ingress the host has already signalled, without waiting for convergence.
    pub async fn pull_ready(&self, local_progress: bool) -> RemoteResult<RemoteTick> {
        self.request(|response| RemoteCommand::PullReady {
            local_progress,
            response,
        })
        .await
    }

    pub async fn doc_push(&self) -> RemoteResult<RemoteDocPush> {
        self.request(|response| RemoteCommand::DocPush { response })
            .await
    }

    pub async fn identity(&self) -> RemoteResult<String> {
        self.request(|response| RemoteCommand::Identity { response })
            .await
    }

    pub async fn close(&self) -> RemoteResult<()> {
        self.request(|response| RemoteCommand::Close { response })
            .await
    }

    /// Queue a scope write for a host with no executor of its own to await on.
    ///
    /// The scope is whole-state and last-write-wins, so the actor applying it a turn later is the
    /// same observable result as awaiting it. A full queue is the one case the caller must see:
    /// the write would otherwise be dropped and the subscription set would drift.
    pub fn queue_scope_write(&self, scope: RemoteScope) -> RemoteResult<()> {
        let (response, _) = oneshot::channel();
        self.commands
            .try_send(RemoteCommand::ScopeWrite { scope, response })
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => {
                    RemoteError::Command("remote command queue is full".to_owned())
                }
                mpsc::error::TrySendError::Closed(_) => RemoteError::Closed,
            })
    }

    async fn request<T, B>(&self, build: B) -> RemoteResult<T>
    where
        B: FnOnce(oneshot::Sender<RemoteResult<T>>) -> RemoteCommand,
    {
        let (response, result) = oneshot::channel();
        self.commands
            .send(build(response))
            .await
            .map_err(|_| RemoteError::Closed)?;
        result.await.map_err(|_| RemoteError::Closed)?
    }
}

type DefaultRemoteStore = Arc<storage::EmbeddedStore>;

#[cfg(not(target_arch = "wasm32"))]
type DefaultRemoteClock = crate::store::SystemRemoteClock;
#[cfg(not(target_arch = "wasm32"))]
type DefaultRemoteUploader = upload::HttpRemoteUploader;

#[cfg(target_arch = "wasm32")]
type DefaultRemoteClock = crate::store::UnavailableRemoteClock;
#[cfg(target_arch = "wasm32")]
type DefaultRemoteUploader = upload::UnavailableRemoteUploader;

pub struct RemoteDriver<
    T: RemoteTransport,
    S = DefaultRemoteStore,
    C = DefaultRemoteClock,
    U = DefaultRemoteUploader,
> {
    auth_configured: bool,
    base: BaseConvexClient,
    clock: C,
    config: RemoteConfig,
    connection_count: u32,
    connected: bool,
    /// Whether a [`RemoteTransport::arm_wake`] is outstanding. Arms are advisory and cheap to
    /// duplicate, but a disconnected actor that re-armed on every command would leave one host
    /// timer behind per command in a storm.
    reconnect_wake_armed: bool,
    last_close_reason: String,
    /// The `pending` the observer was last shown. The watchdog's lane arm hangs off `pending`, and
    /// `has_observable_progress` deliberately ignores it, so an actor that settles its last work
    /// quietly would otherwise leave a healthy idle client looking wedged.
    last_observed_pending: Option<RemotePending>,
    /// The latest consumed sequence acknowledged by this driver session. A new driver reports
    /// its persisted sequence again, while failed reports remain retryable.
    last_reported_consumed_seq: Option<i64>,
    /// Monotonic milliseconds when the push lane last settled a push. A standalone progress
    /// report shares the session's sequential mutation lane with the next push, so it waits for
    /// the lane to have been idle for [`PROGRESS_IDLE_MS`] instead of following every push.
    last_push_settled_at: Option<u64>,
    pull_subscriptions: Vec<PullSubscription>,
    /// Work an earlier turn completed but had no tick to report it on, held until the next tick
    /// leaves the driver. See [`RemoteDriver::carry_tick`].
    carried_tick: RemoteTick,
    /// The merge history pulls the prefetch window currently holds open. Driver-owned rather than
    /// local to the window so a close or a scope clear can retire a window whose page was abandoned.
    prefetch_inflight: BTreeMap<convex::base_client::SubscriberId, MergeRequestKey>,
    #[cfg(test)]
    prefetch_window_trace: Vec<(usize, usize)>,
    table_names: Option<Vec<String>>,
    remote_write_active: Option<ActiveRemoteWrite>,
    /// Monotonic start of the active page write, for the tick's `page_write_ms`.
    remote_write_started_at: u64,
    remote_write_order: VecDeque<String>,
    remote_write_pending: BTreeMap<String, PendingRemoteWrite>,
    /// Subscriptions whose page already spent its one drop-and-reprocess recovery from a
    /// page-commit disclosure violation. A second violation on the same page is the failure state,
    /// not another retry.
    desync_reprocessing: BTreeSet<String>,
    replay_lane: ReplayLane,
    /// The envelope that already consumed one rebase catch-up. Its merge witnesses are re-read from
    /// the local manifest at dispatch (see [`RemoteDriver::refresh_merge_witnesses`]), so the retry
    /// after the releasing page write carries everything that write integrated. A second rebase
    /// verdict on the same envelope means the field keeps moving under it; that verdict rejects
    /// the envelope instead of arming the wait again. This outlives the wait it armed: an
    /// unsatisfiable wait releases the lane while the envelope's one catch-up stays spent, so it
    /// cannot ride inside [`ReplayLane::RebaseWait`].
    replay_rebase_retried: Option<(String, i64)>,
    /// The server timestamp the newest `Transition` moved `latest_results` to. A page prepared
    /// from those results is authoritative as of this instant, which is what orders its rows
    /// against the settlements' rows in the store.
    results_ts: Option<f64>,
    /// Commit timestamps of mutation responses not yet settled, by session request id.
    mutation_ts: HashMap<convex_sync_types::SessionRequestSeqNumber, f64>,
    scope: RemoteScope,
    scope_pending_removals: BTreeSet<String>,
    /// Subscriptions whose hosted cursor boundary a full scan could not find. The boundary names a
    /// row the deployment has already evicted, so re-scanning it every tick is 1024 `embedded:pull`
    /// queries that can never converge. Held until the key leaves the scope, which is the only event
    /// that can produce a different boundary.
    cursor_boundary_missing: BTreeSet<String>,
    inflight_remote_push: VecDeque<InflightRemotePush>,
    inflight_progress: Option<InflightProgress>,
    store: S,
    store_writes_before: usize,
    store_wait_before: u64,
    /// Monotonic start of the actor turn whose tick is being built, if one is open.
    turn_started_at: Option<u64>,
    transport: T,
    uploader: U,
    #[cfg(test)]
    actor_trace: Arc<Mutex<Vec<&'static str>>>,
}

/// Whether a drive loop may start the next queued remote write once the active one completes.
///
/// Scoped lexically rather than remembered on the driver: the restore cannot be skipped, and
/// `start_next_remote_write` reads the admission its caller passed instead of a field some other
/// call path may have left set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WriteAdmission {
    /// The next queued write starts as soon as the lane is free.
    Next,
    /// A foreground replay is waiting behind the active write. Finish it and stop: otherwise the
    /// whole queued remote-write backlog drains first and the deferred `DocPush` starves behind it.
    ActiveOnly,
}

/// What the hosted push lane may start next, as decided by
/// [`RemoteDriver::arbitrate_push_dispatch`].
enum PushDispatch {
    /// Nothing may be sent: the replay lane forbids extending the window, the window is full, or
    /// the durable queue holds nothing the window does not already cover.
    Hold,
    /// The durable prefix no longer matches the hosted window.
    Diverged,
    /// Send this suffix of the durable prefix, already bound to the current wire contract.
    Send(Vec<PushEnvelope>),
}

/// What the replay lane is holding: how the hosted push window must be treated, and whether a
/// rebase verdict has closed the lane until an authoritative page write commits.
///
/// Both facts live in one closed enum because their combinations are not a free product. A rebase
/// wait is only ever armed together with a discard of the window it retained, so a wait with a live
/// window means the window already drained; and a window is never invalidated under a wait, because
/// a wait forbids strictly more than an invalidation does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReplayLane {
    /// Nothing retained. Hosted results settle normally and dispatch may extend the window.
    Ready,
    /// Every request in the window was prepared against the speculative effects of a rejected
    /// prefix. Their original receivers stay alive — same-field suffixes return `rebase`, while
    /// independent suffixes may still settle normally — but no new request joins the window.
    Invalidated,
    /// The window's results are no longer adoptable at all. Drop them, tolerate their receivers
    /// closing, and replay the stable durable order once the window drains. The persisted replay
    /// IDs make any hosted success return its cached settlement rather than execute twice.
    Discarding,
    /// A rebase verdict retained the durable front. The push lane stays closed until an
    /// authoritative page write commits, or until the wait is proven unsatisfiable.
    RebaseWait,
    /// A rebase wait whose already-sent window is still draining.
    RebaseWaitDiscarding,
}

impl ReplayLane {
    fn is_discarding(self) -> bool {
        matches!(self, Self::Discarding | Self::RebaseWaitDiscarding)
    }

    fn is_waiting_for_remote_write(self) -> bool {
        matches!(self, Self::RebaseWait | Self::RebaseWaitDiscarding)
    }

    #[cfg(test)]
    fn is_invalidated(self) -> bool {
        matches!(self, Self::Invalidated)
    }

    fn discard_window(self) -> Self {
        match self {
            Self::Ready | Self::Invalidated | Self::Discarding => Self::Discarding,
            Self::RebaseWait | Self::RebaseWaitDiscarding => Self::RebaseWaitDiscarding,
        }
    }

    /// A retained or discarded window already forbids everything an invalidation would, so those
    /// states absorb it unchanged rather than growing a variant that no read could distinguish.
    fn invalidate_window(self) -> Self {
        match self {
            Self::Ready | Self::Invalidated => Self::Invalidated,
            Self::Discarding => Self::Discarding,
            Self::RebaseWait => Self::RebaseWait,
            Self::RebaseWaitDiscarding => Self::RebaseWaitDiscarding,
        }
    }

    fn wait_for_remote_write(self) -> Self {
        match self {
            Self::Ready | Self::Invalidated | Self::RebaseWait => Self::RebaseWait,
            Self::Discarding | Self::RebaseWaitDiscarding => Self::RebaseWaitDiscarding,
        }
    }

    fn release_remote_write_wait(self) -> Self {
        match self {
            Self::Ready | Self::RebaseWait => Self::Ready,
            Self::Invalidated => Self::Invalidated,
            Self::Discarding | Self::RebaseWaitDiscarding => Self::Discarding,
        }
    }

    /// The hosted window drained. Only the rebase wait outlives it: nothing is left to discard or
    /// invalidate, but no page write has committed yet.
    fn settle_window(self) -> Self {
        match self {
            Self::Ready | Self::Invalidated | Self::Discarding => Self::Ready,
            Self::RebaseWait | Self::RebaseWaitDiscarding => Self::RebaseWait,
        }
    }
}

struct InflightRemotePush {
    kind: InflightRemotePushKind,
    request_id: convex_sync_types::SessionRequestSeqNumber,
    result: oneshot::Receiver<FunctionResult>,
    /// Monotonic milliseconds at dispatch, so a settlement can report its hosted round trip.
    sent_at: u64,
    /// The consumed sequence the request carried; a settled push has reported it.
    consumed_seq: i64,
}

enum InflightRemotePushKind {
    Mutation { envelope: Box<PushEnvelope> },
}

/// A consumed-progress report on the wire, settled by a later receive like a push is.
struct InflightProgress {
    consumed_seq: i64,
    request_id: convex_sync_types::SessionRequestSeqNumber,
    result: oneshot::Receiver<FunctionResult>,
}

struct PullSubscription {
    last_result: Option<FunctionResult>,
    /// The most recent retained result whose application failed for a permanent (non-transient)
    /// reason. A live manifest that keeps re-delivering unchanged — e.g. one whose checkpoint prefix no
    /// longer exists server-side — is reported once and then skipped until it changes, so the one-shot
    /// pull lane cannot hot-loop. Cleared as soon as any result applies cleanly.
    last_failed_result: Option<FunctionResult>,
    key: String,
    subscriber_id: convex::base_client::SubscriberId,
    cursor: Option<String>,
}

struct PendingRemoteWrite {
    pull_changes: usize,
    result: Option<FunctionResult>,
    subscription: String,
    write: RemoteWrite,
}

#[derive(Clone)]
struct PreparedMerge {
    change: Option<storage::RemoteMergeChange>,
}

/// What the durable manifest read decided for one merge field, before any round trip.
enum MergePlan {
    Converged,
    /// The tail this replica lacks arrived on the result itself; no round trip is needed.
    Inline(PreparedMerge),
    Fetch(MergeFetch),
}

/// One field's in-progress history transfer: the manifest it is installing, the continuation cursor
/// its next request carries, and everything assembled so far.
struct MergeFetch {
    accepted_matches_latest: bool,
    checkpoint: Option<pull::PullCheckpoint>,
    cursor: Option<String>,
    bytes: Vec<u8>,
    chunk_count: usize,
    ordinal: usize,
    effects: Vec<storage::RemoteMergeEffect>,
}

/// The arguments that distinguish one merge history request from another within a page.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MergeRequestKey {
    table: String,
    row_id: String,
    field: String,
    epoch: i64,
    checkpoint_id: Option<String>,
    cursor: Option<String>,
}

enum RemoteWrite {
    Page(storage::RemotePageWrite),
    SubscriptionDelete { now_ms: i64 },
}

struct ActiveRemoteWrite {
    future: RemoteStoreFuture<storage::RemotePageWriteResult>,
    pending: PendingRemoteWrite,
}

pub(crate) struct AcceptedIdentity {
    identity_json: Option<String>,
    identity_key: String,
    json: String,
    contract_id: String,
}

pub(crate) fn parse_identity_response(
    json: &serde_json::Value,
    expected_contract_ids: &[&str],
) -> RemoteResult<AcceptedIdentity> {
    let received = json.get("contractId").and_then(serde_json::Value::as_str);
    let accepted_contract = received
        .filter(|received| expected_contract_ids.contains(received))
        .map(str::to_owned);
    let Some(contract_id) = accepted_contract else {
        let received = received.map_or_else(|| "missing".to_owned(), ToString::to_string);
        return Err(RemoteError::DeploymentMismatch(format!(
            "embedded:identity contract mismatch: expected one of {expected_contract_ids:?}, received {received}"
        )));
    };
    let identity_key = json
        .get("identityKey")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty())
        .map_or_else(
            || EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY.to_owned(),
            str::to_owned,
        );
    let identity = json.get("identity").ok_or_else(|| {
        RemoteError::Protocol("embedded:identity result missing identity".to_owned())
    })?;
    let identity_json = if identity.is_null() {
        None
    } else {
        identity
            .get("tokenIdentifier")
            .and_then(serde_json::Value::as_str)
            .filter(|value| value.len() <= 1024)
            .ok_or_else(|| {
                RemoteError::Protocol(
                    "embedded:identity snapshot has invalid tokenIdentifier".to_owned(),
                )
            })?;
        Some(serde_json::to_string(identity).map_err(|error| {
            RemoteError::Protocol(format!("embedded:identity snapshot was not JSON: {error}"))
        })?)
    };
    let json = serde_json::to_string(&json).map_err(|error| {
        RemoteError::Protocol(format!("embedded:identity result was not JSON: {error}"))
    })?;
    Ok(AcceptedIdentity {
        identity_json,
        identity_key,
        json,
        contract_id,
    })
}

enum ActorEvent {
    Command(Option<RemoteCommand>),
    RemoteWrite(Result<storage::RemotePageWriteResult, storage::StorageError>),
    Transport(RemoteResult<TransportEvent>),
}

impl<T, S, C> RemoteDriver<T, S, C, DefaultRemoteUploader>
where
    T: RemoteTransport,
    S: RemoteStore,
    C: RemoteClock,
{
    #[must_use]
    pub fn open_with_store(config: RemoteConfig, store: S, transport: T, clock: C) -> Self {
        let uploader = DefaultRemoteUploader::new(config.timing.operation_timeout);
        Self::open_with_store_and_uploader(config, store, transport, clock, uploader)
    }
}

impl<T, S, C, U> RemoteDriver<T, S, C, U>
where
    T: RemoteTransport,
    S: RemoteStore,
    C: RemoteClock,
    U: RemoteUploader,
{
    #[must_use]
    pub fn open_with_store_and_uploader(
        config: RemoteConfig,
        store: S,
        transport: T,
        clock: C,
        uploader: U,
    ) -> Self {
        let store_writes_before = store.store_write_count();
        Self {
            auth_configured: false,
            base: BaseConvexClient::new(),
            clock,
            config,
            connection_count: 0,
            connected: false,
            reconnect_wake_armed: false,
            last_close_reason: "InitialConnect".to_owned(),
            last_observed_pending: None,
            last_reported_consumed_seq: None,
            last_push_settled_at: None,
            pull_subscriptions: Vec::new(),
            carried_tick: RemoteTick::default(),
            prefetch_inflight: BTreeMap::new(),
            #[cfg(test)]
            prefetch_window_trace: Vec::new(),
            table_names: None,
            remote_write_active: None,
            remote_write_started_at: 0,
            remote_write_order: VecDeque::new(),
            remote_write_pending: BTreeMap::new(),
            desync_reprocessing: BTreeSet::new(),
            replay_lane: ReplayLane::Ready,
            replay_rebase_retried: None,
            results_ts: None,
            mutation_ts: HashMap::new(),
            scope: RemoteScope::default(),
            scope_pending_removals: BTreeSet::new(),
            cursor_boundary_missing: BTreeSet::new(),
            inflight_remote_push: VecDeque::new(),
            inflight_progress: None,
            store,
            store_writes_before,
            store_wait_before: 0,
            turn_started_at: None,
            transport,
            uploader,
            #[cfg(test)]
            actor_trace: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub(crate) async fn pull_interruptible<F>(
        &mut self,
        mut should_yield: F,
    ) -> RemoteResult<RemoteTick>
    where
        F: FnMut() -> bool,
    {
        self.pull_with_receive_interruptible(&mut should_yield)
            .await
    }

    /// Run one browser-owned background pull step.
    ///
    /// Browser/WASM enters this actor when the transport host reports queued websocket ingress.
    /// It drains only that signaled ingress and never schedules a convergence poll. A resident
    /// actor cannot afford the convergence wait [`pull_interruptible`] takes: a turn parked for
    /// the operation timeout on one query result starves the actor's whole event loop, including
    /// the socket ingress that result arrives on and every command behind it.
    ///
    /// `local_progress` is the caller's claim that something happened locally since the last turn
    /// that could have queued an upload. `false` skips [`Self::drain_uploads`] entirely — the lane
    /// takes an `embedded:upload` round trip plus the uploader's own transfer, so an actor turn woken
    /// purely by socket ingress must not be made to wait on it. It is honoured only here: the plain
    /// [`RemoteCommand::PullOnce`] command every non-browser host sends runs
    /// [`Self::pull_with_receive_interruptible`], which is not a resident actor's event loop and so
    /// drains uploads unconditionally. That is why the native and mobile bindings can discard the
    /// flag without dropping upload work.
    pub(crate) async fn pull_ready_interruptible<F>(
        &mut self,
        local_progress: bool,
        mut should_yield: F,
    ) -> RemoteResult<RemoteTick>
    where
        F: FnMut() -> bool,
    {
        let store_jobs_before = self.store.store_job_count();
        let mut tick = RemoteTick::default();
        tick.sent += self.ensure_connected().await?;
        let tables = self.schema_table_names()?;

        if local_progress && !should_yield() {
            let started = self.clock.monotonic_ms();
            tick.merge(self.drain_uploads().await?);
            tick.hosted_wait_ms += self.clock.monotonic_ms().saturating_sub(started);
        }
        if !should_yield() {
            let started = self.clock.monotonic_ms();
            tick.merge(self.ensure_live_subscription(&tables).await?);
            tick.hosted_wait_ms += self.clock.monotonic_ms().saturating_sub(started);
        }
        if should_yield() {
            tick.sent += self.flush_outbound().await?;
            self.record_store_jobs(&mut tick, store_jobs_before);
            self.tick_release(&mut tick)?;
            return Ok(tick);
        }

        for _ in 0..RECEIVE_DRAIN_LIMIT {
            let started = self.clock.monotonic_ms();
            let received = self
                .receive_once_with_timeout(Duration::from_millis(0))
                .await?;
            let received_message = remote_tick_should_drain_more(&received);
            tick.merge(received);
            let received_at = self.clock.monotonic_ms();
            tick.receive_ms += received_at.saturating_sub(started);
            tick.merge(self.remote_settlement_write()?);
            let settled = self.clock.monotonic_ms();
            tick.settle_ms += settled.saturating_sub(received_at);
            tick.merge(self.dispatch_ready_remote_pushes().await?);
            let dispatched = self.clock.monotonic_ms();
            tick.dispatch_ms += dispatched.saturating_sub(settled);
            // Queue before yielding, not after: a subscription result that landed while a push
            // was in flight is only planned here, and a settlement that has just emptied the
            // window is what lets its page write start. A turn that yielded between the two left
            // the result unplanned with nothing left on the wire to wake the next turn.
            tick.merge(
                self.queue_changed_subscription_results(WriteAdmission::Next)
                    .await?,
            );
            tick.plan_ms += self.clock.monotonic_ms().saturating_sub(dispatched);
            if should_yield() || !received_message {
                break;
            }
        }

        tick.merge(self.drive_remote_write(WriteAdmission::Next).await?);

        // This is the host path a browser uses, and it never sends `DocPush`. Release the rebase
        // wait here as well, then resume the retained envelope in the same turn: otherwise a wait
        // whose witness can no longer move leaves `pending.mutations` climbing with no settlement.
        if self.replay_lane.is_waiting_for_remote_write() {
            self.release_unsatisfiable_rebase_wait();
            if !should_yield() && !self.replay_lane.is_waiting_for_remote_write() {
                tick.merge(self.dispatch_ready_remote_pushes().await?);
            }
        }

        if !self.has_pending_push()? {
            self.dispatch_consumed_progress(true)?;
        }

        tick.sent += self.flush_outbound().await?;
        self.record_store_jobs(&mut tick, store_jobs_before);
        self.tick_release(&mut tick)?;
        Ok(tick)
    }

    async fn pull_with_receive_interruptible<F>(
        &mut self,
        should_yield: &mut F,
    ) -> RemoteResult<RemoteTick>
    where
        F: FnMut() -> bool,
    {
        let store_jobs_before = self.store.store_job_count();
        let mut tick = RemoteTick::default();
        tick.sent += self.ensure_connected().await?;
        let tables = self.schema_table_names()?;
        if !should_yield() {
            tick.merge(self.drain_uploads().await?);
        }
        if !should_yield() {
            tick.merge(
                self.push_after_remote_write_interruptible(should_yield)
                    .await?,
            );
        }
        if !should_yield() {
            tick.merge(self.ensure_live_subscription(&tables).await?);
        }
        if should_yield() {
            self.record_store_jobs(&mut tick, store_jobs_before);
            self.tick_release(&mut tick)?;
            return Ok(tick);
        }
        tick.merge(self.drain_ready_messages(should_yield).await?);
        tick.merge(self.drive_remote_write(WriteAdmission::Next).await?);
        self.record_store_jobs(&mut tick, store_jobs_before);
        self.tick_release(&mut tick)?;
        Ok(tick)
    }

    fn record_store_jobs(&self, tick: &mut RemoteTick, before: usize) {
        tick.store_jobs += self.store.store_job_count().saturating_sub(before);
    }

    fn pending_read(&self) -> RemoteResult<RemotePending> {
        let durable = self.store.remote_pending_read()?;
        let mut scope = BTreeSet::new();
        for subscription in &self.scope.subscriptions {
            let key = remote_subscription_key(subscription)?;
            let applied = self
                .pull_subscriptions
                .iter()
                .find(|active| active.key == key)
                .is_some_and(|active| active.last_result.is_some());
            if !applied {
                scope.insert(key);
            }
        }
        scope.extend(self.scope_pending_removals.iter().cloned());
        scope.extend(self.remote_write_pending.keys().cloned());
        if let Some(active) = &self.remote_write_active {
            scope.insert(active.pending.subscription.clone());
        }
        Ok(RemotePending {
            inflight: self.inflight_remote_push.len(),
            mutations: durable.mutations,
            scope: scope.len(),
            settlements: durable.settlements,
            uploads: durable.uploads,
        })
    }

    /// Hold work a turn completed on a call that has no tick to return it on.
    ///
    /// A turn waiting for one hosted result still pumps the socket, so a mutation response can
    /// arrive and settle inside `wait_for_query_result` or the merge prefetch window. That
    /// settlement is durable before either of them returns, and its tick is the only carrier for
    /// the mutation settlements, changed tables, retained revisions, and counters it produced.
    /// Dropping it loses them permanently: nothing re-derives a settlement that already committed.
    fn carry_tick(&mut self, tick: RemoteTick) {
        self.carried_tick.merge(tick);
    }

    /// Finish one tick that is about to leave the driver.
    ///
    /// Carried work is merged ahead of this tick's own, because it happened first and
    /// `RemoteTick::merge` keeps settlements in completion order.
    fn tick_release(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        if self.carried_tick != RemoteTick::default() {
            let mut carried = std::mem::take(&mut self.carried_tick);
            carried.merge(std::mem::take(tick));
            *tick = carried;
        }
        tick.pending = Some(self.pending_read()?);
        let store_writes = self.store.store_write_count();
        tick.store_writes += store_writes.saturating_sub(self.store_writes_before);
        self.store_writes_before = store_writes;
        let store_wait = self.store.store_wait_ms();
        tick.store_wait_ms += store_wait.saturating_sub(self.store_wait_before);
        self.store_wait_before = store_wait;
        if let Some(started) = self.turn_started_at.take() {
            tick.turn_ms += self.clock.monotonic_ms().saturating_sub(started);
        }
        Ok(())
    }

    fn turn_begin(&mut self) {
        if self.turn_started_at.is_none() {
            self.turn_started_at = Some(self.clock.monotonic_ms());
        }
    }

    fn schema_table_names(&mut self) -> RemoteResult<Vec<String>> {
        if let Some(tables) = &self.table_names {
            return Ok(tables.clone());
        }
        let tables = self.store.schema_table_names()?;
        self.table_names = Some(tables.clone());
        Ok(tables)
    }

    async fn drain_ready_messages<F>(&mut self, should_yield: &mut F) -> RemoteResult<RemoteTick>
    where
        F: FnMut() -> bool,
    {
        let mut tick = RemoteTick::default();
        for _ in 0..RECEIVE_DRAIN_LIMIT {
            if should_yield() {
                break;
            }
            let received = self
                .receive_once_with_timeout(Duration::from_millis(0))
                .await?;
            let should_drain_more = remote_tick_should_drain_more(&received);
            tick.merge(received);
            tick.merge(self.remote_settlement_write()?);
            tick.merge(self.dispatch_ready_remote_pushes().await?);
            tick.merge(
                self.queue_changed_subscription_results(WriteAdmission::Next)
                    .await?,
            );
            if !should_drain_more || should_yield() {
                break;
            }
        }
        tick.sent += self.flush_outbound().await?;
        Ok(tick)
    }

    /// Reached from the wasm binding, which owns an unclaimed driver directly rather than through
    /// a [`RemoteHandle`]; a host-target search for callers will not find that call site.
    pub async fn close(&mut self) -> RemoteResult<()> {
        "ClientClose".clone_into(&mut self.last_close_reason);
        if let Err(error) = self.settle_consumed_progress().await {
            tracing::debug!(%error, "Embedded replica progress did not finish before close");
        }
        self.pull_subscriptions_clear();
        self.flush_outbound().await?;
        self.connected = false;
        self.transport.close().await
    }

    pub(crate) fn scope_write(&mut self, scope: RemoteScope) -> RemoteResult<()> {
        let mut keyed = scope
            .subscriptions
            .into_iter()
            .filter(|subscription| !subscription.pull_fn.is_empty())
            .map(|subscription| Ok((remote_subscription_key(&subscription)?, subscription)))
            .collect::<RemoteResult<Vec<_>>>()?;
        keyed.sort_by(|left, right| left.0.cmp(&right.0));
        keyed.dedup_by(|left, right| left.0 == right.0);
        let scope = RemoteScope {
            subscriptions: keyed.iter().map(|(_, value)| value.clone()).collect(),
        };
        let desired = keyed
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        let persisted = self.store.remote_subscription_read()?;
        let persisted_matches = persisted.len() == desired.len()
            && persisted.iter().all(|key| desired.contains(key.as_str()));
        let active_matches = self.pull_subscriptions.len() == desired.len()
            && self
                .pull_subscriptions
                .iter()
                .all(|subscription| desired.contains(subscription.key.as_str()));
        if self.scope == scope && persisted_matches && active_matches {
            return Ok(());
        }

        let mut removed = persisted
            .into_iter()
            .filter(|key| !desired.contains(key.as_str()))
            .collect::<std::collections::BTreeSet<_>>();
        removed.extend(
            self.pull_subscriptions
                .iter()
                .filter(|subscription| !desired.contains(subscription.key.as_str()))
                .map(|subscription| subscription.key.clone()),
        );
        self.scope_pending_removals.extend(removed);
        self.scope = scope;
        Ok(())
    }

    async fn query(
        &mut self,
        path: RemoteFunction,
        args: ConvexArgs,
    ) -> RemoteResult<FunctionResult> {
        self.query_with_tick(path, args)
            .await
            .map(|(result, _tick)| result)
    }

    async fn query_with_tick(
        &mut self,
        path: RemoteFunction,
        args: ConvexArgs,
    ) -> RemoteResult<(FunctionResult, RemoteTick)> {
        let store_jobs_before = self.store.store_job_count();
        let mut tick = RemoteTick::default();
        tick.sent += self.ensure_connected().await?;
        let udf_path = path.into_udf_path();
        let subscriber_id = self.base.subscribe(udf_path, args);
        match self.flush_outbound().await {
            Ok(sent) => tick.sent += sent,
            Err(e) => {
                self.base.unsubscribe(subscriber_id);
                self.flush_outbound().await.ok();
                return Err(e);
            }
        }
        let deadline = self.deadline_after(self.config.timing.operation_timeout);
        let result = self.wait_for_query_result(subscriber_id, deadline).await;
        self.base.unsubscribe(subscriber_id);
        let flushed = self.flush_outbound().await;
        match result {
            Ok(result) => {
                tick.sent += flushed?;
                self.record_store_jobs(&mut tick, store_jobs_before);
                Ok((result, tick))
            }
            Err(e) => {
                flushed.ok();
                Err(e)
            }
        }
    }

    pub(crate) async fn identity(&mut self) -> RemoteResult<String> {
        self.refresh_auth().await?;
        let result = self
            .query(
                protocol::pull_function()?,
                protocol::identity_args(&[CURRENT_WIRE_CONTRACT_ID]),
            )
            .await?;
        let FunctionResult::Value(value) = result else {
            return Err(function_result_error(WIRE_ENDPOINT_PULL, &result));
        };
        let accepted =
            parse_identity_response(&serde_json::Value::from(value), &[CURRENT_WIRE_CONTRACT_ID])?;
        self.config.runtime.contract_id = accepted.contract_id;
        self.store
            .identity_write(&accepted.identity_key, accepted.identity_json.as_deref())?;
        Ok(accepted.json)
    }

    async fn mutation_with_tick(
        &mut self,
        path: RemoteFunction,
        args: ConvexArgs,
    ) -> RemoteResult<(FunctionResult, RemoteTick)> {
        let store_jobs_before = self.store.store_job_count();
        let mut tick = RemoteTick::default();
        tick.sent += self.ensure_connected().await?;
        let mut result = self.base.mutation(path.into_udf_path(), args);
        tick.sent += self.flush_outbound().await?;
        let deadline = self.deadline_after(self.config.timing.operation_timeout);
        loop {
            match result.try_recv() {
                Ok(result) => {
                    self.record_store_jobs(&mut tick, store_jobs_before);
                    return Ok((result, tick));
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
                Err(oneshot::error::TryRecvError::Closed) if self.replay_lane.is_discarding() => {
                    continue;
                }
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.record_store_jobs(&mut tick, store_jobs_before);
                    self.carry_tick(tick);
                    return Err(RemoteError::Protocol(
                        "mutation response channel closed".to_owned(),
                    ));
                }
            }
            if let Err(error) = self.ensure_before(deadline, "mutation") {
                self.record_store_jobs(&mut tick, store_jobs_before);
                self.carry_tick(tick);
                return Err(error);
            }
            match self.receive_once_before(deadline, "mutation").await {
                Ok(received) => tick.merge(received),
                Err(error) => {
                    self.record_store_jobs(&mut tick, store_jobs_before);
                    self.carry_tick(tick);
                    return Err(error);
                }
            }
        }
    }

    /// Run the driver as a resident actor until it is closed or its host drops every handle.
    pub async fn run<F>(self, commands: RemoteCommands, observe: F) -> RemoteResult<()>
    where
        F: Fn(RemoteTick),
    {
        self.run_with_observer(commands.receiver, observe).await
    }

    pub(crate) async fn run_with_observer<F>(
        mut self,
        mut commands: mpsc::Receiver<RemoteCommand>,
        observe: F,
    ) -> RemoteResult<()>
    where
        F: Fn(RemoteTick),
    {
        let mut deferred_commands = VecDeque::new();
        loop {
            if self.remote_write_active.is_none() {
                if let Some(command) = deferred_commands.pop_front() {
                    if self.run_command(command, &commands).await? {
                        return Ok(());
                    }
                    let tick = self.complete_actor_turn(RemoteTick::default()).await?;
                    if self.should_observe(&tick) {
                        observe(tick);
                    }
                    continue;
                }
            }

            // Work the driver owes itself has no command and no socket frame to wake it, and every
            // path below ends in a wait for one of those. Gated on `connected` so carried work
            // cannot run against a socket that is down.
            if self.remote_write_active.is_none()
                && deferred_commands.is_empty()
                && self.connected
                && self.has_deferred_pull_work()
            {
                self.turn_begin();
                if let Some(tick) = self.advance_deferred_pull_work().await? {
                    if self.should_observe(&tick) {
                        observe(tick);
                    }
                    continue;
                }
                self.turn_started_at = None;
            }

            // A disconnected actor has no socket ingress to wake it, so it asks the host for a
            // wake instead. `receive_wait` stays valid while the socket is down, so the wake
            // arrives on the same channel as everything else.
            if !self.connected && !self.reconnect_wake_armed {
                self.transport.arm_wake(RECONNECT_RETRY_DELAY);
                self.reconnect_wake_armed = true;
            }

            let event = self.wait_for_actor_event(Some(&mut commands)).await;
            match event {
                ActorEvent::Command(Some(command)) if self.remote_write_active.is_some() => {
                    match command {
                        command @ (RemoteCommand::Close { .. }
                        | RemoteCommand::ScopeWrite { .. }) => {
                            if self.run_command(command, &commands).await? {
                                return Ok(());
                            }
                        }
                        command => deferred_commands.push_back(command),
                    }
                }
                ActorEvent::Command(Some(command)) => {
                    if self.run_command(command, &commands).await? {
                        return Ok(());
                    }
                    let tick = self.complete_actor_turn(RemoteTick::default()).await?;
                    if self.should_observe(&tick) {
                        observe(tick);
                    }
                }
                ActorEvent::Command(None) => return Ok(()),
                // A wake carries no protocol meaning; the actor re-derives what it owes, which is
                // why a spurious or superseded one is free.
                ActorEvent::Transport(Ok(TransportEvent::Wake)) => {
                    self.reconnect_wake_armed = false;
                    if self.connected {
                        continue;
                    }
                    if let Some(tick) = self.reconnect_turn().await? {
                        observe(tick);
                    }
                }
                ActorEvent::RemoteWrite(applied) => {
                    self.turn_begin();
                    let written = self.complete_remote_write(applied).await?;
                    let tick = if deferred_commands.is_empty() {
                        self.complete_actor_turn(written).await?
                    } else {
                        self.complete_actor_io(written).await?
                    };
                    if self.should_observe(&tick) {
                        observe(tick);
                    }
                }
                ActorEvent::Transport(received) => {
                    self.turn_begin();
                    let started = self.clock.monotonic_ms();
                    let mut received = self.receive_event(received).await?;
                    received.receive_ms += self.clock.monotonic_ms().saturating_sub(started);
                    let tick = self.complete_actor_turn(received).await?;
                    if self.should_observe(&tick) {
                        observe(tick);
                    }
                }
            }
        }
    }

    /// One reconnect attempt from a host wake: the tick to observe, if any.
    async fn reconnect_turn(&mut self) -> RemoteResult<Option<RemoteTick>> {
        if !self.reconnect(self.last_close_reason.clone()).await? {
            return Ok(Some(RemoteTick {
                connected: Some(false),
                ..RemoteTick::default()
            }));
        }
        self.turn_begin();
        let tick = self
            .complete_actor_turn(RemoteTick {
                connected: Some(true),
                reconnected: true,
                ..RemoteTick::default()
            })
            .await?;
        Ok(self.should_observe(&tick).then_some(tick))
    }

    /// Wait for the next thing the actor must react to, in a fixed priority order.
    ///
    /// Hand-rolled rather than `select!` because every branch has to survive losing the race:
    /// - the active remote write is a stored future that is re-polled, never rebuilt;
    /// - `receive_wait` is polled ahead of commands so a host wait this turn issued is consumed by
    ///   this turn, and its transport contract makes a dropped poll lose nothing either way;
    /// - `poll_recv` leaves an unconsumed command on the channel when this future is dropped.
    ///
    /// `commands` is `None` for the nested remote-write drive, which must not consume commands
    /// the actor loop owes an ordering to.
    async fn wait_for_actor_event(
        &mut self,
        mut commands: Option<&mut mpsc::Receiver<RemoteCommand>>,
    ) -> ActorEvent {
        let mut active = self.remote_write_active.as_mut();
        let receive = self.transport.receive_wait();
        let mut receive = std::pin::pin!(receive);
        std::future::poll_fn(move |cx| {
            if let Some(active) = active.as_mut() {
                if let Poll::Ready(applied) = active.future.as_mut().poll(cx) {
                    return Poll::Ready(ActorEvent::RemoteWrite(applied));
                }
            }
            if let Poll::Ready(received) = receive.as_mut().poll(cx) {
                return Poll::Ready(ActorEvent::Transport(received));
            }
            match commands.as_mut() {
                Some(commands) => commands.poll_recv(cx).map(ActorEvent::Command),
                None => Poll::Pending,
            }
        })
        .await
    }

    /// Whether the observer must see this tick.
    ///
    /// The second gate exists because a resident actor's observer is the host's only feed for
    /// `pending`, which [`RemoteTick::has_observable_progress`] deliberately ignores.
    fn should_observe(&mut self, tick: &RemoteTick) -> bool {
        let pending_changed = tick.pending.is_some() && tick.pending != self.last_observed_pending;
        if pending_changed {
            self.last_observed_pending.clone_from(&tick.pending);
        }
        pending_changed || tick.has_observable_progress()
    }

    fn has_deferred_pull_work(&self) -> bool {
        !self.remote_write_pending.is_empty()
    }

    /// Advances one round of the work the driver owes itself, or reports that it could not.
    ///
    /// `None` means nothing was started — the lane is paused, or an inflight push holds it — so the
    /// caller must fall through to its wait and block on I/O instead of re-entering here.
    /// Otherwise the round awaits the store write it started, racing socket ingress alongside it,
    /// and so cannot spin.
    async fn advance_deferred_pull_work(&mut self) -> RemoteResult<Option<RemoteTick>> {
        let mut tick = self.start_next_remote_write(WriteAdmission::Next);
        if self.remote_write_active.is_none() {
            return Ok(None);
        }
        tick.merge(self.drive_remote_write(WriteAdmission::Next).await?);
        Ok(Some(self.complete_actor_turn(tick).await?))
    }

    async fn complete_actor_turn(&mut self, mut tick: RemoteTick) -> RemoteResult<RemoteTick> {
        tick.merge(self.complete_actor_io(RemoteTick::default()).await?);
        let started = self.clock.monotonic_ms();
        tick.merge(
            self.queue_changed_subscription_results(WriteAdmission::Next)
                .await?,
        );
        tick.plan_ms += self.clock.monotonic_ms().saturating_sub(started);
        self.tick_release(&mut tick)?;
        Ok(tick)
    }

    async fn complete_actor_io(&mut self, mut tick: RemoteTick) -> RemoteResult<RemoteTick> {
        tick.sent += self.flush_outbound().await?;
        let started = self.clock.monotonic_ms();
        tick.merge(self.remote_settlement_write()?);
        let settled = self.clock.monotonic_ms();
        tick.settle_ms += settled.saturating_sub(started);
        tick.merge(self.dispatch_ready_remote_pushes().await?);
        tick.dispatch_ms += self.clock.monotonic_ms().saturating_sub(settled);
        tick.sent += self.flush_outbound().await?;
        Ok(tick)
    }

    async fn run_command(
        &mut self,
        command: RemoteCommand,
        commands: &mpsc::Receiver<RemoteCommand>,
    ) -> RemoteResult<bool> {
        self.turn_begin();
        match command {
            RemoteCommand::PullOnce { response } => {
                let result = match self.pull_interruptible(|| !commands.is_empty()).await {
                    Ok(mut tick) => match self.subscription_ready_write().await {
                        Ok(ready) => {
                            tick.merge(ready);
                            self.tick_release(&mut tick)?;
                            Ok(tick)
                        }
                        Err(error) => Err(error),
                    },
                    Err(error) => Err(error),
                };
                response.send(result).ok();
            }
            RemoteCommand::PullReady {
                local_progress,
                response,
            } => {
                let result = self
                    .pull_ready_interruptible(local_progress, || !commands.is_empty())
                    .await;
                response.send(result).ok();
            }
            RemoteCommand::DocPush { response } => {
                let result = self.doc_push().await;
                response.send(result).ok();
            }
            RemoteCommand::ScopeWrite { scope, response } => {
                response.send(self.scope_write(scope)).ok();
            }
            RemoteCommand::Identity { response } => {
                response.send(self.identity().await).ok();
            }
            RemoteCommand::Close { response } => {
                response.send(self.close().await).ok();
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn ensure_connected(&mut self) -> RemoteResult<usize> {
        self.ensure_auth_configured().await?;
        let mut sent = 0;
        if !self.connected {
            self.connect_transport().await?;
            sent += 1;
        }
        sent += self.flush_outbound().await?;
        Ok(sent)
    }

    async fn connect_transport(&mut self) -> RemoteResult<()> {
        let request = ConnectRequest {
            sync_url: self.config.deployment_url.sync_url(),
            convex_client_header: self.config.convex_client_header.clone(),
            session_id: SessionId::new(Uuid::new_v4()),
            connection_count: self.connection_count,
            last_close_reason: self.last_close_reason.clone(),
            max_observed_timestamp: self.base.max_observed_timestamp(),
            client_ts: Some(0),
        };
        self.transport.connect(request).await?;
        self.connected = true;
        Ok(())
    }

    async fn ensure_auth_configured(&mut self) -> RemoteResult<()> {
        if self.auth_configured {
            return Ok(());
        }
        self.refresh_auth().await
    }

    async fn refresh_auth(&mut self) -> RemoteResult<()> {
        match &self.config.auth {
            RemoteAuth::None => {}
            RemoteAuth::Fetcher(fetcher) => {
                let token = match (fetcher.as_ref())(false).await {
                    Ok(token) => token,
                    Err(e) => return Err(RemoteError::Auth(e.to_string())),
                };
                self.base
                    .set_auth_fetcher(Some(cached_first_token_fetcher(token, Arc::clone(fetcher))))
                    .await;
            }
        }
        self.auth_configured = true;
        Ok(())
    }

    async fn flush_outbound(&mut self) -> RemoteResult<usize> {
        let mut sent = 0;
        while let Some(message) = self.base.pop_next_message() {
            if let Err(e) = self.transport.send(message).await {
                self.reconnect(format!("TransportSendError: {e}")).await?;
                continue;
            }
            sent += 1;
        }
        Ok(sent)
    }

    async fn receive_once_before(
        &mut self,
        deadline: u64,
        operation: &'static str,
    ) -> RemoteResult<RemoteTick> {
        let timeout = self.receive_timeout_before(deadline, operation)?;
        self.receive_once_with_timeout(timeout).await
    }

    async fn receive_once_with_timeout(&mut self, timeout: Duration) -> RemoteResult<RemoteTick> {
        let event = self.transport.receive(timeout).await;
        let mut tick = self.receive_event(event).await?;
        tick.sent += self.flush_outbound().await?;
        tick.merge(self.remote_settlement_write()?);
        Ok(tick)
    }

    async fn receive_event(
        &mut self,
        event: RemoteResult<TransportEvent>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let event = match event {
            Ok(event) => event,
            Err(e) => {
                tick.reconnected = self
                    .reconnect(format!("TransportReceiveError: {e}"))
                    .await?;
                tick.connected = Some(tick.reconnected);
                if tick.reconnected {
                    tick.sent += self.flush_outbound().await?;
                }
                return Ok(tick);
            }
        };
        match event {
            TransportEvent::ServerMessage(message) => {
                tick.received = 1;
                match &message {
                    convex_sync_types::ServerMessage::Transition { end_version, .. } => {
                        self.results_ts = Some(server_ts_ms(end_version.ts));
                    }
                    convex_sync_types::ServerMessage::MutationResponse {
                        request_id,
                        ts: Some(ts),
                        ..
                    } => {
                        self.mutation_ts.insert(*request_id, server_ts_ms(*ts));
                    }
                    _ => {}
                }
                #[cfg(test)]
                let trace_step = match &message {
                    convex_sync_types::ServerMessage::MutationResponse { .. } => {
                        "mutation_response"
                    }
                    convex_sync_types::ServerMessage::Transition { .. } => "transition",
                    _ => "ingress",
                };
                match self.base.receive_message(message) {
                    Ok(Some(_) | None) => {
                        #[cfg(test)]
                        self.actor_trace
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .push(trace_step);
                    }
                    Err(reason) => {
                        tick.reconnected = self.reconnect(reason).await?;
                        tick.connected = Some(tick.reconnected);
                        if tick.reconnected {
                            tick.sent += self.flush_outbound().await?;
                        }
                    }
                }
            }
            TransportEvent::Timeout => {}
            TransportEvent::Wake => self.reconnect_wake_armed = false,
            TransportEvent::Closed(reason) => {
                tick.reconnected = self.reconnect(reason).await?;
                tick.connected = Some(tick.reconnected);
                if tick.reconnected {
                    tick.sent += self.flush_outbound().await?;
                }
            }
        }
        Ok(tick)
    }

    async fn subscription_ready_write(&mut self) -> RemoteResult<RemoteTick> {
        let tables = self.schema_table_names()?;
        let mut tick = self.ensure_live_subscription(&tables).await?;
        tick.merge(self.drive_remote_write(WriteAdmission::Next).await?);
        tick.sent += self.flush_outbound().await?;
        Ok(tick)
    }

    /// Drive the active page write to completion while keeping the push lane moving.
    ///
    /// A page write is a store job that can take a while; settlements that land meanwhile release
    /// the next queued push here rather than waiting for the write to finish, so pull work never
    /// paces the push lane. The reverse dependency stays: a new page write starts only once the
    /// in-flight window is empty, so an echo can never displace a head whose verdict is pending.
    async fn drive_remote_write(&mut self, admission: WriteAdmission) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        while self.remote_write_active.is_some() {
            match self.wait_for_actor_event(None).await {
                ActorEvent::Transport(received) => {
                    let started = self.clock.monotonic_ms();
                    let received = self.receive_event(received).await?;
                    tick.merge(received);
                    tick.sent += self.flush_outbound().await?;
                    let received_at = self.clock.monotonic_ms();
                    tick.receive_ms += received_at.saturating_sub(started);
                    tick.merge(self.remote_settlement_write()?);
                    let settled = self.clock.monotonic_ms();
                    tick.settle_ms += settled.saturating_sub(received_at);
                    tick.merge(self.dispatch_ready_remote_pushes().await?);
                    let dispatched = self.clock.monotonic_ms();
                    tick.dispatch_ms += dispatched.saturating_sub(settled);
                    tick.merge(self.queue_changed_subscription_results(admission).await?);
                    tick.plan_ms += self.clock.monotonic_ms().saturating_sub(dispatched);
                }
                ActorEvent::RemoteWrite(applied) => {
                    tick.page_write_ms += self
                        .clock
                        .monotonic_ms()
                        .saturating_sub(self.remote_write_started_at);
                    tick.merge(self.complete_remote_write(applied).await?);
                    tick.merge(self.queue_changed_subscription_results(admission).await?);
                    tick.sent += self.flush_outbound().await?;
                }
                ActorEvent::Command(_) => unreachable!(),
            }
        }
        Ok(tick)
    }

    fn remote_settlement_write(&mut self) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        self.progress_settlement_write()?;
        while let Some((inflight, result)) = self.remote_push_result_read()? {
            #[cfg(test)]
            self.actor_trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push("settlement");
            if self.replay_lane.is_discarding() {
                continue;
            }
            let settled_at = self.clock.monotonic_ms();
            let hosted_ms = settled_at.saturating_sub(inflight.sent_at);
            tick.push_hosted_ms_max = tick.push_hosted_ms_max.max(hosted_ms);
            let committed_at = self.mutation_ts.remove(&inflight.request_id);
            self.last_push_settled_at = Some(settled_at);
            if matches!(result, FunctionResult::Value(_)) {
                self.last_reported_consumed_seq = Some(
                    self.last_reported_consumed_seq
                        .map_or(inflight.consumed_seq, |seq| seq.max(inflight.consumed_seq)),
                );
            }
            self.remote_result_write(inflight.kind, hosted_ms, committed_at, &result, &mut tick)?;
        }
        if self.inflight_remote_push.is_empty() {
            self.replay_lane = self.replay_lane.settle_window();
        }
        Ok(tick)
    }

    fn remote_push_result_read(
        &mut self,
    ) -> RemoteResult<Option<(InflightRemotePush, FunctionResult)>> {
        let Some(mut inflight) = self.inflight_remote_push.pop_front() else {
            return Ok(None);
        };
        match inflight.result.try_recv() {
            Ok(result) => Ok(Some((inflight, result))),
            Err(oneshot::error::TryRecvError::Empty) => {
                self.inflight_remote_push.push_front(inflight);
                Ok(None)
            }
            Err(oneshot::error::TryRecvError::Closed) if self.replay_lane.is_discarding() => {
                Ok(None)
            }
            Err(oneshot::error::TryRecvError::Closed) => Err(RemoteError::Protocol(
                "remote push response channel closed".to_owned(),
            )),
        }
    }

    fn remote_result_write(
        &mut self,
        kind: InflightRemotePushKind,
        hosted_ms: u64,
        committed_at: Option<f64>,
        result: &FunctionResult,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        match kind {
            InflightRemotePushKind::Mutation { envelope } => self.remote_mutation_settle(
                envelope.as_ref(),
                hosted_ms,
                committed_at,
                result,
                tick,
            ),
        }
    }

    fn remote_mutation_settle(
        &mut self,
        envelope: &PushEnvelope,
        hosted_ms: u64,
        committed_at: Option<f64>,
        result: &FunctionResult,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        if self.remote_mutation_replay_write(envelope, result)? {
            return Ok(());
        }
        self.remote_mutation_complete(envelope, hosted_ms, committed_at, result, tick)
    }

    fn remote_mutation_replay_write(
        &mut self,
        envelope: &PushEnvelope,
        result: &FunctionResult,
    ) -> RemoteResult<bool> {
        let Some(prior_outcome) = mutation_reuse_prior_outcome(result) else {
            return Ok(false);
        };
        if prior_outcome == PushOutcome::Applied || envelope.replay_id != envelope.mutation_id {
            return Err(function_result_error(WIRE_ENDPOINT_PUSH, result));
        }
        let replay_id = format!("replay:{}", Uuid::new_v4());
        self.store.remote_push_replay_write(
            &envelope.mutation_id,
            envelope.commit_seq,
            &envelope.replay_id,
            &replay_id,
            self.clock.now_ms()?,
        )?;
        // The prior attempt was terminal without applying app effects. Drain every request already
        // sent behind it, then prepare the unchanged durable mutation again under the persisted
        // replay id. Waiting for a changed pull result here can deadlock forever: a rejected
        // attempt has no hosted aftermath, so an unchanged live subscription emits no new
        // snapshot. A genuinely stale merge retry still receives the ordinary `rebase` outcome,
        // whose separate path waits for the authoritative page write.
        self.replay_lane = self.replay_lane.discard_window();
        Ok(true)
    }

    fn remote_mutation_complete(
        &mut self,
        envelope: &PushEnvelope,
        hosted_ms: u64,
        committed_at: Option<f64>,
        result: &FunctionResult,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let (settlement, outcome) = self.complete_remote_push(
            envelope,
            result,
            RemoteTick::default(),
            hosted_ms,
            committed_at,
        )?;
        tick.merge(settlement);
        if self.replay_lane.is_waiting_for_remote_write() {
            // A rebase leaves the current durable envelope at the queue front. Drain the
            // already-sent suffix before pulling and preparing it again; dropping those receivers
            // would let a late hosted result poison the next attempt.
            self.replay_lane = self.replay_lane.discard_window();
        } else if matches!(outcome, PushOutcome::Conflict | PushOutcome::Rejected) {
            self.replay_lane = self.replay_lane.invalidate_window();
        }
        Ok(())
    }

    async fn queue_changed_subscription_results(
        &mut self,
        admission: WriteAdmission,
    ) -> RemoteResult<RemoteTick> {
        if self.remote_write_active.is_some() {
            return Ok(RemoteTick::default());
        }
        let pending = self.pull_changed_results(&BTreeSet::new());
        let mut tick = RemoteTick::default();
        for (key, result) in pending {
            tick.pull_attempted += 1;
            tick.merge(self.enqueue_pull_result(result, &key).await?);
        }
        tick.merge(self.start_next_remote_write(admission));
        Ok(tick)
    }

    async fn reconnect(&mut self, reason: String) -> RemoteResult<bool> {
        self.connected = false;
        self.connection_count = self.connection_count.saturating_add(1);
        self.last_close_reason = reason;
        if let Err(error) = self.connect_transport().await {
            if error.is_transient() {
                return Ok(false);
            }
            return Err(error);
        }
        if let RemoteAuth::Fetcher(fetcher) = &self.config.auth {
            let fetcher = Arc::clone(fetcher);
            let Ok(token) = (fetcher.as_ref())(true).await else {
                self.connected = false;
                return Ok(false);
            };
            self.base
                .set_auth_fetcher(Some(reconnect_token_fetcher(token, fetcher)))
                .await;
        }
        self.base.resend_ongoing_queries_mutations().await;
        Ok(true)
    }

    async fn ensure_live_subscription(&mut self, _tables: &[String]) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let (added, subscribed) = self.subscribe_missing().await?;
        tick.merge(subscribed);
        tick.merge(self.remove_retired_subscriptions()?);
        tick.sent += self.flush_outbound().await?;

        let mut pending = Vec::new();
        for (key, subscriber_id) in added {
            let deadline = self.deadline_after(self.config.timing.operation_timeout);
            let (result, query_tick) = self
                .wait_for_query_result_with_tick(subscriber_id, deadline)
                .await?;
            tick.merge(query_tick);
            pending.push((key, result));
        }
        let pending_keys = pending
            .iter()
            .map(|(key, _)| key.clone())
            .collect::<std::collections::BTreeSet<_>>();
        pending.extend(self.pull_changed_results(&pending_keys));
        for (key, result) in pending {
            tick.pull_attempted += 1;
            tick.merge(self.enqueue_pull_result(result, &key).await?);
        }
        tick.merge(self.start_next_remote_write(WriteAdmission::Next));
        tick.sent += self.flush_outbound().await?;
        Ok(tick)
    }

    async fn subscribe_missing(
        &mut self,
    ) -> RemoteResult<(Vec<(String, convex::base_client::SubscriberId)>, RemoteTick)> {
        let mut added = Vec::new();
        let mut tick = RemoteTick::default();
        for subscription in self.scope.subscriptions.clone() {
            let key = remote_subscription_key(&subscription)?;
            if self
                .pull_subscriptions
                .iter()
                .any(|active| active.key == key)
                || self.cursor_boundary_missing.contains(&key)
            {
                continue;
            }
            let (active, subscribed) = self.pull_subscribe(subscription, key.clone()).await?;
            tick.merge(subscribed);
            let Some(active) = active else {
                tick.merge(self.report_missing_cursor_boundary(key));
                continue;
            };
            added.push((key, active.subscriber_id));
            self.pull_subscriptions.push(active);
        }
        Ok((added, tick))
    }

    /// Settle one subscription whose hosted cursor boundary is gone, as a diagnostic on this tick
    /// rather than a failure of it.
    ///
    /// The boundary cannot come back, so the subscription is held exactly as
    /// [`Self::pull_result_already_failed`] holds a manifest that can never apply — reported once,
    /// then silent. It is survivable for the same reason: the failure is scoped to the one
    /// subscription whose args named the evicted boundary, and every other subscription, the
    /// settlement write, and the push lane still have work this turn that is unaffected by it.
    fn report_missing_cursor_boundary(&mut self, key: String) -> RemoteTick {
        let error = RemoteError::Protocol(format!(
            "hosted cursor boundary was not found for subscription {key}"
        ));
        self.cursor_boundary_missing.insert(key);
        RemoteTick {
            pull_attempted: 1,
            pull_diagnostics: 1,
            pull_error: Some(error.describe()),
            ..RemoteTick::default()
        }
    }

    fn remove_retired_subscriptions(&mut self) -> RemoteResult<RemoteTick> {
        let desired = self
            .scope
            .subscriptions
            .iter()
            .map(remote_subscription_key)
            .collect::<RemoteResult<BTreeSet<_>>>()?;
        self.scope_pending_removals
            .retain(|key| !desired.contains(key));
        self.cursor_boundary_missing
            .retain(|key| desired.contains(key));
        let tick = RemoteTick::default();
        for key in std::mem::take(&mut self.scope_pending_removals) {
            if self
                .remote_write_active
                .as_ref()
                .is_some_and(|active| active.pending.subscription == key)
            {
                self.scope_pending_removals.insert(key);
                continue;
            }
            if let Some(index) = self
                .pull_subscriptions
                .iter()
                .position(|subscription| subscription.key == key)
            {
                let active = self.pull_subscriptions.remove(index);
                self.base.unsubscribe(active.subscriber_id);
            }
            self.remote_write_pending.remove(&key);
            self.remote_write_order.retain(|queued| queued != &key);
            self.stage_remote_write(PendingRemoteWrite {
                pull_changes: 0,
                result: None,
                subscription: key,
                write: RemoteWrite::SubscriptionDelete {
                    now_ms: self.clock.now_ms()?,
                },
            });
        }
        Ok(tick)
    }

    async fn pull_subscribe(
        &mut self,
        subscription: RemoteSubscription,
        key: String,
    ) -> RemoteResult<(Option<PullSubscription>, RemoteTick)> {
        let (resolution, mut tick) = self
            .resolve_subscription_cursor(&subscription, &key)
            .await?;
        let CursorResolution::Resolved { pull_args, cursor } = resolution else {
            return Ok((None, tick));
        };
        let args = pull::args(&self.config.runtime, &pull_args)?;
        tick.sent += self.ensure_connected().await?;
        let path = RemoteFunction::parse(&subscription.pull_fn)?.into_udf_path();
        let subscriber_id = self.base.subscribe(path, args);
        match self.flush_outbound().await {
            Ok(sent) => tick.sent += sent,
            Err(e) => {
                self.base.unsubscribe(subscriber_id);
                self.flush_outbound().await.ok();
                return Err(e);
            }
        }
        Ok((
            Some(PullSubscription {
                last_result: None,
                last_failed_result: None,
                key,
                subscriber_id,
                cursor,
            }),
            tick,
        ))
    }

    async fn resolve_subscription_cursor(
        &mut self,
        subscription: &RemoteSubscription,
        key: &str,
    ) -> RemoteResult<(CursorResolution, RemoteTick)> {
        let Some(request) = &subscription.cursor else {
            return Ok((
                CursorResolution::Resolved {
                    pull_args: subscription.pull_args.clone(),
                    cursor: None,
                },
                RemoteTick::default(),
            ));
        };
        let mut tick = RemoteTick::default();
        let hosted = if let Some(cursor) = self.store.remote_cursor_read(key)? {
            cursor
        } else {
            let mut cursor = None;
            let mut resolved = None;
            for _ in 0..1_024 {
                let args = pull::cursor_args(
                    &self.config.runtime,
                    &subscription.pull_fn,
                    &subscription.pull_args,
                    &request.path,
                    &request.boundary,
                    cursor.as_deref(),
                )?;
                let (result, queried) = self
                    .query_with_tick(protocol::pull_function()?, args)
                    .await?;
                tick.merge(queried);
                let FunctionResult::Value(value) = result else {
                    return Err(function_result_error(WIRE_ENDPOINT_PULL, &result));
                };
                let page = pull::decode_cursor(value)?;
                if page.found {
                    resolved = page.cursor;
                    break;
                }
                if page.is_done || page.cursor.is_none() {
                    break;
                }
                cursor = page.cursor;
            }
            let Some(resolved) = resolved else {
                return Ok((CursorResolution::Missing, tick));
            };
            resolved
        };
        let mut args = subscription.pull_args.clone();
        json_pointer_write(
            &mut args,
            &request.path,
            serde_json::Value::String(hosted.clone()),
        )?;
        Ok((
            CursorResolution::Resolved {
                pull_args: args,
                cursor: Some(hosted),
            },
            tick,
        ))
    }

    fn pull_changed_results(
        &self,
        pending_keys: &BTreeSet<String>,
    ) -> Vec<(String, FunctionResult)> {
        self.pull_subscriptions
            .iter()
            .filter(|subscription| !pending_keys.contains(&subscription.key))
            .filter_map(|subscription| {
                self.base
                    .latest_results()
                    .get(&subscription.subscriber_id)
                    .filter(|result| {
                        self.observed_remote_result(&subscription.key) != Some(*result)
                    })
                    .cloned()
                    .map(|result| (subscription.key.clone(), result))
            })
            .collect()
    }

    fn pull_subscriptions_clear(&mut self) {
        self.retire_prefetch_window();
        for subscription in self.pull_subscriptions.drain(..) {
            self.base.unsubscribe(subscription.subscriber_id);
        }
    }

    /// Durable replays the store still holds, counted without hydrating any of them.
    fn durable_push_depth(&self) -> RemoteResult<usize> {
        Ok(self.store.remote_pending_read()?.mutations)
    }

    fn has_pending_push(&self) -> RemoteResult<bool> {
        Ok(!self.inflight_remote_push.is_empty() || self.durable_push_depth()? > 0)
    }

    /// Queue a consumed-progress report when the sequence moved since the last one landed.
    ///
    /// Pushes carry the sequence themselves, so this is only needed once the push lane is idle,
    /// and it goes out the way a push does: written to the socket here and settled by whichever
    /// later receive brings its response. An actor turn never waits on the deployment for it.
    fn dispatch_consumed_progress(&mut self, idle_only: bool) -> RemoteResult<()> {
        if self.inflight_progress.is_some() {
            return Ok(());
        }
        let consumed_seq = self.store.remote_consumed_seq()?;
        if self
            .last_reported_consumed_seq
            .is_some_and(|reported| reported >= consumed_seq)
        {
            return Ok(());
        }
        if idle_only
            && self.last_push_settled_at.is_some_and(|settled_at| {
                self.clock.monotonic_ms().saturating_sub(settled_at) < PROGRESS_IDLE_MS
            })
        {
            return Ok(());
        }
        let replica_id = push::replica_id_hex(self.store.replica_id()?);
        let args = push::progress_args(&replica_id, consumed_seq, &self.config.runtime)?;
        let (request_id, result) = self
            .base
            .mutation_with_request_id(protocol::push_function()?.into_udf_path(), args);
        self.inflight_progress = Some(InflightProgress {
            consumed_seq,
            request_id,
            result,
        });
        Ok(())
    }

    fn progress_settlement_write(&mut self) -> RemoteResult<()> {
        let Some(inflight) = self.inflight_progress.as_mut() else {
            return Ok(());
        };
        let result = match inflight.result.try_recv() {
            Ok(result) => result,
            Err(oneshot::error::TryRecvError::Empty) => return Ok(()),
            Err(oneshot::error::TryRecvError::Closed) => {
                self.inflight_progress = None;
                if self.replay_lane.is_discarding() {
                    return Ok(());
                }
                return Err(RemoteError::Protocol(
                    "progress response channel closed".to_owned(),
                ));
            }
        };
        let inflight = self
            .inflight_progress
            .take()
            .expect("the settled progress report was just borrowed");
        self.mutation_ts.remove(&inflight.request_id);
        if !matches!(result, FunctionResult::Value(Value::Null)) {
            return Err(function_result_error(WIRE_ENDPOINT_PUSH, &result));
        }
        self.last_reported_consumed_seq = Some(inflight.consumed_seq);
        Ok(())
    }

    /// Report the consumed sequence and wait for the deployment to take it. Only `close` affords
    /// this wait; a resident actor turn dispatches and moves on.
    async fn settle_consumed_progress(&mut self) -> RemoteResult<()> {
        self.ensure_connected().await?;
        self.dispatch_consumed_progress(false)?;
        self.flush_outbound().await?;
        let deadline = self.deadline_after(self.config.timing.operation_timeout);
        while self.inflight_progress.is_some() {
            self.ensure_before(deadline, "progress")?;
            let received = self.receive_once_before(deadline, "progress").await?;
            self.carry_tick(received);
            self.progress_settlement_write()?;
        }
        Ok(())
    }

    async fn wait_for_query_result(
        &mut self,
        subscriber_id: convex::base_client::SubscriberId,
        deadline: u64,
    ) -> RemoteResult<FunctionResult> {
        let (result, tick) = self
            .wait_for_query_result_with_tick(subscriber_id, deadline)
            .await?;
        self.carry_tick(tick);
        Ok(result)
    }

    async fn wait_for_query_result_with_tick(
        &mut self,
        subscriber_id: convex::base_client::SubscriberId,
        deadline: u64,
    ) -> RemoteResult<(FunctionResult, RemoteTick)> {
        let mut tick = RemoteTick::default();
        loop {
            if let Some(result) = self.base.latest_results().get(&subscriber_id) {
                return Ok((result.clone(), tick));
            }
            match self.wait_once_for_query(deadline).await {
                Ok(received) => tick.merge(received),
                Err(error) => {
                    self.carry_tick(tick);
                    return Err(error);
                }
            }
        }
    }

    async fn wait_once_for_query(&mut self, deadline: u64) -> RemoteResult<RemoteTick> {
        self.ensure_before(deadline, "query")?;
        self.receive_once_before(deadline, "query").await
    }

    async fn drain_uploads(&mut self) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if !self.store.upload_has_pending()? {
            return Ok(tick);
        }
        let owner = self.upload_owner()?;
        for _ in 0..UPLOAD_DRAIN_LIMIT {
            let now_ms = self.clock.now_ms()?;
            let lease_until_ms =
                now_ms.saturating_add(duration_millis_i64(self.config.timing.operation_timeout));
            let Some(upload) = self.store.upload_lease_write(UploadLeaseWrite::Claimed {
                local_storage_id: None,
                owner: owner.clone(),
                now_ms,
                lease_until: lease_until_ms,
            })?
            else {
                break;
            };
            if let Some(storage_id) = self.mapped_storage_id(&upload.local_storage_id)? {
                let completed = self.store.upload_complete(
                    &upload.local_storage_id,
                    &owner,
                    &storage_id,
                    self.clock.now_ms()?,
                )?;
                if !completed {
                    return Err(RemoteError::Protocol(format!(
                        "mapped upload {} could not be completed",
                        upload.local_storage_id
                    )));
                }
                continue;
            }
            match self.upload_claimed(&upload).await {
                Ok((storage_id, upload_tick)) => {
                    tick.merge(upload_tick);
                    let completed = self.store.upload_complete(
                        &upload.local_storage_id,
                        &owner,
                        &storage_id,
                        self.clock.now_ms()?,
                    )?;
                    if !completed {
                        return Err(RemoteError::Protocol(format!(
                            "claimed upload {} could not be completed",
                            upload.local_storage_id
                        )));
                    }
                }
                Err(error) => {
                    let pending = self.store.upload_lease_write(UploadLeaseWrite::Pending {
                        local_storage_id: upload.local_storage_id.clone(),
                        owner: owner.clone(),
                        now_ms: self.clock.now_ms()?,
                    });
                    if let Err(pending_error) = pending {
                        return Err(RemoteError::Storage(pending_error));
                    }
                    return Err(error);
                }
            }
        }
        Ok(tick)
    }

    fn mapped_storage_id(&self, local_storage_id: &str) -> RemoteResult<Option<String>> {
        let Some(mapping) = self.store.id_read("_storage", local_storage_id)? else {
            return Ok(None);
        };
        Ok(match mapping.mapping {
            IdMappingContent::Mapped { convex_id } => Some(convex_id),
            IdMappingContent::Local | IdMappingContent::Deleted { .. } => None,
        })
    }

    async fn upload_claimed(
        &mut self,
        upload: &PendingUpload,
    ) -> RemoteResult<(String, RemoteTick)> {
        let bytes = self
            .store
            .blob_read(&upload.local_storage_id)?
            .ok_or_else(|| {
                RemoteError::Protocol(format!(
                    "pending upload {} is missing local blob bytes",
                    upload.local_storage_id
                ))
            })?;
        let size = i64::try_from(bytes.len()).map_err(|_| {
            RemoteError::Protocol(format!(
                "pending upload {} is too large to size as i64",
                upload.local_storage_id
            ))
        })?;
        if size != upload.size {
            return Err(RemoteError::Protocol(format!(
                "pending upload {} size mismatch: queue={}, blob={}",
                upload.local_storage_id, upload.size, size
            )));
        }
        let sha256 = sha256_hex(&bytes);
        if sha256 != upload.sha256 {
            return Err(RemoteError::Protocol(format!(
                "pending upload {} sha256 mismatch",
                upload.local_storage_id
            )));
        }
        let (result, result_tick) = self
            .mutation_with_tick(
                protocol::upload_function()?,
                upload::args(upload, &self.config.runtime)?,
            )
            .await?;
        let FunctionResult::Value(value) = result else {
            return Err(function_result_error(WIRE_ENDPOINT_UPLOAD, &result));
        };
        let upload_url = upload::decode_upload_url(value)?;
        let owner = self.upload_owner()?;
        self.upload_lease_write(upload, &owner)?;
        let receipt = self
            .uploader
            .upload(RemoteUploadRequest {
                bytes,
                content_type: upload.content_type.clone(),
                local_storage_id: upload.local_storage_id.clone(),
                sha256: upload.sha256.clone(),
                size: upload.size,
                upload_url,
            })
            .await?;
        if receipt.storage_id.is_empty() {
            return Err(RemoteError::Protocol(
                "upload response returned empty storageId".to_owned(),
            ));
        }
        self.upload_lease_write(upload, &owner)?;
        Ok((receipt.storage_id, result_tick))
    }

    fn upload_lease_write(&self, upload: &PendingUpload, owner: &str) -> RemoteResult<()> {
        let now_ms = self.clock.now_ms()?;
        let lease_until_ms =
            now_ms.saturating_add(duration_millis_i64(self.config.timing.operation_timeout));
        let claimed = self.store.upload_lease_write(UploadLeaseWrite::Claimed {
            local_storage_id: Some(upload.local_storage_id.clone()),
            owner: owner.to_owned(),
            now_ms,
            lease_until: lease_until_ms,
        })?;
        if claimed.is_some() {
            Ok(())
        } else {
            Err(RemoteError::Protocol(format!(
                "claimed upload {} lost its lease",
                upload.local_storage_id
            )))
        }
    }

    fn upload_owner(&self) -> RemoteResult<String> {
        Ok(format!(
            "remote:{}",
            push::replica_id_hex(self.store.replica_id()?)
        ))
    }

    /// Submit the dependency-ready durable replay prefix to Convex's ordered mutation queue.
    pub(crate) async fn doc_push(&mut self) -> RemoteResult<RemoteDocPush> {
        let mut tick = RemoteTick::default();
        // A browser pull may yield to this foreground request immediately after consuming the
        // rebase settlement, before it queues the changed subscription result. Reconcile that
        // deferred result here. Otherwise every later pull can observe only a transport timeout
        // while the rebase wait permanently rejects the retained envelope.
        if self.replay_lane.is_waiting_for_remote_write() {
            tick.merge(
                self.queue_changed_subscription_results(WriteAdmission::Next)
                    .await?,
            );
            tick.merge(self.drive_remote_write(WriteAdmission::Next).await?);
            self.release_unsatisfiable_rebase_wait();
        }
        if self.replay_lane.is_waiting_for_remote_write() {
            self.tick_release(&mut tick)?;
            return Ok(RemoteDocPush {
                state: RemoteDocPushState::Blocked,
                tick,
            });
        }
        tick.merge(self.finish_active_remote_write_before_replay().await?);
        tick.merge(self.dispatch_ready_remote_pushes().await?);
        self.tick_release(&mut tick)?;
        Ok(RemoteDocPush {
            state: self.push_queue_state()?,
            tick,
        })
    }

    /// Decide what the hosted push lane may start next.
    ///
    /// The lane state, the durable queue, and the window already in flight all meet here and
    /// nowhere else, so the queue is read exactly once per decision and there is no remembered
    /// answer to invalidate. Reads only: every consequence is applied by
    /// [`Self::dispatch_ready_remote_pushes`].
    fn arbitrate_push_dispatch(&self) -> RemoteResult<PushDispatch> {
        match self.replay_lane {
            ReplayLane::Ready => {}
            ReplayLane::Invalidated if self.inflight_remote_push.is_empty() => {}
            ReplayLane::Invalidated
            | ReplayLane::Discarding
            | ReplayLane::RebaseWait
            | ReplayLane::RebaseWaitDiscarding => return Ok(PushDispatch::Hold),
        }
        let hosted = self
            .inflight_remote_push
            .iter()
            .map(|inflight| match &inflight.kind {
                InflightRemotePushKind::Mutation { envelope, .. } => {
                    (envelope.mutation_id.as_str(), envelope.commit_seq)
                }
            })
            .collect::<Vec<_>>();
        if hosted.len() >= REPLAY_INFLIGHT_LIMIT {
            return Ok(PushDispatch::Hold);
        }
        let mut queued = self
            .store
            .remote_push_envelope_read(REPLAY_INFLIGHT_LIMIT)?
            .into_iter()
            .map(|json| push::decode_envelope(&json))
            .collect::<RemoteResult<Vec<_>>>()?;
        for (queued, (mutation_id, commit_seq)) in queued.iter().zip(&hosted) {
            if queued.mutation_id != *mutation_id || queued.commit_seq != *commit_seq {
                return Ok(PushDispatch::Diverged);
            }
        }
        if queued.len() <= hosted.len() {
            return Ok(PushDispatch::Hold);
        }
        let mut ready = queued.split_off(hosted.len());
        ready.truncate(REPLAY_INFLIGHT_LIMIT - hosted.len());
        for envelope in &mut ready {
            self.prepare_transport_runtime(envelope)?;
        }
        Ok(PushDispatch::Send(ready))
    }

    async fn dispatch_ready_remote_pushes(&mut self) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let ready = match self.arbitrate_push_dispatch()? {
            PushDispatch::Hold => return Ok(tick),
            PushDispatch::Diverged => {
                // A local commit can make the durable prefix change while an older window is
                // already hosted (for example, a store whose commit-sequence cache was
                // seeded below a retained push envelope). Keep every durable envelope, drain the
                // original receivers without adopting their out-of-order results, then replay the
                // stable durable order. Their persisted replay IDs make any hosted success return
                // the same cached settlement rather than execute twice.
                self.replay_lane = self.replay_lane.discard_window();
                return Ok(tick);
            }
            PushDispatch::Send(ready) => ready,
        };
        let replica_id = push::replica_id_hex(self.store.replica_id()?);
        let consumed_seq = self.store.remote_consumed_seq()?;
        tick.sent += self.ensure_connected().await?;
        for mut envelope in ready {
            if !self.prepare_pending_envelope(&mut envelope)? {
                break;
            }
            let args = push::mutation_args(&envelope, &replica_id, consumed_seq)?;
            let (request_id, result) = self
                .base
                .mutation_with_request_id(protocol::push_function()?.into_udf_path(), args);
            self.inflight_remote_push.push_back(InflightRemotePush {
                kind: InflightRemotePushKind::Mutation {
                    envelope: Box::new(envelope),
                },
                request_id,
                result,
                sent_at: self.clock.monotonic_ms(),
                consumed_seq,
            });
            tick.push_attempted += 1;
        }
        tick.sent += self.flush_outbound().await?;
        Ok(tick)
    }

    fn prepare_transport_runtime(&self, envelope: &mut PushEnvelope) -> RemoteResult<()> {
        let queued = &envelope.runtime;
        let current = &self.config.runtime;
        if queued.contract_id != current.contract_id {
            return Err(RemoteError::DeploymentMismatch(format!(
                "queued mutation {} uses wire contract {} (this app uses {}); local data was preserved, so update the app before replaying it",
                envelope.mutation_id, queued.contract_id, current.contract_id
            )));
        }
        envelope.runtime.clone_from(current);
        Ok(())
    }

    fn prepare_pending_envelope(&self, envelope: &mut PushEnvelope) -> RemoteResult<bool> {
        if !self.map_id_paths_to_hosted(&mut envelope.args, &envelope.id_paths)? {
            return Ok(false);
        }
        for base in &mut envelope.read_set {
            match base {
                storage::BaseVersion::Point {
                    table,
                    id,
                    version,
                    content_hash,
                    merge,
                } => {
                    let local_id = self.local_id_of(table, id)?;
                    if let Some(projection) = self.store.remote_doc_read(table, &local_id)? {
                        if projection.server_base.as_deref() == Some(content_hash.as_str())
                            && projection.logical_clock.is_finite()
                            && projection.logical_clock > *version
                        {
                            *version = projection.logical_clock;
                        }
                    }
                    self.refresh_merge_witnesses(table, &local_id, merge)?;
                    if let Some(hosted) = self.hosted_id_of(&local_id)? {
                        *id = hosted;
                    }
                }
                storage::BaseVersion::Range(range) => {
                    for member in &mut range.members {
                        if let Some(hosted) = self.hosted_id_of(member)? {
                            *member = hosted;
                        } else if is_unresolved_local_id(member) {
                            return Ok(false);
                        }
                    }
                    if range.members.len() != range.member_hashes.len() {
                        return Err(RemoteError::Protocol(
                            "range witness member hashes are incomplete".to_owned(),
                        ));
                    }
                    let digest = range
                        .members
                        .iter()
                        .zip(range.member_hashes.iter())
                        .map(|(id, hash)| serde_json::json!({ "id": id, "hash": hash }))
                        .collect::<Vec<_>>();
                    range.members_hash = sha256_json(&digest)?;
                }
            }
        }
        self.prepare_merge_effects(&mut envelope.merge)?;
        for checkpoint in &mut envelope.revision_checkpoints {
            let snapshots = self
                .store
                .merge_materialize_read(&checkpoint.table, &checkpoint.row_id)?;
            if !snapshots.is_empty() {
                checkpoint.snapshots = snapshots;
            }
        }
        let mut after_images = Vec::with_capacity(envelope.after_images.len());
        for mut candidate in envelope.after_images.drain(..) {
            if let Some(hosted) = self.hosted_id_of(&candidate.row_id)? {
                candidate.row_id = hosted;
            } else if is_unresolved_local_id(&candidate.row_id) {
                continue;
            }
            after_images.push(candidate);
        }
        envelope.after_images = after_images;
        Ok(true)
    }

    /// Re-witness a point read's merge fields from the local manifest at dispatch.
    ///
    /// A witness states what this replica had integrated for the field when the group was
    /// authored; the hosted replay rebases when a foreign effect sits past it. The group itself
    /// never changes, but after a rebase the page write that released the wait has integrated that
    /// effect here, and the manifest's accepted cursor now names it. Sending the authored cursor
    /// again could only rebase again, so the witness follows the manifest. The manifest only ever
    /// advances through applied pulls and settlements, so this never regresses a witness.
    fn refresh_merge_witnesses(
        &self,
        table: &str,
        local_id: &str,
        witnesses: &mut [storage::MergeReadWitness],
    ) -> RemoteResult<()> {
        for witness in witnesses {
            let Some(manifest) = self
                .store
                .merge_manifest_read(table, local_id, &witness.field)?
            else {
                continue;
            };
            if manifest.epoch < witness.epoch {
                continue;
            }
            if manifest.epoch == witness.epoch && manifest.accepted_cursor.is_none() {
                continue;
            }
            witness.epoch = manifest.epoch;
            witness.cursor = manifest.accepted_cursor;
        }
        Ok(())
    }

    fn prepare_merge_effects(&self, effects: &mut [storage::MergeEffect]) -> RemoteResult<()> {
        for effect in effects {
            let local_id = self.local_id_of(&effect.table, &effect.row_id)?;
            if sha256_hex(&effect.payload) != effect.hash {
                return Err(RemoteError::Protocol(
                    "queued merge effect payload hash does not match its reference".to_owned(),
                ));
            }
            if let Some(hosted) = self.hosted_id_of(&local_id)? {
                effect.row_id = hosted;
            }
        }
        Ok(())
    }

    fn read_queued_envelope(&self) -> RemoteResult<Option<PushEnvelope>> {
        self.store
            .remote_push_envelope_read(1)?
            .into_iter()
            .next()
            .map(|json| push::decode_envelope(&json))
            .transpose()
    }

    fn map_id_paths_to_hosted(
        &self,
        args: &mut serde_json::Value,
        paths: &[String],
    ) -> RemoteResult<bool> {
        for path in paths {
            let value = args.pointer_mut(path).ok_or_else(|| {
                RemoteError::Protocol(format!(
                    "validator-derived argument path is missing: {path}"
                ))
            })?;
            let text = value.as_str().ok_or_else(|| {
                RemoteError::Protocol(format!("validator-derived ID path is not a string: {path}"))
            })?;
            if let Some(hosted) = self.hosted_id_of(text)? {
                *value = serde_json::Value::String(hosted);
            } else if is_unresolved_local_id(text) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The hosted id a local `table|suffix` id maps to, or `None` when the string
    /// is not an id-map entry (fresh insert, opaque scalar, non-id text).
    fn hosted_id_of(&self, text: &str) -> RemoteResult<Option<String>> {
        let Some((table, suffix)) = text.split_once('|') else {
            return Ok(None);
        };
        if suffix.is_empty() || !is_local_id_table(table) {
            return Ok(None);
        }
        Ok(self
            .store
            .id_read(table, text)?
            .and_then(|mapping| mapping.convex_id().map(str::to_owned)))
    }

    fn local_id_of(&self, table: &str, text: &str) -> RemoteResult<String> {
        Ok(self
            .store
            .id_local_read(table, text)?
            .unwrap_or_else(|| text.to_owned()))
    }

    fn push_queue_state(&self) -> RemoteResult<RemoteDocPushState> {
        Ok(if self.durable_push_depth()? == 0 {
            RemoteDocPushState::Settled
        } else {
            RemoteDocPushState::Blocked
        })
    }

    async fn push_after_remote_write_interruptible<F>(
        &mut self,
        should_yield: &mut F,
    ) -> RemoteResult<RemoteTick>
    where
        F: FnMut() -> bool,
    {
        let mut tick = RemoteTick::default();
        // The wait only ever clears on a completed page write, and a page write is only queued for
        // a subscription result that differs from the one already observed. Waiting longer cannot
        // produce one, so a host that drives replication without `doc_push` (every browser host
        // does) must still be able to conclude the wait is unsatisfiable here.
        self.release_unsatisfiable_rebase_wait();
        if self.replay_lane.is_waiting_for_remote_write() {
            return Ok(tick);
        }
        tick.merge(self.finish_active_remote_write_before_replay().await?);
        tick.merge(self.remote_settlement_write()?);
        // Dispatch owns no state between the settlement write and itself: it re-derives the ready
        // prefix from the durable queue every call, so a turn that stops here leaves the same work
        // for the next one rather than half of it.
        if should_yield() {
            return Ok(tick);
        }
        tick.merge(self.dispatch_ready_remote_pushes().await?);
        Ok(tick)
    }

    /// Adopt the server re-run verdict (§2/§11 D2): bind each inserted local id to its hosted id,
    /// count conflicts, and drain the settled envelope from the durable queue by `op_id`. LWW is
    /// demoted to pull-adoption order (e1 §8) — the server verdict is authoritative here, and the
    /// pull response delivers the authoritative rows the client converges on.
    #[allow(
        clippy::too_many_lines,
        reason = "one server verdict must settle IDs, schedules, uploads, revisions, and the envelope atomically"
    )]
    fn complete_remote_push(
        &mut self,
        envelope: &PushEnvelope,
        result: &FunctionResult,
        result_tick: RemoteTick,
        hosted_ms: u64,
        committed_at: Option<f64>,
    ) -> RemoteResult<(RemoteTick, PushOutcome)> {
        let mut tick = RemoteTick::default();
        let response = mutation_push_response(envelope, result)?;
        let response_outcome = response.outcome();
        let queued = self.read_queued_envelope()?.ok_or_else(|| {
            RemoteError::Protocol("remote push settlement lost its queued envelope".to_owned())
        })?;
        if queued.mutation_id != envelope.mutation_id || queued.commit_seq != envelope.commit_seq {
            return Err(RemoteError::Protocol(
                "remote push settlement is not at the durable queue front".to_owned(),
            ));
        }
        if response.mutation_id != envelope.mutation_id {
            return Err(RemoteError::Protocol(
                "remote push settlement mutation ID does not match its queued envelope".to_owned(),
            ));
        }
        let ids = validate_insert_settlement(&queued, &response)?;
        let schedules = validate_schedule_settlement(&queued, &response)?
            .into_iter()
            .map(|(local_id, server_id)| storage::RemoteScheduleMapping {
                local_id,
                server_id,
            })
            .collect();
        validate_upload_settlement(&queued, &response)?;
        let revisions = self.validate_revision_settlement(&queued, &response)?;
        let now = self.clock.now_ms()?;
        if response_outcome == PushOutcome::Rebase {
            tick.push_rebases += 1;
            let key = (envelope.mutation_id.clone(), envelope.commit_seq);
            if self.replay_rebase_retried.as_ref() == Some(&key) {
                self.replay_rebase_retried = None;
                let cause = RemoteMutationCause::new(
                    None,
                    "Replay was rebased twice against a merge witness that kept moving, so it was retired without applying. Its local after-image is retained as a revision.",
                );
                let retired =
                    self.reject_remote_push(envelope, Some(&cause), result_tick, hosted_ms)?;
                tick.merge(retired);
                return Ok((tick, PushOutcome::Rejected));
            }
            self.replay_rebase_retried = Some(key);
            self.wait_for_rebase_remote_write();
            tick.merge(result_tick);
            return Ok((tick, response_outcome));
        }
        self.replay_rebase_retried = None;
        let cause = response.reason.as_deref().map(|reason| {
            let code = match response.verdict {
                storage::PushVerdict::Rejected(code) => Some(code.as_str()),
                _ => None,
            };
            RemoteMutationCause::new(code, reason)
        });
        if cause.is_some() && tick.push_error.is_none() {
            tick.push_error = cause.as_ref().map(RemoteMutationCause::describe);
        }
        let producer = RemoteMutationSettlementProducer::new(
            &envelope.mutation_id,
            &envelope.function,
            response.verdict,
        )
        .expect("non-rebase push verdict produces a terminal settlement")
        .cause(cause)
        .hosted_ms(hosted_ms);
        let projections =
            self.authoritative_projections(&queued, envelope, &response, now, committed_at)?;
        let merge = if response_outcome == PushOutcome::Applied {
            if response.merge.len() != envelope.merge.len()
                || envelope.merge.len() != queued.merge.len()
            {
                return Err(RemoteError::Protocol(
                    "applied settlement merge acknowledgements do not match the envelope".to_owned(),
                ));
            }
            response
                .merge
                .iter()
                .zip(&envelope.merge)
                .zip(&queued.merge)
                .map(|((settled, prepared), local)| {
                    if prepared.table != local.table
                        || prepared.field != local.field
                        || prepared.kind != local.kind
                        || prepared.payload != local.payload
                        || prepared.effect_id != local.effect_id
                        || prepared.hash != local.hash
                        || settled.effect_id != prepared.effect_id
                        || settled.table != prepared.table
                        || settled.row_id != prepared.row_id
                        || settled.field != prepared.field
                        || settled.kind != prepared.kind
                        || settled.hash != prepared.hash
                    {
                        return Err(RemoteError::Protocol(
                            "applied settlement merge acknowledgement changed identity".to_owned(),
                        ));
                    }
                    Ok(storage::MergeRemoteWrite {
                        table: local.table.clone(),
                        id: local.row_id.clone(),
                        field: local.field.clone(),
                        kind: local.kind,
                        effect_id: local.effect_id.clone(),
                        payload: prepared.payload.clone(),
                        hash: prepared.hash.clone(),
                    })
                })
                .collect::<RemoteResult<Vec<_>>>()?
        } else {
            if !response.merge.is_empty() {
                return Err(RemoteError::Protocol(
                    "non-applied settlement carried merge acknowledgements".to_owned(),
                ));
            }
            Vec::new()
        };
        let outcome = match response_outcome {
            PushOutcome::Applied => storage::RemoteSettlementOutcome::Applied {
                ids,
                schedules,
                projections,
                merge,
            },
            PushOutcome::Conflict | PushOutcome::Rejected => {
                storage::RemoteSettlementOutcome::Rejected {
                    schedules: queued.local_schedule_ids.clone(),
                    targets: rejected_write_targets(&queued)
                        .into_iter()
                        .map(|(table, local_document_id)| {
                            let key = (table.clone(), local_document_id.clone());
                            let server_rev_id = revisions.get(&key).cloned();
                            storage::RemoteRowTarget {
                                retain: rejected_target_should_retain(
                                    &queued,
                                    &revisions,
                                    &key,
                                    matches!(response_outcome, PushOutcome::Rejected),
                                ),
                                server_rev_id,
                                table,
                                local_document_id,
                            }
                    })
                        .collect(),
                    projections,
                    merge: (!queued.merge.is_empty()).then(|| storage::MergeRejection {
                        code: if response_outcome == PushOutcome::Conflict {
                            storage::MergeGroupRejectionCode::IdentityConflict
                        } else {
                            storage::MergeGroupRejectionCode::BundleRejected
                        },
                        cause: storage::MergeRecoveryCause {
                            code: None,
                            message: if response_outcome == PushOutcome::Conflict {
                                "Hosted mutation rejected the authored merge group because its identity conflicted."
                            } else {
                                "Hosted mutation rejected the authored merge group."
                            }
                            .to_owned(),
                        },
                    }),
                }
            }
            PushOutcome::Rebase => {
                unreachable!("rebase settlements return before local settlement")
            }
        };
        let settled = self
            .store
            .remote_settlement_write(&storage::RemoteSettlementWrite {
                mutation_id: envelope.mutation_id.clone(),
                expected_commit_seq: envelope.commit_seq,
                now_ms: now,
                outcome,
            })?;
        tick.rows_applied += settled.projection.committed.len();
        for commit in settled.projection.committed {
            for table in commit.changed_tables {
                if !tick.changed_tables.contains(&table) {
                    tick.changed_tables.push(table);
                }
            }
        }
        match response_outcome {
            PushOutcome::Applied => {
                tick.push_accepted += 1;
                tick.pushed += 1;
            }
            PushOutcome::Conflict => tick.push_conflicts += 1,
            PushOutcome::Rejected => tick.push_failed += 1,
            PushOutcome::Rebase => unreachable!("rebase returned before settlement"),
        }
        let retained_revisions = settled.projection.reroots;
        if !retained_revisions.is_empty() {
            tick.retained_revisions
                .extend(retained_revisions.iter().cloned());
        }
        tick.settlements.push(producer.complete(retained_revisions));
        tick.merge(result_tick);
        Ok((tick, response_outcome))
    }

    /// Reject one durable replay whose target function produced a terminal Convex application
    /// error instead of the Embedded settlement envelope. The durable after-image is retained as a
    /// revision so app code can recover it.
    ///
    /// `cause` is reported, never persisted: the durable disposition stays the closed
    /// `EMBEDDED_REJECTED` code and untrusted application text never enters the settlement wire
    /// shape, which stays closed to `code` alone. It rides only on this tick, bounded by
    /// [`RemoteMutationCause`], because `EMBEDDED_REJECTED` alone cannot distinguish the several
    /// conditions that reach here.
    fn reject_remote_push(
        &mut self,
        envelope: &PushEnvelope,
        cause: Option<&RemoteMutationCause>,
        result_tick: RemoteTick,
        hosted_ms: u64,
    ) -> RemoteResult<RemoteTick> {
        let queued = self.read_queued_envelope()?.ok_or_else(|| {
            RemoteError::Protocol("remote push rejection lost its queued envelope".to_owned())
        })?;
        if queued.mutation_id != envelope.mutation_id || queued.commit_seq != envelope.commit_seq {
            return Err(RemoteError::Protocol(
                "remote push rejection is not at the durable queue front".to_owned(),
            ));
        }
        let described = cause.map(RemoteMutationCause::describe);
        let producer = RemoteMutationSettlementProducer::new(
            &envelope.mutation_id,
            &envelope.function,
            storage::PushVerdict::Rejected(storage::RejectionCode::Rejected),
        )
        .expect("a rejected replay is terminal")
        .cause(cause.cloned())
        .hosted_ms(hosted_ms);
        let settled = self
            .store
            .remote_settlement_write(&storage::RemoteSettlementWrite {
                mutation_id: envelope.mutation_id.clone(),
                expected_commit_seq: envelope.commit_seq,
                now_ms: self.clock.now_ms()?,
                outcome: storage::RemoteSettlementOutcome::Rejected {
                    schedules: queued.local_schedule_ids.clone(),
                    targets: rejected_write_targets(&queued)
                        .into_iter()
                        .map(|(table, local_document_id)| storage::RemoteRowTarget {
                            table,
                            local_document_id,
                            server_rev_id: None,
                            // A target that could not invoke its function has no authoritative
                            // replacement. Preserve every local after-image rather than silently
                            // restoring an old projection.
                            retain: true,
                        })
                        .collect(),
                    projections: Vec::new(),
                    merge: (!queued.merge.is_empty()).then(|| storage::MergeRejection {
                        code: storage::MergeGroupRejectionCode::BundleRejected,
                        cause: storage::MergeRecoveryCause {
                            code: cause.and_then(|value| value.code().map(str::to_owned)),
                            message: cause.map_or_else(
                                || {
                                    "Authored merge group was rejected before hosted apply."
                                        .to_owned()
                                },
                                |value| value.message().to_owned(),
                            ),
                        },
                    }),
                },
            })?;
        let mut tick = result_tick;
        tick.rows_applied += settled.projection.committed.len();
        for commit in settled.projection.committed {
            for table in commit.changed_tables {
                if !tick.changed_tables.contains(&table) {
                    tick.changed_tables.push(table);
                }
            }
        }
        let retained_revisions = settled.projection.reroots;
        if !retained_revisions.is_empty() {
            tick.retained_revisions
                .extend(retained_revisions.iter().cloned());
        }
        tick.push_failed += 1;
        if tick.push_error.is_none() {
            tick.push_error = described;
        }
        tick.settlements.push(producer.complete(retained_revisions));
        Ok(tick)
    }

    fn wait_for_rebase_remote_write(&mut self) {
        self.replay_lane = self.replay_lane.wait_for_remote_write();
    }

    /// True while some ingress can still complete a page write and release the rebase wait.
    fn rebase_wait_has_ingress(&self) -> bool {
        if self.remote_write_active.is_some() || !self.remote_write_pending.is_empty() {
            return true;
        }
        self.pull_subscriptions.iter().any(|subscription| {
            self.base
                .latest_results()
                .get(&subscription.subscriber_id)
                .is_some_and(|result| {
                    self.observed_remote_result(&subscription.key) != Some(result)
                })
        })
    }

    /// The rebase wait is cleared by a completed page write, and a page write is only queued for a
    /// subscription result that differs from the one already observed. Hosted state that stops
    /// moving therefore leaves nothing that can ever clear it, and the push lane stays blocked with
    /// the durable envelope pinned. Release the wait once no ingress is outstanding: waiting longer
    /// cannot produce the page write, and a bounded retry is strictly better than a stuck lane.
    fn release_unsatisfiable_rebase_wait(&mut self) {
        if self.replay_lane.is_waiting_for_remote_write() && !self.rebase_wait_has_ingress() {
            self.replay_lane = self.replay_lane.release_remote_write_wait();
        }
    }

    fn authoritative_projections(
        &self,
        queued: &PushEnvelope,
        prepared: &PushEnvelope,
        response: &storage::PushResponse,
        now_ms: i64,
        committed_at: Option<f64>,
    ) -> RemoteResult<Vec<AuthoritativeRow>> {
        let mut pending = Vec::with_capacity(response.authoritative.len());
        for change in &response.authoritative {
            let (table, server_id, fields, plain_hash) = match change {
                storage::AuthoritativeChange::Put {
                    table,
                    row_id,
                    fields,
                    plain_hash,
                } => (table, row_id, Some(fields), plain_hash),
                storage::AuthoritativeChange::Delete {
                    table,
                    row_id,
                    plain_hash,
                } => (table, row_id, None, plain_hash),
            };
            let address =
                self.local_id_for_authoritative(queued, prepared, response, table, server_id)?;
            let row = fields
                .map(serde_json::to_string)
                .transpose()
                .map_err(|error| {
                    RemoteError::Protocol(format!("authoritative row JSON encode failed: {error}"))
                })?;
            pending.push((
                table.clone(),
                address,
                AuthoritativeRow {
                    table: table.clone(),
                    local_document_id: None,
                    plain_hash: plain_hash.clone(),
                    server_document_id: server_id.clone(),
                    projection_hash: sha256_value(fields.unwrap_or(&serde_json::Value::Null))?,
                    current_root_id: None,
                    current_node_id: None,
                    row,
                    logical_clock: committed_at,
                    received_time: now_ms,
                },
            ));
        }

        let mut unresolved_by_table = BTreeMap::<String, usize>::new();
        for (table, address, _) in &pending {
            if !matches!(address, AuthoritativeLocalAddress::Matched(_)) {
                *unresolved_by_table.entry(table.clone()).or_default() += 1;
            }
        }
        let mut claimed = BTreeSet::new();
        let mut projections = Vec::with_capacity(pending.len());
        for (table, address, mut projection) in pending {
            let local_id = match address {
                AuthoritativeLocalAddress::Matched(local_id) => local_id,
                AuthoritativeLocalAddress::AdoptHosted => projection.server_document_id.clone(),
                AuthoritativeLocalAddress::SoleDurable(local_id) => {
                    if unresolved_by_table.get(&table).copied() != Some(1) {
                        return Err(RemoteError::Protocol(
                            "authoritative rows have an ambiguous durable local address".to_owned(),
                        ));
                    }
                    local_id
                }
            };
            if !claimed.insert((table, local_id.clone())) {
                return Err(RemoteError::Protocol(
                    "authoritative rows resolved to the same local address".to_owned(),
                ));
            }
            projection.local_document_id = Some(local_id);
            projections.push(projection);
        }
        Ok(projections)
    }

    fn local_id_for_authoritative(
        &self,
        queued: &PushEnvelope,
        prepared: &PushEnvelope,
        response: &storage::PushResponse,
        table: &str,
        server_id: &str,
    ) -> RemoteResult<AuthoritativeLocalAddress> {
        if let Some(local_id) =
            Self::authoritative_insert_local_id(queued, response, table, server_id)?
        {
            return Ok(AuthoritativeLocalAddress::Matched(local_id));
        }
        if let Some(local_id) = self.authoritative_hosted_local_id(queued, table, server_id)? {
            return Ok(AuthoritativeLocalAddress::Matched(local_id));
        }
        let structural =
            Self::authoritative_structural_local_ids(queued, prepared, table, server_id);
        if structural.len() == 1 {
            return Ok(AuthoritativeLocalAddress::Matched(
                structural
                    .into_iter()
                    .next()
                    .expect("one structural address"),
            ));
        }
        if structural.len() > 1 {
            return Err(RemoteError::Protocol(
                "authoritative row has ambiguous local addresses".to_owned(),
            ));
        }
        // A cached hosted settlement can outlive the prepared after-image that originally named
        // the row (for example, an older runtime omitted an unresolved image while still sending
        // the mutation). A single durable address for this table is still unambiguous. Do not guess
        // when the envelope touched more than one possible row.
        let durable = Self::authoritative_durable_local_ids(queued, table);
        if durable.len() == 1 {
            return Ok(AuthoritativeLocalAddress::SoleDurable(
                durable.into_iter().next().expect("one durable address"),
            ));
        }
        if durable.len() > 1 {
            return Err(RemoteError::Protocol(
                "authoritative row has ambiguous durable local addresses".to_owned(),
            ));
        }
        // No durable local address survived. The hosted mutation is already terminal, so adopt this
        // row exactly like an ordinary pull: passing the hosted id as the proposed address makes the
        // store allocate its deterministic local projection id. This preserves the authoritative
        // result and drains the envelope without inventing an association to unrelated local state.
        Ok(AuthoritativeLocalAddress::AdoptHosted)
    }

    fn authoritative_insert_local_id(
        queued: &PushEnvelope,
        response: &storage::PushResponse,
        table: &str,
        server_id: &str,
    ) -> RemoteResult<Option<String>> {
        let Some(insert) = response
            .inserts
            .iter()
            .find(|insert| insert.table == table && insert.id == server_id)
        else {
            return Ok(None);
        };
        queued
            .id_allocations
            .get(insert.ordinal)
            .cloned()
            .map(Some)
            .ok_or_else(|| {
                RemoteError::Protocol(
                    "authoritative insert has no matching local allocation".to_owned(),
                )
            })
    }

    fn authoritative_hosted_local_id(
        &self,
        queued: &PushEnvelope,
        table: &str,
        server_id: &str,
    ) -> RemoteResult<Option<String>> {
        for candidate in &queued.after_images {
            if candidate.table == table
                && self.hosted_id_of(&candidate.row_id)?.as_deref() == Some(server_id)
            {
                return Ok(Some(candidate.row_id.clone()));
            }
        }
        for witness in &queued.read_set {
            if let storage::BaseVersion::Point {
                table: witness_table,
                id,
                ..
            } = witness
            {
                if witness_table == table && self.hosted_id_of(id)?.as_deref() == Some(server_id) {
                    return Ok(Some(id.clone()));
                }
            }
        }
        Ok(None)
    }

    fn authoritative_structural_local_ids(
        queued: &PushEnvelope,
        prepared: &PushEnvelope,
        table: &str,
        server_id: &str,
    ) -> BTreeSet<String> {
        let mut structural = BTreeSet::new();
        for prepared_candidate in &prepared.after_images {
            if prepared_candidate.table != table || prepared_candidate.row_id != server_id {
                continue;
            }
            for queued_candidate in &queued.after_images {
                if queued_candidate.table == table
                    && queued_candidate.content == prepared_candidate.content
                {
                    structural.insert(queued_candidate.row_id.clone());
                }
            }
        }
        for prepared_witness in &prepared.read_set {
            let storage::BaseVersion::Point {
                table: prepared_table,
                id: prepared_id,
                version: prepared_version,
                content_hash: prepared_hash,
                ..
            } = prepared_witness
            else {
                continue;
            };
            if prepared_table != table || prepared_id != server_id {
                continue;
            }
            for queued_witness in &queued.read_set {
                let storage::BaseVersion::Point {
                    table: queued_table,
                    id: queued_id,
                    version: queued_version,
                    content_hash: queued_hash,
                    ..
                } = queued_witness
                else {
                    continue;
                };
                if queued_table == table
                    && Self::same_logical_clock(*queued_version, *prepared_version)
                    && queued_hash == prepared_hash
                {
                    structural.insert(queued_id.clone());
                }
            }
        }
        structural
    }

    fn authoritative_durable_local_ids(queued: &PushEnvelope, table: &str) -> BTreeSet<String> {
        let mut durable = BTreeSet::new();
        durable.extend(
            queued
                .after_images
                .iter()
                .filter(|candidate| candidate.table == table)
                .map(|candidate| candidate.row_id.clone()),
        );
        durable.extend(queued.read_set.iter().filter_map(|witness| match witness {
            storage::BaseVersion::Point {
                table: witness_table,
                id,
                ..
            } if witness_table == table => Some(id.clone()),
            _ => None,
        }));
        durable.extend(
            queued
                .merge
                .iter()
                .filter(|effect| effect.table == table)
                .map(|effect| effect.row_id.clone()),
        );
        durable
    }

    /// `logicalClock` is a durable version identity here, not a numeric measurement. Only a
    /// finite, bit-identical clock can prove that the queued and prepared witnesses describe the
    /// same row version.
    fn same_logical_clock(queued: f64, prepared: f64) -> bool {
        queued.is_finite() && prepared.is_finite() && queued.to_bits() == prepared.to_bits()
    }

    async fn enqueue_pull_result(
        &mut self,
        result: FunctionResult,
        subscription: &str,
    ) -> RemoteResult<RemoteTick> {
        if self
            .observed_remote_result(subscription)
            .is_some_and(|observed| observed == &result)
        {
            return Ok(RemoteTick::default());
        }
        if self.pull_result_already_failed(subscription, &result) {
            return Ok(RemoteTick::default());
        }
        let descriptor = self
            .scope
            .subscriptions
            .iter()
            .find(|candidate| {
                remote_subscription_key(candidate).ok().as_deref() == Some(subscription)
            })
            .cloned()
            .ok_or_else(|| {
                RemoteError::Protocol("pull result has no active descriptor".to_owned())
            })?;
        match self
            .stage_prepared_pull_result(result.clone(), subscription, &descriptor)
            .await
        {
            Ok(()) => {
                self.clear_pull_failure(subscription);
                Ok(RemoteTick::default())
            }
            Err(error) if error.is_transient() => Err(error),
            Err(error) => {
                self.record_pull_failure(subscription, result);
                Ok(RemoteTick {
                    pull_diagnostics: 1,
                    pull_error: Some(error.describe()),
                    ..RemoteTick::default()
                })
            }
        }
    }

    async fn stage_prepared_pull_result(
        &mut self,
        result: FunctionResult,
        subscription: &str,
        descriptor: &RemoteSubscription,
    ) -> RemoteResult<()> {
        let (page, merge, result) = self
            .prepare_pull_result(result, subscription, descriptor)
            .await?;
        let prepared = self.prepare_remote_write(&page, merge, result, subscription)?;
        self.stage_remote_write(prepared);
        Ok(())
    }

    /// A retained result whose application already failed permanently is not re-attempted until the
    /// live manifest changes. Without this gate a checkpoint prefix the server can no longer supply
    /// (e.g. after a component wipe) re-issues a fresh one-shot pull on every tick — an unbounded hot
    /// loop with no convergence.
    fn pull_result_already_failed(&self, subscription: &str, result: &FunctionResult) -> bool {
        self.pull_subscriptions
            .iter()
            .find(|active| active.key == subscription)
            .and_then(|active| active.last_failed_result.as_ref())
            .is_some_and(|failed| failed == result)
    }

    fn record_pull_failure(&mut self, subscription: &str, result: FunctionResult) {
        if let Some(active) = self
            .pull_subscriptions
            .iter_mut()
            .find(|active| active.key == subscription)
        {
            active.last_failed_result = Some(result);
        }
    }

    fn clear_pull_failure(&mut self, subscription: &str) {
        if let Some(active) = self
            .pull_subscriptions
            .iter_mut()
            .find(|active| active.key == subscription)
        {
            active.last_failed_result = None;
        }
    }

    fn stage_remote_write(&mut self, pending: PendingRemoteWrite) {
        if !self
            .remote_write_pending
            .contains_key(&pending.subscription)
        {
            self.remote_write_order
                .push_back(pending.subscription.clone());
        }
        self.remote_write_pending
            .insert(pending.subscription.clone(), pending);
    }

    async fn prepare_pull_result(
        &mut self,
        mut result: FunctionResult,
        subscription: &str,
        descriptor: &RemoteSubscription,
    ) -> RemoteResult<(pull::PullPage, Vec<PreparedMerge>, FunctionResult)> {
        let mut stale_restarts = 0usize;
        let mut carried: Option<(Vec<pull::PullMerge>, Vec<PreparedMerge>)> = None;
        'manifest: loop {
            let FunctionResult::Value(value) = result.clone() else {
                return Err(function_result_error(WIRE_ENDPOINT_PULL, &result));
            };
            let page = pull::decode(value)?;
            let prepared_merge = match self
                .prepare_page_merge(descriptor, &page.merge, carried.as_ref())
                .await
            {
                Ok(prepared) => prepared,
                Err(RemoteError::StaleCheckpoint) => {
                    stale_restarts += 1;
                    if stale_restarts > 4 {
                        return Err(RemoteError::Protocol(
                            "checkpoint manifest kept changing during bounded restart".to_owned(),
                        ));
                    }
                    let refreshed = self
                        .refresh_stale_pull_result(subscription, descriptor, &result)
                        .await?;
                    if refreshed == result {
                        return Err(RemoteError::Protocol(
                            "live pull returned the same stale checkpoint manifest".to_owned(),
                        ));
                    }
                    result = refreshed;
                    continue 'manifest;
                }
                Err(error) => return Err(error),
            };
            let latest = self
                .pull_subscriptions
                .iter()
                .find(|active| active.key == subscription)
                .and_then(|active| self.base.latest_results().get(&active.subscriber_id))
                .cloned();
            if let Some(latest) = latest.filter(|latest| latest != &result) {
                // A newer result is prepared instead, so the page written is the freshest one
                // known — the next push witnesses its rows. The history already fetched carries
                // over: a field whose tail the fetch already read past is not fetched again, and
                // under live typing that is nearly every restart, since the tail moves on every
                // round trip while the rows rarely do.
                carried = Some((page.merge, prepared_merge));
                result = latest;
                continue;
            }
            return Ok((page, prepared_merge, result));
        }
    }

    async fn refresh_stale_pull_result(
        &mut self,
        subscription: &str,
        descriptor: &RemoteSubscription,
        current: &FunctionResult,
    ) -> RemoteResult<FunctionResult> {
        let latest = self
            .pull_subscriptions
            .iter()
            .find(|active| active.key == subscription)
            .and_then(|active| self.base.latest_results().get(&active.subscriber_id))
            .cloned();
        if let Some(latest) = latest.filter(|latest| latest != current) {
            return Ok(latest);
        }
        let args = pull::live_args(
            &self.config.runtime,
            &descriptor.pull_fn,
            &descriptor.pull_args,
        )?;
        self.query(protocol::pull_function()?, args).await
    }

    fn prepare_remote_write(
        &mut self,
        page: &pull::PullPage,
        merge: Vec<PreparedMerge>,
        result: FunctionResult,
        subscription: &str,
    ) -> RemoteResult<PendingRemoteWrite> {
        let page_members = page
            .members
            .iter()
            .cloned()
            .map(remote_member)
            .collect::<Vec<_>>();
        let pulled_at = self.clock.now_ms()?;
        // Every row in this result is authoritative as of the transition that last moved the
        // results; a settlement that committed later carries a later clock and wins in the store.
        let authoritative_at = self.results_ts;
        let mut projections = Vec::new();
        for change in &page.changes {
            let pull::PullChangeBody::Row(row) = &change.body;
            if self.pull_change_is_settled(change, row)? {
                continue;
            }
            projections.push(pull_projection_record(
                row.table.clone(),
                row.id.clone(),
                pull_change_hash(row),
                change.plain_hash.clone(),
                row.row.clone(),
                change.rev.clone(),
                None,
                authoritative_at,
                pulled_at,
            ));
        }
        let merge_changes = merge
            .into_iter()
            .filter_map(|prepared| prepared.change)
            .collect::<Vec<_>>();
        let cursor = self
            .pull_subscriptions
            .iter()
            .find(|active| active.key == subscription)
            .and_then(|active| active.cursor.clone());
        let result_entry = page
            .result
            .as_ref()
            .map(|payload| self.result_entry(subscription, payload, &projections, pulled_at))
            .transpose()?;
        let pull_changes = projections.len();
        Ok(PendingRemoteWrite {
            pull_changes,
            result: Some(result),
            subscription: subscription.to_owned(),
            write: RemoteWrite::Page(storage::RemotePageWrite {
                subscription: subscription.to_owned(),
                members: page_members,
                projections,
                merge: merge_changes,
                blobs: Vec::new(),
                cursor,
                received_time: pulled_at,
                result: result_entry.map(Box::new),
            }),
        })
    }

    /// Assemble the retained authored-result cache entry (Cut 7 §2/§3) for the writing pull page. The
    /// skeleton is the Convex-value codec with matched subtrees encoded as `null`; `paths` is the codec of `resultRows`,
    /// and `skeleton_hash` covers BOTH so a paths-only change still leaves the zero-write fast path.
    fn result_entry(
        &self,
        subscription: &str,
        payload: &pull::PullResult,
        projections: &[storage::AuthoritativeRow],
        pulled_at: i64,
    ) -> RemoteResult<storage::ResultEntry> {
        let descriptor = self
            .scope
            .subscriptions
            .iter()
            .find(|candidate| {
                remote_subscription_key(candidate).is_ok_and(|key| key == subscription)
            })
            .ok_or_else(|| {
                RemoteError::Protocol(
                    "retained result has no live subscription descriptor".to_owned(),
                )
            })?;
        let args_key =
            serde_json::to_string(&canonical_json(&descriptor.pull_args)).map_err(|error| {
                RemoteError::Protocol(format!("result args encode failed: {error}"))
            })?;
        let key = descriptor.result_cache_key.clone().ok_or_else(|| {
            RemoteError::Protocol(
                "retained result subscription is missing its TS-authoritative cache key".to_owned(),
            )
        })?;
        let skeleton = serde_json::to_vec(&canonical_json(&serde_json::Value::from(
            payload.skeleton.clone(),
        )))
        .map_err(|error| {
            RemoteError::Protocol(format!("result skeleton encode failed: {error}"))
        })?;
        let rows = serde_json::Value::Array(
            payload
                .rows
                .iter()
                .map(|row| {
                    serde_json::json!({
                        "path": row.path,
                        "table": row.table,
                        "rowId": row.row_id,
                    })
                })
                .collect(),
        );
        let paths = serde_json::to_vec(&canonical_json(&rows)).map_err(|error| {
            RemoteError::Protocol(format!("result paths encode failed: {error}"))
        })?;
        let mut digest_input = skeleton.clone();
        digest_input.extend_from_slice(&paths);
        let skeleton_hash = sha256_hex(&digest_input);
        let clock = projections
            .iter()
            .filter_map(|record| record.logical_clock)
            .filter(|value| value.is_finite())
            .fold(None, |acc, value| {
                Some(acc.map_or(value, |current: f64| current.max(value)))
            })
            .unwrap_or(pulled_at as f64);
        Ok(storage::ResultEntry {
            key,
            function: descriptor.pull_fn.clone(),
            args: args_key,
            schema_hash: self.config.runtime.schema_hash.clone(),
            module_hash: self.config.runtime.module_graph_hash.clone(),
            skeleton,
            paths,
            skeleton_hash,
            clock,
        })
    }

    /// Whether the store already holds what this delivered change carries, and may therefore skip it.
    ///
    /// Acceptance must never be derived from `last_result`: Convex delivers subscription
    /// *transitions*, so a driver whose in-memory acceptance outlives the data it described is never
    /// woken to reconsider, and a store emptied underneath it (devtools reset, storage clearing, OPFS
    /// eviction) can never be refilled. One indexed point read per changed row in the delivered page
    /// keeps the decision a statement about durable state, bounded by page size.
    fn pull_change_is_settled(
        &self,
        change: &pull::PullChange,
        row: &storage::RowChange,
    ) -> RemoteResult<bool> {
        let Some(projection) = self.store.remote_projection_read(&row.table, &row.id)? else {
            return Ok(false);
        };
        if projection.server_base.as_deref() != Some(change.plain_hash.as_str())
            || projection.current_root_id != change.rev
        {
            return Ok(false);
        }
        if row.row.is_none() {
            return Ok(true);
        }
        // A membership exit retains the projection metadata but drops the materialized document, so
        // an equal hash alone does not mean the row is readable. Re-entry must rematerialize it.
        Ok(self
            .store
            .doc_read(&row.table, &projection.local_document_id)?
            .is_some())
    }

    fn observed_remote_result(&self, subscription: &str) -> Option<&FunctionResult> {
        self.remote_write_pending
            .get(subscription)
            .and_then(|pending| pending.result.as_ref())
            .or_else(|| {
                self.remote_write_active
                    .as_ref()
                    .filter(|active| active.pending.subscription == subscription)
                    .and_then(|active| active.pending.result.as_ref())
            })
            .or_else(|| {
                self.pull_subscriptions
                    .iter()
                    .find(|active| active.key == subscription)
                    .and_then(|active| active.last_result.as_ref())
            })
    }

    fn start_next_remote_write(&mut self, admission: WriteAdmission) -> RemoteTick {
        let tick = RemoteTick::default();
        if admission == WriteAdmission::ActiveOnly || !self.inflight_remote_push.is_empty() {
            return tick;
        }
        while self.remote_write_active.is_none() {
            let Some(subscription) = self.remote_write_order.pop_front() else {
                break;
            };
            let Some(pending) = self.remote_write_pending.remove(&subscription) else {
                continue;
            };
            let future = match &pending.write {
                RemoteWrite::Page(pull) => self.store.remote_page_write(pull.clone()),
                RemoteWrite::SubscriptionDelete { now_ms } => self
                    .store
                    .remote_subscription_delete_queue(subscription, *now_ms),
            };
            self.remote_write_started_at = self.clock.monotonic_ms();
            self.remote_write_active = Some(ActiveRemoteWrite { future, pending });
        }
        tick
    }

    async fn finish_active_remote_write_before_replay(&mut self) -> RemoteResult<RemoteTick> {
        if self.remote_write_active.is_none() {
            return Ok(RemoteTick::default());
        }
        self.drive_remote_write(WriteAdmission::ActiveOnly).await
    }

    async fn complete_remote_write(
        &mut self,
        apply: Result<storage::RemotePageWriteResult, storage::StorageError>,
    ) -> RemoteResult<RemoteTick> {
        #[cfg(test)]
        self.actor_trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push("remote_write");
        let active = self.remote_write_active.take().ok_or_else(|| {
            RemoteError::Protocol("remote write completed without active work".to_owned())
        })?;
        let apply = match apply {
            Ok(apply) => apply,
            Err(error @ storage::StorageError::Desync { .. }) => {
                return self.recover_remote_page_desync(active.pending, error).await;
            }
            Err(error) => return Err(error.into()),
        };
        self.desync_reprocessing
            .remove(&active.pending.subscription);
        let mut tick = RemoteTick::default();
        tick.pull_snapshots += 1;
        let merge_rows = apply.merge.clone();
        tick.pull_changes_applied += active.pending.pull_changes;
        tick.rows_applied += apply.projection.committed.len();
        tick.retained_revisions.extend(apply.projection.reroots);
        for commit in &apply.projection.committed {
            for table in &commit.changed_tables {
                if !tick.changed_tables.contains(table) {
                    tick.changed_tables.push(table.clone());
                }
            }
        }
        for change in &merge_rows {
            if !tick.changed_tables.contains(&change.table) {
                tick.changed_tables.push(change.table.clone());
            }
        }
        if let Some(key) = apply.result_changed {
            if !tick.changed_results.contains(&key) {
                tick.changed_results.push(key);
            }
        }
        self.commit_remote_result(&active.pending);
        tick.merge(self.remove_retired_subscriptions()?);
        if active.pending.result.is_some() {
            self.replay_lane = self.replay_lane.release_remote_write_wait();
        }
        Ok(tick)
    }

    /// Answer a page-commit disclosure violation: recover once, then settle it as a failure state.
    ///
    /// A first violation is treated as driver state that is merely behind the store. The in-memory
    /// pull acceptance is dropped and the delivered result is reprocessed from scratch against the
    /// store, which is enough whenever the store moved underneath a live driver. A second violation
    /// on the same subscription's page means the deployment's disclosed members genuinely cannot be
    /// resolved by this replica: that is `EMBEDDED_DESYNC`, reported on the tick as the pull lane's
    /// first failure so the replication status becomes `error` without a new status value.
    async fn recover_remote_page_desync(
        &mut self,
        pending: PendingRemoteWrite,
        error: storage::StorageError,
    ) -> RemoteResult<RemoteTick> {
        let subscription = pending.subscription;
        let descriptor = pending.result.as_ref().and_then(|_| {
            self.scope
                .subscriptions
                .iter()
                .find(|candidate| {
                    remote_subscription_key(candidate).ok().as_deref() == Some(&subscription)
                })
                .cloned()
        });
        let (Some(result), Some(descriptor)) = (pending.result, descriptor) else {
            return Err(error.into());
        };
        if self.desync_reprocessing.insert(subscription.clone()) {
            if let Some(active) = self
                .pull_subscriptions
                .iter_mut()
                .find(|active| active.key == subscription)
            {
                active.last_result = None;
                active.last_failed_result = None;
            }
            match self
                .stage_prepared_pull_result(result.clone(), &subscription, &descriptor)
                .await
            {
                Ok(()) => return Ok(RemoteTick::default()),
                Err(reprocess) if reprocess.is_transient() => return Err(reprocess),
                Err(_) => {}
            }
        }
        self.desync_reprocessing.remove(&subscription);
        self.record_pull_failure(&subscription, result);
        Ok(RemoteTick {
            pull_diagnostics: 1,
            pull_error: Some(RemoteError::from(error).describe()),
            ..RemoteTick::default()
        })
    }

    fn commit_remote_result(&mut self, pending: &PendingRemoteWrite) {
        let Some(result) = &pending.result else {
            return;
        };
        if let Some(active) = self
            .pull_subscriptions
            .iter_mut()
            .find(|active| active.key == pending.subscription)
        {
            active.last_result = Some(result.clone());
        }
    }

    /// Fetch the merge history a page needs, keeping at most
    /// [`MAX_CONCURRENT_HISTORY_REQUESTS`] hosted requests outstanding.
    async fn prepare_page_merge(
        &mut self,
        descriptor: &RemoteSubscription,
        merges: &[pull::PullMerge],
        carried: Option<&(Vec<pull::PullMerge>, Vec<PreparedMerge>)>,
    ) -> RemoteResult<Vec<PreparedMerge>> {
        let mut prepared = (0..merges.len()).map(|_| None).collect::<Vec<_>>();
        let mut fetches = BTreeMap::new();
        for (index, merge) in merges.iter().enumerate() {
            if let Some(reused) = carried.and_then(|(planned, prepared)| {
                planned
                    .iter()
                    .zip(prepared)
                    .find(|(planned, prepared)| fetch_absorbs(planned, prepared, merge))
                    .map(|(_, prepared)| prepared.clone())
            }) {
                prepared[index] = Some(reused);
                continue;
            }
            match self.plan_merge(merge)? {
                MergePlan::Converged => prepared[index] = Some(PreparedMerge { change: None }),
                MergePlan::Inline(inline) => prepared[index] = Some(inline),
                MergePlan::Fetch(fetch) => {
                    fetches.insert(index, fetch);
                }
            }
        }
        if !fetches.is_empty() {
            let driven = self
                .drive_merge_window(descriptor, merges, &mut fetches, &mut prepared)
                .await;
            self.retire_prefetch_window();
            let flushed = self.flush_outbound().await;
            driven?;
            flushed?;
        }
        prepared
            .into_iter()
            .map(|entry| {
                entry.ok_or_else(|| {
                    RemoteError::Protocol("merge prefetch left a field unresolved".to_owned())
                })
            })
            .collect()
    }

    /// The durable manifest read that settles convergence. It performs no I/O, so a field the local
    /// manifest has already accepted costs no hosted round trip.
    fn plan_merge(&self, merge: &pull::PullMerge) -> RemoteResult<MergePlan> {
        let local = self
            .store
            .id_local_read(&merge.table, &merge.id)?
            .map(|local_id| {
                self.store
                    .merge_manifest_read(&merge.table, &local_id, &merge.field)
            })
            .transpose()?
            .flatten();
        if let Some(local) = &local {
            if local.kind != merge.kind {
                return Err(RemoteError::Protocol(
                    "remote merge field changed kind".to_owned(),
                ));
            }
            if local.epoch > merge.epoch {
                return Ok(MergePlan::Converged);
            }
        }
        // A lazy manifest only lets a replica hold a field it has never seen; a field it holds is
        // left to the subscription that discloses it, including across an epoch it has not yet
        // followed, so a list of rows never fetches the history of every field on them.
        if merge.lazy {
            return Ok(lazy_merge_plan(merge, local.is_some()));
        }
        // A hosted checkpoint is history, not a better spelling of history this replica already
        // holds. A replica with any base at this epoch — a checkpoint or an observed tail — is
        // brought up to date by the tail it lacks: the window on the result, or a causal fetch
        // from its cursor. Only a field it has never held, or one whose epoch moved on, starts
        // from the fold. Installing a fold over a held field would download and re-materialize
        // the whole history on every hosted fold, during exactly the bursts that fold most. A
        // causal fetch that turns out to run past one page switches to the fold instead, so a
        // replica far behind still pays for one checkpoint rather than the entire tail.
        let install_checkpoint = merge.checkpoint.as_ref().filter(|_| {
            local.as_ref().is_none_or(|local| {
                local.epoch != merge.epoch
                    || (local.checkpoint.is_none() && local.accepted_cursor.is_none())
            })
        });
        // Acceptance must never be derived from `last_result`: Convex delivers subscription
        // *transitions*, so a fresh driver holds none and would re-pull the causal history of every
        // already converged field. The manifest read above is the durable statement the law wants,
        // and it settles convergence before any round trip.
        if install_checkpoint.is_none()
            && local.as_ref().is_some_and(|local| {
                local.epoch == merge.epoch && local.accepted_cursor == merge.latest_cursor
            })
        {
            return Ok(MergePlan::Converged);
        }
        if let Some(checkpoint) = install_checkpoint {
            if checkpoint.bytes > MAX_CHECKPOINT_BYTES {
                return Err(RemoteError::Protocol(
                    "checkpoint exceeds the hosted compaction maximum".to_owned(),
                ));
            }
        }
        // The result carries the field's newest effects. When this replica's observation reaches
        // the cursor that window follows, the window is exactly the tail it lacks, and the page is
        // prepared from the result alone — the common case while two editors type, where every
        // round trip saved is a keystroke's worth of latency.
        if install_checkpoint.is_none() {
            if let Some((local, recent)) = local.as_ref().zip(merge.recent.as_ref()) {
                if local.epoch == merge.epoch && local.accepted_cursor >= recent.after {
                    let mut effects = Vec::new();
                    append_causal_effects(
                        recent
                            .effects
                            .iter()
                            .filter(|effect| Some(&effect.cursor) > local.accepted_cursor.as_ref())
                            .cloned()
                            .collect(),
                        &mut effects,
                    )?;
                    return Ok(MergePlan::Inline(PreparedMerge {
                        change: Some(storage::RemoteMergeChange {
                            table: merge.table.clone(),
                            document_id: merge.id.clone(),
                            field: merge.field.clone(),
                            kind: merge.kind,
                            epoch: merge.epoch,
                            checkpoint: None,
                            effects,
                            accepted_cursor: merge.latest_cursor.clone(),
                        }),
                    }));
                }
            }
        }
        let start = if install_checkpoint.is_some()
            || local
                .as_ref()
                .is_some_and(|local| local.epoch != merge.epoch)
        {
            None
        } else {
            local
                .as_ref()
                .and_then(|local| local.accepted_cursor.as_deref())
        };
        Ok(MergePlan::Fetch(MergeFetch {
            accepted_matches_latest: local
                .as_ref()
                .is_some_and(|local| local.accepted_cursor == merge.latest_cursor),
            bytes: install_checkpoint
                .map_or_else(Vec::new, |checkpoint| Vec::with_capacity(checkpoint.bytes)),
            checkpoint: install_checkpoint.cloned(),
            cursor: start.map(str::to_owned),
            chunk_count: 0,
            ordinal: 0,
            effects: Vec::new(),
        }))
    }

    async fn drive_merge_window(
        &mut self,
        descriptor: &RemoteSubscription,
        merges: &[pull::PullMerge],
        fetches: &mut BTreeMap<usize, MergeFetch>,
        prepared: &mut [Option<PreparedMerge>],
    ) -> RemoteResult<()> {
        let mut queue = fetches.keys().copied().collect::<VecDeque<_>>();
        let mut window = BTreeMap::new();
        loop {
            self.ensure_connected().await?;
            let mut deferred = Vec::new();
            while window.len() < MAX_CONCURRENT_HISTORY_REQUESTS {
                let Some(index) = queue.pop_front() else {
                    break;
                };
                let fetch = fetches.get(&index).ok_or_else(|| {
                    RemoteError::Protocol("merge prefetch scheduled a settled field".to_owned())
                })?;
                let key = merge_request_key(&merges[index], fetch);
                // The window is the only guard against two identical requests being outstanding at
                // once. `base.subscribe` folds identical arguments onto one query id, so a shared
                // result would be harvested and unsubscribed under two subscriber ids.
                if self.prefetch_inflight.values().any(|held| held == &key) {
                    deferred.push(index);
                    continue;
                }
                let args = self.merge_history_args(descriptor, &merges[index], fetch)?;
                let subscriber_id = self
                    .base
                    .subscribe(protocol::pull_function()?.into_udf_path(), args);
                self.prefetch_inflight.insert(subscriber_id, key);
                let deadline = self.deadline_after(self.config.timing.operation_timeout);
                window.insert(subscriber_id, (index, deadline));
            }
            for index in deferred.into_iter().rev() {
                queue.push_front(index);
            }
            self.flush_outbound().await?;
            #[cfg(test)]
            self.prefetch_window_trace.push((window.len(), queue.len()));
            if window.is_empty() {
                return Ok(());
            }
            let ready = window
                .keys()
                .copied()
                .filter(|subscriber_id| self.base.latest_results().get(subscriber_id).is_some())
                .collect::<Vec<_>>();
            if ready.is_empty() {
                let deadline = window
                    .values()
                    .map(|(_, deadline)| *deadline)
                    .min()
                    .expect("a non-empty window holds at least one deadline");
                let received = self.wait_once_for_query(deadline).await?;
                self.carry_tick(received);
                continue;
            }
            for subscriber_id in ready {
                let Some(result) = self.base.latest_results().get(&subscriber_id).cloned() else {
                    continue;
                };
                let (index, _) = window
                    .remove(&subscriber_id)
                    .expect("harvested ids come from the window");
                self.prefetch_inflight.remove(&subscriber_id);
                self.base.unsubscribe(subscriber_id);
                let fetch = fetches.get_mut(&index).ok_or_else(|| {
                    RemoteError::Protocol("merge prefetch harvested a settled field".to_owned())
                })?;
                if apply_merge_history_page(fetch, merges[index].checkpoint.as_ref(), result)? {
                    let fetch = fetches
                        .remove(&index)
                        .expect("the settled fetch was just borrowed");
                    prepared[index] = Some(prepared_merge(&merges[index], fetch));
                } else {
                    queue.push_front(index);
                }
            }
        }
    }

    fn retire_prefetch_window(&mut self) {
        for subscriber_id in std::mem::take(&mut self.prefetch_inflight).into_keys() {
            self.base.unsubscribe(subscriber_id);
        }
    }

    fn merge_history_args(
        &self,
        descriptor: &RemoteSubscription,
        merge: &pull::PullMerge,
        fetch: &MergeFetch,
    ) -> RemoteResult<ConvexArgs> {
        match &fetch.checkpoint {
            Some(checkpoint) => pull::checkpoint_args(
                &self.config.runtime,
                &descriptor.pull_fn,
                &descriptor.pull_args,
                &merge.table,
                &merge.id,
                &merge.field,
                &checkpoint.id,
                merge.epoch,
                fetch.cursor.as_deref(),
            ),
            None => pull::causal_args(
                &self.config.runtime,
                &descriptor.pull_fn,
                &descriptor.pull_args,
                &merge.table,
                &merge.id,
                &merge.field,
                merge.epoch,
                fetch.cursor.as_deref(),
            ),
        }
    }

    fn validate_revision_settlement(
        &self,
        envelope: &PushEnvelope,
        response: &storage::PushResponse,
    ) -> RemoteResult<BTreeMap<(String, String), String>> {
        if matches!(
            response.outcome(),
            PushOutcome::Applied | PushOutcome::Rebase
        ) {
            if !response.revisions.is_empty() {
                return Err(RemoteError::Protocol(
                    "an applied or rebase settlement cannot retain rejected revisions".to_owned(),
                ));
            }
            return Ok(BTreeMap::new());
        }

        let mut settled = BTreeMap::new();
        let mut rev_ids = BTreeSet::new();
        for receipt in &response.revisions {
            if receipt.table.is_empty() || receipt.row_id.is_empty() || receipt.rev_id.is_empty() {
                return Err(RemoteError::Protocol(
                    "retained revision receipts require a table, row ID, and rev ID".to_owned(),
                ));
            }
            if !rev_ids.insert(receipt.rev_id.clone()) {
                return Err(RemoteError::Protocol(
                    "retained revision receipts contain a duplicate rev ID".to_owned(),
                ));
            }

            let mut local_id = None;
            for candidate in &envelope.after_images {
                if candidate.table != receipt.table {
                    continue;
                }
                if self.hosted_id_of(&candidate.row_id)?.as_deref() == Some(receipt.row_id.as_str())
                {
                    local_id = Some(candidate.row_id.clone());
                    break;
                }
            }
            let local_id = local_id.ok_or_else(|| {
                RemoteError::Protocol(
                    "retained revision receipt does not address an offered after-image".to_owned(),
                )
            })?;
            if settled
                .insert((receipt.table.clone(), local_id), receipt.rev_id.clone())
                .is_some()
            {
                return Err(RemoteError::Protocol(
                    "retained revision receipts contain a duplicate row address".to_owned(),
                ));
            }
        }
        Ok(settled)
    }

    fn ensure_before(&self, deadline: u64, operation: &'static str) -> RemoteResult<()> {
        if self.clock.monotonic_ms() >= deadline {
            Err(RemoteError::Timeout(operation))
        } else {
            Ok(())
        }
    }

    fn receive_timeout_before(
        &self,
        deadline: u64,
        operation: &'static str,
    ) -> RemoteResult<Duration> {
        let remaining = deadline
            .checked_sub(self.clock.monotonic_ms())
            .ok_or(RemoteError::Timeout(operation))?;
        if remaining == 0 {
            return Err(RemoteError::Timeout(operation));
        }
        Ok(self
            .config
            .timing
            .receive_timeout
            .min(Duration::from_millis(remaining)))
    }

    fn deadline_after(&self, duration: Duration) -> u64 {
        let millis = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        self.clock.monotonic_ms().saturating_add(millis)
    }
}

fn validate_insert_settlement(
    envelope: &PushEnvelope,
    response: &storage::PushResponse,
) -> RemoteResult<Vec<storage::RemoteIdMapping>> {
    if envelope.inserts.len() != envelope.id_allocations.len() {
        return Err(RemoteError::Protocol(
            "queued push insert declarations do not match its local ID allocations".to_owned(),
        ));
    }
    for (ordinal, insert) in envelope.inserts.iter().enumerate() {
        if insert.mutation_id != envelope.mutation_id || insert.ordinal != ordinal {
            return Err(RemoteError::Protocol(
                "queued push inserts must be contiguous ordinals owned by the mutation".to_owned(),
            ));
        }
        if envelope.id_allocations[ordinal].is_empty()
            || envelope.id_allocations[..ordinal].contains(&envelope.id_allocations[ordinal])
        {
            return Err(RemoteError::Protocol(
                "queued push contains an empty or duplicate local ID allocation".to_owned(),
            ));
        }
    }
    if response.outcome() != PushOutcome::Applied {
        if !response.inserts.is_empty() {
            return Err(RemoteError::Protocol(
                "a non-applied push settlement cannot contain hosted inserts".to_owned(),
            ));
        }
        return Ok(Vec::new());
    }
    if response.inserts.len() != envelope.inserts.len() {
        return Err(RemoteError::Protocol(
            "applied push settlement insert count does not match its declarations".to_owned(),
        ));
    }
    let mut mappings = Vec::with_capacity(response.inserts.len());
    for (ordinal, settled) in response.inserts.iter().enumerate() {
        let expected = &envelope.inserts[ordinal];
        if settled.ordinal != ordinal || settled.table != expected.table || settled.id.is_empty() {
            return Err(RemoteError::Protocol(
                "applied push inserts must match their declarations in ordinal order".to_owned(),
            ));
        }
        if response.inserts[..ordinal]
            .iter()
            .any(|prior| prior.table == settled.table && prior.id == settled.id)
        {
            return Err(RemoteError::Protocol(
                "applied push contains a duplicate hosted insert ID".to_owned(),
            ));
        }
        mappings.push(storage::RemoteIdMapping {
            table: settled.table.clone(),
            server_document_id: settled.id.clone(),
            local_document_id: envelope.id_allocations[ordinal].clone(),
        });
    }
    Ok(mappings)
}

fn validate_schedule_settlement(
    envelope: &PushEnvelope,
    response: &storage::PushResponse,
) -> RemoteResult<Vec<(String, String)>> {
    if envelope.schedules.len() != envelope.local_schedule_ids.len() {
        return Err(RemoteError::Protocol(
            "queued push schedule declarations do not match its local schedule IDs".to_owned(),
        ));
    }
    for (ordinal, reference) in envelope.schedules.iter().enumerate() {
        if reference.mutation_id != envelope.mutation_id || reference.ordinal != ordinal {
            return Err(RemoteError::Protocol(
                "queued push schedules must be contiguous ordinals owned by the mutation"
                    .to_owned(),
            ));
        }
        if envelope.local_schedule_ids[..ordinal].contains(&envelope.local_schedule_ids[ordinal]) {
            return Err(RemoteError::Protocol(
                "queued push contains a duplicate local schedule ID".to_owned(),
            ));
        }
    }

    if response.outcome() != PushOutcome::Applied {
        if !response.schedules.is_empty() {
            return Err(RemoteError::Protocol(
                "a non-applied push settlement cannot contain hosted schedules".to_owned(),
            ));
        }
        return Ok(Vec::new());
    }
    if response.schedules.len() != envelope.schedules.len() {
        return Err(RemoteError::Protocol(
            "applied push settlement schedule count does not match its declarations".to_owned(),
        ));
    }

    let mut mappings = Vec::with_capacity(response.schedules.len());
    for (ordinal, settled) in response.schedules.iter().enumerate() {
        if settled.ordinal != ordinal {
            return Err(RemoteError::Protocol(
                "applied push schedules must be returned once in ordinal order".to_owned(),
            ));
        }
        if settled.id.is_empty()
            || response.schedules[..ordinal]
                .iter()
                .any(|prior| prior.id == settled.id)
        {
            return Err(RemoteError::Protocol(
                "applied push contains an empty or duplicate hosted schedule ID".to_owned(),
            ));
        }
        mappings.push((
            envelope.local_schedule_ids[ordinal].clone(),
            settled.id.clone(),
        ));
    }
    Ok(mappings)
}

fn validate_upload_settlement(
    envelope: &PushEnvelope,
    response: &storage::PushResponse,
) -> RemoteResult<()> {
    for (ordinal, reference) in envelope.uploads.iter().enumerate() {
        if reference.mutation_id != envelope.mutation_id || reference.ordinal != ordinal {
            return Err(RemoteError::Protocol(
                "queued push uploads must be contiguous ordinals owned by the mutation".to_owned(),
            ));
        }
    }
    if response.outcome() != PushOutcome::Applied {
        if !response.uploads.is_empty() {
            return Err(RemoteError::Protocol(
                "a non-applied push settlement cannot contain hosted upload URLs".to_owned(),
            ));
        }
        return Ok(());
    }
    if response.uploads.len() != envelope.uploads.len() {
        return Err(RemoteError::Protocol(
            "applied push settlement upload count does not match its declarations".to_owned(),
        ));
    }
    for (ordinal, settled) in response.uploads.iter().enumerate() {
        if settled.ordinal != ordinal {
            return Err(RemoteError::Protocol(
                "applied push uploads must be returned once in ordinal order".to_owned(),
            ));
        }
        if settled.url.is_empty()
            || response.uploads[..ordinal]
                .iter()
                .any(|prior| prior.url == settled.url)
        {
            return Err(RemoteError::Protocol(
                "applied push contains an empty or duplicate hosted upload URL".to_owned(),
            ));
        }
    }
    Ok(())
}

fn remote_tick_should_drain_more(tick: &RemoteTick) -> bool {
    tick.received > 0 || tick.rows_applied > 0 || tick.pull_changes_applied > 0
}

/// Whether `table` is a plausible local-id table prefix, matching the store's
/// identifier rule so a non-id string that merely contains `|` is never read as
/// an id-map key.
fn is_local_id_table(table: &str) -> bool {
    let bytes = table.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && !bytes[0].is_ascii_digit()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

/// A `table|suffix` local id that has no hosted mapping yet — a doc whose create has not acked. A
/// pure-merge (`fn:""`) push carrying such an id is buffered until the create maps it (§8 seam 3).
fn is_unresolved_local_id(text: &str) -> bool {
    match text.split_once('|') {
        Some((table, suffix)) => !suffix.is_empty() && is_local_id_table(table),
        None => false,
    }
}

fn sha256_json(value: &[serde_json::Value]) -> RemoteResult<String> {
    sha256_value(&serde_json::Value::Array(value.to_vec()))
}

fn sha256_value(value: &serde_json::Value) -> RemoteResult<String> {
    let bytes = serde_json::to_vec(&canonical_json(value))
        .map_err(|error| RemoteError::Protocol(format!("hash JSON encode failed: {error}")))?;
    let digest = Sha256::digest(bytes);
    Ok(digest.iter().fold(
        String::with_capacity(digest.len() * 2),
        |mut encoded, byte| {
            write!(encoded, "{byte:02x}").expect("writing to a String cannot fail");
            encoded
        },
    ))
}

fn canonical_json(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Array(values) => {
            serde_json::Value::Array(values.iter().map(canonical_json).collect())
        }
        serde_json::Value::Object(fields) => {
            let mut ordered = serde_json::Map::new();
            let mut keys = fields.keys().collect::<Vec<_>>();
            keys.sort();
            for key in keys {
                ordered.insert(key.clone(), canonical_json(&fields[key]));
            }
            serde_json::Value::Object(ordered)
        }
        scalar => scalar.clone(),
    }
}

fn function_result_error(function_name: &str, result: &FunctionResult) -> RemoteError {
    match result {
        FunctionResult::Value(_) => RemoteError::Protocol(format!(
            "{function_name} failed: expected Convex application error but received value"
        )),
        FunctionResult::ErrorMessage(message) => {
            RemoteError::Protocol(format!("{function_name} failed: {message}"))
        }
        FunctionResult::ConvexError(error) => {
            let message = format!(
                "{function_name} failed: {} data={:?}",
                error.message, error.data
            );
            match convex_error_code(&error.data) {
                Some("EMBEDDED_PROTOCOL_MISMATCH") => RemoteError::DeploymentMismatch(message),
                _ => RemoteError::Protocol(message),
            }
        }
    }
}

fn convex_error_code(data: &Value) -> Option<&str> {
    match data {
        Value::Object(fields) => match fields.get("code") {
            Some(Value::String(code)) => Some(code.as_str()),
            _ => None,
        },
        _ => None,
    }
}

fn mutation_reuse_prior_outcome(result: &FunctionResult) -> Option<PushOutcome> {
    let FunctionResult::ConvexError(error) = result else {
        return None;
    };
    let Value::Object(fields) = &error.data else {
        return None;
    };
    if fields.get("code") != Some(&Value::String("EMBEDDED_MUTATION_ID_REUSE".to_owned())) {
        return None;
    }
    let Value::String(outcome) = fields.get("priorOutcome")? else {
        return None;
    };
    PushOutcome::parse(outcome)
}

fn mutation_push_response(
    envelope: &PushEnvelope,
    result: &FunctionResult,
) -> RemoteResult<PushResponse> {
    match result {
        FunctionResult::Value(value) => push::decode_push_response(value),
        FunctionResult::ConvexError(_) | FunctionResult::ErrorMessage(_) => {
            Err(function_result_error(&envelope.function, result))
        }
    }
}

fn duration_millis_i64(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

fn json_pointer_write(
    value: &mut serde_json::Value,
    pointer: &str,
    replacement: serde_json::Value,
) -> RemoteResult<()> {
    let slot = value.pointer_mut(pointer).ok_or_else(|| {
        RemoteError::Protocol("pagination cursor path is missing from query arguments".to_owned())
    })?;
    *slot = replacement;
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(bytes);
    codec::hex(&hash.finalize())
}

fn merge_request_key(merge: &pull::PullMerge, fetch: &MergeFetch) -> MergeRequestKey {
    MergeRequestKey {
        table: merge.table.clone(),
        row_id: merge.id.clone(),
        field: merge.field.clone(),
        epoch: merge.epoch,
        checkpoint_id: fetch
            .checkpoint
            .as_ref()
            .map(|checkpoint| checkpoint.id.clone()),
        cursor: fetch.cursor.clone(),
    }
}

/// Fold one history page into its fetch, reporting whether the field's transfer is complete.
fn apply_merge_history_page(
    fetch: &mut MergeFetch,
    offered: Option<&pull::PullCheckpoint>,
    result: FunctionResult,
) -> RemoteResult<bool> {
    let FunctionResult::Value(value) = result else {
        return Err(function_result_error(WIRE_ENDPOINT_PULL, &result));
    };
    let MergeFetch {
        checkpoint,
        cursor,
        bytes,
        chunk_count,
        ordinal,
        effects,
        ..
    } = fetch;
    let Some(checkpoint) = checkpoint.as_ref() else {
        let pull::CausalResult::Page(page) = pull::decode_causal_page(value)? else {
            return Err(RemoteError::StaleCheckpoint);
        };
        // A tail that does not fit one page is a replica far behind; when the deployment offers a
        // fold, one checkpoint is cheaper than paging the rest of the tail.
        if !page.is_done && effects.is_empty() {
            if let Some(fold) = offered.cloned() {
                *bytes = Vec::with_capacity(fold.bytes);
                *checkpoint = Some(fold);
                *cursor = None;
                return Ok(false);
            }
        }
        append_causal_effects(page.effects, effects)?;
        if page.is_done {
            if page.continue_cursor.is_some() {
                return Err(RemoteError::Protocol(
                    "completed causal pull returned a continuation cursor".to_owned(),
                ));
            }
            return Ok(true);
        }
        let Some(next) = page.continue_cursor else {
            return Err(RemoteError::Protocol(
                "incomplete causal pull omitted a continuation cursor".to_owned(),
            ));
        };
        if cursor.as_deref() == Some(next.as_str()) {
            return Err(RemoteError::Protocol(
                "causal pull repeated its continuation cursor".to_owned(),
            ));
        }
        *cursor = Some(next);
        return Ok(false);
    };
    let pull::CheckpointResult::Page(page) = pull::decode_checkpoint_page(value)? else {
        return Err(RemoteError::StaleCheckpoint);
    };
    if page.checkpoint != *checkpoint {
        return Err(RemoteError::Protocol(
            "checkpoint changed during immutable transfer".to_owned(),
        ));
    }
    append_checkpoint_chunks(page.chunks, bytes, ordinal, chunk_count)?;
    append_causal_effects(page.effects, effects)?;
    if page.is_done {
        if page.continue_cursor.is_some() {
            return Err(RemoteError::Protocol(
                "completed checkpoint pull returned a continuation cursor".to_owned(),
            ));
        }
        if bytes.len() != checkpoint.bytes || sha256_hex(bytes) != checkpoint.hash {
            return Err(RemoteError::Protocol(
                "assembled checkpoint does not match its manifest".to_owned(),
            ));
        }
        return Ok(true);
    }
    let next_cursor = page.continue_cursor;
    if next_cursor.is_none() || next_cursor == *cursor {
        return Err(RemoteError::Protocol(
            "incomplete checkpoint pull omitted or repeated its continuation cursor".to_owned(),
        ));
    }
    *cursor = next_cursor;
    Ok(false)
}

/// Whether history fetched for `planned` already covers what `newer` describes for the same field:
/// the same checkpoint, and a latest cursor no further than the tail actually read.
fn fetch_absorbs(
    planned: &pull::PullMerge,
    prepared: &PreparedMerge,
    newer: &pull::PullMerge,
) -> bool {
    newer.table == planned.table
        && newer.id == planned.id
        && newer.field == planned.field
        && newer.epoch == planned.epoch
        && newer.checkpoint == planned.checkpoint
        && prepared
            .change
            .as_ref()
            .is_some_and(|change| newer.latest_cursor <= change.accepted_cursor)
}

fn lazy_merge_plan(merge: &pull::PullMerge, held: bool) -> MergePlan {
    if held {
        return MergePlan::Converged;
    }
    MergePlan::Inline(PreparedMerge {
        change: Some(storage::RemoteMergeChange {
            table: merge.table.clone(),
            document_id: merge.id.clone(),
            field: merge.field.clone(),
            kind: merge.kind,
            epoch: merge.epoch,
            checkpoint: None,
            effects: Vec::new(),
            accepted_cursor: None,
        }),
    })
}

fn prepared_merge(merge: &pull::PullMerge, fetch: MergeFetch) -> PreparedMerge {
    let MergeFetch {
        accepted_matches_latest,
        checkpoint,
        bytes,
        effects,
        ..
    } = fetch;
    let checkpoint = checkpoint.map(|checkpoint| storage::RemoteMergeCheckpoint {
        bytes,
        hash: checkpoint.hash,
        through_cursor: checkpoint.through_cursor,
    });
    if checkpoint.is_none() && effects.is_empty() && accepted_matches_latest {
        return PreparedMerge { change: None };
    }
    // The history fetch reads the live tail, which may already run past the cursor the
    // subscription result named when the page was planned. Observation is what was actually
    // fetched, so the page says so; the result that names the longer tail then finds the field
    // converged instead of re-fetching it.
    let fetched_through = effects.last().map(|effect| effect.cursor.clone());
    let accepted_cursor = match (merge.latest_cursor.clone(), fetched_through) {
        (Some(latest), Some(fetched)) => Some(latest.max(fetched)),
        (latest, fetched) => latest.or(fetched),
    };
    PreparedMerge {
        change: Some(storage::RemoteMergeChange {
            table: merge.table.clone(),
            document_id: merge.id.clone(),
            field: merge.field.clone(),
            kind: merge.kind,
            epoch: merge.epoch,
            checkpoint,
            effects,
            accepted_cursor,
        }),
    }
}

fn append_checkpoint_chunks(
    chunks: Vec<pull::CheckpointChunk>,
    bytes: &mut Vec<u8>,
    ordinal: &mut usize,
    chunk_count: &mut usize,
) -> RemoteResult<()> {
    for chunk in chunks {
        *chunk_count = chunk_count.saturating_add(1);
        if *chunk_count > MAX_CHECKPOINT_CHUNKS
            || chunk.bytes.len() > MAX_CHECKPOINT_CHUNK_BYTES
            || bytes.len().saturating_add(chunk.bytes.len()) > MAX_CHECKPOINT_BYTES
        {
            return Err(RemoteError::Protocol(
                "checkpoint pull returned unexpected or excessive chunks".to_owned(),
            ));
        }
        if chunk.ordinal != *ordinal || sha256_hex(&chunk.bytes) != chunk.hash {
            return Err(RemoteError::Protocol(
                "checkpoint chunk failed sequence or hash verification".to_owned(),
            ));
        }
        bytes.extend_from_slice(&chunk.bytes);
        *ordinal = ordinal.saturating_add(1);
    }
    Ok(())
}

fn append_causal_effects(
    incoming: Vec<pull::PullEffect>,
    effects: &mut Vec<storage::RemoteMergeEffect>,
) -> RemoteResult<()> {
    for effect in incoming {
        if effects.len() >= MAX_CHECKPOINT_PAYLOADS
            || sha256_hex(&effect.bytes) != effect.hash
            || effects
                .last()
                .is_some_and(|last| effect.cursor <= last.cursor)
            || effects
                .iter()
                .any(|existing| existing.effect_id == effect.effect_id)
        {
            return Err(RemoteError::Protocol(
                "causal effect failed cursor, bound, or hash verification".to_owned(),
            ));
        }
        effects.push(storage::RemoteMergeEffect {
            effect_id: effect.effect_id,
            cursor: effect.cursor,
            payload: effect.bytes,
            hash: effect.hash,
        });
    }
    Ok(())
}

fn cached_first_token_fetcher(
    token: AuthenticationToken,
    fetcher: Arc<AuthTokenFetcher>,
) -> AuthTokenFetcher {
    cached_first_token_fetcher_inner(token, fetcher)
}

/// A fetcher that serves a freshly validated reconnect token to the immediate replay — the
/// `set_auth_fetcher` install (`force_refresh=false`, cloned) and the resend restart
/// (`force_refresh=true`, consumed) — so neither re-fetches; later refreshes delegate to the app
/// fetcher. Gating the resend on a successful pre-fetch keeps authenticated queries and mutations
/// from replaying on an unauthenticated connection.
fn reconnect_token_fetcher(
    token: AuthenticationToken,
    fetcher: Arc<AuthTokenFetcher>,
) -> AuthTokenFetcher {
    let pending = Arc::new(Mutex::new(Some(token)));
    Box::new(move |force_refresh| {
        let pending = Arc::clone(&pending);
        let fetcher = Arc::clone(&fetcher);
        Box::pin(async move {
            if force_refresh {
                let reserved = pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take();
                match reserved {
                    Some(validated) => Ok(validated),
                    None => (fetcher.as_ref())(true).await,
                }
            } else {
                let cached = pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                match cached {
                    Some(token) => Ok(token),
                    None => (fetcher.as_ref())(false).await,
                }
            }
        })
    })
}

fn cached_first_token_fetcher_inner(
    token: AuthenticationToken,
    fetcher: Arc<AuthTokenFetcher>,
) -> AuthTokenFetcher {
    let first = Arc::new(Mutex::new(Some(token)));
    Box::new(move |force_refresh| {
        let first = Arc::clone(&first);
        let fetcher = Arc::clone(&fetcher);
        Box::pin(async move {
            if !force_refresh {
                let cached = first
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take();
                if let Some(token) = cached {
                    return Ok(token);
                }
            }
            (fetcher.as_ref())(force_refresh).await
        })
    })
}

/// Content identity for a pull change's projection record: the LWW `server_base` stored after
/// adoption. Ordering is by pull `seq` (`logical_clock`), so this only distinguishes equal-seq
/// re-delivery; a stable hash of `(table, id, row)` suffices.
fn pull_change_hash(change: &storage::RowChange) -> String {
    let mut hash = Sha256::new();
    hash.update(change.table.as_bytes());
    hash.update([0u8]);
    hash.update(change.id.as_bytes());
    hash.update([0u8]);
    match &change.row {
        Some(row) => hash.update(row.as_bytes()),
        None => hash.update(b"__deleted__"),
    }
    format!("sha256:{}", codec::hex(&hash.finalize()))
}

fn remote_member(member: pull::PullMember) -> storage::RemoteMember {
    storage::RemoteMember {
        table: member.table,
        server_document_id: member.id,
    }
}

/// A Convex timestamp as the store's logical clock: milliseconds with sub-millisecond precision,
/// which keeps every distinct commit distinct well within `f64`.
fn server_ts_ms(ts: convex_sync_types::Timestamp) -> f64 {
    u64::from(ts) as f64 / 1_000_000.0
}

#[allow(clippy::too_many_arguments)]
fn pull_projection_record(
    table: String,
    server_document_id: String,
    projection_hash: String,
    plain_hash: String,
    row: Option<String>,
    current_root_id: Option<String>,
    current_node_id: Option<String>,
    logical_clock: Option<f64>,
    received_time: i64,
) -> AuthoritativeRow {
    AuthoritativeRow {
        current_node_id,
        current_root_id,
        local_document_id: None,
        logical_clock,
        plain_hash,
        projection_hash,
        received_time,
        row,
        server_document_id,
        table,
    }
}

fn rejected_write_targets(envelope: &PushEnvelope) -> BTreeSet<(String, String)> {
    envelope
        .after_images
        .iter()
        .map(|candidate| (candidate.table.clone(), candidate.row_id.clone()))
        .chain(
            envelope
                .merge
                .iter()
                .map(|effect| (effect.table.clone(), effect.row_id.clone())),
        )
        .collect()
}

fn rejected_target_should_retain(
    envelope: &PushEnvelope,
    revisions: &BTreeMap<(String, String), String>,
    key: &(String, String),
    retain_rejected: bool,
) -> bool {
    retain_rejected
        || revisions.contains_key(key)
        || envelope
            .merge
            .iter()
            .any(|effect| (&effect.table, &effect.row_id) == (&key.0, &key.1))
}

#[cfg(test)]
mod tests;
