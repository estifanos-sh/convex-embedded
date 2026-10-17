use std::{
    any::Any,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};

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
}

#[cold]
#[inline(never)]
fn terminated() -> StorageError {
    StorageError::Unsatisfiable(
        "store job did not run: the store ended, or left the session's identity partition"
            .to_owned(),
    )
}

type Erased = Box<dyn Any + Send>;
type Slot = Arc<Mutex<Option<Result<Erased, StorageError>>>>;
type Work = Box<dyn FnOnce(&EmbeddedStore) -> (bool, Erased) + Send>;

/// The one non-generic job: every call site's work reaches the port as a boxed closure whose
/// result crosses back as `dyn Any`, so the channel and dispatch plumbing is emitted once rather
/// than once per result type. The work runs as one [`EmbeddedStore::job`], so one that panics
/// answers its error instead of leaving its caller waiting on a result that never comes.
fn job(write: bool, work: Work) -> (StoreJob, Slot) {
    let slot: Slot = Arc::default();
    let filled = Arc::clone(&slot);
    let run = Box::new(move |store: &EmbeddedStore| {
        let mut work = Some(work);
        let mut ran = None;
        let outcome = store.job(&mut |store| ran = work.take().map(|work| work(store)));
        let (ok, result) = match (outcome, ran) {
            (Ok(()), Some((ok, result))) => (ok, Ok(result)),
            (Err(error), _) => (false, Err(error)),
            (Ok(()), None) => (false, Err(terminated())),
        };
        if let Ok(mut filled) = filled.lock() {
            *filled = Some(result);
        }
        ok
    });
    (StoreJob { write, run }, slot)
}

fn take(slot: &Slot) -> Option<Result<Erased, StorageError>> {
    slot.lock().ok().and_then(|mut result| result.take())
}

fn erase<T, E, F>(work: F) -> Work
where
    T: Send + 'static,
    E: Send + 'static,
    F: FnOnce(&EmbeddedStore) -> Result<T, E> + Send + 'static,
{
    Box::new(move |store| {
        let result = work(store);
        (result.is_ok(), Box::new(result))
    })
}

fn result<T: 'static, E: From<StorageError> + 'static>(
    erased: Option<Result<Erased, StorageError>>,
) -> Result<T, E> {
    match erased {
        Some(Ok(erased)) => match erased.downcast::<Result<T, E>>() {
            Ok(result) => *result,
            Err(_) => Err(terminated().into()),
        },
        Some(Err(error)) => Err(error.into()),
        None => Err(terminated().into()),
    }
}

impl dyn RemoteStore + Send {
    #[inline(never)]
    fn run_erased(
        &self,
        write: bool,
        work: Work,
    ) -> Result<Option<Result<Erased, StorageError>>, StorageError> {
        let (job, slot) = job(write, work);
        self.run(job)?;
        Ok(take(&slot))
    }

    /// Run one read on the store; the job may also refuse what it finds there.
    pub fn read<T, F>(&self, work: F) -> RemoteResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> RemoteResult<T> + Send + 'static,
    {
        result(self.run_erased(false, erase(work))?)
    }

    pub fn write<T, F>(&self, work: F) -> RemoteResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> RemoteResult<T> + Send + 'static,
    {
        result(self.run_erased(true, erase(work))?)
    }

    #[inline(never)]
    fn queue_erased(&self, work: Work) -> RemoteStoreFuture<Option<Result<Erased, StorageError>>> {
        let (job, slot) = job(true, work);
        let queued = self.queue(job);
        Box::pin(async move {
            queued.await?;
            Ok(take(&slot))
        })
    }

    /// Queue a durable write; the future resolves to what it returned once it has run.
    pub fn queue_write<T, F>(&self, work: F) -> RemoteStoreFuture<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        let queued = self.queue_erased(erase(work));
        Box::pin(async move { result(queued.await?) })
    }
}

/// A session's store. A session authenticates as one identity, so each of its jobs runs only
/// while the store stands in the partition the session is bound to: the one it found on its first
/// job, or the one its own identity negotiation moved it to. A job after anything else moved the
/// partition (`clear`, another session) does not run, so the session never pushes, uploads or
/// pulls one partition's data under another identity's token.
pub(crate) struct Fenced {
    inner: Box<dyn RemoteStore + Send>,
    partition: Arc<Mutex<Option<String>>>,
}

impl Fenced {
    pub(crate) fn new(
        inner: Box<dyn RemoteStore + Send>,
        partition: Arc<Mutex<Option<String>>>,
    ) -> Self {
        Self { inner, partition }
    }

    fn fence(&self, job: StoreJob) -> StoreJob {
        let partition = Arc::clone(&self.partition);
        let StoreJob { write, run } = job;
        StoreJob {
            write,
            run: Box::new(move |store| {
                let key = store.identity().key();
                let Ok(mut bound) = partition.lock() else {
                    return false;
                };
                if *bound.get_or_insert_with(|| key.clone()) != key {
                    return false;
                }
                drop(bound);
                run(store)
            }),
        }
    }
}

impl RemoteStore for Fenced {
    fn jobs(&self) -> StoreJobs {
        self.inner.jobs()
    }

    fn run(&self, job: StoreJob) -> Result<(), StorageError> {
        self.inner.run(self.fence(job))
    }

    fn queue(&self, job: StoreJob) -> RemoteStoreFuture<()> {
        self.inner.queue(self.fence(job))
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
            .ok_or_else(|| crate::RemoteError::protocol("current time is outside i64 milliseconds"))
    }
}
