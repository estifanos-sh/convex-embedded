//! A transaction's snapshot, commit and append.

use crate::Error;
use crate::frame;
use crate::log::Log;
use crate::maintenance::Stage;
use crate::staged::Layer;
use std::sync::{Arc, PoisonError};

use super::{
    Admit, Asked, Batch, Clear, Engine, PACE, Progress, REPLAYED, STEP, State, Step, Stored,
    Transaction, Work,
};

impl Engine {
    /// A transaction over the engine: its reads see its own writes, and its commit is one frame.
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

    /// docs/spec/storage/segments.md, Staged: keeps `layer`'s buffers, emptied, for the next
    /// transaction.
    pub(super) fn restage(&self, mut layer: Layer) {
        layer.empty();
        *self.staging.lock().unwrap_or_else(PoisonError::into_inner) = layer;
    }

    /// A transaction a write runs in: as [`Self::transaction`], but the blocks its reads decode
    /// pass the cache by, so a write never evicts what queries keep reading
    /// (docs/spec/storage/segments.md, Admission).
    #[must_use]
    pub fn writing(self: &Arc<Self>) -> Transaction {
        let mut transaction = self.transaction();
        transaction.admit = Admit::Index;
        transaction
    }

    /// A transaction whose every read answers from the engine's current version, whatever
    /// commits or steps follow: one state, read on any thread without the engine's lock.
    pub fn snapshot(self: &Arc<Self>) -> Result<Transaction, Error> {
        Ok(Transaction {
            engine: Arc::clone(self),
            overlay: Layer::default(),
            pinned: Some(self.pin()?),
            scratch: std::cell::Cell::default(),
            admit: Admit::Cache,
        })
    }

    /// Appends the batch as one frame; a durable commit returns only once the frame is synced.
    /// A commit does no maintenance, unless its log is past its backlog while that log's fold or
    /// the step that freezes it is still owed: then it pays at once its share of that fold against
    /// the room left before the logs an open replays reach `REPLAYED` backlogs.
    pub fn commit(&self, batch: Batch, durable: bool) -> Result<(), Error> {
        let appended = self.append(&batch, durable);
        self.restage(batch.ops);
        let Some(budget) = appended? else {
            return Ok(());
        };
        let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        let paid = self.run(&mut work, budget);
        let Ok(mut state) = self.state() else {
            return Ok(());
        };
        // The commit is done once its frame landed: maintenance that fails after it never
        // becomes the commit's error. One that leaves durability unknown ends the engine; any
        // other is left to the next step, which retries it and surfaces it.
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

    /// [`Self::commit`] under the state lock: appends the frame, applies it to the memtable and
    /// accrues the commit's quota, the share of the work owed that its bytes take of the room left
    /// before the log reaches its backlog, recalculated at every commit as
    /// `tigerbeetle/src/lsm/compaction.zig` paces compaction (values remaining over beats
    /// remaining), so the work owed is accrued by the time the log reaches its backlog and no
    /// commit owes the late rest at once. Answers the budget the commit pays at once, if any.
    pub(super) fn append(&self, batch: &Batch, durable: bool) -> Result<Option<usize>, Error> {
        let size = frame::size(batch.ops.ops())?;
        let mut state = self.state()?;
        if state.stage != Stage::Open {
            return Err(Error::Fenced);
        }
        // Counted before the append: a failed one may have moved the log.
        state.commits += 1;
        let before = state.log.size();
        let deleted = state.live.memtable.deleted();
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
        let mut along = state
            .live
            .shelve(batch.ops.points().filter_map(|(_, value)| value));
        for (key, value) in batch.ops.points() {
            state.stamp += 1;
            let stamp = state.stamp;
            let placed = value.map(|value| along.place(value.len()));
            state.live.write(key, placed, stamp);
        }
        let fresh = state.live.memtable.deleted().saturating_sub(deleted);
        let stamp = state.stamp;
        // The frame landed: a sort that fails is not the commit's to refuse, and the engine ends
        // with its durability unknown, as a failed sync ends it, so the reopen's replay sorts again.
        if state.live.settle(stamp).is_err() {
            self.end(&mut state);
            self.publish(&mut state);
            return Err(Error::Indeterminate);
        }
        let appended = state.log.size().saturating_sub(before);
        let owed = Self::owed(&state);
        let accrued = state.debt.min(owed);
        let room = self.options.backlog.saturating_sub(before);
        let paced = if fresh > 0 && state.clear != Clear::Idle {
            fresh.saturating_mul(Self::stored(&state).mean().saturating_mul(PACE))
        } else {
            0
        };
        state.debt = accrued
            + Self::share(owed - accrued, appended, room)
                .max(paced)
                .min(owed - accrued);
        let pay = if state.log.size() <= self.options.backlog || state.asked.failed() {
            None
        } else if let Some(frozen) = &state.frozen {
            let frozen = frozen.log.as_ref().map_or_default(Log::size);
            let room = (REPLAYED * self.options.backlog).saturating_sub(frozen + before);
            Some(Self::share(self.due(&state), appended, room)).filter(|pay| *pay > 0)
        } else {
            // The step that freezes the log is queued behind this commit: it freezes it now.
            state.asked.handed().then_some(0)
        };
        self.publish(&mut state);
        Ok(pay.map(|pay| usize::try_from(pay).unwrap_or(usize::MAX)))
    }

    /// The share of `work` that `part` bytes take of `room`, rounded down: all of it once they
    /// fill the room.
    pub(super) fn share(work: u64, part: u64, room: u64) -> u64 {
        if part >= room {
            return work;
        }
        u64::try_from(u128::from(work) * u128::from(part) / u128::from(room)).unwrap_or(work)
    }

    /// One bounded step of about `budget` bytes of work, or of the debt when that is more, up to
    /// the most a step does, so steps keep pace with commits queued ahead of them: the log's
    /// zeros when it calls for them, then fold and merge work with what the budget leaves. It
    /// writes the zeros under the state lock, so no frame lands among them, and the rest holding
    /// only the work lock, taking the state lock to read what it slices and to publish what it
    /// finished.
    pub(crate) fn step(&self, budget: usize) -> Result<Step, Error> {
        let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        let (phase, budget) = {
            let mut state = self.state()?;
            state.asked = Asked::Rest;
            let owed = usize::try_from(state.debt).unwrap_or(usize::MAX);
            (state.stage, budget.max(owed.min(STEP)))
        };
        let stepped = self.stepped(&mut work, phase, budget);
        let mut state = self.state()?;
        let result = match stepped {
            Err(Error::Indeterminate) => {
                self.end(&mut state);
                Err(Error::Indeterminate)
            }
            Err(error) => {
                self.abandon(&mut work, &mut state);
                Err(error)
            }
            Ok(done) => {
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
                }
                Ok(Step {
                    work: done,
                    remaining: self.pending(&state),
                })
            }
        };
        self.sweep(&mut state);
        result
    }

    /// A host's step: the fold or merges under way or called for. While closing it folds the log
    /// to the close target, finishes the merges under way, and plans one only when the file bound
    /// holds that fold behind: a merge left unfinished would be written again from its start once
    /// the store reopens.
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

    /// Up to about `budget` bytes of maintenance: the frozen log's fold first, then the merges.
    /// A fold the file bound holds back waits on merges instead of running them all to their end.
    pub(super) fn run(&self, work: &mut Work, budget: usize) -> Result<usize, Error> {
        let (done, progress) = self.fold_step(work, budget)?;
        if progress == Progress::Unfolded || done >= budget {
            return Ok(done);
        }
        Ok(done + self.advance(work, budget - done)?)
    }

    /// Bytes of fold and merge work under way or called for. It reads each merge's own total
    /// and the newest run, so it costs the merges under way and the file bound, never the store.
    pub(crate) fn pending(&self, state: &State) -> u64 {
        let called = if state.frozen.is_none() && self.folds(state) {
            state.log.size().max(1)
        } else {
            0
        };
        called + Self::owed(state) + u64::from(Self::clearing(state))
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
