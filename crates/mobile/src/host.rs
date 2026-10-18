use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, MutexGuard, OnceLock, PoisonError,
    },
};

use binding::{Failure, Mode, RemoteOptions, Reply, Settle, Tick};
use storage::EmbeddedStore;

use crate::{BridgeError, BridgeResult};

pub(crate) type Job = storage::StoreJob;

/// Where one call's reply goes, sent exactly once: a store job dropped unrun, its store closed
/// under it, sends the closing's failure instead.
pub(crate) struct Answer(Option<Box<dyn FnOnce(Vec<u8>) + Send>>);

impl Answer {
    pub(crate) fn new(send: Box<dyn FnOnce(Vec<u8>) + Send>) -> Self {
        Self(Some(send))
    }

    pub(crate) fn send(mut self, reply: Vec<u8>) {
        if let Some(send) = self.0.take() {
            send(reply);
        }
    }

    fn closed() -> Vec<u8> {
        Reply::failed(Failure(
            "[convex-embedded:closed] storage thread terminated".into(),
        ))
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        if let Some(send) = self.0.take() {
            send(Self::closed());
        }
    }
}

/// The mobile store answers the remote calls itself: the bridge polls for its host's calls, each
/// answer settled from the driver's thread.
impl binding::Remote for StoreHost {
    fn remote_start(&self, options: RemoteOptions, settle: Settle<()>) {
        settle(self.start(options));
    }

    fn remote_close(&self, settle: Settle<()>) {
        match self.remote() {
            Ok(remote) => remote.close(settle),
            Err(_) => settle(Ok(())),
        }
    }

    fn remote_pull(&self, local_progress: bool, settle: Settle<Tick>) {
        match self.remote() {
            Ok(remote) => remote.pull(local_progress, settle),
            Err(failure) => settle(Err(failure)),
        }
    }

    fn remote_identity(&self, settle: Settle<binding::RemoteIdentity>) {
        match self.remote() {
            Ok(remote) => remote.identity(settle),
            Err(failure) => settle(Err(failure)),
        }
    }

    fn remote_scope_write(&self, scope: binding::Scope, settle: Settle<()>) {
        match self.remote() {
            Ok(remote) => remote.scope_write(remote::RemoteScope::from(scope), settle),
            Err(failure) => settle(Err(failure)),
        }
    }

    fn remote_next(&self, settle: Settle<Vec<binding::HostRequest>>) {
        match self.remote() {
            Ok(remote) => remote.next(settle),
            Err(failure) => settle(Err(failure)),
        }
    }

    fn remote_answer(&self, id: u32, reply: Vec<u8>, settle: Settle<()>) {
        settle(self.remote().map(|remote| remote.reply(id, reply)));
    }

    fn remote_frame(&self, socket: u32, message: String, settle: Settle<bool>) {
        match self.remote() {
            Ok(remote) => remote.frame(socket, message, Box::new(move |taken| settle(Ok(taken)))),
            Err(failure) => settle(Err(failure)),
        }
    }

    fn remote_closed(&self, socket: u32, reason: String, settle: Settle<()>) {
        settle(self.remote().map(|remote| remote.closed(socket, reason)));
    }

    fn remote_retry(&self, settle: Settle<()>) {
        settle(self.remote().map(|remote| remote.retry()));
    }

    fn remote_network(&self, online: bool, settle: Settle<()>) {
        settle(self.remote().map(|remote| remote.network(online)));
    }
}

/// A file's bytes as the store holds them: their content id and size.
#[derive(Clone, Copy)]
pub(crate) struct Body {
    pub(crate) content: u64,
    pub(crate) size: u64,
}

pub(crate) struct StoreHost {
    store: Arc<EmbeddedStore>,
    jobs: Mutex<Option<storage::Jobs>>,
    remote: Mutex<Option<binding::Resident>>,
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
                if ready_tx.send(Ok(Arc::clone(&store))).is_err() {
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
            jobs: Mutex::new(Some(storage::Jobs::new(jobs_tx, Arc::clone(&store)))),
            store,
            remote: Mutex::new(None),
            thread: Mutex::new(Some(thread)),
        })
    }

    pub(crate) fn clock_read(&self) -> BridgeResult<f64> {
        self.now(&mut |store| Ok(store.clock().read()?))
    }

    /// The reply to one encoded call, waited for on this thread: a sync call answered here, a
    /// lane call by its store job, or the replication client's.
    pub(crate) fn call(&self, request: &[u8]) -> Vec<u8> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.post(
            request,
            Answer::new(Box::new(move |reply| {
                tx.send(reply).ok();
            })),
        );
        rx.recv().unwrap_or_else(|_| Answer::closed())
    }

    /// Answers one encoded call through `answer`: a sync call on this thread, a lane call by its
    /// store job on the storage thread, and a remote call by the replication driver's thread.
    pub(crate) fn post(&self, request: &[u8], answer: Answer) {
        match binding::route(request) {
            Some(Mode::Lane) => self.lane(request, answer),
            Some(Mode::Behind) => {
                let jobs = lock(&self.jobs).clone();
                let mut reply = None;
                if let Some(jobs) = jobs {
                    jobs.behind(&mut |store| reply = Some(binding::run(store, request).join()));
                }
                match reply {
                    Some(reply) => {
                        answer.send(reply);
                        self.owed();
                    }
                    None => self.lane(request, answer),
                }
            }
            Some(Mode::Sync) => {
                answer.send(binding::run(&self.store, request).join());
                self.owed();
            }
            Some(Mode::Remote) => match binding::RemoteCall::decode(request) {
                Ok(call) => call.answer(self, Box::new(move |reply| answer.send(reply.join()))),
                Err(refusal) => answer.send(Reply::refused(refusal)),
            },
            None => answer.send(Reply::refused(binding::Refusal::operation())),
        }
    }

    /// Posts `request` as a store job behind every job posted before it, which sends its reply
    /// to `answer`.
    fn lane(&self, request: &[u8], answer: Answer) {
        let request = request.to_vec();
        let job: Job = Box::new(move |store| answer.send(binding::run(store, &request).join()));
        if let Some(jobs) = lock(&self.jobs).as_ref() {
            // A job the closed thread hands back is dropped, and its answer with it.
            jobs.send(job).ok();
        }
    }

    /// Posts the step a call answered on this thread owes, if it committed here.
    fn owed(&self) {
        if let Some(jobs) = lock(&self.jobs).as_ref() {
            // A step the closed thread hands back is dropped; the next call answers the close.
            jobs.owed().ok();
        }
    }

    /// Runs `work` on this thread under the store's lock, as a sync call is answered.
    fn now<T>(&self, work: &mut dyn FnMut(&EmbeddedStore) -> BridgeResult<T>) -> BridgeResult<T> {
        let mut answer = None;
        self.store.job(&mut |store| answer = Some(work(store)))?;
        answer.unwrap_or_else(|| Err(BridgeError::Closed("store job did not run".to_owned())))
    }

    /// The bytes the file `key` names, or `None` when the store holds none.
    pub(crate) fn body(&self, key: &str) -> BridgeResult<Option<Body>> {
        self.now(&mut |store| {
            let Some(metadata) = store.file().read(key)? else {
                return Ok(None);
            };
            let body = store.file().body(&metadata.sha256)?;
            Ok(body.map(|body| Body {
                content: body.content,
                size: body.size,
            }))
        })
    }

    /// Reads chunk `index` of the content `content` names into `out`, in place after
    /// [`storage::CHUNK_ROOM`] bytes, on this thread under the store's lock; `false` past its
    /// last, or once its bytes are gone.
    pub(crate) fn chunk(&self, content: u64, index: u32, out: &mut Vec<u8>) -> BridgeResult<bool> {
        out.clear();
        self.now(&mut |store| {
            Ok(store
                .file()
                .read_chunk(content, index, out, &mut |out, _| {
                    out.resize(storage::CHUNK_ROOM, 0);
                })?)
        })
    }

    /// Hands every chunk of `body` to `visit` in order, a chunk under the store's lock at a time,
    /// each read into one buffer the chunks share, answering whether they were all there: a file
    /// deleted between two chunks reads as absent.
    pub(crate) fn chunks(&self, body: Body, visit: &mut dyn FnMut(&[u8])) -> BridgeResult<bool> {
        let mut out = Vec::new();
        let mut read = 0u64;
        let mut index = 0u32;
        while self.chunk(body.content, index, &mut out)? {
            let chunk = &out[storage::CHUNK_ROOM..];
            read += chunk.len() as u64;
            visit(chunk);
            index += 1;
        }
        Ok(read == body.size)
    }

    /// Appends one piece a transfer received to the stage `stage` names, on this thread under the
    /// store's lock.
    pub(crate) fn append(&self, stage: u64, piece: &[u8]) -> BridgeResult<()> {
        self.now(&mut |store| Ok(store.stage().append(stage, piece)?))
    }

    /// Writes the bytes of the file `key` names to `path`, answering whether the store holds them.
    /// Each chunk is read and written under the store's lock and no longer, so store jobs run
    /// between them. The file appears whole or not at all: it is written beside `path` and
    /// renamed into place.
    pub(crate) fn export(&self, key: &str, path: &str) -> BridgeResult<bool> {
        let Some(body) = self.body(key)? else {
            return Ok(false);
        };
        let partial = format!("{path}.partial");
        let failed =
            |error: std::io::Error| BridgeError::Host(format!("file export failed: {error}"));
        let mut file = std::fs::File::create(&partial).map_err(failed)?;
        let mut written = Ok(());
        let whole = self.chunks(body, &mut |chunk| {
            if written.is_ok() {
                written = std::io::Write::write_all(&mut file, chunk);
            }
        });
        drop(file);
        let kept = whole.and_then(|whole| {
            written.map_err(failed)?;
            Ok(whole)
        });
        if !matches!(kept, Ok(true)) {
            std::fs::remove_file(&partial).ok();
            return kept;
        }
        std::fs::rename(&partial, path).map_err(failed)?;
        Ok(true)
    }

    /// Hands the replication driver one frame of `socket`, waiting until it took it on its credit,
    /// and answers whether it still reads them: the frame's one copy from the device, with no call
    /// encoded around it. Only the platform socket's own reader thread calls it, which then reads
    /// its next frame, so a slow driver leaves frames in the TCP connection.
    pub(crate) fn frame(&self, socket: u32, message: String) -> BridgeResult<bool> {
        let remote = self
            .remote()
            .map_err(|Failure(message)| BridgeError::Host(message))?;
        let (taken, answer) = mpsc::sync_channel(1);
        remote.frame(
            socket,
            message,
            Box::new(move |was| {
                taken.send(was).ok();
            }),
        );
        Ok(answer.recv().unwrap_or(false))
    }

    fn remote(&self) -> Result<binding::Resident, Failure> {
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
        let config = remote::RemoteConfig::try_from(options)?;
        let (resident, performer) = binding::Resident::open(
            config,
            binding::LaneStore::from(jobs),
            binding::Delivery::Poll,
        );
        std::thread::Builder::new()
            .name("convex-embedded-mobile-remote".to_owned())
            .spawn(move || performer.serve())
            .map_err(|error| Failure(format!("failed to spawn the remote thread: {error}")))?;
        *remote = Some(resident);
        Ok(())
    }

    /// Closes the client, waiting on this thread for the driver to end: its last effects go
    /// through it.
    fn stop(&self) -> Result<(), Failure> {
        let remote = lock(&self.remote).clone();
        let Some(remote) = remote else {
            return Ok(());
        };
        let (closed, answer) = mpsc::sync_channel(1);
        remote.close(Box::new(move |result| {
            closed.send(result).ok();
        }));
        let closed = answer.recv().unwrap_or(Ok(()));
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
