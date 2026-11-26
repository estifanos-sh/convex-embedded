//! A flush, a freeze and a fold, and the engine's close.

use crate::log::Log;
use crate::maintenance::{Maintenance, Phase};
use crate::manifest::Manifest;
use crate::segment::Segment;
use crate::version::Mem;
use crate::{Error, Io};
use std::sync::{Arc, PoisonError};

#[cfg(feature = "bench")]
use super::STEP;
use super::{Clear, Engine, Frozen, Options, Progress, State, Target, Work};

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

    /// A fresh, empty log file. It needs no sync before a manifest names it: whatever a crash
    /// leaves in it (nothing, its header, or what its slot held before) holds no frame carrying
    /// the log's first sequence, since every frame of a retired log precedes it, so an open finds
    /// the log empty and cuts the rest; the fence that first syncs a frame of it syncs the file.
    pub(super) fn fresh(io: &dyn Io, name: &str) -> Result<(), Error> {
        io.open(name)?.truncate(0)
    }

    /// Freezes the log for a sliced fold: syncs it, starts the next log, and publishes a manifest
    /// naming both and `segments`, so later commits land in the next log while the frozen one is
    /// folded. Answers the frozen log it displaced: a fold that just finished freezes the next in
    /// the same publish that names its segment, and the next log is the spare or else the folded
    /// log itself (docs/spec/storage/maintenance.md, Recycle), whose answer then holds no log.
    #[expect(
        clippy::unused_result_ok,
        reason = "a file left behind is one no manifest names, which the next open's collection \
            deletes"
    )]
    pub(super) fn freeze(
        &self,
        state: &mut State,
        segments: Vec<u64>,
    ) -> Result<Option<Frozen>, Error> {
        let io = self.io.as_ref();
        state.log.order()?;
        let lent = state.spare.is_none();
        let spare = state.spare.take().or_else(|| {
            let frozen = state.frozen.as_mut()?;
            frozen.log.take().map(|log| (frozen.generation, log))
        });
        let generation = spare.as_ref().map_or_else(
            || {
                let frozen = state
                    .frozen
                    .as_ref()
                    .map_or_default(|frozen| frozen.generation);
                state.manifest.generation.max(frozen) + 1
            },
            |(generation, _)| *generation,
        );
        let name = Log::name(&self.name, generation);
        let next = Manifest {
            version: state.manifest.version + 1,
            store: state.manifest.store,
            generation,
            first: state.log.next(),
            frozen: Some((state.manifest.generation, state.manifest.first)),
            segments,
        };
        let published = match &spare {
            Some(_) => state.slots.publish(&next, &self.cipher),
            None if state.log.journal() => state.slots.publish(&next, &self.cipher),
            None => Self::fresh(io, &name).and_then(|()| state.slots.publish(&next, &self.cipher)),
        };
        if let Err(error) = published {
            match spare {
                Some((_, log)) if lent => {
                    if let Some(frozen) = state.frozen.as_mut() {
                        frozen.log = Some(log);
                    }
                }
                Some(spare) => state.spare = Some(spare),
                // A published manifest would name an empty log a reopen recreates, so the file
                // is freed unless the publish left the store unknown. The next freeze names this
                // log again, so its delete is durable: a crash never leaves two files of one name.
                None if error != Error::Indeterminate => {
                    io.delete(&name).ok();
                }
                None => {}
            }
            return Err(error);
        }
        let mut log = match spare {
            Some((_, log)) => log.recycle(next.first),
            None => state.log.following(io, &name, next.first)?,
        };
        log.inherit(&state.log);
        let retired = std::mem::replace(&mut state.manifest, next);
        log.retire(&state.manifest);
        let mem = std::mem::take(&mut state.live);
        Ok(state.frozen.replace(Frozen {
            left: mem.memtable.work(),
            log: Some(std::mem::replace(&mut state.log, log)),
            mem,
            generation: retired.generation,
            taken: 0,
        }))
    }

    /// Whether the live log calls for a fold: it is past its backlog, or the engine is closing
    /// and it holds anything.
    pub(super) fn folds(&self, state: &State) -> bool {
        match state.phase {
            Phase::Open => state.log.size() > self.options.backlog,
            Phase::Closing { .. } => !state.live.is_empty(),
            Phase::Closed => false,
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
                if state.phase == Phase::Open {
                    // A freeze's syncs are a step's worth of work: the fold starts at the next.
                    let segments = state.manifest.segments.clone();
                    self.freeze(&mut state, segments)?;
                    self.publish(&mut state);
                    return Ok((0, Progress::Pending));
                }
                let mem = std::mem::take(&mut state.live);
                state.frozen = Some(Frozen {
                    left: mem.memtable.work(),
                    log: None,
                    mem,
                    generation: state.manifest.generation,
                    taken: 0,
                });
                self.publish(&mut state);
            }
            if state.frozen.is_none() {
                return Ok((0, Progress::Done));
            }
            if work.fold.is_some() {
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
        });
        let mut state = self.state()?;
        let failed = match sliced {
            Ok((done, false)) => {
                if let (Some(frozen), Some(job)) = (state.frozen.as_mut(), &work.fold) {
                    frozen.left = job.left();
                }
                return Ok((done, Progress::Pending));
            }
            Ok((done, true)) => match work.fold.take() {
                Some(job) => {
                    let id = job.builder.id();
                    match job.builder.finish(&self.cache) {
                        Ok(segment) => match self.fold_publish(&mut state, segment) {
                            Ok(retired) => {
                                let spare = match retired {
                                    Some(Frozen {
                                        log: Some(log),
                                        generation,
                                        ..
                                    }) => state.spare.replace((generation, log)),
                                    Some(_) if state.frozen.is_none() => {
                                        state.log.empty();
                                        state.spare.take()
                                    }
                                    _ => None,
                                };
                                drop(state);
                                if let Some((generation, _)) = spare {
                                    self.io.retire(&Log::name(&self.name, generation))?;
                                }
                                return Ok((done, Progress::Done));
                            }
                            Err(error) => error,
                        },
                        Err(error) => {
                            self.io.retire(&Segment::name(&self.name, id)).ok();
                            error
                        }
                    }
                }
                None => return Ok((done, Progress::Done)),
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
            frozen.taken = 0;
            frozen.left = frozen.mem.memtable.work();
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
        let own = frozen.mem.memtable.work();
        let taken = Self::tier(own, free, own.saturating_mul(writes));
        let members = free[..taken].to_vec();
        let mem = frozen.mem.clone();
        let oldest = taken > 0 && taken == state.segments.len() && state.merges.is_empty();
        let id = state.next;
        state.next += 1;
        if let Some(frozen) = state.frozen.as_mut() {
            frozen.taken = taken;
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
        let taken = state.frozen.as_ref().map_or_default(|frozen| frozen.taken);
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
        let published = if state.phase == Phase::Open && self.folds(state) {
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
    #[cfg(feature = "bench")]
    pub fn close(&self) -> Result<(), Error> {
        let maintenance = self.maintenance();
        maintenance.close()?;
        while maintenance.read()?.phase != Phase::Closed {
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
        state.phase = Phase::Closed;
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
        if let Phase::Closing { target } = state.phase {
            return Ok(target);
        }
        let target = (state.manifest.generation, state.log.next());
        let synced = state.log.sync();
        if synced.is_err() {
            self.end(state);
        }
        synced?;
        if state.phase == Phase::Open {
            state.phase = Phase::Closing { target };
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
