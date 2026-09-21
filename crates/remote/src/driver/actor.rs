//! The resident actor loop: which event wakes a turn, in what order, and how a turn ends.

use std::{collections::VecDeque, future::Future as _, task::Poll, time::Duration};

use tokio::sync::mpsc;

use super::{
    remote_tick_should_drain_more, RemoteCommand, RemoteCommands, RemoteDriver, WriteAdmission,
    RECEIVE_DRAIN_LIMIT, RECONNECT_RETRY_DELAY,
};
use crate::{
    store::{RemoteClock, RemoteStore},
    transport::{RemoteTransport, TransportEvent},
    upload::RemoteUploader,
    RemoteResult, RemoteTick,
};

enum ActorEvent {
    Command(Option<RemoteCommand>),
    RemoteWrite(Result<storage::RemotePageWriteResult, storage::StorageError>),
    Transport(RemoteResult<TransportEvent>),
}

impl<T, S, C, U> RemoteDriver<T, S, C, U>
where
    T: RemoteTransport,
    S: RemoteStore,
    C: RemoteClock,
    U: RemoteUploader,
{
    pub(super) async fn drain_ready_messages<F>(
        &mut self,
        should_yield: &mut F,
    ) -> RemoteResult<RemoteTick>
    where
        F: FnMut() -> bool,
    {
        let mut tick = RemoteTick::default();
        for _ in 0..RECEIVE_DRAIN_LIMIT {
            if should_yield() {
                break;
            }
            let received = self
                .session()
                .receive_once_with_timeout(Duration::from_millis(0))
                .await?;
            let should_drain_more = remote_tick_should_drain_more(&received);
            tick.merge(received);
            self.settle_dispatch_plan(&mut tick, WriteAdmission::Next)
                .await?;
            if !should_drain_more || should_yield() {
                break;
            }
        }
        tick.sent += self.session().flush_outbound().await?;
        Ok(tick)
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
                && !self.remote_write_pending.is_empty()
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
                    let written = self.subscriptions().complete_write(applied).await?;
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
                    let mut received = self.session().receive_event(received).await?;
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
        let reason = self.last_close_reason.clone();
        if !self.session().reconnect(reason).await? {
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

    /// Advances one round of the work the driver owes itself, or reports that it could not.
    ///
    /// `None` means nothing was started — the lane is paused, or an inflight push holds it — so the
    /// caller must fall through to its wait and block on I/O instead of re-entering here.
    /// Otherwise the round awaits the store write it started, racing socket ingress alongside it,
    /// and so cannot spin.
    async fn advance_deferred_pull_work(&mut self) -> RemoteResult<Option<RemoteTick>> {
        let mut tick = self.subscriptions().start_next_write(WriteAdmission::Next);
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
            self.subscriptions()
                .queue_changed_results(WriteAdmission::Next)
                .await?,
        );
        tick.plan_ms += self.clock.monotonic_ms().saturating_sub(started);
        self.tick_release(&mut tick)?;
        Ok(tick)
    }

    async fn complete_actor_io(&mut self, mut tick: RemoteTick) -> RemoteResult<RemoteTick> {
        tick.sent += self.session().flush_outbound().await?;
        self.settle_and_dispatch(&mut tick).await?;
        tick.sent += self.session().flush_outbound().await?;
        Ok(tick)
    }

    /// Settle what the socket delivered and let the push lane extend its window, timed on the tick.
    async fn settle_and_dispatch(&mut self, tick: &mut RemoteTick) -> RemoteResult<()> {
        let started = self.clock.monotonic_ms();
        tick.merge(self.pushes().settle()?);
        let settled = self.clock.monotonic_ms();
        tick.settle_ms += settled.saturating_sub(started);
        tick.merge(self.pushes().dispatch_ready().await?);
        tick.dispatch_ms += self.clock.monotonic_ms().saturating_sub(settled);
        Ok(())
    }

    /// One step of the drive loop after ingress: settle, dispatch, then plan the page writes the
    /// new results call for, timed on the tick.
    pub(super) async fn settle_dispatch_plan(
        &mut self,
        tick: &mut RemoteTick,
        admission: WriteAdmission,
    ) -> RemoteResult<()> {
        self.settle_and_dispatch(tick).await?;
        let started = self.clock.monotonic_ms();
        tick.merge(
            self.subscriptions()
                .queue_changed_results(admission)
                .await?,
        );
        tick.plan_ms += self.clock.monotonic_ms().saturating_sub(started);
        Ok(())
    }

    pub(super) async fn run_command(
        &mut self,
        command: RemoteCommand,
        commands: &mpsc::Receiver<RemoteCommand>,
    ) -> RemoteResult<bool> {
        self.turn_begin();
        match command {
            RemoteCommand::PullOnce { response } => {
                let result = async {
                    let mut tick = self.pull_interruptible(|| !commands.is_empty()).await?;
                    tick.merge(self.subscription_ready_write().await?);
                    self.tick_release(&mut tick)?;
                    Ok(tick)
                }
                .await;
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
                let result = self.pushes().doc_push().await;
                response.send(result).ok();
            }
            RemoteCommand::ScopeWrite { scope, response } => {
                response.send(self.scope_write(scope)).ok();
            }
            RemoteCommand::Identity { response } => {
                response.send(self.session().identity().await).ok();
            }
            RemoteCommand::Close { response } => {
                response.send(self.close().await).ok();
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn subscription_ready_write(&mut self) -> RemoteResult<RemoteTick> {
        let mut tick = self.subscriptions().ensure_live().await?;
        tick.merge(self.drive_remote_write(WriteAdmission::Next).await?);
        tick.sent += self.session().flush_outbound().await?;
        Ok(tick)
    }

    /// Drive the active page write to completion while keeping the push lane moving.
    ///
    /// A page write is a store job that can take a while; settlements that land meanwhile release
    /// the next queued push here rather than waiting for the write to finish, so pull work never
    /// paces the push lane. The reverse dependency stays: a new page write starts only once the
    /// in-flight window is empty, so an echo can never displace a head whose verdict is pending.
    pub(super) async fn drive_remote_write(
        &mut self,
        admission: WriteAdmission,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        while self.remote_write_active.is_some() {
            match self.wait_for_actor_event(None).await {
                ActorEvent::Transport(received) => {
                    let started = self.clock.monotonic_ms();
                    let received = self.session().receive_event(received).await?;
                    tick.merge(received);
                    tick.sent += self.session().flush_outbound().await?;
                    tick.receive_ms += self.clock.monotonic_ms().saturating_sub(started);
                    self.settle_dispatch_plan(&mut tick, admission).await?;
                }
                ActorEvent::RemoteWrite(applied) => {
                    tick.page_write_ms += self
                        .clock
                        .monotonic_ms()
                        .saturating_sub(self.remote_write_started_at);
                    tick.merge(self.subscriptions().complete_write(applied).await?);
                    tick.merge(
                        self.subscriptions()
                            .queue_changed_results(admission)
                            .await?,
                    );
                    tick.sent += self.session().flush_outbound().await?;
                }
                ActorEvent::Command(_) => unreachable!(),
            }
        }
        Ok(tick)
    }
}
