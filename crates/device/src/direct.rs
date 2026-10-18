//! The store as the driver sees it on the core's thread: every job runs where it is asked for,
//! inline, since the core feeds the driver only while no run holds the store's gate.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use remote::{Erased, RemoteStore, StoreJob, StoreJobs};
use storage::{EmbeddedStore, StorageError};

pub(crate) struct Direct {
    store: Arc<EmbeddedStore>,
    jobs: AtomicUsize,
    writes: AtomicUsize,
}

impl Direct {
    pub(crate) const fn new(store: Arc<EmbeddedStore>) -> Self {
        Self {
            store,
            jobs: AtomicUsize::new(0),
            writes: AtomicUsize::new(0),
        }
    }
}

impl RemoteStore for Direct {
    fn jobs(&self) -> StoreJobs {
        StoreJobs {
            count: self.jobs.load(Ordering::Relaxed),
            writes: self.writes.load(Ordering::Relaxed),
            wait_ms: 0,
        }
    }

    fn run(&self, job: StoreJob) -> Result<Erased, StorageError> {
        let StoreJob { write, run } = job;
        self.jobs.fetch_add(1, Ordering::Relaxed);
        let (ok, result) = run(&self.store);
        if ok && write {
            self.writes.fetch_add(1, Ordering::Relaxed);
        }
        result
    }
}
