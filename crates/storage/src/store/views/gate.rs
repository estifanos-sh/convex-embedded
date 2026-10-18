use std::collections::VecDeque;
use std::sync::Arc;

use super::maintenance::StoreJob;
use super::scoped;
use crate::store::{EmbeddedStore, StorageError};

scoped! {
    /// The store's write path held for a mutation's run: while a run holds the gate, every job
    /// handed to [`Gate::run`] waits, in order, until the run's finish posts them back to the
    /// thread that serves the store, so the replication client's jobs land before or after the
    /// run and never between its reads.
    ///
    /// No replication job runs between a run's start and its finish: a job runs only once it read
    /// the gate open under the gate's lock, and a run starts behind every store job posted
    /// (`run.start` is a `behind` operation), so a job that found the gate open ends before any
    /// run starts.
    Gate
}

/// How a job reaches the thread that serves the store again.
pub type Post = Arc<dyn Fn(StoreJob) -> Result<(), StorageError> + Send + Sync>;

/// Whether a run holds the gate, and the jobs it holds while one does, each with how it reaches
/// the store's thread again. A post holds the channel the store's thread serves, so the gate keeps
/// one only while it holds a job: a store whose channel stayed open would never let its thread end.
#[derive(Default)]
pub(crate) struct Held {
    run: bool,
    jobs: VecDeque<(StoreJob, Post)>,
    /// A job that runs the held jobs is posted and has not run.
    draining: bool,
}

impl Gate<'_> {
    /// A run takes the gate.
    pub(crate) fn write(&self) {
        self.store.gate.lock().run = true;
    }

    /// The run's hold ends; the jobs the gate held run on the thread that serves the store, in
    /// the order they came, never on the caller's.
    pub(crate) fn delete(&self) {
        let post = {
            let mut gate = self.store.gate.lock();
            gate.run = false;
            if gate.jobs.is_empty() || gate.draining {
                return;
            }
            gate.draining = true;
            gate.jobs.front().map(|(_, post)| Arc::clone(post))
        };
        if let Some(post) = post {
            if post(Box::new(Self::drain)).is_err() {
                self.store.gate.lock().draining = false;
            }
        }
    }

    /// Whether a run holds the gate, or jobs it held have yet to run: a host that runs the
    /// replication client's work on the store's own thread holds it back until neither is so.
    #[must_use]
    pub fn held(&self) -> bool {
        let gate = self.store.gate.lock();
        gate.run || !gate.jobs.is_empty()
    }

    /// Runs `job` now, or, through `post`, once the run that holds the gate ends; a job waits
    /// behind every job the gate already holds.
    pub fn run(&self, job: StoreJob, post: &Post) {
        let mut gate = self.store.gate.lock();
        if gate.run || !gate.jobs.is_empty() {
            gate.jobs.push_back((job, Arc::clone(post)));
            return;
        }
        drop(gate);
        job(self.store);
    }

    /// Runs the jobs the gate held, in order, until none is left or a run takes the gate again.
    fn drain(store: &EmbeddedStore) {
        loop {
            let job = {
                let mut gate = store.gate.lock();
                let next = if gate.run {
                    None
                } else {
                    gate.jobs.pop_front()
                };
                if next.is_none() {
                    gate.draining = false;
                }
                next
            };
            let Some((job, _post)) = job else { return };
            job(store);
        }
    }
}
