//! The replication client behind the call table's remote operations, and the host it calls back:
//! a tokio client behind the storage thread.

use std::future::Future;
use std::sync::Arc;

use binding::{Failure, RemoteOptions, Tick};
use convex::AuthenticationToken;
use napi::{
    bindgen_prelude::{Promise, Uint8Array},
    threadsafe_function::{
        ErrorStrategy, ThreadSafeCallContext, ThreadsafeFunction, ThreadsafeFunctionCallMode,
    },
    Env, JsFunction, JsObject,
};
use remote::RemoteClient;
use remote::{RemoteAuth, RemoteConfig, RemoteError, RemoteResult, RemoteScope, RemoteTick};

use crate::lane::{store_closed, Inner, Lane};

pub(crate) use crate::jobs::LaneStore;

/// The host's one function, as the port the store calls it through.
#[derive(Clone)]
pub(crate) struct Host {
    function: ThreadsafeFunction<Vec<u8>, ErrorStrategy::Fatal>,
}

impl Host {
    pub(crate) fn new(handler: &JsFunction) -> napi::Result<Self> {
        Ok(Self {
            function: handler
                .create_threadsafe_function(0, |context: ThreadSafeCallContext<Vec<u8>>| {
                    Ok(vec![Self::argument(context)?])
                })?,
        })
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "the threadsafe callback answers its arguments as a result"
    )]
    fn argument(context: ThreadSafeCallContext<Vec<u8>>) -> napi::Result<Uint8Array> {
        Ok(Uint8Array::from(context.value))
    }

    fn calls(&self) -> binding::Host<Self> {
        binding::Host { port: self.clone() }
    }
}

impl binding::HostPort for Host {
    fn call(&self, request: Vec<u8>) -> impl Future<Output = Result<Vec<u8>, Failure>> + Send {
        let function = self.function.clone();
        async move {
            let promise: Promise<Uint8Array> = function
                .call_async(request)
                .await
                .map_err(|error| Failure(error.reason))?;
            let reply = promise.await.map_err(|error| Failure(error.reason))?;
            Ok(reply.to_vec())
        }
    }

    fn post(&self, request: Vec<u8>) {
        self.function
            .call(request, ThreadsafeFunctionCallMode::NonBlocking);
    }
}

/// The host's auth, answered through its port for every token the client fetches.
fn auth(host: Host) -> RemoteAuth {
    RemoteAuth::Fetcher(Arc::new(Box::new(move |force_refresh| {
        let calls = host.calls();
        Box::pin(async move {
            let token = calls
                .auth(force_refresh)
                .await
                .map_err(|Failure(message)| anyhow::anyhow!("auth.fetchToken failed: {message}"))?;
            Ok(token.map_or(AuthenticationToken::None, AuthenticationToken::User))
        })
    })))
}

/// Posts each tick the client settles to the host, when there is one.
fn notify(host: Option<Host>) -> impl Fn(RemoteTick) + Send + Sync + 'static {
    move |tick| {
        if let Some(host) = &host {
            host.calls().notify(&Tick::from(tick));
        }
    }
}

/// The client's configuration and its host, from the options the call carries.
fn configured(
    inner: &Inner,
    options: RemoteOptions,
) -> Result<(RemoteConfig, Option<Host>), Failure> {
    let wants_auth = options.auth;
    let mut config = RemoteConfig::try_from(options)?;
    let host = inner.host.clone();
    if wants_auth {
        let host = host
            .clone()
            .ok_or_else(|| Failure("remote auth requires a host".to_owned()))?;
        config.auth = auth(host);
    }
    Ok((config, host))
}

impl binding::Remote for Lane {
    fn remote_start(
        &self,
        options: RemoteOptions,
    ) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.start(options))
    }

    fn remote_close(&self) -> impl Future<Output = Result<(), Failure>> + Send {
        let remote = self.lock().as_mut().and_then(|inner| inner.remote.take());
        async move {
            if let Some(remote) = remote {
                remote.close().await?;
            }
            Ok(())
        }
    }

    fn remote_pull(
        &self,
        local_progress: bool,
    ) -> impl Future<Output = Result<Tick, Failure>> + Send {
        let remote = self.resident();
        async move { Ok(remote?.pull(local_progress).await?.into()) }
    }

    fn remote_identity(&self) -> impl Future<Output = Result<String, Failure>> + Send {
        let remote = self.resident();
        async move { Ok(remote?.identity().await?) }
    }

    fn remote_scope_write(
        &self,
        scope: String,
    ) -> impl Future<Output = Result<(), Failure>> + Send {
        let remote = self.resident();
        async move {
            let scope = RemoteScope::decode(&scope)?;
            Ok(remote?.scope_write(scope).await?)
        }
    }

    fn remote_next(
        &self,
    ) -> impl Future<Output = Result<Vec<binding::HostRequest>, Failure>> + Send {
        std::future::ready(Err(Self::polled()))
    }

    fn remote_answer(
        &self,
        _id: u32,
        _reply: Vec<u8>,
    ) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(Err(Self::polled()))
    }
}

impl Lane {
    #[cold]
    #[inline(never)]
    fn polled() -> Failure {
        Failure("the addon calls its host directly; nothing polls for its calls".to_owned())
    }

    fn resident(&self) -> Result<Resident, Failure> {
        self.lock()
            .as_ref()
            .and_then(|inner| inner.remote.clone())
            .ok_or_else(|| Failure("remote client is not started".to_owned()))
    }

    fn start(&self, options: RemoteOptions) -> Result<(), Failure> {
        let mut inner = self.lock();
        let inner = inner
            .as_mut()
            .ok_or_else(|| Failure(store_closed().reason))?;
        if inner.remote.is_some() {
            return Err(Failure("remote client is already started".to_owned()));
        }
        let (config, host) = configured(inner, options)?;
        inner.remote = Some(Resident::open(inner, config, host)?);
        Ok(())
    }
}

/// The reply of a remote call, settled on the runtime napi drives futures on.
pub(crate) fn execute(
    env: Env,
    reply: impl Future<Output = Vec<u8>> + Send + 'static,
) -> napi::Result<JsObject> {
    env.execute_tokio_future(
        async move { Ok(Uint8Array::from(reply.await)) },
        |_, reply| Ok(reply),
    )
}

/// The native replication client, running the actor on its own thread.
#[derive(Clone)]
pub(crate) struct Resident {
    client: RemoteClient,
}

impl Resident {
    fn open(inner: &Inner, config: RemoteConfig, host: Option<Host>) -> Result<Self, Failure> {
        let client = napi::bindgen_prelude::within_runtime_if_available(|| {
            RemoteClient::open(
                config,
                LaneStore::new(inner.jobs.clone()),
                notify(host),
                |_| {},
            )
        })?;
        Ok(Self { client })
    }

    /// A native pull converges, so it drains uploads regardless of the host's local-progress claim.
    async fn pull(&self, _local_progress: bool) -> RemoteResult<RemoteTick> {
        self.client.pull().await
    }

    async fn identity(&self) -> RemoteResult<String> {
        self.client.identity().await
    }

    async fn scope_write(&self, scope: RemoteScope) -> RemoteResult<()> {
        self.client.scope_write(scope).await
    }

    pub(crate) async fn close(self) -> RemoteResult<()> {
        self.client.close().await
    }
}

pub(crate) fn remote_error(e: RemoteError) -> napi::Error {
    napi::Error::from_reason(Failure::from(e).0)
}
