//! The scheduler (sans-IO §2.6): which job is due, which the core runs, and the one wake the host
//! arms. The core leases the next due job inside the partition the store stands in, runs it in its
//! own engine, and settles it when it ends. Jobs run one at a time, each leased and settled in
//! the partition it was leased in. Time is a reading: the core never waits for a job's time, the
//! host wakes it at the `schedule` its `Idle` step names.

use binding::{CoreInput, Stand};
use storage::{EmbeddedStore, ScheduledJob, StorageError};
use value::Time;

use crate::calls::Calls;

/// When the next job a lease would take is due, as far as the core has read it.
#[derive(Clone, Copy)]
enum Next {
    /// A job was written, leased, settled or the partition moved since the last read.
    Stale,
    Read(Option<i64>),
}

/// The job the core runs, and the partition it was leased in.
struct Leased {
    job: String,
    partition: String,
}

/// How a job ended: a mutation's commit completed it, an action returned, or it threw.
pub(crate) enum Outcome {
    Committed,
    Completed,
    Failed(String),
}

pub(crate) struct Schedule {
    /// Whether the host runs jobs, and with `Some(true)` only those of the device's own
    /// functions: a replicating device runs no other.
    local: Option<bool>,
    next: Next,
    leased: Option<Leased>,
    /// The partition `next` was read in.
    seen: Option<String>,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            local: None,
            next: Next::Stale,
            leased: None,
            seen: None,
        }
    }
}

impl Schedule {
    /// Takes one of the host's inputs that concerns the scheduler; any other is not its.
    pub(crate) fn take(&mut self, input: &CoreInput) {
        if let CoreInput::Jobs { local } = input {
            self.local = Some(*local);
            self.next = Next::Stale;
        }
    }

    /// Jobs were written or canceled since the schedule was last read.
    pub(crate) fn stale(&mut self) {
        self.next = Next::Stale;
    }

    /// The store lost its data: what was read of its schedule is gone.
    pub(crate) fn cleared(&mut self) {
        self.next = Next::Stale;
    }

    /// What was read of the schedule is the partition left's once the store stands in another.
    fn sync(&mut self, calls: &Calls) {
        if self.seen.as_deref() != Some(calls.partition()) {
            self.seen = Some(calls.partition().to_owned());
            self.next = Next::Stale;
        }
    }

    /// Leases the next job due, when none runs: the core runs it and ends it with `finished`.
    pub(crate) fn serve(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
        calls: &Calls,
    ) -> Result<Option<(ScheduledJob, String)>, StorageError> {
        self.sync(calls);
        let (Some(local), None) = (self.local, &self.leased) else {
            return Ok(None);
        };
        let key = calls.partition();
        let Some(due) = self.due(store, local)? else {
            return Ok(None);
        };
        if due > now.now_ms() {
            return Ok(None);
        }
        self.next = Next::Stale;
        let leased = stored(store, &mut |store| {
            store.schedule().lease().write(now.now_ms(), local)
        })?;
        Ok(leased.map(|job| {
            let partition = key.to_owned();
            self.leased = Some(Leased {
                job: job.job_id.clone(),
                partition: partition.clone(),
            });
            (job, partition)
        }))
    }

    /// The job `job` ended: settled, unless the store left the partition it was leased in.
    pub(crate) fn finished(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
        calls: &Calls,
        job: &str,
        outcome: Outcome,
    ) -> Result<(), StorageError> {
        let Some(leased) = self.leased.take_if(|leased| leased.job == job) else {
            return Ok(());
        };
        self.next = Next::Stale;
        if calls.serves(&Stand::Partition {
            key: leased.partition,
        }) {
            settle(store, now, job, outcome)?;
        }
        Ok(())
    }

    /// The wall-clock instant, in milliseconds, of the earliest job still to come, when the host
    /// has a wake to arm: none while a job runs, before the host runs jobs, or before the store
    /// stands in a partition, for an input ends each of those waits.
    pub(crate) fn wake(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
    ) -> Result<Option<f64>, StorageError> {
        let (Some(local), None) = (self.local, &self.leased) else {
            return Ok(None);
        };
        Ok(self
            .due(store, local)?
            .filter(|due| *due > now.now_ms())
            .map(precise))
    }

    fn due(&mut self, store: &EmbeddedStore, local: bool) -> Result<Option<i64>, StorageError> {
        if let Next::Read(due) = self.next {
            return Ok(due);
        }
        let due = stored(store, &mut |store| store.schedule().wake(local))?;
        self.next = Next::Read(due);
        Ok(due)
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a due time is milliseconds since the epoch, far below 2^53"
)]
const fn precise(due: i64) -> f64 {
    due as f64
}

fn settle(
    store: &EmbeddedStore,
    now: Time,
    job: &str,
    outcome: Outcome,
) -> Result<(), StorageError> {
    match outcome {
        Outcome::Committed => Ok(()),
        Outcome::Completed => stored(store, &mut |store| {
            store.schedule().complete(job, now.now_ms())
        })
        .map(drop),
        Outcome::Failed(error) => stored(store, &mut |store| {
            store.schedule().fail(job, now.now_ms(), &error)
        })
        .map(drop),
    }
}

/// Runs `work` as one store job on the owning thread.
fn stored<T>(
    store: &EmbeddedStore,
    work: &mut dyn FnMut(&EmbeddedStore) -> Result<T, StorageError>,
) -> Result<T, StorageError> {
    let mut answer = Err(StorageError::Ended);
    store.job(&mut |store| answer = work(store))?;
    answer
}
