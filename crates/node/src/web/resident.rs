//! The browser's replication client: a resident actor the worker drives frame by frame, answering
//! the call table's remote operations.

use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use binding::{Failure, HostRequest, RemoteOptions, Tick};
use remote::AuthenticationToken;
use remote::{
    HostIngress, RemoteAuth, RemoteConfig, RemoteDriver, RemoteError, RemoteHandle, RemoteResult,
    RemoteScope, RemoteTick,
};
use storage::EmbeddedStore;

use crate::web::host::Port;
use binding::{Downloader, Outbox, Transport, Uploader};

/// The lane of a store the owner worker alone can reach: each job is queued for it.
fn lane(store: Arc<EmbeddedStore>) -> binding::LaneStore {
    binding::LaneStore::new(move |job| {
        let store = Arc::clone(&store);
        crate::web::host::Queue::job(Box::new(move || {
            job(&store);
            crate::web::host::Queue::owed(&store);
        }));
        Ok(())
    })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The resident actor: its ingress channel, its outbox, and the driver until `run` claims it.
#[derive(Clone)]
pub(crate) struct Resident {
    pub(crate) ingress: Arc<HostIngress>,
    outbox: Arc<Outbox>,
    state: Arc<Mutex<ActorState>>,
}

struct ActorState {
    /// The driver until `run` claims it; `None` once the actor owns it.
    driver: Option<RemoteDriver>,
    handle: Option<RemoteHandle>,
}

impl Resident {
    fn open(store: &Arc<EmbeddedStore>, options: RemoteOptions) -> Result<Self, Failure> {
        let wants_auth = options.auth;
        let mut config = RemoteConfig::try_from(options)?;
        if wants_auth {
            config.auth = RemoteAuth::Fetcher(Arc::new(Box::new(|force_refresh| {
                Box::pin(async move {
                    let token = binding::Host { port: Port }
                        .auth(force_refresh)
                        .await
                        .map_err(|Failure(message)| {
                            RemoteError::Auth(format!("auth.fetchToken failed: {message}"))
                        })?;
                    Ok(token.map_or(AuthenticationToken::None, AuthenticationToken::User))
                })
            })));
        }
        let (ingress, signals) = HostIngress::new();
        let outbox = Outbox::new();
        let driver = RemoteDriver::open(
            config,
            lane(Arc::clone(store)),
            Transport::new(Port, signals, Arc::clone(&outbox)),
            remote::SystemClock::default(),
            Uploader::new(Port),
            Downloader::new(Port),
        );
        Ok(Self {
            ingress: Arc::new(ingress),
            outbox,
            state: Arc::new(Mutex::new(ActorState {
                handle: Some(driver.handle()),
                driver: Some(driver),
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

    pub(crate) async fn close(self) -> RemoteResult<()> {
        let (handle, driver) = {
            let mut state = lock(&self.state);
            // A driver still in state is an actor that never claimed it: dropping the command
            // stream retires the handle, and this close owns the driver itself.
            (state.handle.take(), state.driver.take())
        };
        if let Some(mut driver) = driver {
            return driver.close().await;
        }
        match handle {
            Some(handle) => handle.close().await,
            None => Ok(()),
        }
    }

    /// Runs the driver as the actor, alone on a thread of its own, and answers once it exits.
    ///
    /// A wasm panic aborts, so the actor's thread traps without unwinding: the answer comes from
    /// the exit its panic hook published, never from a thread that no longer runs.
    pub(crate) fn run(&self) -> Result<impl Future<Output = RemoteResult<()>>, Failure> {
        let driver = lock(&self.state)
            .driver
            .take()
            .ok_or_else(|| Failure("browser remote actor is already running".to_owned()))?;
        let end = driver.end();
        let outbox = Arc::clone(&self.outbox);
        outbox.deliver(binding::Host { port: Port });
        std::thread::Builder::new()
            .name("convex-embedded-remote".to_owned())
            .stack_size(remote::stack::STACK_BYTES)
            .spawn(move || {
                remote::executor::block_on(driver.run(|tick: RemoteTick| outbox.tick(tick))).ok();
                outbox.close();
            })
            .map_err(|error| Failure(error.to_string()))?;
        Ok(async move { end.finished().await })
    }
}

/// One open store in the browser: the store and the replication client it runs.
pub(crate) struct Web {
    pub(crate) store: Arc<EmbeddedStore>,
    pub(crate) remote: Mutex<Option<Resident>>,
    /// Keeps the executor thread that settles this store's pending calls.
    pub(crate) _executor: remote::executor::Lease,
}

impl Web {
    pub(crate) fn resident(&self) -> Result<Resident, Failure> {
        lock(&self.remote)
            .clone()
            .ok_or_else(|| Failure("remote client is not started".to_owned()))
    }

    pub(crate) fn take(&self) -> Option<Resident> {
        lock(&self.remote).take()
    }

    fn start(&self, options: RemoteOptions) -> Result<(), Failure> {
        let mut remote = lock(&self.remote);
        if remote.is_some() {
            return Err(Failure("remote client is already started".to_owned()));
        }
        *remote = Some(Resident::open(&self.store, options)?);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn polled() -> Failure {
        Failure("the browser module calls its host directly; nothing polls for its calls".into())
    }
}

impl binding::Remote for Web {
    fn remote_start(
        &self,
        options: RemoteOptions,
    ) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.start(options))
    }

    /// The client stays reachable while it closes: closing waits on the deployment's answer to
    /// what it pushed, whose frames reach the actor only through the ingress `resident` finds.
    fn remote_close(&self) -> impl Future<Output = Result<(), Failure>> + Send {
        let remote = self.resident().ok();
        async move {
            if let Some(remote) = remote {
                let closed = remote.close().await;
                self.take();
                closed?;
            }
            Ok(())
        }
    }

    fn remote_pull(
        &self,
        local_progress: bool,
    ) -> impl Future<Output = Result<Tick, Failure>> + Send {
        let handle = self.resident().map(|remote| remote.handle());
        async move { Ok(handle??.pull_ready(local_progress).await?.into()) }
    }

    fn remote_identity(
        &self,
    ) -> impl Future<Output = Result<binding::RemoteIdentity, Failure>> + Send {
        let handle = self.resident().map(|remote| remote.handle());
        async move { Ok(handle??.identity().await?.into()) }
    }

    fn remote_scope_write(
        &self,
        scope: binding::Scope,
    ) -> impl Future<Output = Result<(), Failure>> + Send {
        let handle = self.resident().map(|remote| remote.handle());
        async move {
            let scope = RemoteScope::from(scope);
            Ok(handle??.queue_scope_write(scope)?)
        }
    }

    fn remote_next(&self) -> impl Future<Output = Result<Vec<HostRequest>, Failure>> + Send {
        std::future::ready(Err(Web::polled()))
    }

    fn remote_answer(
        &self,
        _id: u32,
        _reply: Vec<u8>,
    ) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(Err(Web::polled()))
    }

    fn remote_frame(&self, message: String) -> impl Future<Output = Result<bool, Failure>> + Send {
        let offered = self.resident().map(|remote| remote.ingress.frame(message));
        async move { Ok(offered?.await) }
    }

    fn remote_closed(&self, reason: String) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.resident().map(|remote| remote.ingress.closed(reason)))
    }

    fn remote_wake(&self) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.resident().map(|remote| remote.ingress.wake()))
    }

    fn remote_online(&self) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.resident().map(|remote| remote.ingress.online()))
    }
}
