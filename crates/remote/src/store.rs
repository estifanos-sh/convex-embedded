use std::{future::Future, pin::Pin};

use storage::{EmbeddedStore, StorageError};

use crate::RemoteResult;

pub type RemoteStoreFuture<T> =
    Pin<Box<dyn Future<Output = Result<T, StorageError>> + Send + 'static>>;

/// Storage work a host has observed since it opened: what a tick reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StoreJobs {
    /// Jobs enqueued. A host that calls the store directly has none.
    pub count: usize,
    /// Durable mutators that completed successfully.
    pub writes: usize,
    /// Milliseconds the caller spent blocked waiting on jobs.
    pub wait_ms: u64,
}

/// One store operation, typed by this crate and run by the host wherever its store lives.
pub struct StoreJob {
    /// Whether a successful run is a durable mutator the host's write count reports.
    pub write: bool,
    /// Runs the operation; the return is whether it succeeded.
    pub run: Box<dyn FnOnce(&EmbeddedStore) -> bool + Send>,
}

/// The port a host serves the driver's store traffic through. Every typed operation crosses it
/// as one [`StoreJob`], so an adapter only decides where and when a job runs.
pub trait RemoteStore {
    fn jobs(&self) -> StoreJobs;

    /// Run the job and return once it has run.
    fn run(&self, job: StoreJob) -> Result<(), StorageError>;

    /// Queue the job; the future resolves once it has run.
    fn queue(&self, job: StoreJob) -> RemoteStoreFuture<()>;

    /// The in-process store behind the port, for tests that inspect it directly.
    #[cfg(feature = "testkit")]
    fn embedded(&self) -> Option<std::sync::Arc<EmbeddedStore>> {
        None
    }
}

fn terminated() -> StorageError {
    StorageError::Unsatisfiable("store job did not run".to_owned())
}

type JobResult<T, E> = std::sync::mpsc::Receiver<Result<T, E>>;

fn job<T, E, F>(write: bool, work: F) -> (StoreJob, JobResult<T, E>)
where
    T: Send + 'static,
    E: Send + 'static,
    F: FnOnce(&EmbeddedStore) -> Result<T, E> + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let run = Box::new(move |store: &EmbeddedStore| {
        let result = work(store);
        let ok = result.is_ok();
        tx.send(result).ok();
        ok
    });
    (StoreJob { write, run }, rx)
}

impl dyn RemoteStore + Send {
    /// Run one read on the store; the job may also refuse what it finds there.
    pub fn read<T, F>(&self, work: F) -> RemoteResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> RemoteResult<T> + Send + 'static,
    {
        let (job, rx) = job(false, work);
        self.run(job)?;
        rx.try_recv().map_err(|_| terminated())?
    }

    pub fn write<T, F>(&self, work: F) -> RemoteResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> RemoteResult<T> + Send + 'static,
    {
        let (job, rx) = job(true, work);
        self.run(job)?;
        rx.try_recv().map_err(|_| terminated())?
    }

    /// Queue a durable write; the future resolves to what it returned once it has run.
    pub fn queue_write<T, F>(&self, work: F) -> RemoteStoreFuture<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        let (job, rx) = job(true, work);
        let queued = self.queue(job);
        Box::pin(async move {
            queued.await?;
            rx.try_recv().map_err(|_| terminated())?
        })
    }
}

/// The in-process adapter: a job runs on the caller's thread, a queued job on a blocking task.
#[cfg(not(target_arch = "wasm32"))]
pub struct NativeStore {
    pub(crate) embedded: std::sync::Arc<EmbeddedStore>,
}

#[cfg(not(target_arch = "wasm32"))]
impl NativeStore {
    #[must_use]
    pub fn new(embedded: std::sync::Arc<EmbeddedStore>) -> Self {
        Self { embedded }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl RemoteStore for NativeStore {
    fn jobs(&self) -> StoreJobs {
        StoreJobs::default()
    }

    fn run(&self, job: StoreJob) -> Result<(), StorageError> {
        (job.run)(&self.embedded);
        Ok(())
    }

    fn queue(&self, job: StoreJob) -> RemoteStoreFuture<()> {
        let store = std::sync::Arc::clone(&self.embedded);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || (job.run)(&store))
                .await
                .map_err(|error| {
                    StorageError::Unsatisfiable(format!(
                        "projection storage task terminated: {error}"
                    ))
                })?;
            Ok(())
        })
    }

    #[cfg(feature = "testkit")]
    fn embedded(&self) -> Option<std::sync::Arc<EmbeddedStore>> {
        Some(std::sync::Arc::clone(&self.embedded))
    }
}

pub trait RemoteClock {
    fn monotonic_ms(&self) -> u64;
    fn now_ms(&self) -> crate::RemoteResult<i64>;
}

/// The host's own clocks: monotonic milliseconds since it opened, and the wall clock.
pub struct SystemClock {
    start: std::time::Instant,
}

impl Default for SystemClock {
    fn default() -> Self {
        Self {
            start: std::time::Instant::now(),
        }
    }
}

impl RemoteClock for SystemClock {
    fn monotonic_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn now_ms(&self) -> crate::RemoteResult<i64> {
        let wall = storage::clock::wall_ms().map_err(crate::RemoteError::Storage)?;
        crate::codec::Number::decode(wall.floor())
            .filter(|millis| *millis >= 0)
            .ok_or_else(|| {
                crate::RemoteError::Protocol("current time is outside i64 milliseconds".to_owned())
            })
    }
}
