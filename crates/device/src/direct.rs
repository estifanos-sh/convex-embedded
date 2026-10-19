//! The store as the driver sees it on the core's thread: every job runs where it is asked for,
//! inline, since the core feeds the driver only while no run holds the store's gate.

use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use remote::{Erased, RemoteStore, StoreJob, StoreJobs};
use storage::{EmbeddedStore, StorageError};

pub(crate) struct Direct {
    store: Arc<EmbeddedStore>,
    jobs: AtomicUsize,
    writes: AtomicUsize,
    /// The identity partition the session is bound to: the one the store stood in at its first
    /// job, or the one its identity negotiation moved it to.
    partition: RefCell<Option<String>>,
}

impl Direct {
    pub(crate) const fn new(store: Arc<EmbeddedStore>) -> Self {
        Self {
            store,
            jobs: AtomicUsize::new(0),
            writes: AtomicUsize::new(0),
            partition: RefCell::new(None),
        }
    }
}

impl RemoteStore for Direct {
    fn jobs(&self) -> StoreJobs {
        StoreJobs {
            count: self.jobs.load(Ordering::Relaxed),
            writes: self.writes.load(Ordering::Relaxed),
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
        self.jobs.fetch_add(1, Ordering::Relaxed);
        let (ok, result) = run(&self.store);
        if ok && write {
            self.writes.fetch_add(1, Ordering::Relaxed);
        }
        result
    }

    fn bind(&self, partition: String) {
        *self.partition.borrow_mut() = Some(partition);
    }
}

#[cold]
#[inline(never)]
fn left() -> StorageError {
    StorageError::Unsatisfiable(
        "store job did not run: the store left the session's identity partition".to_owned(),
    )
}
