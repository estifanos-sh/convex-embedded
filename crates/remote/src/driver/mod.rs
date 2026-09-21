use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    time::Duration,
};

use convex::base_client::{BaseConvexClient, FunctionResult};
use storage::PushEnvelope;
use tokio::sync::{mpsc, oneshot};

use crate::{
    config::RemoteConfig,
    push::ReplicaId,
    store::{RemoteClock, RemoteStore, RemoteStoreFuture},
    transport::RemoteTransport,
    upload,
    upload::RemoteUploader,
    RemoteError, RemotePending, RemoteResult, RemoteTick,
};
#[cfg(test)]
use std::sync::{Arc, Mutex};

mod actor;
mod dispatch;
mod history;
mod progress;
pub(crate) mod session;
mod subscription;
mod uploads;
mod verdict;

use dispatch::Pushes;
use history::History;
use session::Session;
use subscription::Subscriptions;
use uploads::Uploads;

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

pub struct RemoteDriver<T: RemoteTransport, S, C, U> {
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
    /// the local manifest at dispatch (see [`Pushes::refresh_merge_witnesses`]), so the retry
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
    envelope: Box<PushEnvelope>,
    /// Sent straight to the replicated mutation, which replays and settles it in one hosted call.
    /// A direct call that fails rolled its replay back and settled nothing; the push endpoint then
    /// replays it again under a call that survives the failure and settles it.
    direct: bool,
    request_id: convex_sync_types::SessionRequestSeqNumber,
    result: oneshot::Receiver<FunctionResult>,
    /// Monotonic milliseconds at dispatch, so a settlement can report its hosted round trip.
    sent_at: u64,
    /// The consumed sequence the request carried; a settled push has reported it.
    consumed_seq: i64,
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

/// A page write the store is applying. The page itself went into the future; what stays is what
/// its completion settles on the driver.
struct ActiveRemoteWrite {
    future: RemoteStoreFuture<storage::RemotePageWriteResult>,
    pull_changes: usize,
    result: Option<FunctionResult>,
    subscription: String,
}

#[cfg(not(target_arch = "wasm32"))]
type DefaultRemoteUploader = upload::HttpRemoteUploader;
#[cfg(target_arch = "wasm32")]
type DefaultRemoteUploader = upload::UnavailableRemoteUploader;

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
        let store_writes_before = store.jobs().writes;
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

    fn pushes(&mut self) -> Pushes<'_, T, S, C, U> {
        Pushes { driver: self }
    }

    fn subscriptions(&mut self) -> Subscriptions<'_, T, S, C, U> {
        Subscriptions { driver: self }
    }

    fn history(&mut self) -> History<'_, T, S, C, U> {
        History { driver: self }
    }

    fn uploads(&mut self) -> Uploads<'_, T, S, C, U> {
        Uploads { driver: self }
    }

    fn session(&mut self) -> Session<'_, T, S, C, U> {
        Session { driver: self }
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
        let store_jobs_before = self.store.jobs().count;
        let mut tick = RemoteTick::default();
        tick.sent += self.session().ensure_connected().await?;

        if local_progress && !should_yield() {
            let started = self.clock.monotonic_ms();
            tick.merge(self.uploads().drain().await?);
            tick.hosted_wait_ms += self.clock.monotonic_ms().saturating_sub(started);
        }
        if !should_yield() {
            let started = self.clock.monotonic_ms();
            tick.merge(self.subscriptions().ensure_live().await?);
            tick.hosted_wait_ms += self.clock.monotonic_ms().saturating_sub(started);
        }
        if should_yield() {
            tick.sent += self.session().flush_outbound().await?;
            return self.released(tick, store_jobs_before);
        }

        for _ in 0..RECEIVE_DRAIN_LIMIT {
            let started = self.clock.monotonic_ms();
            let received = self
                .session()
                .receive_once_with_timeout(Duration::from_millis(0))
                .await?;
            let received_message = remote_tick_should_drain_more(&received);
            tick.merge(received);
            tick.receive_ms += self.clock.monotonic_ms().saturating_sub(started);
            // Plan before yielding, not after: a subscription result that landed while a push
            // was in flight is only planned here, and a settlement that has just emptied the
            // window is what lets its page write start. A turn that yielded between the two left
            // the result unplanned with nothing left on the wire to wake the next turn.
            self.settle_dispatch_plan(&mut tick, WriteAdmission::Next)
                .await?;
            if should_yield() || !received_message {
                break;
            }
        }

        tick.merge(self.drive_remote_write(WriteAdmission::Next).await?);

        // This is the host path a browser uses, and it never sends `DocPush`. Release the rebase
        // wait here as well, then resume the retained envelope in the same turn: otherwise a wait
        // whose witness can no longer move leaves `pending.mutations` climbing with no settlement.
        if self.replay_lane.is_waiting_for_remote_write() {
            self.pushes().release_unsatisfiable_rebase_wait();
            if !should_yield() && !self.replay_lane.is_waiting_for_remote_write() {
                tick.merge(self.pushes().dispatch_ready().await?);
            }
        }

        if !self.pushes().has_pending()? {
            self.pushes().dispatch_progress(true)?;
        }

        tick.sent += self.session().flush_outbound().await?;
        self.released(tick, store_jobs_before)
    }

    async fn pull_with_receive_interruptible<F>(
        &mut self,
        should_yield: &mut F,
    ) -> RemoteResult<RemoteTick>
    where
        F: FnMut() -> bool,
    {
        let store_jobs_before = self.store.jobs().count;
        let mut tick = RemoteTick::default();
        tick.sent += self.session().ensure_connected().await?;
        if !should_yield() {
            tick.merge(self.uploads().drain().await?);
        }
        if !should_yield() {
            tick.merge(
                self.pushes()
                    .after_remote_write_interruptible(should_yield)
                    .await?,
            );
        }
        if !should_yield() {
            tick.merge(self.subscriptions().ensure_live().await?);
        }
        if should_yield() {
            return self.released(tick, store_jobs_before);
        }
        tick.merge(self.drain_ready_messages(should_yield).await?);
        tick.merge(self.drive_remote_write(WriteAdmission::Next).await?);
        self.released(tick, store_jobs_before)
    }

    /// The tick a pull returns: its store jobs counted and the carried work merged in.
    fn released(
        &mut self,
        mut tick: RemoteTick,
        store_jobs_before: usize,
    ) -> RemoteResult<RemoteTick> {
        self.record_store_jobs(&mut tick, store_jobs_before);
        self.tick_release(&mut tick)?;
        Ok(tick)
    }

    fn record_store_jobs(&self, tick: &mut RemoteTick, before: usize) {
        tick.store_jobs += self.store.jobs().count.saturating_sub(before);
    }

    fn pending_read(&self) -> RemoteResult<RemotePending> {
        let durable = self.store.remote().pending().read()?;
        let mut scope = BTreeSet::new();
        let mut refused = 0;
        for subscription in &self.scope.subscriptions {
            let key = remote_subscription_key(subscription)?;
            let active = self
                .pull_subscriptions
                .iter()
                .find(|active| active.key == key);
            if active.is_some_and(|active| active.last_failed_result.is_some()) {
                refused += 1;
            } else if active.is_none_or(|active| active.last_result.is_none()) {
                scope.insert(key);
            }
        }
        scope.extend(self.scope_pending_removals.iter().cloned());
        scope.extend(self.remote_write_pending.keys().cloned());
        if let Some(active) = &self.remote_write_active {
            scope.insert(active.subscription.clone());
        }
        Ok(RemotePending {
            inflight: self.inflight_remote_push.len(),
            mutations: durable.mutations,
            refused,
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
        let jobs = self.store.jobs();
        tick.store_writes += jobs.writes.saturating_sub(self.store_writes_before);
        self.store_writes_before = jobs.writes;
        tick.store_wait_ms += jobs.wait_ms.saturating_sub(self.store_wait_before);
        self.store_wait_before = jobs.wait_ms;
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

    /// Reached from the wasm binding, which owns an unclaimed driver directly rather than through
    /// a [`RemoteHandle`]; a host-target search for callers will not find that call site.
    pub async fn close(&mut self) -> RemoteResult<()> {
        "ClientClose".clone_into(&mut self.last_close_reason);
        self.pushes().await_progress().await.ok();
        self.subscriptions().clear();
        self.session().flush_outbound().await?;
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
        let persisted = self.store.remote().subscription().list()?;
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

    pub(super) fn observed_result(&self, subscription: &str) -> Option<&FunctionResult> {
        self.remote_write_pending
            .get(subscription)
            .and_then(|pending| pending.result.as_ref())
            .or_else(|| {
                self.remote_write_active
                    .as_ref()
                    .filter(|active| active.subscription == subscription)
                    .and_then(|active| active.result.as_ref())
            })
            .or_else(|| {
                self.pull_subscriptions
                    .iter()
                    .find(|active| active.key == subscription)
                    .and_then(|active| active.last_result.as_ref())
            })
    }

    fn replica(&self) -> RemoteResult<ReplicaId> {
        ReplicaId::decode(self.store.replica().id()?)
            .ok_or_else(|| RemoteError::Protocol("the store has no replica identity".to_owned()))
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

fn remote_tick_should_drain_more(tick: &RemoteTick) -> bool {
    tick.received > 0 || tick.rows_applied > 0 || tick.pull_changes_applied > 0
}

/// A Convex timestamp as the store's logical clock: milliseconds with sub-millisecond precision,
/// which keeps every distinct commit distinct well within `f64`.
fn server_ts_ms(ts: convex_sync_types::Timestamp) -> f64 {
    let nanos = i64::try_from(u64::from(ts)).unwrap_or(i64::MAX);
    crate::codec::Number::encode(nanos) / 1_000_000.0
}

#[cfg(test)]
mod tests;
