//! docs/spec/storage/lsm.yaml, Engine

use crate::Error;
use crate::maintenance::{Maintenance, Stage};
use crate::manifest::Manifest;
use crate::segment::Segment;
use crate::version::Mem;
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};

#[cfg(feature = "counters")]
use super::STEP;
use super::{Clear, Engine, Fold, Frozen, Hide, Options, Progress, State, Target, Work};

impl Engine {
    /// docs/spec/storage/lsm.yaml, Journaled; docs/spec/storage/durability.md, Fence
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

    /// docs/spec/storage/segments.md, Fold; docs/spec/storage/lsm.yaml, Journaled
    pub(super) fn freeze(
        &self,
        state: &mut State,
        segments: Vec<u64>,
    ) -> Result<Option<Frozen>, Error> {
        #[cfg(feature = "counters")]
        {
            state.logged();
            state.crossed = [0, state.crossed[0]];
        }
        let mem = state.live.clone();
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
        state.hide = Hide::Unasked;
        Ok(state.frozen.replace(Frozen {
            left: mem.work(),
            log: Some(std::mem::replace(&mut state.log, log)),
            mem,
            generation: retired.generation,
            fold: Fold::Unplanned,
        }))
    }

    /// docs/spec/storage/maintenance.md, Called
    pub(crate) fn idles(state: &State) -> bool {
        state.stage == Stage::Open
            && state.frozen.is_none()
            && !state.live.is_empty()
            && !state.log.draining()
    }

    /// docs/spec/storage/maintenance.md, Called
    pub(crate) fn idled(&self, state: &mut State) -> Result<bool, Error> {
        if !Self::idles(state) {
            return Ok(false);
        }
        let segments = state.manifest.segments.clone();
        self.freeze(state, segments)?;
        self.publish(state);
        self.idled.fetch_add(1, Ordering::Relaxed);
        Ok(true)
    }

    /// docs/spec/storage/lsm.yaml, Backlog
    pub(crate) fn backlog(state: &State) -> u64 {
        state.log.size() + state.live.slack()
    }

    /// docs/spec/storage/maintenance.md, Called
    pub(super) fn folds(&self, state: &State) -> bool {
        match state.stage {
            Stage::Open => Self::backlog(state) > self.options.backlog,
            Stage::Fenced { .. } => !state.live.is_empty(),
            Stage::Closed | Stage::Ended => false,
        }
    }

    /// docs/spec/storage/segments.md, Fold; docs/spec/storage/lsm.yaml, Planned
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
                    // docs/spec/storage/maintenance.md, Fenced
                    if state.log.draining() {
                        return Ok((0, Progress::Unfolded));
                    }
                    // docs/spec/storage/maintenance.md, Bounded
                    let segments = state.manifest.segments.clone();
                    self.freeze(&mut state, segments)?;
                    self.publish(&mut state);
                    return Ok((0, Progress::Unfolded));
                }
                let mut mem = std::mem::take(&mut state.live);
                mem.hold();
                #[cfg(feature = "counters")]
                {
                    state.crossed = [0, state.crossed[0]];
                }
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
                #[cfg(feature = "counters")]
                crate::counted::WAITED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                return Ok((0, Progress::Held));
            } else {
                Self::fold_plan(&mut state)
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
                            self.cache.delete(id);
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
                    self.cache.delete(job.builder.id());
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

    /// docs/spec/storage/segments.md, Fold
    pub(super) fn fold_plan(state: &mut State) -> Option<(Mem, Vec<Arc<Segment>>, bool, u64)> {
        let writes = Self::levels(state) as u64 + 1;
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

    /// docs/spec/storage/segments.md, Fold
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
        let published = if state.stage == Stage::Open && self.folds(state) && !state.log.draining()
        {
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
                #[cfg(feature = "counters")]
                {
                    state.crossed[1] = 0;
                }
                state.frozen.take()
            })
        };
        let retired = match published {
            Ok(retired) => retired,
            Err(error) => {
                if error != Error::Indeterminate {
                    self.io.retire(&Segment::name(&self.name, segment.id)).ok();
                    self.cache.delete(segment.id);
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

    /// docs/spec/storage/lsm.yaml, Planned; docs/spec/storage/segments.md, Tier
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

    /// docs/spec/storage/segments.md, Tier, Rest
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

    /// docs/spec/storage/close.md, Target, Steps
    #[cfg(feature = "counters")]
    pub fn close(&self) -> Result<(), Error> {
        let maintenance = self.maintenance();
        maintenance.close()?;
        while maintenance.read()?.phase != crate::maintenance::Phase::Closed {
            maintenance.step(STEP)?;
        }
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Opened
    pub fn discard(&self) -> Result<(), Error> {
        let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        let mut state = self.state()?;
        self.abandon(&mut work, &mut state);
        work.fold = None;
        state.stage = Stage::Closed;
        state.live = Mem::default();
        state.frozen = None;
        #[cfg(feature = "counters")]
        {
            state.crossed = [0; 2];
        }
        state.segments = Arc::new([]);
        state.retired = Vec::new();
        self.publish(&mut state);
        self.cache.clear();
        self.cache.closed();
        Self::delete(self.io.as_ref(), &self.name)
    }

    /// docs/spec/storage/close.md, Target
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

    /// docs/spec/storage/segments.md, Admission
    pub fn hold_close(&self) {
        self.cache.closing();
    }

    /// docs/spec/storage/segments.md, Admission
    pub fn release_close(&self) {
        self.cache.closed();
    }

    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn held_blocks(&self) -> usize {
        self.cache.held_blocks()
    }

    /// docs/spec/storage/maintenance.md, Machine
    #[must_use]
    pub fn maintenance(&self) -> Maintenance<'_> {
        Maintenance::new(self)
    }

    #[must_use]
    pub fn options(&self) -> Options {
        self.options
    }
}
