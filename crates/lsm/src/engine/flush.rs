//! docs/spec/storage/lsm.yaml, Engine

use crate::Error;
use crate::maintenance::{Maintenance, Phase};
use crate::manifest::Manifest;
use crate::segment::Segment;
use crate::version::Mem;
use std::rc::Rc;

use super::state::{Job, Life, Naming, Purpose, Target, Unnamed};
use super::{Clear, Engine, Folding, Frozen, Hide, Journaled, Options, Progress, Running};

impl Engine {
    /// docs/spec/storage/lsm.yaml, Journaled; docs/spec/storage/durability.md, Fence
    pub fn flush(&self, ordered: bool) -> Result<(), Error> {
        let mut life = self.life.borrow_mut();
        // A closed engine holds no log, and its close synced what it took.
        let Some((_, running)) = life.running()? else {
            return Ok(());
        };
        if ordered {
            running.log.owe();
        }
        running.log.sync().inspect_err(|_| self.end(&mut life))
    }

    /// Rotates the log: the live memtable freezes, and the manifest naming the next log names
    /// `segments`, `file` among them.
    ///
    /// docs/spec/storage/segments.md, Fold; docs/spec/storage/lsm.yaml, Journaled
    pub(super) fn freeze(
        &self,
        running: &mut Running,
        segments: Vec<u64>,
        file: &mut Unnamed,
    ) -> Result<(), Error> {
        let mem = running.live.clone();
        running.log.order()?;
        let frozen = running.fold.generation().unwrap_or_default();
        let manifest = &running.files.manifest;
        let generation = manifest.generation;
        let next = Manifest {
            version: manifest.version + 1,
            store: manifest.store,
            generation: generation.max(frozen) + 1,
            first: running.log.next(),
            frozen: Some((generation, manifest.first)),
            segments,
        };
        let mut log = running.log.following(next.first);
        self.name_file(&mut running.files, next, file)?;
        log.inherit(&running.log);
        log.retire(&running.files.manifest);
        running.live = Mem::default();
        running.hide = Hide::Unasked;
        running.fold = Folding::Frozen(Frozen {
            mem,
            generation,
            log: Journaled::Rotated(std::mem::replace(&mut running.log, log)),
        });
        Ok(())
    }

    /// docs/spec/storage/maintenance.md, Called
    pub(crate) fn idles(phase: Phase, running: &Running) -> bool {
        phase == Phase::Open
            && matches!(running.fold, Folding::Rest)
            && !running.live.is_empty()
            && !running.log.draining()
    }

    /// docs/spec/storage/maintenance.md, Called
    pub(crate) fn idled(&self, phase: Phase, running: &mut Running) -> Result<bool, Error> {
        if !Self::idles(phase, running) {
            return Ok(false);
        }
        let segments = running.files.manifest.segments.clone();
        self.freeze(running, segments, &mut Unnamed(Naming::Kept))?;
        self.publish(running);
        self.idled.set(self.idled.get() + 1);
        Ok(true)
    }

    /// docs/spec/storage/maintenance.md, Called
    pub(super) fn folds(&self, phase: Phase, running: &Running) -> bool {
        if phase == Phase::Open {
            Self::backlog(running) > self.options.backlog
        } else {
            !running.live.is_empty()
        }
    }

    /// docs/spec/storage/segments.md, Fold; docs/spec/storage/lsm.yaml, Planned
    pub(super) fn fold_step(
        &self,
        phase: Phase,
        running: &mut Running,
        budget: usize,
    ) -> Result<(usize, Progress), Error> {
        let clearing = self.clear_begin(phase, running);
        if matches!(running.fold, Folding::Rest) && (self.folds(phase, running) || clearing) {
            if phase == Phase::Open {
                // docs/spec/storage/maintenance.md, Fenced
                if !running.log.draining() {
                    // docs/spec/storage/maintenance.md, Bounded
                    let segments = running.files.manifest.segments.clone();
                    self.freeze(running, segments, &mut Unnamed(Naming::Kept))?;
                    self.publish(running);
                }
                return Ok((0, Progress::Unfolded));
            }
            let mut mem = std::mem::take(&mut running.live);
            mem.hold();
            running.fold = Folding::Frozen(Frozen {
                mem,
                generation: running.files.manifest.generation,
                log: Journaled::Live,
            });
            self.publish(running);
        }
        let unwritten = running.fold.unwrite();
        let mut job = match (unwritten, &running.fold) {
            (Some(job), _) => job,
            (None, Folding::Rest) => return Ok((0, Progress::Done)),
            (None, _) if self.held(phase, running) => return Ok((0, Progress::Held)),
            (None, Folding::Frozen(frozen) | Folding::Writing(frozen, _)) => {
                let own = frozen.mem.work();
                let mem = frozen.mem.clone();
                let writes = Self::levels(running) as u64 + 1;
                let free = Self::free(running);
                let taken = Self::tier(own, free, own.saturating_mul(writes));
                let members = free[..taken].to_vec();
                Box::new(self.job(&mut running.files, Purpose::Fold(mem), members)?)
            }
        };
        let (done, ranges) = self.slice_job(
            &mut job,
            &running.files.segments,
            &mut running.asked,
            budget,
        )?;
        let Some(ranges) = ranges else {
            running.fold.write(job);
            return Ok((done, Progress::Unfolded));
        };
        let Job {
            members,
            builder,
            mut file,
            mut carried,
            ..
        } = *job;
        let (segment, sealed) = self.seal(
            builder,
            (&members, &mut carried),
            &ranges,
            &mut running.asked,
        )?;
        let taken = members.len();
        drop(members);
        self.fold_publish(phase, running, (segment, &mut file), taken)?;
        Ok((done + sealed, Progress::Done))
    }

    /// docs/spec/storage/segments.md, Fold
    fn fold_publish(
        &self,
        phase: Phase,
        running: &mut Running,
        (segment, file): (Segment, &mut Unnamed),
        taken: usize,
    ) -> Result<(), Error> {
        let live = matches!(
            running.fold,
            Folding::Frozen(Frozen {
                log: Journaled::Live,
                ..
            })
        );
        let manifest = &running.files.manifest;
        let first = if live {
            running.log.next()
        } else {
            manifest.first
        };
        let segments = std::iter::once(segment.id)
            .chain(manifest.segments[taken..].iter().copied())
            .collect();
        if phase == Phase::Open && self.folds(phase, running) && !running.log.draining() {
            self.freeze(running, segments, file)?;
        } else {
            let next = Manifest {
                version: manifest.version + 1,
                store: manifest.store,
                generation: manifest.generation,
                first,
                frozen: None,
                segments,
            };
            self.name_file(&mut running.files, next, file)?;
            running.log.retire(&running.files.manifest);
            running.fold = Folding::Rest;
        }
        Self::splice(&mut running.files, 0..taken, segment);
        self.publish(running);
        if live {
            running.log.empty();
        }
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Planned; docs/spec/storage/segments.md, Tier
    pub(super) fn tier(weight: u64, older: &[Rc<Segment>], most: u64) -> usize {
        let mut total = weight;
        older
            .iter()
            .take_while(|segment| {
                let newer = total;
                total = total.saturating_add(segment.weight());
                newer.saturating_mul(2) >= segment.weight() && total <= most
            })
            .count()
    }

    /// docs/spec/storage/segments.md, Tier, Rest
    pub(super) fn planned(free: &[Rc<Segment>]) -> Option<usize> {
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

    pub(super) fn called(phase: Phase, running: &Running) -> Option<usize> {
        let free = Self::free(running);
        let segments = &running.files.segments;
        match &running.clear {
            Clear::Called(Target::Whole) if Self::clear_due(phase, running) => free
                .iter()
                .any(|segment| segment.hidden > 0)
                .then_some(free.len()),
            Clear::Called(Target::Spans(spans, _)) if Self::clear_due(phase, running) => {
                (!spans.is_empty() && !segments.is_empty()).then_some(segments.len())
            }
            _ => Self::planned(free),
        }
    }

    /// docs/spec/storage/lsm.yaml, Opened
    pub fn discard(&self) -> Result<(), Error> {
        let mut life = self.life.borrow_mut();
        let target = match &*life {
            Life::Open(running) | Life::Fenced { running, .. } => {
                (running.files.manifest.generation, running.log.next())
            }
            Life::Closed { target } => *target,
            Life::Ended => return Err(Error::Ended),
        };
        self.shut(&mut life, target);
        Self::delete(self.io.as_ref(), &self.name)
    }

    /// docs/spec/storage/close.md, Target
    pub(crate) fn close_capture(&self) -> Result<(u64, u64), Error> {
        let mut life = self.life.borrow_mut();
        let running = match &mut *life {
            Life::Open(running) => running,
            Life::Fenced { target, .. } | Life::Closed { target } => return Ok(*target),
            Life::Ended => return Err(Error::Ended),
        };
        let target = (running.files.manifest.generation, running.log.next());
        running.log.sync().inspect_err(|_| self.end(&mut life))?;
        life.fence(target);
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
