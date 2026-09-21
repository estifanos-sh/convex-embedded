//! The store as the remote driver sees it: one lane-backed `RemoteStore` adapter per target.
//! The two lanes differ only in how a job reaches the store — a channel served by the storage
//! thread, a threadsafe function served by the browser lane — so the port is served once
//! against whichever lane the target compiles.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use napi::threadsafe_function::ThreadsafeFunctionCallMode;
#[cfg(target_arch = "wasm32")]
use napi::threadsafe_function::{ErrorStrategy, ThreadsafeFunction};
#[cfg(target_arch = "wasm32")]
use napi::Status;
use remote::{RemoteStore, StoreJob, StoreJobs};
use storage::StorageError;

use crate::lane::Job;

#[cfg(target_arch = "wasm32")]
pub(crate) struct WasmStoreJob {
    pub(crate) work: Job,
}

#[cfg(target_arch = "wasm32")]
pub(crate) struct WasmRemoteStore {
    dispatch: ThreadsafeFunction<WasmStoreJob, ErrorStrategy::Fatal>,
    job_count: Arc<AtomicUsize>,
    write_count: Arc<AtomicUsize>,
    wait_ms: Arc<AtomicU64>,
}

#[cfg(target_arch = "wasm32")]
impl WasmRemoteStore {
    pub(crate) fn new(dispatch: ThreadsafeFunction<WasmStoreJob, ErrorStrategy::Fatal>) -> Self {
        Self {
            dispatch,
            job_count: Arc::new(AtomicUsize::new(0)),
            write_count: Arc::new(AtomicUsize::new(0)),
            wait_ms: Arc::new(AtomicU64::new(0)),
        }
    }

    /// The non-generic core of `run` and `queue`. Both post through here so the dispatch,
    /// status-check, and error-formatting code is emitted once instead of once per result type —
    /// the wasm artifact holds dozens of instantiations of each caller.
    #[inline(never)]
    fn post(&self, mode: ThreadsafeFunctionCallMode, work: Job) -> Result<(), StorageError> {
        let status = self.dispatch.call(WasmStoreJob { work }, mode);
        if status != Status::Ok {
            return Err(StorageError::Unsatisfiable(format!(
                "browser storage lane rejected remote job: {status:?}"
            )));
        }
        self.job_count.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(target_arch = "wasm32")]
fn lane_terminated() -> StorageError {
    StorageError::Unsatisfiable("browser storage lane terminated".to_owned())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct NativeRemoteStore {
    pub(crate) jobs: std::sync::mpsc::Sender<Job>,
    pub(crate) job_count: Arc<AtomicUsize>,
    pub(crate) write_count: Arc<AtomicUsize>,
    pub(crate) wait_ms: Arc<AtomicU64>,
}

#[cfg(not(target_arch = "wasm32"))]
impl NativeRemoteStore {
    fn post(&self, _mode: ThreadsafeFunctionCallMode, work: Job) -> Result<(), StorageError> {
        self.jobs.send(work).map_err(|_| lane_terminated())?;
        self.job_count.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn lane_terminated() -> StorageError {
    StorageError::Unsatisfiable("storage thread terminated".to_owned())
}

#[cfg(target_arch = "wasm32")]
use futures_channel::oneshot as lane_oneshot;
#[cfg(not(target_arch = "wasm32"))]
use tokio::sync::oneshot as lane_oneshot;

#[cfg(not(target_arch = "wasm32"))]
type NapiRemoteStore = NativeRemoteStore;
#[cfg(target_arch = "wasm32")]
type NapiRemoteStore = WasmRemoteStore;

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl NapiRemoteStore {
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

impl RemoteStore for NapiRemoteStore {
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
            ThreadsafeFunctionCallMode::Blocking,
            self.lane_job(job, move || {
                tx.send(()).ok();
            }),
        )?;
        let received = rx.recv();
        self.wait_ms
            .fetch_add(elapsed_ms(started), Ordering::Relaxed);
        received.map_err(|_| lane_terminated())
    }

    fn queue(&self, job: StoreJob) -> remote::RemoteStoreFuture<()> {
        let (tx, rx) = lane_oneshot::channel::<()>();
        if let Err(error) = self.post(
            ThreadsafeFunctionCallMode::NonBlocking,
            self.lane_job(job, move || {
                tx.send(()).ok();
            }),
        ) {
            return Box::pin(std::future::ready(Err(error)));
        }
        Box::pin(async move { rx.await.map_err(|_| lane_terminated()) })
    }
}
