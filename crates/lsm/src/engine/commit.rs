//! docs/spec/storage/lsm.yaml, Transacted

use crate::Error;
use crate::frame;
use crate::log::Log;
use crate::maintenance::Stage;
use crate::staged::Layer;
use std::sync::{Arc, PoisonError};

use super::{
    Admit, Batch, Clear, Engine, PACE, Progress, REPLAYED, STEP, State, Step, Stored, Transaction,
    Work,
};

impl Engine {
    /// docs/spec/storage/lsm.yaml, Transacted
    #[must_use]
    pub fn transaction(self: &Arc<Self>) -> Transaction {
        Transaction {
            engine: Arc::clone(self),
            overlay: std::mem::take(
                &mut *self.staging.lock().unwrap_or_else(PoisonError::into_inner),
            ),
            pinned: None,
            scratch: std::cell::Cell::default(),
            admit: Admit::Cache,
        }
    }

    /// docs/spec/storage/segments.md, Staged
    pub(super) fn restage(&self, mut layer: Layer) {
        layer.empty();
        *self.staging.lock().unwrap_or_else(PoisonError::into_inner) = layer;
    }

    /// docs/spec/storage/segments.md, Admission
    #[must_use]
    pub fn writing(self: &Arc<Self>) -> Transaction {
        let mut transaction = self.transaction();
        transaction.admit = Admit::Index;
        #[cfg(feature = "counters")]
        self.cache.begun();
        self.cache.writing();
        transaction
    }

    /// docs/spec/storage/lsm.yaml, Transacted; docs/spec/storage/segments.md, Pin
    pub fn snapshot(self: &Arc<Self>) -> Result<Transaction, Error> {
        Ok(Transaction {
            engine: Arc::clone(self),
            overlay: Layer::default(),
            pinned: Some(self.pin()?),
            scratch: std::cell::Cell::default(),
            admit: Admit::Cache,
        })
    }

    /// docs/spec/storage/maintenance.md, Backpressure
    pub fn commit(&self, batch: Batch, durable: bool) -> Result<(), Error> {
        let appended = self.append(&batch, durable);
        self.restage(batch.ops);
        let Some(pay) = appended? else {
            return Ok(());
        };
        #[cfg(feature = "counters")]
        let mut work = crate::counted::locked(&self.work, "lsm work wait");
        #[cfg(not(feature = "counters"))]
        let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        #[cfg(feature = "counters")]
        let backpressure = crate::counted::Phase::enter("lsm backpressure");
        let paid = match pay {
            Pay::Share(budget) => self.run(&mut work, budget),
            // docs/spec/storage/lsm.yaml, Backlog
            Pay::Whole(budget) => self.standing().and_then(|frozen| {
                let done = self.run(&mut work, budget)?;
                if frozen.is_some() && self.standing()? == frozen {
                    Ok(done + self.fold_step(&mut work, usize::MAX)?.0)
                } else {
                    Ok(done)
                }
            }),
        };
        #[cfg(feature = "counters")]
        drop(backpressure);
        let Ok(mut state) = self.state() else {
            return Ok(());
        };
        // docs/spec/storage/maintenance.md, Backpressure; docs/spec/storage/lsm.yaml, Failures
        match paid {
            Ok(done) => state.debt = state.debt.saturating_sub(done as u64),
            Err(Error::Indeterminate) => self.end(&mut state),
            Err(_) => {
                self.abandon(&mut work, &mut state);
                state.asked = state.asked.fail();
            }
        }
        self.sweep(&mut state);
        Ok(())
    }

    /// docs/spec/storage/maintenance.md, Debt
    pub(super) fn append(&self, batch: &Batch, durable: bool) -> Result<Option<Pay>, Error> {
        let size = frame::size(batch.ops.ops())?;
        let mut state = self.state()?;
        if state.stage != Stage::Open {
            return Err(Error::Fenced);
        }
        // docs/spec/storage/lsm.yaml, Versioned
        state.commits += 1;
        let backlog = Self::backlog(&state);
        let deleted = state.live.memtable.deleted();
        let held = state.live.memtable.held();
        if let Err(error) = state.log.append(&batch.ops, size, durable) {
            if error == Error::Indeterminate {
                self.end(&mut state);
            }
            self.publish(&mut state);
            return Err(error);
        }
        for (lower, upper) in batch.ops.ranges.iter() {
            state.stamp += 1;
            let stamp = state.stamp;
            state.live.delete_range(lower, upper, stamp);
        }
        let mut along = state.live.shelve(batch.ops.points());
        for (key, value) in batch.ops.points() {
            state.stamp += 1;
            let stamp = state.stamp;
            let placed = value.map(|value| along.place(value.len()));
            state.live.write(key, placed, stamp);
        }
        let fresh = state.live.memtable.deleted().saturating_sub(deleted);
        // docs/spec/storage/segments.md, Sorted
        if let Err(error) = state.settle(held, self.options.filtered) {
            self.end(&mut state);
            self.publish(&mut state);
            return Err(error.sorted());
        }
        #[cfg(feature = "counters")]
        state.logged();
        let appended = Self::backlog(&state).saturating_sub(backlog);
        let owed = Self::owed(&state);
        let accrued = state.debt.min(owed);
        let room = self.options.backlog.saturating_sub(backlog);
        let paced = if fresh > 0 && state.clear != Clear::Idle {
            fresh.saturating_mul(Self::stored(&state).mean().saturating_mul(PACE))
        } else {
            0
        };
        state.debt = accrued
            + Self::share(owed - accrued, appended, room)
                .max(paced)
                .min(owed - accrued);
        let frozen = state
            .frozen
            .as_ref()
            .map(|frozen| frozen.log.as_ref().map_or_default(Log::size) + frozen.mem.slack());
        #[cfg(feature = "counters")]
        {
            let logs = frozen.unwrap_or_default() + Self::backlog(&state);
            crate::counted::LOGGED.fetch_max(logs, std::sync::atomic::Ordering::Relaxed);
            state.crossed[0] = state.crossed[0].max(appended);
            crate::counted::PASSED.fetch_max(
                logs.saturating_sub(
                    REPLAYED * self.options.backlog
                        + state.crossed[0]
                        + state.crossed[1]
                        + state.live.drafted(),
                ),
                std::sync::atomic::Ordering::Relaxed,
            );
            let generation = state.frozen.as_ref().map(|frozen| frozen.generation);
            if generation.is_some() && generation == state.whole {
                crate::counted::UNRETIRED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            let room = (REPLAYED * self.options.backlog)
                .saturating_sub(frozen.unwrap_or_default() + backlog);
            state.whole = generation.filter(|_| {
                Self::backlog(&state) > self.options.backlog
                    && !state.asked.failed()
                    && appended >= room
            });
        }
        let pay = if Self::backlog(&state) <= self.options.backlog || state.asked.failed() {
            None
        } else if let Some(frozen) = frozen {
            // docs/spec/storage/lsm.yaml, Backlog
            let room = (REPLAYED * self.options.backlog).saturating_sub(frozen + backlog);
            let due = self.due(&state);
            let whole = appended >= room;
            Some(Self::share(due, appended, room))
                .filter(|pay| *pay > 0)
                .map(|pay| usize::try_from(pay).unwrap_or(usize::MAX))
                .map(if whole { Pay::Whole } else { Pay::Share })
        } else {
            // docs/spec/storage/maintenance.md, Backpressure
            state.asked.handed().then_some(Pay::Share(0))
        };
        self.publish(&mut state);
        Ok(pay)
    }

    /// docs/spec/storage/lsm.yaml, Backlog
    fn standing(&self) -> Result<Option<u64>, Error> {
        Ok(self
            .state()?
            .frozen
            .as_ref()
            .map(|frozen| frozen.generation))
    }

    /// docs/spec/storage/maintenance.md, Debt
    pub(crate) fn share(work: u64, part: u64, room: u64) -> u64 {
        if part >= room {
            return work;
        }
        u64::try_from(u128::from(work) * u128::from(part) / u128::from(room)).unwrap_or(work)
    }

    /// docs/spec/storage/maintenance.md, Bounded, Locks, Zeros
    pub(crate) fn step(&self, budget: usize) -> Result<Step, Error> {
        let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        let _held = self.cache.hold();
        let (phase, budget) = {
            let mut state = self.state()?;
            state.asked = state.asked.stepped();
            let owed = usize::try_from(state.debt).unwrap_or(usize::MAX);
            (state.stage, budget.max(owed.min(STEP)))
        };
        let stepped = self.stepped(&mut work, phase, budget);
        let mut state = self.state()?;
        let stepped = stepped
            .and_then(|done| Ok((done, self.sort(&mut state, budget.saturating_sub(done))?)));
        let result = match stepped {
            Err(Error::Indeterminate) => {
                self.end(&mut state);
                Err(Error::Indeterminate)
            }
            Err(error) => {
                self.abandon(&mut work, &mut state);
                state.asked = state.asked.fail();
                Err(error)
            }
            Ok((done, sorted)) => {
                state.debt = state.debt.saturating_sub(done as u64);
                if state.stage != Stage::Open
                    && state.frozen.is_none()
                    && state.live.is_empty()
                    && work.jobs.is_empty()
                {
                    self.abandon(&mut work, &mut state);
                    state.stage = Stage::Closed;
                    state.segments = Arc::new([]);
                    self.publish(&mut state);
                    self.cache.clear();
                    self.cache.closed();
                }
                Ok(Step {
                    work: done + sorted,
                    remaining: self.pending(&state),
                })
            }
        };
        self.sweep(&mut state);
        result
    }

    /// docs/spec/storage/segments.md, Sorted
    fn sort(&self, state: &mut State, budget: usize) -> Result<usize, Error> {
        let left = state.live.drafting();
        if state.stage != Stage::Open || left == 0 || budget == 0 {
            return Ok(0);
        }
        match state.sort(budget as u64, self.options.filtered) {
            Ok(sorted) => {
                if sorted {
                    self.publish(state);
                }
                Ok(usize::try_from(left - state.live.drafting()).unwrap_or(usize::MAX))
            }
            Err(error) => {
                self.end(state);
                Err(error.sorted())
            }
        }
    }

    /// docs/spec/storage/lifecycle.yaml, Asked
    pub(super) fn wrote(&self) -> Result<(), Error> {
        let mut state = self.state()?;
        state.asked = state.asked.wrote();
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Planned; docs/spec/storage/close.md, Steps
    pub(super) fn stepped(
        &self,
        work: &mut Work,
        phase: Stage,
        budget: usize,
    ) -> Result<usize, Error> {
        match phase {
            Stage::Closed | Stage::Ended => Ok(0),
            Stage::Fenced { .. } | Stage::Open => self.run(work, budget),
        }
    }

    /// docs/spec/storage/lsm.yaml, Bounded
    pub(super) fn run(&self, work: &mut Work, budget: usize) -> Result<usize, Error> {
        let (done, progress) = self.fold_step(work, budget)?;
        if progress == Progress::Unfolded || done >= budget {
            return Ok(done);
        }
        Ok(done + self.advance(work, budget - done)?)
    }

    /// docs/spec/storage/maintenance.md, Owed
    pub(crate) fn pending(&self, state: &State) -> u64 {
        let called = if state.frozen.is_none() && self.folds(state) {
            state.log.size().max(1)
        } else {
            0
        };
        let drafting = if state.stage == Stage::Open {
            state.live.drafting()
        } else {
            0
        };
        called + Self::owed(state) + u64::from(Self::clearing(state)) + drafting
    }

    pub(super) fn stored(state: &State) -> Stored {
        let mems = std::iter::once(&state.live).chain(state.frozen.as_ref().map(|held| &held.mem));
        let mut stored = Stored::default();
        for mem in mems {
            let (deleted, deleted_work) = mem.deleted();
            let work = mem.work();
            stored.work += work;
            stored.values += (mem.len() as u64).saturating_sub(deleted);
            stored.valued += work.saturating_sub(deleted_work);
            stored.deleted += deleted;
        }
        for segment in state.segments.iter() {
            stored.work += segment.work;
            stored.valued += segment.work;
            stored.values += segment.values;
            stored.hidden += segment.hidden;
        }
        stored
    }
}

/// docs/spec/storage/maintenance.md, Backpressure
pub(super) enum Pay {
    Share(usize),
    Whole(usize),
}
