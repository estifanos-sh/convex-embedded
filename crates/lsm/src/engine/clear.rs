//! docs/spec/storage/segments.md, Clear

use crate::Error;
use crate::maintenance::Stage;
use crate::segment::Segment;
use crate::version::Walk;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::{Clear, Engine, Frozen, STEP, State, Target, Work};

impl Engine {
    /// docs/spec/storage/segments.md, Clear
    pub(super) fn clears(state: &State) -> Option<bool> {
        if state.clear != Clear::Idle || state.stage != Stage::Open {
            return None;
        }
        let stored = Self::stored(state);
        let dead = stored
            .hidden
            .saturating_add(stored.deleted.saturating_mul(stored.mean()));
        if dead >= STEP as u64 && dead.saturating_mul(2) >= stored.work {
            return Some(true);
        }
        (state.wasted.saturating_mul(stored.mean()) >= STEP as u64).then_some(false)
    }

    /// docs/spec/storage/segments.md, Clear
    pub(super) fn clear_due(state: &State) -> bool {
        let beside = match &state.clear {
            Clear::Called(Target::Spans(..)) => true,
            Clear::Called(Target::Whole) => state.merges.is_empty(),
            _ => false,
        };
        beside && state.stage == Stage::Open && state.frozen.is_none()
    }

    pub(super) fn clear_freezes(state: &State) -> bool {
        matches!(state.clear, Clear::Frozen(_)) && state.frozen.is_none()
    }

    /// docs/spec/storage/segments.md, Clear
    pub(super) fn clear_begin(&self, state: &mut State) -> bool {
        // docs/spec/storage/maintenance.md, Fenced
        if state.stage == Stage::Open && state.log.draining() {
            return false;
        }
        if let Some(whole) = Self::clears(state) {
            let marked = std::mem::take(&mut state.marked);
            let work = std::mem::take(&mut state.wasted).saturating_mul(Self::stored(state).mean());
            state.clear = Clear::Frozen(if whole {
                Target::Whole
            } else {
                Target::Spans(marked, work)
            });
            self.clears.fetch_add(1, Ordering::Relaxed);
            self.marked.fetch_add(u64::from(!whole), Ordering::Relaxed);
        }
        let freezes = Self::clear_freezes(state);
        if freezes && let Clear::Frozen(target) = std::mem::replace(&mut state.clear, Clear::Idle) {
            state.clear = Clear::Called(target);
        }
        freezes && !state.live.is_empty()
    }

    /// docs/spec/storage/segments.md, Clear
    pub(super) fn mark(&self, walk: Walk) -> Result<(), Error> {
        let wasted = walk.wasted;
        if let Some((lower, upper)) = walk.span() {
            let mut state = self.state()?;
            state.marked.insert(lower, upper);
            state.wasted = state.wasted.max(wasted);
            if state.clear != Clear::Idle {
                let owed = Self::owed(&state);
                let paid = wasted.saturating_mul(Self::stored(&state).mean());
                state.debt = state.debt.saturating_add(paid).min(owed);
            }
        }
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Buried
    pub(super) fn paint(&self, stamp: u64, lower: &[u8], upper: &[u8]) -> Result<(), Error> {
        let mut state = self.state()?;
        if state.stage != Stage::Open
            || state.stamp != stamp
            || state.live.ranges.buries(lower, upper, stamp)
        {
            return Ok(());
        }
        state.live.delete_range(lower, upper, stamp);
        self.publish(&mut state);
        Ok(())
    }

    pub(crate) fn clearing(state: &State) -> bool {
        Self::clears(state).is_some() || Self::clear_freezes(state) || Self::clear_due(state)
    }

    /// docs/spec/storage/maintenance.md, Debt
    pub(super) fn owed(state: &State) -> u64 {
        Self::folding(state) + Self::merges(state)
    }

    /// docs/spec/storage/maintenance.md, Backpressure
    pub(super) fn due(&self, state: &State) -> u64 {
        if state.frozen.is_some() && self.held(state) {
            Self::owed(state)
        } else {
            Self::folding(state)
        }
    }

    /// docs/spec/storage/maintenance.md, Owed
    pub(super) fn folding(state: &State) -> u64 {
        state
            .frozen
            .as_ref()
            .map_or_default(|frozen| frozen.left.max(1))
    }

    /// docs/spec/storage/maintenance.md, Owed
    pub(super) fn merges(state: &State) -> u64 {
        let merging = state.merges.iter().map(|run| run.left.max(1)).sum::<u64>();
        let free = Self::free(state);
        let due = Self::clear_due(state);
        let planned = match &state.clear {
            Clear::Called(Target::Spans(_, work)) if due => *work,
            _ => Self::called(state)
                .map_or_default(|end| free[..end].iter().map(|segment| segment.work).sum()),
        };
        let cleared = match &state.clear {
            Clear::Frozen(Target::Whole) | Clear::Called(Target::Whole) if !due => {
                state.segments.iter().map(|segment| segment.work).sum()
            }
            Clear::Frozen(Target::Spans(_, work)) | Clear::Called(Target::Spans(_, work))
                if !due =>
            {
                *work
            }
            _ => 0,
        };
        merging + planned + cleared
    }

    /// docs/spec/storage/lsm.yaml, Bounded
    pub(super) fn held(&self, state: &State) -> bool {
        state.segments.len() + state.merges.len() + state.retired.len() >= self.bound(state)
            && Self::merging(state)
    }

    /// docs/spec/storage/lsm.yaml, Bounded
    pub(crate) fn bound(&self, state: &State) -> usize {
        let wanted = self.options.files.max(4 * Self::levels(state) + 2);
        self.io.capacity().map_or(wanted, |capacity| {
            wanted.min(capacity.saturating_sub(2 + self.options.reserved))
        })
    }

    /// docs/spec/storage/lsm.yaml, Bounded; docs/spec/storage/segments.md, Tier
    pub(super) fn levels(state: &State) -> usize {
        let mut newer: u64 = 0;
        let mut levels = 0;
        for segment in state.segments.iter() {
            levels += usize::from(segment.weight() > newer.saturating_mul(2));
            newer = newer.saturating_add(segment.weight());
        }
        levels.max(1)
    }

    pub(crate) fn merging(state: &State) -> bool {
        !state.merges.is_empty() || Self::called(state).is_some()
    }

    /// docs/spec/storage/lsm.yaml, Planned
    pub(super) fn advance(&self, work: &mut Work, budget: usize) -> Result<usize, Error> {
        self.plan(work)?;
        let mut left = budget;
        while left > 0 && !work.jobs.is_empty() {
            let (written, done) = self.slice(work, left)?;
            left = left.saturating_sub(written.max(1));
            if done {
                self.plan(work)?;
            } else {
                break;
            }
        }
        Ok(budget - left)
    }

    /// docs/spec/storage/lsm.yaml, Planned
    pub(super) fn free(state: &State) -> &[Arc<Segment>] {
        let start = state.frozen.as_ref().map_or_default(Frozen::taken);
        let end = state
            .merges
            .first()
            .and_then(|run| {
                state
                    .segments
                    .iter()
                    .position(|segment| segment.id == run.first)
            })
            .unwrap_or(state.segments.len());
        &state.segments[start..end.max(start)]
    }

    /// docs/spec/storage/lsm.yaml, Planned
    #[expect(
        clippy::unused_result_ok,
        reason = "a file left behind is one no manifest names, which the next open's collection \
            deletes"
    )]
    pub(super) fn abandon(&self, work: &mut Work, state: &mut State) {
        state.merges.clear();
        Self::recall(state);
        for job in work.jobs.drain(..) {
            self.io
                .retire(&Segment::name(&self.name, job.builder.id()))
                .ok();
            self.cache.delete(job.builder.id());
        }
    }
}
