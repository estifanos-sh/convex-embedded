//! docs/spec/storage/segments.md, Clear

use crate::Error;
use crate::maintenance::Phase;
use crate::segment::Segment;
use crate::version::Walk;
use std::rc::Rc;

use super::state::Target;
use super::{Clear, Engine, Fold, Opened, STEP};

impl Engine {
    /// docs/spec/storage/segments.md, Clear
    pub(super) fn clears(phase: Phase, running: &Opened) -> Option<bool> {
        if running.clear != Clear::Idle || phase != Phase::Open {
            return None;
        }
        let stored = Self::stored(running);
        let dead = stored
            .hidden
            .saturating_add(stored.deleted.saturating_mul(stored.mean()));
        if dead >= STEP as u64 && dead.saturating_mul(2) >= stored.work {
            return Some(true);
        }
        (running.wasted.saturating_mul(stored.mean()) >= STEP as u64).then_some(false)
    }

    /// docs/spec/storage/segments.md, Clear
    pub(super) fn due_clear(phase: Phase, running: &Opened) -> Option<&Target> {
        match &running.clear {
            Clear::Called(target)
                if phase == Phase::Open
                    && matches!(running.fold, Fold::Rest)
                    && (*target != Target::Whole || running.merges.is_empty()) =>
            {
                Some(target)
            }
            _ => None,
        }
    }

    pub(super) fn clear_freezes(running: &Opened) -> bool {
        matches!(running.clear, Clear::Frozen(_)) && matches!(running.fold, Fold::Rest)
    }

    /// docs/spec/storage/segments.md, Clear
    pub(super) fn clear_begin(&self, phase: Phase, running: &mut Opened) -> bool {
        // docs/spec/storage/maintenance.md, Fenced
        if phase == Phase::Open && running.log.draining() {
            return false;
        }
        if let Some(whole) = Self::clears(phase, running) {
            let marked = std::mem::take(&mut running.marked);
            let wasted = std::mem::take(&mut running.wasted);
            let work = wasted.saturating_mul(Self::stored(running).mean());
            running.clear = Clear::Frozen(if whole {
                Target::Whole
            } else {
                Target::Spans(marked, work)
            });
            self.clears.set(self.clears.get() + 1);
            self.marked.set(self.marked.get() + u64::from(!whole));
        }
        let freezes = Self::clear_freezes(running);
        if freezes && let Clear::Frozen(target) = std::mem::replace(&mut running.clear, Clear::Idle)
        {
            running.clear = Clear::Called(target);
        }
        freezes && !running.live.is_empty()
    }

    /// docs/spec/storage/segments.md, Clear
    pub(super) fn mark(&self, walk: Walk) -> Result<(), Error> {
        let wasted = walk.wasted;
        let Some((lower, upper)) = walk.span() else {
            return Ok(());
        };
        let mut life = self.life.borrow_mut();
        let Some((phase, running)) = life.running()? else {
            return Ok(());
        };
        running.marked.insert(lower, upper);
        running.wasted = running.wasted.max(wasted);
        if running.clear != Clear::Idle {
            let owed = Self::owed(phase, running);
            let paid = wasted.saturating_mul(Self::stored(running).mean());
            running.debt = running.debt.saturating_add(paid).min(owed);
        }
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Buried
    pub(super) fn paint(&self, stamp: u64, lower: &[u8], upper: &[u8]) -> Result<(), Error> {
        let mut life = self.life.borrow_mut();
        let Some((phase, running)) = life.running()? else {
            return Ok(());
        };
        if phase != Phase::Open
            || running.stamp != stamp
            || running.live.ranges.buries(lower, upper, stamp)
        {
            return Ok(());
        }
        running.live.delete_range(lower, upper, stamp);
        self.publish(running);
        Ok(())
    }

    pub(crate) fn clearing(phase: Phase, running: &Opened) -> bool {
        Self::clears(phase, running).is_some()
            || Self::clear_freezes(running)
            || Self::due_clear(phase, running).is_some()
    }

    /// docs/spec/storage/maintenance.md, Debt
    pub(super) fn owed(phase: Phase, running: &Opened) -> u64 {
        Self::folding(running) + Self::merges(phase, running)
    }

    /// docs/spec/storage/maintenance.md, Backpressure
    pub(super) fn due(&self, running: &Opened) -> u64 {
        if running.fold.frozen().is_some() && self.held(Phase::Open, running) {
            Self::owed(Phase::Open, running)
        } else {
            Self::folding(running)
        }
    }

    /// docs/spec/storage/maintenance.md, Owed
    pub(super) fn folding(running: &Opened) -> u64 {
        match &running.fold {
            Fold::Rest => 0,
            Fold::Frozen(frozen) => frozen.mem.work().max(1),
            Fold::Planned(_, job) => job.left().max(1),
        }
    }

    /// docs/spec/storage/maintenance.md, Owed
    pub(super) fn merges(phase: Phase, running: &Opened) -> u64 {
        let merging = running
            .merges
            .iter()
            .map(|job| job.left().max(1))
            .sum::<u64>();
        let free = Self::free(running);
        let due = Self::due_clear(phase, running);
        let planned = match due {
            Some(Target::Spans(_, work)) => *work,
            _ => Self::called(phase, running)
                .map_or_default(|end| free[..end].iter().map(|segment| segment.work).sum()),
        };
        let cleared = match &running.clear {
            Clear::Frozen(Target::Whole) | Clear::Called(Target::Whole) if due.is_none() => running
                .files
                .segments
                .iter()
                .map(|segment| segment.work)
                .sum(),
            Clear::Frozen(Target::Spans(_, work)) | Clear::Called(Target::Spans(_, work))
                if due.is_none() =>
            {
                *work
            }
            _ => 0,
        };
        merging + planned + cleared
    }

    /// docs/spec/storage/lsm.yaml, Bounded
    pub(super) fn held(&self, phase: Phase, running: &Opened) -> bool {
        let files = &running.files;
        files.segments.len() + running.merges.len() + files.retired.len() >= self.bound()
            && Self::merging(phase, running)
    }

    /// docs/spec/storage/lsm.yaml, Bounded
    pub(crate) fn bound(&self) -> usize {
        self.options.files.saturating_sub(2 + self.options.reserved)
    }

    /// docs/spec/storage/segments.md, Tier
    pub(super) fn levels(running: &Opened) -> usize {
        let mut newer: u64 = 0;
        let mut levels = 0;
        for segment in running.files.segments.iter() {
            levels += usize::from(segment.weight() > newer.saturating_mul(2));
            newer = newer.saturating_add(segment.weight());
        }
        levels.max(1)
    }

    pub(crate) fn merging(phase: Phase, running: &Opened) -> bool {
        !running.merges.is_empty() || Self::called(phase, running).is_some()
    }

    /// docs/spec/storage/lsm.yaml, Planned, Bounded
    pub(super) fn advance(
        &self,
        phase: Phase,
        running: &mut Opened,
        budget: usize,
    ) -> Result<usize, Error> {
        self.plan(phase, running)?;
        if budget == 0 || running.merges.is_empty() {
            return Ok(0);
        }
        let (written, done) = self.slice(running, budget)?;
        if done {
            self.plan(phase, running)?;
        }
        Ok(written.clamp(1, budget))
    }

    /// docs/spec/storage/lsm.yaml, Planned
    pub(super) fn free(running: &Opened) -> &[Rc<Segment>] {
        let segments = &running.files.segments;
        let start = running.fold.taken();
        let end = running
            .merges
            .first()
            .and_then(|job| {
                let first = job.members.first()?.id;
                segments.iter().position(|segment| segment.id == first)
            })
            .unwrap_or(segments.len());
        &segments[start..end.max(start)]
    }

    /// docs/spec/storage/lsm.yaml, Planned
    pub(super) fn abandon(running: &mut Opened) {
        running.merges.clear();
        running.fold.unwrite();
        Self::recall(&mut running.clear);
    }
}
