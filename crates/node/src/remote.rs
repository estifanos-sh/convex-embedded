//! The replication client behind the call table's remote operations, and the host it calls back:
//! the actor on a thread of its own, its socket, timers and uploads the host JavaScript's.

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use binding::{Failure, RemoteOptions, Resident, Tick};
use futures_channel::oneshot;
use napi::{
    bindgen_prelude::{FromNapiValue, Uint8Array},
    sys,
    threadsafe_function::{
        ErrorStrategy, ThreadSafeCallContext, ThreadsafeFunction, ThreadsafeFunctionCallMode,
    },
    CallContext, Env, JsFunction, JsObject, JsUnknown, NapiRaw, NapiValue, Status, ValueType,
};
use remote::AuthenticationToken;
use remote::{RemoteAuth, RemoteConfig, RemoteError, RemoteScope};

use crate::lane::{store_closed, Inner, Lane};

pub(crate) use crate::jobs::LaneStore;

type Settle = Arc<Mutex<Option<oneshot::Sender<Result<Vec<u8>, Failure>>>>>;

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

/// What the host function returned: the promise its reply settles, on the JavaScript thread.
struct Returned {
    env: sys::napi_env,
    value: sys::napi_value,
}

impl FromNapiValue for Returned {
    unsafe fn from_napi_value(env: sys::napi_env, value: sys::napi_value) -> napi::Result<Self> {
        Ok(Self { env, value })
    }
}

fn settle(settled: &Settle, reply: Result<Vec<u8>, Failure>) {
    let sender = settled
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    if let Some(sender) = sender {
        sender.send(reply).ok();
    }
}

/// The message a rejected host call carries: an error's `message`, else the value as text.
fn rejection(context: &CallContext<'_>) -> napi::Result<String> {
    let reason = context.get::<JsUnknown>(0)?;
    if reason.get_type()? == ValueType::Object {
        // SAFETY: the value was just checked to be an object.
        let error = unsafe { reason.cast::<JsObject>() };
        if let Ok(message) = error.get_named_property::<JsUnknown>("message") {
            if message.get_type()? == ValueType::String {
                return message.coerce_to_string()?.into_utf8()?.into_owned();
            }
        }
    }
    reason.coerce_to_string()?.into_utf8()?.into_owned()
}

impl Returned {
    /// Settles `settled` with the reply once the returned promise does.
    fn then(self, settled: Settle) -> napi::Result<()> {
        // SAFETY: napi hands the return value over on the JavaScript thread, in its own env.
        let env = unsafe { Env::from_raw(self.env) };
        // SAFETY: as above; a value that is not a promise fails at `then` below.
        let promise = unsafe { JsObject::from_raw_unchecked(self.env, self.value) };
        let resolved = Arc::clone(&settled);
        let resolve = env.create_function_from_closure("resolve", move |context| {
            let reply = context.get::<JsUnknown>(0)?;
            // SAFETY: the value belongs to the callback's env.
            let bytes = unsafe { Uint8Array::from_napi_value(context.env.raw(), reply.raw()) }?;
            settle(&resolved, Ok(bytes.to_vec()));
            context.env.get_undefined()
        })?;
        let reject = env.create_function_from_closure("reject", move |context| {
            settle(&settled, Err(Failure(rejection(&context)?)));
            context.env.get_undefined()
        })?;
        let then = promise.get_named_property::<JsFunction>("then")?;
        then.call(Some(&promise), &[resolve, reject])?;
        Ok(())
    }
}

impl binding::HostPort for Host {
    fn call(&self, request: Vec<u8>) -> impl Future<Output = Result<Vec<u8>, Failure>> + Send {
        let (sender, receiver) = oneshot::channel();
        let settled: Settle = Arc::new(Mutex::new(Some(sender)));
        let status = self.function.call_with_return_value(
            request,
            ThreadsafeFunctionCallMode::NonBlocking,
            move |returned: Returned| returned.then(settled),
        );
        async move {
            if status != Status::Ok {
                return Err(Failure(format!("the host refused a call: {status}")));
            }
            receiver
                .await
                .map_err(|_| Failure("the host dropped a call".to_owned()))?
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

    fn remote_frame(&self, message: String) -> impl Future<Output = Result<bool, Failure>> + Send {
        std::future::ready(self.resident().map(|remote| remote.frame(message)))
    }

    fn remote_closed(&self, reason: String) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.resident().map(|remote| remote.closed(reason)))
    }

    fn remote_wake(&self) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.resident().map(|remote| remote.wake()))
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
            LaneStore::new(inner.jobs.clone()),
            host,
            |_| {},
        )?);
        Ok(())
    }
}

pub(crate) fn remote_error(e: RemoteError) -> napi::Error {
    napi::Error::from_reason(Failure::from(e).0)
}
