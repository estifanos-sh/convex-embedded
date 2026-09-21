//! The remote receiver: the replication client. On native it is a tokio client behind the
//! storage thread; in the browser it is a resident actor the worker drives frame by frame.

#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicU64, AtomicUsize};
use std::sync::Arc;
#[cfg(target_arch = "wasm32")]
use std::sync::Mutex;
use std::time::Duration;

use convex::AuthenticationToken;
#[cfg(target_arch = "wasm32")]
use futures_util::future::{BoxFuture, FutureExt};
#[cfg(target_arch = "wasm32")]
use napi::Env;
use napi::{
    bindgen_prelude::{Promise, Uint8Array},
    threadsafe_function::{ErrorStrategy, ThreadsafeFunction, ThreadsafeFunctionCallMode},
    JsFunction, JsObject,
};
use napi_derive::napi;
#[cfg(not(target_arch = "wasm32"))]
use remote::RemoteClient;
use remote::{
    DeploymentUrl, RemoteAuth, RemoteConfig, RemoteCursor, RemoteError, RemoteScope,
    RemoteSubscription, RemoteTiming,
};
#[cfg(target_arch = "wasm32")]
use remote::{HostIngress, RemoteResult};
#[cfg(target_arch = "wasm32")]
use remote::{RemoteCommands, RemoteDriver, RemoteHandle};

#[cfg(target_arch = "wasm32")]
use crate::lane::lock;
use crate::lane::{store_closed, Lane};
#[cfg(target_arch = "wasm32")]
use crate::remote::browser::{NapiBrowserTransport, NapiBrowserUploader, NapiRemoteClock};
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use crate::remote::store::NativeRemoteStore;
#[cfg(target_arch = "wasm32")]
use crate::remote::store::{WasmRemoteStore, WasmStoreJob};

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

#[napi]
pub struct Remote {
    lane: Lane,
}

impl Remote {
    pub(crate) const fn new(lane: Lane) -> Self {
        Self { lane }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) type Resident = RemoteClient;

#[cfg(not(target_arch = "wasm32"))]
impl Remote {
    fn client(&self) -> napi::Result<RemoteClient> {
        self.lane
            .lock()
            .as_ref()
            .and_then(|inner| inner.remote.clone())
            .ok_or_else(|| napi::Error::from_reason("remote client is not started"))
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[napi]
impl Remote {
    #[napi]
    pub fn start(&self, mut options: JsRemoteStartOptions) -> napi::Result<()> {
        let notify = options
            .notify
            .take()
            .map(|notify| {
                notify.create_threadsafe_function::<
                    JsRemoteTick,
                    JsRemoteTick,
                    _,
                    ErrorStrategy::Fatal,
                >(0, |ctx| Ok(vec![ctx.value]))
            })
            .transpose()?;
        let config = options.decode()?;
        let mut inner = self.lane.lock();
        let inner = inner.as_mut().ok_or_else(store_closed)?;
        if inner.remote.is_some() {
            return Err(napi::Error::from_reason("remote client is already started"));
        }
        let remote = RemoteClient::open_with_store(
            config,
            Box::new(NativeRemoteStore {
                jobs: inner.jobs.clone(),
                job_count: Arc::new(AtomicUsize::new(0)),
                write_count: Arc::new(AtomicUsize::new(0)),
                wait_ms: Arc::new(AtomicU64::new(0)),
            }),
        )
        .map_err(remote_error)?;
        napi::bindgen_prelude::within_runtime_if_available(|| {
            if let Some(notify) = notify {
                remote.start_with_observer(move |tick| {
                    notify.call(
                        JsRemoteTick::encode(tick),
                        ThreadsafeFunctionCallMode::NonBlocking,
                    );
                })
            } else {
                remote.start()
            }
        })
        .map_err(remote_error)?;
        inner.remote = Some(remote);
        Ok(())
    }

    #[napi]
    pub async fn close(&self) -> napi::Result<()> {
        let remote = self
            .lane
            .lock()
            .as_mut()
            .and_then(|inner| inner.remote.take());
        if let Some(remote) = remote {
            remote.close().await.map_err(remote_error)?;
        }
        Ok(())
    }

    #[napi]
    pub async fn pull(&self, _local_progress: bool) -> napi::Result<JsRemoteTick> {
        let remote = self.client()?;
        remote
            .pull()
            .await
            .map(JsRemoteTick::encode)
            .map_err(remote_error)
    }

    #[napi]
    pub async fn identity(&self) -> napi::Result<String> {
        let remote = self.client()?;
        remote.identity().await.map_err(remote_error)
    }

    #[napi]
    pub async fn doc_push(&self) -> napi::Result<JsRemoteDocPush> {
        let remote = self.client()?;
        remote
            .doc_push()
            .await
            .map(JsRemoteDocPush::encode)
            .map_err(remote_error)
    }

    #[napi]
    pub async fn scope_write(&self, scope_json: String) -> napi::Result<()> {
        let scope = remote_scope(&scope_json)?;
        let remote = self.client()?;
        remote.scope_write(scope).await.map_err(remote_error)
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) type Resident = WasmRemoteHandle;

#[cfg(target_arch = "wasm32")]
impl Remote {
    fn resident(&self) -> napi::Result<WasmRemoteHandle> {
        self.lane
            .lock()
            .as_ref()
            .and_then(|inner| inner.remote.as_ref().map(WasmRemoteHandle::clone))
            .ok_or_else(|| napi::Error::from_reason("remote client is not started"))
    }

    /// The command end of the resident actor, or the error a not-started remote reports.
    fn handle(&self) -> napi::Result<RemoteHandle> {
        lock(&self.resident()?.state)
            .handle
            .clone()
            .ok_or_else(|| napi::Error::from_reason("browser remote actor is closed"))
    }

    fn ingress(&self) -> Option<Arc<HostIngress>> {
        self.lane
            .lock()
            .as_ref()
            .and_then(|inner| inner.remote.as_ref())
            .map(|remote| Arc::clone(&remote.ingress))
    }
}

#[cfg(target_arch = "wasm32")]
#[napi]
impl Remote {
    #[napi]
    pub fn start(&self, mut options: JsRemoteStartOptions) -> napi::Result<()> {
        let transport = options.transport.take().ok_or_else(|| {
            napi::Error::from_reason("browser remote requires an internal transport")
        })?;
        let notify = options
            .notify
            .take()
            .map(|notify| {
                notify.create_threadsafe_function::<
                    JsRemoteTick,
                    JsRemoteTick,
                    _,
                    ErrorStrategy::Fatal,
                >(0, |ctx| Ok(vec![ctx.value]))
            })
            .transpose()?;
        let arm_wake: JsFunction = transport.get_named_property("armWake")?;
        let close: JsFunction = transport.get_named_property("close")?;
        let connect: JsFunction = transport.get_named_property("connect")?;
        let run_store_job: JsFunction = transport.get_named_property("runStoreJob")?;
        let send: JsFunction = transport.get_named_property("send")?;
        let sleep: JsFunction = transport.get_named_property("sleep")?;
        let upload: JsFunction = transport.get_named_property("upload")?;
        let arm_wake = arm_wake.create_threadsafe_function::<
            JsRemoteArmWake,
            JsRemoteArmWake,
            _,
            ErrorStrategy::Fatal,
        >(0, |ctx| Ok(vec![ctx.value]))?;
        let close = close
            .create_threadsafe_function::<(), (), _, ErrorStrategy::Fatal>(0, |_| {
                Ok(Vec::<()>::new())
            })?;
        let connect = connect.create_threadsafe_function::<
            JsRemoteConnect,
            JsRemoteConnect,
            _,
            ErrorStrategy::Fatal,
        >(0, |ctx| Ok(vec![ctx.value]))?;
        let sleep = sleep
            .create_threadsafe_function::<JsRemoteSleep, JsRemoteSleep, _, ErrorStrategy::Fatal>(
                0,
                |ctx| Ok(vec![ctx.value]),
            )?;
        let send = send
            .create_threadsafe_function::<JsRemoteSend, JsRemoteSend, _, ErrorStrategy::Fatal>(
                0,
                |ctx| Ok(vec![ctx.value]),
            )?;
        let upload = upload
            .create_threadsafe_function::<JsRemoteUpload, JsRemoteUpload, _, ErrorStrategy::Fatal>(
                0,
                |ctx| Ok(vec![ctx.value]),
            )?;
        let config = JsRemoteStartOptions::decode(options)?;
        let mut inner = self.lane.lock();
        let inner = inner.as_mut().ok_or_else(store_closed)?;
        if inner.remote.is_some() {
            return Err(napi::Error::from_reason("remote client is already started"));
        }
        let store = inner.store.clone();
        let store_lane = run_store_job
            .create_threadsafe_function::<WasmStoreJob, (), _, ErrorStrategy::Fatal>(
                0,
                move |ctx| {
                    (ctx.value.work)(&store);
                    Ok(Vec::<()>::new())
                },
            )?;
        let (ingress, signals) = HostIngress::new(REMOTE_INGRESS_FRAMES, REMOTE_INGRESS_BYTES);
        let socket = NapiBrowserTransport::new(arm_wake, close, connect, send, signals, sleep);
        let clock = NapiRemoteClock::new();
        let uploader = NapiBrowserUploader::new(upload);
        let driver = RemoteDriver::open_with_store_and_uploader(
            config,
            WasmRemoteStore::new(store_lane),
            socket,
            clock,
            uploader,
        );
        inner.remote = Some(start_wasm_remote_actor(driver, ingress, notify));
        Ok(())
    }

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
                    close_wasm_remote(remote).await.map_err(remote_error)?;
                }
                Ok(())
            }
            .boxed(),
        )
    }

    #[napi]
    pub fn pull(&self, env: Env, local_progress: bool) -> napi::Result<JsObject> {
        let handle = self.handle()?;
        execute_boxed_future(
            env,
            async move {
                handle
                    .pull_ready(local_progress)
                    .await
                    .map(JsRemoteTick::encode)
                    .map_err(remote_error)
            }
            .boxed(),
        )
    }

    #[napi]
    pub fn identity(&self, env: Env) -> napi::Result<JsObject> {
        let handle = self.handle()?;
        execute_boxed_future(
            env,
            async move { handle.identity().await.map_err(remote_error) }.boxed(),
        )
    }

    #[napi]
    pub fn doc_push(&self, env: Env) -> napi::Result<JsObject> {
        let handle = self.handle()?;
        execute_boxed_future(
            env,
            async move {
                handle
                    .doc_push()
                    .await
                    .map(JsRemoteDocPush::encode)
                    .map_err(remote_error)
            }
            .boxed(),
        )
    }

    #[napi]
    pub fn scope_write(&self, scope_json: String) -> napi::Result<()> {
        let scope = remote_scope(&scope_json)?;
        self.handle()?
            .queue_scope_write(scope)
            .map_err(remote_error)
    }

    /// Offers one socket frame to the remote actor, reporting whether the channel took it.
    ///
    /// The host calls this from the worker thread the actor's store jobs run on, so it may never
    /// wait on the actor: ingress into the channel is non-blocking in this direction, and only the
    /// actor ever calls back the other way. `false` is the host's cue to fail its own input.
    #[napi]
    #[must_use]
    pub fn transport_frame(&self, message: String) -> bool {
        self.ingress().is_none_or(|ingress| ingress.frame(message))
    }

    #[napi]
    pub fn transport_closed(&self, reason: String) {
        if let Some(ingress) = self.ingress() {
            ingress.closed(reason);
        }
    }

    #[napi]
    pub fn transport_wake(&self) {
        if let Some(ingress) = self.ingress() {
            ingress.wake();
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn execute_boxed_future<T>(
    env: Env,
    future: BoxFuture<'static, napi::Result<T>>,
) -> napi::Result<JsObject>
where
    T: napi::bindgen_prelude::ToNapiValue + Send + 'static,
{
    env.execute_tokio_future(future, |_, value| Ok(value))
}

#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
pub(crate) struct WasmRemoteHandle {
    ingress: Arc<HostIngress>,
    state: Arc<Mutex<WasmRemoteState>>,
}

/// Bounds the browser transport's queued actor frames and bytes before it refuses more.
#[cfg(target_arch = "wasm32")]
const REMOTE_INGRESS_FRAMES: usize = 128;
#[cfg(target_arch = "wasm32")]
const REMOTE_INGRESS_BYTES: usize = 32 * 1024 * 1024;

#[cfg(target_arch = "wasm32")]
type WasmRemoteDriver =
    RemoteDriver<NapiBrowserTransport, WasmRemoteStore, NapiRemoteClock, NapiBrowserUploader>;

#[cfg(target_arch = "wasm32")]
struct WasmRemoteState {
    /// The command stream the resident actor has not claimed yet. `remote_run` takes it once.
    commands: Option<RemoteCommands>,
    /// The driver until `remote_run` claims it; `None` once the actor owns it.
    driver: Option<WasmRemoteDriver>,
    handle: Option<RemoteHandle>,
    notify: Option<ThreadsafeFunction<JsRemoteTick, ErrorStrategy::Fatal>>,
}

#[cfg(target_arch = "wasm32")]
fn start_wasm_remote_actor(
    driver: WasmRemoteDriver,
    ingress: HostIngress,
    notify: Option<ThreadsafeFunction<JsRemoteTick, ErrorStrategy::Fatal>>,
) -> WasmRemoteHandle {
    let (handle, commands) = RemoteCommands::new();
    WasmRemoteHandle {
        ingress: Arc::new(ingress),
        state: Arc::new(Mutex::new(WasmRemoteState {
            commands: Some(commands),
            driver: Some(driver),
            handle: Some(handle),
            notify,
        })),
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) async fn close_wasm_remote(remote: WasmRemoteHandle) -> RemoteResult<()> {
    let (handle, driver) = {
        let mut state = lock(&remote.state);
        // A driver still in state is an actor that never claimed it: dropping the command stream
        // retires the handle, and this close owns the driver itself.
        (state.handle.take(), state.driver.take())
    };
    if let Some(mut driver) = driver {
        lock(&remote.state).commands = None;
        return driver.close().await;
    }
    match handle {
        Some(handle) => handle.close().await,
        None => Ok(()),
    }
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
    pub(crate) fn encode(tick: remote::RemoteTick) -> Self {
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
    pub(crate) fn encode(
        settlement: remote::RemoteMutationSettlement,
    ) -> JsRemoteMutationSettlement {
        let hosted_ms = ms(settlement.hosted_ms());
        let (mutation_id, function_name, outcome, cause, retained_revisions) =
            settlement.into_parts();
        JsRemoteMutationSettlement {
            mutation_id,
            function_name,
            outcome: outcome.as_str().to_owned(),
            code: outcome.code().map(str::to_owned),
            cause: cause.map(|cause| {
                let (code, message) = cause.into_parts();
                JsRemoteMutationCause { code, message }
            }),
            retained_revisions: retained_revisions
                .into_iter()
                .map(JsReroot::encode)
                .collect(),
            hosted_ms,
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
    reason = "passed as a fn item to Result::storage_error, which hands over the error by value"
)]
pub(crate) fn remote_error(e: RemoteError) -> napi::Error {
    napi::Error::from_reason(e.to_string())
}

/// Decode the exact set of hosted query subscriptions published by the JS runtime.
pub(crate) fn remote_scope(scope_json: &str) -> napi::Result<RemoteScope> {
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
