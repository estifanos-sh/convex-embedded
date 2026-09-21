//! The remote receiver: the replication client. On native it is a tokio client behind the
//! storage thread; in the browser it is a resident actor the worker drives frame by frame.

use std::sync::Arc;
#[cfg(target_arch = "wasm32")]
use std::sync::Mutex;
use std::time::Duration;

use convex::AuthenticationToken;
use futures_util::future::{BoxFuture, FutureExt};
use napi::{
    bindgen_prelude::{Promise, Uint8Array},
    threadsafe_function::{ErrorStrategy, ThreadsafeFunction, ThreadsafeFunctionCallMode},
    Env, JsFunction, JsObject,
};
use napi_derive::napi;
#[cfg(not(target_arch = "wasm32"))]
use remote::RemoteClient;
use remote::{
    DeploymentUrl, RemoteAuth, RemoteConfig, RemoteCursor, RemoteError, RemoteResult, RemoteScope,
    RemoteSubscription, RemoteTick, RemoteTiming,
};
#[cfg(target_arch = "wasm32")]
use remote::{HostIngress, RemoteCommands, RemoteDriver, RemoteHandle};

#[cfg(target_arch = "wasm32")]
use crate::lane::lock;
use crate::lane::{store_closed, Inner, Lane};
#[cfg(target_arch = "wasm32")]
use crate::remote::browser::{NapiBrowserTransport, NapiBrowserUploader};
#[cfg(not(test))]
use crate::remote::store::LaneStore;

#[napi(object)]
pub struct JsRemoteStartOptions {
    pub auth: Option<JsFunction>,
    pub convex_client_header: Option<String>,
    pub module_graph_hash: String,
    pub notify: Option<JsFunction>,
    pub operation_timeout_ms: Option<u32>,
    pub contract_id: String,
    pub receive_timeout_ms: Option<u32>,
    pub schema_hash: String,
    pub transport: Option<JsObject>,
    pub url: String,
}

#[napi(object)]
pub struct JsRemoteConnect {
    pub url: String,
}

#[napi(object)]
pub struct JsRemoteSend {
    pub message: String,
}

#[napi(object)]
pub struct JsRemoteSleep {
    pub timeout_ms: u32,
}

#[napi(object)]
pub struct JsRemoteArmWake {
    pub delay_ms: u32,
}

#[napi(object)]
pub struct JsRemoteUpload {
    pub bytes: Uint8Array,
    pub content_type: Option<String>,
    pub local_storage_id: String,
    pub sha256: String,
    pub size: f64,
    pub upload_url: String,
}

#[napi(object)]
pub struct JsRemoteUploadReceipt {
    pub storage_id: String,
}

#[napi(object)]
pub struct JsReroot {
    pub table: String,
    pub id: String,
    pub rev_id: String,
}

/// Bounded, live-only reason a replay was rejected. Never persisted; the durable disposition
/// stays the closed settlement `code`.
#[napi(object)]
pub struct JsRemoteMutationCause {
    /// Convex application error code the failure carried, when it had one.
    pub code: Option<String>,
    pub message: String,
}

#[napi(object)]
pub struct JsRemoteMutationSettlement {
    pub mutation_id: String,
    pub function_name: String,
    pub outcome: String,
    pub code: Option<String>,
    pub cause: Option<JsRemoteMutationCause>,
    pub retained_revisions: Vec<JsReroot>,
    pub hosted_ms: f64,
}

#[napi(object)]
pub struct JsRemotePending {
    pub inflight: u32,
    pub mutations: u32,
    pub refused: u32,
    pub scope: u32,
    pub settlements: u32,
    pub uploads: u32,
}

#[napi(object)]
pub struct JsRemoteTick {
    pub connected: Option<bool>,
    pub changed_tables: Vec<String>,
    pub rows_applied: u32,
    pub pull_attempted: u32,
    pub push_accepted: u32,
    pub push_attempted: u32,
    pub received: u32,
    pub reconnected: bool,
    pub pushed: u32,
    pub push_failed: u32,
    pub push_conflicts: u32,
    pub push_rebases: u32,
    pub retained_revisions: Vec<JsReroot>,
    pub settlements: Vec<JsRemoteMutationSettlement>,
    pub sent: u32,
    pub store_jobs: u32,
    pub store_writes: u32,
    pub store_wait_ms: f64,
    pub turn_ms: f64,
    pub push_hosted_ms_max: f64,
    pub receive_ms: f64,
    pub settle_ms: f64,
    pub dispatch_ms: f64,
    pub plan_ms: f64,
    pub page_write_ms: f64,
    pub hosted_wait_ms: f64,
    pub pull_changes_applied: u32,
    pub pull_snapshots: u32,
    pub pull_diagnostics: u32,
    pub pull_error: Option<String>,
    pub push_error: Option<String>,
    pub changed_results: Vec<String>,
    pub pending: Option<JsRemotePending>,
}

#[napi(object)]
pub struct JsRemoteDocPush {
    pub state: String,
    pub tick: JsRemoteTick,
}

mod browser;
mod store;

#[cfg(test)]
pub(crate) use store::LaneStore;

type Notify = ThreadsafeFunction<JsRemoteTick, ErrorStrategy::Fatal>;

#[napi]
pub struct Remote {
    pub(crate) lane: Lane,
}

impl Remote {
    fn resident(&self) -> napi::Result<Resident> {
        self.lane
            .lock()
            .as_ref()
            .and_then(|inner| inner.remote.clone())
            .ok_or_else(|| napi::Error::from_reason("remote client is not started"))
    }
}

#[napi]
impl Remote {
    #[napi]
    pub fn start(&self, mut options: JsRemoteStartOptions) -> napi::Result<()> {
        let notify = options
            .notify
            .take()
            .map(|notify| {
                notify.create_threadsafe_function::<JsRemoteTick, JsRemoteTick, _, ErrorStrategy::Fatal>(
                    0,
                    |ctx| Ok(vec![ctx.value]),
                )
            })
            .transpose()?;
        let transport = options.transport.take();
        let config = options.decode()?;
        let mut inner = self.lane.lock();
        let inner = inner.as_mut().ok_or_else(store_closed)?;
        if inner.remote.is_some() {
            return Err(napi::Error::from_reason("remote client is already started"));
        }
        inner.remote = Some(Resident::open(inner, config, transport, notify)?);
        Ok(())
    }

    #[napi]
    pub fn close(&self, env: Env) -> napi::Result<JsObject> {
        let remote = self
            .lane
            .lock()
            .as_mut()
            .and_then(|inner| inner.remote.take());
        execute_boxed_future(
            env,
            async move {
                if let Some(remote) = remote {
                    remote.close().await.map_err(remote_error)?;
                }
                Ok(())
            }
            .boxed(),
        )
    }

    #[napi]
    pub fn pull(&self, env: Env, local_progress: bool) -> napi::Result<JsObject> {
        let remote = self.resident()?;
        execute_boxed_future(
            env,
            async move {
                remote
                    .pull(local_progress)
                    .await
                    .map(JsRemoteTick::encode)
                    .map_err(remote_error)
            }
            .boxed(),
        )
    }

    #[napi]
    pub fn identity(&self, env: Env) -> napi::Result<JsObject> {
        let remote = self.resident()?;
        execute_boxed_future(
            env,
            async move { remote.identity().await.map_err(remote_error) }.boxed(),
        )
    }

    #[napi]
    pub fn doc_push(&self, env: Env) -> napi::Result<JsObject> {
        let remote = self.resident()?;
        execute_boxed_future(
            env,
            async move {
                remote
                    .doc_push()
                    .await
                    .map(JsRemoteDocPush::encode)
                    .map_err(remote_error)
            }
            .boxed(),
        )
    }

    #[napi]
    pub fn scope_write(&self, env: Env, scope_json: String) -> napi::Result<JsObject> {
        let remote = self.resident()?;
        execute_boxed_future(
            env,
            async move {
                let scope = remote_scope(&scope_json)?;
                remote.scope_write(scope).await.map_err(remote_error)
            }
            .boxed(),
        )
    }
}

/// The native replication client, running the actor on its own thread.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub(crate) struct Resident {
    client: RemoteClient,
}

#[cfg(not(target_arch = "wasm32"))]
impl Resident {
    fn open(
        inner: &Inner,
        config: RemoteConfig,
        _transport: Option<JsObject>,
        notify: Option<Notify>,
    ) -> napi::Result<Self> {
        let client = RemoteClient::open_with_store(config, LaneStore::new(inner.jobs.clone()))
            .map_err(remote_error)?;
        napi::bindgen_prelude::within_runtime_if_available(|| {
            client.start_with_observer(move |tick| {
                if let Some(notify) = notify.as_ref() {
                    notify.call(
                        JsRemoteTick::encode(tick),
                        ThreadsafeFunctionCallMode::NonBlocking,
                    );
                }
            })
        })
        .map_err(remote_error)?;
        Ok(Self { client })
    }

    /// A native pull converges, so it drains uploads regardless of the host's local-progress claim.
    async fn pull(&self, _local_progress: bool) -> RemoteResult<RemoteTick> {
        self.client.pull().await
    }

    async fn identity(&self) -> RemoteResult<String> {
        self.client.identity().await
    }

    async fn doc_push(&self) -> RemoteResult<remote::driver::RemoteDocPush> {
        self.client.doc_push().await
    }

    async fn scope_write(&self, scope: RemoteScope) -> RemoteResult<()> {
        self.client.scope_write(scope).await
    }

    pub(crate) async fn close(self) -> RemoteResult<()> {
        self.client.close().await
    }
}

/// The resident browser actor: its ingress channel, and the driver and command stream until
/// `run` claims them.
#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
pub(crate) struct Resident {
    ingress: Arc<HostIngress>,
    state: Arc<Mutex<ActorState>>,
}

/// Bounds the browser transport's queued actor frames and bytes before it refuses more.
#[cfg(target_arch = "wasm32")]
const REMOTE_INGRESS_FRAMES: usize = 128;
#[cfg(target_arch = "wasm32")]
const REMOTE_INGRESS_BYTES: usize = 32 * 1024 * 1024;

#[cfg(target_arch = "wasm32")]
struct ActorState {
    /// The command stream the resident actor has not claimed yet. `run` takes it once.
    commands: Option<RemoteCommands>,
    /// The driver until `run` claims it; `None` once the actor owns it.
    driver: Option<RemoteDriver>,
    handle: Option<RemoteHandle>,
    notify: Option<Notify>,
}

#[cfg(target_arch = "wasm32")]
impl Resident {
    fn open(
        inner: &Inner,
        config: RemoteConfig,
        transport: Option<JsObject>,
        notify: Option<Notify>,
    ) -> napi::Result<Self> {
        let transport = transport.ok_or_else(|| {
            napi::Error::from_reason("browser remote requires an internal transport")
        })?;
        let run_store_job: JsFunction = transport.get_named_property("runStoreJob")?;
        let store = inner.store.clone();
        let store_lane = run_store_job
            .create_threadsafe_function::<crate::lane::Job, (), _, ErrorStrategy::Fatal>(
                0,
                move |ctx| {
                    (ctx.value)(&store);
                    Ok(Vec::<()>::new())
                },
            )?;
        let (ingress, signals) = HostIngress::new(REMOTE_INGRESS_FRAMES, REMOTE_INGRESS_BYTES);
        let driver = RemoteDriver::open(
            config,
            LaneStore::new(store_lane),
            NapiBrowserTransport::new(&transport, signals)?,
            remote::SystemClock::default(),
            NapiBrowserUploader::new(&transport)?,
        );
        let (handle, commands) = RemoteCommands::new();
        Ok(Self {
            ingress: Arc::new(ingress),
            state: Arc::new(Mutex::new(ActorState {
                commands: Some(commands),
                driver: Some(driver),
                handle: Some(handle),
                notify,
            })),
        })
    }

    /// The command end of the resident actor, or the error a closed actor reports.
    fn handle(&self) -> RemoteResult<RemoteHandle> {
        lock(&self.state)
            .handle
            .clone()
            .ok_or_else(|| RemoteError::Command("browser remote actor is closed".to_owned()))
    }

    async fn pull(&self, local_progress: bool) -> RemoteResult<RemoteTick> {
        self.handle()?.pull_ready(local_progress).await
    }

    async fn identity(&self) -> RemoteResult<String> {
        self.handle()?.identity().await
    }

    async fn doc_push(&self) -> RemoteResult<remote::driver::RemoteDocPush> {
        self.handle()?.doc_push().await
    }

    async fn scope_write(&self, scope: RemoteScope) -> RemoteResult<()> {
        self.handle()?.queue_scope_write(scope)
    }

    pub(crate) async fn close(self) -> RemoteResult<()> {
        let (handle, driver) = {
            let mut state = lock(&self.state);
            // A driver still in state is an actor that never claimed it: dropping the command
            // stream retires the handle, and this close owns the driver itself.
            (state.handle.take(), state.driver.take())
        };
        if let Some(mut driver) = driver {
            lock(&self.state).commands = None;
            return driver.close().await;
        }
        match handle {
            Some(handle) => handle.close().await,
            None => Ok(()),
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[napi]
impl Remote {
    /// Run the browser remote driver as a resident actor for the store's lifetime.
    ///
    /// `execute_boxed_future` puts the future on its own thread with a `block_on`, exactly as
    /// napi's wasm codegen does for an `async fn`; this one simply never resolves until the actor
    /// is closed, so the driver stays alive across calls instead of being rebuilt for each one.
    #[napi]
    pub fn run(&self, env: Env) -> napi::Result<JsObject> {
        let remote = self.resident()?;
        let (driver, commands, notify) = {
            let mut state = lock(&remote.state);
            let Some(commands) = state.commands.take() else {
                return Err(napi::Error::from_reason(
                    "browser remote actor is not resident",
                ));
            };
            let Some(driver) = state.driver.take() else {
                return Err(napi::Error::from_reason(
                    "browser remote actor is already running",
                ));
            };
            (driver, commands, state.notify.take())
        };
        execute_boxed_future(
            env,
            driver
                .run(commands, move |tick| {
                    if let Some(notify) = notify.as_ref() {
                        notify.call(
                            JsRemoteTick::encode(tick),
                            ThreadsafeFunctionCallMode::NonBlocking,
                        );
                    }
                })
                .map(|result| result.map_err(remote_error))
                .boxed(),
        )
    }

    /// Offers one socket frame to the remote actor, reporting whether the channel took it.
    ///
    /// The host calls this from the worker thread the actor's store jobs run on, so it may never
    /// wait on the actor: ingress into the channel is non-blocking in this direction, and only the
    /// actor ever calls back the other way. `false` is the host's cue to fail its own input.
    #[napi]
    #[must_use]
    pub fn transport_frame(&self, message: String) -> bool {
        self.resident()
            .map_or(true, |remote| remote.ingress.frame(message))
    }

    #[napi]
    pub fn transport_closed(&self, reason: String) {
        if let Ok(remote) = self.resident() {
            remote.ingress.closed(reason);
        }
    }

    #[napi]
    pub fn transport_wake(&self) {
        if let Ok(remote) = self.resident() {
            remote.ingress.wake();
        }
    }
}

pub(crate) fn execute_boxed_future<T>(
    env: Env,
    future: BoxFuture<'static, napi::Result<T>>,
) -> napi::Result<JsObject>
where
    T: napi::bindgen_prelude::ToNapiValue + Send + 'static,
{
    env.execute_tokio_future(future, |_, value| Ok(value))
}

impl JsRemoteStartOptions {
    pub(crate) fn decode(self) -> napi::Result<RemoteConfig> {
        let deployment_url = DeploymentUrl::parse(&self.url).map_err(remote_error)?;
        let mut config = RemoteConfig::new(deployment_url);
        if let Some(header) = self.convex_client_header {
            config.convex_client_header =
                remote::ConvexClientHeader::new(header).map_err(remote_error)?;
        }
        if let Some(auth) = self.auth {
            config.auth = remote_auth_fetcher(&auth)?;
        }
        config.runtime = storage::RuntimeWireIdentity {
            schema_hash: self.schema_hash,
            module_graph_hash: self.module_graph_hash,
            contract_id: self.contract_id,
        };
        config.timing = RemoteTiming {
            receive_timeout: self
                .receive_timeout_ms
                .map_or_else(|| RemoteTiming::default().receive_timeout, millis),
            operation_timeout: self
                .operation_timeout_ms
                .map_or_else(|| RemoteTiming::default().operation_timeout, millis),
        };
        Ok(config)
    }
}

fn remote_auth_fetcher(function: &JsFunction) -> napi::Result<RemoteAuth> {
    let tsfn: ThreadsafeFunction<bool, ErrorStrategy::Fatal> = function
        .create_threadsafe_function(0, |ctx| {
            let mut request = ctx.env.create_object()?;
            request.set_named_property("forceRefreshToken", ctx.value)?;
            Ok::<Vec<JsObject>, napi::Error>(vec![request])
        })?;
    Ok(RemoteAuth::Fetcher(Arc::new(Box::new(
        move |force_refresh| {
            let tsfn = tsfn.clone();
            Box::pin(async move {
                let promise: Promise<Option<String>> = tsfn
                    .call_async(force_refresh)
                    .await
                    .map_err(|e| anyhow::anyhow!("auth.fetchToken failed to call: {e}"))?;
                let token = promise
                    .await
                    .map_err(|e| anyhow::anyhow!("auth.fetchToken rejected: {e}"))?;
                Ok(token.map_or(AuthenticationToken::None, AuthenticationToken::User))
            })
        },
    ))))
}

fn millis(value: u32) -> Duration {
    Duration::from_millis(u64::from(value))
}

impl JsRemoteTick {
    pub(crate) fn encode(tick: RemoteTick) -> Self {
        JsRemoteTick {
            connected: tick.connected,
            changed_tables: tick.changed_tables,
            rows_applied: saturating_u32(tick.rows_applied),
            pull_attempted: saturating_u32(tick.pull_attempted),
            push_accepted: saturating_u32(tick.push_accepted),
            push_attempted: saturating_u32(tick.push_attempted),
            received: saturating_u32(tick.received),
            reconnected: tick.reconnected,
            pushed: saturating_u32(tick.pushed),
            push_failed: saturating_u32(tick.push_failed),
            push_conflicts: saturating_u32(tick.push_conflicts),
            push_rebases: saturating_u32(tick.push_rebases),
            retained_revisions: tick
                .retained_revisions
                .into_iter()
                .map(JsReroot::encode)
                .collect(),
            settlements: tick
                .settlements
                .into_iter()
                .map(JsRemoteMutationSettlement::encode)
                .collect(),
            sent: saturating_u32(tick.sent),
            store_jobs: saturating_u32(tick.store_jobs),
            store_writes: saturating_u32(tick.store_writes),
            store_wait_ms: ms(tick.store_wait_ms),
            turn_ms: ms(tick.turn_ms),
            push_hosted_ms_max: ms(tick.push_hosted_ms_max),
            receive_ms: ms(tick.receive_ms),
            settle_ms: ms(tick.settle_ms),
            dispatch_ms: ms(tick.dispatch_ms),
            plan_ms: ms(tick.plan_ms),
            page_write_ms: ms(tick.page_write_ms),
            hosted_wait_ms: ms(tick.hosted_wait_ms),
            pull_changes_applied: saturating_u32(tick.pull_changes_applied),
            pull_snapshots: saturating_u32(tick.pull_snapshots),
            pull_diagnostics: saturating_u32(tick.pull_diagnostics),
            pull_error: tick.pull_error,
            push_error: tick.push_error,
            changed_results: tick.changed_results,
            pending: tick.pending.map(|pending| JsRemotePending {
                inflight: saturating_u32(pending.inflight),
                mutations: saturating_u32(pending.mutations),
                refused: saturating_u32(pending.refused),
                scope: saturating_u32(pending.scope),
                settlements: saturating_u32(pending.settlements),
                uploads: saturating_u32(pending.uploads),
            }),
        }
    }
}

impl JsReroot {
    pub(crate) fn encode(reroot: storage::RetainedRevision) -> Self {
        JsReroot {
            table: reroot.table,
            id: reroot.local_document_id,
            rev_id: reroot.server_rev_id.unwrap_or(reroot.archived_rev_id),
        }
    }
}

impl JsRemoteMutationSettlement {
    pub(crate) fn encode(settlement: remote::RemoteMutationSettlement) -> Self {
        JsRemoteMutationSettlement {
            mutation_id: settlement.mutation_id,
            function_name: settlement.function,
            outcome: settlement.outcome.as_str().to_owned(),
            code: settlement.outcome.code().map(str::to_owned),
            cause: settlement.cause.map(|cause| JsRemoteMutationCause {
                code: cause.code,
                message: cause.message,
            }),
            retained_revisions: settlement
                .retained_revisions
                .into_iter()
                .map(JsReroot::encode)
                .collect(),
            hosted_ms: ms(settlement.hosted_ms),
        }
    }
}

impl JsRemoteDocPush {
    pub(crate) fn encode(pushed: remote::driver::RemoteDocPush) -> Self {
        JsRemoteDocPush {
            state: match pushed.state {
                remote::driver::RemoteDocPushState::Blocked => "blocked",
                remote::driver::RemoteDocPushState::Settled => "settled",
                remote::driver::RemoteDocPushState::Stale => "stale",
            }
            .to_owned(),
            tick: JsRemoteTick::encode(pushed.tick),
        }
    }
}

fn saturating_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// A duration for JavaScript: exact below 49 days, the saturated bound beyond.
fn ms(value: u64) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}

/// Integral milliseconds from JavaScript, or the error a fraction or an out-of-range double is.
pub(crate) fn integral_ms(value: f64) -> napi::Result<i64> {
    remote::Number::decode(value)
        .ok_or_else(|| napi::Error::from_reason("pushEnvelopeNowMs must be integral milliseconds"))
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "passed as a fn item to Result::map_err, which hands over the error by value"
)]
pub(crate) fn remote_error(e: RemoteError) -> napi::Error {
    napi::Error::from_reason(e.to_string())
}

/// Decode the exact set of hosted query subscriptions published by the JS runtime.
fn remote_scope(scope_json: &str) -> napi::Result<RemoteScope> {
    let parsed: serde_json::Value = serde_json::from_str(scope_json)
        .map_err(|error| napi::Error::from_reason(format!("scope was not JSON: {error}")))?;
    let serde_json::Value::Object(fields) = parsed else {
        return Err(napi::Error::from_reason("scope must be a JSON object"));
    };
    let Some(serde_json::Value::Array(values)) = fields.get("subscriptions") else {
        return Err(napi::Error::from_reason(
            "scope subscriptions must be an array",
        ));
    };
    let subscriptions = values
        .iter()
        .map(|value| {
            let serde_json::Value::Object(subscription) = value else {
                return Err(napi::Error::from_reason(
                    "scope subscription must be an object",
                ));
            };
            let Some(pull_fn) = subscription.get("fn").and_then(serde_json::Value::as_str) else {
                return Err(napi::Error::from_reason(
                    "scope subscription fn must be a string",
                ));
            };
            let Some(pull_args) = subscription.get("args") else {
                return Err(napi::Error::from_reason(
                    "scope subscription args are required",
                ));
            };
            let cursor = match subscription.get("cursor") {
                None => None,
                Some(serde_json::Value::Object(cursor)) => {
                    let Some(path) = cursor.get("path").and_then(serde_json::Value::as_str) else {
                        return Err(napi::Error::from_reason(
                            "scope subscription cursor path must be a string",
                        ));
                    };
                    let Some(boundary) = cursor.get("boundary") else {
                        return Err(napi::Error::from_reason(
                            "scope subscription cursor boundary is required",
                        ));
                    };
                    Some(RemoteCursor {
                        path: path.to_owned(),
                        boundary: boundary.clone(),
                    })
                }
                Some(_) => {
                    return Err(napi::Error::from_reason(
                        "scope subscription cursor must be an object",
                    ));
                }
            };
            let result_cache_key = match subscription.get("resultCacheKey") {
                Some(serde_json::Value::String(key)) => Some(key.clone()),
                _ => {
                    return Err(napi::Error::from_reason(
                        "scope subscription resultCacheKey must be a string",
                    ));
                }
            };
            Ok(RemoteSubscription {
                pull_fn: pull_fn.to_owned(),
                pull_args: pull_args.clone(),
                result_cache_key,
                cursor,
            })
        })
        .collect::<napi::Result<Vec<_>>>()?;
    Ok(RemoteScope { subscriptions })
}
