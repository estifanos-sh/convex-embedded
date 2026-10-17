use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{Receiver, TryRecvError};

use super::scoped;
use crate::driver::FRAME;
use crate::store::{EmbeddedStore, StorageError};

/// One job a native host's store thread runs against the store.
pub type StoreJob = Box<dyn FnOnce(&EmbeddedStore) + Send>;

scoped! { Maintenance }

/// Why a host wakes the store's maintenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaintenanceWake {
    /// A commit landed.
    Commit,
    /// The host's queue of store jobs drained.
    Idle,
}

/// What one maintenance step did: the frames of work it did, the frames of work still under way
/// or called for, and the budget in frames of the next step the machine asks for, or 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaintenanceStep {
    pub frames: u64,
    pub remaining: u64,
    pub next: u64,
}

impl Maintenance<'_> {
    /// Every entry the store holds, by keyspace or table: how many, and their keys' and values'
    /// bytes, for a report of where a store's bytes go. It reads the whole store.
    pub fn tally(&self) -> Result<Vec<(String, u64, u64, u64)>, StorageError> {
        let entries = self
            .store
            .read(|txn| txn.driver.keys(&mut |keys| keys.entries()))?;
        let mut tally: std::collections::BTreeMap<String, (u64, u64, u64)> =
            std::collections::BTreeMap::new();
        for (label, key, value) in entries {
            let held = tally.entry(label).or_default();
            held.0 += 1;
            held.1 += key.len() as u64;
            held.2 += value.len() as u64;
        }
        Ok(tally
            .into_iter()
            .map(|(label, (entries, keys, values))| (label, entries, keys, values))
            .collect())
    }

    /// Entries the engine's scans stepped onto so far, deletions included: what a queue read from
    /// its prefix rather than its front would multiply, counted for the store's gates.
    pub fn steps(&self) -> u64 {
        self.store.driver.steps()
    }

    /// Asks the engine's maintenance machine for a step: the budget in frames of one step the
    /// host queues at the tail of its store jobs, or 0. A commit's wake hands out at most one
    /// step at a time; an idle host has no step queued, so its wake may always take one.
    pub fn wake(&self, wake: MaintenanceWake) -> Result<u64, StorageError> {
        let wake = match wake {
            MaintenanceWake::Commit => lsm::Wake::Commit,
            MaintenanceWake::Idle => lsm::Wake::Idle,
        };
        Ok(self.store.driver.wake(wake)?.unwrap_or(0))
    }

    /// One bounded step of about `frames` frames of fold and merge work, or of the engine's debt
    /// when that is more, each its own store job so queued author work runs between steps. It takes the engine's own locks and
    /// not the store's, so a commit or a read beside it waits on the step's publish at most. What
    /// the step leaves of its budget cleans the file arenas, under the store's lock.
    pub fn step(&self, frames: u64) -> Result<MaintenanceStep, StorageError> {
        let driver = &self.store.driver;
        let (done, remaining) = driver.step(frames)?;
        let left = frames.saturating_sub(done).saturating_mul(FRAME);
        let (cleaned, cleaning) = self
            .store
            .read(|txn| txn.arenas_step(usize::try_from(left).unwrap_or(usize::MAX)))?;
        Ok(MaintenanceStep {
            frames: done + (cleaned as u64).div_ceil(FRAME),
            remaining: remaining + u64::from(cleaning) * frames,
            next: driver.wake(lsm::Wake::Commit)?.unwrap_or(0),
        })
    }

    /// A native host's store thread: runs `jobs` in order until every sender is gone, each under
    /// the serving lock ([`crate::Jobs::behind`]), and while none is queued runs the steps an idle
    /// wake asks for, checking the queue after each, so a job waits behind at most one step. A
    /// failed step ends nothing here; the next job answers the store's error. A job or step that
    /// panics ends the instance and the thread serves on, so every later job answers
    /// [`StorageError::Ended`] instead of waiting on a dead thread.
    pub fn serve(&self, jobs: &Receiver<StoreJob>) {
        loop {
            let job = match jobs.try_recv() {
                Ok(job) => job,
                Err(TryRecvError::Disconnected) => return,
                Err(TryRecvError::Empty) => {
                    let stepped = catch_unwind(AssertUnwindSafe(|| self.idle().unwrap_or(false)))
                        .unwrap_or_else(|panic| {
                            self.store.panicked(&*panic);
                            false
                        });
                    if stepped {
                        continue;
                    }
                    match jobs.recv() {
                        Ok(job) => job,
                        Err(_) => return,
                    }
                }
            };
            if let Err(panic) =
                catch_unwind(AssertUnwindSafe(|| self.store.posted.run(job, self.store)))
            {
                self.store.panicked(&*panic);
            }
        }
    }

    /// What a host whose queue of store jobs just drained runs: one step when the machine asks
    /// for one. Answers whether it ran, so the host checks its queue again before the next.
    pub fn idle(&self) -> Result<bool, StorageError> {
        let frames = self.wake(MaintenanceWake::Idle)?;
        if frames == 0 {
            return Ok(false);
        }
        self.step(frames)?;
        Ok(true)
    }

    /// The step the last commits' wakes handed out, taken once and lock-free: its budget in
    /// frames, or 0. Every commit wakes the machine, whatever made it (an open, a pulled page, the
    /// store's own bookkeeping), so a host that queues what it takes pays each commit's debt in a
    /// step behind it.
    #[must_use]
    pub fn due(&self) -> u64 {
        self.store.driver.due()
    }
}
