//! The store a model device writes through. A queued write runs on the thread that polls it, once
//! it has been polled past the delay the test drew for it, so when it lands against the socket
//! ingress beside it is a function of the draw and the poll order, never of the scheduler.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;

use remote::{RemoteStore, RemoteStoreFuture, StoreJob, StoreJobs};
use storage::{EmbeddedStore, StorageError};

/// Polls each queued write waits before it runs, taken in turn and repeated; none is no wait.
#[derive(Clone, Default)]
pub(crate) struct Pace {
    delays: Arc<Mutex<VecDeque<usize>>>,
}

impl Pace {
    pub(crate) fn write(&self, delays: Vec<usize>) {
        *self.lock() = delays.into();
    }

    fn next(&self) -> usize {
        let mut delays = self.lock();
        let delay = delays.pop_front().unwrap_or(0);
        if !delays.is_empty() || delay > 0 {
            delays.push_back(delay);
        }
        delay
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<usize>> {
        self.delays.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) struct Stepped {
    embedded: Arc<EmbeddedStore>,
    pace: Pace,
}

impl Stepped {
    pub(crate) fn new(embedded: Arc<EmbeddedStore>, pace: Pace) -> Self {
        Self { embedded, pace }
    }
}

impl RemoteStore for Stepped {
    fn jobs(&self) -> StoreJobs {
        StoreJobs::default()
    }

    fn run(&self, job: StoreJob) -> Result<(), StorageError> {
        (job.run)(&self.embedded);
        Ok(())
    }

    fn queue(&self, job: StoreJob) -> RemoteStoreFuture<()> {
        let store = Arc::clone(&self.embedded);
        let mut delay = self.pace.next();
        let mut job = Some(job);
        Box::pin(std::future::poll_fn(move |cx| {
            if delay > 0 {
                delay -= 1;
                // A waiting write wakes itself: a drive blocked on it and an idle socket polls it
                // again instead of stalling.
                cx.waker().wake_by_ref();
                return Poll::Pending;
            }
            if let Some(job) = job.take() {
                (job.run)(&store);
            }
            Poll::Ready(Ok(()))
        }))
    }

    fn embedded(&self) -> Option<Arc<EmbeddedStore>> {
        Some(Arc::clone(&self.embedded))
    }
}
