//! The store as the remote driver sees it: the lane serving the driver's `RemoteStore` port. Hosts
//! differ only in how a job reaches the store — a channel served by a storage thread, or the host
//! queue the browser worker drains — so the port is served once over the post each host hands it.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use remote::{Erased, RemoteStore, StoreJob, StoreJobs};
use storage::{Post, StorageError};

type Job = storage::StoreJob;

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
            post: Arc::new(post),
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

    /// Posts the job through the store's gate and waits for what it answered: a job a mutation's
    /// run holds the gate against runs once the run finishes, and nothing the store runs waits on
    /// the driver.
    fn run(&self, job: StoreJob) -> Result<Erased, StorageError> {
        let (answered, answer) = std::sync::mpsc::sync_channel(1);
        let started = Instant::now();
        let write_count = Arc::clone(&self.write_count);
        let post = Arc::clone(&self.post);
        let StoreJob { write, run } = job;
        (self.post)(Box::new(move |store| {
            store.gate().run(
                Box::new(move |store| {
                    let (ok, result) = run(store);
                    if ok && write {
                        write_count.fetch_add(1, Ordering::Relaxed);
                    }
                    answered.send(result).ok();
                }),
                &post,
            );
        }))?;
        self.job_count.fetch_add(1, Ordering::Relaxed);
        let received = answer.recv();
        let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.wait_ms.fetch_add(elapsed, Ordering::Relaxed);
        received.map_err(|_| Self::ended())?
    }
}
