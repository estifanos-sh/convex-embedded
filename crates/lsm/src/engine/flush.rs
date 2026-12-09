//! A flush, a freeze and a fold, and the engine's close.

use crate::Error;
use crate::maintenance::{Maintenance, Stage};
use crate::manifest::Manifest;
use crate::segment::Segment;
use crate::version::Mem;
use std::sync::{Arc, PoisonError};

#[cfg(feature = "counters")]
use super::STEP;
use super::{Clear, Engine, Fold, Frozen, Options, Progress, State, Target, Work};

impl Engine {
    /// Makes every commit so far durable, and with `ordered` the writes the caller ordered on
    /// other files: the log syncs then even with nothing appended since its last, since on Apple
    /// a barrier is made durable only by the next full sync of any file.
    pub fn flush(&self, ordered: bool) -> Result<(), Error> {
        let mut state = self.state()?;
        if ordered {
            state.log.owe();
        }
        let synced = state.log.sync();
        if synced.is_err() {
            self.end(&mut state);
        }
        synced
    }

    /// Freezes the log for a sliced fold: orders it, starts the next log, and publishes a manifest
    /// naming both and `segments`, so later commits land in the next log while the frozen one is
    /// folded. Answers the frozen log it displaced: a fold that just finished freezes the next in
    /// the same publish that names its segment.
    pub(super) fn freeze(
        &self,
        state: &mut State,
        segments: Vec<u64>,
    ) -> Result<Option<Frozen>, Error> {
        let mut mem = state.live.clone();
        mem.sort(state.stamp)?;
        state.log.order()?;
        let frozen = state
            .frozen
            .as_ref()
            .map_or_default(|frozen| frozen.generation);
        let next = Manifest {
            version: state.manifest.version + 1,
            store: state.manifest.store,
            generation: state.manifest.generation.max(frozen) + 1,
            first: state.log.next(),
            frozen: Some((state.manifest.generation, state.manifest.first)),
            segments,
        };
        state.slots.publish(&next, &self.cipher)?;
        let mut log = state.log.following(next.first);
        log.inherit(&state.log);
        let retired = std::mem::replace(&mut state.manifest, next);
        log.retire(&state.manifest);
        state.live = Mem::default();
        Ok(state.frozen.replace(Frozen {
            left: mem.work(),
            log: Some(std::mem::replace(&mut state.log, log)),
            mem,
            generation: retired.generation,
            fold: Fold::Unplanned,
        }))
    }

    /// Whether the live log calls for a fold: it is past its backlog, or the engine is closing
    /// and it holds anything.
    pub(super) fn folds(&self, state: &State) -> bool {
        match state.stage {
            Stage::Open => state.log.size() > self.options.backlog,
            Stage::Fenced { .. } => !state.live.is_empty(),
            Stage::Closed | Stage::Ended => false,
        }
    }

    /// Writes up to about `budget` bytes of the frozen log's fold, or freezes the live log when
    /// it calls for one, starting a fold when none is under way; once the segment is whole,
    /// publishes it in the place of the frozen log and the segments it took in, and deletes that
    /// log. Answers the work done and where the fold stands. A failed fold deletes its segment and
    /// starts over at the next step.
    #[expect(
        clippy::unused_result_ok,
        reason = "a file left behind is one no manifest names, which the next open's collection \
            deletes"
    )]
    pub(super) fn fold_step(
        &self,
        work: &mut Work,
        budget: usize,
    ) -> Result<(usize, Progress), Error> {
        let planned = {
            let mut state = self.state()?;
            let clearing = self.clear_begin(&mut state);
            if state.frozen.is_none() && (self.folds(&state) || clearing) {
                if state.stage == Stage::Open {
                    // A freeze's syncs are a step's worth of work: the fold starts at the next.
                    let segments = state.manifest.segments.clone();
                    self.freeze(&mut state, segments)?;
                    self.publish(&mut state);
                    return Ok((0, Progress::Unfolded));
                }
                let mut mem = state.live.clone();
                mem.sort(state.stamp)?;
                state.live = Mem::default();
                state.frozen = Some(Frozen {
                    left: mem.work(),
                    log: None,
                    mem,
                    generation: state.manifest.generation,
                    fold: Fold::Unplanned,
                });
                self.publish(&mut state);
            }
            let Some(frozen) = state.frozen.as_ref() else {
                return Ok((0, Progress::Done));
            };
            if frozen.fold != Fold::Unplanned {
                None
            } else if self.held(&state) {
                return Ok((0, Progress::Held));
            } else {
                self.fold_plan(&mut state)
            }
        };
        let sliced = match planned {
            Some((mem, members, oldest, id)) => self
                .job(Some(mem), members, oldest, id)
                .map(|job| work.fold = Some(job)),
            None => Ok(()),
        }
        .and_then(|()| match work.fold.as_mut() {
            Some(job) => self.slice_job(job, budget),
            None => Ok((0, false)),
        })
        .and_then(|(done, whole)| match work.fold.take_if(|_| whole) {
            Some(job) => {
                let id = job.builder.id();
                self.seal(job)
                    .map(|(sealed, segment, _)| (done + sealed, Some(segment)))
                    .inspect_err(|error| {
                        if *error != Error::Indeterminate {
                            self.io.retire(&Segment::name(&self.name, id)).ok();
                        }
                    })
            }
            None => Ok((done, None)),
        });
        let mut state = self.state()?;
        let failed = match sliced {
            Ok((done, None)) => {
                if let (Some(frozen), Some(job)) = (state.frozen.as_mut(), &work.fold) {
                    frozen.left = job.left();
                }
                return Ok((done, Progress::Unfolded));
            }
            Ok((done, Some(segment))) => match self.fold_publish(&mut state, segment) {
                Ok(retired) => {
                    if retired.is_some_and(|frozen| frozen.log.is_none()) && state.frozen.is_none()
                    {
                        state.log.empty();
                    }
                    return Ok((done, Progress::Done));
                }
                Err(error) => error,
            },
            Err(error) => {
                if let Some(job) = work.fold.take()
                    && error != Error::Indeterminate
                {
                    self.io
                        .retire(&Segment::name(&self.name, job.builder.id()))
                        .ok();
                }
                error
            }
        };
        if let Some(frozen) = state.frozen.as_mut() {
            frozen.fold = Fold::Unplanned;
            frozen.left = frozen.mem.work();
        }
        Err(failed)
    }

    /// Plans the frozen log's fold: it takes in the newest free segments the tier rule merges it
    /// with, so no segment is written only to be merged at once, while its work stays within what
    /// the store writes of each byte anyway, once by its fold and once a level: the commits
    /// filling the next log owe no more a byte than that, and a deeper run, which the logs an open
    /// replays need not wait on, follows as a merge. Answers its memtable, the segments it takes
    /// in, whether they reach the oldest, and its segment's id.
    pub(super) fn fold_plan(
        &self,
        state: &mut State,
    ) -> Option<(Mem, Vec<Arc<Segment>>, bool, u64)> {
        let writes = self.levels(state) as u64 + 1;
        let free = Self::free(state);
        let frozen = state.frozen.as_ref()?;
        let own = frozen.mem.work();
        let taken = Self::tier(own, free, own.saturating_mul(writes));
        let members = free[..taken].to_vec();
        let mem = frozen.mem.clone();
        let oldest = taken > 0 && taken == state.segments.len() && state.merges.is_empty();
        let id = state.next;
        state.next += 1;
        if let Some(frozen) = state.frozen.as_mut() {
            frozen.fold = Fold::Planned { taken };
            frozen.left = own + members.iter().map(|segment| segment.work).sum::<u64>();
        }
        Some((mem, members, oldest, id))
    }

    /// Publishes a whole fold's segment in the place of the frozen log and the segments it took
    /// in, and answers that log, which the caller deletes. A live log that already calls for a
    /// fold is frozen in the same publish, saving its sync.
    #[expect(
        clippy::unused_result_ok,
        reason = "a file left behind is one no manifest names, which the next open's collection \
            deletes"
    )]
    pub(super) fn fold_publish(
        &self,
        state: &mut State,
        segment: Segment,
    ) -> Result<Option<Frozen>, Error> {
        let taken = state.frozen.as_ref().map_or_default(Frozen::taken);
        let first = if state
            .frozen
            .as_ref()
            .is_some_and(|frozen| frozen.log.is_none())
        {
            state.log.next()
        } else {
            state.manifest.first
        };
        let segments = std::iter::once(segment.id)
            .chain(state.manifest.segments[taken..].iter().copied())
            .collect();
        let published = if state.stage == Stage::Open && self.folds(state) {
            self.freeze(state, segments)
        } else {
            let next = Manifest {
                version: state.manifest.version + 1,
                store: state.manifest.store,
                generation: state.manifest.generation,
                first,
                frozen: None,
                segments,
            };
            state.slots.publish(&next, &self.cipher).map(|()| {
                state.manifest = next;
                state.log.retire(&state.manifest);
                state.frozen.take()
            })
        };
        let retired = match published {
            Ok(retired) => retired,
            Err(error) => {
                if error != Error::Indeterminate {
                    self.io.retire(&Segment::name(&self.name, segment.id)).ok();
                }
                return Err(error);
            }
        };
        let mut segments = state.segments.to_vec();
        state
            .retired
            .extend(segments.splice(..taken, std::iter::once(Arc::new(segment))));
        state.segments = segments.into();
        self.publish(state);
        Ok(retired)
    }

    /// How many of the `older` segments, newest first, a run whose newest weight is `weight`
    /// takes in: each joins while the run before it reaches half its weight and the run stays
    /// within `most`. A run must only reach half: one that had to reach the whole would never
    /// merge a fold slightly smaller than the one before, and a store of shrinking folds would
    /// keep one segment per fold.
    pub(super) fn tier(weight: u64, older: &[Arc<Segment>], most: u64) -> usize {
        let mut total = weight;
        older
            .iter()
            .take_while(|segment| {
                let joins = total.saturating_mul(2) >= segment.weight()
                    && total.saturating_add(segment.weight()) <= most;
                if joins {
                    total += segment.weight();
                }
                joins
            })
            .count()
    }

    /// The end of the newest run of `free` to merge, when it holds two segments at least: through
    /// the oldest segment all newer ones together reach half the weight of. A merge of it leaves
    /// every segment weighing more than twice all newer ones together, so a store keeps at most
    /// log3(bytes / fold) + 1 segments whatever the sizes of its folds, and rewrites each byte
    /// about as often. A segment's weight counts what its deletions hide, so the bytes newer
    /// segments hide stay under half the oldest's, and a store at rest holds at most twice the
    /// work of its live entries.
    pub(super) fn planned(free: &[Arc<Segment>]) -> Option<usize> {
        let mut newer: u64 = 0;
        let mut end = None;
        for (at, segment) in free.iter().enumerate() {
            if at > 0 && newer.saturating_mul(2) >= segment.weight() {
                end = Some(at + 1);
            }
            newer = newer.saturating_add(segment.weight());
        }
        end
    }

    pub(super) fn called(state: &State) -> Option<usize> {
        let free = Self::free(state);
        match &state.clear {
            Clear::Called(Target::Whole) if Self::clear_due(state) => free
                .iter()
                .any(|segment| segment.hidden > 0)
                .then_some(free.len()),
            Clear::Called(Target::Spans(spans, _)) if Self::clear_due(state) => {
                (!spans.is_empty() && !state.segments.is_empty()).then_some(state.segments.len())
            }
            _ => Self::planned(free),
        }
    }

    /// Captures the log's end as the close target, makes every commit to it durable, and
    /// folds the log to it and finishes the merges under way in bounded steps; the engine takes
    /// no commit after, and once closed lets go of its segments and cache and answers no read.
    /// A close of a closed engine does nothing.
    #[cfg(feature = "counters")]
    pub fn close(&self) -> Result<(), Error> {
        let maintenance = self.maintenance();
        maintenance.close()?;
        while maintenance.read()?.phase != crate::maintenance::Phase::Closed {
            maintenance.step(STEP)?;
        }
        Ok(())
    }

    /// Ends the engine without making anything durable, for a store that keeps nothing past its
    /// close: lets go of its memtables, segments and cache, and deletes its files, so a store in
    /// memory frees what it held. Later calls answer as after a close.
    pub fn discard(&self) -> Result<(), Error> {
        let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        let mut state = self.state()?;
        self.abandon(&mut work, &mut state);
        work.fold = None;
        state.stage = Stage::Closed;
        state.live = Mem::default();
        state.frozen = None;
        state.segments = Arc::new([]);
        state.retired = Vec::new();
        self.publish(&mut state);
        self.cache.clear();
        Self::delete(self.io.as_ref(), &self.name)
    }

    /// Captures the close target and syncs the log to it: answers the target, or the one an
    /// earlier close captured.
    pub(crate) fn close_capture(&self, state: &mut State) -> Result<(u64, u64), Error> {
        if let Stage::Fenced { target } = state.stage {
            return Ok(target);
        }
        let target = (state.manifest.generation, state.log.next());
        let synced = state.log.sync();
        if synced.is_err() {
            self.end(state);
        }
        synced?;
        if state.stage == Stage::Open {
            state.stage = Stage::Fenced { target };
        }
        Ok(target)
    }

    /// The engine's maintenance state machine.
    #[must_use]
    pub fn maintenance(&self) -> Maintenance<'_> {
        Maintenance::new(self)
    }

    #[must_use]
    pub fn options(&self) -> Options {
        self.options
    }
}
