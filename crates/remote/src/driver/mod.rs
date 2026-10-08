use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    future::Future as _,
    task::Poll,
    time::Duration,
};

use futures_channel::oneshot;
use futures_util::future::{select, Either};

use crate::channel::{self, Receiver, Sender};

use crate::{
    config::RemoteConfig,
    fields::Fields,
    store::{RemoteClock, RemoteStore},
    transport::{RemoteTransport, TransportEvent},
    upload::RemoteUploader,
    RemoteError, RemotePending, RemoteResult, RemoteTick,
};

#[cfg(feature = "testkit")]
pub mod dispatch;
#[cfg(feature = "testkit")]
pub mod exit;
#[cfg(feature = "testkit")]
pub mod history;
#[cfg(feature = "testkit")]
pub mod rows;
#[cfg(feature = "testkit")]
pub mod session;
#[cfg(feature = "testkit")]
pub mod subscription;
#[cfg(feature = "testkit")]
pub mod uploads;
#[cfg(feature = "testkit")]
pub mod verdict;
seam! {
mod dispatch;
mod exit;
mod history;
pub(crate) mod rows;
pub(crate) mod session;
mod subscription;
mod uploads;
mod verdict;
}
#[cfg(feature = "testkit")]
pub mod testkit;

use dispatch::PushLane;
use exit::ExitSender;
pub use exit::{RemoteEnd, RemoteExit};
use rows::RowsLane;
use session::Session;
use subscription::PullLane;
use uploads::Uploads;

/// Settled rows one turn reads to release, so a turn's store job stays bounded.
const SETTLED_BATCH: usize = 256;

const RECEIVE_DRAIN_LIMIT: usize = 4;
const REPLAY_INFLIGHT_LIMIT: usize = RECEIVE_DRAIN_LIMIT;
const UPLOAD_DRAIN_LIMIT: usize = 4;
/// How long the push lane stays idle before a standalone consumed-progress report is sent. Every
/// push carries the sequence itself, so a report only prunes what the last push left behind.
const PROGRESS_IDLE_MS: u64 = 1_000;
const MAX_CHECKPOINT_CHUNK_BYTES: usize = storage::WIRE_BLOB_CHUNK_BYTES;
/// How many merge history pulls a single page may hold open at once. Serially a page costs one
/// hosted round trip per field, so a fresh replica's first pull could not finish inside any tick.
const MAX_CONCURRENT_HISTORY_REQUESTS: usize = 8;
const RECONNECT_RETRY_DELAY: Duration = Duration::from_millis(250);

/// The pull subscription a client publishes (§11 D3): the query `fn(args)` the server re-runs to
/// authorize, scope, and pull initial state. The server, not the client, computes each read-set, so the
/// client publishes exact query descriptors rather than a client-computed range.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteSubscription {
    /// The `FunctionReference` path of the app query the server re-runs for this subscription.
    pub pull_fn: String,
    /// The query's args after validator-derived local ids have been translated to hosted ids.
    pub pull_args: serde_json::Value,
    /// TS-authoritative retained-result cache key (Cut 7 §1/§14), stored verbatim by the pull apply.
    pub result_cache_key: String,
    pub cursor: Option<RemoteCursor>,
    /// Where the device pinned the query's page end, as `{ boundary }`: past the boundary row, or
    /// at the end of the range for a `null` one. The deployment's page ends there too. It is no
    /// part of the entry's key: a pin that moves re-opens the entry's pages in place.
    pub end: Option<serde_json::Value>,
}

impl RemoteSubscription {
    /// Whether held pages can serve this query: an unpaginated query, or a page of any whole
    /// number of rows, which the deployment opens in pieces. A later page opens after the held
    /// page its cursor continues. Any other entry is refused.
    #[must_use]
    pub fn paged(&self) -> bool {
        let Some(pagination) = self.pull_args.get("paginationOpts") else {
            return true;
        };
        pagination
            .get("numItems")
            .and_then(serde_json::Value::as_f64)
            .is_some_and(|rows| rows.fract() == 0.0 && rows >= 1.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCursor {
    pub path: String,
    pub boundary: serde_json::Value,
}

/// A change to the hosted query subscriptions a host publishes: the subscriptions it took on and
/// those it let go since its last write. A new actor holds none, so its first write holds every
/// subscription; a subscription held again replaces the one held under its key.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteScope {
    pub hold: Vec<RemoteSubscription>,
    pub release: Vec<RemoteSubscription>,
}

impl RemoteScope {
    pub fn decode(json: &str) -> RemoteResult<Self> {
        Self::fields(json).map_err(|error| match error {
            RemoteError::Protocol(message) => {
                RemoteError::Command(format!("scope was not a scope: {message}"))
            }
            other => other,
        })
    }

    fn fields(json: &str) -> RemoteResult<Self> {
        let mut scope = Fields::open(Fields::parse(json, "scope")?, "scope")?;
        Ok(Self {
            hold: Self::subscriptions(scope.array("hold")?)?,
            release: Self::subscriptions(scope.array("release")?)?,
        })
    }

    fn subscriptions(values: Vec<serde_json::Value>) -> RemoteResult<Vec<RemoteSubscription>> {
        values
            .into_iter()
            .map(|value| {
                let mut fields = Fields::open(value, "subscription")?;
                Ok(RemoteSubscription {
                    pull_fn: fields.string("fn")?,
                    pull_args: fields.required("args")?,
                    result_cache_key: fields.string("resultCacheKey")?,
                    cursor: fields
                        .optional("cursor")
                        .map(|cursor| {
                            let mut cursor = Fields::open(cursor, "cursor")?;
                            Ok::<_, RemoteError>(RemoteCursor {
                                path: cursor.string("path")?,
                                boundary: cursor.required("boundary")?,
                            })
                        })
                        .transpose()?,
                    end: fields.optional("end"),
                })
            })
            .collect()
    }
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

seam! {
pub(crate) enum RemoteCommand {
    /// Only a native host's pull sends this: a browser host drives the actor frame by frame with
    /// `PullReady` and never awaits a convergence pull.
    #[cfg(not(target_arch = "wasm32"))]
    PullOnce {
        response: oneshot::Sender<RemoteResult<RemoteTick>>,
    },
    PullReady {
        local_progress: bool,
        response: oneshot::Sender<RemoteResult<RemoteTick>>,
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
}

seam! {
/// Host end of a resident actor.
///
/// Every operation is a command the running driver serializes against its own socket work, so a
/// host holding this never borrows the driver and never has to own an executor of its own.
#[derive(Clone)]
pub struct RemoteHandle {
    commands: Sender<RemoteCommand>,
    exit: RemoteEnd,
}
}

impl RemoteHandle {
    /// One convergence pull: waits on the deployment for what the scope owes.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn pull_once(&self) -> RemoteResult<RemoteTick> {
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

    pub async fn identity(&self) -> RemoteResult<String> {
        self.request(|response| RemoteCommand::Identity { response })
            .await
    }

    pub async fn close(&self) -> RemoteResult<()> {
        self.request(|response| RemoteCommand::Close { response })
            .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn scope_write(&self, scope: RemoteScope) -> RemoteResult<()> {
        self.request(|response| RemoteCommand::ScopeWrite { scope, response })
            .await
    }

    /// Queue a scope write for a host with no executor of its own to await on.
    ///
    /// Writes reach the actor in the order they were queued, so the actor applying one a turn
    /// later is the same observable result as awaiting it; only an actor that has ended refuses
    /// it, and the host then writes its whole scope to the actor that replaces it.
    pub fn queue_scope_write(&self, scope: RemoteScope) -> RemoteResult<()> {
        let (response, _) = oneshot::channel();
        self.commands
            .try_send(RemoteCommand::ScopeWrite { scope, response })
            .map_err(|_| {
                self.exit
                    .read()
                    .map_or(RemoteError::Closed, RemoteError::Exited)
            })
    }

    async fn exited(&self) -> RemoteError {
        self.exit.error(self.commands.closed()).await
    }

    /// A trapped wasm actor neither answers nor drops a command it holds, so the reply races the
    /// exit its panic hook published.
    async fn request<T, B>(&self, build: B) -> RemoteResult<T>
    where
        B: FnOnce(oneshot::Sender<RemoteResult<T>>) -> RemoteCommand,
    {
        let (response, result) = oneshot::channel();
        let reply = async {
            self.commands.send(build(response)).await.ok()?;
            result.await.ok()
        };
        match select(std::pin::pin!(reply), std::pin::pin!(self.exit.published())).await {
            Either::Left((Some(reply), _)) => reply,
            _ => Err(self.exited().await),
        }
    }
}

seam! {
/// Whether a drive loop may start the next queued remote write once the active one completes.
///
/// Scoped lexically rather than remembered on the driver: the restore cannot be skipped, and
/// `start_next_write` reads the admission its caller passed instead of a field some other
/// call path may have left set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WriteAdmission {
    /// The next queued write starts as soon as the lane is free.
    Next,
    /// A replay is waiting behind the active write. Finish it and stop: otherwise the whole
    /// queued remote-write backlog drains first and the replay starves behind it.
    ActiveOnly,
}
}

enum ActorEvent {
    Command(Option<RemoteCommand>),
    RemoteWrite(Result<storage::RemotePageWriteResult, storage::StorageError>),
    Transport(RemoteResult<TransportEvent>),
}

seam! {
pub struct RemoteDriver {
    /// The command stream [`Self::run`] consumes; [`Self::handle`] feeds it.
    commands: Receiver<RemoteCommand>,
    handle: RemoteHandle,
    exit: ExitSender,
    session: Session,
    pushes: PushLane,
    subscriptions: PullLane,
    rows: RowsLane,
    uploads: Uploads,
    /// The `pending` the observer was last shown. The watchdog's lane arm hangs off `pending`, and
    /// `has_observable_progress` deliberately ignores it, so an actor that settles its last work
    /// quietly would otherwise leave a healthy idle client looking wedged.
    last_observed_pending: Option<RemotePending>,
    store_writes_before: usize,
    store_wait_before: u64,
    /// Monotonic start of the actor turn whose tick is being built, if one is open.
    turn_started_at: Option<u64>,
    attempts_checked: bool,
    /// Set while a page write lost to a crash leaves replay fenced: until the scope is written
    /// and every held query's page has landed again.
    fenced: bool,
    /// When the host was last asked to wake the actor for a refused page or failed entry due
    /// again.
    retry_wake: Option<u64>,
    /// Whether rows applied settlements wrote may still wait to leave the device: set by every
    /// settlement, and from the start, since a store reopened may hold some.
    settled_waiting: bool,
    scope_written: bool,
    /// Set once this store instance could not report a commit's outcome. Its reads may reflect a
    /// commit that never reached disk, so nothing derived from them, progress included, is sent.
    indeterminate: bool,
}
}

impl RemoteDriver {
    fn require_attempts_resolved(&mut self) -> RemoteResult<()> {
        if self.attempts_checked {
            return Ok(());
        }
        self.rows.restore(&self.session, &mut self.subscriptions)?;
        let resolutions = self.session.store.read(|store| {
            let mut resolutions = Vec::new();
            let mut after = String::new();
            while let Some(attempt) = store.remote().page().attempt().list(&after, 1)?.pop() {
                after.clone_from(&attempt.subscription);
                let resolution = store
                    .remote()
                    .page()
                    .attempt()
                    .resolve(&attempt.subscription)?;
                resolutions.push((attempt.subscription, resolution));
            }
            Ok(resolutions)
        })?;
        for (subscription, resolution) in resolutions {
            if resolution != Some(storage::RemotePageAttemptResolution::NotApplied) {
                continue;
            }
            if let Some(page_id) = RowsLane::page_id(&subscription) {
                self.rows
                    .discard(&self.session, &mut self.subscriptions, page_id)?;
                // Replay waits until every held query's page is written again.
                self.fenced = true;
            }
        }
        self.attempts_checked = true;
        Ok(())
    }

    #[must_use]
    pub fn open(
        config: RemoteConfig,
        store: impl RemoteStore + Send + 'static,
        transport: impl RemoteTransport + Send + 'static,
        clock: impl RemoteClock + Send + 'static,
        uploader: impl RemoteUploader + Send + 'static,
    ) -> Self {
        let store_writes_before = store.jobs().writes;
        let (sender, commands) = channel::unbounded();
        let (exit, exit_receiver) = ExitSender::new();
        Self {
            commands,
            handle: RemoteHandle {
                commands: sender,
                exit: exit_receiver,
            },
            exit,
            session: Session::new(
                config,
                Box::new(store),
                Box::new(transport),
                Box::new(clock),
            ),
            pushes: PushLane::default(),
            subscriptions: PullLane::default(),
            rows: RowsLane::default(),
            uploads: Uploads::new(Box::new(uploader)),
            last_observed_pending: None,
            store_writes_before,
            store_wait_before: 0,
            turn_started_at: None,
            attempts_checked: false,
            fenced: false,
            retry_wake: None,
            settled_waiting: true,
            scope_written: false,
            indeterminate: false,
        }
    }

    /// Run one browser-owned background pull step.
    ///
    /// Browser/WASM enters this actor when the transport host reports queued websocket ingress.
    /// It drains only that signaled ingress and never schedules a convergence poll. A resident
    /// actor cannot afford the convergence wait [`Self::pull_interruptible`] takes: a turn parked
    /// for the operation timeout on one query result starves the actor's whole event loop,
    /// including the socket ingress that result arrives on and every command behind it.
    ///
    /// `local_progress` is the caller's claim that something happened locally since the last turn
    /// that could have queued an upload. `false` skips the upload lane entirely — the lane takes
    /// an `embedded:upload` round trip plus the uploader's own transfer, so an actor turn woken
    /// purely by socket ingress must not be made to wait on it. It is honoured only here: the
    /// plain [`RemoteCommand::PullOnce`] command every non-browser host sends runs
    /// [`Self::pull_interruptible`], which is not a resident actor's event loop and so drains
    /// uploads unconditionally. That is why the native and mobile bindings can discard the flag
    /// without dropping upload work.
    pub(crate) async fn pull_ready_interruptible<F>(
        &mut self,
        local_progress: bool,
        should_yield: F,
    ) -> RemoteResult<RemoteTick>
    where
        F: FnMut() -> bool,
    {
        self.require_attempts_resolved()?;
        let store_jobs_before = self.session.store.jobs().count;
        let mut tick = RemoteTick::default();
        if let Err(error) = self
            .ready_turn(&mut tick, local_progress, should_yield)
            .await
        {
            // What the turn settled before it failed is in the store; the host still observes it.
            self.session.carry_tick(tick);
            return Err(error);
        }
        self.released(tick, store_jobs_before)
    }

    async fn ready_turn<F>(
        &mut self,
        tick: &mut RemoteTick,
        local_progress: bool,
        mut should_yield: F,
    ) -> RemoteResult<()>
    where
        F: FnMut() -> bool,
    {
        tick.sent += self.session.ensure_connected().await?;

        if local_progress && !should_yield() && !self.fenced {
            let started = self.session.clock.monotonic_ms();
            tick.merge(
                self.uploads
                    .drain(&mut self.session, &mut self.pushes)
                    .await?,
            );
            tick.hosted_wait_ms += self.session.clock.monotonic_ms().saturating_sub(started);
        }
        if !should_yield() {
            let started = self.session.clock.monotonic_ms();
            tick.merge(self.rows_sync().await?);
            tick.hosted_wait_ms += self.session.clock.monotonic_ms().saturating_sub(started);
        }
        if should_yield() {
            tick.sent += self.session.flush_outbound().await?;
            return Ok(());
        }

        for _ in 0..RECEIVE_DRAIN_LIMIT {
            let started = self.session.clock.monotonic_ms();
            let received = self
                .session
                .receive_once(&mut self.pushes, Duration::from_millis(0))
                .await?;
            let received_message = remote_tick_should_drain_more(&received);
            tick.merge(received);
            tick.receive_ms += self.session.clock.monotonic_ms().saturating_sub(started);
            // Plan before yielding, not after: a subscription result that landed while a push
            // was in flight is only planned here, and a settlement that has just emptied the
            // window is what lets its page write start. A turn that yielded between the two left
            // the result unplanned with nothing left on the wire to wake the next turn.
            self.settle_dispatch_plan(tick, WriteAdmission::Next)
                .await?;
            if should_yield() || !received_message {
                break;
            }
        }

        tick.merge(self.drive_remote_write(WriteAdmission::Next).await?);

        // Release the rebase wait here as well, then resume the retained envelope in the same
        // turn: otherwise a wait whose witness can no longer move leaves `pending.mutations`
        // climbing with no settlement.
        if !self.fenced && self.pushes.replay.is_waiting_for_remote_write() {
            self.release_unsatisfiable_rebase_wait();
            if !should_yield() && !self.pushes.replay.is_waiting_for_remote_write() {
                tick.merge(self.pushes.dispatch(&mut self.session).await?);
            }
        }

        if !self.fenced && !self.pushes.has_pending(&self.session)? {
            self.pushes.dispatch_progress(&mut self.session, true)?;
        }

        tick.sent += self.session.flush_outbound().await?;
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) async fn pull_interruptible<F>(
        &mut self,
        should_yield: F,
    ) -> RemoteResult<RemoteTick>
    where
        F: FnMut() -> bool,
    {
        self.require_attempts_resolved()?;
        let store_jobs_before = self.session.store.jobs().count;
        let mut tick = RemoteTick::default();
        if let Err(error) = self.pull_turn(&mut tick, should_yield).await {
            self.session.carry_tick(tick);
            return Err(error);
        }
        self.released(tick, store_jobs_before)
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn pull_turn<F>(&mut self, tick: &mut RemoteTick, mut should_yield: F) -> RemoteResult<()>
    where
        F: FnMut() -> bool,
    {
        tick.sent += self.session.ensure_connected().await?;
        if !should_yield() && !self.fenced {
            tick.merge(
                self.uploads
                    .drain(&mut self.session, &mut self.pushes)
                    .await?,
            );
        }
        if !should_yield() {
            tick.merge(self.push_after_remote_write(&mut should_yield).await?);
        }
        if !should_yield() {
            tick.merge(self.rows_sync().await?);
        }
        if should_yield() {
            return Ok(());
        }
        for _ in 0..RECEIVE_DRAIN_LIMIT {
            if should_yield() {
                break;
            }
            let received = self
                .session
                .receive_once(&mut self.pushes, Duration::from_millis(0))
                .await?;
            let should_drain_more = remote_tick_should_drain_more(&received);
            tick.merge(received);
            self.settle_dispatch_plan(tick, WriteAdmission::Next)
                .await?;
            if !should_drain_more || should_yield() {
                break;
            }
        }
        tick.sent += self.session.flush_outbound().await?;
        tick.merge(self.drive_remote_write(WriteAdmission::Next).await?);
        Ok(())
    }

    /// Resume the push lane once the page write a rebase waited on has committed.
    #[cfg(not(target_arch = "wasm32"))]
    async fn push_after_remote_write<F>(&mut self, should_yield: &mut F) -> RemoteResult<RemoteTick>
    where
        F: FnMut() -> bool,
    {
        let mut tick = RemoteTick::default();
        if self.fenced {
            return Ok(tick);
        }
        // The wait only ever clears on a completed page write, and a page write is only queued for
        // a subscription result that differs from the one already observed. Waiting longer cannot
        // produce one, so the pull must be able to conclude the wait is unsatisfiable here.
        self.release_unsatisfiable_rebase_wait();
        if self.pushes.replay.is_waiting_for_remote_write() {
            return Ok(tick);
        }
        tick.merge(self.finish_active_write_before_replay().await?);
        tick.merge(self.pushes.settle(&mut self.session)?);
        // Dispatch owns no state between the settlement write and itself: it re-derives the ready
        // prefix from the durable queue every call, so a turn that stops here leaves the same work
        // for the next one rather than half of it.
        if should_yield() {
            return Ok(tick);
        }
        tick.merge(self.pushes.dispatch(&mut self.session).await?);
        Ok(tick)
    }

    /// The rebase wait is cleared by a completed page write, and a page write is only queued for a
    /// subscription result that differs from the one already observed. Hosted state that stops
    /// moving therefore leaves nothing that can ever clear it, and the push lane stays blocked with
    /// the durable envelope pinned. Release the wait once no ingress is outstanding: waiting longer
    /// cannot produce the page write, and a bounded retry is strictly better than a stuck lane.
    fn release_unsatisfiable_rebase_wait(&mut self) {
        if !self.pushes.replay.is_waiting_for_remote_write() {
            self.pushes.rebased = None;
            return;
        }
        if let Some(rows) = self.pushes.rebased.as_mut() {
            if !rows.is_empty() {
                self.rows.reread(&std::mem::take(rows));
            }
        }
        let has_ingress = self.subscriptions.writes.active.is_some()
            || !self.subscriptions.writes.pending.is_empty()
            || self.rows.unobserved(&self.session)
            || self.rows.rereading();
        if !has_ingress {
            self.pushes.rebased = None;
            self.pushes.replay = self.pushes.replay.release_remote_write_wait();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn finish_active_write_before_replay(&mut self) -> RemoteResult<RemoteTick> {
        if self.subscriptions.writes.active.is_none() {
            return Ok(RemoteTick::default());
        }
        self.drive_remote_write(WriteAdmission::ActiveOnly).await
    }

    /// Takes up what the inbox lists, then starts the next page write.
    async fn queue_changed_results(
        &mut self,
        admission: WriteAdmission,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        match self
            .rows
            .advance(&mut self.session, &mut self.pushes, &mut self.subscriptions)
            .await
        {
            Ok(advanced) => tick.merge(advanced),
            // A socket lost mid re-run leaves the batch listed; the turn after the reconnect
            // takes it up again.
            Err(error) if error.is_transient() => {}
            Err(error) => return Err(error),
        }
        self.subscriptions
            .start_next_write(&self.session, &self.pushes, admission);
        Ok(tick)
    }

    /// Brings the held pages in line with the scope.
    fn rows_sync(&mut self) -> rows::Step<'_, RemoteTick> {
        Box::pin(async move {
            let tick = self
                .rows
                .sync(&mut self.session, &mut self.pushes, &mut self.subscriptions)
                .await?;
            self.subscriptions
                .start_next_write(&self.session, &self.pushes, WriteAdmission::Next);
            self.rows_fence_release();
            Ok(tick)
        })
    }

    /// Lifts the replay fence a lost page write set once the scope is written and every held
    /// query's page has landed again.
    fn rows_fence_release(&mut self) {
        if self.scope_written
            && self.fenced
            && !self.subscriptions.writes.holds(rows::FENCE)
            && self.rows.pending().0 == 0
        {
            self.fenced = false;
        }
    }

    /// The tick a pull returns: its store jobs counted and the carried work merged in.
    fn released(
        &mut self,
        mut tick: RemoteTick,
        store_jobs_before: usize,
    ) -> RemoteResult<RemoteTick> {
        self.session.record_store_jobs(&mut tick, store_jobs_before);
        self.tick_release(&mut tick)?;
        Ok(tick)
    }

    fn pending_read(&self) -> RemoteResult<RemotePending> {
        let durable = self
            .session
            .store
            .read(|store| Ok(store.remote().pending().read()?))?;
        let (waiting, refused) = self.rows.pending();
        let writes = &self.subscriptions.writes;
        Ok(RemotePending {
            inflight: self.pushes.inflight.len(),
            mutations: durable.mutations,
            refused,
            scope: waiting + writes.pending.len() + usize::from(writes.active.is_some()),
            settlements: durable.settlements,
            uploads: durable.uploads,
        })
    }

    /// Finish one tick that is about to leave the driver.
    ///
    /// Carried work is merged ahead of this tick's own, because it happened first and
    /// `RemoteTick::merge` keeps settlements in completion order.
    fn tick_release(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        if !tick.settlements.is_empty() {
            self.settled_waiting = true;
        }
        self.settled_release(tick)?;
        if self.session.carried_tick != RemoteTick::default() {
            let mut carried = std::mem::take(&mut self.session.carried_tick);
            carried.merge(std::mem::take(tick));
            *tick = carried;
        }
        tick.pending = Some(self.pending_read()?);
        let jobs = self.session.store.jobs();
        tick.store_writes += jobs.writes.saturating_sub(self.store_writes_before);
        self.store_writes_before = jobs.writes;
        tick.store_wait_ms += jobs.wait_ms.saturating_sub(self.store_wait_before);
        self.store_wait_before = jobs.wait_ms;
        if let Some(started) = self.turn_started_at.take() {
            tick.turn_ms += self.session.clock.monotonic_ms().saturating_sub(started);
        }
        Ok(())
    }

    /// A refused page or failed entry is asked again when it falls due, which no socket event
    /// announces: the host is asked to wake the actor then.
    fn arm_retry_wake(&mut self) {
        let due = self.rows.next_retry();
        if !self.session.connected || due.is_none() || self.retry_wake == due {
            return;
        }
        let wait = due
            .unwrap_or_default()
            .saturating_sub(self.session.clock.monotonic_ms());
        self.session
            .transport
            .arm_wake(std::time::Duration::from_millis(wait));
        self.retry_wake = due;
    }

    /// Lets the rows applied settlements wrote that no held query lists leave the device, once
    /// every held page has answered at the deployment time the latest results were read at: a
    /// device keeps a row only while a query it holds lists it or its own write to it is pending.
    fn settled_release(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        let Some(latest) = self.session.results_ts else {
            return Ok(());
        };
        let Some(through) = self.rows.answered_through(latest) else {
            return Ok(());
        };
        if !self.settled_waiting
            || self.subscriptions.writes.active.is_some()
            || !self.subscriptions.writes.pending.is_empty()
            || !self.rows.quiet(&self.session)
        {
            return Ok(());
        }
        let now = self.session.clock.now_ms()?;
        let (released, remaining) = self.session.store.write(move |store| {
            Ok(store
                .remote()
                .settled()
                .release(through, SETTLED_BATCH, now)?)
        })?;
        self.settled_waiting = remaining;
        tick.rows_applied += released.committed.len();
        tick.retained_revisions.extend(released.reroots);
        for commit in &released.committed {
            for table in &commit.changed_tables {
                if !tick.changed_tables.contains(table) {
                    tick.changed_tables.push(table.clone());
                }
            }
        }
        Ok(())
    }

    fn turn_begin(&mut self) {
        if self.turn_started_at.is_none() {
            self.turn_started_at = Some(self.session.clock.monotonic_ms());
        }
    }

    /// Reached from the wasm binding, which owns an unclaimed driver directly rather than through
    /// a [`RemoteHandle`]; a host-target search for callers will not find that call site.
    pub async fn close(&mut self) -> RemoteResult<()> {
        "ClientClose".clone_into(&mut self.session.last_close_reason);
        self.session.lifecycle = session::Lifecycle::Closing;
        if !self.indeterminate {
            self.pushes.await_progress(&mut self.session).await.ok();
        }
        self.subscriptions.clear(&mut self.session);
        self.rows.clear(&mut self.session);
        self.session.flush_outbound().await?;
        self.session.connected = false;
        self.session.transport.close().await
    }

    pub(crate) fn scope_write(&mut self, scope: RemoteScope) -> RemoteResult<()> {
        let mut released = BTreeSet::new();
        for subscription in &scope.release {
            let key = remote_subscription_key(subscription)?;
            self.subscriptions.scope.remove(&key);
            released.insert(key);
        }
        let mut held = BTreeMap::new();
        for subscription in scope.hold {
            if subscription.pull_fn.is_empty() {
                continue;
            }
            let key = remote_subscription_key(&subscription)?;
            released.remove(&key);
            self.subscriptions
                .scope
                .insert(key.clone(), subscription.clone());
            held.insert(key, subscription);
        }
        self.scope_written = true;
        self.rows.rescope(&released, &held);
        Ok(())
    }

    /// The host end of this actor: every handle addresses the command stream [`Self::run`]
    /// consumes, so a host keeps one and never borrows the driver.
    #[must_use]
    pub fn handle(&self) -> RemoteHandle {
        self.handle.clone()
    }

    /// A native test standing in for a wasm actor, whose panics trap instead of unwinding.
    #[cfg(feature = "testkit")]
    pub fn trapping(&mut self) {
        self.exit.trapping();
    }

    #[must_use]
    pub fn end(&self) -> RemoteEnd {
        self.handle.exit.clone()
    }

    /// Run the driver as a resident actor until it is closed or its host drops every handle.
    ///
    /// The command stream outlives the drive so that its terminal error, or its panic, is
    /// published before any caller sees the stream close.
    pub async fn run<F>(mut self, observe: F) -> RemoteResult<()>
    where
        F: Fn(RemoteTick),
    {
        #[cfg(any(target_arch = "wasm32", feature = "testkit"))]
        if self.exit.traps() {
            self.exit.watch_panics();
        }
        let (_, claimed) = channel::channel(1);
        let mut commands = std::mem::replace(&mut self.commands, claimed);
        // The exit is published when the run loop ends: by returning, or by a panic unwinding out
        // of it. A panic caught inside the actor ends nothing and publishes nothing.
        let run = std::panic::AssertUnwindSafe(self.drive(&mut commands, &observe));
        match futures_util::FutureExt::catch_unwind(run).await {
            Ok(result) => {
                // What a failed turn settled before it failed is already in the store, and no
                // later turn reported it: the host observes it before the exit, so no settlement
                // ends with the actor unseen, whether the actor closed or failed.
                let carried = std::mem::take(&mut self.session.carried_tick);
                if !carried.settlements.is_empty() {
                    observe(carried);
                }
                self.exit
                    .write(result.as_ref().copied().map_err(RemoteExit::from));
                drop(commands);
                result
            }
            Err(payload) => {
                self.exit.write(Err(RemoteExit::unwound(payload.as_ref())));
                drop(commands);
                std::panic::resume_unwind(payload)
            }
        }
    }

    async fn drive<F>(
        &mut self,
        commands: &mut Receiver<RemoteCommand>,
        observe: F,
    ) -> RemoteResult<()>
    where
        F: Fn(RemoteTick),
    {
        self.require_attempts_resolved()?;
        let mut deferred_commands = VecDeque::new();
        loop {
            let write_active = self.subscriptions.writes.active.is_some();
            if !write_active {
                if let Some(command) = deferred_commands.pop_front() {
                    if self.run_command(command, commands).await? {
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
            if !write_active
                && deferred_commands.is_empty()
                && self.session.connected
                && !self.subscriptions.writes.pending.is_empty()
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
            if !self.session.connected && !self.session.reconnect_wake_armed {
                self.session.transport.arm_wake(RECONNECT_RETRY_DELAY);
                self.session.reconnect_wake_armed = true;
            }
            self.arm_retry_wake();

            let event = self.wait_for_actor_event(Some(commands)).await;
            match event {
                ActorEvent::Command(Some(command)) if write_active => match command {
                    command @ (RemoteCommand::Close { .. } | RemoteCommand::ScopeWrite { .. }) => {
                        if self.run_command(command, commands).await? {
                            return Ok(());
                        }
                    }
                    command => deferred_commands.push_back(command),
                },
                ActorEvent::Command(Some(command)) => {
                    if self.run_command(command, commands).await? {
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
                    self.session.reconnect_wake_armed = false;
                    if self.session.connected {
                        self.retry_wake = None;
                        self.turn_begin();
                        let tick = self.complete_actor_turn(RemoteTick::default()).await?;
                        if self.should_observe(&tick) {
                            observe(tick);
                        }
                        continue;
                    }
                    if let Some(tick) = self.reconnect_turn().await? {
                        observe(tick);
                    }
                }
                ActorEvent::RemoteWrite(applied) => {
                    self.turn_begin();
                    let written = self.complete_write(applied)?;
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
                    let started = self.session.clock.monotonic_ms();
                    let mut received = self.session.receive_event(received).await?;
                    received.receive_ms +=
                        self.session.clock.monotonic_ms().saturating_sub(started);
                    let tick = self.complete_actor_turn(received).await?;
                    if self.should_observe(&tick) {
                        observe(tick);
                    }
                }
            }
        }
    }

    fn complete_write(
        &mut self,
        applied: Result<storage::RemotePageWriteResult, storage::StorageError>,
    ) -> RemoteResult<RemoteTick> {
        #[cfg(feature = "testkit")]
        self.session.trace("remote_write");
        let subscription = self
            .subscriptions
            .writes
            .active
            .as_ref()
            .map(|active| active.subscription.clone());
        let read_at = self
            .subscriptions
            .writes
            .active
            .as_ref()
            .and_then(|active| active.read_at);
        let committed = applied.as_ref().is_ok_and(|applied| !applied.stale);
        let stale = applied.as_ref().is_ok_and(|applied| applied.stale);
        if matches!(&applied, Err(storage::StorageError::CommitIndeterminate(_))) {
            self.attempts_checked = false;
            self.indeterminate = true;
        }
        let page = subscription
            .as_deref()
            .and_then(RowsLane::page_id)
            .map(str::to_owned);
        let applied = match (&page, applied) {
            (Some(page_id), Err(error))
                if !matches!(error, storage::StorageError::CommitIndeterminate(_))
                    && !error.is_transient() =>
            {
                // The store refused a page's rows: the page is dropped and its entry reads it
                // whole once more, then holds as failed (`RowsLane::refuse`).
                let error = RemoteError::from(error);
                self.subscriptions.writes.active = None;
                self.rows
                    .refuse(&self.session, &mut self.subscriptions, page_id, &error)?;
                self.pushes.replay = self.pushes.replay.release_remote_write_wait();
                return Ok(RemoteTick {
                    pull_diagnostics: 1,
                    pull_error: Some(error.describe()),
                    ..RemoteTick::default()
                });
            }
            (_, applied) => applied,
        };
        let tick = self
            .subscriptions
            .complete_write(&mut self.pushes, applied)?;
        if let Some(subscription) = subscription {
            if committed {
                self.rows.landed(&subscription, read_at);
                self.rows_fence_release();
            } else if stale {
                self.rows.stale(&subscription);
            }
        }
        if !self.fenced {
            self.release_unsatisfiable_rebase_wait();
        }
        Ok(tick)
    }

    /// One reconnect attempt from a host wake: the tick to observe, if any.
    async fn reconnect_turn(&mut self) -> RemoteResult<Option<RemoteTick>> {
        let reason = self.session.last_close_reason.clone();
        if !self.session.reconnect(reason).await? {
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
        mut commands: Option<&mut Receiver<RemoteCommand>>,
    ) -> ActorEvent {
        let mut active = self.subscriptions.writes.active.as_mut();
        let receive = self.session.transport.receive_wait();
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

    /// Advances one round of the work the driver owes itself, or reports that it could not.
    ///
    /// `None` means nothing was started — the lane is paused, or an inflight push holds it — so the
    /// caller must fall through to its wait and block on I/O instead of re-entering here.
    /// Otherwise the round awaits the store write it started, racing socket ingress alongside it,
    /// and so cannot spin.
    async fn advance_deferred_pull_work(&mut self) -> RemoteResult<Option<RemoteTick>> {
        self.subscriptions
            .start_next_write(&self.session, &self.pushes, WriteAdmission::Next);
        if self.subscriptions.writes.active.is_none() {
            return Ok(None);
        }
        let tick = self.drive_remote_write(WriteAdmission::Next).await?;
        Ok(Some(self.complete_actor_turn(tick).await?))
    }

    async fn complete_actor_turn(&mut self, mut tick: RemoteTick) -> RemoteResult<RemoteTick> {
        tick.merge(self.complete_actor_io(RemoteTick::default()).await?);
        let started = self.session.clock.monotonic_ms();
        tick.merge(self.queue_changed_results(WriteAdmission::Next).await?);
        tick.plan_ms += self.session.clock.monotonic_ms().saturating_sub(started);
        self.tick_release(&mut tick)?;
        Ok(tick)
    }

    async fn complete_actor_io(&mut self, mut tick: RemoteTick) -> RemoteResult<RemoteTick> {
        tick.sent += self.session.flush_outbound().await?;
        self.settle_and_dispatch(&mut tick).await?;
        tick.sent += self.session.flush_outbound().await?;
        Ok(tick)
    }

    /// Settle what the socket delivered and let the push lane extend its window, timed on the tick.
    async fn settle_and_dispatch(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        let started = self.session.clock.monotonic_ms();
        tick.merge(self.pushes.settle(&mut self.session)?);
        let settled = self.session.clock.monotonic_ms();
        tick.settle_ms += settled.saturating_sub(started);
        if !self.fenced {
            tick.merge(self.pushes.dispatch(&mut self.session).await?);
        }
        tick.dispatch_ms += self.session.clock.monotonic_ms().saturating_sub(settled);
        Ok(())
    }

    /// One step of the drive loop after ingress: settle, dispatch, then plan the page writes the
    /// new results call for, timed on the tick.
    async fn settle_dispatch_plan(
        &mut self,
        tick: &mut RemoteTick,
        admission: WriteAdmission,
    ) -> RemoteResult<()> {
        self.settle_and_dispatch(tick).await?;
        let started = self.session.clock.monotonic_ms();
        tick.merge(self.queue_changed_results(admission).await?);
        tick.plan_ms += self.session.clock.monotonic_ms().saturating_sub(started);
        Ok(())
    }

    /// The exit a command's indeterminate commit ends the actor with. The caller is answered with
    /// the commit's own error; the actor then stops, as it does when its own turn meets one,
    /// because the next turn would act on this instance's reads: re-plan the result whose page
    /// was withdrawn and commit it, so the reopened store resolves that page as applied and
    /// replays before the repull that settles it.
    fn indeterminate_exit<T>(&mut self, result: &RemoteResult<T>) -> Option<RemoteExit> {
        let Err(error @ RemoteError::Storage(storage::StorageError::CommitIndeterminate(_))) =
            result
        else {
            return None;
        };
        self.indeterminate = true;
        Some(RemoteExit::from(error))
    }

    async fn run_command(
        &mut self,
        command: RemoteCommand,
        commands: &Receiver<RemoteCommand>,
    ) -> RemoteResult<bool> {
        self.turn_begin();
        match command {
            #[cfg(not(target_arch = "wasm32"))]
            RemoteCommand::PullOnce { response } => {
                let result = async {
                    let mut tick = self.pull_interruptible(|| !commands.is_empty()).await?;
                    tick.merge(self.rows_sync().await?);
                    tick.merge(self.drive_remote_write(WriteAdmission::Next).await?);
                    tick.sent += self.session.flush_outbound().await?;
                    self.tick_release(&mut tick)?;
                    Ok(tick)
                }
                .await;
                let ended = self.indeterminate_exit(&result);
                response.send(result).ok();
                if let Some(exit) = ended {
                    return Err(RemoteError::Exited(exit));
                }
            }
            RemoteCommand::PullReady {
                local_progress,
                response,
            } => {
                let ready: rows::Step<'_, RemoteTick> = Box::pin(
                    self.pull_ready_interruptible(local_progress, || !commands.is_empty()),
                );
                let result = ready.await;
                let ended = self.indeterminate_exit(&result);
                response.send(result).ok();
                if let Some(exit) = ended {
                    return Err(RemoteError::Exited(exit));
                }
            }
            RemoteCommand::ScopeWrite { scope, response } => {
                response.send(self.scope_write(scope)).ok();
            }
            RemoteCommand::Identity { response } => {
                let identity: rows::Step<'_, String> =
                    Box::pin(self.session.identity(&mut self.pushes));
                response.send(identity.await).ok();
            }
            RemoteCommand::Close { response } => {
                let closed: rows::Step<'_, ()> = Box::pin(self.close());
                response.send(closed.await).ok();
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Drive the active page write to completion while keeping the push lane moving.
    ///
    /// A page write is a store job that can take a while; settlements that land meanwhile release
    /// the next queued push here rather than waiting for the write to finish, so pull work never
    /// paces the push lane. The reverse dependency stays: a new page write starts only once the
    /// in-flight window is empty, so an echo can never displace a head whose verdict is pending.
    async fn drive_remote_write(&mut self, admission: WriteAdmission) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        while self.subscriptions.writes.active.is_some() {
            match self.wait_for_actor_event(None).await {
                ActorEvent::Transport(received) => {
                    let started = self.session.clock.monotonic_ms();
                    let received = self.session.receive_event(received).await?;
                    tick.merge(received);
                    tick.sent += self.session.flush_outbound().await?;
                    tick.receive_ms += self.session.clock.monotonic_ms().saturating_sub(started);
                    self.settle_dispatch_plan(&mut tick, admission).await?;
                }
                ActorEvent::RemoteWrite(applied) => {
                    tick.page_write_ms += self
                        .session
                        .clock
                        .monotonic_ms()
                        .saturating_sub(self.subscriptions.writes.started_at);
                    tick.merge(self.complete_write(applied)?);
                    tick.merge(self.queue_changed_results(admission).await?);
                    tick.sent += self.session.flush_outbound().await?;
                }
                ActorEvent::Command(_) => unreachable!(),
            }
        }
        Ok(tick)
    }
}

fn remote_tick_should_drain_more(tick: &RemoteTick) -> bool {
    tick.received > 0 || tick.rows_applied > 0 || tick.pull_changes_applied > 0
}

/// A Convex timestamp as the store's logical clock: milliseconds with sub-millisecond precision,
/// which keeps every distinct commit distinct well within `f64`.
fn server_ts_ms(ts: crate::sync::Timestamp) -> f64 {
    let nanos = i64::try_from(u64::from(ts)).unwrap_or(i64::MAX);
    crate::codec::Number::encode(nanos) / 1_000_000.0
}
