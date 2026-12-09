//! Planning a job: slices, splices and carries.

use crate::Error;
use crate::cipher::Cipher;
use crate::filter;
use crate::maintenance::Stage;
use crate::manifest::Manifest;
use crate::merge::{Member, Merge};
use crate::range::Ranges;
use crate::segment::{Builder, Lane, Near, Segment};
use crate::version::{Buffers, Mem, Version};
use std::ops::Bound;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::{Admit, Carried, Clear, Engine, Job, Run, Slice, State, Target, Work};

impl Engine {
    pub(super) fn plan(&self, work: &mut Work) -> Result<(), Error> {
        let (members, oldest, id, target) = {
            let mut state = self.state()?;
            if state.stage != Stage::Open && !self.held(&state) {
                return Ok(());
            }
            let called = Self::called(&state);
            let target = if Self::clear_due(&state) {
                match std::mem::replace(&mut state.clear, Clear::Idle) {
                    Clear::Called(target) => Some(target),
                    _ => None,
                }
            } else {
                None
            };
            let Some(end) = called else {
                return Ok(());
            };
            let spanned = matches!(target, Some(Target::Spans(..)));
            let members = if spanned {
                state.segments.to_vec()
            } else {
                Self::free(&state)[..end].to_vec()
            };
            let oldest = spanned
                || state.merges.is_empty()
                    && state.segments.last().map(|segment| segment.id) == Some(members[end - 1].id);
            let id = state.next;
            state.next += 1;
            (members, oldest, id, target)
        };
        let spans = match &target {
            Some(Target::Spans(spans, work)) => Some((spans.clone(), *work)),
            _ => None,
        };
        let job = match self.job(None, members, oldest, id).map(|mut job| {
            if let Some((spans, work)) = spans {
                job.spans = Some(spans);
                job.total = work;
            }
            job
        }) {
            Ok(job) => job,
            Err(error) => {
                if let Some(target) = target {
                    self.state()?.clear = Clear::Called(target);
                }
                return Err(error);
            }
        };
        let mut state = self.state()?;
        // No step but this one moves the segments, so the run planned above still stands.
        state.merges.insert(
            0,
            Run {
                first: job.members[0].id,
                left: job.left(),
            },
        );
        if let Some(target) = target {
            self.planned.fetch_add(1, Ordering::Relaxed);
            self.beside
                .fetch_add(u64::from(state.merges.len() > 1), Ordering::Relaxed);
            state.clear = Clear::Merged(id, target);
        }
        drop(state);
        work.jobs.insert(0, job);
        Ok(())
    }

    /// Calls again for the clear a merge that failed or was dropped was writing.
    pub(super) fn recall(state: &mut State) {
        if let Clear::Merged(_, target) = std::mem::replace(&mut state.clear, Clear::Idle) {
            state.clear = Clear::Called(target);
        }
    }

    /// The merge of `mem`, when it folds one, and `members` into segment `id`: its deletions go
    /// when the run reaches the oldest segment, and are kept in its table otherwise.
    #[expect(
        clippy::unused_result_ok,
        reason = "a file left behind is one no manifest names, which the next open's collection \
            deletes"
    )]
    pub(super) fn job(
        &self,
        mem: Option<Mem>,
        members: Vec<Arc<Segment>>,
        oldest: bool,
        id: u64,
    ) -> Result<Job, Error> {
        let mut ranges = Ranges::default();
        if !oldest {
            if let Some(mem) = &mem {
                mem.ranges.fill(&mut ranges);
            }
            for segment in &members {
                ranges.extend(segment.ranges());
            }
        }
        let builder = match Builder::open(
            self.io.as_ref(),
            &self.name,
            id,
            self.options.filtered,
            &self.cipher,
        ) {
            Ok(builder) => builder,
            Err(error) => {
                self.io.retire(&Segment::name(&self.name, id)).ok();
                return Err(error);
            }
        };
        let sources = members.len() + usize::from(mem.is_some());
        let readers = members.iter().map(|_| Lane::new(sources)).collect();
        let total = mem.as_ref().map_or_default(Mem::work)
            + members.iter().map(|segment| segment.work).sum::<u64>();
        Ok(Job {
            mem,
            members,
            oldest,
            spans: None,
            ranges,
            readers,
            builder,
            after: None,
            total,
            read: 0,
            carried: Carried::new(),
        })
    }

    /// Writes up to `budget` bytes of the newest merge's output, resuming past the last key it
    /// wrote; when its run is exhausted, finishes and publishes it. Answers the bytes written and
    /// whether it finished. A merge that fails is dropped from those under way.
    #[expect(
        clippy::unused_result_ok,
        reason = "a file left behind is one no manifest names, which the next open's collection \
            deletes"
    )]
    pub(super) fn slice(&self, work: &mut Work, budget: usize) -> Result<(usize, bool), Error> {
        let mut job = work.jobs.remove(0);
        let id = job.builder.id();
        let spans = job.spans.is_some();
        let finished = match self.slice_job(&mut job, budget) {
            Ok((written, false)) => {
                let left = job.left();
                work.jobs.insert(0, job);
                self.state()?.merges[0].left = left;
                return Ok((written, false));
            }
            Ok((written, true)) => self
                .seal(job)
                .map(|(sealed, segment, members)| (written + sealed, segment, members)),
            Err(error) => Err(error),
        };
        let published = finished.and_then(|(written, segment, members)| {
            let mut state = self.state()?;
            if spans {
                Self::insert(&mut state, &members, segment, &self.cipher)?;
            } else {
                Self::splice(&mut state, &members, segment, &self.cipher)?;
            }
            drop(members);
            state.merges.remove(0);
            if matches!(state.clear, Clear::Merged(merging, _) if merging == id) {
                state.clear = Clear::Idle;
                self.published.fetch_add(1, Ordering::Relaxed);
            }
            self.publish(&mut state);
            Ok(written)
        });
        published.map(|written| (written, true)).inspect_err(|_| {
            if let Ok(mut state) = self.state() {
                state.merges.remove(0);
                if matches!(state.clear, Clear::Merged(merging, _) if merging == id) {
                    Self::recall(&mut state);
                }
            }
            self.io.retire(&Segment::name(&self.name, id)).ok();
            self.cache.delete(id);
        })
    }

    /// Publishes a finished merge's segment in its run's place: in the manifest, synced, then to
    /// the segments, its run's retired.
    pub(super) fn splice(
        state: &mut State,
        members: &[Arc<Segment>],
        segment: Segment,
        cipher: &Cipher,
    ) -> Result<(), Error> {
        let mut ids = state.manifest.segments.clone();
        let at = ids
            .iter()
            .position(|id| *id == members[0].id)
            .ok_or_else(|| Error::corrupt("merge", "its run left the manifest"))?;
        let run = at..at + members.len();
        ids.splice(run.clone(), std::iter::once(segment.id));
        let next = Manifest {
            version: state.manifest.version + 1,
            store: state.manifest.store,
            generation: state.manifest.generation,
            first: state.manifest.first,
            frozen: state.manifest.frozen,
            segments: ids,
        };
        state.slots.publish(&next, cipher)?;
        state.manifest = next;
        let mut segments = state.segments.to_vec();
        state
            .retired
            .extend(segments.splice(run, std::iter::once(Arc::new(segment))));
        state.segments = segments.into();
        Ok(())
    }

    /// Publishes a clear's segment in front of its run, which stays (segments.md, Clear).
    pub(super) fn insert(
        state: &mut State,
        members: &[Arc<Segment>],
        segment: Segment,
        cipher: &Cipher,
    ) -> Result<(), Error> {
        let mut ids = state.manifest.segments.clone();
        let at = ids
            .iter()
            .position(|id| *id == members[0].id)
            .ok_or_else(|| Error::corrupt("clear", "its run left the manifest"))?;
        ids.insert(at, segment.id);
        let next = Manifest {
            version: state.manifest.version + 1,
            store: state.manifest.store,
            generation: state.manifest.generation,
            first: state.manifest.first,
            frozen: state.manifest.frozen,
            segments: ids,
        };
        state.slots.publish(&next, cipher)?;
        state.manifest = next;
        let mut segments = state.segments.to_vec();
        segments.insert(at, Arc::new(segment));
        state.segments = segments.into();
        Ok(())
    }

    /// [`Self::slice`]'s writing, outside the state lock: answers the bytes written and whether
    /// the merge's segment is whole. A merge that keeps its deletions weighs each by what it hides
    /// in the segments older than its run, as the version it pins names them, and writes only
    /// those that hide something there (docs/spec/storage/segments.md, Weight).
    pub(super) fn slice_job(&self, job: &mut Job, budget: usize) -> Result<(usize, bool), Error> {
        let run = job.members.clone();
        let members: Vec<&Segment> = run.iter().map(|segment| &**segment).collect();
        let version = if job.oldest { None } else { Some(self.pin()?) };
        let older = match version.as_deref() {
            Some(version) => Self::older(version, &run)?,
            None => &[][..],
        };
        let spans = job.spans.take();
        let shadowed = if spans.is_some() { &run[..] } else { older };
        let mut held: Vec<Near> = shadowed.iter().map(|_| Near::default()).collect();
        let mut slice = Slice {
            budget,
            written: 0,
            last: Vec::new(),
        };
        let finished = {
            let resume = job.after.take();
            let exhausted = match &spans {
                None => {
                    let lower = resume.as_deref().map_or(Bound::Unbounded, Bound::Excluded);
                    let bounds = (lower, Bound::Unbounded);
                    self.pass(job, &members, older, bounds, &mut slice)?
                }
                Some(spans) => {
                    let mut exhausted = true;
                    for (lower, upper) in spans.iter() {
                        let lower = match resume.as_deref() {
                            Some(after) if after >= upper => continue,
                            Some(after) if after >= lower => Bound::Excluded(after),
                            _ => Bound::Included(lower),
                        };
                        let bounds = (lower, Bound::Excluded(upper));
                        if !self.pass(job, &members, older, bounds, &mut slice)? {
                            exhausted = false;
                            break;
                        }
                    }
                    exhausted
                }
            };
            job.after = if slice.written > 0 {
                Some(std::mem::take(&mut slice.last))
            } else {
                resume
            };
            if exhausted {
                let mut kept = Ranges::default();
                let cleared = spans.as_ref().unwrap_or(&job.ranges);
                for (lower, upper) in cleared.iter() {
                    let mut hidden = 0;
                    for (segment, block) in shadowed.iter().zip(held.iter_mut()) {
                        hidden += segment.spanned(lower, upper, block)?;
                    }
                    if hidden > 0 {
                        job.builder.hide(hidden);
                        kept.insert(lower.into(), upper.into());
                    }
                }
                self.deletions
                    .fetch_add(kept.iter().count() as u64, Ordering::Relaxed);
                job.ranges = kept;
            }
            exhausted
        };
        job.spans = spans;
        Ok((slice.written, finished))
    }

    /// Seals a merge whose run [`Self::slice_job`] wrote whole, carrying its last block, and
    /// answers the bytes the seal wrote, its segment and its run.
    pub(super) fn seal(&self, job: Job) -> Result<(usize, Segment, Vec<Arc<Segment>>), Error> {
        let Job {
            members,
            ranges,
            builder,
            mut carried,
            ..
        } = job;
        let run: Vec<&Segment> = members.iter().map(|segment| &**segment).collect();
        let (sealed, written) = builder.seal(&ranges, &mut |builder| {
            self.carry((builder, &mut carried), &run)
        })?;
        let segment = sealed.finish(&self.cache);
        drop(run);
        Ok((written, segment, members))
    }

    /// Writes the run's entries within `bounds` until the slice's budget is spent, each deletion
    /// kept only if it hides something in `older`; answers whether the bounds are exhausted.
    pub(super) fn pass(
        &self,
        job: &mut Job,
        members: &[&Segment],
        older: &[Arc<Segment>],
        (lower, upper): (Bound<&[u8]>, Bound<&[u8]>),
        slice: &mut Slice,
    ) -> Result<bool, Error> {
        let mut held: Vec<Near> = older.iter().map(|_| Near::default()).collect();
        let mut sources = Vec::with_capacity(members.len() + 2);
        if let Some(mem) = &job.mem {
            mem.members(
                (lower, upper),
                false,
                u64::MAX,
                (&mut sources, &mut Buffers::default()),
            );
        }
        for (segment, lane) in members.iter().zip(job.readers.iter_mut()) {
            sources.push(Member::new(
                segment.range(lower, upper, false, lane, Admit::Pass),
                segment.ranges(),
            ));
        }
        let mut merged = Merge::new(sources, Vec::new(), false);
        loop {
            let Some(entry) = merged.next() else {
                return Ok(true);
            };
            let entry = entry?;
            let (key, value) = (entry.key(), entry.value());
            // An entry past the budget is left for the next slice, which resumes after the
            // last key written; a slice always writes one, so a large entry still advances.
            let cost = key.len() + value.map_or_default(<[u8]>::len) + 9;
            if slice.written > 0 && slice.written.saturating_add(cost) > slice.budget {
                return Ok(false);
            }
            let hidden = match value {
                Some(_) => None,
                None if job.oldest => Some(0),
                None => Some(Self::hidden(older, key, self.options.filtered, &mut held)?),
            };
            if hidden != Some(0) {
                job.builder.push(key, value)?;
                self.carry((&mut job.builder, &mut job.carried), members)?;
            }
            if let Some(hidden @ 1..) = hidden {
                self.deletions.fetch_add(1, Ordering::Relaxed);
                job.builder.hide(hidden);
            }
            slice.written += cost;
            job.read += cost as u64;
            slice.last.clear();
            slice.last.extend_from_slice(key);
        }
    }

    /// The segments of `version` older than a run whose members are `members`: past its oldest,
    /// or all of them for a fold that takes in none. A run the version does not name is an error:
    /// reading it as having nothing older would drop every deletion the merge writes.
    pub(super) fn older<'v>(
        version: &'v Version,
        members: &[Arc<Segment>],
    ) -> Result<&'v [Arc<Segment>], Error> {
        let segments = &version.segments[..];
        match members.last() {
            None => Ok(segments),
            Some(last) => segments
                .iter()
                .position(|segment| segment.id == last.id)
                .map(|at| &segments[at + 1..])
                .ok_or_else(|| Error::corrupt("merge", "its run left the pinned version")),
        }
    }

    /// What a deletion of `key` hides in `older`: the work of the entry the newest segment
    /// holding the key holds, and nothing once a range deletion there covers it. `held` keeps
    /// each segment's block the last lookup read.
    pub(super) fn hidden(
        older: &[Arc<Segment>],
        key: &[u8],
        filtered: fn(&[u8]) -> bool,
        held: &mut [Near],
    ) -> Result<u64, Error> {
        let hash = filter::probe(key, filtered);
        for (segment, block) in older.iter().zip(held) {
            if let Some(work) = segment.weigh(key, hash, block)? {
                return Ok(work);
            }
            if segment.ranges().covers(key) {
                break;
            }
        }
        Ok(0)
    }

    /// Caches the block a merge just closed when reads kept hitting a block of its inputs that
    /// held the same keys, so the publish that drops the inputs' blocks keeps what reads hit. A
    /// hot block carries no more bytes than it held: a small input's block spans the keys of
    /// many of a large one's, and caching every output block over it would grow the cache with
    /// the store rather than with what reads hit (docs/spec/storage/segments.md, Hot).
    pub(super) fn carry(
        &self,
        (builder, carried): (&mut Builder, &mut Carried),
        members: &[&Segment],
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
