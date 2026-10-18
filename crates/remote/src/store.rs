use std::{any::Any, cell::RefCell};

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

    /// Runs the job synchronously on the core's owning thread.
    fn run(&self, job: StoreJob) -> Result<Erased, StorageError>;
}

#[cold]
#[inline(never)]
fn terminated() -> StorageError {
    StorageError::Unsatisfiable(
        "store job did not run: the store ended, or left the session's identity partition"
            .to_owned(),
    )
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

/// A session's store. A session authenticates as one identity, so each of its jobs runs only
/// while the store stands in the partition the session is bound to: the one it found on its first
/// job, or the one its own identity negotiation moved it to. A job after anything else moved the
/// partition (`clear`, another session) does not run, so the session never pushes, uploads or
/// pulls one partition's data under another identity's token.
pub(crate) struct Fenced {
    inner: Box<dyn RemoteStore + Send>,
    partition: RefCell<Option<String>>,
}

impl Fenced {
    pub(crate) fn new(inner: Box<dyn RemoteStore + Send>) -> Self {
        Self {
            inner,
            partition: RefCell::new(None),
        }
    }

    pub(crate) fn jobs(&self) -> StoreJobs {
        self.inner.jobs()
    }

    /// Binds the session to `partition`, the one its identity negotiation moved the store to.
    pub(crate) fn bind(&self, partition: String) {
        *self.partition.borrow_mut() = Some(partition);
    }

    /// The one non-generic job: every call site's work reaches the port as a boxed closure whose
    /// result crosses back as `dyn Any`, so the dispatch is emitted once rather than once per
    /// result type. The work runs as one [`EmbeddedStore::job`], so one that panics answers its
    /// error instead of leaving its caller waiting on a result that never comes.
    #[inline(never)]
    fn run_erased(&self, write: bool, work: Work) -> Result<Erased, StorageError> {
        let bound = self.partition.borrow().clone();
        let run = Box::new(move |store: &EmbeddedStore| {
            let key = store.identity().key();
            if bound.as_ref().is_some_and(|bound| *bound != key) {
                return (false, Err(terminated()));
            }
            let mut work = Some(work);
            let mut ran = None;
            let outcome = store.job(&mut |store| ran = work.take().map(|work| work(store)));
            match (outcome, ran) {
                (Ok(()), Some((ok, result))) => {
                    let answer: Erased = Box::new((key, result));
                    (ok, Ok(answer))
                }
                (Err(error), _) => (false, Err(error)),
                (Ok(()), None) => (false, Err(terminated())),
            }
        });
        let answer = self.inner.run(StoreJob { write, run })?;
        let (key, result) = *answer
            .downcast::<(String, Erased)>()
            .map_err(|_| terminated())?;
        self.partition.borrow_mut().get_or_insert(key);
        Ok(result)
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
