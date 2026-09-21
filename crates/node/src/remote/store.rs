//! The store as the remote driver sees it: the lane serving the driver's `RemoteStore` port. The
//! two targets differ only in how a job reaches the store — a channel served by the storage
//! thread, a threadsafe function served by the browser lane — so the port is served once
//! against whichever the target compiles.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[cfg(target_arch = "wasm32")]
use napi::threadsafe_function::{ErrorStrategy, ThreadsafeFunction, ThreadsafeFunctionCallMode};
use remote::{RemoteStore, StoreJob, StoreJobs};
use storage::StorageError;

use crate::lane::Job;

pub(crate) struct LaneStore {
    #[cfg(not(target_arch = "wasm32"))]
    jobs: std::sync::mpsc::Sender<Job>,
    #[cfg(target_arch = "wasm32")]
    dispatch: ThreadsafeFunction<Job, ErrorStrategy::Fatal>,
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
    pub(crate) fn new(dispatch: ThreadsafeFunction<Job, ErrorStrategy::Fatal>) -> Self {
        Self {
            dispatch,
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

    /// The non-generic core of `run` and `queue`, so the dispatch, status check, and error
    /// formatting are emitted once rather than once per result type in the wasm artifact.
    #[cfg(target_arch = "wasm32")]
    #[inline(never)]
    fn post(&self, blocking: bool, work: Job) -> Result<(), StorageError> {
        let mode = if blocking {
            ThreadsafeFunctionCallMode::Blocking
        } else {
            ThreadsafeFunctionCallMode::NonBlocking
        };
        let status = self.dispatch.call(work, mode);
        if status != napi::Status::Ok {
            return Err(StorageError::Unsatisfiable(format!(
                "browser storage lane rejected remote job: {status:?}"
            )));
        }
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
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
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
