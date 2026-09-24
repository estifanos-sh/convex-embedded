//! The Convex sync session: connecting, authenticating, receiving, and one-shot queries and mutations.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use convex::{
    base_client::{AuthTokenFetcher, BaseConvexClient, FunctionResult, SubscriberId},
    AuthenticationToken, Value,
};
use convex_sync_types::{SessionId, SessionRequestSeqNumber};
use storage::{CURRENT_WIRE_CONTRACT_ID, WIRE_ENDPOINT_PULL};
use tokio::sync::oneshot;
use uuid::Uuid;

use super::{dispatch::PushLane, server_ts_ms};
use crate::{
    config::{RemoteAuth, RemoteConfig, RemoteFunction, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY},
    protocol,
    push::ReplicaId,
    store::{RemoteClock, RemoteStore},
    transport::{ConnectRequest, RemoteTransport, TransportEvent},
    ConvexArgs, RemoteError, RemoteResult, RemoteTick,
};

pub(crate) struct AcceptedIdentity {
    pub(crate) identity_json: Option<String>,
    pub(crate) identity_key: String,
    pub(crate) json: String,
    pub(crate) contract_id: String,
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

/// The hosted session: the sync client, the socket it speaks over, and the local store its
/// traffic settles into.
pub(crate) struct Session {
    pub(super) base: BaseConvexClient,
    pub(super) transport: Box<dyn RemoteTransport + Send>,
    pub(super) store: Box<dyn RemoteStore + Send>,
    pub(super) clock: Box<dyn RemoteClock + Send>,
    pub(super) config: RemoteConfig,
    auth_configured: bool,
    pub(super) connected: bool,
    connection_count: u32,
    /// Whether a [`RemoteTransport::arm_wake`] is outstanding. Arms are advisory and cheap to
    /// duplicate, but a disconnected actor that re-armed on every command would leave one host
    /// timer behind per command in a storm.
    pub(super) reconnect_wake_armed: bool,
    pub(super) last_close_reason: String,
    /// The server timestamp the newest `Transition` moved `latest_results` to. A page prepared
    /// from those results is authoritative as of this instant, which is what orders its rows
    /// against the settlements' rows in the store.
    pub(super) results_ts: Option<f64>,
    /// Commit timestamps of mutation responses not yet settled, by session request id.
    pub(super) mutation_ts: HashMap<SessionRequestSeqNumber, f64>,
    /// Work an earlier turn completed but had no tick to report it on, held until the next tick
    /// leaves the driver. See [`Session::carry_tick`].
    pub(super) carried_tick: RemoteTick,
    #[cfg(test)]
    pub(super) actor_trace: Arc<Mutex<Vec<&'static str>>>,
}

impl Session {
    pub(super) fn new(
        config: RemoteConfig,
        store: Box<dyn RemoteStore + Send>,
        transport: Box<dyn RemoteTransport + Send>,
        clock: Box<dyn RemoteClock + Send>,
    ) -> Self {
        Self {
            base: BaseConvexClient::new(),
            transport,
            store,
            clock,
            config,
            auth_configured: false,
            connected: false,
            connection_count: 0,
            reconnect_wake_armed: false,
            last_close_reason: "InitialConnect".to_owned(),
            results_ts: None,
            mutation_ts: HashMap::new(),
            carried_tick: RemoteTick::default(),
            #[cfg(test)]
            actor_trace: Arc::new(Mutex::new(Vec::new())),
        }
    }

    #[cfg(test)]
    pub(super) fn trace(&self, step: &'static str) {
        self.actor_trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(step);
    }

    pub(super) fn replica(&self) -> RemoteResult<ReplicaId> {
        ReplicaId::decode(self.store.read(|store| Ok(store.replica().id()?))?)
            .ok_or_else(|| RemoteError::Protocol("the store has no replica identity".to_owned()))
    }

    pub(super) fn record_store_jobs(&self, tick: &mut RemoteTick, before: usize) {
        tick.store_jobs += self.store.jobs().count.saturating_sub(before);
    }

    /// Hold work a turn completed on a call that has no tick to return it on.
    ///
    /// A turn waiting for one hosted result still pumps the socket, so a mutation response can
    /// arrive and settle inside `wait_for_query_result` or the merge prefetch window. That
    /// settlement is durable before either of them returns, and its tick is the only carrier for
    /// the mutation settlements, changed tables, retained revisions, and counters it produced.
    /// Dropping it loses them permanently: nothing re-derives a settlement that already committed.
    pub(super) fn carry_tick(&mut self, tick: RemoteTick) {
        self.carried_tick.merge(tick);
    }

    pub(super) fn ensure_before(&self, deadline: u64, operation: &'static str) -> RemoteResult<()> {
        if self.clock.monotonic_ms() >= deadline {
            Err(RemoteError::Timeout(operation))
        } else {
            Ok(())
        }
    }

    pub(super) fn deadline_after(&self, duration: Duration) -> u64 {
        let millis = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        self.clock.monotonic_ms().saturating_add(millis)
    }

    pub(super) fn operation_deadline(&self) -> u64 {
        self.deadline_after(self.config.timing.operation_timeout)
    }

    pub(super) async fn query(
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

    pub(super) async fn identity(&mut self, pushes: &mut PushLane) -> RemoteResult<String> {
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

    pub(super) async fn mutation(
        &mut self,
        pushes: &mut PushLane,
        path: RemoteFunction,
        args: ConvexArgs,
    ) -> RemoteResult<(FunctionResult, RemoteTick)> {
        let store_jobs_before = self.store.jobs().count;
        let mut tick = RemoteTick::default();
        tick.sent += self.ensure_connected().await?;
        let mut result = self.base.mutation(path.into_udf_path(), args);
        tick.sent += self.flush_outbound().await?;
        let deadline = self.operation_deadline();
        loop {
            match result.try_recv() {
                Ok(result) => {
                    self.record_store_jobs(&mut tick, store_jobs_before);
                    return Ok((result, tick));
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
                Err(oneshot::error::TryRecvError::Closed) if pushes.replay.is_discarding() => {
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
            let received = match self.ensure_before(deadline, "mutation") {
                Ok(()) => self.receive_once_before(pushes, deadline, "mutation").await,
                Err(error) => Err(error),
            };
            match received {
                Ok(received) => tick.merge(received),
                Err(error) => {
                    self.record_store_jobs(&mut tick, store_jobs_before);
                    self.carry_tick(tick);
                    return Err(error);
                }
            }
        }
    }

    pub(super) async fn ensure_connected(&mut self) -> RemoteResult<usize> {
        if !self.auth_configured {
            self.refresh_auth().await?;
        }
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

    pub(super) async fn flush_outbound(&mut self) -> RemoteResult<usize> {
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

    pub(super) async fn receive_once_before(
        &mut self,
        pushes: &mut PushLane,
        deadline: u64,
        operation: &'static str,
    ) -> RemoteResult<RemoteTick> {
        let remaining = deadline
            .checked_sub(self.clock.monotonic_ms())
            .filter(|remaining| *remaining > 0)
            .ok_or(RemoteError::Timeout(operation))?;
        let timeout = self
            .config
            .timing
            .receive_timeout
            .min(Duration::from_millis(remaining));
        self.receive_once(pushes, timeout).await
    }

    /// One bounded receive, with whatever push verdict it delivered settled before it returns.
    pub(super) async fn receive_once(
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

    pub(super) async fn receive_event(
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

    pub(super) async fn reconnect(&mut self, reason: String) -> RemoteResult<bool> {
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

    /// Pump the socket until the subscription holds a result; what arrived meanwhile rides on
    /// the returned tick, or is carried when the wait fails.
    pub(super) async fn wait_for_query_result(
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

    pub(super) async fn wait_once_for_query(
        &mut self,
        pushes: &mut PushLane,
        deadline: u64,
    ) -> RemoteResult<RemoteTick> {
        self.ensure_before(deadline, "query")?;
        self.receive_once_before(pushes, deadline, "query").await
    }
}

pub(super) fn function_result_error(function_name: &str, result: &FunctionResult) -> RemoteError {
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

fn cached_first_token_fetcher(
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
