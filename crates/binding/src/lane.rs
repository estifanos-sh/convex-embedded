//! The store as the remote driver sees it: the lane serving the driver's `RemoteStore` port. Hosts
//! differ only in how a job reaches the store — a channel served by a storage thread, or the host
//! queue the browser worker drains — so the port is served once over the post each host hands it.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use remote::{RemoteStore, RemoteStoreFuture, StoreJob, StoreJobs};
use storage::StorageError;

type Job = storage::StoreJob;
type Post = Box<dyn Fn(Job) -> Result<(), StorageError> + Send + Sync>;

pub struct LaneStore {
    post: Post,
    job_count: AtomicUsize,
    write_count: Arc<AtomicUsize>,
    wait_ms: AtomicU64,
}

impl LaneStore {
    /// The lane whose jobs `post` hands to the store, failing once the store can take no more.
    pub fn new(post: impl Fn(Job) -> Result<(), StorageError> + Send + Sync + 'static) -> Self {
        Self {
            post: Box::new(post),
            job_count: AtomicUsize::new(0),
            write_count: Arc::new(AtomicUsize::new(0)),
            wait_ms: AtomicU64::new(0),
        }
    }

    #[cold]
    #[inline(never)]
    #[must_use]
    pub fn ended() -> StorageError {
        StorageError::Unsatisfiable("storage lane terminated".to_owned())
    }

    /// Posts a port job through the store's gate: counts a successful write and signals
    /// completion.
    fn post(
        &self,
        job: StoreJob,
        done: impl FnOnce() + Send + 'static,
    ) -> Result<(), StorageError> {
        let write_count = Arc::clone(&self.write_count);
        (self.post)(Box::new(move |store| {
            store.gate().run(Box::new(move |store| {
                if (job.run)(store) && job.write {
                    write_count.fetch_add(1, Ordering::Relaxed);
                }
                done();
            }));
        }))?;
        self.job_count.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

/// The lane of a store thread serving the channel's receiver.
#[cfg(not(target_arch = "wasm32"))]
impl From<std::sync::mpsc::Sender<Job>> for LaneStore {
    fn from(jobs: std::sync::mpsc::Sender<Job>) -> Self {
        Self::new(move |job| jobs.send(job).map_err(|_| Self::ended()))
    }
}

/// The lane of a store thread serving counted jobs, which a call answered behind them waits on.
#[cfg(not(target_arch = "wasm32"))]
impl From<storage::Jobs> for LaneStore {
    fn from(jobs: storage::Jobs) -> Self {
        Self::new(move |job| jobs.send(job).map_err(|_| Self::ended()))
    }
}

impl RemoteStore for LaneStore {
    fn jobs(&self) -> StoreJobs {
        StoreJobs {
            count: self.job_count.load(Ordering::Relaxed),
            writes: self.write_count.load(Ordering::Relaxed),
            wait_ms: self.wait_ms.load(Ordering::Relaxed),
        }
    }

    fn run(&self, job: StoreJob) -> Result<(), StorageError> {
        let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
        let started = Instant::now();
        self.post(job, move || {
            tx.send(()).ok();
        })?;
        let received = rx.recv();
        let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.wait_ms.fetch_add(elapsed, Ordering::Relaxed);
        received.map_err(|_| Self::ended())
    }

    fn queue(&self, job: StoreJob) -> RemoteStoreFuture<()> {
        let (tx, rx) = futures_channel::oneshot::channel::<()>();
        if let Err(error) = self.post(job, move || {
            tx.send(()).ok();
        }) {
            return Box::pin(std::future::ready(Err(error)));
        }
        Box::pin(async move { rx.await.map_err(|_| Self::ended()) })
    }
}
