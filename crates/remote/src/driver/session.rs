//! The Convex sync session: connecting, authenticating, receiving, and one-shot queries and mutations.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_channel::oneshot;
use storage::{CURRENT_WIRE_CONTRACT_ID, WIRE_ENDPOINT_PULL};
use uuid::Uuid;

use super::{dispatch::PushLane, server_ts_ms};
use crate::{
    config::{RemoteAuth, RemoteConfig, RemoteFunction, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY},
    protocol,
    push::ReplicaId,
    store::{Fenced, RemoteClock, RemoteStore},
    sync::{
        AuthenticationToken, FunctionResult, ServerMessage, SessionId, SessionRequestSeqNumber,
        SubscriberId, SyncClient, Value,
    },
    transport::{ConnectRequest, RemoteTransport, TransportEvent},
    ConvexArgs, RemoteError, RemoteResult, RemoteTick,
};

/// Fresh tokens the deployment may refuse before a session runs unauthenticated: Convex's
/// `MAX_TOKEN_CONFIRMATION_ATTEMPTS` (convex-js `browser/sync/authentication_manager.ts`).
const AUTH_CONFIRMATION_ATTEMPTS: u32 = 2;

/// What `embedded:identity` answered: the wire contract it accepted, the partition key it names
/// (the unauthenticated one when it names none), and the user identity it holds, if any.
#[derive(Debug, Clone, PartialEq)]
pub struct AcceptedIdentity {
    pub identity: Option<Value>,
    pub identity_key: String,
    pub contract_id: String,
}

pub(crate) fn parse_identity_response(
    answer: &Value,
    expected_contract_ids: &[&str],
) -> RemoteResult<AcceptedIdentity> {
    let received = answer.get("contractId").and_then(Value::as_str);
    let accepted_contract = received
        .filter(|received| expected_contract_ids.contains(received))
        .map(str::to_owned);
    let Some(contract_id) = accepted_contract else {
        let received = received.map_or_else(|| "missing".to_owned(), ToString::to_string);
        return Err(RemoteError::DeploymentMismatch(format!(
            "embedded:identity contract mismatch: expected one of {expected_contract_ids:?}, received {received}"
        )));
    };
    let identity_key = answer
        .get("identityKey")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map_or_else(
            || EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY.to_owned(),
            str::to_owned,
        );
    let identity = match answer
        .get("identity")
        .ok_or_else(|| RemoteError::protocol("embedded:identity result missing identity"))?
    {
        Value::Null => None,
        identity => {
            identity
                .get("tokenIdentifier")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    RemoteError::protocol("embedded:identity snapshot has invalid tokenIdentifier")
                })?;
            Some(identity.clone())
        }
    };
    Ok(AcceptedIdentity {
        identity,
        identity_key,
        contract_id,
    })
}

/// What `embedded:identity` answered `ctx.meta.getDeploymentMetadata()` with: a `name`, a
/// `region` that is text or null, and a `class`, as convex-backend's `deployment_metadata` writes
/// them.
fn parse_deployment(answer: &Value) -> RemoteResult<Value> {
    let deployment = answer
        .get("deployment")
        .ok_or_else(|| RemoteError::protocol("embedded:identity result missing deployment"))?;
    let text = |key: &str| deployment.get(key).and_then(Value::as_str).is_some();
    let region = matches!(deployment.get("region"), Some(Value::Null)) || text("region");
    if !(text("name") && text("class") && region) {
        return Err(RemoteError::protocol(
            "embedded:identity deployment metadata is malformed",
        ));
    }
    Ok(deployment.clone())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lifecycle {
    Open,
    Closing,
}

/// The hosted session: the sync client, the socket it speaks over, and the local store its
/// traffic settles into.
pub(crate) struct Session {
    pub base: SyncClient,
    pub transport: Box<dyn RemoteTransport + Send>,
    pub store: Box<dyn RemoteStore + Send>,
    pub clock: Box<dyn RemoteClock + Send>,
    pub config: RemoteConfig,
    auth_configured: bool,
    /// `AuthError`s since the deployment last confirmed a token. Past [`AUTH_CONFIRMATION_ATTEMPTS`]
    /// fresh tokens the session gives its provider up and runs unauthenticated, as Convex's
    /// `AuthenticationManager` does, so its identity reads as signed out instead of retrying a
    /// token the deployment refuses for as long as the session lives.
    auth_rejections: u32,
    auth_refused: bool,
    /// The identity partition every store job of this session runs in; see [`Fenced`].
    partition: Arc<Mutex<Option<String>>>,
    pub connected: bool,
    connection_count: u32,
    /// When the one outstanding [`RemoteTransport::arm_wake`] falls due. A host may keep only the
    /// latest arm, so an arm is made only for a deadline earlier than this one, and a wake clears
    /// it for the actor to arm its earliest deadline again.
    pub wake_armed: Option<u64>,
    /// When the next connect may be attempted: each attempt since the deployment last answered
    /// waits out the `retry` the one before it earned, whoever asks for it.
    pub reconnect_at: u64,
    retry: super::retry::Retry,
    pub last_close_reason: String,
    /// `Closing` once the actor starts closing: it reports its progress only over the connection
    /// it still has, and never connects again, so a torn-down actor holding stale auth cannot open
    /// a socket on the host its successor now owns.
    pub lifecycle: Lifecycle,
    /// The server timestamp the newest `Transition` moved `latest_results` to. A page prepared
    /// from those results is authoritative as of this instant, which is what orders its rows
    /// against the settlements' rows in the store.
    pub results_ts: Option<f64>,
    /// Commit timestamps of mutation responses not yet settled, by session request id.
    pub mutation_ts: HashMap<SessionRequestSeqNumber, f64>,
    /// Work an earlier turn completed but had no tick to report it on, held until the next tick
    /// leaves the driver. See [`Session::carry_tick`].
    pub carried_tick: RemoteTick,
}

impl Session {
    #[must_use]
    pub(crate) fn new(
        config: RemoteConfig,
        store: Box<dyn RemoteStore + Send>,
        transport: Box<dyn RemoteTransport + Send>,
        clock: Box<dyn RemoteClock + Send>,
    ) -> Self {
        let partition = Arc::default();
        Self {
            base: SyncClient::new(),
            transport,
            store: Box::new(Fenced::new(store, Arc::clone(&partition))),
            clock,
            config,
            auth_configured: false,
            auth_rejections: 0,
            auth_refused: false,
            partition,
            connected: false,
            connection_count: 0,
            wake_armed: None,
            reconnect_at: 0,
            retry: super::retry::Retry::default(),
            last_close_reason: "InitialConnect".to_owned(),
            lifecycle: Lifecycle::Open,
            results_ts: None,
            mutation_ts: HashMap::new(),
            carried_tick: RemoteTick::default(),
        }
    }

    /// The newest deployment timestamp a transition or mutation response carried, in
    /// nanoseconds: every row the session has received was committed at or before it.
    pub(crate) fn observed(&self) -> Option<i64> {
        self.base
            .max_observed_timestamp()
            .map(|ts| i64::try_from(u64::from(ts)).unwrap_or(i64::MAX))
    }

    pub(crate) fn replica(&self) -> RemoteResult<ReplicaId> {
        ReplicaId::decode(self.store.read(|store| Ok(store.replica().id()?))?)
            .ok_or_else(|| RemoteError::protocol("the store has no replica identity"))
    }

    /// The root the replica was first minted as, which a reclaim's fresh replica keeps.
    pub(crate) fn root(&self) -> RemoteResult<ReplicaId> {
        ReplicaId::decode(self.store.read(|store| Ok(store.replica().root()?))?)
            .ok_or_else(|| RemoteError::protocol("the store has no replica root"))
    }

    pub(crate) fn record_store_jobs(&self, tick: &mut RemoteTick, before: usize) {
        tick.store_jobs += self.store.jobs().count.saturating_sub(before);
    }

    /// Hold work a turn completed on a call that has no tick to return it on.
    ///
    /// A turn waiting for one hosted result still pumps the socket, so a mutation response can
    /// arrive and settle inside `wait_for_query_result` or the merge prefetch window. That
    /// settlement is durable before either of them returns, and its tick is the only carrier for
    /// the mutation settlements, changed tables, retained revisions, and counters it produced.
    /// Dropping it loses them permanently: nothing re-derives a settlement that already committed.
    pub(crate) fn carry_tick(&mut self, tick: RemoteTick) {
        self.carried_tick.merge(tick);
    }

    /// A deadline passes only in silence: while a frame the socket received waits for the actor,
    /// what it carries may be the answer, so the actor reads on.
    pub(crate) fn ensure_before(&self, deadline: u64, operation: &'static str) -> RemoteResult<()> {
        if self.clock.monotonic_ms() >= deadline && self.transport.queued() == 0 {
            Err(RemoteError::Timeout(operation))
        } else {
            Ok(())
        }
    }

    #[must_use]
    pub(crate) fn deadline_after(&self, duration: Duration) -> u64 {
        let millis = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        self.clock.monotonic_ms().saturating_add(millis)
    }

    #[must_use]
    pub(crate) fn operation_deadline(&self) -> u64 {
        self.deadline_after(self.config.timing.operation_timeout)
    }

    /// One query round trip, boxed so each lane that reads one shares one compiled body.
    pub(crate) fn query<'a>(
        &'a mut self,
        pushes: &'a mut PushLane,
        path: RemoteFunction,
        args: ConvexArgs,
    ) -> super::rows::Step<'a, (FunctionResult, RemoteTick)> {
        Box::pin(self.query_once(pushes, path, args))
    }

    async fn query_once(
        &mut self,
        pushes: &mut PushLane,
        path: RemoteFunction,
        args: ConvexArgs,
    ) -> RemoteResult<(FunctionResult, RemoteTick)> {
        let store_jobs_before = self.store.jobs().count;
        let mut tick = RemoteTick::default();
        tick.sent += self.ensure_connected().await?;
        let subscriber_id = self.base.subscribe(path.into_udf_path(), args);
        match self.flush_outbound().await {
            Ok(sent) => tick.sent += sent,
            Err(e) => {
                self.base.unsubscribe(subscriber_id);
                self.flush_outbound().await.ok();
                return Err(e);
            }
        }
        let deadline = self.operation_deadline();
        let result = self
            .wait_for_query_result(pushes, subscriber_id, deadline)
            .await;
        self.base.unsubscribe(subscriber_id);
        let flushed = self.flush_outbound().await;
        match result {
            Ok((result, waited)) => {
                self.carry_tick(waited);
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

    pub(crate) async fn identity(
        &mut self,
        pushes: &mut PushLane,
    ) -> RemoteResult<AcceptedIdentity> {
        self.refresh_auth().await?;
        let (result, _) = self
            .query(
                pushes,
                protocol::pull_function()?,
                protocol::identity_args(&[CURRENT_WIRE_CONTRACT_ID]),
            )
            .await?;
        let FunctionResult::Value(value) = result else {
            return Err(function_result_error(WIRE_ENDPOINT_PULL, &result));
        };
        let accepted = parse_identity_response(&value, &[CURRENT_WIRE_CONTRACT_ID])?;
        let deployment = parse_deployment(&value)?;
        self.config
            .runtime
            .contract_id
            .clone_from(&accepted.contract_id);
        let key = accepted.identity_key.clone();
        let identity = accepted.identity.clone();
        self.store.write(move |store| {
            store.deployment().write(&deployment)?;
            Ok(store.identity().write(&key, identity.as_ref())?)
        })?;
        if let Ok(mut partition) = self.partition.lock() {
            *partition = Some(accepted.identity_key.clone());
        }
        Ok(accepted)
    }

    /// One mutation round trip, boxed so each lane that sends one shares one compiled body.
    pub(crate) fn mutation<'a>(
        &'a mut self,
        pushes: &'a mut PushLane,
        path: RemoteFunction,
        args: ConvexArgs,
    ) -> super::rows::Step<'a, (FunctionResult, RemoteTick)> {
        Box::pin(async move {
            let (result, tick, _) = self.mutation_once(pushes, path, args).await?;
            Ok((result, tick))
        })
    }

    /// One mutation round trip with the commit timestamp its response named, in milliseconds:
    /// the snapshot a mutation that reads answered from.
    pub(crate) fn mutation_at<'a>(
        &'a mut self,
        pushes: &'a mut PushLane,
        path: RemoteFunction,
        args: ConvexArgs,
    ) -> super::rows::Step<'a, (FunctionResult, RemoteTick, Option<f64>)> {
        Box::pin(self.mutation_once(pushes, path, args))
    }

    async fn mutation_once(
        &mut self,
        pushes: &mut PushLane,
        path: RemoteFunction,
        args: ConvexArgs,
    ) -> RemoteResult<(FunctionResult, RemoteTick, Option<f64>)> {
        let store_jobs_before = self.store.jobs().count;
        let connected = self.ensure_connected().await?;
        let (request_id, mut result) = self
            .base
            .mutation_with_request_id(path.into_udf_path(), SyncClient::serialize(args));
        let sent = connected + self.flush_outbound().await?;
        let mut tick = RemoteTick {
            sent,
            ..RemoteTick::default()
        };
        let deadline = self.operation_deadline();
        loop {
            match result.try_recv() {
                Ok(Some(result)) => {
                    let committed = self.mutation_ts.remove(&request_id);
                    self.record_store_jobs(&mut tick, store_jobs_before);
                    return Ok((result, tick, committed));
                }
                Ok(None) => {}
                Err(oneshot::Canceled) => {
                    self.mutation_ts.remove(&request_id);
                    self.record_store_jobs(&mut tick, store_jobs_before);
                    self.carry_tick(tick);
                    return Err(RemoteError::protocol("mutation response channel closed"));
                }
            }
            let received = match self.ensure_before(deadline, "mutation") {
                Ok(()) => self.receive_once_before(pushes, deadline, "mutation").await,
                Err(error) => Err(error),
            };
            match received {
                Ok(received) => tick.merge(received),
                Err(error) => {
                    self.mutation_ts.remove(&request_id);
                    self.record_store_jobs(&mut tick, store_jobs_before);
                    self.carry_tick(tick);
                    return Err(error);
                }
            }
        }
    }

    pub(crate) async fn ensure_connected(&mut self) -> RemoteResult<usize> {
        if !self.auth_configured && self.lifecycle == Lifecycle::Open {
            self.refresh_auth().await?;
        }
        let mut sent = 0;
        if !self.connected {
            if !self.pace() {
                return Err(RemoteError::Transport(
                    "the last connect failed; the session connects again once its wait ends"
                        .to_owned(),
                ));
            }
            self.open().await?;
            sent += 1;
        }
        sent += self.flush_outbound().await?;
        Ok(sent)
    }

    async fn connect_transport(&mut self) -> RemoteResult<()> {
        if self.lifecycle == Lifecycle::Closing {
            return Err(RemoteError::Transport(
                "the remote actor is closing".to_owned(),
            ));
        }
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
        self.connection_count = self.connection_count.saturating_add(1);
        Ok(())
    }

    /// The one connect: a session that lost a connection re-sends its identity, its query set
    /// and every unanswered mutation on the new socket ahead of anything queued for the old one,
    /// since the deployment holds none of it there.
    async fn open(&mut self) -> RemoteResult<()> {
        // A first connection that nothing authenticated yet authenticates through the restart.
        let restart = self.connection_count > 0 || !self.auth_configured;
        self.connect_transport().await?;
        if !restart {
            return Ok(());
        }
        // Gating the resend on a fresh token keeps authenticated queries and mutations from
        // replaying on an unauthenticated connection.
        let token = match &self.config.auth {
            RemoteAuth::None => None,
            RemoteAuth::Fetcher(_) if self.auth_refused => None,
            RemoteAuth::Fetcher(fetcher) => match (fetcher.as_ref())(true).await {
                Ok(token) => Some(token),
                Err(error) => {
                    self.connected = false;
                    return Err(RemoteError::Transport(format!(
                        "no token to resume the session: {}",
                        error.describe()
                    )));
                }
            },
        };
        self.base.restart(token);
        Ok(())
    }

    async fn refresh_auth(&mut self) -> RemoteResult<()> {
        match &self.config.auth {
            RemoteAuth::None => {}
            RemoteAuth::Fetcher(_) if self.auth_refused => {
                self.base.authenticate(AuthenticationToken::None);
            }
            RemoteAuth::Fetcher(fetcher) => {
                let token = (fetcher.as_ref())(false).await?;
                self.base.authenticate(token);
            }
        }
        self.auth_configured = true;
        Ok(())
    }

    pub(crate) async fn flush_outbound(&mut self) -> RemoteResult<usize> {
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

    pub(crate) async fn receive_once_before(
        &mut self,
        pushes: &mut PushLane,
        deadline: u64,
        operation: &'static str,
    ) -> RemoteResult<RemoteTick> {
        let now = self.clock.monotonic_ms();
        let Some(remaining) = deadline.checked_sub(now).filter(|remaining| *remaining > 0) else {
            // A frame the socket received is queued: it is read before the deadline counts.
            if self.transport.queued() == 0 {
                return Err(RemoteError::Timeout(operation));
            }
            return self.receive_once(pushes, Duration::ZERO).await;
        };
        if !self.connected && now >= self.reconnect_at {
            let mut tick = RemoteTick::default();
            let reason = self.last_close_reason.clone();
            self.reconnect_into(&mut tick, reason).await?;
            if tick.reconnected {
                return Ok(tick);
            }
        }
        let timeout = self
            .config
            .timing
            .receive_timeout
            .min(Duration::from_millis(remaining));
        self.receive_once(pushes, timeout).await
    }

    /// One bounded receive, with whatever push verdict it delivered settled before it returns.
    pub(crate) async fn receive_once(
        &mut self,
        pushes: &mut PushLane,
        timeout: Duration,
    ) -> RemoteResult<RemoteTick> {
        let event = self.transport.receive(timeout).await;
        let mut tick = self.receive_event(event).await?;
        tick.sent += self.flush_outbound().await?;
        tick.merge(pushes.settle(self)?);
        Ok(tick)
    }

    pub(crate) async fn receive_event(
        &mut self,
        event: RemoteResult<TransportEvent>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let event = match event {
            Ok(event) => event,
            Err(e) => {
                self.reconnect_into(&mut tick, format!("TransportReceiveError: {e}"))
                    .await?;
                return Ok(tick);
            }
        };
        match event {
            TransportEvent::ServerMessage(message) => {
                tick.received = 1;
                if !matches!(message, ServerMessage::AuthError { .. }) {
                    self.retry.reset();
                }
                match &message {
                    ServerMessage::Transition {
                        start_version,
                        end_version,
                        ..
                    } => {
                        self.results_ts = Some(server_ts_ms(end_version.ts));
                        if end_version.identity > start_version.identity {
                            self.auth_rejections = 0;
                        }
                    }
                    ServerMessage::AuthError { .. } => {
                        self.auth_rejections += 1;
                        if self.auth_rejections > AUTH_CONFIRMATION_ATTEMPTS {
                            self.auth_refused = true;
                        }
                    }
                    ServerMessage::MutationResponse {
                        request_id,
                        ts: Some(ts),
                        ..
                    } => {
                        self.mutation_ts.insert(*request_id, server_ts_ms(*ts));
                    }
                    _ => {}
                }
                match self.base.receive_message(message) {
                    Ok(()) => {}
                    Err(reason) => self.reconnect_into(&mut tick, reason).await?,
                }
            }
            TransportEvent::Timeout => {}
            TransportEvent::Wake => self.wake_armed = None,
            TransportEvent::Online => self.online(),
            TransportEvent::Closed(reason) => self.reconnect_into(&mut tick, reason).await?,
        }
        Ok(tick)
    }

    /// Reconnect after `reason` closed the socket, recording the transition on `tick`.
    async fn reconnect_into(&mut self, tick: &mut RemoteTick, reason: String) -> RemoteResult<()> {
        tick.reconnected = self.reconnect(reason).await?;
        tick.connected = Some(tick.reconnected);
        if tick.reconnected {
            tick.sent += self.flush_outbound().await?;
        }
        Ok(())
    }

    /// Asks the host to wake the actor at `at`, unless an arm already falls due by then.
    pub(crate) fn wake_at(&mut self, at: u64) {
        if self.wake_armed.is_some_and(|armed| armed <= at) {
            return;
        }
        let wait = at.saturating_sub(self.clock.monotonic_ms());
        self.transport.arm_wake(Duration::from_millis(wait));
        self.wake_armed = Some(at);
    }

    /// The host's network came up: the wait the last connect earned ends now, as Convex's client's
    /// `tryReconnectImmediately` cancels its scheduled reconnect, and the failures in a row still
    /// count toward the next wait. The wake that carried it may have been the one armed.
    pub(crate) fn online(&mut self) {
        self.reconnect_at = 0;
        self.wake_armed = None;
    }

    /// Whether a connect may be attempted now; one that may sets the wait before the next.
    fn pace(&mut self) -> bool {
        let now = self.clock.monotonic_ms();
        if now < self.reconnect_at {
            return false;
        }
        self.reconnect_at = now.saturating_add(self.retry.fail());
        true
    }

    pub(crate) async fn reconnect(&mut self, reason: String) -> RemoteResult<bool> {
        self.connected = false;
        self.last_close_reason = reason;
        if !self.pace() {
            return Ok(false);
        }
        match self.open().await {
            Ok(()) => Ok(true),
            Err(error) if error.is_transient() => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Pump the socket until the subscription holds a result, which ends the subscription; what
    /// arrived meanwhile rides on the returned tick, or is carried when the wait fails.
    pub(crate) async fn wait_for_query_result(
        &mut self,
        pushes: &mut PushLane,
        subscriber_id: SubscriberId,
        deadline: u64,
    ) -> RemoteResult<(FunctionResult, RemoteTick)> {
        let mut tick = RemoteTick::default();
        loop {
            if let Some(result) = self.base.take(subscriber_id) {
                return Ok((result, tick));
            }
            match self.wait_once_for_query(pushes, deadline).await {
                Ok(received) => tick.merge(received),
                Err(error) => {
                    self.carry_tick(tick);
                    return Err(error);
                }
            }
        }
    }

    pub(crate) async fn wait_once_for_query(
        &mut self,
        pushes: &mut PushLane,
        deadline: u64,
    ) -> RemoteResult<RemoteTick> {
        self.ensure_before(deadline, "query")?;
        self.receive_once_before(pushes, deadline, "query").await
    }
}

#[must_use]
#[cold]
#[inline(never)]
pub(crate) fn function_result_error(function_name: &str, result: &FunctionResult) -> RemoteError {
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
