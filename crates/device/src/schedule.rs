//! The scheduler (sans-IO §2.6, lane P4b): which job is due, which the host runs, and the one wake
//! the host arms. The core leases the next due job inside the partition the store stands in, hands
//! it to the host as a `Job` effect, and settles it when the host reports it `Finished`. Jobs run
//! one at a time, each leased and settled while no exclusive call runs; the host's calls for a job
//! are fenced to the partition it was leased in. Time is a reading: the core never waits for a
//! job's time, the host wakes it at the `schedule` its `Idle` step names.

use binding::{CoreAnswer, CoreEffect, CoreInput, Failure, JobOutcome, ScheduleEdit, Stand};
use storage::{EmbeddedStore, StorageError};
use value::Time;

use crate::calls::Calls;
use crate::outbox::Outbox;

/// When the next job a lease would take is due, as far as the core has read it.
#[derive(Clone, Copy)]
enum Next {
    /// A job was written, leased, settled or the partition moved since the last read.
    Stale,
    Read(Option<i64>),
}

/// The job the host runs, and how it ended once the host said.
struct Leased {
    job: String,
    partition: String,
    ended: Option<JobOutcome>,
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
    pub(crate) fn take(
        &mut self,
        input: CoreInput,
        now: Time,
        store: &EmbeddedStore,
        outbox: &mut Outbox,
    ) {
        match input {
            CoreInput::Jobs { local } => {
                self.local = Some(local);
                self.next = Next::Stale;
            }
            CoreInput::Scheduled => self.next = Next::Stale,
            CoreInput::Schedule { call, edit } => {
                self.next = Next::Stale;
                outbox.settle(call, edited(store, now, edit));
            }
            CoreInput::Finished { job, outcome } => {
                if let Some(leased) = self.leased.as_mut().filter(|leased| leased.job == job) {
                    leased.ended = Some(outcome);
                }
            }
            _ => {}
        }
    }

    /// The store lost its data: what was read of its schedule is gone.
    pub(crate) fn cleared(&mut self) {
        self.next = Next::Stale;
    }

    /// What was read of the schedule is the partition left's once the store stands in another.
    fn sync(&mut self, calls: &Calls) {
        if self.seen.as_deref() != calls.partition() {
            self.seen = calls.partition().map(str::to_owned);
            self.next = Next::Stale;
        }
    }

    /// Settles the job the host finished, then leases the next one due, each only while no
    /// exclusive call runs. The host hears of a leased job as a `Job` effect.
    pub(crate) fn serve(
        &mut self,
        now: Time,
        store: &EmbeddedStore,
        calls: &Calls,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        self.sync(calls);
        if !calls.alone() {
            return Ok(());
        }
        if self
            .leased
            .as_ref()
            .is_some_and(|leased| leased.ended.is_some())
        {
            if let Some(Leased {
                job,
                partition,
                ended: Some(outcome),
            }) = self.leased.take()
            {
                self.next = Next::Stale;
                if calls.serves(&Stand::Partition { key: partition }) {
                    settle(store, now, &job, outcome)?;
                }
            }
        }
        let (Some(local), None, Some(key)) = (self.local, &self.leased, calls.partition()) else {
            return Ok(());
        };
        let Some(due) = self.due(store, local)? else {
            return Ok(());
        };
        if due > now.now_ms() {
            return Ok(());
        }
        self.next = Next::Stale;
        let leased = stored(store, &mut |store| {
            store.schedule().lease().write(now.now_ms(), local)
        })?;
        if let Some(job) = leased {
            let partition = key.to_owned();
            let id = job.job_id.clone();
            outbox.effect(&CoreEffect::Job {
                job: job.try_into().map_err(unrepresentable)?,
                partition: partition.clone(),
            });
            self.leased = Some(Leased {
                job: id,
                partition,
                ended: None,
            });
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
        calls: &Calls,
    ) -> Result<Option<f64>, StorageError> {
        let (Some(local), None, Some(_)) = (self.local, &self.leased, calls.partition()) else {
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

fn edited(store: &EmbeddedStore, now: Time, edit: ScheduleEdit) -> CoreAnswer {
    let answer = match edit {
        ScheduleEdit::Write { job } => job
            .try_into()
            .map_err(|Failure(message)| StorageError::InvalidArgument(message))
            .and_then(|job| stored(store, &mut |store| store.schedule().write(&job)))
            .map(|()| CoreAnswer::Done),
        ScheduleEdit::Cancel { job_id, local } => stored(store, &mut |store| {
            store.schedule().cancel(&job_id, now.now_ms(), local)
        })
        .map(|canceled| CoreAnswer::Canceled {
            canceled: canceled.is_some(),
        }),
    };
    answer.unwrap_or_else(|error| crate::failed(&error.into()))
}

fn settle(
    store: &EmbeddedStore,
    now: Time,
    job: &str,
    outcome: JobOutcome,
) -> Result<(), StorageError> {
    match outcome {
        JobOutcome::Committed => Ok(()),
        JobOutcome::Completed => stored(store, &mut |store| {
            store.schedule().complete(job, now.now_ms())
        })
        .map(drop),
        JobOutcome::Failed { error } => stored(store, &mut |store| {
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

#[cold]
#[inline(never)]
fn unrepresentable(Failure(message): Failure) -> StorageError {
    StorageError::Invariant(message)
}
