use std::{
    collections::{BTreeSet, VecDeque},
    task::{Context, Poll},
    time::Duration,
};

use futures_channel::oneshot;
use futures_util::future::{select, BoxFuture, Either};

use crate::channel::{self, Receiver, Sender};

use crate::{
    config::RemoteConfig,
    download::RemoteDownloader,
    store::{RemoteClock, RemoteStore},
    sync::Value,
    transport::{RemoteTransport, TransportEvent},
    upload::{RemoteUploadReply, RemoteUploader},
    RemoteError, RemotePending, RemoteResult, RemoteTick,
};

mod backlog;
mod dispatch;
mod downloads;
mod exit;
mod feeds;
mod retry;
pub(crate) mod rows;
mod scope;
pub(crate) mod session;
mod settle;
mod subscription;
mod uploads;

use dispatch::PushLane;
use downloads::Downloads;
use exit::ExitSender;
pub use exit::{RemoteEnd, RemoteExit};
use rows::RowsLane;
pub use session::AcceptedIdentity;
use session::Session;
use subscription::PullLane;
use uploads::Uploads;

/// Settled rows one turn reads to release, so a turn's store job stays bounded.
const SETTLED_BATCH: usize = 256;

const DOWNLOAD_DRAIN_LIMIT: usize = 4;

/// The pull subscription a client publishes: the query `fn(args)` the server re-runs to
/// authorize, scope, and pull initial state. The server, not the client, computes each read-set, so the
/// client publishes exact query descriptors rather than a client-computed range.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteSubscription {
    /// The `FunctionReference` path of the app query the server re-runs for this subscription.
    pub pull_fn: String,
    /// The query's args after validator-derived local ids have been translated to hosted ids.
    pub pull_args: Value,
    /// TS-authoritative retained-result cache key, stored verbatim by the pull apply.
    pub result_cache_key: String,
    pub cursor: Option<RemoteCursor>,
    /// Where the device pinned the query's page end, as `{ boundary }`: past the boundary row, or
    /// at the end of the range for a `null` one. The deployment's page ends there too. It is no
    /// part of the entry's key: a pin that moves re-opens the entry's pages in place.
    pub end: Option<Value>,
}

impl RemoteSubscription {
    /// Whether held pages can serve this query: an unpaginated query, or a page of any whole
    /// number of rows, which the deployment opens in pieces. A later page opens after the held
    /// page its cursor continues. Any other entry is refused.
    #[must_use]
    pub fn paged(&self) -> bool {
        let Value::Object(args) = &self.pull_args else {
            return true;
        };
        let Some(pagination) = args.get("paginationOpts") else {
            return true;
        };
        matches!(pagination, Value::Object(pagination)
            if matches!(pagination.get("numItems"), Some(Value::Float64(rows))
                if rows.fract() == 0.0 && *rows >= 1.0))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteCursor {
    pub path: String,
    pub boundary: Value,
}

/// A change to the hosted query subscriptions a host publishes: the subscriptions it took on and
/// those it let go since its last write. A new actor holds none, so its first write holds every
/// subscription; a subscription held again replaces the one held under its key.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteScope {
    pub hold: Vec<RemoteSubscription>,
    pub release: Vec<RemoteSubscription>,
}

/// A subscription's identity: its function, arguments and cursor, as the hex of their one binary
/// encoding, which orders an object's fields by name.
fn remote_subscription_key(subscription: &RemoteSubscription) -> String {
    let cursor = subscription.cursor.as_ref().map_or(Value::Null, |cursor| {
        Value::Array(vec![
            Value::String(cursor.path.clone()),
            cursor.boundary.clone(),
        ])
    });
    value::Hex::encode(
        &Value::Array(vec![
            Value::String(subscription.pull_fn.clone()),
            subscription.pull_args.clone(),
            cursor,
        ])
        .encode(),
    )
}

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
        response: oneshot::Sender<RemoteResult<session::AcceptedIdentity>>,
    },
    Close {
        response: oneshot::Sender<RemoteResult<()>>,
    },
}

/// Host end of a resident actor.
///
/// Every operation is a command the running driver serializes against its own socket work, so a
/// host holding this never borrows the driver and never has to own an executor of its own.
#[derive(Clone)]
pub struct RemoteHandle {
    commands: Sender<RemoteCommand>,
    exit: RemoteEnd,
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

    pub async fn identity(&self) -> RemoteResult<session::AcceptedIdentity> {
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

/// Whether a drive loop may start the next queued remote write once the active one completes.
///
/// Scoped lexically rather than remembered on the driver: the restore cannot be skipped, and
/// `start_next_write` reads the admission its caller passed instead of a field some other
/// call path may have left set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteAdmission {
    /// The next queued write starts as soon as the lane is free.
    Next,
    /// A replay is waiting behind the active write. Finish it and stop: otherwise the whole
    /// queued remote-write backlog drains first and the replay starves behind it.
    ActiveOnly,
}

enum ActorEvent {
    Command(Option<RemoteCommand>),
    RemoteWrite(Result<storage::RemotePageWriteResult, storage::StorageError>),
    Transport(RemoteResult<TransportEvent>),
    /// The host answered the upload lane's POST.
    Posted(RemoteResult<RemoteUploadReply>),
    /// The host answered the download lane's read, with its HTTP status.
    Fetched(RemoteResult<u32>),
}

/// What a page write in flight waits on: the write itself, or the socket.
enum Ingress {
    RemoteWrite(Result<storage::RemotePageWriteResult, storage::StorageError>),
    Transport(RemoteResult<TransportEvent>),
}

impl Ingress {
    fn poll(
        active: Option<&mut subscription::ActiveRemoteWrite>,
        receive: &mut BoxFuture<'_, RemoteResult<TransportEvent>>,
        cx: &mut Context<'_>,
    ) -> Poll<Self> {
        if let Some(active) = active {
            if let Poll::Ready(applied) = active.future.as_mut().poll(cx) {
                return Poll::Ready(Self::RemoteWrite(applied));
            }
        }
        receive.as_mut().poll(cx).map(Self::Transport)
    }
}

impl From<Ingress> for ActorEvent {
    fn from(ingress: Ingress) -> Self {
        match ingress {
            Ingress::RemoteWrite(applied) => Self::RemoteWrite(applied),
            Ingress::Transport(received) => Self::Transport(received),
        }
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent lifecycle flags of one actor"
)]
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
    downloads: Downloads,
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
    /// Whether rows applied settlements wrote may still wait to leave the device: set by every
    /// settlement, and from the start, since a store reopened may hold some.
    settled_waiting: bool,
    scope_written: bool,
    /// Set once this store instance could not report a commit's outcome. Its reads may reflect a
    /// commit that never reached disk, so nothing derived from them, progress included, is sent.
    indeterminate: bool,
}

impl RemoteDriver {
    fn require_attempts_resolved(&mut self) -> RemoteResult<()> {
        let restored = self.subscriptions.feeds.restore(&mut self.session)?;
        self.session.carry_tick(restored);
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
        downloader: impl RemoteDownloader + Send + 'static,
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
            downloads: Downloads::new(Box::new(downloader)),
            last_observed_pending: None,
            store_writes_before,
            store_wait_before: 0,
            turn_started_at: None,
            attempts_checked: false,
            fenced: false,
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
    /// a reservation round trip, so an actor turn woken purely by socket ingress must not be made
    /// to wait on it. It is honoured only here: the plain [`RemoteCommand::PullOnce`] command
    /// every non-browser host sends runs [`Self::pull_interruptible`], which is not a resident
    /// actor's event loop and so drains uploads unconditionally. That is why the native and mobile
    /// bindings can discard the flag without dropping upload work.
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
        if !should_yield() {
            tick.merge(self.downloads.drain(&mut self.session)?);
        }
        if should_yield() {
            tick.sent += self.session.flush_outbound().await?;
            return Ok(());
        }

        // The frames waiting as the drain starts, and at least one receive: a frame that lands
        // during the drain waits for the next turn, so a turn takes what its start found.
        for _ in 0..self.session.transport.queued().max(1) {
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
        if !should_yield() && !self.fenced {
            self.settle_and_dispatch(tick).await?;
        }
        if !should_yield() {
            tick.merge(self.rows_sync().await?);
        }
        if !should_yield() {
            tick.merge(self.downloads.drain(&mut self.session)?);
        }
        if should_yield() {
            return Ok(());
        }
        // The frames waiting as the drain starts, and at least one receive: a frame that lands
        // during the drain waits for the next turn, so a turn takes what its start found.
        for _ in 0..self.session.transport.queued().max(1) {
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
        let retiring = self
            .pushes
            .replica()
            .is_some_and(|replica| self.rows.retiring(replica.as_str()));
        let writes = &self.subscriptions.writes;
        Ok(RemotePending {
            inflight: self.pushes.inflight()
                + self.pushes.pinning()
                + self.subscriptions.feeds.unpinned(),
            mutations: durable.mutations,
            refused,
            scope: waiting
                + usize::from(retiring)
                + writes.pending.len()
                + usize::from(writes.active.is_some()),
            settlements: durable.settlements,
            uploads: durable.uploads,
        })
    }

    /// Finish one tick that is about to leave the driver.
    ///
    /// Carried work is merged ahead of this tick's own, because it happened first and
    /// `RemoteTick::merge` keeps settlements in completion order.
    fn tick_release(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        if tick.settled() {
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

    /// Work that falls due later has no socket event to announce it, so the host is asked to wake
    /// the actor at the earliest deadline any lane owes: a refused page or failed entry asked
    /// again, an upload or a download, or, while disconnected, the next connect attempt. A host may keep
    /// only its latest arm, so the one arm is always for that earliest deadline, recomputed after
    /// every wake.
    fn arm_wake(&mut self) {
        let due = if self.session.connected {
            [
                self.rows.next_retry(),
                self.uploads.due(),
                self.downloads.due(),
                self.pushes.due(),
            ]
            .into_iter()
            .flatten()
            .min()
        } else {
            Some(self.session.reconnect_at)
        };
        if let Some(at) = due {
            self.session.wake_at(at);
        }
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
        let (released, remaining) = self
            .session
            .store
            .write(move |store| Ok(store.remote().settled().release(through, SETTLED_BATCH)?))?;
        self.settled_waiting = remaining;
        tick.rows_applied += released.committed.len();
        tick.revisions(released.reroots);
        for commit in &released.committed {
            tick.committed(commit);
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
        self.rows.clear(&mut self.session);
        self.session.flush_outbound().await?;
        self.session.connected = false;
        self.session.transport.close().await
    }

    pub(crate) fn scope_write(&mut self, scope: RemoteScope) {
        let mut released = BTreeSet::new();
        for subscription in &scope.release {
            let key = remote_subscription_key(subscription);
            self.subscriptions.scope.remove(&key);
            released.insert(key);
        }
        let mut held = BTreeSet::new();
        for subscription in scope.hold {
            if subscription.pull_fn.is_empty() {
                continue;
            }
            let key = remote_subscription_key(&subscription);
            released.remove(&key);
            self.subscriptions.scope.insert(key.clone(), subscription);
            held.insert(key);
        }
        self.scope_written = true;
        self.rows
            .rescope(&released, &held, &self.subscriptions.scope);
    }

    /// The host end of this actor: every handle addresses the command stream [`Self::run`]
    /// consumes, so a host keeps one and never borrows the driver.
    #[must_use]
    pub fn handle(&self) -> RemoteHandle {
        self.handle.clone()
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
        #[cfg(target_arch = "wasm32")]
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
                if carried.settled() {
                    observe(carried);
                }
                // What the upload lane holds claimed ends with the actor, a POST in flight's
                // upload among them: the next actor on this stay claims it again.
                let abandoned = self.uploads.abandon(&self.session);
                let result = result.and(abandoned);
                self.exit
                    .write(result.as_ref().copied().map_err(RemoteExit::from));
                drop(commands);
                result
            }
            Err(payload) => {
                // A panic lets go of the lane's uploads as a return does; the exit reports the
                // panic, whatever letting go answers.
                self.uploads.abandon(&self.session).ok();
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

            // `receive_wait` stays valid while the socket is down, so the wake arrives on the
            // same channel as everything else.
            self.arm_wake();

            let event = self.wait_for_actor_event(commands).await;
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
                ActorEvent::Transport(Ok(
                    event @ (TransportEvent::Wake | TransportEvent::Online),
                )) => {
                    self.session.wake_armed = None;
                    if matches!(event, TransportEvent::Online) {
                        self.session.online();
                    }
                    if self.session.connected {
                        let tick = self.wake_turn().await?;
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
                event @ (ActorEvent::Transport(_)
                | ActorEvent::Posted(_)
                | ActorEvent::Fetched(_)) => {
                    let tick = self.event_turn(event).await?;
                    if self.should_observe(&tick) {
                        observe(tick);
                    }
                }
            }
        }
    }

    /// The turn for a wake while connected: the lanes whose wait has ended move again.
    async fn wake_turn(&mut self) -> RemoteResult<RemoteTick> {
        self.turn_begin();
        let now = self.session.clock.monotonic_ms();
        let mut tick = RemoteTick::default();
        if self.downloads.owed(now) {
            tick.merge(self.downloads.drain(&mut self.session)?);
        }
        if !self.fenced && self.uploads.owed(now) {
            let resumed: rows::Step<'_, RemoteTick> =
                Box::pin(self.uploads.resume(&mut self.session, &mut self.pushes));
            tick.merge(resumed.await?);
        }
        self.complete_actor_turn(tick).await
    }

    /// The turn for an event the actor's wait gave up: a socket frame, or a transfer's answer. A
    /// command or a page write is the drive's own and makes no turn here.
    async fn event_turn(&mut self, event: ActorEvent) -> RemoteResult<RemoteTick> {
        self.turn_begin();
        let tick = match event {
            ActorEvent::Transport(received) => {
                let started = self.session.clock.monotonic_ms();
                let mut received = self.session.receive_event(received).await?;
                received.receive_ms += self.session.clock.monotonic_ms().saturating_sub(started);
                received
            }
            ActorEvent::Posted(reply) => {
                let next = !self.fenced;
                let posted: rows::Step<'_, RemoteTick> =
                    Box::pin(
                        self.uploads
                            .posted(&mut self.session, &mut self.pushes, reply, next),
                    );
                posted.await?
            }
            ActorEvent::Fetched(status) => self.downloads.fetched(&mut self.session, &status)?,
            ActorEvent::Command(_) | ActorEvent::RemoteWrite(_) => return Ok(RemoteTick::default()),
        };
        self.complete_actor_turn(tick).await
    }

    fn complete_write(
        &mut self,
        applied: Result<storage::RemotePageWriteResult, storage::StorageError>,
    ) -> RemoteResult<RemoteTick> {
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
        let generation = self
            .subscriptions
            .writes
            .active
            .as_ref()
            .map_or(0, |active| active.generation);
        let committed = applied.as_ref().is_ok_and(|applied| !applied.stale);
        let downloads = applied.as_ref().is_ok_and(|applied| applied.downloads);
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
                let mut tick = RemoteTick::default();
                tick.diagnostic(error.describe());
                return Ok(tick);
            }
            (_, applied) => applied,
        };
        let (mut tick, disclosed) = self.subscriptions.complete_write(applied)?;
        // The fields the landed page discloses are held, and followed, once its rows are; those
        // it no longer discloses are released once no other held page does.
        if let (Some(page), Some(disclosed)) = (&subscription, disclosed) {
            tick.merge(
                self.subscriptions
                    .feeds
                    .disclose(&mut self.session, page, disclosed)?,
            );
        }
        // A file the page left waiting is read on the next turn, which nothing else may announce.
        if downloads {
            let now = self.session.clock.monotonic_ms();
            self.downloads.owe(now);
        }
        if let Some(subscription) = subscription {
            if committed {
                self.rows.landed(&subscription, read_at, generation);
                self.rows_fence_release();
            } else if stale {
                self.rows.stale(&subscription);
            }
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
    async fn wait_for_actor_event(&mut self, commands: &mut Receiver<RemoteCommand>) -> ActorEvent {
        let mut active = self.subscriptions.writes.active.as_mut();
        let uploads = &mut self.uploads;
        let downloads = &mut self.downloads;
        let mut receive = self.session.transport.receive_wait();
        std::future::poll_fn(move |cx| {
            if let Poll::Ready(ingress) = Ingress::poll(active.as_deref_mut(), &mut receive, cx) {
                return Poll::Ready(ingress.into());
            }
            if let Poll::Ready(reply) = uploads.poll(cx) {
                return Poll::Ready(ActorEvent::Posted(reply));
            }
            if let Poll::Ready(status) = downloads.poll(cx) {
                return Poll::Ready(ActorEvent::Fetched(status));
            }
            commands.poll_recv(cx).map(ActorEvent::Command)
        })
        .await
    }

    /// The nested remote-write drive's wait: it must not consume commands the actor loop owes an
    /// ordering to, nor the transfers' answers, which the actor loop takes up once the write is
    /// done.
    async fn wait_for_ingress(&mut self) -> Ingress {
        let mut active = self.subscriptions.writes.active.as_mut();
        let mut receive = self.session.transport.receive_wait();
        std::future::poll_fn(move |cx| Ingress::poll(active.as_deref_mut(), &mut receive, cx)).await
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
        // A replica the push lane took on (a reclaim) has none of its predecessor's pages, and no
        // host pull follows it: the rows lane opens them again under it now.
        if self
            .pushes
            .replica()
            .is_some_and(|replica| self.rows.retiring(replica.as_str()))
        {
            tick.merge(self.rows_sync().await?);
        }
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

    /// Settle what the socket delivered, take up the feeds' answers and install what they could
    /// not continue, then let the push lane send its next batch, timed on the tick.
    async fn settle_and_dispatch(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        let started = self.session.clock.monotonic_ms();
        let pushed = self.pushes.settle(&mut self.session)?;
        let owned = self.pushes.owned();
        self.subscriptions.feeds.own(&mut self.session, owned)?;
        if pushed.push_accepted + pushed.push_failed > 0 {
            tick.merge(self.subscriptions.feeds.drain(&mut self.session, None)?);
        }
        tick.merge(pushed);
        tick.merge(self.subscriptions.feeds.take_up(&mut self.session)?);
        let settled = self.session.clock.monotonic_ms();
        tick.settle_ms += settled.saturating_sub(started);
        if self.subscriptions.feeds.owed() {
            tick.merge(
                self.subscriptions
                    .feeds
                    .install(&mut self.session, &mut self.pushes)
                    .await?,
            );
        }
        if !self.fenced {
            tick.merge(
                self.pushes
                    .dispatch(&mut self.session, &mut self.subscriptions.feeds)
                    .await?,
            );
        }
        // After dispatch, which hands the feeds each field whose first pin was refused.
        for page in self.subscriptions.feeds.stale() {
            self.rows.stale(&page);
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
                self.scope_write(scope);
                response.send(Ok(())).ok();
            }
            RemoteCommand::Identity { response } => {
                let identity: rows::Step<'_, session::AcceptedIdentity> =
                    Box::pin(self.session.identity(&mut self.pushes));
                let identity = identity.await;
                if let Ok(accepted) = &identity {
                    self.subscriptions
                        .feeds
                        .moved(&mut self.session, &accepted.identity_key);
                }
                response.send(identity).ok();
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
            match self.wait_for_ingress().await {
                Ingress::Transport(received) => {
                    let started = self.session.clock.monotonic_ms();
                    let received = self.session.receive_event(received).await?;
                    tick.merge(received);
                    tick.sent += self.session.flush_outbound().await?;
                    tick.receive_ms += self.session.clock.monotonic_ms().saturating_sub(started);
                    self.settle_dispatch_plan(&mut tick, admission).await?;
                }
                Ingress::RemoteWrite(applied) => {
                    tick.page_write_ms += self
                        .session
                        .clock
                        .monotonic_ms()
                        .saturating_sub(self.subscriptions.writes.started_at);
                    tick.merge(self.complete_write(applied)?);
                    tick.merge(self.queue_changed_results(admission).await?);
                    tick.sent += self.session.flush_outbound().await?;
                }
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
