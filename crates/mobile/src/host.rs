use std::{
    collections::HashMap,
    future::Future,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, MutexGuard, OnceLock, PoisonError,
    },
};

use binding::{Failure, Mode, RemoteOptions, Reply};
use futures_util::FutureExt;
use storage::EmbeddedStore;

use crate::{BridgeError, BridgeResult};

pub(crate) type Job = storage::StoreJob;

/// One piece of store work a bridge call waits on, run as a job on the storage thread.
type Work<T> = Box<dyn FnOnce(&EmbeddedStore) -> BridgeResult<T> + Send>;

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

    fn remote_identity(
        &self,
    ) -> impl Future<Output = Result<binding::RemoteIdentity, Failure>> + Send {
        std::future::ready(self.remote().and_then(|remote| remote.identity()))
    }

    fn remote_scope_write(
        &self,
        scope: binding::Scope,
    ) -> impl Future<Output = Result<(), Failure>> + Send {
        std::future::ready(self.remote().and_then(|remote| remote.scope_write(scope)))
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
                store.maintenance().serve(&jobs_rx);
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
        let mut read = Ok(0.0);
        self.store.job(&mut |store| read = store.clock().read())?;
        read.map_err(BridgeError::from)
    }

    /// The reply to one encoded call: a store job on the storage thread, a sync call on this one,
    /// or the replication client's.
    pub(crate) fn call(&self, request: Vec<u8>) -> Vec<u8> {
        match binding::route(&request) {
            Some(Mode::Lane | Mode::Behind) => self.lane(request),
            Some(Mode::Sync) => binding::run(&self.store, &request).join(),
            Some(Mode::Remote) => match binding::RemoteCall::decode(&request) {
                // Every remote operation settles before its future is first polled.
                Ok(call) => call.answer(self).now_or_never().map_or_else(
                    || Reply::failed(Failure("remote call left pending".into())),
                    binding::Message::join,
                ),
                Err(refusal) => Reply::refused(refusal),
            },
            None => Reply::refused(binding::Refusal::operation()),
        }
    }

    fn lane(&self, request: Vec<u8>) -> Vec<u8> {
        let (tx, rx) = mpsc::sync_channel(1);
        let job: Job = Box::new(move |store| {
            tx.send(binding::run(store, &request).join()).ok();
        });
        let sent = match lock(&self.jobs).as_ref() {
            Some(jobs) => jobs.send(job),
            None => {
                return Reply::failed(Failure("[convex-embedded:closed] store is closed".into()))
            }
        };
        match sent.ok().and_then(|()| rx.recv().ok()) {
            Some(reply) => reply,
            None => Reply::failed(Failure(
                "[convex-embedded:closed] storage thread terminated".into(),
            )),
        }
    }

    /// Writes the bytes of the file `key` names to `path`, a chunk at a time on the storage
    /// thread, answering whether the store holds them. The file appears whole or not at all: it
    /// is written beside `path` and renamed into place.
    pub(crate) fn export(&self, key: String, path: String) -> BridgeResult<bool> {
        self.run(Box::new(move |store| Self::written(store, &key, &path)))
    }

    /// The `index`th chunk of the content `content` names, read on the storage thread for a
    /// transfer the module streams; `None` past its last.
    pub(crate) fn chunk(&self, content: u64, index: u32) -> BridgeResult<Option<Vec<u8>>> {
        self.run(Box::new(move |store| {
            let mut out = None;
            store
                .file()
                .chunk(content, index, &mut |bytes| out = Some(bytes.to_vec()))?;
            Ok(out)
        }))
    }

    /// Appends one piece a transfer the module streams received to the stage `stage` names.
    pub(crate) fn append(&self, stage: u64, piece: Vec<u8>) -> BridgeResult<()> {
        self.run(Box::new(move |store| {
            Ok(store.stage().append(stage, &piece)?)
        }))
    }

    /// Runs `work` as a job on the storage thread, after every job queued before it, and answers
    /// what it answered.
    fn run<T: Send + 'static>(&self, work: Work<T>) -> BridgeResult<T> {
        let (tx, rx) = mpsc::sync_channel(1);
        let job: Job = Box::new(move |store| {
            let mut work = Some(work);
            let mut answer = Err(BridgeError::Closed("store job did not run".to_owned()));
            let ran = store.job(&mut |store| {
                if let Some(work) = work.take() {
                    answer = work(store);
                }
            });
            tx.send(ran.map_err(BridgeError::from).and(answer)).ok();
        });
        lock(&self.jobs)
            .as_ref()
            .ok_or_else(|| BridgeError::Closed("store is closed".to_owned()))?
            .send(job)
            .map_err(|_| BridgeError::Closed("storage thread terminated".to_owned()))?;
        rx.recv()
            .map_err(|_| BridgeError::Closed("storage thread terminated".to_owned()))?
    }

    fn written(store: &EmbeddedStore, key: &str, path: &str) -> BridgeResult<bool> {
        let Some(metadata) = store.file().read(key)? else {
            return Ok(false);
        };
        let Some(body) = store.file().body(&metadata.sha256)? else {
            return Ok(false);
        };
        let partial = format!("{path}.partial");
        let failed =
            |error: std::io::Error| BridgeError::Host(format!("file export failed: {error}"));
        let mut file = std::fs::File::create(&partial).map_err(failed)?;
        let mut index = 0u32;
        let mut written = Ok(());
        while store.file().chunk(body.content, index, &mut |chunk| {
            written = std::io::Write::write_all(&mut file, chunk);
        })? {
            std::mem::replace(&mut written, Ok(())).map_err(failed)?;
            index += 1;
        }
        drop(file);
        std::fs::rename(&partial, path).map_err(failed)?;
        Ok(true)
    }

    /// Hands the replication client one frame its socket received, answering whether the actor
    /// still reads them: the frame's one copy from the device, with no call encoded around it.
    pub(crate) fn frame(&self, message: String) -> BridgeResult<bool> {
        let remote = self
            .remote()
            .map_err(|Failure(message)| BridgeError::Host(message))?;
        Ok(remote.frame(message))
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
        let jobs = lock(&self.jobs).take();
        let thread = lock(&self.thread).take();
        if let (Some(jobs), Some(thread)) = (jobs, thread) {
            binding::close(jobs, thread)?;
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
    let selector_key = selector_key.unwrap_or_default();
    let default_identity_key = default_identity_key.unwrap_or_else(|| selector_key.clone());
    let host = Arc::new(StoreHost::open(path, selector_key, default_identity_key)?);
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
