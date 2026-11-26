//! Clears, marks and the merges they wait on.

use crate::Error;
use crate::maintenance::Phase;
use crate::segment::Segment;
use crate::version::Walk;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::{Clear, Engine, STEP, State, Target, Work};

impl Engine {
    /// docs/spec/storage/segments.md, Clear: whether one is called for, and of every key.
    pub(super) fn clears(state: &State) -> Option<bool> {
        if state.clear != Clear::Idle || state.phase != Phase::Open {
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

    /// A clear of marked keys runs beside the merges under way: it reads their runs, which stay
    /// whole until it publishes in front of them, since it is sliced first. One of every key
    /// replaces the runs it merges, so it waits for them.
    pub(super) fn clear_due(state: &State) -> bool {
        let beside = match &state.clear {
            Clear::Called(Target::Spans(..)) => true,
            Clear::Called(Target::Whole) => state.merges.is_empty(),
            _ => false,
        };
        beside && state.phase == Phase::Open && state.frozen.is_none()
    }

    pub(super) fn clear_freezes(state: &State) -> bool {
        matches!(state.clear, Clear::Folding(_)) && state.frozen.is_none()
    }

    /// Answers whether the step freezes the live log for a clear.
    pub(super) fn clear_begin(&self, state: &mut State) -> bool {
        if let Some(whole) = Self::clears(state) {
            let marked = std::mem::take(&mut state.marked);
            let work = std::mem::take(&mut state.wasted).saturating_mul(Self::stored(state).mean());
            state.clear = Clear::Folding(if whole {
                Target::Whole
            } else {
                Target::Spans(marked, work)
            });
            self.clears.fetch_add(1, Ordering::Relaxed);
            self.marked.fetch_add(u64::from(!whole), Ordering::Relaxed);
        }
        let freezes = Self::clear_freezes(state);
        if freezes && let Clear::Folding(target) = std::mem::replace(&mut state.clear, Clear::Idle)
        {
            state.clear = Clear::Called(target);
        }
        freezes && !state.live.is_empty()
    }

    /// Marks the keys a scan walked dead entries in, and while a clear is under way owes it what the
    /// scan wasted (docs/spec/storage/segments.md, Clear).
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

    pub(crate) fn clearing(state: &State) -> bool {
        Self::clears(state).is_some() || Self::clear_freezes(state) || Self::clear_due(state)
    }

    /// Whether the live log holds less than a step of zeros past its last frame: the step that
    /// finds it so writes another step of them, so commits land in bytes the file already holds
    /// between one and two steps ahead. The zeros are a step's work but no commit's debt.
    pub(super) fn reserving(state: &State) -> bool {
        state.phase == Phase::Open && state.log.ahead() < STEP as u64
    }

    /// Bytes of work due by the time the log reaches its backlog: the frozen log's fold and the
    /// merges under way or called for. The fold a log past its backlog calls for is the next
    /// log's commits' to owe.
    pub(super) fn owed(state: &State) -> u64 {
        Self::folding(state) + Self::merges(state)
    }

    /// Bytes of work the logs an open replays wait on: the frozen log's fold, and while the file
    /// bound holds it back, the merges it waits on.
    pub(super) fn due(&self, state: &State) -> u64 {
        if state.frozen.is_some() && self.held(state) {
            Self::owed(state)
        } else {
            Self::folding(state)
        }
    }

    /// Bytes of the frozen log's fold left to write.
    pub(super) fn folding(state: &State) -> u64 {
        state
            .frozen
            .as_ref()
            .map_or_default(|frozen| frozen.left.max(1))
    }

    /// Bytes of the merges under way left to write, and of the merge the segments or a clear call
    /// for.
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
            Clear::Folding(Target::Whole) | Clear::Called(Target::Whole) if !due => {
                state.segments.iter().map(|segment| segment.work).sum()
            }
            Clear::Folding(Target::Spans(_, work)) | Clear::Called(Target::Spans(_, work))
                if !due =>
            {
                *work
            }
            _ => 0,
        };
        merging + planned + cleared
    }

    /// Whether the file bound holds a fold back: the segments and merge outputs reach it and a
    /// merge under way or called for would bring them back under it. The newest merges run
    /// first, so the hold ends soon: the bound grows with the store's depth.
    pub(super) fn held(&self, state: &State) -> bool {
        state.segments.len() + state.merges.len() + state.retired.len() >= self.bound(state)
            && Self::merging(state)
    }

    /// The segments and merge outputs a fold may add to: the option's bound, raised to three per
    /// level of the store (its levels, those the folds landing during its largest merge make,
    /// and the merges' outputs), so a fold never waits on a merge that grows with the store; and
    /// within what the files hold beside the manifest, both logs and a spare one, a fold's segment
    /// and the files the owner reserved.
    pub(crate) fn bound(&self, state: &State) -> usize {
        let wanted = self.options.files.max(4 * self.levels(state) + 2);
        self.io.capacity().map_or(wanted, |capacity| {
            wanted.min(capacity.saturating_sub(5 + self.options.reserved))
        })
    }

    /// The levels tiering keeps for what the segments hold, folded a backlog at a time.
    pub(super) fn levels(&self, state: &State) -> usize {
        let stored: u64 = state.segments.iter().map(|segment| segment.work).sum();
        let folds = (stored / self.options.backlog.max(1)).max(1);
        folds.ilog(3) as usize + 1
    }

    pub(crate) fn merging(state: &State) -> bool {
        !state.merges.is_empty() || Self::called(state).is_some()
    }

    /// Plans a merge of the newest run when the segments call for one, then writes up to
    /// `budget` bytes toward the merges under way, the newest run's first: small merges then
    /// finish within a step or two and keep the segments few while a large one runs. Answers
    /// the bytes of work done.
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

    /// The newest segments a merge may take: newer than every merge under way, and past those
    /// the fold under way takes in.
    pub(super) fn free(state: &State) -> &[Arc<Segment>] {
        let start = state.frozen.as_ref().map_or_default(|frozen| frozen.taken);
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

    /// Drops every merge under way: their outputs are named by no manifest, and later plans start
    /// over.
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
