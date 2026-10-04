//! The Convex sync session: connecting, authenticating, receiving, and one-shot queries and mutations.

#[cfg(feature = "testkit")]
use std::sync::{Arc, Mutex};
use std::{collections::HashMap, time::Duration};

use futures_channel::oneshot;
use storage::{CURRENT_WIRE_CONTRACT_ID, WIRE_ENDPOINT_PULL};
use uuid::Uuid;

use super::{dispatch::PushLane, server_ts_ms};
use crate::{
    config::{RemoteAuth, RemoteConfig, RemoteFunction, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY},
    protocol,
    push::ReplicaId,
    store::{RemoteClock, RemoteStore},
    sync::{
        FunctionResult, ServerMessage, SessionId, SessionRequestSeqNumber, SubscriberId,
        SyncClient, Value,
    },
    transport::{ConnectRequest, RemoteTransport, TransportEvent},
    ConvexArgs, RemoteError, RemoteResult, RemoteTick,
};

pub struct AcceptedIdentity {
    pub identity_json: Option<String>,
    pub identity_key: String,
    pub json: String,
    pub contract_id: String,
}

pub fn parse_identity_response(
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
    let identity = json
        .get("identity")
        .ok_or_else(|| RemoteError::protocol("embedded:identity result missing identity"))?;
    let identity_json = if identity.is_null() {
        None
    } else {
        identity
            .get("tokenIdentifier")
            .and_then(serde_json::Value::as_str)
            .filter(|value| value.len() <= 1024)
            .ok_or_else(|| {
                RemoteError::protocol("embedded:identity snapshot has invalid tokenIdentifier")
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lifecycle {
    Open,
    Closing,
}

/// The hosted session: the sync client, the socket it speaks over, and the local store its
/// traffic settles into.
pub struct Session {
    pub base: SyncClient,
    pub transport: Box<dyn RemoteTransport + Send>,
    pub store: Box<dyn RemoteStore + Send>,
    pub clock: Box<dyn RemoteClock + Send>,
    pub config: RemoteConfig,
    auth_configured: bool,
    pub connected: bool,
    connection_count: u32,
    /// Whether a [`RemoteTransport::arm_wake`] is outstanding. Arms are advisory and cheap to
    /// duplicate, but a disconnected actor that re-armed on every command would leave one host
    /// timer behind per command in a storm.
    pub reconnect_wake_armed: bool,
    /// When a foreground wait may next retry a lost connection: a refused connect is retried at
    /// the idle actor's reconnect pace, never once per receive.
    reconnect_at: u64,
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
    #[cfg(feature = "testkit")]
    pub actor_trace: Arc<Mutex<Vec<&'static str>>>,
}

impl Session {
    #[must_use]
    pub fn new(
        config: RemoteConfig,
        store: Box<dyn RemoteStore + Send>,
        transport: Box<dyn RemoteTransport + Send>,
        clock: Box<dyn RemoteClock + Send>,
    ) -> Self {
        Self {
            base: SyncClient::new(),
            transport,
            store,
            clock,
            config,
            auth_configured: false,
            connected: false,
            connection_count: 0,
            reconnect_wake_armed: false,
            reconnect_at: 0,
            last_close_reason: "InitialConnect".to_owned(),
            lifecycle: Lifecycle::Open,
            results_ts: None,
            mutation_ts: HashMap::new(),
            carried_tick: RemoteTick::default(),
            #[cfg(feature = "testkit")]
            actor_trace: Arc::new(Mutex::new(Vec::new())),
        }
    }

    #[cfg(feature = "testkit")]
    pub fn trace(&self, step: &'static str) {
        self.actor_trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(step);
    }

    pub fn replica(&self) -> RemoteResult<ReplicaId> {
        ReplicaId::decode(self.store.read(|store| Ok(store.replica().id()?))?)
            .ok_or_else(|| RemoteError::protocol("the store has no replica identity"))
    }

    pub fn record_store_jobs(&self, tick: &mut RemoteTick, before: usize) {
        tick.store_jobs += self.store.jobs().count.saturating_sub(before);
    }

    /// Hold work a turn completed on a call that has no tick to return it on.
    ///
    /// A turn waiting for one hosted result still pumps the socket, so a mutation response can
    /// arrive and settle inside `wait_for_query_result` or the merge prefetch window. That
    /// settlement is durable before either of them returns, and its tick is the only carrier for
    /// the mutation settlements, changed tables, retained revisions, and counters it produced.
    /// Dropping it loses them permanently: nothing re-derives a settlement that already committed.
    pub fn carry_tick(&mut self, tick: RemoteTick) {
        self.carried_tick.merge(tick);
    }

    pub fn ensure_before(&self, deadline: u64, operation: &'static str) -> RemoteResult<()> {
        if self.clock.monotonic_ms() >= deadline {
            Err(RemoteError::Timeout(operation))
        } else {
            Ok(())
        }
    }

    #[must_use]
    pub fn deadline_after(&self, duration: Duration) -> u64 {
        let millis = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        self.clock.monotonic_ms().saturating_add(millis)
    }

    #[must_use]
    pub fn operation_deadline(&self) -> u64 {
        self.deadline_after(self.config.timing.operation_timeout)
    }

    /// One query round trip, boxed so each lane that reads one shares one compiled body.
    pub fn query<'a>(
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

    pub async fn identity(&mut self, pushes: &mut PushLane) -> RemoteResult<String> {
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
        let accepted =
            parse_identity_response(&serde_json::Value::from(value), &[CURRENT_WIRE_CONTRACT_ID])?;
        self.config.runtime.contract_id = accepted.contract_id;
        let key = accepted.identity_key;
        let json = accepted.identity_json;
        self.store
            .write(move |store| Ok(store.identity().write(&key, json.as_deref())?))?;
        Ok(accepted.json)
    }

    /// One mutation round trip, boxed so each lane that sends one shares one compiled body.
    pub fn mutation<'a>(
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
    pub fn mutation_at<'a>(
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
            .mutation_with_request_id(path.into_udf_path(), args);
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
                Err(oneshot::Canceled) if pushes.replay.is_discarding() => {
                    continue;
                }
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

    pub async fn ensure_connected(&mut self) -> RemoteResult<usize> {
        if !self.auth_configured && self.lifecycle == Lifecycle::Open {
            self.refresh_auth().await?;
        }
        let mut sent = 0;
        if !self.connected {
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
            RemoteAuth::Fetcher(fetcher) => {
                let token = (fetcher.as_ref())(false).await?;
                self.base.authenticate(token);
            }
        }
        self.auth_configured = true;
        Ok(())
    }

    pub async fn flush_outbound(&mut self) -> RemoteResult<usize> {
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

    pub async fn receive_once_before(
        &mut self,
        pushes: &mut PushLane,
        deadline: u64,
        operation: &'static str,
    ) -> RemoteResult<RemoteTick> {
        let now = self.clock.monotonic_ms();
        let remaining = deadline
            .checked_sub(now)
            .filter(|remaining| *remaining > 0)
            .ok_or(RemoteError::Timeout(operation))?;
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
    pub async fn receive_once(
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

    pub async fn receive_event(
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
                match &message {
                    ServerMessage::Transition { end_version, .. } => {
                        self.results_ts = Some(server_ts_ms(end_version.ts));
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
                #[cfg(feature = "testkit")]
                let trace_step = match &message {
                    ServerMessage::MutationResponse { .. } => "mutation_response",
                    ServerMessage::Transition { .. } => "transition",
                    _ => "ingress",
                };
                match self.base.receive_message(message) {
                    Ok(()) => {
                        #[cfg(feature = "testkit")]
                        self.trace(trace_step);
                    }
                    Err(reason) => self.reconnect_into(&mut tick, reason).await?,
                }
            }
            TransportEvent::Timeout => {}
            TransportEvent::Wake => self.reconnect_wake_armed = false,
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

    pub async fn reconnect(&mut self, reason: String) -> RemoteResult<bool> {
        self.connected = false;
        self.last_close_reason = reason;
        self.reconnect_at = self
            .clock
            .monotonic_ms()
            .saturating_add(u64::try_from(super::RECONNECT_RETRY_DELAY.as_millis()).unwrap_or(0));
        match self.open().await {
            Ok(()) => Ok(true),
            Err(error) if error.is_transient() => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Pump the socket until the subscription holds a result; what arrived meanwhile rides on
    /// the returned tick, or is carried when the wait fails.
    pub async fn wait_for_query_result(
        &mut self,
        pushes: &mut PushLane,
        subscriber_id: SubscriberId,
        deadline: u64,
    ) -> RemoteResult<(FunctionResult, RemoteTick)> {
        let mut tick = RemoteTick::default();
        loop {
            if let Some(result) = self.base.latest_results().get(&subscriber_id) {
                return Ok((result.clone(), tick));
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

    pub async fn wait_once_for_query(
        &mut self,
        pushes: &mut PushLane,
        deadline: u64,
    ) -> RemoteResult<RemoteTick> {
        self.ensure_before(deadline, "query")?;
        self.receive_once_before(pushes, deadline, "query").await
    }
}

#[must_use]
pub fn function_result_error(function_name: &str, result: &FunctionResult) -> RemoteError {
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
