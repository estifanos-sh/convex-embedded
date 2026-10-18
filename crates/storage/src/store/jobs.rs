use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use crate::guarded::Guarded;
use crate::store::{EmbeddedStore, StorageError, StoreJob};

/// What a native host's posts and its store thread share: how many jobs [`Jobs::send`] posted
/// that have not finished, and the lock the thread runs each job under
/// ([`crate::store::views::maintenance::Maintenance::serve`]).
#[derive(Default)]
pub(crate) struct Posted {
    count: AtomicUsize,
    serving: Guarded<()>,
}

impl Posted {
    /// Runs `job` as the store thread does: under the serving lock, so no call [`Jobs::behind`]
    /// answers runs beside it.
    pub(crate) fn run(&self, job: StoreJob, store: &EmbeddedStore) {
        let _serving = self.serving.lock();
        job(store);
    }
}

/// The jobs a native host posts to its store thread, counted until each has run: a call that must
/// run behind every job already posted runs at once on the calling thread when none stands.
#[derive(Clone)]
pub struct Jobs {
    sender: Sender<StoreJob>,
    store: Arc<EmbeddedStore>,
}

impl Jobs {
    #[must_use]
    pub const fn new(sender: Sender<StoreJob>, store: Arc<EmbeddedStore>) -> Self {
        Self { sender, store }
    }

    /// Posts `job` behind every job posted before it.
    pub fn send(&self, job: StoreJob) -> Result<(), StorageError> {
        let posted = &self.store.posted;
        posted.count.fetch_add(1, Ordering::SeqCst);
        self.sender
            .send(Box::new(move |store| {
                job(store);
                store.posted.count.fetch_sub(1, Ordering::SeqCst);
            }))
            .map_err(|_| {
                posted.count.fetch_sub(1, Ordering::SeqCst);
                StorageError::Ended
            })
    }

    /// Posts the maintenance step the store's commits owe, if any, behind every job posted
    /// before it. The store thread runs its idle steps only once a job wakes it, so a call
    /// answered on the calling thread that committed there (a run's finish) hands its debt over
    /// here, as the browser's owner queues the step a commit owes behind the work that made it.
    pub fn owed(&self) -> Result<(), StorageError> {
        let frames = self.store.maintenance().due();
        if frames == 0 {
            return Ok(());
        }
        self.send(Box::new(move |store| {
            // A failed step ends nothing here; the next job answers the store's error.
            store.maintenance().step(frames).ok();
        }))
    }

    /// Runs `work` on the calling thread when no job posted through these jobs is queued or
    /// running, answering whether it did; the caller posts it as a job otherwise, so the calling
    /// thread never waits on a job the store thread is running. A job posted while `work` runs
    /// waits for it under the serving lock, so `work` stands exactly where a job posted now
    /// would, behind every job posted before it and before every one after.
    pub fn behind(&self, work: &mut dyn FnMut(&EmbeddedStore)) -> bool {
        let posted = &self.store.posted;
        let Some(_serving) = posted.serving.try_lock() else {
            return false;
        };
        if posted.count.load(Ordering::SeqCst) > 0 {
            return false;
        }
        work(&self.store);
        true
    }
}

impl From<Jobs> for Sender<StoreJob> {
    fn from(jobs: Jobs) -> Self {
        jobs.sender
    }
}
