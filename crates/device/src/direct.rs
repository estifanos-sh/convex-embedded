//! The store as the driver sees it on the core's thread: every job runs where it is asked for,
//! inline, since the core feeds the driver only while no run holds the store's gate.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use remote::{Erased, RemoteStore, StoreJob, StoreJobs};
use storage::{EmbeddedStore, StorageError};

pub(crate) struct Direct {
    store: Arc<EmbeddedStore>,
    jobs: Cell<usize>,
    writes: Cell<usize>,
    /// The identity partition the session is bound to: the one the store stood in at its first
    /// job, or the one its identity negotiation moved it to.
    partition: RefCell<Option<String>>,
}

impl Direct {
    pub(crate) const fn new(store: Arc<EmbeddedStore>) -> Self {
        Self {
            store,
            jobs: Cell::new(0),
            writes: Cell::new(0),
            partition: RefCell::new(None),
        }
    }

    fn counted(&self, write: bool, run: remote::StoreRun) -> Result<Erased, StorageError> {
        self.jobs.set(self.jobs.get() + 1);
        let (ok, result) = run(&self.store);
        if ok && write {
            self.writes.set(self.writes.get() + 1);
        }
        result
    }
}

impl RemoteStore for Direct {
    fn jobs(&self) -> StoreJobs {
        StoreJobs {
            count: self.jobs.get(),
            writes: self.writes.get(),
        }
    }

    fn run(&self, job: StoreJob) -> Result<Erased, StorageError> {
        let StoreJob { write, run } = job;
        let key = self.store.identity().key();
        if self
            .partition
            .borrow_mut()
            .get_or_insert_with(|| key.clone())
            != &key
        {
            return Err(left());
        }
        self.counted(write, run)
    }

    fn bind(&self, partition: String) {
        *self.partition.borrow_mut() = Some(partition);
    }

    fn receipt(&self, job: StoreJob) -> Result<Erased, StorageError> {
        self.counted(job.write, job.run)
    }
}

#[cold]
#[inline(never)]
fn left() -> StorageError {
    StorageError::Unsatisfiable(
        "store job did not run: the store left the session's identity partition".to_owned(),
    )
}
