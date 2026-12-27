//! docs/spec/storage/lsm.yaml, Transacted

use crate::Error;
use crate::frame;
use crate::maintenance::Phase;
use crate::probe::Probe;
use crate::staged::Layer;
use crate::version::Below;
use std::rc::Rc;

use super::state::{Life, Pay};
use super::{
    Admit, Batch, Clear, Engine, Fold, Opened, PACE, Progress, REPLAYED, STEP, Step, Stored,
    Transaction,
};

impl Engine {
    /// docs/spec/storage/lsm.yaml, Transacted
    #[must_use]
    pub fn transaction(self: &Rc<Self>) -> Transaction {
        Transaction {
            engine: Rc::clone(self),
            overlay: std::mem::take(&mut *self.staging.borrow_mut()),
            pinned: None,
            scratch: std::cell::Cell::default(),
            admit: Admit::Cache,
        }
    }

    /// docs/spec/storage/segments.md, Staged
    pub(super) fn restage(&self, mut layer: Layer) {
        layer.empty();
        *self.staging.borrow_mut() = layer;
    }

    /// docs/spec/storage/segments.md, Admission
    #[must_use]
    pub fn writing(self: &Rc<Self>) -> Transaction {
        let mut transaction = self.transaction();
        transaction.admit = Admit::Index;
        self.cache.probe.begun();
        self.cache.writing();
        transaction
    }

    /// docs/spec/storage/lsm.yaml, Transacted; docs/spec/storage/segments.md, Pin
    pub fn snapshot(self: &Rc<Self>) -> Result<Transaction, Error> {
        Ok(Transaction {
            engine: Rc::clone(self),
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
        let mut life = self.life.borrow_mut();
        let Life::Open(running) = &mut *life else {
            return Ok(());
        };
        // docs/spec/storage/maintenance.md, Backpressure; docs/spec/storage/lsm.yaml, Failures
        match self.pay(running, pay) {
            Ok(done) => {
                running.debt = running.debt.saturating_sub(done as u64);
                self.sweep(&mut running.files);
            }
            Err(error) => self.failed(&mut life, &error),
        }
        Ok(())
    }

    fn pay(&self, running: &mut Opened, pay: Pay) -> Result<usize, Error> {
        let _wait = Probe::phase("lsm backpressure");
        match pay {
            Pay::Share(budget) => self.spend(running, budget),
            // docs/spec/storage/lsm.yaml, Backlog
            Pay::Whole(budget) => {
                let generation = running.fold.generation();
                let done = self.spend(running, budget)?;
                if running.fold.generation() != generation {
                    return Ok(done);
                }
                Ok(done + self.fold_step(Phase::Open, running, usize::MAX)?.0)
            }
        }
    }

    /// docs/spec/storage/maintenance.md, Backpressure
    fn spend(&self, running: &mut Opened, budget: usize) -> Result<usize, Error> {
        let mut done = 0;
        loop {
            let piece = self.run(Phase::Open, running, budget - done)?;
            done += piece;
            if piece == 0 || done >= budget {
                return Ok(done);
            }
        }
    }

    fn failed(&self, life: &mut Life, error: &Error) {
        if *error == Error::Indeterminate {
            self.end(life);
        } else if let Ok(Some((_, running))) = life.running() {
            Self::abandon(running);
            running.asked = running.asked.fail();
            self.sweep(&mut running.files);
        }
    }

    /// docs/spec/storage/maintenance.md, Debt
    pub(super) fn append(&self, batch: &Batch, durable: bool) -> Result<Option<Pay>, Error> {
        let size = frame::size(batch.ops.ops())?;
        let mut life = self.life.borrow_mut();
        let running = match &mut *life {
            Life::Open(running) => running,
            Life::Fenced { .. } | Life::Closed { .. } => return Err(Error::Fenced),
            Life::Ended => return Err(Error::Ended),
        };
        // docs/spec/storage/lsm.yaml, Versioned
        running.commits += 1;
        let backlog = Self::backlog(running);
        let deleted = running.live.memtable.deleted();
        let held = running.live.memtable.held();
        if let Err(error) = running.log.append(&batch.ops, size, durable) {
            self.publish(running);
            if error == Error::Indeterminate {
                self.end(&mut life);
            }
            return Err(error);
        }
        for (lower, upper) in batch.ops.ranges.iter() {
            running.stamp += 1;
            running.live.delete_range(lower, upper, running.stamp);
        }
        let mut along = running.live.shelve(batch.ops.points());
        for (key, value) in batch.ops.points() {
            running.stamp += 1;
            let placed = value.map(|value| along.place(value.len()));
            running.live.write(key, placed, running.stamp);
        }
        let fresh = running.live.memtable.deleted().saturating_sub(deleted);
        // docs/spec/storage/segments.md, Sorted
        let frozen = running.fold.frozen().map(|frozen| &frozen.mem);
        let mut below = Below::new(frozen, &running.files.segments, self.options.filtered);
        if let Err(error) = running.live.settle(held, running.stamp, &mut below) {
            self.end(&mut life);
            return Err(error.sorted());
        }
        let appended = Self::backlog(running).saturating_sub(backlog);
        let owed = Self::owed(Phase::Open, running);
        let accrued = running.debt.min(owed);
        let room = self.options.backlog.saturating_sub(backlog);
        let paced = if fresh > 0 && running.clear != Clear::Idle {
            fresh.saturating_mul(Self::stored(running).mean().saturating_mul(PACE))
        } else {
            0
        };
        running.debt = accrued
            + Self::share(owed - accrued, appended, room)
                .max(paced)
                .min(owed - accrued);
        let pay = self.payment(running, backlog, appended);
        self.publish(running);
        Ok(pay)
    }

    fn payment(&self, running: &Opened, backlog: u64, appended: u64) -> Option<Pay> {
        if Self::backlog(running) <= self.options.backlog || running.asked.failed() {
            return None;
        }
        let Some(frozen) = running.fold.frozen() else {
            // docs/spec/storage/maintenance.md, Backpressure
            return running.asked.handed().then_some(Pay::Share(0));
        };
        // docs/spec/storage/lsm.yaml, Backlog
        let room = (REPLAYED * self.options.backlog)
            .saturating_sub(frozen.log.size() + frozen.mem.slack() + backlog);
        let due = self.due(running);
        let whole = appended >= room;
        Some(Self::share(due, appended, room))
            .filter(|pay| *pay > 0)
            .map(|pay| usize::try_from(pay).unwrap_or(usize::MAX))
            .map(if whole { Pay::Whole } else { Pay::Share })
    }

    /// docs/spec/storage/maintenance.md, Debt
    pub(crate) fn share(work: u64, part: u64, room: u64) -> u64 {
        (u128::from(work) * u128::from(part.min(room)))
            .checked_div(u128::from(room))
            .and_then(|share| u64::try_from(share).ok())
            .unwrap_or(work)
    }

    /// docs/spec/storage/maintenance.md, Bounded, Locks, Zeros
    pub(crate) fn step(&self, budget: usize) -> Result<Step, Error> {
        let _held = self.cache.hold();
        let mut life = self.life.borrow_mut();
        let Some((phase, running)) = life.running()? else {
            return Ok(Step::default());
        };
        running.asked = running.asked.stepped();
        let owed = usize::try_from(running.debt).unwrap_or(usize::MAX);
        let budget = budget.max(owed.min(STEP));
        let done = match self.run(phase, running, budget) {
            Ok(done) => done,
            Err(error) => {
                self.failed(&mut life, &error);
                return Err(error);
            }
        };
        let sorted = match self.sort(phase, running, budget.saturating_sub(done)) {
            Ok(sorted) => sorted,
            Err(error) => {
                self.end(&mut life);
                return Err(error.sorted());
            }
        };
        running.debt = running.debt.saturating_sub(done as u64);
        let work = done + sorted;
        if let Phase::Fenced { target } = phase
            && matches!(running.fold, Fold::Rest)
            && running.live.is_empty()
            && running.merges.is_empty()
        {
            self.sweep(&mut running.files);
            self.shut(&mut life, target);
            return Ok(Step { work, remaining: 0 });
        }
        let remaining = self.pending(phase, running);
        self.sweep(&mut running.files);
        Ok(Step { work, remaining })
    }

    /// docs/spec/storage/segments.md, Sorted
    fn sort(&self, phase: Phase, running: &mut Opened, budget: usize) -> Result<usize, Error> {
        let left = running.live.drafting();
        if phase != Phase::Open || left == 0 || budget == 0 {
            return Ok(0);
        }
        let frozen = running.fold.frozen().map(|frozen| &frozen.mem);
        let mut below = Below::new(frozen, &running.files.segments, self.options.filtered);
        if running.live.sort(budget as u64, &mut below)? {
            self.publish(running);
        }
        Ok(usize::try_from(left - running.live.drafting()).unwrap_or(usize::MAX))
    }

    /// docs/spec/storage/lsm.yaml, Bounded
    pub(super) fn run(
        &self,
        phase: Phase,
        running: &mut Opened,
        budget: usize,
    ) -> Result<usize, Error> {
        let (done, progress) = self.fold_step(phase, running, budget)?;
        if progress == Progress::Unfolded || done > 0 {
            return Ok(done);
        }
        self.advance(phase, running, budget)
    }

    /// docs/spec/storage/maintenance.md, Owed
    pub(crate) fn pending(&self, phase: Phase, running: &Opened) -> u64 {
        let called = if matches!(running.fold, Fold::Rest) && self.folds(phase, running) {
            running.log.size().max(1)
        } else {
            0
        };
        let drafting = if phase == Phase::Open {
            running.live.drafting()
        } else {
            0
        };
        called + Self::owed(phase, running) + u64::from(Self::clearing(phase, running)) + drafting
    }

    pub(super) fn stored(running: &Opened) -> Stored {
        let frozen = running.fold.frozen().map(|frozen| &frozen.mem);
        let mut stored = Stored::default();
        for mem in std::iter::once(&running.live).chain(frozen) {
            let (deleted, deleted_work) = mem.deleted();
            let work = mem.work();
            stored.work += work;
            stored.values += (mem.len() as u64).saturating_sub(deleted);
            stored.valued += work.saturating_sub(deleted_work);
            stored.deleted += deleted;
        }
        for segment in running.files.segments.iter() {
            stored.work += segment.work;
            stored.valued += segment.work;
            stored.values += segment.values;
            stored.hidden += segment.hidden;
        }
        stored
    }

    /// docs/spec/storage/lsm.yaml, Backlog
    pub(crate) fn backlog(running: &Opened) -> u64 {
        running.log.size() + running.live.slack()
    }
}
