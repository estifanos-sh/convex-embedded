//! The Convex sync session: connecting, authenticating, receiving, and one-shot queries and mutations.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use convex::{
    base_client::{AuthTokenFetcher, FunctionResult},
    AuthenticationToken, Value,
};
use convex_sync_types::SessionId;
use storage::{CURRENT_WIRE_CONTRACT_ID, WIRE_ENDPOINT_PULL};
use tokio::sync::oneshot;
use uuid::Uuid;

use super::{server_ts_ms, RemoteDriver};
use crate::{
    config::{RemoteAuth, RemoteFunction, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY},
    protocol,
    store::{RemoteClock, RemoteStore},
    transport::{ConnectRequest, RemoteTransport, TransportEvent},
    upload::RemoteUploader,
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

impl<T, S, C, U> RemoteDriver<T, S, C, U>
where
    T: RemoteTransport,
    S: RemoteStore,
    C: RemoteClock,
    U: RemoteUploader,
{
    pub(super) async fn query(
        &mut self,
        path: RemoteFunction,
        args: ConvexArgs,
    ) -> RemoteResult<FunctionResult> {
        self.query_with_tick(path, args)
            .await
            .map(|(result, _tick)| result)
    }

    pub(super) async fn query_with_tick(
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

    pub(super) async fn mutation_with_tick(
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

    pub(super) async fn ensure_connected(&mut self) -> RemoteResult<usize> {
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
        deadline: u64,
        operation: &'static str,
    ) -> RemoteResult<RemoteTick> {
        let timeout = self.receive_timeout_before(deadline, operation)?;
        self.receive_once_with_timeout(timeout).await
    }

    pub(super) async fn receive_once_with_timeout(
        &mut self,
        timeout: Duration,
    ) -> RemoteResult<RemoteTick> {
        let event = self.transport.receive(timeout).await;
        let mut tick = self.receive_event(event).await?;
        tick.sent += self.flush_outbound().await?;
        tick.merge(self.remote_settlement_write()?);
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

    pub(super) async fn wait_for_query_result_with_tick(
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

    pub(super) async fn wait_once_for_query(&mut self, deadline: u64) -> RemoteResult<RemoteTick> {
        self.ensure_before(deadline, "query")?;
        self.receive_once_before(deadline, "query").await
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
