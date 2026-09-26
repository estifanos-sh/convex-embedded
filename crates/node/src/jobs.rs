//! The store as the remote driver sees it: the lane serving the driver's `RemoteStore` port. The
//! two targets differ only in how a job reaches the store — a channel served by the storage
//! thread, the host queue the browser worker drains — so the port is served once against
//! whichever the target compiles.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use remote::{RemoteStore, StoreJob, StoreJobs};
use storage::StorageError;

pub(crate) type Job = Box<dyn FnOnce(&storage::EmbeddedStore) + Send>;

pub(crate) struct LaneStore {
    #[cfg(not(target_arch = "wasm32"))]
    jobs: std::sync::mpsc::Sender<Job>,
    #[cfg(target_arch = "wasm32")]
    store: Arc<storage::EmbeddedStore>,
    job_count: AtomicUsize,
    write_count: Arc<AtomicUsize>,
    wait_ms: AtomicU64,
}

impl LaneStore {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn new(jobs: std::sync::mpsc::Sender<Job>) -> Self {
        Self {
            jobs,
            job_count: AtomicUsize::new(0),
            write_count: Arc::new(AtomicUsize::new(0)),
            wait_ms: AtomicU64::new(0),
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn new(store: Arc<storage::EmbeddedStore>) -> Self {
        Self {
            store,
            job_count: AtomicUsize::new(0),
            write_count: Arc::new(AtomicUsize::new(0)),
            wait_ms: AtomicU64::new(0),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn post(&self, _blocking: bool, work: Job) -> Result<(), StorageError> {
        self.jobs.send(work).map_err(|_| lane_terminated())?;
        self.job_count.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// The job queued for the browser worker that owns the store; `blocking` is moot there, since
    /// the queue never refuses one.
    #[cfg(target_arch = "wasm32")]
    #[inline(never)]
    fn post(&self, _blocking: bool, work: Job) -> Result<(), StorageError> {
        let store = Arc::clone(&self.store);
        crate::web::host::Queue::job(Box::new(move || work(&store)));
        self.job_count.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// The lane's job for a port job: counts a successful write and signals completion.
    fn lane_job(&self, job: StoreJob, done: impl FnOnce() + Send + 'static) -> Job {
        let write_count = Arc::clone(&self.write_count);
        Box::new(move |store| {
            if (job.run)(store) && job.write {
                write_count.fetch_add(1, Ordering::Relaxed);
            }
            done();
        })
    }
}

fn lane_terminated() -> StorageError {
    StorageError::Unsatisfiable("storage lane terminated".to_owned())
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
        self.post(
            true,
            self.lane_job(job, move || {
                tx.send(()).ok();
            }),
        )?;
        let received = rx.recv();
        let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.wait_ms.fetch_add(elapsed, Ordering::Relaxed);
        received.map_err(|_| lane_terminated())
    }

    fn queue(&self, job: StoreJob) -> remote::RemoteStoreFuture<()> {
        let (tx, rx) = futures_channel::oneshot::channel::<()>();
        if let Err(error) = self.post(
            false,
            self.lane_job(job, move || {
                tx.send(()).ok();
            }),
        ) {
            return Box::pin(std::future::ready(Err(error)));
        }
        Box::pin(async move { rx.await.map_err(|_| lane_terminated()) })
    }
}
