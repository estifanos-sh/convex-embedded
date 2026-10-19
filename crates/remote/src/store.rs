use std::cell::{Cell, RefCell};
use std::sync::Arc;

use storage::{EmbeddedStore, StorageError};

use crate::driver::uploads::{Posted, Settled};
use crate::upload::RemoteUploadReply;
use crate::{RemoteError, RemoteResult};

/// Storage work a host has observed since it opened: what a tick reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StoreJobs {
    /// Store operations run on the core's thread.
    pub count: usize,
    /// Durable mutators that completed successfully.
    pub writes: usize,
}

/// The store as the driver sees it on the core's thread: every job runs where it is asked for,
/// inline, since the core feeds the driver only while no run holds the store's gate. A session
/// authenticates as one identity, so a job runs only while the store stands in the partition the
/// session is bound to: the one it found on its first job, or the one [`Self::bind`] names.
pub(crate) struct Store {
    held: Arc<EmbeddedStore>,
    jobs: Cell<usize>,
    writes: Cell<usize>,
    partition: RefCell<Option<String>>,
}

#[cold]
#[inline(never)]
fn terminated() -> StorageError {
    StorageError::Unsatisfiable("store job did not run: the store ended".to_owned())
}

#[cold]
#[inline(never)]
fn left() -> StorageError {
    StorageError::Unsatisfiable(
        "store job did not run: the store left the session's identity partition".to_owned(),
    )
}

impl Store {
    pub(crate) const fn new(store: Arc<EmbeddedStore>) -> Self {
        Self {
            held: store,
            jobs: Cell::new(0),
            writes: Cell::new(0),
            partition: RefCell::new(None),
        }
    }

    pub(crate) fn jobs(&self) -> StoreJobs {
        StoreJobs {
            count: self.jobs.get(),
            writes: self.writes.get(),
        }
    }

    /// Binds the session to `partition`, the one its identity negotiation moved the store to.
    /// Whether it left another one it was bound to.
    pub(crate) fn bind(&self, partition: &str) -> bool {
        let before = self.partition.borrow_mut().replace(partition.to_owned());
        before.is_some_and(|before| before != partition)
    }

    /// The one non-generic job body. The work runs as one [`EmbeddedStore::job`], so one that
    /// panics answers its error instead of leaving its caller waiting. An `unfenced` job is a
    /// POST's answer: it writes only the upload its claim names, in the partition that claim was
    /// taken in, so no move it spans can carry it into another identity's data
    /// (docs/laws/identity.md).
    #[inline(never)]
    fn run(
        &self,
        write: bool,
        unfenced: bool,
        work: &mut dyn FnMut(&EmbeddedStore) -> bool,
    ) -> Result<(), StorageError> {
        if !unfenced {
            let key = self.held.identity().key();
            if self
                .partition
                .borrow_mut()
                .get_or_insert_with(|| key.clone())
                != &key
            {
                return Err(left());
            }
        }
        self.jobs.set(self.jobs.get() + 1);
        let mut ok = false;
        let outcome = self.held.job(&mut |store| ok = work(store));
        if outcome.is_ok() && ok && write {
            self.writes.set(self.writes.get() + 1);
        }
        outcome
    }

    fn exec<T, E: From<StorageError>>(
        &self,
        write: bool,
        unfenced: bool,
        work: impl FnOnce(&EmbeddedStore) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut work = Some(work);
        let mut result = None;
        self.run(write, unfenced, &mut |store| {
            result = work.take().map(|work| work(store));
            result.as_ref().is_some_and(Result::is_ok)
        })?;
        result.unwrap_or_else(|| Err(terminated().into()))
    }

    /// Settles a POST's answer through the claim it was issued under (docs/laws/identity.md,
    /// Partition switch): the one job that runs whatever partition the store stands in.
    pub(crate) fn settle(
        &self,
        posted: &Posted,
        reply: Result<RemoteUploadReply, String>,
        hold: bool,
        now_ms: i64,
    ) -> RemoteResult<Settled> {
        self.exec(true, true, |store| {
            Ok::<_, RemoteError>(posted.settle(store, reply, hold, now_ms)?)
        })
    }

    /// Run one read on the store; the job may also refuse what it finds there.
    pub(crate) fn read<T>(
        &self,
        work: impl FnOnce(&EmbeddedStore) -> RemoteResult<T>,
    ) -> RemoteResult<T> {
        self.exec(false, false, work)
    }

    pub(crate) fn write<T>(
        &self,
        work: impl FnOnce(&EmbeddedStore) -> RemoteResult<T>,
    ) -> RemoteResult<T> {
        self.exec(true, false, work)
    }

    /// A durable write whose failure is the store's own, as a page write's is.
    pub(crate) fn apply<T>(
        &self,
        work: impl FnOnce(&EmbeddedStore) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.exec(true, false, work)
    }
}
