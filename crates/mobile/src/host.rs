use std::{
    collections::HashMap,
    future::Future,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, MutexGuard, OnceLock, PoisonError,
    },
    time::Duration,
};

use binding::{Failure, Mode, RemoteOptions, Reply};
use futures_util::FutureExt;
use storage::EmbeddedStore;

use crate::{BridgeError, BridgeResult};

pub(crate) type Job = Box<dyn FnOnce(&EmbeddedStore) + Send>;

/// Idle gap after the storage worker drains its last job before it folds the WAL back into the main
/// database, so every session leaves a bounded WAL for the next cold open. Re-armed only by new
/// work, so a quiescent store performs no periodic wakeups.
const WAL_CHECKPOINT_IDLE: Duration = Duration::from_secs(5);

/// The mobile store answers the remote calls itself: the bridge polls for its host's calls.
impl binding::Remote for StoreHost {
    fn remote_start(
        &self,
        options: RemoteOptions,
    ) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.start(options))
    }

    fn remote_close(&self) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.stop())
    }

    fn remote_pull(
        &self,
        _local_progress: bool,
    ) -> impl Future<Output = Result<binding::Tick, Failure>> + Send {
        std::future::ready(self.remote().and_then(|remote| remote.pull()))
    }

    fn remote_identity(&self) -> impl Future<Output = Result<String, Failure>> + Send {
        std::future::ready(self.remote().and_then(|remote| remote.identity()))
    }

    fn remote_scope_write(
        &self,
        scope: String,
    ) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.remote().and_then(|remote| remote.scope_write(&scope)))
    }

    fn remote_next(
        &self,
    ) -> impl Future<Output = Result<Vec<binding::HostRequest>, Failure>> + Send {
        std::future::ready(self.remote().map(|remote| remote.events().next()))
    }

    fn remote_answer(
        &self,
        id: u32,
        reply: Vec<u8>,
    ) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(
            self.remote()
                .and_then(|remote| remote.events().answer(id, reply)),
        )
    }

    fn remote_frame(&self, message: String) -> impl Future<Output = Result<bool, Failure>> + Send {
        std::future::ready(self.remote().map(|remote| remote.frame(message)))
    }

    fn remote_closed(&self, reason: String) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.remote().map(|remote| remote.closed(reason)))
    }

    fn remote_wake(&self) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.remote().map(|remote| remote.wake()))
    }
}

pub(crate) struct StoreHost {
    store: Arc<EmbeddedStore>,
    jobs: Mutex<Option<mpsc::Sender<Job>>>,
    remote: Mutex<Option<crate::remote::RemoteHost>>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl StoreHost {
    fn open(
        path: String,
        selector_key: String,
        default_identity_key: String,
        idle: Duration,
    ) -> BridgeResult<Self> {
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (jobs_tx, jobs_rx) = mpsc::channel::<Job>();
        let thread = std::thread::Builder::new()
            .name("convex-embedded-mobile-storage".to_owned())
            .spawn(move || {
                let store = EmbeddedStore::open(&path, &selector_key, &default_identity_key);
                let store = match store {
                    Ok(store) => Arc::new(store),
                    Err(error) => {
                        ready_tx.send(Err(error)).ok();
                        return;
                    }
                };
                if ready_tx.send(Ok(store.clone())).is_err() {
                    return;
                }
                let mut checkpoint_armed = false;
                loop {
                    let received = if checkpoint_armed {
                        jobs_rx.recv_timeout(idle)
                    } else {
                        jobs_rx
                            .recv()
                            .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
                    };
                    match received {
                        Ok(job) => {
                            job(&store);
                            checkpoint_armed = true;
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            store.wal().write().ok();
                            checkpoint_armed = false;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .map_err(|error| {
                BridgeError::Host(format!("failed to spawn storage thread: {error}"))
            })?;
        let store = ready_rx
            .recv()
            .map_err(|_| BridgeError::Closed("storage thread terminated during open".to_owned()))?
            .map_err(BridgeError::from)?;
        Ok(Self {
            store,
            jobs: Mutex::new(Some(jobs_tx)),
            remote: Mutex::new(None),
            thread: Mutex::new(Some(thread)),
        })
    }

    pub(crate) fn clock_read(&self) -> BridgeResult<f64> {
        self.store.clock().read().map_err(BridgeError::from)
    }

    /// The reply to one encoded call: a store job on the storage thread, a sync call on this one,
    /// or the replication client's.
    pub(crate) fn call(&self, request: &[u8]) -> Vec<u8> {
        match binding::route(request) {
            Some(Mode::Lane) => self.lane(request.to_vec()),
            Some(Mode::Sync) => binding::answer(&*self.store, request),
            Some(Mode::Remote) => match binding::RemoteCall::decode(request) {
                // Every remote operation settles before its future is first polled.
                Ok(call) => call
                    .answer(self)
                    .now_or_never()
                    .unwrap_or_else(|| Reply::failed(Failure("remote call left pending".into()))),
                Err(refusal) => Reply::refused(refusal),
            },
            None => Reply::refused(binding::Refusal::operation()),
        }
    }

    fn lane(&self, request: Vec<u8>) -> Vec<u8> {
        let Some(jobs) = lock(&self.jobs).as_ref().cloned() else {
            return Reply::failed(Failure("[convex-embedded:closed] store is closed".into()));
        };
        let (tx, rx) = mpsc::sync_channel(1);
        let sent = jobs.send(Box::new(move |store| {
            tx.send(binding::answer(store, &request)).ok();
        }));
        match sent.ok().and_then(|()| rx.recv().ok()) {
            Some(reply) => reply,
            None => Reply::failed(Failure(
                "[convex-embedded:closed] storage thread terminated".into(),
            )),
        }
    }

    fn remote(&self) -> Result<crate::remote::RemoteHost, Failure> {
        lock(&self.remote)
            .as_ref()
            .cloned()
            .ok_or_else(|| Failure("remote client is not started".to_owned()))
    }

    fn start(&self, options: RemoteOptions) -> Result<(), Failure> {
        let mut remote = lock(&self.remote);
        if remote.is_some() {
            return Err(Failure("remote client is already started".to_owned()));
        }
        let jobs = lock(&self.jobs)
            .as_ref()
            .cloned()
            .ok_or_else(|| Failure("store is closed".to_owned()))?;
        *remote = Some(crate::remote::RemoteHost::start(options, jobs)?);
        Ok(())
    }

    /// The client stays reachable while it closes: closing waits on the socket, whose frames and
    /// host answers arrive through it.
    fn stop(&self) -> Result<(), Failure> {
        let remote = lock(&self.remote).clone();
        let Some(remote) = remote else {
            return Ok(());
        };
        let closed = remote.close();
        lock(&self.remote).take();
        closed
    }

    fn close(&self) -> BridgeResult<()> {
        let remote_result = self
            .stop()
            .map_err(|Failure(message)| BridgeError::Host(message));
        let (closed, close_result) = std::sync::mpsc::channel();
        if let Some(jobs) = lock(&self.jobs).take() {
            jobs.send(Box::new(move |store| {
                closed.send(store.close()).ok();
            }))
            .map_err(|_| BridgeError::Host("storage thread stopped before close".to_owned()))?;
        }
        if let Some(thread) = lock(&self.thread).take() {
            thread
                .join()
                .map_err(|_| BridgeError::Host("storage thread panicked".to_owned()))?;
        }
        if let Ok(result) = close_result.try_recv() {
            result?;
        }
        remote_result
    }
}

static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);
static STORES: OnceLock<Mutex<HashMap<u64, Arc<StoreHost>>>> = OnceLock::new();

fn stores() -> &'static Mutex<HashMap<u64, Arc<StoreHost>>> {
    STORES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn open(
    path: String,
    selector_key: Option<String>,
    default_identity_key: Option<String>,
) -> BridgeResult<u64> {
    open_with_idle(
        path,
        selector_key,
        default_identity_key,
        WAL_CHECKPOINT_IDLE,
    )
}

pub(crate) fn open_with_idle(
    path: String,
    selector_key: Option<String>,
    default_identity_key: Option<String>,
    idle: Duration,
) -> BridgeResult<u64> {
    let selector_key = selector_key.unwrap_or_default();
    let default_identity_key = default_identity_key.unwrap_or_else(|| selector_key.clone());
    let host = Arc::new(StoreHost::open(
        path,
        selector_key,
        default_identity_key,
        idle,
    )?);
    let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    if handle == 0 {
        return Err(BridgeError::Host(
            "mobile store handle space exhausted".to_owned(),
        ));
    }
    lock(stores()).insert(handle, host);
    Ok(handle)
}

pub(crate) fn read(handle: u64) -> BridgeResult<Arc<StoreHost>> {
    lock(stores())
        .get(&handle)
        .cloned()
        .ok_or_else(|| BridgeError::Closed(format!("unknown or closed store handle {handle}")))
}

/// The store stays reachable until its client's close ends: that close waits on the socket,
/// whose frames and host answers arrive through the handle.
pub(crate) fn close(handle: u64) -> BridgeResult<()> {
    let host = read(handle)?;
    let closed = host.close();
    let mut stores = lock(stores());
    if stores
        .get(&handle)
        .is_some_and(|held| Arc::ptr_eq(held, &host))
    {
        stores.remove(&handle);
    }
    closed
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
