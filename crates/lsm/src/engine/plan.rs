//! docs/spec/storage/lsm.yaml, Planned

use crate::Error;
use crate::maintenance::Phase;
use crate::merge::{Member, Merge};
use crate::range::Ranges;
use crate::segment::{Builder, Lane, Near, Segment};
use crate::version::{Buffers, Mem};
use std::ops::{Bound, ControlFlow};
use std::rc::Rc;

use super::state::{Asked, Carried, Files, Job, Purpose, Resume, Target, Unnamed};
use super::{Admit, Clear, Engine, Running, Wrote};

/// One step's pass over a job: what it may still write, and where it writes.
struct Slice<'a> {
    budget: usize,
    written: usize,
    last: Vec<u8>,
    members: &'a [Rc<Segment>],
    older: &'a [Rc<Segment>],
    builder: &'a mut Builder,
    carried: &'a mut Carried,
    read: &'a mut u64,
}

type Bounds<'a> = (Bound<&'a [u8]>, Bound<&'a [u8]>);

impl Engine {
    pub(super) fn plan(&self, phase: Phase, running: &mut Running) -> Result<(), Error> {
        if phase != Phase::Open && !self.held(phase, running) {
            return Ok(());
        }
        let due = Self::clear_due(phase, running);
        let Some(end) = Self::called(phase, running) else {
            if due {
                running.clear = Clear::Idle;
            }
            return Ok(());
        };
        let (purpose, members) = match &running.clear {
            Clear::Called(Target::Spans(spans, _)) if due => (
                Purpose::Spans(spans.clone()),
                running.files.segments.to_vec(),
            ),
            _ => (Purpose::Merge, Self::free(running)[..end].to_vec()),
        };
        let mut job = self.job(&mut running.files, purpose, members)?;
        // docs/spec/storage/maintenance.md, Locks
        if due && let Clear::Called(target) = std::mem::replace(&mut running.clear, Clear::Idle) {
            if let Target::Spans(_, work) = &target {
                job.total = *work;
            }
            self.planned.set(self.planned.get() + 1);
            self.beside
                .set(self.beside.get() + u64::from(!running.merges.is_empty()));
            running.clear = Clear::Merging(job.builder.id(), target);
        }
        running.merges.insert(0, job);
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Planned
    pub(super) fn recall(clear: &mut Clear) {
        *clear = match std::mem::replace(clear, Clear::Idle) {
            Clear::Merging(_, target) => Clear::Called(target),
            held => held,
        };
    }

    /// docs/spec/storage/lsm.yaml, Planned
    pub(super) fn job(
        &self,
        files: &mut Files,
        purpose: Purpose,
        members: Vec<Rc<Segment>>,
    ) -> Result<Job, Error> {
        let id = files.next;
        files.next += 1;
        let mem = match &purpose {
            Purpose::Fold(mem) => Some(mem),
            Purpose::Merge | Purpose::Spans(_) => None,
        };
        let mut ranges = Ranges::default();
        if !Self::older(&files.segments, &members)?.is_empty() {
            if let Some(mem) = mem {
                mem.ranges.fill(&mut ranges);
            }
            for segment in &members {
                ranges.extend(segment.ranges());
            }
        }
        let total =
            mem.map_or_default(Mem::work) + members.iter().map(|segment| segment.work).sum::<u64>();
        let sources = members.len() + usize::from(mem.is_some());
        let file = self.unnamed(id);
        let scratch = std::mem::take(&mut *self.built.borrow_mut());
        let builder = Builder::open(
            self.io.as_ref(),
            &self.name,
            id,
            self.options.filtered,
            (&self.cipher, &self.cache),
            scratch,
            total,
        )?;
        let readers = members.iter().map(|_| Lane::new(sources)).collect();
        Ok(Job {
            purpose,
            members,
            readers,
            ranges,
            builder,
            file,
            resume: Resume::Start,
            total,
            read: 0,
            carried: Carried::new(),
        })
    }

    /// One slice of the newest merge: true once it is published.
    ///
    /// docs/spec/storage/lsm.yaml, Planned
    pub(super) fn slice(
        &self,
        running: &mut Running,
        budget: usize,
    ) -> Result<(usize, bool), Error> {
        let mut job = running.merges.remove(0);
        let (written, ranges) = self.slice_job(
            &mut job,
            &running.files.segments,
            &mut running.asked,
            budget,
        )?;
        let Some(ranges) = ranges else {
            running.merges.insert(0, job);
            return Ok((written, false));
        };
        let id = job.builder.id();
        let Job {
            purpose,
            members,
            builder,
            mut file,
            mut carried,
            ..
        } = job;
        let (segment, sealed) = self.seal(
            builder,
            (&members, &mut carried),
            &ranges,
            &mut running.asked,
        )?;
        self.splice_run(running, &purpose, members, (segment, &mut file))?;
        if matches!(running.clear, Clear::Merging(merging, _) if merging == id) {
            running.clear = Clear::Idle;
            self.published.set(self.published.get() + 1);
        }
        self.publish(running);
        Ok((written + sealed, true))
    }

    /// Names a merge's output in its run's place, or a clear's in front of its run.
    ///
    /// docs/spec/storage/lsm.yaml, Planned; docs/spec/storage/durability.md, Order;
    /// docs/spec/storage/maintenance.md, Ordered; docs/spec/storage/segments.md, Clear
    fn splice_run(
        &self,
        running: &mut Running,
        purpose: &Purpose,
        members: Vec<Rc<Segment>>,
        (segment, file): (Segment, &mut Unnamed),
    ) -> Result<(), Error> {
        let (what, replaced) = match purpose {
            Purpose::Spans(_) => ("clear", 0),
            Purpose::Fold(_) | Purpose::Merge => ("merge", members.len()),
        };
        let first = members[0].id;
        drop(members);
        let mut ids = running.files.manifest.segments.clone();
        let at = ids
            .iter()
            .position(|id| *id == first)
            .ok_or_else(|| Error::corrupt(what, "its run left the manifest"))?;
        ids.splice(at..at + replaced, std::iter::once(segment.id));
        let next = running.files.manifest.segmented(ids);
        self.name_file(&mut running.files, next, file)?;
        Self::splice(&mut running.files, at..at + replaced, segment);
        Ok(())
    }

    /// Writes what `budget` allows of `job` over `segments`: the range deletions to seal it with
    /// once every entry is written and this step may seal.
    ///
    /// docs/spec/storage/lsm.yaml, Planned; docs/spec/storage/segments.md, Weight
    pub(super) fn slice_job(
        &self,
        job: &mut Job,
        segments: &[Rc<Segment>],
        asked: &mut Asked,
        budget: usize,
    ) -> Result<(usize, Option<Ranges>), Error> {
        let after = match std::mem::replace(&mut job.resume, Resume::Start) {
            Resume::Start => None,
            Resume::After(key) => Some(key),
            Resume::Drained(kept) => return Ok((0, Some(kept))),
        };
        let Job {
            purpose,
            members,
            ranges,
            readers,
            builder,
            read,
            carried,
            resume,
            ..
        } = job;
        let older = Self::older(segments, members)?;
        let flushed = builder.flushed_to();
        let mut slice = Slice {
            budget,
            written: 0,
            last: Vec::new(),
            members,
            older,
            builder,
            carried,
            read,
        };
        let (exhausted, cleared, shadowed) = {
            let from = after.as_deref();
            let lower = from.map_or(Bound::Unbounded, Bound::Excluded);
            let mut whole = std::iter::once((lower, Bound::Unbounded));
            let mut spanned;
            let (mem, cleared, shadowed, bounds): (
                _,
                &Ranges,
                _,
                &mut dyn Iterator<Item = Bounds>,
            ) = match purpose {
                Purpose::Fold(mem) => (Some(&*mem), ranges, older, &mut whole),
                Purpose::Merge => (None, ranges, older, &mut whole),
                Purpose::Spans(spans) => {
                    spanned = Self::spanned(spans, from);
                    (None, spans, &members[..], &mut spanned)
                }
            };
            let mut exhausted = true;
            while exhausted && let Some(bounds) = bounds.next() {
                exhausted = self.pass(mem, readers, bounds, &mut slice)?;
            }
            (exhausted, cleared, shadowed)
        };
        let Slice {
            written,
            last,
            builder,
            ..
        } = slice;
        let kept = if exhausted {
            Some(self.kept(cleared, shadowed, builder)?)
        } else {
            None
        };
        let last = if written > 0 { Some(last) } else { after };
        *resume = last.map_or(Resume::Start, Resume::After);
        if builder.flushed_to() == flushed && asked.wrote == Wrote::Failed {
            builder.spill()?;
        }
        let spilled = builder.flushed_to() - flushed;
        let over = kept.is_some() && spilled + builder.sealing() > budget as u64;
        let wrote = spilled > 0 || over && builder.unbuffer()?;
        if wrote {
            asked.wrote = Wrote::Landed;
        }
        match kept {
            Some(kept) if over && wrote => {
                *resume = Resume::Drained(kept);
                Ok((written, None))
            }
            kept => Ok((written, kept)),
        }
    }

    /// The bounds of `spans` past the key `from`.
    fn spanned<'a>(spans: &'a Ranges, from: Option<&'a [u8]>) -> impl Iterator<Item = Bounds<'a>> {
        spans.iter().filter_map(move |(lower, upper)| {
            let lower = match from {
                Some(after) if after >= upper => return None,
                Some(after) if after >= lower => Bound::Excluded(after),
                _ => Bound::Included(lower),
            };
            Some((lower, Bound::Excluded(upper)))
        })
    }

    /// The ranges of `cleared` that hide something in `shadowed`, their hidden bytes weighed.
    ///
    /// docs/spec/storage/segments.md, Weight
    fn kept(
        &self,
        cleared: &Ranges,
        shadowed: &[Rc<Segment>],
        builder: &mut Builder,
    ) -> Result<Ranges, Error> {
        let mut held: Vec<Near> = shadowed.iter().map(|_| Near::default()).collect();
        let mut kept = Ranges::default();
        for (lower, upper) in cleared.iter() {
            let mut hidden = 0;
            for (segment, block) in shadowed.iter().zip(held.iter_mut()) {
                hidden += segment.spanned(lower, upper, block)?;
            }
            if hidden > 0 {
                builder.hide(hidden);
                kept.insert(lower.into(), upper.into());
            }
        }
        self.deletions
            .set(self.deletions.get() + kept.iter().count() as u64);
        Ok(kept)
    }

    /// docs/spec/storage/lsm.yaml, Planned
    pub(super) fn seal(
        &self,
        builder: Builder,
        (members, carried): (&[Rc<Segment>], &mut Carried),
        ranges: &Ranges,
        asked: &mut Asked,
    ) -> Result<(Segment, usize), Error> {
        let (sealed, written) = builder.seal(ranges, &mut |builder| {
            self.carry((builder, &mut *carried), members)
        })?;
        let (segment, scratch) = sealed.finish();
        *self.built.borrow_mut() = scratch;
        asked.wrote = Wrote::Landed;
        Ok((segment, written))
    }

    /// True once every entry within the bounds is written.
    ///
    /// docs/spec/storage/lsm.yaml, Planned
    fn pass(
        &self,
        mem: Option<&Mem>,
        readers: &mut [Lane],
        (lower, upper): Bounds<'_>,
        slice: &mut Slice<'_>,
    ) -> Result<bool, Error> {
        let members = slice.members;
        let mut held: Vec<Near> = slice.older.iter().map(|_| Near::default()).collect();
        let mut sources = Vec::with_capacity(members.len() + 2);
        if let Some(mem) = mem {
            mem.members(
                (lower, upper),
                false,
                u64::MAX,
                (&mut sources, &mut Buffers::default()),
            );
        }
        for (segment, lane) in members.iter().zip(readers.iter_mut()) {
            sources.push(Member::new(
                segment.range(lower, upper, false, lane, Admit::Pass),
                segment.ranges(),
            ));
        }
        let mut merged = Merge::new(sources, Vec::new(), false);
        let mut failed = Ok(());
        let ended = merged.walk(&mut Vec::new(), &mut |key, value| {
            self.take((key, value), &mut held, slice)
                .unwrap_or_else(|error| {
                    failed = Err(error);
                    ControlFlow::Break(())
                })
        });
        failed.and(ended)
    }

    /// Writes one merged entry, unless the slice's budget is spent. A deletion is written only
    /// where it hides something older than the run.
    ///
    /// docs/spec/storage/lsm.yaml, Planned
    fn take(
        &self,
        (key, value): (&[u8], Option<&[u8]>),
        held: &mut [Near],
        slice: &mut Slice<'_>,
    ) -> Result<ControlFlow<()>, Error> {
        let cost = key.len() + value.map_or_default(<[u8]>::len) + 9;
        if slice.written > 0 && slice.written.saturating_add(cost) > slice.budget {
            return Ok(ControlFlow::Break(()));
        }
        let hidden = match value {
            None if !slice.older.is_empty() => {
                crate::version::hidden(slice.older, key, self.options.filtered, held)?
            }
            _ => 0,
        };
        if value.is_some() || hidden > 0 {
            slice.builder.push(key, value)?;
            self.carry((slice.builder, slice.carried), slice.members)?;
        }
        self.deletions
            .set(self.deletions.get() + u64::from(hidden > 0));
        slice.builder.hide(hidden);
        slice.written += cost;
        *slice.read += cost as u64;
        slice.last.clear();
        slice.last.extend_from_slice(key);
        Ok(ControlFlow::Continue(()))
    }

    /// The segments of `segments` older than the run `members`.
    ///
    /// docs/spec/storage/segments.md, Weight
    pub(super) fn older<'s>(
        segments: &'s [Rc<Segment>],
        members: &[Rc<Segment>],
    ) -> Result<&'s [Rc<Segment>], Error> {
        let Some(last) = members.last() else {
            return Ok(segments);
        };
        segments
            .iter()
            .position(|segment| segment.id == last.id)
            .map(|at| &segments[at + 1..])
            .ok_or_else(|| Error::corrupt("merge", "its run left the pinned version"))
    }

    /// docs/spec/storage/segments.md, Hot
    fn carry(
        &self,
        (builder, carried): (&mut Builder, &mut Carried),
        members: &[Rc<Segment>],
    ) -> Result<(), Error> {
        let size = builder.closed_size();
        let Some((_, first, last)) = builder.closed() else {
            return Ok(());
        };
        let mut take = |hot: (u64, usize), held: usize| {
            let left = carried.entry(hot).or_insert(held);
            let spare = *left > 0;
            *left = left.saturating_sub(size);
            spare
        };
        if members
            .iter()
            .any(|segment| segment.hot(first, last, &mut take))
        {
            builder.carry(&self.cache)?;
        }
        Ok(())
    }
}
