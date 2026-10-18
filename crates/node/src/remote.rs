//! The replication client behind the call table's remote operations, and the host it calls back:
//! the actor on a thread of its own, its socket, timers and uploads the host JavaScript's.

use std::future::Future;
use std::sync::Arc;

use binding::{Failure, RemoteOptions, Resident, Tick};
use futures_channel::oneshot;
use napi::bindgen_prelude::{Promise, Uint8Array};
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi::Status;
use remote::AuthenticationToken;
use remote::{RemoteAuth, RemoteConfig, RemoteError, RemoteScope};

use crate::lane::{store_closed, Inner, Lane};

/// The host's one function: an encoded host call in, the promise of its encoded reply out.
pub type HostFunction =
    ThreadsafeFunction<Uint8Array, Promise<Uint8Array>, Uint8Array, Status, false>;

/// The host's one function, as the port the store calls it through.
#[derive(Clone)]
pub(crate) struct Host {
    function: Arc<HostFunction>,
}

impl Host {
    pub(crate) fn new(function: HostFunction) -> Self {
        Self {
            function: Arc::new(function),
        }
    }

    fn calls(&self) -> binding::Host<Self> {
        binding::Host { port: self.clone() }
    }
}

impl binding::HostPort for Host {
    /// The call is queued to the JavaScript thread before the future is first polled, so it keeps
    /// its place among the posts around it.
    fn call(&self, request: Vec<u8>) -> impl Future<Output = Result<Vec<u8>, Failure>> + Send {
        let (sender, receiver) = oneshot::channel();
        let status = self.function.call_with_return_value(
            Uint8Array::from(request),
            ThreadsafeFunctionCallMode::NonBlocking,
            move |returned, _| {
                sender
                    .send(returned.map_err(|error| Failure(error.reason)))
                    .ok();
                Ok(())
            },
        );
        async move {
            if status != Status::Ok {
                return Err(Failure(format!("the host refused a call: {status}")));
            }
            let reply = receiver
                .await
                .map_err(|_| Failure("the host dropped a call".to_owned()))??
                .await
                .map_err(|error| Failure(error.reason))?;
            Ok(reply.to_vec())
        }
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
                .map_err(|Failure(message)| {
                    RemoteError::Auth(format!("auth.fetchToken failed: {message}"))
                })?;
            Ok(token.map_or(AuthenticationToken::None, AuthenticationToken::User))
        })
    })))
}

/// The client's configuration and its host, from the options the call carries.
fn configured(inner: &Inner, options: RemoteOptions) -> Result<(RemoteConfig, Host), Failure> {
    let wants_auth = options.auth;
    let mut config = RemoteConfig::try_from(options)?;
    let host = inner
        .host
        .clone()
        .ok_or_else(|| Failure("the remote client requires a host".to_owned()))?;
    if wants_auth {
        config.auth = auth(host.clone());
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

    /// The client stays reachable while it closes: closing waits on the socket, whose frames
    /// arrive through it.
    fn remote_close(&self) -> impl Future<Output = Result<(), Failure>> + Send {
        let remote = self.resident().ok();
        let lane = self.clone();
        async move {
            if let Some(remote) = remote {
                let closed = remote.close().await;
                if let Some(inner) = lane.lock().as_mut() {
                    inner.remote.take();
                }
                closed?;
            }
            Ok(())
        }
    }

    /// A native pull converges, so it drains uploads regardless of the host's local-progress claim.
    fn remote_pull(
        &self,
        _local_progress: bool,
    ) -> impl Future<Output = Result<Tick, Failure>> + Send {
        let remote = self.resident();
        async move { Ok(remote?.pull().await?.into()) }
    }

    fn remote_identity(
        &self,
    ) -> impl Future<Output = Result<binding::RemoteIdentity, Failure>> + Send {
        let remote = self.resident();
        async move { Ok(remote?.identity().await?.into()) }
    }

    fn remote_scope_write(
        &self,
        scope: binding::Scope,
    ) -> impl Future<Output = Result<(), Failure>> + Send {
        let remote = self.resident();
        async move {
            let scope = RemoteScope::from(scope);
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

    fn remote_frame(&self, message: String) -> impl Future<Output = Result<bool, Failure>> + Send {
        let offered = self.resident().map(|remote| remote.frame(message));
        async move { Ok(offered?.await) }
    }

    fn remote_closed(&self, reason: String) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.resident().map(|remote| remote.closed(reason)))
    }

    fn remote_wake(&self) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.resident().map(|remote| remote.wake()))
    }

    fn remote_online(&self) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.resident().map(|remote| remote.online()))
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
        inner.remote = Some(Resident::open(
            config,
            binding::LaneStore::from(inner.jobs.clone()),
            host,
            |_| None,
        )?);
        Ok(())
    }
}

#[cold]
#[inline(never)]
pub(crate) fn remote_error(e: RemoteError) -> napi::Error {
    napi::Error::from_reason(Failure::from(e).0)
}
