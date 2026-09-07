use std::sync::Mutex;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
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
    UploadLeaseWrite, CURRENT_WIRE_CONTRACT_ID,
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
const REPLAY_INFLIGHT_LIMIT: usize = 64;
const REMOTE_RECEIPT_LIMIT: usize = 64;
const UPLOAD_DRAIN_LIMIT: usize = 4;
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
/// How many CRDT history pulls a single page may hold open at once. Serially a page costs one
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
    pub async fn pull(&self) -> RemoteResult<RemoteTick> {
        self.request(|response| RemoteCommand::PullOnce { response })
            .await
    }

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

    pub async fn scope_write(&self, scope: RemoteScope) -> RemoteResult<()> {
        self.request(|response| RemoteCommand::ScopeWrite { scope, response })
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

#[cfg(not(target_arch = "wasm32"))]
type DefaultRemoteStore = Arc<storage::EmbeddedStore>;
#[cfg(not(target_arch = "wasm32"))]
type DefaultRemoteClock = crate::store::SystemRemoteClock;
#[cfg(not(target_arch = "wasm32"))]
type DefaultRemoteUploader = upload::HttpRemoteUploader;

#[cfg(target_arch = "wasm32")]
type DefaultRemoteStore = Arc<storage::EmbeddedStore>;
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
    pull_subscriptions: Vec<PullSubscription>,
    /// Work an earlier turn completed but had no tick to report it on, held until the next tick
    /// leaves the driver. See [`RemoteDriver::carry_tick`].
    carried_tick: RemoteTick,
    /// The CRDT history pulls the prefetch window currently holds open. Driver-owned rather than
    /// local to the window so a close or a scope clear can retire a window whose page was abandoned.
    prefetch_inflight: BTreeMap<convex::base_client::SubscriberId, CrdtRequestKey>,
    #[cfg(test)]
    prefetch_window_trace: Vec<(usize, usize)>,
    table_names: Option<Vec<String>>,
    remote_write_active: Option<ActiveRemoteWrite>,
    remote_write_order: VecDeque<String>,
    remote_write_pending: BTreeMap<String, PendingRemoteWrite>,
    /// Subscriptions whose page already spent its one drop-and-reprocess recovery from a
    /// page-commit disclosure violation. A second violation on the same page is the failure state,
    /// not another retry.
    desync_reprocessing: BTreeSet<String>,
    replay_lane: ReplayLane,
    /// The envelope that already consumed one rebase catch-up. A CRDT read witness reproduces what
    /// the optimistic run read and is never refreshed at push time, so re-dispatching the same
    /// envelope after a second rebase verdict cannot succeed: hosted append cursors only advance.
    /// The second verdict retires the envelope instead of arming the wait again. This outlives the
    /// wait it armed: an unsatisfiable wait releases the lane while the envelope's one catch-up
    /// stays spent, so it cannot ride inside [`ReplayLane::RebaseWait`].
    replay_rebase_retried: Option<(String, i64)>,
    scope: RemoteScope,
    scope_pending_removals: BTreeSet<String>,
    /// Subscriptions whose hosted cursor boundary a full scan could not find. The boundary names a
    /// row the deployment has already evicted, so re-scanning it every tick is 1024 `embedded:pull`
    /// queries that can never converge. Held until the key leaves the scope, which is the only event
    /// that can produce a different boundary.
    cursor_boundary_missing: BTreeSet<String>,
    inflight_remote_push: VecDeque<InflightRemotePush>,
    store: S,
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
    result: oneshot::Receiver<FunctionResult>,
}

enum InflightRemotePushKind {
    Mutation {
        acknowledgements: Vec<String>,
        envelope: Box<PushEnvelope>,
    },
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

struct PreparedCrdt {
    change: Option<storage::RemoteCrdtChange>,
}

/// What the durable manifest read decided for one CRDT field, before any round trip.
enum CrdtPlan {
    Converged,
    Fetch(CrdtFetch),
}

/// One field's in-progress history transfer: the manifest it is installing, the continuation cursor
/// its next request carries, and everything assembled so far.
struct CrdtFetch {
    accepted_matches_latest: bool,
    checkpoint: Option<pull::PullCheckpoint>,
    cursor: Option<String>,
    bytes: Vec<u8>,
    chunk_count: usize,
    ordinal: usize,
    effects: Vec<storage::RemoteCrdtEffect>,
}

/// The arguments that distinguish one CRDT history request from another within a page.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CrdtRequestKey {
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

struct AcceptedIdentity {
    identity_json: Option<String>,
    identity_key: String,
    json: String,
    contract_id: String,
}

fn parse_identity_response(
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

fn identity_args(contract_ids: &[&str]) -> ConvexArgs {
    let mut request = BTreeMap::from([("kind".to_owned(), Value::String("identity".to_owned()))]);
    request.insert(
        "contractIds".to_owned(),
        Value::Array(
            contract_ids
                .iter()
                .map(|id| Value::String((*id).to_owned()))
                .collect(),
        ),
    );
    ConvexArgs::from([("request".to_owned(), Value::Object(request))])
}

enum ActorEvent {
    Command(Option<RemoteCommand>),
    RemoteWrite(Result<storage::RemotePageWriteResult, storage::StorageError>),
    Transport(RemoteResult<TransportEvent>),
}

#[cfg(not(target_arch = "wasm32"))]
impl<T: RemoteTransport>
    RemoteDriver<
        T,
        Arc<storage::EmbeddedStore>,
        crate::SystemRemoteClock,
        upload::HttpRemoteUploader,
    >
{
    #[must_use]
    pub fn open(config: RemoteConfig, store: Arc<storage::EmbeddedStore>, transport: T) -> Self {
        Self::open_with_store(
            config,
            store,
            transport,
            crate::SystemRemoteClock::default(),
        )
    }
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
            pull_subscriptions: Vec::new(),
            carried_tick: RemoteTick::default(),
            prefetch_inflight: BTreeMap::new(),
            #[cfg(test)]
            prefetch_window_trace: Vec::new(),
            table_names: None,
            remote_write_active: None,
            remote_write_order: VecDeque::new(),
            remote_write_pending: BTreeMap::new(),
            desync_reprocessing: BTreeSet::new(),
            replay_lane: ReplayLane::Ready,
            replay_rebase_retried: None,
            scope: RemoteScope::default(),
            scope_pending_removals: BTreeSet::new(),
            cursor_boundary_missing: BTreeSet::new(),
            inflight_remote_push: VecDeque::new(),
            store,
            transport,
            uploader,
            #[cfg(test)]
            actor_trace: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub async fn pull(&mut self) -> RemoteResult<RemoteTick> {
        self.pull_interruptible(|| false).await
    }

    pub async fn pull_interruptible<F>(&mut self, mut should_yield: F) -> RemoteResult<RemoteTick>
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
            tick.merge(self.drain_uploads().await?);
        }
        if !should_yield() {
            tick.merge(self.ensure_live_subscription(&tables, false).await?);
        }
        if should_yield() {
            tick.sent += self.flush_outbound().await?;
            self.record_store_jobs(&mut tick, store_jobs_before);
            self.tick_release(&mut tick)?;
            return Ok(tick);
        }

        for _ in 0..RECEIVE_DRAIN_LIMIT {
            let received = self
                .receive_once_with_timeout(Duration::from_millis(0))
                .await?;
            let received_message = remote_tick_should_drain_more(&received);
            tick.merge(received);
            tick.merge(self.remote_settlement_write()?);
            tick.merge(self.dispatch_ready_remote_pushes().await?);
            if should_yield() || !received_message {
                break;
            }

            tick.merge(
                self.queue_changed_subscription_results(WriteAdmission::Next)
                    .await?,
            );
            if should_yield() {
                break;
            }
        }

        tick.merge(self.drive_remote_write(WriteAdmission::Next).await?);

        // Browser pulls are ingress-driven, so there may be no later foreground command after the
        // final mutation response. A terminal replay writes a durable settlement receipt; clear it
        // in this same actor turn once replay and checkpoint work are empty. Otherwise the browser
        // can project the authoritative row successfully while its exact pending snapshot remains
        // non-empty forever.
        if !should_yield() && !self.has_pending_push()? {
            tick.merge(self.acknowledge_settlements().await?);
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
            tick.merge(self.ensure_live_subscription(&tables, true).await?);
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
    /// arrive and settle inside `wait_for_query_result` or the CRDT prefetch window. That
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
        Ok(())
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

    pub async fn close(&mut self) -> RemoteResult<()> {
        "ClientClose".clone_into(&mut self.last_close_reason);
        if let Err(error) = self.acknowledge_settlements().await {
            tracing::debug!(%error, "Embedded settlement acknowledgement did not finish before close");
        }
        self.pull_subscriptions_clear();
        self.flush_outbound().await?;
        self.connected = false;
        self.transport.close().await
    }

    pub fn scope_write(&mut self, scope: RemoteScope) -> RemoteResult<()> {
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

    pub async fn identity(&mut self) -> RemoteResult<String> {
        self.refresh_auth().await?;
        let result = self
            .query(
                protocol::pull_function()?,
                identity_args(&[CURRENT_WIRE_CONTRACT_ID]),
            )
            .await?;
        let FunctionResult::Value(value) = result else {
            return Err(function_result_error(protocol::EMBEDDED_PULL, &result));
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
                    return Err(RemoteError::Protocol(
                        "mutation response channel closed".to_owned(),
                    ));
                }
            }
            self.ensure_before(deadline, "mutation")?;
            tick.merge(self.receive_once_before(deadline, "mutation").await?);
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
                if let Some(tick) = self.advance_deferred_pull_work().await? {
                    if self.should_observe(&tick) {
                        observe(tick);
                    }
                    continue;
                }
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
                    match self.reconnect(self.last_close_reason.clone()).await {
                        Ok(true) => {
                            let tick = self
                                .complete_actor_turn(RemoteTick {
                                    connected: Some(true),
                                    reconnected: true,
                                    ..RemoteTick::default()
                                })
                                .await?;
                            if self.should_observe(&tick) {
                                observe(tick);
                            }
                        }
                        Ok(false) => observe(RemoteTick {
                            connected: Some(false),
                            ..RemoteTick::default()
                        }),
                        Err(error) => return Err(error),
                    }
                }
                ActorEvent::RemoteWrite(applied) => {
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
                    let received = self.receive_event(received).await?;
                    let tick = self.complete_actor_turn(received).await?;
                    if self.should_observe(&tick) {
                        observe(tick);
                    }
                }
            }
        }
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
        tick.merge(
            self.queue_changed_subscription_results(WriteAdmission::Next)
                .await?,
        );
        self.tick_release(&mut tick)?;
        Ok(tick)
    }

    async fn complete_actor_io(&mut self, mut tick: RemoteTick) -> RemoteResult<RemoteTick> {
        tick.sent += self.flush_outbound().await?;
        tick.merge(self.remote_settlement_write()?);
        tick.merge(self.dispatch_ready_remote_pushes().await?);
        tick.sent += self.flush_outbound().await?;
        Ok(tick)
    }

    async fn run_command(
        &mut self,
        command: RemoteCommand,
        commands: &mpsc::Receiver<RemoteCommand>,
    ) -> RemoteResult<bool> {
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
            client_id: self.config.client_id.clone(),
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
        let mut tick = self.ensure_live_subscription(&tables, false).await?;
        tick.merge(self.drive_remote_write(WriteAdmission::Next).await?);
        tick.sent += self.flush_outbound().await?;
        Ok(tick)
    }

    async fn drive_remote_write(&mut self, admission: WriteAdmission) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        while self.remote_write_active.is_some() {
            match self.wait_for_actor_event(None).await {
                ActorEvent::Transport(received) => {
                    let received = self.receive_event(received).await?;
                    tick.merge(received);
                    tick.sent += self.flush_outbound().await?;
                    tick.merge(self.remote_settlement_write()?);
                    tick.merge(self.queue_changed_subscription_results(admission).await?);
                }
                ActorEvent::RemoteWrite(applied) => {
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
        while let Some((inflight, result)) = self.remote_push_result_read()? {
            #[cfg(test)]
            self.actor_trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push("settlement");
            if self.replay_lane.is_discarding() {
                continue;
            }
            self.remote_result_write(inflight.kind, &result, &mut tick)?;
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
        result: &FunctionResult,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        match kind {
            InflightRemotePushKind::Mutation {
                acknowledgements,
                envelope,
            } => self.remote_mutation_settle(&acknowledgements, envelope.as_ref(), result, tick),
        }
    }

    fn remote_mutation_settle(
        &mut self,
        acknowledgements: &[String],
        envelope: &PushEnvelope,
        result: &FunctionResult,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        if self.remote_mutation_retire(envelope, result, tick)?
            || self.remote_mutation_replay_write(envelope, result)?
        {
            return Ok(());
        }
        self.remote_mutation_complete(envelope, acknowledgements, result, tick)
    }

    fn remote_mutation_retire(
        &mut self,
        envelope: &PushEnvelope,
        result: &FunctionResult,
        tick: &mut RemoteTick,
    ) -> RemoteResult<bool> {
        if !push_function_error_is_terminal(result) {
            return Ok(false);
        }
        // A function that was removed or now rejects this replay cannot become valid by retrying
        // the same durable envelope. Settle it locally as a closed rejection, retaining its
        // after-image for recovery. The receipts this invocation carried are deliberately not
        // deleted: it may not have run the component at all, so they stay durable for the next
        // acknowledgement batch. Transport failures never reach this branch: they leave the
        // receiver pending and are retried by the normal actor reconnect path.
        tick.merge(self.retire_remote_push(
            envelope,
            push_function_error_cause(result),
            RemoteTick::default(),
        )?);
        self.replay_lane = self.replay_lane.invalidate_window();
        Ok(true)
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
            return Err(function_result_error(protocol::EMBEDDED_PUSH, result));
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
        // snapshot. A genuinely stale CRDT retry still receives the ordinary `rebase` outcome,
        // whose separate path waits for the authoritative page write.
        self.replay_lane = self.replay_lane.discard_window();
        Ok(true)
    }

    fn remote_mutation_complete(
        &mut self,
        envelope: &PushEnvelope,
        acknowledgements: &[String],
        result: &FunctionResult,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let (settlement, outcome) =
            self.complete_remote_push(envelope, result, RemoteTick::default())?;
        tick.merge(settlement);
        if !acknowledgements.is_empty() {
            self.store.remote_receipt_delete(acknowledgements)?;
            tick.receipts_pushed += acknowledgements.len();
        }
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

    async fn ensure_live_subscription(
        &mut self,
        _tables: &[String],
        acknowledge: bool,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if acknowledge && !self.has_pending_push()? {
            tick.merge(self.acknowledge_settlements().await?);
        }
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
                    return Err(function_result_error(protocol::EMBEDDED_PULL, &result));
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

    async fn acknowledge_settlements(&mut self) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let replay_ids = self.store.remote_receipt_read(REMOTE_RECEIPT_LIMIT)?;
        if replay_ids.is_empty() {
            return Ok(tick);
        }
        let request = BTreeMap::from([
            ("kind".to_owned(), Value::String("acknowledge".to_owned())),
            (
                "clientId".to_owned(),
                Value::String(self.config.client_id.as_str().to_owned()),
            ),
            (
                "replayId".to_owned(),
                Value::String(
                    replay_ids
                        .last()
                        .expect("a non-empty acknowledgment batch has a final mutation")
                        .clone(),
                ),
            ),
            (
                "runtime".to_owned(),
                Value::Object(BTreeMap::from([
                    (
                        "schemaHash".to_owned(),
                        Value::String(self.config.runtime.schema_hash.clone()),
                    ),
                    (
                        "moduleGraphHash".to_owned(),
                        Value::String(self.config.runtime.module_graph_hash.clone()),
                    ),
                    (
                        "contractId".to_owned(),
                        Value::String(self.config.runtime.contract_id.clone()),
                    ),
                ])),
            ),
        ]);
        let args = ConvexArgs::from([("request".to_owned(), Value::Object(request))]);
        let (result, remote_tick) = match self
            .mutation_with_tick(protocol::push_function()?, args)
            .await
        {
            Ok(pair) => pair,
            Err(error @ (RemoteError::Retired(_) | RemoteError::DeploymentMismatch(_))) => {
                return Err(error);
            }
            Err(_) => return Ok(tick),
        };
        tick.merge(remote_tick);
        if matches!(result, FunctionResult::Value(Value::Null)) {
            self.store.remote_receipt_delete(&replay_ids)?;
            tick.receipts_pushed += replay_ids.len();
        } else if let error @ (RemoteError::Retired(_) | RemoteError::DeploymentMismatch(_)) =
            function_result_error(protocol::EMBEDDED_PUSH, &result)
        {
            return Err(error);
        }
        Ok(tick)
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
        let owner = self.upload_owner();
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
                upload::args(upload, &self.config.runtime),
            )
            .await?;
        let FunctionResult::Value(value) = result else {
            return Err(function_result_error(protocol::EMBEDDED_UPLOAD, &result));
        };
        let upload_url = upload::decode_upload_url(value)?;
        let owner = self.upload_owner();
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

    fn upload_owner(&self) -> String {
        format!("remote:{}", self.config.author_client_id.as_str())
    }

    /// Submit the dependency-ready durable replay prefix to Convex's ordered mutation queue.
    pub async fn doc_push(&mut self) -> RemoteResult<RemoteDocPush> {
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
        let mut acknowledgements = self.store.remote_receipt_read(REMOTE_RECEIPT_LIMIT)?;
        tick.sent += self.ensure_connected().await?;
        for mut envelope in ready {
            if !self.prepare_pending_envelope(&mut envelope)? {
                break;
            }
            let carried_acknowledgements = std::mem::take(&mut acknowledgements);
            let args = push::mutation_args(
                &envelope,
                self.config.author_client_id.as_str(),
                carried_acknowledgements.last().map(String::as_str),
            )?;
            let result = self
                .base
                .mutation(protocol::push_function()?.into_udf_path(), args);
            self.inflight_remote_push.push_back(InflightRemotePush {
                kind: InflightRemotePushKind::Mutation {
                    acknowledgements: carried_acknowledgements,
                    envelope: Box::new(envelope),
                },
                result,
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
                    ..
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
        self.prepare_crdt_effects(&mut envelope.crdt)?;
        for checkpoint in &mut envelope.revision_checkpoints {
            let snapshots = self
                .store
                .crdt_materialize_read(&checkpoint.table, &checkpoint.row_id)?;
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

    fn prepare_crdt_effects(&self, effects: &mut [storage::CrdtEffect]) -> RemoteResult<()> {
        for effect in effects {
            let local_id = self.local_id_of(&effect.table, &effect.row_id)?;
            if sha256_hex(&effect.payload) != effect.hash {
                return Err(RemoteError::Protocol(
                    "queued CRDT effect payload hash does not match its reference".to_owned(),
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
                let retired = self.retire_remote_push(
                    envelope,
                    Some(RemoteMutationCause::new(
                        None,
                        "Replay was rebased twice against a CRDT witness that kept moving, so it was retired without applying. Its local after-image is retained as a revision.",
                    )),
                    result_tick,
                )?;
                tick.merge(retired);
                return Ok((tick, PushOutcome::Rejected));
            }
            self.replay_rebase_retried = Some(key);
            self.wait_for_rebase_remote_write();
            tick.merge(result_tick);
            return Ok((tick, response_outcome));
        }
        self.replay_rebase_retried = None;
        let producer = RemoteMutationSettlementProducer::new(
            &envelope.mutation_id,
            &envelope.function,
            response.verdict,
        )
        .expect("non-rebase push verdict produces a terminal settlement");
        let projections = self.authoritative_projections(&queued, envelope, &response, now)?;
        let crdt = if response_outcome == PushOutcome::Applied {
            if response.crdt.len() != envelope.crdt.len()
                || envelope.crdt.len() != queued.crdt.len()
            {
                return Err(RemoteError::Protocol(
                    "applied settlement CRDT acknowledgements do not match the envelope".to_owned(),
                ));
            }
            response
                .crdt
                .iter()
                .zip(&envelope.crdt)
                .zip(&queued.crdt)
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
                        || settled.cursor.is_empty()
                    {
                        return Err(RemoteError::Protocol(
                            "applied settlement CRDT acknowledgement changed identity".to_owned(),
                        ));
                    }
                    Ok(storage::CrdtRemoteWrite {
                        table: local.table.clone(),
                        id: local.row_id.clone(),
                        field: local.field.clone(),
                        kind: local.kind,
                        effect_id: local.effect_id.clone(),
                        cursor: settled.cursor.clone(),
                        payload: prepared.payload.clone(),
                        hash: prepared.hash.clone(),
                    })
                })
                .collect::<RemoteResult<Vec<_>>>()?
        } else {
            if !response.crdt.is_empty() {
                return Err(RemoteError::Protocol(
                    "non-applied settlement carried CRDT acknowledgements".to_owned(),
                ));
            }
            Vec::new()
        };
        let outcome = match response_outcome {
            PushOutcome::Applied => storage::RemoteSettlementOutcome::Applied {
                ids,
                schedules,
                projections,
                crdt,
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

    /// Retire one durable replay whose target function produced a terminal Convex application
    /// error instead of the Embedded settlement envelope. The durable after-image is retained as a
    /// revision so app code can recover it.
    ///
    /// `cause` is reported, never persisted: the durable disposition stays the closed
    /// `EMBEDDED_REJECTED` code and untrusted application text never enters the settlement wire
    /// shape, which stays closed to `code` alone. It rides only on this tick, bounded by
    /// [`RemoteMutationCause`], because `EMBEDDED_REJECTED` alone cannot distinguish the several
    /// conditions that reach here.
    fn retire_remote_push(
        &mut self,
        envelope: &PushEnvelope,
        cause: Option<RemoteMutationCause>,
        result_tick: RemoteTick,
    ) -> RemoteResult<RemoteTick> {
        let queued = self.read_queued_envelope()?.ok_or_else(|| {
            RemoteError::Protocol("remote push retirement lost its queued envelope".to_owned())
        })?;
        if queued.mutation_id != envelope.mutation_id || queued.commit_seq != envelope.commit_seq {
            return Err(RemoteError::Protocol(
                "remote push retirement is not at the durable queue front".to_owned(),
            ));
        }
        let described = cause.as_ref().map(RemoteMutationCause::describe);
        let producer = RemoteMutationSettlementProducer::new(
            &envelope.mutation_id,
            &envelope.function,
            storage::PushVerdict::Rejected(storage::RejectionCode::Rejected),
        )
        .expect("a rejected replay is terminal")
        .cause(cause);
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
                    logical_clock: None,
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
                .crdt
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
        let (page, crdt, result) = self
            .prepare_pull_result(result, subscription, descriptor)
            .await?;
        let prepared = self.prepare_remote_write(&page, crdt, result, subscription)?;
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
    ) -> RemoteResult<(pull::PullPage, Vec<PreparedCrdt>, FunctionResult)> {
        let mut stale_restarts = 0usize;
        'manifest: loop {
            let FunctionResult::Value(value) = result.clone() else {
                return Err(function_result_error(protocol::EMBEDDED_PULL, &result));
            };
            let page = pull::decode(value)?;
            let prepared_crdt = match self.prepare_page_crdt(descriptor, &page.crdt).await {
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
                result = latest;
                continue;
            }
            return Ok((page, prepared_crdt, result));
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
        crdt: Vec<PreparedCrdt>,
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
                None,
                pulled_at,
            ));
        }
        let crdt_changes = crdt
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
                crdt: crdt_changes,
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
        let crdt_rows = apply.crdt.clone();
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
        for change in &crdt_rows {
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

    /// Fetch the CRDT history a page needs, keeping at most
    /// [`MAX_CONCURRENT_HISTORY_REQUESTS`] hosted requests outstanding.
    async fn prepare_page_crdt(
        &mut self,
        descriptor: &RemoteSubscription,
        crdts: &[pull::PullCrdt],
    ) -> RemoteResult<Vec<PreparedCrdt>> {
        let mut prepared = (0..crdts.len()).map(|_| None).collect::<Vec<_>>();
        let mut fetches = BTreeMap::new();
        for (index, crdt) in crdts.iter().enumerate() {
            match self.plan_crdt(crdt)? {
                CrdtPlan::Converged => prepared[index] = Some(PreparedCrdt { change: None }),
                CrdtPlan::Fetch(fetch) => {
                    fetches.insert(index, fetch);
                }
            }
        }
        if !fetches.is_empty() {
            let driven = self
                .drive_crdt_window(descriptor, crdts, &mut fetches, &mut prepared)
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
                    RemoteError::Protocol("CRDT prefetch left a field unresolved".to_owned())
                })
            })
            .collect()
    }

    /// The durable manifest read that settles convergence. It performs no I/O, so a field the local
    /// manifest has already accepted costs no hosted round trip.
    fn plan_crdt(&self, crdt: &pull::PullCrdt) -> RemoteResult<CrdtPlan> {
        let local = self
            .store
            .id_local_read(&crdt.table, &crdt.id)?
            .map(|local_id| {
                self.store
                    .crdt_manifest_read(&crdt.table, &local_id, &crdt.field)
            })
            .transpose()?
            .flatten();
        if let Some(local) = &local {
            if local.kind != crdt.kind {
                return Err(RemoteError::Protocol(
                    "remote CRDT field changed kind".to_owned(),
                ));
            }
            if local.epoch > crdt.epoch {
                return Ok(CrdtPlan::Converged);
            }
        }
        let install_checkpoint = crdt.checkpoint.as_ref().filter(|checkpoint| {
            local.as_ref().is_none_or(|local| {
                local.epoch != crdt.epoch
                    || local.checkpoint.as_ref().is_none_or(|current| {
                        current.hash != checkpoint.hash
                            || current.through_cursor != checkpoint.through_cursor
                    })
            })
        });
        // Acceptance must never be derived from `last_result`: Convex delivers subscription
        // *transitions*, so a fresh driver holds none and would re-pull the causal history of every
        // already converged field. The manifest read above is the durable statement the law wants,
        // and it settles convergence before any round trip.
        if install_checkpoint.is_none()
            && local.as_ref().is_some_and(|local| {
                local.epoch == crdt.epoch && local.accepted_cursor == crdt.latest_cursor
            })
        {
            return Ok(CrdtPlan::Converged);
        }
        if let Some(checkpoint) = install_checkpoint {
            if checkpoint.bytes > MAX_CHECKPOINT_BYTES {
                return Err(RemoteError::Protocol(
                    "checkpoint exceeds the hosted compaction maximum".to_owned(),
                ));
            }
        }
        let start = if install_checkpoint.is_some()
            || local
                .as_ref()
                .is_some_and(|local| local.epoch != crdt.epoch)
        {
            None
        } else {
            local
                .as_ref()
                .and_then(|local| local.accepted_cursor.as_deref())
        };
        Ok(CrdtPlan::Fetch(CrdtFetch {
            accepted_matches_latest: local
                .as_ref()
                .is_some_and(|local| local.accepted_cursor == crdt.latest_cursor),
            bytes: install_checkpoint
                .map_or_else(Vec::new, |checkpoint| Vec::with_capacity(checkpoint.bytes)),
            checkpoint: install_checkpoint.cloned(),
            cursor: start.map(str::to_owned),
            chunk_count: 0,
            ordinal: 0,
            effects: Vec::new(),
        }))
    }

    async fn drive_crdt_window(
        &mut self,
        descriptor: &RemoteSubscription,
        crdts: &[pull::PullCrdt],
        fetches: &mut BTreeMap<usize, CrdtFetch>,
        prepared: &mut [Option<PreparedCrdt>],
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
                    RemoteError::Protocol("CRDT prefetch scheduled a settled field".to_owned())
                })?;
                let key = crdt_request_key(&crdts[index], fetch);
                // The window is the only guard against two identical requests being outstanding at
                // once. `base.subscribe` folds identical arguments onto one query id, so a shared
                // result would be harvested and unsubscribed under two subscriber ids.
                if self.prefetch_inflight.values().any(|held| held == &key) {
                    deferred.push(index);
                    continue;
                }
                let args = self.crdt_history_args(descriptor, &crdts[index], fetch)?;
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
                    RemoteError::Protocol("CRDT prefetch harvested a settled field".to_owned())
                })?;
                if apply_crdt_history_page(fetch, result)? {
                    let fetch = fetches
                        .remove(&index)
                        .expect("the settled fetch was just borrowed");
                    prepared[index] = Some(prepared_crdt(&crdts[index], fetch));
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

    fn crdt_history_args(
        &self,
        descriptor: &RemoteSubscription,
        crdt: &pull::PullCrdt,
        fetch: &CrdtFetch,
    ) -> RemoteResult<ConvexArgs> {
        match &fetch.checkpoint {
            Some(checkpoint) => pull::checkpoint_args(
                &self.config.runtime,
                &descriptor.pull_fn,
                &descriptor.pull_args,
                &crdt.table,
                &crdt.id,
                &crdt.field,
                &checkpoint.id,
                crdt.epoch,
                fetch.cursor.as_deref(),
            ),
            None => pull::causal_args(
                &self.config.runtime,
                &descriptor.pull_fn,
                &descriptor.pull_args,
                &crdt.table,
                &crdt.id,
                &crdt.field,
                crdt.epoch,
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
/// pure-CRDT (`fn:""`) push carrying such an id is buffered until the create maps it (§8 seam 3).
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
                Some("EMBEDDED_CLIENT_RETIRED") => RemoteError::Retired(message),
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

/// A received Convex function failure is distinct from a transport failure: the hosted runtime
/// executed (or could not resolve) this exact call, so replaying the unchanged envelope cannot
/// repair it. Keep component-wide retirement and protocol mismatch distinct because those are
/// deployment state, not an individual application replay verdict.
/// Recover the bounded reason a terminal push failure was retired. The hosted runtime already
/// produced this text; discarding it leaves `EMBEDDED_REJECTED` as the only signal, which cannot
/// tell an application-level reject apart from a component contract violation.
fn push_function_error_cause(result: &FunctionResult) -> Option<RemoteMutationCause> {
    match result {
        FunctionResult::Value(_) => None,
        FunctionResult::ErrorMessage(message) => Some(RemoteMutationCause::new(None, message)),
        FunctionResult::ConvexError(error) => Some(RemoteMutationCause::new(
            convex_error_code(&error.data),
            &error.message,
        )),
    }
}

fn push_function_error_is_terminal(result: &FunctionResult) -> bool {
    match result {
        FunctionResult::ErrorMessage(_) => true,
        FunctionResult::ConvexError(error) => !matches!(
            convex_error_code(&error.data),
            Some(
                "EMBEDDED_MUTATION_ID_REUSE"
                    | "EMBEDDED_CLIENT_RETIRED"
                    | "EMBEDDED_PROTOCOL_MISMATCH"
            )
        ),
        FunctionResult::Value(_) => false,
    }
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

fn crdt_request_key(crdt: &pull::PullCrdt, fetch: &CrdtFetch) -> CrdtRequestKey {
    CrdtRequestKey {
        table: crdt.table.clone(),
        row_id: crdt.id.clone(),
        field: crdt.field.clone(),
        epoch: crdt.epoch,
        checkpoint_id: fetch
            .checkpoint
            .as_ref()
            .map(|checkpoint| checkpoint.id.clone()),
        cursor: fetch.cursor.clone(),
    }
}

/// Fold one history page into its fetch, reporting whether the field's transfer is complete.
fn apply_crdt_history_page(fetch: &mut CrdtFetch, result: FunctionResult) -> RemoteResult<bool> {
    let FunctionResult::Value(value) = result else {
        return Err(function_result_error(protocol::EMBEDDED_PULL, &result));
    };
    let CrdtFetch {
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

fn prepared_crdt(crdt: &pull::PullCrdt, fetch: CrdtFetch) -> PreparedCrdt {
    let CrdtFetch {
        accepted_matches_latest,
        checkpoint,
        bytes,
        effects,
        ..
    } = fetch;
    let checkpoint = checkpoint.map(|checkpoint| storage::RemoteCrdtCheckpoint {
        bytes,
        hash: checkpoint.hash,
        through_cursor: checkpoint.through_cursor,
    });
    if checkpoint.is_none() && effects.is_empty() && accepted_matches_latest {
        return PreparedCrdt { change: None };
    }
    PreparedCrdt {
        change: Some(storage::RemoteCrdtChange {
            table: crdt.table.clone(),
            document_id: crdt.id.clone(),
            field: crdt.field.clone(),
            kind: crdt.kind,
            epoch: crdt.epoch,
            checkpoint,
            effects,
            accepted_cursor: crdt.latest_cursor.clone(),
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
    effects: &mut Vec<storage::RemoteCrdtEffect>,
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
        effects.push(storage::RemoteCrdtEffect {
            effect_id: effect.effect_id,
            cursor: effect.cursor,
            payload: effect.bytes,
            hash: effect.hash,
        });
    }
    Ok(())
}

impl<T, C, U> RemoteDriver<T, Arc<storage::EmbeddedStore>, C, U>
where
    T: RemoteTransport,
    C: RemoteClock,
{
    #[must_use]
    pub fn store(&self) -> &Arc<storage::EmbeddedStore> {
        &self.store
    }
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
                .crdt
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
            .crdt
            .iter()
            .any(|effect| (&effect.table, &effect.row_id) == (&key.0, &key.1))
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, BTreeSet, VecDeque},
        future,
        sync::{Arc, Mutex},
        time::Duration,
    };

    use convex_sync_types::{
        ClientMessage, LogLinesMessage, QuerySetModification, ServerMessage, StateModification,
        StateVersion,
    };
    use futures_util::{future::BoxFuture, FutureExt};
    use tokio::sync::{mpsc, oneshot, Notify};

    use super::{
        function_result_error, parse_identity_response, push_function_error_cause,
        rejected_target_should_retain, rejected_write_targets, ActiveRemoteWrite,
        AuthoritativeLocalAddress, InflightRemotePush, InflightRemotePushKind, PendingRemoteWrite,
        PreparedCrdt, PullSubscription, RemoteCommand, RemoteDriver, RemoteScope,
        RemoteSubscription, RemoteWrite, ReplayLane, WriteAdmission,
    };
    use crate::{
        config::{RemoteConfig, RemoteFunction},
        transport::{
            host_ingress, ConnectRequest, HostIngressReceiver, RemoteTransport, TransportEvent,
        },
        RemoteError, RemotePending, RemoteResult, RemoteTick, SystemRemoteClock,
    };
    use convex::{base_client::FunctionResult, ConvexError, Value};
    use storage::PushOutcome;

    #[test]
    fn identity_response_accepts_only_the_current_contract() {
        let authenticated = parse_identity_response(
            &serde_json::json!({
                "identity": null,
                "identityKey": "deadbeef",
                "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
            }),
            &[storage::CURRENT_WIRE_CONTRACT_ID],
        )
        .unwrap();
        assert_eq!(authenticated.identity_key, "deadbeef");
        assert_eq!(authenticated.identity_json, None);

        let unauthenticated = parse_identity_response(
            &serde_json::json!({
                "identity": null,
                "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
            }),
            &[storage::CURRENT_WIRE_CONTRACT_ID],
        )
        .unwrap();
        assert_eq!(
            unauthenticated.identity_key,
            crate::config::EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY
        );
        assert_eq!(unauthenticated.identity_json, None);

        for response in [
            serde_json::json!({
                "identity": null,
                "identityKey": "deadbeef",
            }),
            serde_json::json!({
                "identity": null,
                "identityKey": "deadbeef",
                "contractId": "sha256:unknown-contract",
            }),
        ] {
            assert!(matches!(
                parse_identity_response(&response, &[storage::CURRENT_WIRE_CONTRACT_ID]),
                Err(RemoteError::DeploymentMismatch(_))
            ));
        }
    }

    #[test]
    fn authoritative_settlement_recovers_the_durable_local_address_from_the_prepared_envelope() {
        let store = test_store("remote-authoritative-structural-address.db");
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            store,
            TraceTransport { trace },
            SystemRemoteClock::default(),
        );
        let mut queued = crate::push::decode_envelope(&replay_envelope_json("edit", 1)).unwrap();
        queued.after_images.push(storage::RevisionCandidate {
            table: "issues".to_owned(),
            row_id: "issues|11111111111111111111111111111111".to_owned(),
            content: storage::RevisionContent::Value(serde_json::json!({ "title": "updated" })),
        });
        let mut prepared = queued.clone();
        prepared.after_images[0].row_id = "j575pnjjhzf95ze91djp5v26b188xreb".to_owned();
        let response = storage::PushResponse {
            mutation_id: "edit".to_owned(),
            verdict: storage::PushVerdict::Applied,
            inserts: vec![],
            schedules: vec![],
            uploads: vec![],
            revisions: vec![],
            crdt: vec![],
            authoritative: vec![],
        };

        assert_eq!(
            driver
                .local_id_for_authoritative(
                    &queued,
                    &prepared,
                    &response,
                    "issues",
                    "j575pnjjhzf95ze91djp5v26b188xreb",
                )
                .unwrap(),
            AuthoritativeLocalAddress::Matched(
                "issues|11111111111111111111111111111111".to_owned()
            )
        );

        prepared.after_images.clear();
        assert_eq!(
            driver
                .local_id_for_authoritative(
                    &queued,
                    &prepared,
                    &response,
                    "issues",
                    "j575pnjjhzf95ze91djp5v26b188xreb",
                )
                .unwrap(),
            AuthoritativeLocalAddress::SoleDurable(
                "issues|11111111111111111111111111111111".to_owned()
            )
        );

        queued.after_images.clear();
        assert_eq!(
            driver
                .local_id_for_authoritative(
                    &queued,
                    &prepared,
                    &response,
                    "issues",
                    "j575pnjjhzf95ze91djp5v26b188xreb",
                )
                .unwrap(),
            AuthoritativeLocalAddress::AdoptHosted
        );
    }

    #[test]
    fn authoritative_settlement_rejects_one_durable_address_for_two_hosted_rows() {
        let store = test_store("remote-authoritative-ambiguous-address.db");
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            store,
            TraceTransport { trace },
            SystemRemoteClock::default(),
        );
        let mut queued = crate::push::decode_envelope(&replay_envelope_json("edit", 1)).unwrap();
        queued.after_images.push(storage::RevisionCandidate {
            table: "issues".to_owned(),
            row_id: "issues|11111111111111111111111111111111".to_owned(),
            content: storage::RevisionContent::Value(serde_json::json!({ "title": "updated" })),
        });
        let mut prepared = queued.clone();
        prepared.after_images.clear();
        let response = storage::PushResponse {
            mutation_id: "edit".to_owned(),
            verdict: storage::PushVerdict::Applied,
            inserts: vec![],
            schedules: vec![],
            uploads: vec![],
            revisions: vec![],
            crdt: vec![],
            authoritative: [
                ("j575pnjjhzf95ze91djp5v26b188xreb", "one"),
                ("k175pnjjhzf95ze91djp5v26b188xreb", "two"),
            ]
            .into_iter()
            .map(|(row_id, title)| storage::AuthoritativeChange::Put {
                table: "issues".to_owned(),
                row_id: row_id.to_owned(),
                fields: serde_json::json!({ "title": title }),
                plain_hash: format!("plain:{title}"),
            })
            .collect(),
        };

        let error = driver
            .authoritative_projections(&queued, &prepared, &response, 1)
            .unwrap_err();
        assert!(error
            .to_string()
            .contains("ambiguous durable local address"));
    }

    struct WaitingTransport {
        waited: Arc<Notify>,
    }

    #[derive(Default)]
    struct TransportTrace {
        auto_respond_to_mutations: bool,
        connect_failures: usize,
        connects: usize,
        events: VecDeque<TransportEvent>,
        mutation_settlements: VecDeque<FunctionResult>,
        query_results: VecDeque<Value>,
        sent: Vec<ClientMessage>,
        state_version: Option<StateVersion>,
        /// Host waits this transport has issued. A wait is issued when `receive_wait` builds its
        /// future, so a caller that drops the future without reading it loses the event.
        waits_issued: usize,
    }

    struct TraceTransport {
        trace: Arc<Mutex<TransportTrace>>,
    }

    impl RemoteTransport for TraceTransport {
        type Connect<'a> = BoxFuture<'a, crate::RemoteResult<()>>;
        type SendMessage<'a> = BoxFuture<'a, crate::RemoteResult<()>>;
        type Receive<'a> = BoxFuture<'a, crate::RemoteResult<TransportEvent>>;
        type Close<'a> = BoxFuture<'a, crate::RemoteResult<()>>;

        fn connect(&mut self, _request: ConnectRequest) -> Self::Connect<'_> {
            let mut trace = self
                .trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            trace.connects += 1;
            if trace.connect_failures > 0 {
                trace.connect_failures -= 1;
                return future::ready(Err(RemoteError::Transport(
                    "injected connect failure".to_owned(),
                )))
                .boxed();
            }
            future::ready(Ok(())).boxed()
        }

        fn send(&mut self, message: ClientMessage) -> Self::SendMessage<'_> {
            let mut trace = self
                .trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let request_id = match &message {
                ClientMessage::Mutation { request_id, .. } if trace.auto_respond_to_mutations => {
                    Some(*request_id)
                }
                _ => None,
            };
            let query_set = match &message {
                ClientMessage::ModifyQuerySet {
                    base_version,
                    modifications,
                    new_version,
                } => Some((
                    *base_version,
                    *new_version,
                    modifications
                        .iter()
                        .filter_map(|modification| match modification {
                            QuerySetModification::Add(query) => Some(query.query_id),
                            QuerySetModification::Remove { .. } => None,
                        })
                        .collect::<Vec<_>>(),
                )),
                _ => None,
            };
            trace.sent.push(message);
            if let Some(request_id) = request_id {
                let settlement = trace
                    .mutation_settlements
                    .pop_front()
                    .unwrap_or(FunctionResult::Value(Value::Null));
                let start = trace.state_version.unwrap_or_else(StateVersion::initial);
                let (events, end) = covering_mutation_events_after(start, request_id, settlement);
                trace.state_version = Some(end);
                trace.events.extend(events);
            }
            if let Some((base_version, new_version, query_ids)) = query_set
                .filter(|_| trace.state_version.is_some() || !trace.query_results.is_empty())
            {
                let start = trace.state_version.unwrap_or_else(StateVersion::initial);
                debug_assert_eq!(start.query_set, base_version);
                let end = StateVersion {
                    query_set: new_version,
                    ts: start.ts.succ().expect("test timestamp should advance"),
                    ..start
                };
                let modifications = query_ids
                    .into_iter()
                    .filter_map(|query_id| {
                        trace.query_results.pop_front().map(|result| {
                            StateModification::QueryUpdated {
                                query_id,
                                value: result,
                                log_lines: LogLinesMessage(Vec::new()),
                                journal: None,
                            }
                        })
                    })
                    .collect();
                trace.state_version = Some(end);
                trace
                    .events
                    .push_back(TransportEvent::ServerMessage(ServerMessage::Transition {
                        start_version: start,
                        end_version: end,
                        modifications,
                        client_clock_skew: None,
                        server_ts: None,
                    }));
            }
            future::ready(Ok(())).boxed()
        }

        fn receive(&mut self, _timeout: Duration) -> Self::Receive<'_> {
            let event = self
                .trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .events
                .pop_front()
                .unwrap_or(TransportEvent::Timeout);
            future::ready(Ok(event)).boxed()
        }

        fn receive_wait(&mut self) -> Self::Receive<'_> {
            let event = {
                let mut trace = self
                    .trace
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                trace.waits_issued += 1;
                trace.events.pop_front()
            };
            match event {
                Some(event) => future::ready(Ok(event)).boxed(),
                None => future::pending().boxed(),
            }
        }

        /// Wakes immediately rather than after `delay`. An arm is advisory, and the actor arms
        /// before it waits, so the wake is already queued by the time it looks.
        fn arm_wake(&mut self, _delay: Duration) {
            self.trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .events
                .push_back(TransportEvent::Wake);
        }

        fn close(&mut self) -> Self::Close<'_> {
            future::ready(Ok(())).boxed()
        }
    }

    /// The wasm transport's arrangement as a driver-level double: the host offers frames into a
    /// Rust-owned channel, and `receive_wait` is exactly that channel's cancel-safe read.
    struct IngressTransport {
        signals: HostIngressReceiver,
    }

    impl RemoteTransport for IngressTransport {
        type Connect<'a> = BoxFuture<'a, crate::RemoteResult<()>>;
        type SendMessage<'a> = BoxFuture<'a, crate::RemoteResult<()>>;
        type Receive<'a> = BoxFuture<'a, crate::RemoteResult<TransportEvent>>;
        type Close<'a> = BoxFuture<'a, crate::RemoteResult<()>>;

        fn connect(&mut self, _request: ConnectRequest) -> Self::Connect<'_> {
            self.signals.reset();
            future::ready(Ok(())).boxed()
        }

        fn send(&mut self, _message: ClientMessage) -> Self::SendMessage<'_> {
            future::ready(Ok(())).boxed()
        }

        fn receive(&mut self, _timeout: Duration) -> Self::Receive<'_> {
            let event = self
                .signals
                .try_next_event()
                .unwrap_or(Ok(TransportEvent::Timeout));
            future::ready(event).boxed()
        }

        fn receive_wait(&mut self) -> Self::Receive<'_> {
            async move { self.signals.next_event().await }.boxed()
        }

        fn close(&mut self) -> Self::Close<'_> {
            future::ready(Ok(())).boxed()
        }
    }

    fn test_store(name: &str) -> Arc<storage::EmbeddedStore> {
        let path = storage::testkit::tmp_path(name);
        let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap()).unwrap());
        store.setup(&storage::testkit::schema()).unwrap();
        store
    }

    fn empty_pull_result() -> storage::RemotePageWriteResult {
        storage::RemotePageWriteResult {
            projection: storage::AuthoritativeApplyResult {
                committed: Vec::new(),
                reroots: Vec::new(),
            },
            projection_deleted: 0,
            crdt: Vec::new(),
            result_changed: None,
        }
    }

    fn replay_envelope_json(mutation_id: &str, commit_seq: i64) -> String {
        serde_json::json!({
            "mutationId": mutation_id,
            "commitSeq": commit_seq,
            "clientRuntime": {
                "schemaHash": "local",
                "moduleGraphHash": "local",
                "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
            },
            "functionName": "documents:write",
            "args": {},
            "resultHash": "result",
            "idPaths": [],
            "mutationTime": 1,
            "randomSeed": "seed",
            "localInserts": [],
            "localSchedules": [],
            "inserts": [],
            "argRefs": [],
            "reads": [],
            "schedules": [],
            "uploads": [],
            "afterImages": [],
            "crdt": [],
            "revisionCheckpoints": [],
        })
        .to_string()
    }

    fn empty_remote_write(subscription: &str) -> RemoteWrite {
        RemoteWrite::Page(storage::RemotePageWrite {
            subscription: subscription.to_owned(),
            members: Vec::new(),
            projections: Vec::new(),
            crdt: Vec::new(),
            blobs: Vec::new(),
            cursor: None,
            received_time: 0,
            result: None,
        })
    }

    fn covering_mutation_events(
        request_id: convex_sync_types::SessionRequestSeqNumber,
        result: FunctionResult,
    ) -> [TransportEvent; 2] {
        covering_mutation_events_after(StateVersion::initial(), request_id, result).0
    }

    fn covering_mutation_events_after(
        start: StateVersion,
        request_id: convex_sync_types::SessionRequestSeqNumber,
        result: FunctionResult,
    ) -> ([TransportEvent; 2], StateVersion) {
        let end = StateVersion {
            ts: start.ts.succ().expect("test timestamp should advance"),
            ..start
        };
        (
            [
                TransportEvent::ServerMessage(ServerMessage::MutationResponse {
                    request_id,
                    result: result.into(),
                    ts: Some(end.ts),
                    log_lines: LogLinesMessage(Vec::new()),
                }),
                TransportEvent::ServerMessage(ServerMessage::Transition {
                    start_version: start,
                    end_version: end,
                    modifications: Vec::new(),
                    client_clock_skew: None,
                    server_ts: None,
                }),
            ],
            end,
        )
    }

    fn applied_push_result(mutation_id: &str) -> FunctionResult {
        FunctionResult::Value(Value::Object(BTreeMap::from([
            (
                "mutationId".to_owned(),
                Value::String(mutation_id.to_owned()),
            ),
            ("outcome".to_owned(), Value::String("applied".to_owned())),
            ("result".to_owned(), Value::Null),
            ("inserts".to_owned(), Value::Array(Vec::new())),
            ("schedules".to_owned(), Value::Array(Vec::new())),
            ("uploads".to_owned(), Value::Array(Vec::new())),
            ("revisions".to_owned(), Value::Array(Vec::new())),
            ("crdt".to_owned(), Value::Array(Vec::new())),
            ("authoritative".to_owned(), Value::Array(Vec::new())),
        ])))
    }

    fn crdt_envelope_json(mutation_id: &str, commit_seq: i64, _base_seq: i64) -> String {
        let payload = Vec::new();
        serde_json::json!({
            "mutationId": mutation_id,
            "commitSeq": commit_seq,
            "clientRuntime": {
                "schemaHash": "local",
                "moduleGraphHash": "local",
                "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
            },
            "functionName": "documents:write",
            "args": {},
            "resultHash": "result",
            "idPaths": [],
            "mutationTime": 1,
            "randomSeed": "seed",
            "localInserts": [],
            "localSchedules": [],
            "inserts": [],
            "argRefs": [],
            "reads": [],
            "schedules": [],
            "uploads": [],
            "afterImages": [],
            "crdt": [{
                "effectId": format!("{mutation_id}:effect"),
                "table": "documents",
                "rowId": "documents|row",
                "field": "body",
                "kind": "text",
                "payload": serde_json::Value::from(Value::Bytes(payload.clone())),
                "hash": crate::push::sha256_hex(&payload),
                "peerId": "1",
                "intent": { "op": "splice", "index": 0, "delete": 0, "insert": "" },
            }],
            "revisionCheckpoints": [],
        })
        .to_string()
    }

    fn rebase_push_result(mutation_id: &str) -> FunctionResult {
        FunctionResult::Value(Value::Object(BTreeMap::from([
            (
                "mutationId".to_owned(),
                Value::String(mutation_id.to_owned()),
            ),
            ("outcome".to_owned(), Value::String("rebase".to_owned())),
            ("error".to_owned(), settlement_error("EMBEDDED_REBASE")),
            ("inserts".to_owned(), Value::Array(Vec::new())),
            ("schedules".to_owned(), Value::Array(Vec::new())),
            ("uploads".to_owned(), Value::Array(Vec::new())),
            ("revisions".to_owned(), Value::Array(Vec::new())),
            ("crdt".to_owned(), Value::Array(Vec::new())),
            ("authoritative".to_owned(), Value::Array(Vec::new())),
        ])))
    }

    fn conflict_push_result(mutation_id: &str) -> FunctionResult {
        FunctionResult::Value(Value::Object(BTreeMap::from([
            (
                "mutationId".to_owned(),
                Value::String(mutation_id.to_owned()),
            ),
            ("outcome".to_owned(), Value::String("conflict".to_owned())),
            ("error".to_owned(), settlement_error("EMBEDDED_CONFLICT")),
            ("inserts".to_owned(), Value::Array(Vec::new())),
            ("schedules".to_owned(), Value::Array(Vec::new())),
            ("uploads".to_owned(), Value::Array(Vec::new())),
            ("revisions".to_owned(), Value::Array(Vec::new())),
            ("crdt".to_owned(), Value::Array(Vec::new())),
            ("authoritative".to_owned(), Value::Array(Vec::new())),
        ])))
    }

    fn rejected_push_result(mutation_id: &str, code: &str) -> FunctionResult {
        FunctionResult::Value(Value::Object(BTreeMap::from([
            (
                "mutationId".to_owned(),
                Value::String(mutation_id.to_owned()),
            ),
            ("outcome".to_owned(), Value::String("rejected".to_owned())),
            ("error".to_owned(), settlement_error(code)),
            ("inserts".to_owned(), Value::Array(Vec::new())),
            ("schedules".to_owned(), Value::Array(Vec::new())),
            ("uploads".to_owned(), Value::Array(Vec::new())),
            ("revisions".to_owned(), Value::Array(Vec::new())),
            ("crdt".to_owned(), Value::Array(Vec::new())),
            ("authoritative".to_owned(), Value::Array(Vec::new())),
        ])))
    }

    fn settlement_error(code: &str) -> Value {
        Value::Object(BTreeMap::from([(
            "code".to_owned(),
            Value::String(code.to_owned()),
        )]))
    }

    fn mutation_reuse_result(outcome: &str) -> FunctionResult {
        FunctionResult::ConvexError(ConvexError {
            message: "Mutation ID was reused with a different replay fingerprint.".to_owned(),
            data: Value::Object(BTreeMap::from([
                (
                    "code".to_owned(),
                    Value::String("EMBEDDED_MUTATION_ID_REUSE".to_owned()),
                ),
                ("priorOutcome".to_owned(), Value::String(outcome.to_owned())),
            ])),
        })
    }

    async fn wait_for_actor_trace(
        trace: &Arc<Mutex<Vec<&'static str>>>,
        expected: &[&'static str],
        message: &'static str,
    ) {
        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                if trace
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .as_slice()
                    == expected
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect(message);
    }

    impl RemoteTransport for WaitingTransport {
        type Connect<'a> = BoxFuture<'a, crate::RemoteResult<()>>;
        type SendMessage<'a> = BoxFuture<'a, crate::RemoteResult<()>>;
        type Receive<'a> = BoxFuture<'a, crate::RemoteResult<TransportEvent>>;
        type Close<'a> = BoxFuture<'a, crate::RemoteResult<()>>;

        fn connect(&mut self, _request: ConnectRequest) -> Self::Connect<'_> {
            async { Ok(()) }.boxed()
        }

        fn send(&mut self, _message: convex_sync_types::ClientMessage) -> Self::SendMessage<'_> {
            async { Ok(()) }.boxed()
        }

        fn receive(&mut self, _timeout: Duration) -> Self::Receive<'_> {
            async { Ok(TransportEvent::Timeout) }.boxed()
        }

        fn receive_wait(&mut self) -> Self::Receive<'_> {
            let waited = Arc::clone(&self.waited);
            async move {
                waited.notify_one();
                future::pending().await
            }
            .boxed()
        }

        fn close(&mut self) -> Self::Close<'_> {
            async { Ok(()) }.boxed()
        }
    }

    #[test]
    fn protocol_mismatch_application_error_has_a_terminal_category() {
        let result = FunctionResult::ConvexError(ConvexError {
            message: "Embedded protocol 5 is not supported.".to_owned(),
            data: Value::Object(BTreeMap::from([(
                "code".to_owned(),
                Value::String("EMBEDDED_PROTOCOL_MISMATCH".to_owned()),
            )])),
        });

        assert!(matches!(
            function_result_error("embedded:pull", &result),
            RemoteError::DeploymentMismatch(message)
                if message.contains("Embedded protocol 5 is not supported")
        ));
    }

    #[test]
    fn client_retirement_convex_error_survives_prod_redaction() {
        let result = FunctionResult::ConvexError(ConvexError {
            message: "Embedded remote client has been permanently retired.".to_owned(),
            data: Value::Object(BTreeMap::from([(
                "code".to_owned(),
                Value::String("EMBEDDED_CLIENT_RETIRED".to_owned()),
            )])),
        });

        let error = function_result_error("embedded:push", &result);
        assert!(matches!(&error, RemoteError::Retired(_)));
        assert!(!error.is_transient());
    }

    #[test]
    fn a_plain_application_error_is_never_retirement() {
        assert!(matches!(
            function_result_error(
                "embedded:push",
                &FunctionResult::ErrorMessage(
                    "Embedded remote client has been permanently retired.".to_owned(),
                ),
            ),
            RemoteError::Protocol(_)
        ));
        assert!(matches!(
            function_result_error(
                "embedded:push",
                &FunctionResult::ErrorMessage("some other failure".to_owned()),
            ),
            RemoteError::Protocol(_)
        ));
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "the fixture keeps mixed document and CRDT rejection targets readable together"
    )]
    fn rejected_targets_include_crdt_only_rows_and_deduplicate_mixed_rows() {
        let mut envelope = storage::PushEnvelope {
            mutation_id: "mutation".to_owned(),
            replay_id: "mutation".to_owned(),
            logical_fingerprint: "logical".to_owned(),
            commit_seq: 1,
            runtime: storage::RuntimeWireIdentity {
                schema_hash: "schema".to_owned(),
                module_graph_hash: "modules".to_owned(),
                contract_id: "sha256:unknown-contract".to_owned(),
            },
            function: "documents:write".to_owned(),
            args: serde_json::Value::Null,
            result_hash: "result".to_owned(),
            id_paths: Vec::new(),
            mutation_time_hlc: 1.0,
            rng_seed: "seed".to_owned(),
            id_allocations: Vec::new(),
            local_schedule_ids: Vec::new(),
            inserts: Vec::new(),
            arg_refs: Vec::new(),
            read_set: Vec::new(),
            schedules: Vec::new(),
            uploads: Vec::new(),
            after_images: Vec::new(),
            crdt: Vec::new(),
            revision_checkpoints: Vec::new(),
        };
        envelope.after_images.push(storage::RevisionCandidate {
            table: "documents".to_owned(),
            row_id: "documents|mixed".to_owned(),
            content: storage::RevisionContent::Value(serde_json::json!({ "title": "mixed" })),
        });
        envelope.after_images.push(storage::RevisionCandidate {
            table: "documents".to_owned(),
            row_id: "documents|plain".to_owned(),
            content: storage::RevisionContent::Value(serde_json::json!({ "title": "plain" })),
        });
        envelope.crdt.extend([
            storage::CrdtEffect {
                effect_id: "effect-mixed".to_owned(),
                peer_id: "1".to_owned(),
                table: "documents".to_owned(),
                row_id: "documents|mixed".to_owned(),
                field: "body".to_owned(),
                kind: storage::CrdtFieldKind::Text,
                base_seq: 0,
                projection: serde_json::json!("mixed"),
                projection_hash: "mixed-hash".to_owned(),
                payload: vec![1],
                hash: String::new(),
                intent: serde_json::json!({}),
            },
            storage::CrdtEffect {
                effect_id: "effect-crdt".to_owned(),
                peer_id: "1".to_owned(),
                table: "documents".to_owned(),
                row_id: "documents|crdt".to_owned(),
                field: "body".to_owned(),
                kind: storage::CrdtFieldKind::Text,
                base_seq: 0,
                projection: serde_json::json!("crdt"),
                projection_hash: "crdt-hash".to_owned(),
                payload: vec![2],
                hash: String::new(),
                intent: serde_json::json!({}),
            },
        ]);

        assert_eq!(
            rejected_write_targets(&envelope),
            BTreeSet::from([
                ("documents".to_owned(), "documents|crdt".to_owned()),
                ("documents".to_owned(), "documents|mixed".to_owned()),
                ("documents".to_owned(), "documents|plain".to_owned()),
            ]),
        );
        let plain = ("documents".to_owned(), "documents|plain".to_owned());
        let crdt = ("documents".to_owned(), "documents|crdt".to_owned());
        assert!(!rejected_target_should_retain(
            &envelope,
            &BTreeMap::new(),
            &plain,
            false,
        ));
        assert!(rejected_target_should_retain(
            &envelope,
            &BTreeMap::new(),
            &crdt,
            false,
        ));
        assert!(rejected_target_should_retain(
            &envelope,
            &BTreeMap::from([(plain.clone(), "rev:plain".to_owned())]),
            &plain,
            false,
        ));
        assert!(rejected_target_should_retain(
            &envelope,
            &BTreeMap::new(),
            &plain,
            true,
        ));
    }

    #[tokio::test]
    async fn authored_watch_change_adds_before_remove_and_rebase_retains_subscription() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-subscription-order.db"),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        let old = RemoteSubscription {
            pull_fn: "issues:old".to_owned(),
            pull_args: serde_json::json!({}),
            result_cache_key: None,
            cursor: None,
        };
        let old_key = super::remote_subscription_key(&old).unwrap();
        let old_args = crate::pull::args(&driver.config.runtime, &old.pull_args)
            .expect("old pull args should encode");
        let old_id = driver.base.subscribe(
            crate::protocol::pull_function().unwrap().into_udf_path(),
            old_args,
        );
        driver.pull_subscriptions.push(PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: old_key,
            subscriber_id: old_id,
            cursor: None,
        });
        driver.scope = RemoteScope {
            subscriptions: vec![old],
        };
        driver.flush_outbound().await.unwrap();
        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .clear();

        let new = RemoteSubscription {
            pull_fn: "issues:new".to_owned(),
            pull_args: serde_json::json!({}),
            result_cache_key: None,
            cursor: None,
        };
        let new_key = super::remote_subscription_key(&new).unwrap();
        driver
            .scope_write(RemoteScope {
                subscriptions: vec![new.clone()],
            })
            .unwrap();
        let (added, _) = driver.subscribe_missing().await.unwrap();
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].0, new_key);
        driver.remove_retired_subscriptions().unwrap();
        driver.start_next_remote_write(WriteAdmission::Next);
        driver.flush_outbound().await.unwrap();

        assert!(matches!(
            driver
                .remote_write_active
                .as_ref()
                .map(|active| &active.pending.write),
            Some(RemoteWrite::SubscriptionDelete { .. })
        ));

        let operations = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .iter()
            .flat_map(|message| match message {
                ClientMessage::ModifyQuerySet { modifications, .. } => modifications
                    .iter()
                    .map(|modification| match modification {
                        QuerySetModification::Add(_) => "add",
                        QuerySetModification::Remove { .. } => "remove",
                    })
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .collect::<Vec<_>>();
        assert_eq!(operations, vec!["add", "remove"]);

        driver
            .drive_remote_write(WriteAdmission::Next)
            .await
            .unwrap();

        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .clear();
        let retained = driver.pull_subscriptions[0].subscriber_id;
        driver.wait_for_rebase_remote_write();
        driver.flush_outbound().await.unwrap();
        assert_eq!(driver.pull_subscriptions[0].subscriber_id, retained);
        assert!(trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .is_empty());
    }

    #[tokio::test]
    async fn reconnect_resends_each_query_and_mutation_once() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-reconnect.db"),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let subscriber_id = driver
            .base
            .subscribe("issues:read".parse().unwrap(), BTreeMap::new());
        driver.pull_subscriptions.push(PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: "issues".to_owned(),
            subscriber_id,
            cursor: None,
        });
        let _mutation = driver
            .base
            .mutation("issues:write".parse().unwrap(), BTreeMap::new());
        driver.flush_outbound().await.unwrap();
        {
            let mut trace = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            trace.sent.clear();
            trace.connects = 0;
        }

        assert!(driver.reconnect("test reconnect".to_owned()).await.unwrap());
        driver.flush_outbound().await.unwrap();
        let trace = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(driver.pull_subscriptions[0].subscriber_id, subscriber_id);
        assert_eq!(trace.connects, 1);
        assert_eq!(
            trace
                .sent
                .iter()
                .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
                .count(),
            1
        );
        assert_eq!(
            trace
                .sent
                .iter()
                .flat_map(|message| match message {
                    ClientMessage::ModifyQuerySet { modifications, .. } => modifications.iter(),
                    _ => [].iter(),
                })
                .filter(|modification| matches!(modification, QuerySetModification::Add(_)))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn reconnect_auth_gate_blocks_resend_until_token_refresh_succeeds() {
        use std::sync::atomic::{AtomicBool, Ordering};

        use convex::{base_client::AuthTokenFetcher, AuthenticationToken};

        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let fetch_ok = Arc::new(AtomicBool::new(true));
        let fetch_ok_closure = Arc::clone(&fetch_ok);
        let fetcher: AuthTokenFetcher = Box::new(move |_force_refresh| {
            let ok = fetch_ok_closure.load(Ordering::SeqCst);
            async move {
                if ok {
                    Ok(AuthenticationToken::User("jwt".to_owned()))
                } else {
                    Err(anyhow::anyhow!("token fetch failed"))
                }
            }
            .boxed()
        });
        let mut config = RemoteConfig::new("https://example.convex.cloud".parse().unwrap());
        config.auth = crate::config::RemoteAuth::Fetcher(Arc::new(fetcher));
        let mut driver = RemoteDriver::open_with_store(
            config,
            test_store("remote-reconnect-auth.db"),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let subscriber_id = driver
            .base
            .subscribe("issues:read".parse().unwrap(), BTreeMap::new());
        driver.pull_subscriptions.push(PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: "issues".to_owned(),
            subscriber_id,
            cursor: None,
        });
        let _mutation = driver
            .base
            .mutation("issues:write".parse().unwrap(), BTreeMap::new());
        driver.flush_outbound().await.unwrap();

        let mutation_count = |trace: &TransportTrace| {
            trace
                .sent
                .iter()
                .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
                .count()
        };
        let query_add_count = |trace: &TransportTrace| {
            trace
                .sent
                .iter()
                .flat_map(|message| match message {
                    ClientMessage::ModifyQuerySet { modifications, .. } => modifications.iter(),
                    _ => [].iter(),
                })
                .filter(|modification| matches!(modification, QuerySetModification::Add(_)))
                .count()
        };

        {
            let mut trace = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            trace.sent.clear();
            trace.connects = 0;
        }
        fetch_ok.store(false, Ordering::SeqCst);
        assert!(!driver.reconnect("auth gate".to_owned()).await.unwrap());
        driver.flush_outbound().await.unwrap();
        assert!(!driver.connected);
        {
            let trace = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(trace.connects, 1);
            assert_eq!(mutation_count(&trace), 0);
            assert_eq!(query_add_count(&trace), 0);
        }

        {
            let mut trace = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            trace.sent.clear();
            trace.connects = 0;
        }
        fetch_ok.store(true, Ordering::SeqCst);
        assert!(driver.reconnect("auth gate".to_owned()).await.unwrap());
        driver.flush_outbound().await.unwrap();
        assert!(driver.connected);
        {
            let trace = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(trace.connects, 1);
            assert_eq!(mutation_count(&trace), 1);
            assert_eq!(query_add_count(&trace), 1);
        }
    }

    #[tokio::test]
    async fn remote_receipt_propagates_a_terminal_push_result() {
        let store = test_store("remote-ack-terminal.db");
        let mut envelope: serde_json::Value =
            serde_json::from_str(&replay_envelope_json("ack-me", 1)).unwrap();
        envelope["replayId"] = serde_json::Value::String("replay:ack-me".to_owned());
        store
            .remote_push_envelope_write("ack-me", 1, &envelope.to_string(), 1)
            .unwrap();
        store
            .remote_settlement_write(&storage::RemoteSettlementWrite {
                mutation_id: "ack-me".to_owned(),
                expected_commit_seq: 1,
                now_ms: 0,
                outcome: storage::RemoteSettlementOutcome::Applied {
                    ids: Vec::new(),
                    schedules: Vec::new(),
                    projections: Vec::new(),
                    crdt: Vec::new(),
                },
            })
            .unwrap();
        assert_eq!(
            store.remote_receipt_read(8).unwrap(),
            vec!["replay:ack-me".to_owned()]
        );

        let trace = Arc::new(Mutex::new(TransportTrace {
            auto_respond_to_mutations: true,
            mutation_settlements: VecDeque::from([FunctionResult::ConvexError(ConvexError {
                message: "Embedded remote client has been permanently retired.".to_owned(),
                data: Value::Object(BTreeMap::from([(
                    "code".to_owned(),
                    Value::String("EMBEDDED_CLIENT_RETIRED".to_owned()),
                )])),
            })]),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            store,
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        let error = driver.acknowledge_settlements().await.unwrap_err();
        assert!(matches!(error, RemoteError::Retired(_)), "{error:?}");
    }

    #[tokio::test]
    async fn remote_receipt_swallows_a_transient_mutation_failure() {
        let store = test_store("remote-ack-transient.db");
        store
            .remote_push_envelope_write("ack-me", 1, &replay_envelope_json("ack-me", 1), 1)
            .unwrap();
        store
            .remote_settlement_write(&storage::RemoteSettlementWrite {
                mutation_id: "ack-me".to_owned(),
                expected_commit_seq: 1,
                now_ms: 0,
                outcome: storage::RemoteSettlementOutcome::Applied {
                    ids: Vec::new(),
                    schedules: Vec::new(),
                    projections: Vec::new(),
                    crdt: Vec::new(),
                },
            })
            .unwrap();

        let trace = Arc::new(Mutex::new(TransportTrace {
            connect_failures: 1,
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            store,
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = false;

        let tick = driver.acknowledge_settlements().await.unwrap();
        assert_eq!(tick.receipts_pushed, 0);
    }

    #[tokio::test]
    async fn a_ready_pull_reports_no_scope_after_the_initial_page_write() {
        let trace = Arc::new(Mutex::new(TransportTrace {
            query_results: VecDeque::from([Value::try_from(serde_json::json!({
                "members": [],
                "changes": [],
                "crdt": [],
            }))
            .unwrap()]),
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-browser-initial-pending.db"),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        driver
            .scope_write(RemoteScope {
                subscriptions: vec![RemoteSubscription {
                    pull_fn: "documents:read".to_owned(),
                    pull_args: serde_json::json!({}),
                    result_cache_key: None,
                    cursor: None,
                }],
            })
            .unwrap();

        let tick = driver
            .pull_ready_interruptible(false, || false)
            .await
            .unwrap();

        assert_eq!(tick.pull_snapshots, 1);
        assert_eq!(tick.pending, Some(RemotePending::default()));
    }

    /// A hosted cursor boundary the deployment has already evicted cannot be found by any number of
    /// scan pages, and it is not coming back. That failure used to leave `resolve_subscription_cursor`
    /// as an error, propagated by `?` through `pull_subscribe` and `subscribe_missing` out of the
    /// pull — ahead of the ready-message drain — so one subscription's dead boundary took every other
    /// subscription, the settlement write, and the whole push lane with it, on every tick forever.
    /// This pins the neighbours: the surviving subscription still commits its page in the same turn
    /// the dead one reports itself, and the dead one is not scanned again.
    #[tokio::test]
    async fn a_vanished_cursor_boundary_settles_only_its_own_subscription() {
        let trace = Arc::new(Mutex::new(TransportTrace {
            query_results: VecDeque::from([
                Value::try_from(serde_json::json!({
                    "members": [],
                    "changes": [],
                    "crdt": [],
                }))
                .unwrap(),
                Value::try_from(serde_json::json!({
                    "found": false,
                    "cursor": null,
                    "isDone": true,
                }))
                .unwrap(),
            ]),
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-vanished-cursor-boundary.db"),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let neighbour = RemoteSubscription {
            pull_fn: "documents:list".to_owned(),
            pull_args: serde_json::json!({}),
            result_cache_key: None,
            cursor: None,
        };
        let evicted = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({ "after": null }),
            result_cache_key: None,
            cursor: Some(super::RemoteCursor {
                path: "/after".to_owned(),
                boundary: serde_json::json!("documents|deadbeef"),
            }),
        };
        let neighbour_key = super::remote_subscription_key(&neighbour).unwrap();
        let evicted_key = super::remote_subscription_key(&evicted).unwrap();
        driver
            .scope_write(RemoteScope {
                subscriptions: vec![neighbour, evicted],
            })
            .unwrap();

        let tick = driver
            .pull_ready_interruptible(false, || false)
            .await
            .expect("a dead boundary must not fail the turn every other lane shares");

        assert_eq!(
            tick.pull_snapshots, 1,
            "the neighbouring subscription still commits its page in the same turn",
        );
        assert_eq!(
            driver
                .pull_subscriptions
                .iter()
                .map(|active| active.key.clone())
                .collect::<Vec<_>>(),
            vec![neighbour_key],
            "only the subscription whose boundary vanished is left unsubscribed",
        );
        assert_eq!(tick.pull_diagnostics, 1);
        let reported = tick.pull_error.expect("the dead boundary reports itself");
        assert!(
            reported.starts_with("EMBEDDED_REPLICATION: "),
            "a replication fault no narrower registered code names settles under the residual: {reported}",
        );
        assert!(
            reported.contains("hosted cursor boundary was not found"),
            "the reason travels in the message: {reported}",
        );
        assert_eq!(
            tick.pending.as_ref().map(|pending| pending.scope),
            Some(1),
            "the unresolved subscription stays owed, and only it",
        );
        assert!(driver.cursor_boundary_missing.contains(&evicted_key));
        let scanned = pull_queries_issued(&trace);

        let second = driver
            .pull_ready_interruptible(false, || false)
            .await
            .unwrap();

        assert_eq!(
            second.pull_diagnostics, 0,
            "a boundary that is gone is reported once, not on every tick",
        );
        assert_eq!(second.pull_error, None);
        assert_eq!(
            pull_queries_issued(&trace),
            scanned,
            "a held boundary puts no further scan page on the wire",
        );
    }

    /// `local_progress` is the only thing standing between a resident actor's ingress-driven turn and
    /// the upload lane's round trip. `false` must skip [`RemoteDriver::drain_uploads`] outright — not
    /// merely find nothing to do — so the branch is pinned against an upload the lane cannot possibly
    /// complete: entering it is observable, skipping it is silent.
    #[tokio::test]
    async fn a_ready_pull_enters_the_upload_lane_only_on_local_progress() {
        let store = test_store("remote-ready-pull-upload-lane.db");
        store
            .upload_write(&storage::PendingUpload {
                local_storage_id: "_storage|11111111111111111111111111111111".to_owned(),
                sha256: "0".repeat(64),
                size: 4,
                content_type: None,
                lease: storage::UploadLease::Pending,
                created_time: 0,
                updated_time: 0,
            })
            .unwrap();
        let trace = Arc::new(Mutex::new(TransportTrace {
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            TraceTransport { trace },
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        let skipped = driver
            .pull_ready_interruptible(false, || false)
            .await
            .expect("no local progress means the upload lane is never entered");
        assert_eq!(
            skipped.pending.as_ref().map(|pending| pending.uploads),
            Some(1),
            "the queued upload is still owed, untouched",
        );

        let error = driver
            .pull_ready_interruptible(true, || false)
            .await
            .expect_err(
                "local progress enters the lane, which reaches this upload's missing bytes",
            );
        assert!(
            error.to_string().contains("missing local blob bytes"),
            "the lane got as far as reading the blob: {error}",
        );
    }

    #[tokio::test]
    async fn a_resident_actor_serves_commands_through_its_handle_until_it_is_closed() {
        let trace = Arc::new(Mutex::new(TransportTrace {
            query_results: VecDeque::from([Value::try_from(serde_json::json!({
                "members": [],
                "changes": [],
                "crdt": [],
            }))
            .unwrap()]),
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-resident-handle.db"),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let (handle, commands) = super::remote_command_channel();
        let actor = tokio::spawn(driver.run(commands, |_| {}));

        handle
            .queue_scope_write(RemoteScope {
                subscriptions: vec![RemoteSubscription {
                    pull_fn: "documents:read".to_owned(),
                    pull_args: serde_json::json!({}),
                    result_cache_key: None,
                    cursor: None,
                }],
            })
            .unwrap();
        let tick = handle.pull_ready(false).await.unwrap();
        assert_eq!(tick.pull_snapshots, 1);
        assert_eq!(tick.pending, Some(RemotePending::default()));

        handle.close().await.unwrap();
        actor.await.unwrap().unwrap();
        assert!(matches!(handle.pull().await, Err(RemoteError::Closed)));
    }

    #[tokio::test]
    async fn a_ready_pull_settles_and_acknowledges_the_final_replay() {
        let store = test_store("remote-browser-settlement-pending.db");
        store
            .remote_push_envelope_write("settled", 1, &replay_envelope_json("settled", 1), 1)
            .unwrap();

        let trace = Arc::new(Mutex::new(TransportTrace {
            auto_respond_to_mutations: true,
            mutation_settlements: VecDeque::from([applied_push_result("settled")]),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            store,
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let pushed = driver.doc_push().await.unwrap();
        assert_eq!(
            pushed.tick.pending,
            Some(RemotePending {
                inflight: 1,
                mutations: 1,
                ..RemotePending::default()
            })
        );

        let tick = driver
            .pull_ready_interruptible(false, || false)
            .await
            .unwrap();

        assert_eq!(tick.push_accepted, 1);
        assert_eq!(tick.receipts_pushed, 1);
        assert_eq!(tick.pending, Some(RemotePending::default()));
    }

    #[tokio::test]
    async fn replay_lane_dispatches_ready_prefix_before_any_response() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-replay-lane.db");
        store
            .remote_push_envelope_write("first", 1, &replay_envelope_json("first", 1), 1)
            .unwrap();
        store
            .remote_push_envelope_write("second", 2, &replay_envelope_json("second", 2), 2)
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            store,
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        let pushed = driver.doc_push().await.unwrap();

        assert_eq!(pushed.tick.push_attempted, 2);
        assert_eq!(
            pushed.tick.pending,
            Some(RemotePending {
                inflight: 2,
                mutations: 2,
                ..RemotePending::default()
            })
        );
        assert_eq!(driver.inflight_remote_push.len(), 2);
        let request_ids = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .iter()
            .filter_map(|message| match message {
                ClientMessage::Mutation { request_id, .. } => Some(*request_id),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(request_ids, vec![0, 1]);
    }

    #[tokio::test]
    async fn a_queued_command_stops_the_push_phase_before_it_dispatches() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let store = test_store("remote-push-yield.db");
        store
            .remote_push_envelope_write("first", 1, &replay_envelope_json("first", 1), 1)
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            store,
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        let yielded = driver
            .push_after_remote_write_interruptible(&mut || true)
            .await
            .unwrap();

        assert_eq!(yielded.push_attempted, 0);
        assert!(driver.inflight_remote_push.is_empty());

        let resumed = driver
            .push_after_remote_write_interruptible(&mut || false)
            .await
            .unwrap();

        assert_eq!(resumed.push_attempted, 1);
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn foreground_replay_applies_a_changed_subscription_before_retrying_a_rebase() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = documents_crdt_store("remote-rebase-yield.db");
        let first = Value::try_from(serde_json::json!({
            "members": [{ "table": "documents", "rowId": "srv1" }],
            "changes": [{
                "op": "put",
                "table": "documents",
                "rowId": "srv1",
                "plainHash": "plain:first",
                "fields": { "title": "first" },
            }],
            "crdt": [],
        }))
        .unwrap();
        {
            let mut state = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.query_results.push_back(first);
            state.state_version = Some(StateVersion::initial());
        }
        store
            .remote_push_envelope_write("edit", 1, &replay_envelope_json("edit", 1), 1)
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        driver
            .scope_write(RemoteScope {
                subscriptions: vec![RemoteSubscription {
                    pull_fn: "documents:read".to_owned(),
                    pull_args: serde_json::json!({}),
                    result_cache_key: None,
                    cursor: None,
                }],
            })
            .unwrap();
        let tables = driver.schema_table_names().unwrap();
        driver
            .ensure_live_subscription(&tables, false)
            .await
            .unwrap();
        driver
            .drive_remote_write(WriteAdmission::Next)
            .await
            .unwrap();

        let initial = driver.doc_push().await.unwrap();
        assert_eq!(initial.tick.push_attempted, 1);

        let second = Value::try_from(serde_json::json!({
            "members": [{ "table": "documents", "rowId": "srv1" }],
            "changes": [{
                "op": "put",
                "table": "documents",
                "rowId": "srv1",
                "plainHash": "plain:second",
                "fields": { "title": "authoritative" },
            }],
            "crdt": [],
        }))
        .unwrap();
        let (request_id, query_id, start_version) = {
            let state = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let request_id = state
                .sent
                .iter()
                .find_map(|message| match message {
                    ClientMessage::Mutation { request_id, .. } => Some(*request_id),
                    _ => None,
                })
                .expect("the first replay emitted a mutation");
            let query_id = state
                .sent
                .iter()
                .find_map(|message| match message {
                    ClientMessage::ModifyQuerySet { modifications, .. } => modifications
                        .iter()
                        .find_map(|modification| match modification {
                            QuerySetModification::Add(query) => Some(query.query_id),
                            QuerySetModification::Remove { .. } => None,
                        }),
                    _ => None,
                })
                .expect("the scope emitted a live query");
            (
                request_id,
                query_id,
                state
                    .state_version
                    .expect("the initial query transition has a version"),
            )
        };
        let end_version = StateVersion {
            ts: start_version
                .ts
                .succ()
                .expect("the test timestamp should advance"),
            ..start_version
        };
        {
            let mut state = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.events.extend([
                TransportEvent::ServerMessage(ServerMessage::MutationResponse {
                    request_id,
                    result: rebase_push_result("edit").into(),
                    ts: Some(end_version.ts),
                    log_lines: LogLinesMessage(Vec::new()),
                }),
                TransportEvent::ServerMessage(ServerMessage::Transition {
                    start_version,
                    end_version,
                    modifications: vec![StateModification::QueryUpdated {
                        query_id,
                        value: second,
                        log_lines: LogLinesMessage(Vec::new()),
                        journal: None,
                    }],
                    client_clock_skew: None,
                    server_ts: None,
                }),
            ]);
            state.state_version = Some(end_version);
        }

        driver
            .receive_once_with_timeout(Duration::ZERO)
            .await
            .unwrap();
        assert!(
            !driver.replay_lane.is_waiting_for_remote_write(),
            "Convex settles the mutation only after the covering transition"
        );
        driver
            .receive_once_with_timeout(Duration::ZERO)
            .await
            .unwrap();
        assert!(driver.replay_lane.is_waiting_for_remote_write());
        assert!(
            driver.remote_write_pending.is_empty(),
            "the actor yield happens after ingress but before the changed result is queued"
        );

        let pushed = driver.doc_push().await.unwrap();

        assert_eq!(pushed.tick.push_attempted, 1);
        assert!(!driver.replay_lane.is_waiting_for_remote_write());
        assert_eq!(driver.inflight_remote_push.len(), 1);
        let page = store
            .doc_page_read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap();
        assert_eq!(
            storage::testkit::parse_docs(&page)[0]["title"],
            "authoritative",
            "the changed subscription is durably projected before replay resumes"
        );
        assert_eq!(
            trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .sent
                .iter()
                .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
                .count(),
            2
        );
    }

    #[test]
    fn replay_lane_does_not_settle_a_later_response_before_the_durable_front() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let store = test_store("remote-replay-reverse-response.db");
        store
            .remote_push_envelope_write("first", 1, &replay_envelope_json("first", 1), 1)
            .unwrap();
        store
            .remote_push_envelope_write("second", 2, &replay_envelope_json("second", 2), 2)
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        let first = crate::push::decode_envelope(&replay_envelope_json("first", 1)).unwrap();
        let second = crate::push::decode_envelope(&replay_envelope_json("second", 2)).unwrap();
        let (first_send, first_result) = oneshot::channel();
        let (second_send, second_result) = oneshot::channel();
        driver.inflight_remote_push.extend([
            InflightRemotePush {
                kind: InflightRemotePushKind::Mutation {
                    acknowledgements: Vec::new(),
                    envelope: Box::new(first),
                },
                result: first_result,
            },
            InflightRemotePush {
                kind: InflightRemotePushKind::Mutation {
                    acknowledgements: Vec::new(),
                    envelope: Box::new(second),
                },
                result: second_result,
            },
        ]);

        second_send.send(applied_push_result("second")).unwrap();
        let tick = driver.remote_settlement_write().unwrap();

        assert!(!tick.has_observable_progress());
        assert_eq!(driver.inflight_remote_push.len(), 2);
        let queued = store.remote_push_envelope_read(2).unwrap();
        assert_eq!(queued.len(), 2);
        assert_eq!(
            crate::push::decode_envelope(&queued[0])
                .unwrap()
                .mutation_id,
            "first"
        );
        first_send.send(applied_push_result("first")).unwrap();

        let settled = driver.remote_settlement_write().unwrap();
        assert_eq!(
            settled
                .settlements
                .iter()
                .map(crate::tick::RemoteMutationSettlement::mutation_id)
                .collect::<Vec<_>>(),
            ["first", "second"],
            "the front-only durable drain preserves settlement order",
        );
    }

    #[test]
    fn terminal_settlement_is_emitted_only_after_its_durable_write_commits() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let store = test_store("remote-terminal-settlement-rollback.db");
        store
            .remote_push_envelope_write("applied", 1, &replay_envelope_json("applied", 1), 1)
            .unwrap();
        let envelope = crate::push::decode_envelope(&replay_envelope_json("applied", 1)).unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            TraceTransport { trace },
            SystemRemoteClock::default(),
        );

        storage::testkit::fail_next_commit();
        assert!(matches!(
            driver.complete_remote_push(
                &envelope,
                &applied_push_result("applied"),
                RemoteTick::default()
            ),
            Err(RemoteError::Storage(_))
        ));
        assert_eq!(
            store.remote_push_envelope_read(1).unwrap().len(),
            1,
            "a rollback retains the envelope and emits no tick settlement",
        );

        let (tick, outcome) = driver
            .complete_remote_push(
                &envelope,
                &applied_push_result("applied"),
                RemoteTick::default(),
            )
            .unwrap();
        assert_eq!(outcome, PushOutcome::Applied);
        assert_eq!(tick.settlements.len(), 1);
        let settlement = &tick.settlements[0];
        assert_eq!(settlement.mutation_id(), "applied");
        assert_eq!(settlement.function(), "documents:write");
        assert_eq!(settlement.outcome().as_str(), "applied");
        assert_eq!(settlement.outcome().code(), None);
        assert!(settlement.retained_revisions().is_empty());
    }

    #[test]
    fn rejected_settlement_keeps_only_its_closed_code() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let store = test_store("remote-terminal-settlement-rejected.db");
        store
            .remote_push_envelope_write("rejected", 1, &replay_envelope_json("rejected", 1), 1)
            .unwrap();
        let envelope = crate::push::decode_envelope(&replay_envelope_json("rejected", 1)).unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            store,
            TraceTransport { trace },
            SystemRemoteClock::default(),
        );

        let (tick, outcome) = driver
            .complete_remote_push(
                &envelope,
                &rejected_push_result("rejected", "EMBEDDED_DIVERGENCE"),
                RemoteTick::default(),
            )
            .unwrap();
        assert_eq!(outcome, PushOutcome::Rejected);
        assert_eq!(tick.settlements.len(), 1);
        let settlement = &tick.settlements[0];
        assert_eq!(settlement.mutation_id(), "rejected");
        assert_eq!(settlement.function(), "documents:write");
        assert_eq!(settlement.outcome().as_str(), "rejected");
        assert_eq!(settlement.outcome().code(), Some("EMBEDDED_DIVERGENCE"));
        assert!(settlement.retained_revisions().is_empty());
    }

    #[tokio::test]
    async fn changed_durable_prefix_drains_then_replays_without_deleting_local_work() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-live-prefix-change.db");
        store
            .remote_push_envelope_write("first", 1, &replay_envelope_json("first", 1), 1)
            .unwrap();
        store
            .remote_push_envelope_write("second", 2, &replay_envelope_json("second", 2), 2)
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        // `second` models the window sent before a same-sequence insertion changed the
        // durable prefix to `first, second`.
        let second = crate::push::decode_envelope(&replay_envelope_json("second", 2)).unwrap();
        let (second_send, second_result) = oneshot::channel();
        driver.inflight_remote_push.push_back(InflightRemotePush {
            kind: InflightRemotePushKind::Mutation {
                acknowledgements: Vec::new(),
                envelope: Box::new(second),
            },
            result: second_result,
        });

        let changed = driver.dispatch_ready_remote_pushes().await.unwrap();
        assert_eq!(changed.push_attempted, 0);
        assert!(driver.replay_lane.is_discarding());
        assert_eq!(store.remote_push_envelope_read(10).unwrap().len(), 2);

        second_send.send(applied_push_result("second")).unwrap();
        let discarded = driver.remote_settlement_write().unwrap();
        assert!(!discarded.has_observable_progress());
        assert!(!driver.replay_lane.is_discarding());
        assert!(driver.inflight_remote_push.is_empty());
        assert_eq!(store.remote_push_envelope_read(10).unwrap().len(), 2);

        let replayed = driver.dispatch_ready_remote_pushes().await.unwrap();
        assert_eq!(replayed.push_attempted, 2);
        assert_eq!(driver.inflight_remote_push.len(), 2);
        let replay_ids = driver
            .inflight_remote_push
            .iter()
            .map(|inflight| match &inflight.kind {
                InflightRemotePushKind::Mutation { envelope, .. } => envelope.replay_id.as_str(),
            })
            .collect::<Vec<_>>();
        assert_eq!(replay_ids, ["first", "second"]);
    }

    #[tokio::test]
    async fn changed_durable_prefix_counts_a_closed_suffix_as_drained() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-live-prefix-closed.db");
        store
            .remote_push_envelope_write("first", 1, &replay_envelope_json("first", 1), 1)
            .unwrap();
        store
            .remote_push_envelope_write("second", 2, &replay_envelope_json("second", 2), 2)
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        let second = crate::push::decode_envelope(&replay_envelope_json("second", 2)).unwrap();
        let (second_send, second_result) = oneshot::channel::<FunctionResult>();
        driver.inflight_remote_push.push_back(InflightRemotePush {
            kind: InflightRemotePushKind::Mutation {
                acknowledgements: Vec::new(),
                envelope: Box::new(second),
            },
            result: second_result,
        });

        driver.dispatch_ready_remote_pushes().await.unwrap();
        assert!(driver.replay_lane.is_discarding());

        drop(second_send);
        let drained = driver.remote_settlement_write().unwrap();
        assert_eq!(drained, RemoteTick::default());
        assert!(!driver.replay_lane.is_discarding());
        assert!(driver.inflight_remote_push.is_empty());
        assert_eq!(store.remote_push_envelope_read(10).unwrap().len(), 2);

        let replayed = driver.dispatch_ready_remote_pushes().await.unwrap();
        assert_eq!(replayed.push_attempted, 2);
        assert_eq!(driver.inflight_remote_push.len(), 2);
    }

    #[tokio::test]
    async fn pull_command_rescans_durable_pushes_after_an_idle_turn() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-pull-rescans-pushes.db");
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        driver.dispatch_ready_remote_pushes().await.unwrap();
        assert!(store.remote_push_envelope_read(1).unwrap().is_empty());

        store
            .remote_push_envelope_write("after-idle", 1, &replay_envelope_json("after-idle", 1), 1)
            .unwrap();

        let (_commands, receiver) = mpsc::channel(1);
        let (response, completed) = oneshot::channel();
        driver
            .run_command(RemoteCommand::PullOnce { response }, &receiver)
            .await
            .unwrap();
        let tick = completed.await.unwrap().unwrap();

        assert_eq!(tick.push_attempted, 1);
        assert_eq!(driver.inflight_remote_push.len(), 1);
        assert_eq!(
            trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .sent
                .iter()
                .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn a_ready_pull_rescans_durable_pushes_without_a_foreground_push() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-ready-pull-rescans-pushes.db");
        store
            .remote_push_envelope_write(
                "ready-rescan",
                1,
                &replay_envelope_json("ready-rescan", 1),
                1,
            )
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        let tick = driver
            .pull_ready_interruptible(true, || false)
            .await
            .unwrap();

        assert_eq!(tick.push_attempted, 1);
        assert_eq!(driver.inflight_remote_push.len(), 1);
        assert_eq!(
            trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .sent
                .iter()
                .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
                .count(),
            1
        );
    }

    #[test]
    fn queued_remote_write_coalesces_to_the_newest_subscription_result() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-write-coalesce.db"),
            transport,
            SystemRemoteClock::default(),
        );
        driver.remote_write_active = Some(ActiveRemoteWrite {
            future: Box::pin(future::pending()),
            pending: PendingRemoteWrite {
                pull_changes: 0,
                result: Some(FunctionResult::Value(Value::String("active".to_owned()))),
                subscription: "watch".to_owned(),
                write: empty_remote_write("watch"),
            },
        });
        for value in ["older", "newest"] {
            driver.stage_remote_write(PendingRemoteWrite {
                pull_changes: 0,
                result: Some(FunctionResult::Value(Value::String(value.to_owned()))),
                subscription: "watch".to_owned(),
                write: empty_remote_write("watch"),
            });
        }

        assert_eq!(
            driver.remote_write_order,
            VecDeque::from(["watch".to_owned()])
        );
        assert_eq!(
            driver
                .remote_write_pending
                .get("watch")
                .and_then(|pending| pending.result.as_ref()),
            Some(&FunctionResult::Value(Value::String("newest".to_owned())))
        );
    }

    #[test]
    fn changed_page_batch_is_staged_before_remote_write_starts() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-write-batch.db"),
            transport,
            SystemRemoteClock::default(),
        );
        for subscription in ["first", "second"] {
            driver.stage_remote_write(PendingRemoteWrite {
                pull_changes: 0,
                result: Some(FunctionResult::Value(Value::String(
                    subscription.to_owned(),
                ))),
                subscription: subscription.to_owned(),
                write: empty_remote_write(subscription),
            });
        }

        assert!(driver.remote_write_active.is_none());
        assert_eq!(
            driver.remote_write_order,
            VecDeque::from(["first".to_owned(), "second".to_owned()])
        );

        driver.start_next_remote_write(WriteAdmission::Next);
        assert_eq!(
            driver
                .remote_write_active
                .as_ref()
                .map(|active| active.pending.subscription.as_str()),
            Some("first")
        );
        assert!(driver.remote_write_pending.contains_key("second"));
    }

    /// The driver only ever invalidates a `Ready` window, only ever discards under a wait through
    /// the rebase settlement, and only ever releases a wait it armed. Those arms are unreachable
    /// from the driver, so the closed match is the only thing that states what they mean.
    #[test]
    fn a_lane_that_already_forbids_more_absorbs_a_weaker_request() {
        for lane in [
            ReplayLane::Discarding,
            ReplayLane::RebaseWait,
            ReplayLane::RebaseWaitDiscarding,
        ] {
            assert_eq!(lane.invalidate_window(), lane);
        }
        assert_eq!(
            ReplayLane::Invalidated.discard_window(),
            ReplayLane::Discarding
        );
        assert_eq!(
            ReplayLane::Discarding.wait_for_remote_write(),
            ReplayLane::RebaseWaitDiscarding
        );
        for lane in [ReplayLane::Invalidated, ReplayLane::Discarding] {
            assert_eq!(
                lane.release_remote_write_wait(),
                lane,
                "releasing a wait that was never armed leaves the window disposition alone"
            );
        }
    }

    #[tokio::test]
    async fn rebase_barrier_clears_only_after_a_page_write_completes() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-rebase-write-barrier.db"),
            transport,
            SystemRemoteClock::default(),
        );
        driver.replay_lane = ReplayLane::RebaseWait;
        driver.stage_remote_write(PendingRemoteWrite {
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::Null)),
            subscription: "watch".to_owned(),
            write: empty_remote_write("watch"),
        });

        driver.start_next_remote_write(WriteAdmission::Next);
        assert!(driver.remote_write_active.is_some());
        assert!(
            driver.replay_lane.is_waiting_for_remote_write(),
            "starting storage work is not proof that the authoritative page committed"
        );

        driver
            .drive_remote_write(WriteAdmission::Next)
            .await
            .unwrap();
        assert!(driver.remote_write_active.is_none());
        assert!(
            !driver.replay_lane.is_waiting_for_remote_write(),
            "a successfully committed page write releases the retained replay"
        );
    }

    #[tokio::test]
    async fn a_rebase_wait_with_no_ingress_releases_instead_of_blocking_the_push_lane() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-rebase-wait-releases.db");
        store
            .remote_push_envelope_write("edit", 1, &replay_envelope_json("edit", 1), 1)
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        let staged = crate::push::decode_envelope(&replay_envelope_json("edit", 1)).unwrap();
        let (edit_send, edit_result) = oneshot::channel();
        driver.inflight_remote_push.push_back(InflightRemotePush {
            kind: InflightRemotePushKind::Mutation {
                acknowledgements: Vec::new(),
                envelope: Box::new(staged),
            },
            result: edit_result,
        });
        edit_send.send(rebase_push_result("edit")).unwrap();
        assert_eq!(driver.remote_settlement_write().unwrap().push_rebases, 1);
        assert!(driver.replay_lane.is_waiting_for_remote_write());
        assert!(
            driver.remote_write_pending.is_empty() && driver.remote_write_active.is_none(),
            "hosted state stopped moving, so no page write is or can be queued"
        );

        let pushed = driver.doc_push().await.unwrap();

        assert!(
            !driver.replay_lane.is_waiting_for_remote_write(),
            "an unsatisfiable rebase wait releases instead of pinning the push lane"
        );
        assert_eq!(pushed.tick.push_attempted, 1);
        assert_eq!(sent_mutation_frames(&trace), 1);
        assert_eq!(driver.inflight_remote_push.len(), 1);
    }

    #[tokio::test]
    async fn a_second_rebase_of_the_same_envelope_retires_it_instead_of_waiting_again() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let store = test_store("remote-rebase-second-verdict.db");
        store
            .remote_push_envelope_write("edit", 1, &replay_envelope_json("edit", 1), 1)
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        for attempt in 0..2 {
            let staged = crate::push::decode_envelope(&replay_envelope_json("edit", 1)).unwrap();
            let (send, result) = oneshot::channel();
            driver.inflight_remote_push.push_back(InflightRemotePush {
                kind: InflightRemotePushKind::Mutation {
                    acknowledgements: Vec::new(),
                    envelope: Box::new(staged),
                },
                result,
            });
            send.send(rebase_push_result("edit")).unwrap();
            let tick = driver.remote_settlement_write().unwrap();
            assert_eq!(tick.push_rebases, 1);
            if attempt == 0 {
                assert!(
                    tick.settlements.is_empty(),
                    "the first rebase is not terminal"
                );
                assert!(driver.replay_lane.is_waiting_for_remote_write());
                driver.release_unsatisfiable_rebase_wait();
            } else {
                assert_eq!(tick.push_failed, 1);
                assert_eq!(tick.settlements.len(), 1);
                assert_eq!(tick.settlements[0].mutation_id(), "edit");
                assert_eq!(tick.settlements[0].outcome().as_str(), "rejected");
                // This rejection shares `EMBEDDED_REJECTED` with a thrown hosted failure, so the
                // cause is the only thing that tells the two apart on the device.
                let cause = tick.settlements[0]
                    .cause()
                    .expect("a rebase retirement states why it stopped retrying");
                assert_eq!(cause.code(), None);
                assert!(cause.message().contains("rebased twice"));
                assert_eq!(tick.push_error.as_deref(), Some(cause.message()));
                assert!(
                    !driver.replay_lane.is_waiting_for_remote_write(),
                    "a repeat rebase never arms the wait again"
                );
            }
        }

        assert!(
            store.remote_push_envelope_read(10).unwrap().is_empty(),
            "the unrepairable envelope leaves the durable queue instead of staying pinned"
        );
    }

    #[test]
    fn retained_replay_pauses_the_remote_write_lane() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-write-replay.db"),
            transport,
            SystemRemoteClock::default(),
        );
        let (_result_sender, result) = oneshot::channel();
        let envelope = crate::push::decode_envelope(&replay_envelope_json("inflight", 1)).unwrap();
        driver.inflight_remote_push.push_back(InflightRemotePush {
            kind: InflightRemotePushKind::Mutation {
                acknowledgements: Vec::new(),
                envelope: Box::new(envelope),
            },
            result,
        });
        driver.stage_remote_write(PendingRemoteWrite {
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::Null)),
            subscription: "watch".to_owned(),
            write: empty_remote_write("watch"),
        });
        driver.start_next_remote_write(WriteAdmission::Next);

        assert!(driver.remote_write_active.is_none());
        assert!(driver.remote_write_pending.contains_key("watch"));
    }

    #[tokio::test]
    async fn foreground_replay_finishes_only_the_active_remote_write() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-write-priority.db"),
            transport,
            SystemRemoteClock::default(),
        );
        driver.remote_write_active = Some(ActiveRemoteWrite {
            future: Box::pin(future::ready(Ok(empty_pull_result()))),
            pending: PendingRemoteWrite {
                pull_changes: 0,
                result: Some(FunctionResult::Value(Value::Null)),
                subscription: "active".to_owned(),
                write: empty_remote_write("active"),
            },
        });
        driver.stage_remote_write(PendingRemoteWrite {
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::Null)),
            subscription: "queued".to_owned(),
            write: empty_remote_write("queued"),
        });

        driver
            .finish_active_remote_write_before_replay()
            .await
            .unwrap();

        assert!(driver.remote_write_active.is_none());
        assert!(driver.remote_write_pending.contains_key("queued"));
    }

    #[tokio::test]
    async fn native_actor_accepts_scope_and_close_while_a_remote_write_is_active() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-write-command.db"),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let remote_write_release = Arc::new(Notify::new());
        let release = Arc::clone(&remote_write_release);
        driver.remote_write_active = Some(ActiveRemoteWrite {
            future: Box::pin(async move {
                release.notified().await;
                Ok(empty_pull_result())
            }),
            pending: PendingRemoteWrite {
                pull_changes: 0,
                result: Some(FunctionResult::Value(Value::Null)),
                subscription: "active".to_owned(),
                write: empty_remote_write("active"),
            },
        });

        let (commands, receiver) = mpsc::channel(2);
        let task = tokio::spawn(driver.run_with_observer(receiver, |_| {}));
        let (response, completed) = oneshot::channel();
        commands
            .send(RemoteCommand::ScopeWrite {
                scope: RemoteScope::default(),
                response,
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_millis(100), completed)
            .await
            .expect("scope update was hidden by active remote-write work")
            .unwrap()
            .unwrap();
        let (response, closed) = oneshot::channel();
        commands
            .send(RemoteCommand::Close { response })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_millis(100), closed)
            .await
            .expect("close was hidden by active remote-write work")
            .unwrap()
            .unwrap();
        task.await.unwrap().unwrap();
        remote_write_release.notify_one();
    }

    #[tokio::test]
    async fn failed_reconnect_keeps_the_actor_alive_until_transport_recovers() {
        let trace = Arc::new(Mutex::new(TransportTrace {
            connect_failures: 1,
            events: VecDeque::from([TransportEvent::Closed("offline".to_owned())]),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-reconnect-retry.db"),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        let observed = Arc::new(Mutex::new(Vec::new()));
        let observed_ticks = Arc::clone(&observed);
        let (commands, receiver) = mpsc::channel(2);
        let task = tokio::spawn(driver.run_with_observer(receiver, move |tick| {
            observed_ticks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(tick);
        }));

        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                if observed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .iter()
                    .any(|tick| tick.reconnected)
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("actor did not recover after a transient reconnect failure");

        let (response, closed) = oneshot::channel();
        commands
            .send(RemoteCommand::Close { response })
            .await
            .unwrap();
        closed.await.unwrap().unwrap();
        task.await.unwrap().unwrap();
        let observed = observed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(observed.iter().any(|tick| tick.connected == Some(false)));
        assert!(observed.iter().any(|tick| tick.connected == Some(true)));
        assert_eq!(
            trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .connects,
            2
        );
    }

    #[tokio::test]
    async fn native_actor_waits_for_socket_without_a_pull_command() {
        let path =
            std::env::temp_dir().join(format!("embedded-remote-{}.db", uuid::Uuid::new_v4()));
        let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap()).unwrap());
        let waited = Arc::new(Notify::new());
        let transport = WaitingTransport {
            waited: Arc::clone(&waited),
        };
        let config = RemoteConfig::new("https://example.convex.cloud".parse().unwrap());
        let mut driver =
            RemoteDriver::open_with_store(config, store, transport, SystemRemoteClock::default());
        driver.connected = true;

        let (commands, receiver) = mpsc::channel(1);
        let task = tokio::spawn(driver.run_with_observer(receiver, |_| {}));
        tokio::time::timeout(Duration::from_secs(1), waited.notified())
            .await
            .expect("native actor did not wait for socket ingress");

        let (response, completed) = oneshot::channel();
        commands
            .send(RemoteCommand::Close { response })
            .await
            .expect("native actor dropped its command receiver");
        completed
            .await
            .expect("native actor dropped the close response")
            .expect("native actor failed to close");
        task.await
            .expect("native actor task panicked")
            .expect("native actor exited with an error");
        for suffix in ["", "-wal", "-shm"] {
            std::fs::remove_file(path.with_file_name(format!(
                "{}{}",
                path.file_name().unwrap().to_string_lossy(),
                suffix
            )))
            .ok();
        }
    }

    #[tokio::test]
    async fn deferred_foreground_doc_push_runs_before_the_next_queued_remote_write() {
        let trace = Arc::new(Mutex::new(TransportTrace {
            auto_respond_to_mutations: true,
            mutation_settlements: VecDeque::from([applied_push_result("foreground")]),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-foreground-priority.db");
        store
            .remote_push_envelope_write("foreground", 1, &replay_envelope_json("foreground", 1), 1)
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            store,
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let actor_trace = Arc::clone(&driver.actor_trace);

        let remote_write_release = Arc::new(Notify::new());
        let release = Arc::clone(&remote_write_release);
        driver.remote_write_active = Some(ActiveRemoteWrite {
            future: Box::pin(async move {
                release.notified().await;
                Ok(empty_pull_result())
            }),
            pending: PendingRemoteWrite {
                pull_changes: 0,
                result: Some(FunctionResult::Value(Value::Null)),
                subscription: "active".to_owned(),
                write: empty_remote_write("active"),
            },
        });
        driver.stage_remote_write(PendingRemoteWrite {
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::Null)),
            subscription: "queued".to_owned(),
            write: empty_remote_write("queued"),
        });

        let (commands, receiver) = mpsc::channel(2);
        let task = tokio::spawn(driver.run_with_observer(receiver, |_| {}));

        let (doc_response, doc_completed) = oneshot::channel();
        commands
            .send(RemoteCommand::DocPush {
                response: doc_response,
            })
            .await
            .unwrap();
        let (scope_response, scope_acked) = oneshot::channel();
        commands
            .send(RemoteCommand::ScopeWrite {
                scope: RemoteScope::default(),
                response: scope_response,
            })
            .await
            .unwrap();
        scope_acked.await.unwrap().unwrap();

        remote_write_release.notify_one();

        wait_for_actor_trace(
            &actor_trace,
            &[
                "remote_write",
                "mutation_response",
                "transition",
                "settlement",
                "remote_write",
            ],
            "the deferred foreground DocPush did not settle before the next queued remote write",
        )
        .await;

        doc_completed.await.unwrap().unwrap();
        assert_eq!(sent_mutation_frames(&trace), 1);

        let (response, closed) = oneshot::channel();
        commands
            .send(RemoteCommand::Close { response })
            .await
            .unwrap();
        closed.await.unwrap().unwrap();
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn the_actor_re_enters_owed_pull_work_without_socket_ingress() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-self-drive.db"),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let actor_trace = Arc::clone(&driver.actor_trace);
        for subscription in ["first", "second"] {
            driver.stage_remote_write(PendingRemoteWrite {
                pull_changes: 0,
                result: Some(FunctionResult::Value(Value::Null)),
                subscription: subscription.to_owned(),
                write: empty_remote_write(subscription),
            });
        }

        let (commands, receiver) = mpsc::channel(1);
        let task = tokio::spawn(driver.run_with_observer(receiver, |_| {}));

        // The transport has no queued event, so `receive_wait` pends forever: nothing but the
        // driver's own owed work can produce either of these steps.
        wait_for_actor_trace(
            &actor_trace,
            &["remote_write", "remote_write"],
            "the actor did not re-enter its owed pull work without socket ingress",
        )
        .await;

        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(
            actor_trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_slice(),
            &["remote_write", "remote_write"],
            "the actor kept self-driving after its owed pull work was drained"
        );

        let (response, closed) = oneshot::channel();
        commands
            .send(RemoteCommand::Close { response })
            .await
            .unwrap();
        closed.await.unwrap().unwrap();
        task.await.unwrap().unwrap();
    }

    /// A host wait is issued when `receive_wait` builds its future: the frame leaves the queue
    /// there, so an actor that abandons that future in favour of a command has silently eaten it.
    /// The storm keeps a command ready at every turn, so every turn is a race the frame must win.
    #[tokio::test]
    async fn every_issued_transport_wait_is_consumed_by_the_turn_that_issued_it() {
        const FRAMES: usize = 16;

        let trace = Arc::new(Mutex::new(TransportTrace {
            events: (0..FRAMES)
                .map(|_| TransportEvent::ServerMessage(ServerMessage::Ping))
                .collect(),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-cancel-safety.db"),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let actor_trace = Arc::clone(&driver.actor_trace);

        let (commands, receiver) = mpsc::channel(FRAMES + 1);
        let mut acknowledgements = Vec::new();
        for _ in 0..FRAMES {
            let (response, acked) = oneshot::channel();
            acknowledgements.push(acked);
            commands
                .send(RemoteCommand::ScopeWrite {
                    scope: RemoteScope::default(),
                    response,
                })
                .await
                .unwrap();
        }
        let (response, closed) = oneshot::channel();
        commands
            .send(RemoteCommand::Close { response })
            .await
            .unwrap();

        let task = tokio::spawn(driver.run_with_observer(receiver, |_| {}));
        closed.await.unwrap().unwrap();
        task.await.unwrap().unwrap();

        let delivered = actor_trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|step| **step == "ingress")
            .count();
        let issued = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .waits_issued;
        assert_eq!(
            delivered,
            FRAMES,
            "{issued} host waits issued, {delivered} reached `receive_event`, \
             {} dropped with a frame in hand",
            FRAMES - delivered
        );
    }

    /// The same property over the ingress channel the browser transport owns.
    ///
    /// Owed pull work is polled ahead of ingress, so a write that is already complete when the
    /// turn begins takes the turn and abandons the wait that turn just issued. Every frame is on
    /// the channel before any of that starts, and the command storm keeps a command ready behind
    /// them, so a poll abandoned by either winner has to lose nothing.
    #[tokio::test]
    async fn every_host_frame_survives_the_turns_that_abandon_their_wait() {
        const FRAMES: usize = 16;

        let (host, signals) = host_ingress(FRAMES, 1 << 20);
        for _ in 0..FRAMES {
            assert!(
                host.frame(r#"{"type":"Ping"}"#.to_owned()),
                "the ingress channel refused a frame it had budget for"
            );
        }
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store("remote-ingress-cancel-safety.db"),
            IngressTransport { signals },
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let actor_trace = Arc::clone(&driver.actor_trace);

        for index in 0..FRAMES {
            let subscription = format!("owed-{index}");
            driver.stage_remote_write(PendingRemoteWrite {
                pull_changes: 0,
                result: Some(FunctionResult::Value(Value::Null)),
                subscription: subscription.clone(),
                write: empty_remote_write(&subscription),
            });
            driver.start_next_remote_write(WriteAdmission::Next);
            // The browser store answers a write inline on the worker thread, so by the time the
            // turn that races ingress begins, the write it is racing is already complete.
            driver
                .remote_write_active
                .as_mut()
                .expect("the staged write is active")
                .future = Box::pin(future::ready(Ok(empty_pull_result())));
            driver
                .drive_remote_write(WriteAdmission::Next)
                .await
                .unwrap();
        }

        let (commands, receiver) = mpsc::channel(FRAMES + 1);
        let mut acknowledgements = Vec::new();
        for _ in 0..FRAMES {
            let (response, acked) = oneshot::channel();
            acknowledgements.push(acked);
            commands
                .send(RemoteCommand::ScopeWrite {
                    scope: RemoteScope::default(),
                    response,
                })
                .await
                .unwrap();
        }
        let (response, closed) = oneshot::channel();
        commands
            .send(RemoteCommand::Close { response })
            .await
            .unwrap();

        let task = tokio::spawn(driver.run_with_observer(receiver, |_| {}));
        closed.await.unwrap().unwrap();
        task.await.unwrap().unwrap();

        let delivered = actor_trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|step| **step == "ingress")
            .count();
        assert_eq!(
            delivered,
            FRAMES,
            "{delivered} of {FRAMES} host frames reached `receive_event`, \
             {} were dropped by a turn that abandoned its wait",
            FRAMES - delivered
        );
    }

    #[test]
    fn crdt_rebase_retains_the_durable_envelope_without_early_acceptance() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let store = test_store("remote-crdt-rebase.db");
        store
            .remote_push_envelope_write("edit", 1, &replay_envelope_json("edit", 1), 1)
            .unwrap();
        store
            .remote_push_envelope_write("suffix", 2, &replay_envelope_json("suffix", 2), 2)
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );

        let edit = crate::push::decode_envelope(&replay_envelope_json("edit", 1)).unwrap();
        let suffix = crate::push::decode_envelope(&replay_envelope_json("suffix", 2)).unwrap();
        let (edit_send, edit_result) = oneshot::channel();
        let (suffix_send, suffix_result) = oneshot::channel();
        driver.inflight_remote_push.extend([
            InflightRemotePush {
                kind: InflightRemotePushKind::Mutation {
                    acknowledgements: Vec::new(),
                    envelope: Box::new(edit),
                },
                result: edit_result,
            },
            InflightRemotePush {
                kind: InflightRemotePushKind::Mutation {
                    acknowledgements: Vec::new(),
                    envelope: Box::new(suffix),
                },
                result: suffix_result,
            },
        ]);

        edit_send.send(rebase_push_result("edit")).unwrap();
        let tick = driver.remote_settlement_write().unwrap();

        assert_eq!(tick.push_rebases, 1);
        assert_eq!(tick.push_accepted, 0);
        assert_eq!(tick.pushed, 0);
        assert!(tick.settlements.is_empty(), "rebase is not terminal");

        assert_eq!(driver.inflight_remote_push.len(), 1);
        assert!(driver.replay_lane.is_discarding());
        assert!(driver.replay_lane.is_waiting_for_remote_write());

        suffix_send.send(rebase_push_result("suffix")).unwrap();
        let drained = driver.remote_settlement_write().unwrap();
        assert_eq!(drained, RemoteTick::default());
        assert!(driver.inflight_remote_push.is_empty());
        assert!(!driver.replay_lane.is_discarding());

        let durable = store.remote_push_envelope_read(10).unwrap();
        assert_eq!(durable.len(), 2);
        let front = crate::push::decode_envelope(&durable[0]).unwrap();
        assert_eq!(front.mutation_id, "edit");
        assert_eq!(front.commit_seq, 1);
    }

    #[tokio::test]
    async fn conflict_drains_the_invalidated_inflight_window_before_dispatching_again() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-conflict-invalidates-window.db");
        store
            .remote_push_envelope_write("first", 1, &replay_envelope_json("first", 1), 1)
            .unwrap();
        store
            .remote_push_envelope_write("suffix", 2, &replay_envelope_json("suffix", 2), 2)
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        let first = crate::push::decode_envelope(&replay_envelope_json("first", 1)).unwrap();
        // This suffix models the already-sent CRDT request whose speculative base depended on
        // the front mutation. Its durable form remains authoritative and is intentionally not
        // rewritten while the original response is still in flight.
        let suffix = crate::push::decode_envelope(&crdt_envelope_json("suffix", 2, 1)).unwrap();
        let (first_send, first_result) = oneshot::channel();
        let (suffix_send, suffix_result) = oneshot::channel();
        driver.inflight_remote_push.extend([
            InflightRemotePush {
                kind: InflightRemotePushKind::Mutation {
                    acknowledgements: Vec::new(),
                    envelope: Box::new(first),
                },
                result: first_result,
            },
            InflightRemotePush {
                kind: InflightRemotePushKind::Mutation {
                    acknowledgements: Vec::new(),
                    envelope: Box::new(suffix),
                },
                result: suffix_result,
            },
        ]);

        first_send.send(conflict_push_result("first")).unwrap();
        let conflict = driver.remote_settlement_write().unwrap();

        assert_eq!(conflict.push_conflicts, 1);
        assert_eq!(conflict.settlements.len(), 1);
        let settlement = &conflict.settlements[0];
        assert_eq!(settlement.mutation_id(), "first");
        assert_eq!(settlement.function(), "documents:write");
        assert_eq!(settlement.outcome().as_str(), "conflict");
        assert_eq!(settlement.outcome().code(), Some("EMBEDDED_CONFLICT"));
        assert!(settlement.retained_revisions().is_empty());
        assert!(driver.replay_lane.is_invalidated());
        assert_eq!(driver.inflight_remote_push.len(), 1);
        assert_eq!(store.remote_push_envelope_read(10).unwrap().len(), 1);

        let dispatched = driver.dispatch_ready_remote_pushes().await.unwrap();
        assert_eq!(dispatched.push_attempted, 0);
        assert_eq!(driver.inflight_remote_push.len(), 1);
        assert_eq!(sent_mutation_frames(&trace), 0);

        suffix_send.send(rebase_push_result("suffix")).unwrap();
        let rebase = driver.remote_settlement_write().unwrap();
        assert_eq!(rebase.push_rebases, 1);
        assert!(rebase.settlements.is_empty(), "rebase is not terminal");
        assert!(driver.replay_lane.is_waiting_for_remote_write());
        assert!(!driver.replay_lane.is_invalidated());
        assert!(driver.inflight_remote_push.is_empty());
        assert_eq!(store.remote_push_envelope_read(10).unwrap().len(), 1);
    }

    #[test]
    fn terminal_function_error_retires_its_envelope_and_drains_an_independent_suffix() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let store = test_store("remote-terminal-function-error.db");
        store
            .remote_push_envelope_write("missing", 1, &replay_envelope_json("missing", 1), 1)
            .unwrap();
        store
            .remote_push_envelope_write(
                "independent",
                2,
                &replay_envelope_json("independent", 2),
                2,
            )
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            TraceTransport { trace },
            SystemRemoteClock::default(),
        );
        let missing = crate::push::decode_envelope(&replay_envelope_json("missing", 1)).unwrap();
        let independent =
            crate::push::decode_envelope(&replay_envelope_json("independent", 2)).unwrap();
        let (missing_send, missing_result) = oneshot::channel();
        let (independent_send, independent_result) = oneshot::channel();
        driver.inflight_remote_push.extend([
            InflightRemotePush {
                kind: InflightRemotePushKind::Mutation {
                    acknowledgements: Vec::new(),
                    envelope: Box::new(missing),
                },
                result: missing_result,
            },
            InflightRemotePush {
                kind: InflightRemotePushKind::Mutation {
                    acknowledgements: Vec::new(),
                    envelope: Box::new(independent),
                },
                result: independent_result,
            },
        ]);

        missing_send
            .send(FunctionResult::ErrorMessage(
                "Could not find public function documents:write".to_owned(),
            ))
            .unwrap();
        let retired = driver.remote_settlement_write().unwrap();
        assert_eq!(retired.push_failed, 1);
        assert_eq!(retired.settlements.len(), 1);
        assert_eq!(retired.settlements[0].mutation_id(), "missing");
        assert_eq!(retired.settlements[0].outcome().as_str(), "rejected");
        assert_eq!(
            retired.settlements[0].outcome().code(),
            Some("EMBEDDED_REJECTED")
        );
        assert_eq!(store.remote_push_envelope_read(10).unwrap().len(), 1);
        assert!(driver.replay_lane.is_invalidated());

        independent_send
            .send(applied_push_result("independent"))
            .unwrap();
        let settled = driver.remote_settlement_write().unwrap();
        assert_eq!(settled.push_accepted, 1);
        assert_eq!(settled.settlements.len(), 1);
        assert_eq!(settled.settlements[0].mutation_id(), "independent");
        assert!(driver.inflight_remote_push.is_empty());
        assert!(store.remote_push_envelope_read(10).unwrap().is_empty());
    }

    /// A component contract violation and an ordinary application reject both settle as
    /// `EMBEDDED_REJECTED`. Without the cause, the device cannot tell them apart and a real
    /// mismatch stays invisible.
    #[test]
    fn retired_replay_reports_the_thrown_hosted_error_code_and_message() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let store = test_store("remote-retire-cause.db");
        store
            .remote_push_envelope_write("edit", 1, &replay_envelope_json("edit", 1), 1)
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            TraceTransport { trace },
            SystemRemoteClock::default(),
        );
        let envelope = crate::push::decode_envelope(&replay_envelope_json("edit", 1)).unwrap();
        let (send, result) = oneshot::channel();
        driver.inflight_remote_push.push_back(InflightRemotePush {
            kind: InflightRemotePushKind::Mutation {
                acknowledgements: Vec::new(),
                envelope: Box::new(envelope),
            },
            result,
        });

        send.send(FunctionResult::ConvexError(ConvexError {
            message: "CRDT effect intent does not match the application-authorized operation."
                .to_owned(),
            data: Value::Object(BTreeMap::from([(
                "code".to_owned(),
                Value::String("EMBEDDED_CRDT_EFFECT".to_owned()),
            )])),
        }))
        .unwrap();
        let retired = driver.remote_settlement_write().unwrap();

        assert_eq!(retired.push_failed, 1);
        assert_eq!(
            retired.settlements[0].outcome().code(),
            Some("EMBEDDED_REJECTED")
        );
        let cause = retired.settlements[0]
            .cause()
            .expect("a thrown hosted failure carries its cause");
        assert_eq!(cause.code(), Some("EMBEDDED_CRDT_EFFECT"));
        assert_eq!(
            cause.message(),
            "CRDT effect intent does not match the application-authorized operation."
        );
        assert_eq!(
            retired.push_error.as_deref(),
            Some(
                "EMBEDDED_CRDT_EFFECT: CRDT effect intent does not match the application-authorized operation."
            )
        );
    }

    #[test]
    fn a_retired_cause_message_is_bounded_before_it_leaves_the_driver() {
        let cause = push_function_error_cause(&FunctionResult::ErrorMessage("é".repeat(600)))
            .expect("an error message is a cause");
        assert_eq!(cause.code(), None);
        assert!(cause.message().ends_with('…'));
        assert!(cause.message().len() <= 512 + '…'.len_utf8());
        assert!(cause.message().starts_with("éé"));
    }

    #[tokio::test]
    async fn rejected_replay_reuse_rotates_only_the_attempt_and_redispatches_after_the_suffix() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-replay-attempt-rotation.db");
        let front_json = replay_envelope_json("edit", 1);
        store
            .remote_push_envelope_write("edit", 1, &front_json, 1)
            .unwrap();
        store
            .remote_push_envelope_write("suffix", 2, &replay_envelope_json("suffix", 2), 2)
            .unwrap();
        let front = crate::push::decode_envelope(&front_json).unwrap();
        let logical_fingerprint = front.logical_fingerprint.clone();
        let suffix = crate::push::decode_envelope(&replay_envelope_json("suffix", 2)).unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        let (front_send, front_result) = oneshot::channel();
        let (suffix_send, suffix_result) = oneshot::channel();
        driver.inflight_remote_push.extend([
            InflightRemotePush {
                kind: InflightRemotePushKind::Mutation {
                    acknowledgements: Vec::new(),
                    envelope: Box::new(front),
                },
                result: front_result,
            },
            InflightRemotePush {
                kind: InflightRemotePushKind::Mutation {
                    acknowledgements: Vec::new(),
                    envelope: Box::new(suffix),
                },
                result: suffix_result,
            },
        ]);

        front_send.send(mutation_reuse_result("rejected")).unwrap();
        let rotated = driver.remote_settlement_write().unwrap();
        assert_eq!(rotated, RemoteTick::default());
        assert!(!driver.replay_lane.is_waiting_for_remote_write());
        assert!(driver.replay_lane.is_discarding());
        assert_eq!(driver.inflight_remote_push.len(), 1);

        let durable = store.remote_push_envelope_read(10).unwrap();
        assert_eq!(durable.len(), 2);
        let rotated_front = crate::push::decode_envelope(&durable[0]).unwrap();
        assert_eq!(rotated_front.mutation_id, "edit");
        assert_ne!(rotated_front.replay_id, "edit");
        assert!(rotated_front.replay_id.starts_with("replay:"));
        assert_eq!(rotated_front.logical_fingerprint, logical_fingerprint);

        suffix_send.send(rebase_push_result("suffix")).unwrap();
        driver.remote_settlement_write().unwrap();
        assert!(driver.inflight_remote_push.is_empty());
        assert!(!driver.replay_lane.is_discarding());
        assert_eq!(store.remote_push_envelope_read(10).unwrap().len(), 2);

        driver.connected = true;
        let dispatched = driver.dispatch_ready_remote_pushes().await.unwrap();
        assert_eq!(dispatched.push_attempted, 2);
        assert_eq!(driver.inflight_remote_push.len(), 2);
        assert_eq!(sent_mutation_frames(&trace), 2);

        let InflightRemotePushKind::Mutation { envelope, .. } =
            &driver.inflight_remote_push[0].kind;
        assert_eq!(envelope.mutation_id, "edit");
        assert_eq!(envelope.replay_id, rotated_front.replay_id);
    }

    #[test]
    fn applied_replay_reuse_fails_closed_without_rotating_the_attempt() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let store = test_store("remote-applied-replay-reuse.db");
        let envelope_json = replay_envelope_json("edit", 1);
        store
            .remote_push_envelope_write("edit", 1, &envelope_json, 1)
            .unwrap();
        let envelope = crate::push::decode_envelope(&envelope_json).unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        let (send, result) = oneshot::channel();
        driver.inflight_remote_push.push_back(InflightRemotePush {
            kind: InflightRemotePushKind::Mutation {
                acknowledgements: Vec::new(),
                envelope: Box::new(envelope),
            },
            result,
        });

        send.send(mutation_reuse_result("applied")).unwrap();
        assert!(matches!(
            driver.remote_settlement_write(),
            Err(RemoteError::Protocol(message)) if message.contains("Mutation ID was reused")
        ));
        let durable = store.remote_push_envelope_read(1).unwrap();
        assert_eq!(
            crate::push::decode_envelope(&durable[0]).unwrap().replay_id,
            "edit"
        );
    }

    fn documents_crdt_schema() -> storage::StoreSchema {
        storage::StoreSchema {
            hash: "0".repeat(64),
            setup_hash: String::new(),
            tables: vec![storage::TableDef {
                name: "documents".to_owned(),
                placement: storage::TablePlacement::Replicated,
                local_fields: Vec::new(),
                columns: Vec::new(),
                crdt_fields: vec![storage::CrdtFieldDef {
                    field: "body".to_owned(),
                    kind: storage::CrdtFieldKind::Text,
                    optional: false,
                }],
                document: None,
                indexes: Vec::new(),
            }],
        }
    }

    fn documents_crdt_store(name: &str) -> Arc<storage::EmbeddedStore> {
        let path = storage::testkit::tmp_path(name);
        let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap()).unwrap());
        store.setup(&documents_crdt_schema()).unwrap();
        store
    }

    fn documents_page_write(server_id: &str) -> storage::RemotePageWrite {
        storage::RemotePageWrite {
            subscription: "documents:read:{}".to_owned(),
            members: vec![storage::RemoteMember {
                table: "documents".to_owned(),
                server_document_id: server_id.to_owned(),
            }],
            projections: vec![storage::AuthoritativeRow {
                current_node_id: None,
                current_root_id: None,
                local_document_id: None,
                plain_hash: format!("plain:{server_id}"),
                projection_hash: format!("wire:{server_id}"),
                logical_clock: Some(1.0),
                received_time: 5,
                row: Some(format!(r#"{{"_id":"{server_id}","_creationTime":1}}"#)),
                server_document_id: server_id.to_owned(),
                table: "documents".to_owned(),
            }],
            crdt: Vec::new(),
            blobs: Vec::new(),
            cursor: Some("documents:1".to_owned()),
            received_time: 5,
            result: None,
        }
    }

    fn documents_crdt_effect_pull(
        server_id: &str,
        effects: Vec<storage::RemoteCrdtEffect>,
    ) -> storage::RemotePageWrite {
        storage::RemotePageWrite {
            subscription: "documents:read:{}".to_owned(),
            members: vec![storage::RemoteMember {
                table: "documents".to_owned(),
                server_document_id: server_id.to_owned(),
            }],
            projections: Vec::new(),
            crdt: vec![storage::RemoteCrdtChange {
                table: "documents".to_owned(),
                document_id: server_id.to_owned(),
                field: "body".to_owned(),
                kind: storage::CrdtFieldKind::Text,
                epoch: 0,
                checkpoint: None,
                accepted_cursor: effects.last().map(|effect| effect.cursor.clone()),
                effects,
            }],
            blobs: Vec::new(),
            cursor: Some("documents:2".to_owned()),
            received_time: 6,
            result: None,
        }
    }

    fn remote_effect(effect_id: &str, cursor: &str, payload: Vec<u8>) -> storage::RemoteCrdtEffect {
        storage::RemoteCrdtEffect {
            effect_id: effect_id.to_owned(),
            hash: crate::push::sha256_hex(&payload),
            cursor: cursor.to_owned(),
            payload,
        }
    }

    #[test]
    fn causal_pages_reject_reordered_cursors_and_reused_effect_ids() {
        let first = crate::pull::PullEffect {
            effect_id: "effect-1".to_owned(),
            cursor: "cursor-1".to_owned(),
            bytes: vec![1],
            hash: crate::push::sha256_hex(&[1]),
        };
        let mut effects = Vec::new();
        super::append_causal_effects(vec![first.clone()], &mut effects).unwrap();
        let reordered = crate::pull::PullEffect {
            cursor: "cursor-0".to_owned(),
            ..first.clone()
        };
        assert!(super::append_causal_effects(vec![reordered], &mut effects).is_err());
        let duplicate = crate::pull::PullEffect {
            cursor: "cursor-2".to_owned(),
            ..first
        };
        assert!(super::append_causal_effects(vec![duplicate], &mut effects).is_err());
    }

    fn checkpoint_chunks(bytes: &[u8], ordinal: usize) -> Vec<crate::pull::CheckpointChunk> {
        bytes
            .iter()
            .enumerate()
            .map(|(offset, byte)| crate::pull::CheckpointChunk {
                ordinal: ordinal + offset,
                bytes: vec![*byte],
                hash: super::sha256_hex(&[*byte]),
            })
            .collect()
    }

    #[test]
    fn checkpoint_chunks_span_17_33_and_hosted_maximum_boundaries() {
        let expected = (0..super::MAX_CHECKPOINT_CHUNKS as u8).collect::<Vec<_>>();
        let mut assembled = Vec::new();
        let mut ordinal = 0;
        let mut chunk_count = 0;

        super::append_checkpoint_chunks(
            checkpoint_chunks(&expected[..17], 0),
            &mut assembled,
            &mut ordinal,
            &mut chunk_count,
        )
        .unwrap();
        assert_eq!(ordinal, 17);

        super::append_checkpoint_chunks(
            checkpoint_chunks(&expected[17..33], 17),
            &mut assembled,
            &mut ordinal,
            &mut chunk_count,
        )
        .unwrap();
        assert_eq!(ordinal, 33);

        super::append_checkpoint_chunks(
            checkpoint_chunks(&expected[33..], 33),
            &mut assembled,
            &mut ordinal,
            &mut chunk_count,
        )
        .unwrap();
        assert_eq!(ordinal, super::MAX_CHECKPOINT_CHUNKS);
        assert_eq!(assembled, expected);

        let mut overflow_bytes = Vec::new();
        let mut overflow_ordinal = 0;
        let mut overflow_count = 0;
        assert!(super::append_checkpoint_chunks(
            checkpoint_chunks(
                &(0..=super::MAX_CHECKPOINT_CHUNKS as u8).collect::<Vec<_>>(),
                0,
            ),
            &mut overflow_bytes,
            &mut overflow_ordinal,
            &mut overflow_count,
        )
        .is_err());
    }

    #[test]
    fn checkpoint_chunks_accept_the_full_hosted_compaction_limit() {
        let mut remaining = super::MAX_CHECKPOINT_BYTES;
        let chunks = (0..super::MAX_CHECKPOINT_CHUNKS)
            .map(|ordinal| {
                let size = remaining.min(super::MAX_CHECKPOINT_CHUNK_BYTES);
                remaining -= size;
                let bytes = vec![ordinal as u8; size];
                crate::pull::CheckpointChunk {
                    ordinal,
                    hash: super::sha256_hex(&bytes),
                    bytes,
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(remaining, 0);

        let mut assembled = Vec::new();
        let mut ordinal = 0;
        let mut chunk_count = 0;
        super::append_checkpoint_chunks(chunks, &mut assembled, &mut ordinal, &mut chunk_count)
            .unwrap();
        assert_eq!(ordinal, super::MAX_CHECKPOINT_CHUNKS);
        assert_eq!(assembled.len(), super::MAX_CHECKPOINT_BYTES);
    }

    fn crdt_witness_envelope_json(row_id: &str, witnesses: &serde_json::Value) -> String {
        serde_json::json!({
            "mutationId": "witness",
            "commitSeq": 1,
            "clientRuntime": {
                "schemaHash": "local",
                "moduleGraphHash": "local",
                "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
            },
            "functionName": "documents:write",
            "args": {},
            "resultHash": "result",
            "idPaths": [],
            "mutationTime": 1,
            "randomSeed": "seed",
            "localInserts": [],
            "localSchedules": [],
            "inserts": [],
            "argRefs": [],
            "reads": [{
                "kind": "point",
                "table": "documents",
                "rowId": row_id,
                "plainHash": "plain:srv1",
                "crdt": witnesses,
            }],
            "schedules": [],
            "uploads": [],
            "afterImages": [],
            "crdt": [],
            "revisionCheckpoints": [],
        })
        .to_string()
    }

    #[tokio::test]
    async fn a_dispatched_push_carries_the_queued_crdt_read_witness_to_the_hosted_wire() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = documents_crdt_store("remote-crdt-read-witness.db");
        store
            .remote_page_write(&documents_page_write("srv1"))
            .unwrap();
        let local_id = storage::testkit::parse_docs(
            &store
                .doc_page_read(&storage::ReadSpec {
                    table: "documents".to_owned(),
                    ..storage::ReadSpec::default()
                })
                .unwrap(),
        )[0]["_id"]
            .as_str()
            .unwrap()
            .to_owned();
        store
            .remote_push_envelope_write(
                "witness",
                1,
                &crdt_witness_envelope_json(
                    &local_id,
                    &serde_json::json!([
                        { "field": "body", "epoch": 4, "cursor": "cursor-7" },
                        { "field": "title", "epoch": 0 },
                    ]),
                ),
                1,
            )
            .unwrap();

        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        driver.dispatch_ready_remote_pushes().await.unwrap();
        let InflightRemotePushKind::Mutation {
            envelope: prepared, ..
        } = &driver.inflight_remote_push[0].kind;
        let storage::BaseVersion::Point { id, crdt, .. } = &prepared.read_set[0] else {
            panic!("the queued witness is a point read");
        };
        assert_eq!(id, "srv1", "the point witness is remapped to its hosted id");
        assert_eq!(
            crdt,
            &[
                storage::CrdtReadWitness {
                    field: "body".to_owned(),
                    epoch: 4,
                    cursor: Some("cursor-7".to_owned()),
                },
                storage::CrdtReadWitness {
                    field: "title".to_owned(),
                    epoch: 0,
                    cursor: None,
                },
            ]
        );

        let args = crate::push::mutation_args(prepared, "client", None).unwrap();
        let Value::Object(request) = &args["request"] else {
            panic!("the request is an object");
        };
        let Value::Array(reads) = &request["reads"] else {
            panic!("reads is an array");
        };
        let Value::Object(point) = &reads[0] else {
            panic!("the point witness is an object");
        };
        assert_eq!(
            point["crdt"],
            Value::Array(vec![
                Value::Object(BTreeMap::from([
                    ("field".to_owned(), Value::String("body".to_owned())),
                    ("epoch".to_owned(), Value::Float64(4.0)),
                    ("cursor".to_owned(), Value::String("cursor-7".to_owned())),
                ])),
                Value::Object(BTreeMap::from([
                    ("field".to_owned(), Value::String("title".to_owned())),
                    ("epoch".to_owned(), Value::Float64(0.0)),
                ])),
            ])
        );
    }

    fn crdt_row_envelope_json(
        mutation_id: &str,
        commit_seq: i64,
        row_id: &str,
        hash: &str,
    ) -> String {
        serde_json::json!({
            "mutationId": mutation_id,
            "commitSeq": commit_seq,
            "clientRuntime": {
                "schemaHash": "local",
                "moduleGraphHash": "local",
                "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
            },
            "functionName": "documents:write",
            "args": {},
            "resultHash": "result",
            "idPaths": [],
            "mutationTime": 1,
            "randomSeed": "seed",
            "localInserts": [],
            "localSchedules": [],
            "inserts": [],
            "argRefs": [],
            "reads": [],
            "schedules": [],
            "uploads": [],
            "afterImages": [],
            "crdt": [{
                "effectId": format!("{mutation_id}:effect"),
                "table": "documents",
                "rowId": row_id,
                "field": "body",
                "kind": "text",
                "hash": hash,
                "peerId": "1",
                "intent": { "op": "splice", "index": 0, "delete": 0, "insert": "" },
            }],
            "revisionCheckpoints": [],
        })
        .to_string()
    }

    fn applied_push_result_with_crdt(
        mutation_id: &str,
        row_id: &str,
        effect_id: &str,
        cursor: &str,
        hash: &str,
    ) -> FunctionResult {
        FunctionResult::Value(Value::Object(BTreeMap::from([
            (
                "mutationId".to_owned(),
                Value::String(mutation_id.to_owned()),
            ),
            ("outcome".to_owned(), Value::String("applied".to_owned())),
            ("result".to_owned(), Value::Null),
            ("inserts".to_owned(), Value::Array(Vec::new())),
            ("schedules".to_owned(), Value::Array(Vec::new())),
            ("uploads".to_owned(), Value::Array(Vec::new())),
            ("revisions".to_owned(), Value::Array(Vec::new())),
            (
                "crdt".to_owned(),
                Value::Array(vec![Value::Object(BTreeMap::from([
                    ("table".to_owned(), Value::String("documents".to_owned())),
                    ("rowId".to_owned(), Value::String(row_id.to_owned())),
                    ("field".to_owned(), Value::String("body".to_owned())),
                    ("kind".to_owned(), Value::String("text".to_owned())),
                    ("effectId".to_owned(), Value::String(effect_id.to_owned())),
                    ("cursor".to_owned(), Value::String(cursor.to_owned())),
                    ("hash".to_owned(), Value::String(hash.to_owned())),
                ]))]),
            ),
            ("authoritative".to_owned(), Value::Array(Vec::new())),
        ])))
    }

    fn sent_mutation_frames(trace: &Arc<Mutex<TransportTrace>>) -> usize {
        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .iter()
            .filter(|message| matches!(message, ClientMessage::Mutation { .. }))
            .count()
    }

    #[tokio::test]
    async fn an_envelope_from_an_earlier_release_is_sent_under_the_current_runtime() {
        for (name, schema_hash, module_graph_hash) in [
            ("schema", "prior-schema", "local"),
            ("modules", "local", "prior-modules"),
        ] {
            let trace = Arc::new(Mutex::new(TransportTrace::default()));
            let transport = TraceTransport {
                trace: Arc::clone(&trace),
            };
            let store = test_store(&format!("remote-prior-release-envelope-{name}.db"));
            let mut queued: serde_json::Value =
                serde_json::from_str(&replay_envelope_json("queued", 1)).unwrap();
            queued["clientRuntime"]["schemaHash"] =
                serde_json::Value::String(schema_hash.to_owned());
            queued["clientRuntime"]["moduleGraphHash"] =
                serde_json::Value::String(module_graph_hash.to_owned());
            store
                .remote_push_envelope_write("queued", 1, &queued.to_string(), 1)
                .unwrap();
            let mut driver = RemoteDriver::open_with_store(
                RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
                Arc::clone(&store),
                transport,
                SystemRemoteClock::default(),
            );
            driver.connected = true;

            driver.dispatch_ready_remote_pushes().await.unwrap();

            assert_eq!(sent_mutation_frames(&trace), 1);
            assert!(!driver.inflight_remote_push.is_empty());
        }
    }

    #[tokio::test]
    async fn an_envelope_with_an_unknown_contract_is_preserved_and_not_sent() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-newer-protocol-envelope.db");
        let mut queued: serde_json::Value =
            serde_json::from_str(&replay_envelope_json("queued", 1)).unwrap();
        queued["clientRuntime"]["contractId"] = serde_json::json!("sha256:unknown-contract");
        store
            .remote_push_envelope_write("queued", 1, &queued.to_string(), 1)
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        let error = driver.dispatch_ready_remote_pushes().await.unwrap_err();

        assert!(matches!(
            error,
            RemoteError::DeploymentMismatch(message) if message.contains("update the app")
        ));
        assert_eq!(sent_mutation_frames(&trace), 0);
        assert_eq!(
            store.remote_push_envelope_read(1).unwrap(),
            vec![queued.to_string()]
        );
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn crdt_rebase_retry_redispatches_the_same_mutation_and_settles_without_a_duplicate_frame(
    ) {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = documents_crdt_store("remote-crdt-rebase-retry.db");

        store
            .remote_page_write(&documents_page_write("srv1"))
            .unwrap();
        let page = store
            .doc_page_read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap();
        let local_id = storage::testkit::parse_docs(&page)[0]["_id"]
            .as_str()
            .unwrap()
            .to_owned();

        let mint = documents_crdt_store("remote-crdt-rebase-mint.db");
        let initial_payload = mint
            .crdt_field_intent_write(
                "documents",
                "seed",
                "body",
                storage::CrdtFieldKind::Text,
                &storage::CrdtOperation::TextSplice {
                    index: 0,
                    delete: 0,
                    insert: "hi".to_owned(),
                },
                1,
            )
            .unwrap();
        let pending = store
            .crdt_repository_intent_apply(&storage::CrdtRepositoryIntent {
                effect_id: "edit:effect".to_owned(),
                peer_id: "1".to_owned(),
                table: "documents".to_owned(),
                row_id: local_id.clone(),
                field: "body".to_owned(),
                kind: storage::CrdtFieldKind::Text,
                // A splice that inserts nothing and retracts nothing contributes no operation, so
                // there is no group to author and no effect to retry. The rebase this test drives
                // needs a real pending edit.
                intent: storage::CrdtRepositoryIntentKind::Operation(
                    storage::CrdtOperation::TextSplice {
                        index: 0,
                        delete: 0,
                        insert: "z".to_owned(),
                    },
                ),
                created_time: 2,
            })
            .unwrap()
            .expect("the splice authors a pending effect");

        let mut envelope: serde_json::Value =
            serde_json::from_str(&crdt_row_envelope_json("edit", 1, &local_id, &pending.hash))
                .unwrap();
        envelope["crdt"][0]["intent"] = pending.intent.clone().unwrap();
        envelope["crdt"][0]["peerId"] = pending.peer_id.clone().unwrap().into();
        store
            .remote_push_envelope_write("edit", 1, &envelope.to_string(), 1)
            .unwrap();

        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );

        let staged =
            crate::push::decode_envelope(&store.remote_push_envelope_read(1).unwrap()[0]).unwrap();
        let (edit_send, edit_result) = oneshot::channel();
        driver.inflight_remote_push.push_back(InflightRemotePush {
            kind: InflightRemotePushKind::Mutation {
                acknowledgements: Vec::new(),
                envelope: Box::new(staged),
            },
            result: edit_result,
        });
        edit_send.send(rebase_push_result("edit")).unwrap();
        let rebase = driver.remote_settlement_write().unwrap();
        assert_eq!(rebase.push_rebases, 1);
        assert!(driver.inflight_remote_push.is_empty());
        assert!(driver.replay_lane.is_waiting_for_remote_write());
        assert_eq!(store.remote_push_envelope_read(10).unwrap().len(), 1);

        driver.stage_remote_write(PendingRemoteWrite {
            pull_changes: 0,
            result: Some(FunctionResult::Value(Value::Null)),
            subscription: "documents:read:{}".to_owned(),
            write: RemoteWrite::Page(documents_crdt_effect_pull(
                "srv1",
                vec![remote_effect("remote:initial", "cursor-1", initial_payload)],
            )),
        });
        driver.start_next_remote_write(WriteAdmission::Next);
        assert!(driver.replay_lane.is_waiting_for_remote_write());
        driver
            .drive_remote_write(WriteAdmission::Next)
            .await
            .unwrap();
        assert_eq!(
            store
                .crdt_manifest_read("documents", &local_id, "body")
                .unwrap()
                .and_then(|manifest| manifest.accepted_cursor),
            Some("cursor-1".to_owned()),
            "the authoritative pull advances the accepted append cursor"
        );
        assert!(!driver.replay_lane.is_waiting_for_remote_write());
        driver.connected = true;

        driver.dispatch_ready_remote_pushes().await.unwrap();

        assert_eq!(driver.inflight_remote_push.len(), 1);
        let InflightRemotePushKind::Mutation {
            envelope: prepared, ..
        } = &driver.inflight_remote_push[0].kind;
        assert_eq!(prepared.mutation_id, "edit");
        assert_eq!(prepared.commit_seq, 1);
        assert_eq!(prepared.crdt.len(), 1);
        let prepared_hash = prepared.crdt[0].hash.clone();
        let prepared_row_id = prepared.crdt[0].row_id.clone();
        let prepared_effect_id = prepared.crdt[0].effect_id.clone();
        assert_eq!(
            sent_mutation_frames(&trace),
            1,
            "re-dispatch sends exactly one mutation frame for the retained envelope"
        );

        let request_id = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .iter()
            .find_map(|message| match message {
                ClientMessage::Mutation { request_id, .. } => Some(*request_id),
                _ => None,
            })
            .expect("re-dispatch emits a mutation frame");
        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .events
            .extend(covering_mutation_events(
                request_id,
                applied_push_result_with_crdt(
                    "edit",
                    &prepared_row_id,
                    &prepared_effect_id,
                    "cursor-2",
                    &prepared_hash,
                ),
            ));

        driver
            .receive_once_with_timeout(Duration::ZERO)
            .await
            .unwrap();
        driver
            .receive_once_with_timeout(Duration::ZERO)
            .await
            .unwrap();

        assert!(
            driver.inflight_remote_push.is_empty(),
            "the applied settlement drains the retained envelope from the inflight window"
        );
        assert!(
            store.remote_push_envelope_read(10).unwrap().is_empty(),
            "the durable envelope is removed once the retry settles applied"
        );
        assert_eq!(
            store
                .crdt_manifest_read("documents", &local_id, "body")
                .unwrap()
                .and_then(|manifest| manifest.accepted_cursor),
            Some("cursor-2".to_owned()),
            "the accepted append cursor advances only at settlement"
        );
        assert_eq!(
            sent_mutation_frames(&trace),
            1,
            "no duplicate mutation frame is sent beyond the single legitimate re-dispatch"
        );
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn applied_crdt_replay_drains_after_pull_already_observed_the_accepted_head() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = documents_crdt_store("remote-crdt-applied-replay-observed.db");
        store
            .remote_page_write(&documents_page_write("srv1"))
            .unwrap();
        let local_id = storage::testkit::parse_docs(
            &store
                .doc_page_read(&storage::ReadSpec {
                    table: "documents".to_owned(),
                    ..storage::ReadSpec::default()
                })
                .unwrap(),
        )[0]["_id"]
            .as_str()
            .unwrap()
            .to_owned();

        let mint = documents_crdt_store("remote-crdt-applied-replay-mint.db");
        let initial_payload = mint
            .crdt_field_intent_write(
                "documents",
                "seed",
                "body",
                storage::CrdtFieldKind::Text,
                &storage::CrdtOperation::TextSplice {
                    index: 0,
                    delete: 0,
                    insert: "hi".to_owned(),
                },
                1,
            )
            .unwrap();
        store
            .remote_page_write(&documents_crdt_effect_pull(
                "srv1",
                vec![remote_effect("remote:initial", "cursor-1", initial_payload)],
            ))
            .unwrap();
        let pending = store
            .crdt_repository_intent_apply(&storage::CrdtRepositoryIntent {
                effect_id: "edit:effect".to_owned(),
                peer_id: "1".to_owned(),
                table: "documents".to_owned(),
                row_id: local_id.clone(),
                field: "body".to_owned(),
                kind: storage::CrdtFieldKind::Text,
                intent: storage::CrdtRepositoryIntentKind::Operation(
                    storage::CrdtOperation::TextSplice {
                        index: 2,
                        delete: 0,
                        insert: "!".to_owned(),
                    },
                ),
                created_time: 2,
            })
            .unwrap()
            .expect("the splice authors a pending effect");
        let mut envelope: serde_json::Value =
            serde_json::from_str(&crdt_row_envelope_json("edit", 1, &local_id, &pending.hash))
                .unwrap();
        envelope["crdt"][0]["intent"] = pending.intent.clone().unwrap();
        envelope["crdt"][0]["peerId"] = pending.peer_id.clone().unwrap().into();
        store
            .remote_push_envelope_write("edit", 1, &envelope.to_string(), 1)
            .unwrap();
        store
            .remote_page_write(&documents_crdt_effect_pull(
                "srv1",
                vec![remote_effect("edit:effect", "cursor-2", pending.payload)],
            ))
            .unwrap();

        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        driver.dispatch_ready_remote_pushes().await.unwrap();
        let InflightRemotePushKind::Mutation {
            envelope: prepared, ..
        } = &driver.inflight_remote_push[0].kind;
        let row_id = prepared.crdt[0].row_id.clone();
        let effect_id = prepared.crdt[0].effect_id.clone();
        let request_id = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .iter()
            .find_map(|message| match message {
                ClientMessage::Mutation { request_id, .. } => Some(*request_id),
                _ => None,
            })
            .expect("dispatch emits one mutation frame");
        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .events
            .extend(covering_mutation_events(
                request_id,
                applied_push_result_with_crdt(
                    "edit",
                    &row_id,
                    &effect_id,
                    "cursor-2",
                    &prepared.crdt[0].hash,
                ),
            ));

        driver
            .receive_once_with_timeout(Duration::ZERO)
            .await
            .unwrap();
        driver
            .receive_once_with_timeout(Duration::ZERO)
            .await
            .unwrap();

        assert!(store.remote_push_envelope_read(10).unwrap().is_empty());
        assert_eq!(
            store
                .crdt_manifest_read("documents", &local_id, "body")
                .unwrap()
                .and_then(|manifest| manifest.accepted_cursor),
            Some("cursor-2".to_owned()),
            "settling after a pull is an exact no-op"
        );
    }

    fn documents_checkpoint_result(
        server_id: &str,
        checkpoint_id: &str,
        epoch: i64,
        checkpoint: &[u8],
        through_cursor: Option<&str>,
    ) -> Value {
        Value::try_from(serde_json::json!({
                "members": [{ "table": "documents", "rowId": server_id }],
                "changes": [],
                "crdt": [{
                    "table": "documents",
                    "rowId": server_id,
                    "field": "body",
                    "kind": "text",
                    "epoch": epoch,
                    "checkpoint": {
                        "id": checkpoint_id,
                        "epoch": epoch,
                        "throughCursor": through_cursor,
                        "bytes": checkpoint.len(),
                        "hash": super::sha256_hex(checkpoint),
                    },
                    "latestCursor": through_cursor,
                }],
        }))
        .unwrap()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the fixture mirrors one complete causal checkpoint page"
    )]
    fn checkpoint_page(
        checkpoint_id: &str,
        epoch: i64,
        checkpoint: &[u8],
        through_cursor: Option<&str>,
        chunks: &serde_json::Value,
        effects: &serde_json::Value,
        continue_cursor: Option<&str>,
        is_done: bool,
    ) -> Value {
        Value::try_from(serde_json::json!({
                "checkpoint": {
                    "id": checkpoint_id,
                    "epoch": epoch,
                    "throughCursor": through_cursor,
                    "bytes": checkpoint.len(),
                    "hash": super::sha256_hex(checkpoint),
                },
                "chunks": chunks,
                "effects": effects,
                "continueCursor": continue_cursor,
                "isDone": is_done,
        }))
        .unwrap()
    }

    /// Two resumed chunks of checkpoint A, the stale outcome its deleted tail produces, and the one
    /// complete page of the live checkpoint C the client must restart from.
    fn stale_checkpoint_pages(a: &[u8], c: &[u8]) -> VecDeque<Value> {
        VecDeque::from([
            checkpoint_page(
                "checkpoint-a",
                0,
                a,
                None,
                &serde_json::json!([{
                    "ordinal": 0,
                    "bytes": { "$bytes": "AQI=" },
                    "hash": super::sha256_hex(&a[..2]),
                }]),
                &serde_json::json!([]),
                Some("chunk:0"),
                false,
            ),
            checkpoint_page(
                "checkpoint-a",
                0,
                a,
                None,
                &serde_json::json!([{
                    "ordinal": 1,
                    "bytes": { "$bytes": "AwQ=" },
                    "hash": super::sha256_hex(&a[2..]),
                }]),
                &serde_json::json!([]),
                Some("chunk:1"),
                false,
            ),
            Value::try_from(serde_json::json!({ "kind": "stale" })).unwrap(),
            checkpoint_page(
                "checkpoint-c",
                0,
                c,
                None,
                &serde_json::json!([{
                    "ordinal": 0,
                    "bytes": { "$bytes": "BQYH" },
                    "hash": super::sha256_hex(c),
                }]),
                &serde_json::json!([]),
                None,
                true,
            ),
        ])
    }

    /// Once payload deletion has advanced A through B to C, resuming A may observe that its immutable tail
    /// is gone. The stale outcome must discard only A's partial bytes, refresh the live query, and
    /// stage C; it must not enter `last_failed_result` or repeatedly request A.
    #[tokio::test]
    async fn a_stale_checkpoint_restarts_from_the_live_checkpoint() {
        let a = [1u8, 2, 3, 4];
        let c = [5u8, 6, 7];
        let result_a = documents_checkpoint_result("srv1", "checkpoint-a", 0, &a, None);
        let result_c = documents_checkpoint_result("srv1", "checkpoint-c", 0, &c, None);
        let mut query_results = stale_checkpoint_pages(&a, &c);
        query_results.push_front(result_c.clone());
        let trace = Arc::new(Mutex::new(TransportTrace {
            query_results,
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport { trace };
        let store = documents_crdt_store("remote-stale-checkpoint-restart.db");
        store
            .remote_page_write(&documents_page_write("srv1"))
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            store,
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let descriptor = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({}),
            result_cache_key: None,
            cursor: None,
        };
        let key = super::remote_subscription_key(&descriptor).unwrap();
        let subscriber_id = driver.base.subscribe(
            RemoteFunction::parse(&descriptor.pull_fn)
                .unwrap()
                .into_udf_path(),
            crate::pull::args(&driver.config.runtime, &descriptor.pull_args).unwrap(),
        );
        driver.scope.subscriptions.push(descriptor.clone());
        driver.pull_subscriptions.push(PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: key.clone(),
            subscriber_id,
            cursor: None,
        });

        let tick = driver
            .enqueue_pull_result(FunctionResult::Value(result_a), &key)
            .await
            .unwrap();
        assert_eq!(tick.pull_diagnostics, 0);
        assert!(
            driver.pull_subscriptions[0].last_failed_result.is_none(),
            "a stale retained prefix is a restart signal, not a quarantined manifest"
        );
        let staged = driver
            .remote_write_pending
            .get(&key)
            .expect("the refreshed C manifest should be staged");
        assert_eq!(
            staged.result.as_ref(),
            Some(&FunctionResult::Value(result_c))
        );
        let RemoteWrite::Page(write) = &staged.write else {
            panic!("expected a staged page write");
        };
        assert_eq!(write.crdt[0].epoch, 0);
    }

    /// Every one-shot pull query the driver put on the wire.
    fn pull_queries_issued(trace: &Arc<Mutex<TransportTrace>>) -> usize {
        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .iter()
            .flat_map(|message| match message {
                ClientMessage::ModifyQuerySet { modifications, .. } => modifications.iter(),
                _ => [].iter(),
            })
            .filter(|modification| matches!(modification, QuerySetModification::Add(_)))
            .count()
    }

    /// A retained live manifest whose CRDT prefix the client can never reconcile — the production
    /// shape after the component tables were wiped, where the live manifest still names a checkpoint
    /// whose history no longer exists, so the checkpoint pull comes back stale and refreshing the
    /// live query returns the very same manifest — must be reported once and then held, not
    /// re-attempted on every pull tick. The pre-fix driver returned this permanent failure straight
    /// out of `pull()`, so each tick re-issued a fresh one-shot checkpoint pull (~9 `embedded:pull`
    /// per second in prod) that never converged. This pins the terminal-diagnostic gate.
    #[tokio::test]
    async fn an_unsatisfiable_live_manifest_is_reported_once_and_not_re_attempted() {
        let checkpoint = [1u8, 2, 3];
        let manifest =
            documents_checkpoint_result("srv1", "checkpoint-wiped", 0, &checkpoint, None);
        let trace = Arc::new(Mutex::new(TransportTrace {
            query_results: VecDeque::from([
                manifest.clone(),
                Value::try_from(serde_json::json!({ "kind": "stale" })).unwrap(),
                manifest.clone(),
            ]),
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = documents_crdt_store("remote-unsatisfiable-manifest.db");
        store
            .remote_page_write(&documents_page_write("srv1"))
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        let subscription = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({}),
            result_cache_key: None,
            cursor: None,
        };
        let key = super::remote_subscription_key(&subscription).unwrap();
        let subscriber_id = driver.base.subscribe(
            crate::protocol::pull_function().unwrap().into_udf_path(),
            crate::pull::args(&driver.config.runtime, &subscription.pull_args).unwrap(),
        );
        driver.scope = RemoteScope {
            subscriptions: vec![subscription],
        };
        driver.pull_subscriptions.push(PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: key.clone(),
            subscriber_id,
            cursor: None,
        });

        let result = FunctionResult::Value(manifest);

        let first = driver
            .enqueue_pull_result(result.clone(), &key)
            .await
            .expect("a permanent apply failure must not surface as a driver error");
        assert_eq!(
            first.pull_diagnostics, 1,
            "the first unsatisfiable manifest is reported exactly once",
        );
        assert!(
            driver.remote_write_pending.is_empty(),
            "a failed manifest stages no projection and retains prior accepted state",
        );
        assert_eq!(
            driver.pull_subscriptions[0].last_failed_result.as_ref(),
            Some(&result),
            "the unsatisfiable manifest is quarantined against re-delivery",
        );
        assert!(
            trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .query_results
                .is_empty(),
            "the manifest was genuinely attempted: a stale checkpoint pull and one live refresh",
        );
        let attempted = pull_queries_issued(&trace);

        let second = driver
            .enqueue_pull_result(result.clone(), &key)
            .await
            .expect("re-delivery of the same manifest must stay a no-op");
        assert_eq!(
            second.pull_diagnostics, 0,
            "an unchanged failed manifest is held, not re-attempted every tick",
        );
        assert_eq!(
            second,
            crate::RemoteTick::default(),
            "no work repeats on re-delivery"
        );
        assert_eq!(
            pull_queries_issued(&trace),
            attempted,
            "a held manifest puts no further pull query on the wire",
        );
    }

    /// A live manifest naming the exact epoch and cursor the store has already accepted.
    fn documents_converged_result(server_id: &str, cursor: &str) -> Value {
        Value::try_from(serde_json::json!({
                "members": [{ "table": "documents", "rowId": server_id }],
                "changes": [],
                "crdt": [{
                    "table": "documents",
                    "rowId": server_id,
                    "field": "body",
                    "kind": "text",
                    "epoch": 0,
                    "latestCursor": cursor,
                }],
        }))
        .unwrap()
    }

    /// A store holding `srv1` with its `body` field accepted through `cursor-1` at epoch 0 — the
    /// warm, fully converged shape a reload opens onto.
    fn converged_documents_store(name: &str) -> Arc<storage::EmbeddedStore> {
        let store = documents_crdt_store(name);
        store
            .remote_page_write(&documents_page_write("srv1"))
            .unwrap();
        let mint = documents_crdt_store(&format!("{name}-mint"));
        let payload = mint
            .crdt_field_intent_write(
                "documents",
                "seed",
                "body",
                storage::CrdtFieldKind::Text,
                &storage::CrdtOperation::TextSplice {
                    index: 0,
                    delete: 0,
                    insert: "hi".to_owned(),
                },
                1,
            )
            .unwrap();
        store
            .remote_page_write(&documents_crdt_effect_pull(
                "srv1",
                vec![remote_effect("remote:initial", "cursor-1", payload)],
            ))
            .unwrap();
        store
    }

    /// `law:pull-acceptance` for the CRDT lane. A fresh driver has no `last_result` — the reload
    /// shape — so acceptance derived from the last wire message is empty there and every already
    /// converged field re-pulled its causal history to rediscover what the local manifest already
    /// said. On a warm store that is the whole reconnect cost: one serial hosted round trip per
    /// field, none of which can change anything. The local manifest read must settle it instead.
    #[tokio::test]
    async fn a_converged_field_costs_no_round_trip_on_a_fresh_driver() {
        let store = converged_documents_store("remote-converged-crdt-fresh-driver.db");
        let local_id = store.id_local_read("documents", "srv1").unwrap().unwrap();
        let manifest = store
            .crdt_manifest_read("documents", &local_id, "body")
            .unwrap()
            .expect("the seeded field has a durable manifest");
        assert_eq!(manifest.epoch, 0);
        assert_eq!(manifest.accepted_cursor, Some("cursor-1".to_owned()));

        // A query with no queued result loops to `wait_for_query_result_with_tick`'s deadline, so a
        // regression here would show up as a 30s hang rather than as this test's count assertion.
        // Every follow-up the driver could ask for is queued to keep the failure an assertion.
        let empty_causal_page = Value::try_from(serde_json::json!({
            "effects": [],
            "continueCursor": null,
            "isDone": true,
        }))
        .unwrap();
        let trace = Arc::new(Mutex::new(TransportTrace {
            query_results: VecDeque::from([
                empty_causal_page.clone(),
                empty_causal_page.clone(),
                empty_causal_page.clone(),
                empty_causal_page,
            ]),
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let descriptor = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({}),
            result_cache_key: None,
            cursor: None,
        };
        let key = super::remote_subscription_key(&descriptor).unwrap();
        let subscriber_id = driver.base.subscribe(
            crate::protocol::pull_function().unwrap().into_udf_path(),
            crate::pull::args(&driver.config.runtime, &descriptor.pull_args).unwrap(),
        );
        driver.scope.subscriptions.push(descriptor.clone());
        driver.pull_subscriptions.push(PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: key.clone(),
            subscriber_id,
            cursor: None,
        });

        let tick = driver
            .enqueue_pull_result(
                FunctionResult::Value(documents_converged_result("srv1", "cursor-1")),
                &key,
            )
            .await
            .unwrap();

        assert_eq!(tick.pull_diagnostics, 0);
        assert_eq!(
            pull_queries_issued(&trace),
            0,
            "a field the durable manifest already accepted costs no hosted round trip",
        );
        let staged = driver
            .remote_write_pending
            .get(&key)
            .expect("the converged page still stages its membership");
        let RemoteWrite::Page(page) = &staged.write else {
            panic!("the converged result stages a page write");
        };
        assert!(
            page.crdt.is_empty(),
            "a converged field stages no CRDT change",
        );
    }

    /// A live manifest naming `fields` distinct rows, each with one unconverged `body` field, so
    /// every one of them needs its own hosted causal history request.
    fn documents_many_crdt_result(fields: usize) -> Value {
        Value::try_from(serde_json::json!({
            "members": (0..fields)
                .map(|index| serde_json::json!({
                    "table": "documents",
                    "rowId": format!("srv{index}"),
                }))
                .collect::<Vec<_>>(),
            "changes": [],
            "crdt": (0..fields)
                .map(|index| serde_json::json!({
                    "table": "documents",
                    "rowId": format!("srv{index}"),
                    "field": "body",
                    "kind": "text",
                    "epoch": 0,
                    "latestCursor": format!("cursor-{index}"),
                }))
                .collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    fn causal_page(continue_cursor: Option<&str>, is_done: bool) -> Value {
        Value::try_from(serde_json::json!({
            "effects": [],
            "continueCursor": continue_cursor,
            "isDone": is_done,
        }))
        .unwrap()
    }

    fn prefetch_driver(
        name: &str,
        query_results: VecDeque<Value>,
    ) -> (
        RemoteDriver<TraceTransport, Arc<storage::EmbeddedStore>, SystemRemoteClock>,
        Arc<Mutex<TransportTrace>>,
    ) {
        let trace = Arc::new(Mutex::new(TransportTrace {
            query_results,
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            documents_crdt_store(name),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        (driver, trace)
    }

    fn prefetch_descriptor() -> RemoteSubscription {
        RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({}),
            result_cache_key: None,
            cursor: None,
        }
    }

    /// Every `QuerySetModification` the driver put on the wire, by kind.
    fn query_set_modifications(trace: &Arc<Mutex<TransportTrace>>) -> (usize, usize) {
        let mut added = 0;
        let mut removed = 0;
        for message in &trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
        {
            let ClientMessage::ModifyQuerySet { modifications, .. } = message else {
                continue;
            };
            for modification in modifications {
                match modification {
                    QuerySetModification::Add(_) => added += 1,
                    QuerySetModification::Remove { .. } => removed += 1,
                }
            }
        }
        (added, removed)
    }

    /// A page's CRDT history was fetched one field at a time, so a fresh replica's first pull cost
    /// one hosted round trip per field in series — 40 fields at the observed ~0.78s each is longer
    /// than every budget in play, and no tick ever arrived. The window keeps at most
    /// `MAX_CONCURRENT_HISTORY_REQUESTS` requests outstanding and refills as each one lands, so the
    /// same page costs that many waves instead. The cap is the load contract the hosted deployment
    /// is owed, and it must hold across a field that pages more than once and across the abort a
    /// failing field forces.
    #[tokio::test]
    async fn eight_concurrent_history_requests_stay_capped() {
        // `wait_for_query_result_with_tick` loops to its deadline when no result is queued, so a
        // starved request fails this test by a 30s hang rather than by assertion. The schedule is
        // exact: eight requests open, then one refill per landed page, continuations first.
        let mut query_results = (0..41).map(|_| causal_page(None, true)).collect::<Vec<_>>();
        query_results[3] = causal_page(Some("continue-3"), false);
        query_results[21] = Value::try_from(serde_json::json!({
            "effects": [],
            "continueCursor": null,
            "isDone": "not a boolean",
        }))
        .unwrap();
        let (mut driver, trace) = prefetch_driver(
            "remote-prefetch-window-cap.db",
            VecDeque::from(query_results),
        );

        let Err(error) = driver
            .prepare_pull_result(
                FunctionResult::Value(documents_many_crdt_result(40)),
                "documents:read:{}",
                &prefetch_descriptor(),
            )
            .await
        else {
            panic!("the malformed history page must abort the page");
        };
        assert!(
            matches!(error, RemoteError::Protocol(_)),
            "the failing field's decode error propagates: {error}",
        );

        assert!(
            !driver.prefetch_window_trace.is_empty(),
            "the window ran at least one refill round",
        );
        for (window, queued) in &driver.prefetch_window_trace {
            assert!(
                *window <= super::MAX_CONCURRENT_HISTORY_REQUESTS,
                "the window never exceeds its cap: {window} outstanding",
            );
            assert_eq!(
                *window,
                (window + queued).min(super::MAX_CONCURRENT_HISTORY_REQUESTS),
                "the window refills to the cap while any field is still queued",
            );
        }
        assert_eq!(
            driver
                .prefetch_window_trace
                .iter()
                .map(|(window, _)| *window)
                .max(),
            Some(super::MAX_CONCURRENT_HISTORY_REQUESTS),
            "the window reached its cap rather than merely staying under it",
        );
        let (added, removed) = query_set_modifications(&trace);
        assert_eq!(
            added, 29,
            "eight requests opened the page and one refilled behind each of the 21 pages that \
             landed before the failing one was harvested",
        );
        assert_eq!(
            added, removed,
            "the 22 harvested requests and the 7 the abort retired balance the window to zero",
        );
        assert!(
            driver.prefetch_inflight.is_empty(),
            "the abort retired the whole window",
        );
    }

    /// The window is driver-owned so that every exit path retires it. A field that fails mid-window
    /// leaves seven hosted subscriptions open; leaking them would keep the deployment computing
    /// results nothing will ever read, and would leave the driver's next page counting against a
    /// window it cannot see.
    #[tokio::test]
    async fn a_prefetch_error_unsubscribes_every_outstanding_request() {
        let mut query_results = (0..8).map(|_| causal_page(None, true)).collect::<Vec<_>>();
        query_results[2] = Value::try_from(serde_json::json!({
            "effects": [],
            "continueCursor": null,
            "isDone": "not a boolean",
        }))
        .unwrap();
        let (mut driver, trace) = prefetch_driver(
            "remote-prefetch-error-drains.db",
            VecDeque::from(query_results),
        );

        let Err(error) = driver
            .prepare_pull_result(
                FunctionResult::Value(documents_many_crdt_result(8)),
                "documents:read:{}",
                &prefetch_descriptor(),
            )
            .await
        else {
            panic!("the third field's malformed page must abort the page");
        };
        assert!(
            matches!(error, RemoteError::Protocol(_)),
            "the failure propagates once, as itself: {error}",
        );

        let (added, removed) = query_set_modifications(&trace);
        assert_eq!(added, 8, "the whole page opened one request per field");
        assert_eq!(
            removed, 8,
            "five outstanding requests were retired alongside the three that landed",
        );
        assert!(
            driver.prefetch_inflight.is_empty(),
            "no subscriber id outlives the aborted window",
        );
    }

    /// A page's history costs one round trip per field against a membership the app query recomputes
    /// on each one, so a page of the newest N rows loses its Nth row to any concurrent insert —
    /// including the puller's own. That row's causal read answers `stale`, and the page must restart
    /// against the membership that now holds. The checkpoint branch already had this; a field with
    /// no checkpoint reaches the same restart through the same signal, and without it one evicted
    /// row fails the whole pull and strands every other row the page carried.
    #[tokio::test]
    async fn a_stale_causal_field_restarts_from_the_live_membership() {
        let mut query_results = (0..4)
            .map(|_| causal_page(None, true))
            .collect::<VecDeque<_>>();
        query_results[3] = Value::try_from(serde_json::json!({ "kind": "stale" })).unwrap();
        let refreshed = documents_many_crdt_result(3);
        query_results.push_back(refreshed.clone());
        query_results.extend((0..3).map(|_| causal_page(None, true)));
        let (mut driver, _trace) = prefetch_driver("remote-stale-causal-restart.db", query_results);

        let (page, prepared, result) = driver
            .prepare_pull_result(
                FunctionResult::Value(documents_many_crdt_result(4)),
                "documents:read:{}",
                &prefetch_descriptor(),
            )
            .await
            .expect("an evicted row is a restart signal, not a pull failure");

        assert_eq!(result, FunctionResult::Value(refreshed));
        assert_eq!(
            page.members.len(),
            3,
            "the restart adopts the live membership"
        );
        assert_eq!(
            prepared.len(),
            3,
            "every field of the refreshed page resolved after the restart",
        );
    }

    /// The turn that waits for a page's CRDT history is pumping the same socket every mutation
    /// response arrives on, so a durable replay can settle inside that wait. The settlement is
    /// committed before the wait returns and its tick is the only carrier for the verdict the
    /// application is waiting on, the tables it changed, and the counters it produced — and the
    /// prefetch loop has no tick of its own to return it on. Dropping it loses all of that
    /// permanently, because nothing re-derives a settlement that already committed.
    #[tokio::test]
    async fn a_settlement_taken_while_the_prefetch_window_waits_is_carried_to_the_next_tick() {
        let store = documents_crdt_store("remote-carried-settlement.db");
        store
            .remote_push_envelope_write("settled", 1, &replay_envelope_json("settled", 1), 1)
            .unwrap();
        let trace = Arc::new(Mutex::new(TransportTrace {
            auto_respond_to_mutations: true,
            mutation_settlements: VecDeque::from([applied_push_result("settled")]),
            query_results: (0..2).map(|_| causal_page(None, true)).collect(),
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            store,
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let pushed = driver.doc_push().await.unwrap();
        assert_eq!(pushed.tick.push_attempted, 1, "the replay is inflight");
        assert_eq!(
            pushed.tick.push_accepted, 0,
            "its response has not been read yet",
        );

        driver
            .prepare_pull_result(
                FunctionResult::Value(documents_many_crdt_result(2)),
                "documents:read:{}",
                &prefetch_descriptor(),
            )
            .await
            .expect("the page resolves every field");

        let mut tick = RemoteTick::default();
        driver.tick_release(&mut tick).unwrap();
        assert_eq!(
            tick.push_accepted, 1,
            "the settlement the window took off the socket is reported",
        );
        assert_eq!(
            tick.settlements.len(),
            1,
            "and the verdict the application waits on rides with it",
        );

        let mut again = RemoteTick::default();
        driver.tick_release(&mut again).unwrap();
        assert_eq!(again.push_accepted, 0, "carried work is reported once");
        assert!(again.settlements.is_empty(), "and its settlement once");
    }

    fn result_driver(
        name: &str,
    ) -> RemoteDriver<TraceTransport, Arc<storage::EmbeddedStore>, SystemRemoteClock> {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            test_store(name),
            transport,
            SystemRemoteClock::default(),
        );
        driver.scope = RemoteScope {
            subscriptions: vec![RemoteSubscription {
                pull_fn: "stats:list".to_owned(),
                pull_args: serde_json::json!({ "owner": "a" }),
                result_cache_key: Some("ts-authoritative-stats-key".to_owned()),
                cursor: None,
            }],
        };
        driver
    }

    fn live_result_value(skeleton: &serde_json::Value, rows: &serde_json::Value) -> Value {
        Value::try_from(serde_json::json!({
            "members": [],
            "changes": [],
            "crdt": [],
            "result": skeleton,
            "resultRows": rows,
        }))
        .unwrap()
    }

    fn assemble_result_pull(
        driver: &mut RemoteDriver<TraceTransport, Arc<storage::EmbeddedStore>, SystemRemoteClock>,
        value: Value,
    ) -> storage::RemotePageWrite {
        let key = super::remote_subscription_key(&driver.scope.subscriptions[0]).unwrap();
        let page = crate::pull::decode(value.clone()).unwrap();
        let prepared = driver
            .prepare_remote_write(&page, Vec::new(), FunctionResult::Value(value), &key)
            .unwrap();
        let RemoteWrite::Page(pull) = prepared.write else {
            panic!("a live pull prepares a page write");
        };
        pull
    }

    #[tokio::test]
    async fn a_live_pull_result_writes_a_retained_entry_inside_the_page_transaction() {
        let mut driver = result_driver("remote-result-write.db");
        let pull = assemble_result_pull(
            &mut driver,
            live_result_value(
                &serde_json::json!({ "latest": null, "total": 42 }),
                &serde_json::json!([{ "path": "/latest", "table": "documents", "rowId": "j57" }]),
            ),
        );
        let entry = *pull
            .result
            .clone()
            .expect("the page carries a result entry");
        driver.store().remote_page_write(&pull).unwrap();

        let stored = driver.store().result_read(&entry.key).unwrap().unwrap();
        // The page transaction owns the entry's edges, so the stored blob carries the page
        // membership beside the addresses the driver assembled.
        assert_eq!(
            stored,
            storage::ResultEntry {
                paths: br#"{"rows":[{"path":"/latest","rowId":"j57","table":"documents"}],"members":[]}"#
                    .to_vec(),
                ..entry.clone()
            }
        );
        assert_eq!(
            stored.key, "ts-authoritative-stats-key",
            "the TS-authoritative cache key is stored verbatim, not re-derived Rust-side",
        );
        assert_eq!(stored.function, "stats:list");
        let skeleton: serde_json::Value = serde_json::from_slice(&stored.skeleton).unwrap();
        assert_eq!(
            skeleton,
            serde_json::json!({ "latest": null, "total": 42.0 })
        );
        let paths: serde_json::Value = serde_json::from_slice(&stored.paths).unwrap();
        assert_eq!(
            paths,
            serde_json::json!({
                "rows": [{ "path": "/latest", "rowId": "j57", "table": "documents" }],
                "members": [],
            })
        );
    }

    #[tokio::test]
    async fn re_delivering_the_same_skeleton_hash_is_a_zero_write_skip() {
        let mut driver = result_driver("remote-result-skip.db");
        let value = live_result_value(
            &serde_json::json!({ "latest": null, "total": 42 }),
            &serde_json::json!([{ "path": "/latest", "table": "documents", "rowId": "j57" }]),
        );
        let pull = assemble_result_pull(&mut driver, value.clone());
        let entry = *pull.result.clone().unwrap();
        driver.store().remote_page_write(&pull).unwrap();

        let mut replay = pull.clone();
        let mut later = entry.clone();
        later.clock = 999.0;
        replay.result = Some(Box::new(later));
        driver.store().remote_page_write(&replay).unwrap();

        let stored = driver.store().result_read(&entry.key).unwrap().unwrap();
        assert_eq!(
            stored.skeleton_hash, entry.skeleton_hash,
            "a matching skeleton hash skips the write, leaving the original clock intact",
        );
        assert!((stored.clock - entry.clock).abs() < f64::EPSILON);
    }

    #[tokio::test]
    async fn a_paths_only_change_still_writes_because_the_hash_covers_paths() {
        let mut driver = result_driver("remote-result-paths-only.db");
        let first = assemble_result_pull(
            &mut driver,
            live_result_value(
                &serde_json::json!({ "latest": null, "total": 42 }),
                &serde_json::json!([{ "path": "/latest", "table": "documents", "rowId": "j57" }]),
            ),
        );
        let first_entry = *first.result.clone().unwrap();
        driver.store().remote_page_write(&first).unwrap();

        let second = assemble_result_pull(
            &mut driver,
            live_result_value(
                &serde_json::json!({ "latest": null, "total": 42 }),
                &serde_json::json!([{ "path": "/latest", "table": "documents", "rowId": "j99" }]),
            ),
        );
        let second_entry = *second.result.clone().unwrap();
        assert_eq!(
            first_entry.key, second_entry.key,
            "the same subscription keys the same entry",
        );
        assert_eq!(
            first_entry.skeleton, second_entry.skeleton,
            "the skeleton bytes are identical across the two pulls",
        );
        assert_ne!(
            first_entry.skeleton_hash, second_entry.skeleton_hash,
            "a paths-only change moves the skeleton hash",
        );
        driver.store().remote_page_write(&second).unwrap();

        let stored = driver
            .store()
            .result_read(&first_entry.key)
            .unwrap()
            .unwrap();
        let paths: serde_json::Value = serde_json::from_slice(&stored.paths).unwrap();
        assert_eq!(
            paths,
            serde_json::json!({
                "rows": [{ "path": "/latest", "rowId": "j99", "table": "documents" }],
                "members": [],
            }),
            "the paths-only change is durably applied, not skipped",
        );
    }

    #[tokio::test]
    async fn a_plain_only_pull_writes_no_results_row() {
        let mut driver = result_driver("remote-result-plain-only.db");
        let value = Value::try_from(serde_json::json!({
            "members": [],
            "changes": [],
            "crdt": [],
        }))
        .unwrap();
        let pull = assemble_result_pull(&mut driver, value);
        assert!(
            pull.result.is_none(),
            "a plain-only pull assembles no entry"
        );

        let key = driver.scope.subscriptions[0]
            .result_cache_key
            .clone()
            .unwrap();
        driver.store().remote_page_write(&pull).unwrap();
        assert_eq!(driver.store().result_read(&key).unwrap(), None);
    }

    #[tokio::test]
    async fn a_page_rollback_strands_no_results_row() {
        let mut driver = result_driver("remote-result-rollback.db");
        let pull = assemble_result_pull(
            &mut driver,
            live_result_value(
                &serde_json::json!({ "latest": null, "total": 42 }),
                &serde_json::json!([{ "path": "/latest", "table": "documents", "rowId": "j57" }]),
            ),
        );
        let entry = *pull.result.clone().unwrap();

        storage::testkit::fail_next_commit();
        assert!(driver.store().remote_page_write(&pull).is_err());
        assert_eq!(
            driver.store().result_read(&entry.key).unwrap(),
            None,
            "the rolled-back page leaves no retained entry",
        );
    }

    fn point_get_page(server_id: &str, with_member: bool) -> Value {
        let members = if with_member {
            serde_json::json!([{ "table": "documents", "rowId": server_id }])
        } else {
            serde_json::json!([])
        };
        Value::try_from(serde_json::json!({
            "members": members,
            "changes": [{
                "op": "put",
                "table": "documents",
                "rowId": server_id,
                "plainHash": format!("plain:{server_id}"),
                "fields": { "body": "hello" },
            }],
            "crdt": [],
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn a_result_channel_only_repull_retains_the_disclosed_point_row() {
        let store = documents_crdt_store("remote-point-get-observe.db");
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let subscription = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({ "id": "srv1" }),
            result_cache_key: Some("documents:read:srv1".to_owned()),
            cursor: None,
        };
        let key = super::remote_subscription_key(&subscription).unwrap();
        let subscriber_id = driver.base.subscribe(
            crate::protocol::pull_function().unwrap().into_udf_path(),
            crate::pull::args(&driver.config.runtime, &subscription.pull_args).unwrap(),
        );
        driver.scope = RemoteScope {
            subscriptions: vec![subscription],
        };
        driver.pull_subscriptions.push(PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: key.clone(),
            subscriber_id,
            cursor: None,
        });

        let v1 = Value::try_from(serde_json::json!({
            "members": [{ "table": "documents", "rowId": "srv1" }],
            "changes": [{ "op": "put", "table": "documents", "rowId": "srv1", "plainHash": "plain:srv1", "fields": { "title": "t", "body": "seed" } }],
            "crdt": [],
            "result": null,
            "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
        })).unwrap();
        let pull1 = assemble_result_pull(&mut driver, v1.clone());
        driver.store().remote_page_write(&pull1).unwrap();
        let local_id = driver
            .store()
            .id_local_read("documents", "srv1")
            .unwrap()
            .expect("the first pull materializes the disclosed row");
        if let Some(active) = driver
            .pull_subscriptions
            .iter_mut()
            .find(|active| active.key == key)
        {
            active.last_result = Some(FunctionResult::Value(v1));
        }

        let v2 = Value::try_from(serde_json::json!({
            "members": [],
            "changes": [{ "op": "put", "table": "documents", "rowId": "srv1", "plainHash": "plain:srv1", "fields": { "title": "t", "body": "seed" } }],
            "crdt": [],
            "result": null,
            "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
        })).unwrap();
        let pull2 = assemble_result_pull(&mut driver, v2);
        assert!(
            pull2.members.is_empty(),
            "the re-pull discloses the row only through the result channel",
        );
        driver.store().remote_page_write(&pull2).unwrap();

        let page = driver
            .store()
            .doc_page_read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap();
        let docs = storage::testkit::parse_docs(&page);
        assert!(
            docs.iter()
                .any(|doc| doc["_id"].as_str() == Some(&local_id)),
            "a result-channel-only re-pull must retain the disclosed row instead of deleting it",
        );
    }

    #[tokio::test]
    async fn an_emptied_store_reaccepts_a_delivered_change_its_memory_still_calls_accepted() {
        let store = documents_crdt_store("remote-emptied-store-reaccept.db");
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let subscription = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({ "id": "srv1" }),
            result_cache_key: Some("documents:read:srv1".to_owned()),
            cursor: None,
        };
        let key = super::remote_subscription_key(&subscription).unwrap();
        let subscriber_id = driver.base.subscribe(
            crate::protocol::pull_function().unwrap().into_udf_path(),
            crate::pull::args(&driver.config.runtime, &subscription.pull_args).unwrap(),
        );
        driver.scope = RemoteScope {
            subscriptions: vec![subscription],
        };

        let disclosed = Value::try_from(serde_json::json!({
            "members": [{ "table": "documents", "rowId": "srv1" }],
            "changes": [{ "op": "put", "table": "documents", "rowId": "srv1", "plainHash": "plain:srv1", "fields": { "title": "t", "body": "seed" } }],
            "crdt": [],
            "result": null,
            "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
        })).unwrap();
        // The device applied this page, then its store was emptied underneath the live driver — a
        // devtools reset, browser storage clearing, OPFS eviction. Convex delivers only transitions,
        // so the driver is never woken to notice its acceptance now describes data nothing holds.
        driver.pull_subscriptions.push(PullSubscription {
            last_result: Some(FunctionResult::Value(disclosed)),
            last_failed_result: None,
            key,
            subscriber_id,
            cursor: None,
        });

        let repull = Value::try_from(serde_json::json!({
            "members": [],
            "changes": [{ "op": "put", "table": "documents", "rowId": "srv1", "plainHash": "plain:srv1", "fields": { "title": "t", "body": "seed" } }],
            "crdt": [],
            "result": null,
            "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
        })).unwrap();
        let pull = assemble_result_pull(&mut driver, repull.clone());
        assert_eq!(
            pull.projections.len(),
            1,
            "an emptied store must re-accept a delivered change its memory still calls accepted",
        );

        driver.store().remote_page_write(&pull).unwrap();
        let local_id = driver
            .store()
            .id_local_read("documents", "srv1")
            .unwrap()
            .expect("the re-accepted change restores the server id mapping");
        assert!(
            driver
                .store()
                .doc_read("documents", &local_id)
                .unwrap()
                .is_some(),
            "the re-accepted change rematerializes the row the result channel discloses",
        );

        let steady = assemble_result_pull(&mut driver, repull);
        assert_eq!(
            steady.projections.len(),
            0,
            "acceptance derived from the store still skips a change the store already holds",
        );
    }

    fn undisclosed_member_driver(
        name: &str,
    ) -> (
        RemoteDriver<TraceTransport, Arc<storage::EmbeddedStore>, SystemRemoteClock>,
        String,
    ) {
        let store = documents_crdt_store(name);
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            store,
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let subscription = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({ "id": "srv1" }),
            result_cache_key: Some("documents:read:srv1".to_owned()),
            cursor: None,
        };
        let key = super::remote_subscription_key(&subscription).unwrap();
        let subscriber_id = driver.base.subscribe(
            crate::protocol::pull_function().unwrap().into_udf_path(),
            crate::pull::args(&driver.config.runtime, &subscription.pull_args).unwrap(),
        );
        driver.scope = RemoteScope {
            subscriptions: vec![subscription],
        };
        driver.pull_subscriptions.push(PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: key.clone(),
            subscriber_id,
            cursor: None,
        });
        (driver, key)
    }

    /// A page whose deployment discloses a member the page carries nothing for.
    fn undisclosed_member_page() -> Value {
        Value::try_from(serde_json::json!({
            "members": [{ "table": "documents", "rowId": "srv1" }],
            "changes": [],
            "crdt": [],
            "result": null,
            "resultRows": [],
        }))
        .unwrap()
    }

    fn desync_error() -> storage::StorageError {
        storage::StorageError::Desync {
            table: "documents".to_owned(),
            row_id: "srv1".to_owned(),
        }
    }

    #[tokio::test]
    async fn a_page_that_cannot_resolve_its_own_disclosure_fails_at_the_write_site() {
        let (mut driver, _key) = undisclosed_member_driver("remote-page-commit-invariant.db");
        let pull = assemble_result_pull(&mut driver, undisclosed_member_page());
        let error = driver.store().remote_page_write(&pull).unwrap_err();
        assert!(
            matches!(error, storage::StorageError::Desync { .. }),
            "an unresolvable disclosure is its own failure, not a generic storage fault: {error}",
        );
        assert_eq!(error.code(), "EMBEDDED_DESYNC");
        let message = error.to_string();
        assert!(
            message.contains("documents") && message.contains("srv1"),
            "the violation names the table and row id it was created for: {message}",
        );
        assert!(
            driver
                .store()
                .id_local_read("documents", "srv1")
                .unwrap()
                .is_none(),
            "the violating page rolled back instead of committing a replica it cannot read",
        );
    }

    #[tokio::test]
    async fn a_repeat_page_commit_violation_becomes_the_embedded_desync_failure_state() {
        let (mut driver, key) = undisclosed_member_driver("remote-page-commit-desync.db");
        let value = undisclosed_member_page();
        let page = crate::pull::decode(value.clone()).unwrap();
        let pending = driver
            .prepare_remote_write(&page, Vec::new(), FunctionResult::Value(value), &key)
            .unwrap();
        driver.remote_write_active = Some(ActiveRemoteWrite {
            future: Box::pin(async { Ok(empty_pull_result()) }),
            pending,
        });
        let first = driver
            .complete_remote_write(Err(desync_error()))
            .await
            .unwrap();
        assert_eq!(
            first.pull_error, None,
            "a first violation recovers instead of reporting a failure state",
        );
        assert!(
            driver.remote_write_pending.contains_key(&key),
            "recovery reprocesses the delivered result against the store",
        );
        assert!(
            driver
                .pull_subscriptions
                .iter()
                .all(|active| active.last_result.is_none()),
            "recovery drops the in-memory acceptance the reprocess must not consult",
        );

        let pending = driver.remote_write_pending.remove(&key).unwrap();
        driver.remote_write_active = Some(ActiveRemoteWrite {
            future: Box::pin(async { Ok(empty_pull_result()) }),
            pending,
        });
        let repeat = driver
            .complete_remote_write(Err(desync_error()))
            .await
            .unwrap();
        assert_eq!(repeat.pull_diagnostics, 1);
        assert_eq!(
            repeat.pull_error.as_deref(),
            Some(format!("EMBEDDED_DESYNC: {}", desync_error()).as_str()),
            "a repeat violation is carried on the tick as the pull lane's first failure",
        );
    }

    #[tokio::test]
    async fn a_membership_exit_is_not_reported_as_a_push() {
        let (mut driver, key) = undisclosed_member_driver("remote-exit-is-not-a-push.db");
        let value = undisclosed_member_page();
        let page = crate::pull::decode(value.clone()).unwrap();
        let pending = driver
            .prepare_remote_write(&page, Vec::new(), FunctionResult::Value(value), &key)
            .unwrap();
        driver.remote_write_active = Some(ActiveRemoteWrite {
            future: Box::pin(async { Ok(empty_pull_result()) }),
            pending,
        });

        let tick = driver
            .complete_remote_write(Ok(storage::RemotePageWriteResult {
                projection_deleted: 3,
                ..empty_pull_result()
            }))
            .await
            .unwrap();

        assert_eq!(tick.pull_snapshots, 1);
        assert_eq!(tick.push_accepted, 0);
        assert_eq!(
            tick.pushed, 0,
            "projections swept out of a narrowed membership set are pull work, not pushes",
        );
    }

    #[tokio::test]
    async fn crdt_rows_a_page_applied_are_not_reported_as_received_messages() {
        let (mut driver, key) = undisclosed_member_driver("remote-crdt-is-not-ingress.db");
        let value = undisclosed_member_page();
        let page = crate::pull::decode(value.clone()).unwrap();
        let crdt = vec![PreparedCrdt {
            change: Some(storage::RemoteCrdtChange {
                table: "documents".to_owned(),
                document_id: "srv1".to_owned(),
                field: "body".to_owned(),
                kind: storage::CrdtFieldKind::Text,
                epoch: 0,
                checkpoint: None,
                effects: Vec::new(),
                accepted_cursor: Some("cursor-1".to_owned()),
            }),
        }];
        let pending = driver
            .prepare_remote_write(&page, crdt, FunctionResult::Value(value), &key)
            .unwrap();
        driver.remote_write_active = Some(ActiveRemoteWrite {
            future: Box::pin(async { Ok(empty_pull_result()) }),
            pending,
        });

        let tick = driver
            .complete_remote_write(Ok(empty_pull_result()))
            .await
            .unwrap();

        assert_eq!(tick.pull_snapshots, 1);
        assert_eq!(
            tick.received, 0,
            "CRDT rows a page write applied are not transport frames the driver received",
        );
    }

    #[tokio::test]
    async fn a_first_point_get_page_materializes_a_non_local_member_with_a_root_skeleton() {
        let store = documents_crdt_store("remote-point-get-first-pull.db");
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        let subscription = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({ "id": "srv1" }),
            result_cache_key: Some("documents:read:srv1".to_owned()),
            cursor: None,
        };
        driver.scope = RemoteScope {
            subscriptions: vec![subscription],
        };

        let value = Value::try_from(serde_json::json!({
            "members": [{ "table": "documents", "rowId": "srv1" }],
            "changes": [{
                "op": "put",
                "table": "documents",
                "rowId": "srv1",
                "plainHash": "plain:srv1",
                "fields": { "title": "t", "body": "seed" },
            }],
            "crdt": [],
            "result": null,
            "resultRows": [{ "path": "", "table": "documents", "rowId": "srv1" }],
        }))
        .unwrap();

        let pull = assemble_result_pull(&mut driver, value);
        assert_eq!(pull.members.len(), 1);
        assert_eq!(
            pull.projections.len(),
            1,
            "first pull discloses the member row"
        );
        driver.store().remote_page_write(&pull).unwrap();
        assert!(
            driver
                .store()
                .id_local_read("documents", "srv1")
                .unwrap()
                .is_some(),
            "the point member materializes on the first pull",
        );
    }

    #[tokio::test]
    async fn a_member_reapplies_its_missing_projection_even_when_the_change_repeats_the_accepted_hash(
    ) {
        let store = documents_crdt_store("remote-member-filtered-projection.db");
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport { trace };
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            transport,
            SystemRemoteClock::default(),
        );
        driver.connected = true;

        let subscription = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({ "id": "srv1" }),
            result_cache_key: None,
            cursor: None,
        };
        let key = super::remote_subscription_key(&subscription).unwrap();
        let subscriber_id = driver.base.subscribe(
            crate::protocol::pull_function().unwrap().into_udf_path(),
            crate::pull::args(&driver.config.runtime, &subscription.pull_args).unwrap(),
        );
        driver.scope = RemoteScope {
            subscriptions: vec![subscription],
        };
        driver.pull_subscriptions.push(PullSubscription {
            last_result: Some(FunctionResult::Value(point_get_page("srv1", false))),
            last_failed_result: None,
            key,
            subscriber_id,
            cursor: None,
        });

        let pull = assemble_result_pull(&mut driver, point_get_page("srv1", true));
        assert_eq!(pull.members.len(), 1, "the page discloses the point member");
        assert_eq!(
            pull.projections.len(),
            1,
            "a member edge keeps its projection even when the change repeats the accepted plain hash",
        );

        driver.store().remote_page_write(&pull).unwrap();
        assert!(
            driver
                .store()
                .id_local_read("documents", "srv1")
                .unwrap()
                .is_some(),
            "the disclosed member materializes locally instead of wedging the page",
        );

        let steady = assemble_result_pull(&mut driver, point_get_page("srv1", true));
        assert_eq!(
            steady.projections.len(),
            0,
            "once the member is disclosed locally the unchanged projection stays filtered",
        );

        let local_id = driver
            .store()
            .id_local_read("documents", "srv1")
            .unwrap()
            .expect("the member keeps its local id mapping");
        driver
            .store()
            .commit(
                storage::WriteBatch {
                    deletes: vec![storage::DeleteIn {
                        table: "documents".to_owned(),
                        id: local_id.clone(),
                    }],
                    ..storage::WriteBatch::default()
                },
                &storage::CommitOptions::default(),
            )
            .unwrap();
        assert_eq!(
            driver.store().doc_read("documents", &local_id).unwrap(),
            None
        );
        assert_eq!(
            driver.store().id_local_read("documents", "srv1").unwrap(),
            Some(local_id),
            "an optimistic local deletion keeps the server id mapping until settlement",
        );

        let after_local_delete = assemble_result_pull(&mut driver, point_get_page("srv1", true));
        assert_eq!(
            after_local_delete.projections.len(),
            1,
            "a still-authoritative member must restore its missing projection so a co-delivered CRDT state can apply",
        );
    }

    /// A clock that fails every read with one permanent storage fault, so a pull that has already
    /// decoded its page still fails inside `prepare_remote_write`.
    struct FailingClock(fn() -> storage::StorageError);

    impl crate::RemoteClock for FailingClock {
        fn monotonic_ms(&self) -> u64 {
            0
        }

        fn now_ms(&self) -> RemoteResult<i64> {
            Err(RemoteError::Storage((self.0)()))
        }
    }

    fn pull_lane_driver<C: crate::RemoteClock>(
        name: &str,
        clock: C,
    ) -> (
        RemoteDriver<TraceTransport, Arc<storage::EmbeddedStore>, C>,
        String,
    ) {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            documents_crdt_store(name),
            TraceTransport { trace },
            clock,
        );
        driver.connected = true;
        let subscription = RemoteSubscription {
            pull_fn: "documents:read".to_owned(),
            pull_args: serde_json::json!({ "id": "srv1" }),
            result_cache_key: Some("documents:read:srv1".to_owned()),
            cursor: None,
        };
        let key = super::remote_subscription_key(&subscription).unwrap();
        let subscriber_id = driver.base.subscribe(
            crate::protocol::pull_function().unwrap().into_udf_path(),
            crate::pull::args(&driver.config.runtime, &subscription.pull_args).unwrap(),
        );
        driver.scope = RemoteScope {
            subscriptions: vec![subscription],
        };
        driver.pull_subscriptions.push(PullSubscription {
            last_result: None,
            last_failed_result: None,
            key: key.clone(),
            subscriber_id,
            cursor: None,
        });
        (driver, key)
    }

    fn empty_pull_page() -> Value {
        Value::try_from(serde_json::json!({
            "members": [],
            "changes": [],
            "crdt": [],
            "result": null,
            "resultRows": [],
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn a_permanent_storage_pull_failure_reports_the_stores_own_code() {
        let (mut driver, key) = pull_lane_driver(
            "remote-pull-storage-code.db",
            FailingClock(|| storage::StorageError::Clock),
        );

        let tick = driver
            .enqueue_pull_result(FunctionResult::Value(empty_pull_page()), &key)
            .await
            .unwrap();

        assert_eq!(
            tick.pull_error.as_deref(),
            Some(format!("EMBEDDED_STORAGE: {}", storage::StorageError::Clock).as_str()),
        );
    }

    #[tokio::test]
    async fn a_permanent_pull_function_failure_settles_under_the_replication_residual() {
        let (mut driver, key) =
            pull_lane_driver("remote-pull-residual-code.db", SystemRemoteClock::default());

        let tick = driver
            .enqueue_pull_result(FunctionResult::ErrorMessage("boom".to_owned()), &key)
            .await
            .unwrap();

        assert!(
            tick.pull_error
                .as_deref()
                .is_some_and(|error| error.starts_with("EMBEDDED_REPLICATION: ")),
            "{:?}",
            tick.pull_error,
        );
    }

    #[test]
    fn a_narrower_storage_code_wins_over_the_replication_residual() {
        let pre_baseline = || storage::StorageError::PreBaselineStore {
            found: 1,
            minimum: 2,
        };

        assert_eq!(
            RemoteError::Storage(pre_baseline()).describe(),
            format!("EMBEDDED_PRE_BASELINE_STORE: {}", pre_baseline()),
            "the inner storage error renders without this type's own `storage error: ` prefix",
        );
    }

    #[tokio::test]
    async fn a_full_hosted_window_holds_before_the_durable_queue_is_consulted() {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let store = test_store("remote-window-full.db");
        // A durable front that does not match the hosted window: without the capacity check this
        // prefix would read as diverged and retire the window.
        store
            .remote_push_envelope_write("front", 0, &replay_envelope_json("front", 0), 1)
            .unwrap();
        let mut driver = RemoteDriver::open_with_store(
            RemoteConfig::new("https://example.convex.cloud".parse().unwrap()),
            Arc::clone(&store),
            TraceTransport { trace },
            SystemRemoteClock::default(),
        );
        driver.connected = true;
        let mut senders = Vec::new();
        for index in 0..super::REPLAY_INFLIGHT_LIMIT {
            let id = format!("hosted-{index}");
            let seq = index as i64 + 1;
            let (send, result) = oneshot::channel();
            senders.push(send);
            driver.inflight_remote_push.push_back(InflightRemotePush {
                kind: InflightRemotePushKind::Mutation {
                    acknowledgements: Vec::new(),
                    envelope: Box::new(
                        crate::push::decode_envelope(&replay_envelope_json(&id, seq)).unwrap(),
                    ),
                },
                result,
            });
        }

        let tick = driver.dispatch_ready_remote_pushes().await.unwrap();

        assert_eq!(tick.push_attempted, 0);
        assert!(
            !driver.replay_lane.is_discarding(),
            "a full window holds its place instead of reading a prefix it has no room for",
        );
    }
}
