//! The scheduler: which job is due, which the core runs, and the one wake the host
//! arms. The core leases the next due job inside the partition the store stands in, runs it in its
//! own engine, and settles it when it ends. Jobs run one at a time, each leased and settled in
//! the partition it was leased in. Time is a reading: the core never waits for a job's time, the
//! host wakes it at the `schedule` its `Idle` step names.

use std::collections::BTreeSet;

use binding::{CoreInput, Stand};
use storage::{EmbeddedStore, ScheduledJob, StorageError};
use value::Time;

use crate::calls::Calls;

/// An instant the core has read from the store: when the next job a lease would take is due, or
/// when the next finished job expires.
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
    kind: storage::ScheduledFunctionKind,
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
    expiry: Next,
    leased: Option<Leased>,
    /// The partition `next` was read in.
    seen: Option<String>,
    /// The jobs the scheduler wrote since the watches were told.
    written: BTreeSet<String>,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            local: None,
            next: Next::Stale,
            expiry: Next::Stale,
            leased: None,
            seen: None,
            written: BTreeSet::new(),
        }
    }
}

impl Schedule {
    /// Takes one of the host's inputs that concerns the scheduler; any other is not its.
    pub(crate) fn take(&mut self, input: &CoreInput) {
        if let CoreInput::Jobs { local } = input {
            self.local = Some(*local);
            self.stale();
        }
    }

    /// Jobs were written or canceled since the schedule was last read.
    pub(crate) fn stale(&mut self) {
        self.next = Next::Stale;
        self.expiry = Next::Stale;
    }

    /// The jobs the scheduler wrote since the last call: the `_scheduled_functions` rows its
    /// leases, settles and expiry change.
    pub(crate) fn take_written(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.written)
    }

    /// The store lost its data: what was read of its schedule is gone.
    pub(crate) fn cleared(&mut self) {
        self.stale();
    }

    /// What was read of the schedule is the partition left's once the store stands in another.
    fn sync(&mut self, calls: &Calls) {
        if self.seen.as_deref() != Some(calls.partition()) {
            self.seen = Some(calls.partition().to_owned());
            self.stale();
        }
    }

    /// Deletes the finished jobs whose retention ended by `now`.
    pub(crate) fn expire(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
        calls: &Calls,
    ) -> Result<(), StorageError> {
        self.sync(calls);
        let Some(at) = self.expiring(store)? else {
            return Ok(());
        };
        if at > now.now_ms() {
            return Ok(());
        }
        let gone = stored(store, &mut |store| store.schedule().expire(now.now_ms()))?;
        self.written.extend(gone);
        self.expiry = Next::Stale;
        Ok(())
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
        self.stale();
        let (leased, failed) = stored(store, &mut |store| {
            store.schedule().lease().write(now.now_ms(), local)
        })?;
        self.written.extend(failed);
        self.written
            .extend(leased.iter().map(|job| job.job_id.clone()));
        Ok(leased.map(|job| {
            let partition = key.to_owned();
            self.leased = Some(Leased {
                job: job.job_id.clone(),
                partition: partition.clone(),
                kind: job.kind,
            });
            (job, partition)
        }))
    }

    pub(crate) fn running(&self) -> Option<storage::ScheduledFunctionKind> {
        self.leased.as_ref().map(|leased| leased.kind)
    }

    /// The job the core runs ended: settled, unless the store left the partition it was leased in.
    pub(crate) fn finished(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
        calls: &Calls,
        outcome: Outcome,
    ) -> Result<(), StorageError> {
        let Some(leased) = self.leased.take() else {
            return Ok(());
        };
        let job = leased.job.as_str();
        self.stale();
        if calls.serves(&Stand::Partition {
            key: leased.partition,
        }) {
            if !matches!(outcome, Outcome::Committed) {
                self.written.insert(job.to_owned());
            }
            settle(store, now, job, outcome)?;
        }
        Ok(())
    }

    /// The wall-clock instant, in milliseconds, of the store's next deadline still to come: the
    /// earliest job a lease would take, none while a job runs or before the host runs jobs, for
    /// an input ends each of those waits; or the earliest finished job's expiry.
    pub(crate) fn wake(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
    ) -> Result<Option<f64>, StorageError> {
        let due = match (self.local, &self.leased) {
            (Some(local), None) => self.due(store, local)?,
            _ => None,
        };
        let expiry = self.expiring(store)?;
        Ok(due
            .into_iter()
            .chain(expiry)
            .filter(|at| *at > now.now_ms())
            .min()
            .map(precise))
    }

    fn expiring(&mut self, store: &EmbeddedStore) -> Result<Option<i64>, StorageError> {
        if let Next::Read(at) = self.expiry {
            return Ok(at);
        }
        let at = stored(store, &mut |store| store.schedule().expiry())?;
        self.expiry = Next::Read(at);
        Ok(at)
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
