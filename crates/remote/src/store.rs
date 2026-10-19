use std::any::Any;

use storage::{EmbeddedStore, StorageError};

use crate::RemoteResult;

/// Storage work a host has observed since it opened: what a tick reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StoreJobs {
    /// Store operations run on the core's thread.
    pub count: usize,
    /// Durable mutators that completed successfully.
    pub writes: usize,
}

/// What a store job answers, as the one type every job's result crosses as.
pub type Erased = Box<dyn Any + Send>;

/// A store job's run: whether it succeeded, which the host's write count reads, and its erased
/// result.
pub type StoreRun = Box<dyn FnOnce(&EmbeddedStore) -> (bool, Result<Erased, StorageError>) + Send>;

/// One store operation, typed by this crate and run by the host wherever its store lives.
pub struct StoreJob {
    /// Whether a successful run is a durable mutator the host's write count reports.
    pub write: bool,
    pub run: StoreRun,
}

/// The port a host serves the driver's store traffic through. Every typed operation crosses it
/// as one [`StoreJob`], so an adapter only decides where the job runs.
pub trait RemoteStore {
    fn jobs(&self) -> StoreJobs;

    /// Runs the job synchronously on the core's owning thread. A session authenticates as one
    /// identity, so a port runs a job only while the store stands in the partition the session is
    /// bound to: the one it found on its first job, or the one [`Self::bind`] names.
    fn run(&self, job: StoreJob) -> Result<Erased, StorageError>;

    /// Binds the session to `partition`, the one its identity negotiation moved the store to.
    fn bind(&self, partition: String);
}

#[cold]
#[inline(never)]
fn terminated() -> StorageError {
    StorageError::Unsatisfiable("store job did not run: the store ended".to_owned())
}

type Work = Box<dyn FnOnce(&EmbeddedStore) -> (bool, Erased) + Send>;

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
    answered: Result<Erased, StorageError>,
) -> Result<T, E> {
    match answered {
        Ok(erased) => match erased.downcast::<Result<T, E>>() {
            Ok(result) => *result,
            Err(_) => Err(terminated().into()),
        },
        Err(error) => Err(error.into()),
    }
}

impl dyn RemoteStore + Send {
    /// The one non-generic job: every call site's work reaches the port as a boxed closure whose
    /// result crosses back as `dyn Any`, so the dispatch is emitted once rather than once per
    /// result type. The work runs as one [`EmbeddedStore::job`], so one that panics answers its
    /// error instead of leaving its caller waiting on a result that never comes.
    #[inline(never)]
    fn run_erased(&self, write: bool, work: Work) -> Result<Erased, StorageError> {
        let run = Box::new(move |store: &EmbeddedStore| {
            let mut work = Some(work);
            let mut ran = None;
            let outcome = store.job(&mut |store| ran = work.take().map(|work| work(store)));
            match (outcome, ran) {
                (Ok(()), Some((ok, result))) => (ok, Ok(result)),
                (Err(error), _) => (false, Err(error)),
                (Ok(()), None) => (false, Err(terminated())),
            }
        });
        self.run(StoreJob { write, run })
    }

    /// Run one read on the store; the job may also refuse what it finds there.
    pub(crate) fn read<T, F>(&self, work: F) -> RemoteResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> RemoteResult<T> + Send + 'static,
    {
        result(self.run_erased(false, erase(work)))
    }

    pub(crate) fn write<T, F>(&self, work: F) -> RemoteResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> RemoteResult<T> + Send + 'static,
    {
        result(self.run_erased(true, erase(work)))
    }

    /// A durable write whose failure is the store's own, as a page write's is.
    pub(crate) fn apply<T, F>(&self, work: F) -> Result<T, StorageError>
    where
        T: Send + 'static,
        F: FnOnce(&EmbeddedStore) -> Result<T, StorageError> + Send + 'static,
    {
        result(self.run_erased(true, erase(work)))
    }
}
