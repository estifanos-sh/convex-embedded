use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::cache::Cache;
use crate::frame::{Entry, Held, Op, Place, Source};
use crate::log::Log;
use crate::manifest::{Manifest, Slots};
use crate::range::{Layer, Ranges};
use crate::segment::{Builder, Hit, Segment};
use crate::{Error, Io};

/// Bytes of merge output a commit writes for each byte it appends, at least: tiering rewrites each
/// byte about log3(bytes / fold) times, so merges paced at a multiple of the write rate keep up.
const PACE: usize = 8;

/// How an engine runs; `Options::default()` is what the store runs with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Log bytes past which a commit folds the log into a segment, bounding replay and the
    /// memtable.
    pub backlog: u64,
    /// Bytes of decoded segment blocks the engine keeps.
    pub cache: usize,
    /// Segments and merge outputs past which a fold finishes the merges under way before it adds
    /// another, bounding the files a pool must hold however far merges fall behind. With the
    /// manifest, the log, and a fold's new log and segment, the default holds a 16-file pool.
    pub files: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            backlog: 8 * 1024 * 1024,
            cache: 32 * 1024 * 1024,
            files: 12,
        }
    }
}

/// A live key and its value.
pub type Row = (Vec<u8>, Vec<u8>);

/// The writes of one commit, applied together or not at all.
#[derive(Default)]
pub struct Batch {
    ops: Vec<Op>,
}

impl Batch {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn write(&mut self, key: impl Into<Vec<u8>>, value: impl Into<Vec<u8>>) {
        self.ops.push(Op::Write(key.into(), value.into()));
    }

    pub fn delete(&mut self, key: impl Into<Vec<u8>>) {
        self.ops.push(Op::Delete(key.into()));
    }

    /// Deletes every key in `[lower, upper)`, whatever writes before it in the batch staged.
    pub fn delete_range(&mut self, lower: impl Into<Vec<u8>>, upper: impl Into<Vec<u8>>) {
        self.ops.push(Op::Range(lower.into(), upper.into()));
    }
}

/// Bytes the engine holds in memory: its memtable's keys and values, the decoded segment blocks
/// it caches, and its segments' block indexes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub memtable: usize,
    pub cache: usize,
    pub indexes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Asc,
    Desc,
}

pub struct Engine {
    io: Arc<dyn Io>,
    name: String,
    options: Options,
    cache: Arc<Cache>,
    state: Mutex<State>,
}

/// A merge under way: its run's segments, the segment it writes, and the last key written, where
/// the next slice resumes. The run stays contiguous in the manifest, which grows only at its front
/// while the merge runs, and the output is named by no manifest until it is whole.
struct Job {
    /// Newest first.
    inputs: Vec<u64>,
    /// Whether the run reaches the oldest segment, so its deletions go.
    oldest: bool,
    ranges: Ranges,
    builder: Builder,
    after: Option<Vec<u8>>,
    /// Whether every entry of the run is written, leaving the segment's table to write.
    exhausted: bool,
}

struct State {
    /// Where in the current log each key's newest value sits.
    memtable: Layer<Held>,
    /// Newest first.
    segments: Vec<Segment>,
    log: Log,
    slots: Slots,
    manifest: Manifest,
    ended: bool,
    /// Log bytes past which a commit next tries to fold, after a fold failed short of the end.
    retry: u64,
    /// Merges under way on disjoint runs, newest run first.
    jobs: Vec<Job>,
    /// The id the next segment written takes.
    next: u64,
}

impl Engine {
    /// Opens the store named `name`: its newest manifest, the segments it names, and the valid
    /// prefix of its log.
    pub fn open(io: Arc<dyn Io>, name: &str) -> Result<Self, Error> {
        Self::open_with(io, name, Options::default())
    }

    /// Opens the store named `name` to run by `options`.
    pub fn open_with(io: Arc<dyn Io>, name: &str, options: Options) -> Result<Self, Error> {
        let (slots, manifest) = Slots::open(io.as_ref(), name)?;
        let cache = Arc::new(Cache::new(options.cache));
        let segments = manifest
            .segments
            .iter()
            .map(|id| Segment::open(io.as_ref(), name, *id, &cache))
            .collect::<Result<Vec<_>, _>>()?;
        let (log, memtable) = Log::open(
            io.as_ref(),
            &Log::name(name, manifest.generation),
            manifest.first,
        )?;
        Self::collect(io.as_ref(), name, &manifest);
        let next = manifest
            .segments
            .iter()
            .max()
            .map_or(1, |newest| newest + 1);
        Ok(Self {
            name: name.to_owned(),
            options,
            cache,
            state: Mutex::new(State {
                memtable,
                segments,
                log,
                slots,
                manifest,
                ended: false,
                retry: options.backlog,
                jobs: Vec::new(),
                next,
            }),
            io,
        })
    }

    /// Deletes every segment and log of the store that `manifest` does not name: what a crash
    /// between a publish and its deletes, or during a fold or merge, left behind. A pool of
    /// files holds a fixed number, so each would otherwise hold a slot for good. A delete that
    /// fails leaves its file for the next open.
    fn collect(io: &dyn Io, name: &str, manifest: &Manifest) {
        let Ok(held) = io.names() else {
            return;
        };
        let segments = format!("{name}.segment.");
        let logs = format!("{name}.log.");
        let current = Log::name(name, manifest.generation);
        for file in held {
            let named = if let Some(id) = file.strip_prefix(&segments) {
                id.parse::<u64>()
                    .is_ok_and(|id| manifest.segments.contains(&id))
            } else if file.starts_with(&logs) {
                file == current
            } else {
                true
            };
            if !named {
                io.delete(&file).ok();
            }
        }
    }

    fn state(&self) -> Result<MutexGuard<'_, State>, Error> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.ended {
            return Err(Error::Ended);
        }
        Ok(state)
    }

    pub fn read(&self, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        let state = self.state()?;
        if let Some(place) = state.memtable.read(key) {
            return place.map(|place| state.log.read(&place)).transpose();
        }
        for segment in &state.segments {
            match segment.read(key)? {
                Some(Hit::Value(value)) => return Ok(Some(value)),
                Some(Hit::Deleted) => return Ok(None),
                None if segment.ranges.covers(key) => return Ok(None),
                None => {}
            }
        }
        Ok(None)
    }

    /// Up to `limit` live entries within the bounds, in `order`.
    pub fn scan(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: Order,
        limit: usize,
    ) -> Result<Vec<Row>, Error> {
        self.scan_over(&Layer::default(), lower, upper, order, limit)
    }

    /// A scan with `overlay`'s writes and deletions over what the engine holds.
    pub(crate) fn scan_over(
        &self,
        overlay: &Layer,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: Order,
        limit: usize,
    ) -> Result<Vec<Row>, Error> {
        let state = self.state()?;
        let descending = order == Order::Desc;
        let mut sources = vec![
            Self::ordered(&overlay.points, lower, upper, descending),
            Self::logged(&state.memtable.points, &state.log, lower, upper, descending),
        ];
        let mut ranges = vec![&overlay.ranges, &state.memtable.ranges];
        for segment in &state.segments {
            sources.push(segment.range(lower, upper, descending));
            ranges.push(&segment.ranges);
        }
        let mut out = Vec::new();
        for entry in Merge::new(sources, ranges, descending) {
            if out.len() >= limit {
                break;
            }
            if let (key, Some(value)) = entry? {
                out.push((key, value));
            }
        }
        Ok(out)
    }

    /// The memtable's entries within the bounds, each value read from the log.
    fn logged<'a>(
        entries: &'a BTreeMap<Vec<u8>, Option<Held>>,
        log: &'a Log,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
    ) -> Source<'a> {
        let range = entries
            .range::<[u8], _>((lower, upper))
            .map(move |(key, place)| {
                Ok((
                    key.clone(),
                    place.as_ref().map(|place| log.read(place)).transpose()?,
                ))
            });
        if descending {
            Box::new(range.rev())
        } else {
            Box::new(range)
        }
    }

    fn ordered<'a>(
        entries: &'a BTreeMap<Vec<u8>, Option<Vec<u8>>>,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
    ) -> Source<'a> {
        let range = entries
            .range::<[u8], _>((lower, upper))
            .map(|(key, value)| Ok((key.clone(), value.clone())));
        if descending {
            Box::new(range.rev())
        } else {
            Box::new(range)
        }
    }

    /// A transaction over the engine: its reads see its own writes, and its commit is one frame.
    #[must_use]
    pub fn transaction(self: &Arc<Self>) -> Transaction {
        Transaction {
            engine: Arc::clone(self),
            overlay: Layer::default(),
        }
    }

    /// Appends the batch as one frame; a durable commit returns only once the frame is synced.
    pub fn commit(&self, batch: Batch, durable: bool) -> Result<(), Error> {
        let mut state = self.state()?;
        let State { log, memtable, .. } = &mut *state;
        let before = log.size();
        if let Err(error) = log.append(batch.ops, memtable, durable) {
            if error == Error::Indeterminate {
                state.ended = true;
            }
            return Err(error);
        }
        let appended = usize::try_from(state.log.size().saturating_sub(before)).unwrap_or(0);
        // The commit is done once its frame landed: a fold or merge that fails after it never
        // becomes the commit's error. One that leaves durability unknown ends the engine; any
        // other is retried as the log grows, and surfaces from `checkpoint`.
        if state.log.size() > state.retry {
            match self.fold(&mut state) {
                Ok(()) => state.retry = self.options.backlog,
                Err(Error::Indeterminate) => state.ended = true,
                Err(_) => state.retry = state.log.size() + self.options.backlog / 8,
            }
        }
        if !state.ended {
            match self.advance(&mut state, appended.saturating_mul(PACE)) {
                Err(Error::Indeterminate) => state.ended = true,
                Err(_) => self.abandon(&mut state),
                Ok(_) => {}
            }
        }
        Ok(())
    }

    /// Writes up to `budget` bytes toward the pending merge, planning one if the segments call
    /// for it; answers whether merge work remains. The worker runs it between requests.
    pub fn step(&self, budget: usize) -> Result<bool, Error> {
        let mut state = self.state()?;
        match self.advance(&mut state, budget) {
            Err(Error::Indeterminate) => {
                state.ended = true;
                Err(Error::Indeterminate)
            }
            Err(error) => {
                self.abandon(&mut state);
                Err(error)
            }
            Ok(more) => Ok(more),
        }
    }

    /// Plans a merge of the newest run when the segments call for one, then writes up to
    /// `budget` bytes toward the merges under way, the newest run's first: small merges then
    /// finish within a commit or two and keep the segments few while a large one runs. Answers
    /// whether merge work remains.
    fn advance(&self, state: &mut State, budget: usize) -> Result<bool, Error> {
        self.plan(state)?;
        let mut left = budget;
        while left > 0 && !state.jobs.is_empty() {
            let (written, done) = self.slice(state, 0, left)?;
            left = left.saturating_sub(written.max(1));
            if done {
                self.plan(state)?;
            } else {
                break;
            }
        }
        Ok(!state.jobs.is_empty() || Self::tier(Self::free(state)).is_some())
    }

    /// The newest segments, those newer than every merge under way.
    fn free(state: &State) -> &[Segment] {
        let end = state
            .jobs
            .first()
            .and_then(|job| {
                state
                    .segments
                    .iter()
                    .position(|segment| segment.id == job.inputs[0])
            })
            .unwrap_or(state.segments.len());
        &state.segments[..end]
    }

    /// Drops every merge under way: their outputs are named by no manifest, and later plans start
    /// over.
    fn abandon(&self, state: &mut State) {
        for job in state.jobs.drain(..) {
            self.io
                .delete(&Segment::name(&self.name, job.builder.id()))
                .ok();
        }
    }

    fn plan(&self, state: &mut State) -> Result<(), Error> {
        let free = Self::free(state);
        let Some(run) = Self::tier(free) else {
            return Ok(());
        };
        let members = &free[run.clone()];
        let oldest = state.jobs.is_empty() && run.end == state.segments.len();
        let mut ranges = Ranges::default();
        if !oldest {
            for segment in members {
                ranges.extend(&segment.ranges);
            }
        }
        let inputs = members.iter().map(|segment| segment.id).collect();
        let id = state.next;
        state.next += 1;
        state.jobs.insert(
            0,
            Job {
                inputs,
                oldest,
                ranges,
                builder: Builder::open(self.io.as_ref(), &self.name, id)?,
                after: None,
                exhausted: false,
            },
        );
        Ok(())
    }

    /// Writes up to `budget` bytes of merge `index`'s output, resuming past the last key it
    /// wrote; when its run is exhausted, finishes and publishes it. Answers the bytes written and
    /// whether it finished.
    fn slice(
        &self,
        state: &mut State,
        index: usize,
        budget: usize,
    ) -> Result<(usize, bool), Error> {
        let mut job = state.jobs.remove(index);
        let mut written = 0;
        let finished = job.exhausted || {
            let members: Vec<&Segment> = job
                .inputs
                .iter()
                .filter_map(|id| state.segments.iter().find(|segment| segment.id == *id))
                .collect();
            let resume = job.after.take();
            let lower = resume.as_deref().map_or(Bound::Unbounded, Bound::Excluded);
            let sources = members
                .iter()
                .map(|segment| segment.range(lower, Bound::Unbounded, false))
                .collect();
            let shadows = members.iter().map(|segment| &segment.ranges).collect();
            let mut merged = Merge::new(sources, shadows, false);
            loop {
                if written >= budget {
                    if job.after.is_none() {
                        job.after.clone_from(&resume);
                    }
                    break false;
                }
                let Some(entry) = merged.next() else {
                    if job.after.is_none() {
                        job.after.clone_from(&resume);
                    }
                    job.exhausted = true;
                    break true;
                };
                let (key, value) = entry?;
                if !(job.oldest && value.is_none()) {
                    written += job.builder.push(&key, value.as_deref())?;
                }
                job.after = Some(key);
            }
        };
        if !finished {
            state.jobs.insert(index, job);
            return Ok((written, false));
        }
        let (sealed, whole) = job
            .builder
            .seal(&job.ranges, budget.saturating_sub(written))?;
        written += sealed;
        if !whole {
            state.jobs.insert(index, job);
            return Ok((written, false));
        }
        let segment = job.builder.finish(&self.cache)?;
        let mut ids = state.manifest.segments.clone();
        let at = ids
            .iter()
            .position(|id| *id == job.inputs[0])
            .ok_or_else(|| Error::corrupt("merge", "its run left the manifest"))?;
        let run = at..at + job.inputs.len();
        ids.splice(run.clone(), std::iter::once(segment.id));
        let next = Manifest {
            version: state.manifest.version + 1,
            generation: state.manifest.generation,
            first: state.manifest.first,
            segments: ids,
        };
        state.slots.publish(&next)?;
        state.manifest = next;
        for replaced in state.segments.splice(run, std::iter::once(segment)) {
            self.io.delete(&Segment::name(&self.name, replaced.id))?;
            self.cache.delete(replaced.id);
        }
        Ok((written, true))
    }

    /// Runs every merge the segments call for to its end.
    fn compact(&self, state: &mut State) -> Result<(), Error> {
        while self.advance(state, usize::MAX)? {}
        Ok(())
    }

    /// Writes sorted, unique `entries` straight into one segment that becomes the newest, after
    /// the memtable folds: each byte is written once, not to the log and again at the fold. The
    /// entries replace what the store held under their keys, and later commits replace them. A
    /// power cut leaves the store before or after the ingest, and keys out of order land nothing.
    pub fn ingest(&self, entries: impl IntoIterator<Item = Row>) -> Result<(), Error> {
        self.ingest_from(&mut entries.into_iter())
    }

    fn ingest_from(&self, entries: &mut dyn Iterator<Item = Row>) -> Result<(), Error> {
        let mut state = self.state()?;
        if !state.memtable.is_empty() {
            let folded = self.fold(&mut state);
            if folded == Err(Error::Indeterminate) {
                state.ended = true;
            }
            folded?;
        }
        self.compact(&mut state)?;
        let io = self.io.as_ref();
        let id = state.next;
        state.next += 1;
        let mut last: Option<Vec<u8>> = None;
        let mut ordered = entries.map(|(key, value)| {
            if last.as_ref().is_some_and(|last| *last >= key) {
                return Err(Error::corrupt("ingest", "keys out of order"));
            }
            last = Some(key.clone());
            Ok((key, Some(value)))
        });
        let written = Segment::write(
            io,
            &self.name,
            id,
            &self.cache,
            &mut ordered,
            &Ranges::default(),
        );
        let segment = match written {
            Ok(segment) => segment,
            Err(error) => {
                io.delete(&Segment::name(&self.name, id)).ok();
                if error == Error::Indeterminate {
                    state.ended = true;
                }
                return Err(error);
            }
        };
        let next = Manifest {
            version: state.manifest.version + 1,
            generation: state.manifest.generation,
            first: state.manifest.first,
            segments: std::iter::once(id)
                .chain(state.manifest.segments.iter().copied())
                .collect(),
        };
        if let Err(error) = state.slots.publish(&next) {
            state.ended = true;
            return Err(error);
        }
        state.manifest = next;
        state.segments.insert(0, segment);
        Ok(())
    }

    /// Makes every commit so far durable.
    pub fn flush(&self) -> Result<(), Error> {
        let mut state = self.state()?;
        let synced = state.log.sync();
        if synced.is_err() {
            state.ended = true;
        }
        synced
    }

    /// What the engine holds in memory.
    pub fn memory(&self) -> Result<Memory, Error> {
        let state = self.state()?;
        Ok(Memory {
            memtable: state.memtable.bytes(|held| match held {
                Held::Value(value) => value.len(),
                Held::At(_) => std::mem::size_of::<Place>(),
            }),
            cache: self.cache.bytes(),
            indexes: state.segments.iter().map(Segment::index_bytes).sum(),
        })
    }

    /// The files the engine keeps: its manifest, its current log, and the segments the manifest
    /// names.
    pub fn files(&self) -> Result<Vec<String>, Error> {
        let state = self.state()?;
        let mut files = vec![
            format!("{}.manifest", self.name),
            Log::name(&self.name, state.manifest.generation),
        ];
        files.extend(
            state
                .manifest
                .segments
                .iter()
                .map(|id| Segment::name(&self.name, *id)),
        );
        Ok(files)
    }

    /// Bytes the current log holds: what a checkpoint would fold into a segment.
    pub fn backlog(&self) -> Result<u64, Error> {
        Ok(self.state()?.log.size())
    }

    /// Folds the log into a segment and runs every merge the segments then call for. The log is
    /// synced before the segment is written, a segment before the manifest that names it, and the
    /// manifest before anything it replaces is deleted.
    pub fn checkpoint(&self) -> Result<(), Error> {
        let mut state = self.state()?;
        let done = if state.memtable.is_empty() {
            Ok(())
        } else {
            self.fold(&mut state)
        }
        .and_then(|()| self.compact(&mut state));
        match done {
            Ok(()) => {
                state.retry = self.options.backlog;
                Ok(())
            }
            Err(error) => {
                if error == Error::Indeterminate {
                    state.ended = true;
                } else {
                    self.abandon(&mut state);
                }
                Err(error)
            }
        }
    }

    fn fold(&self, state: &mut State) -> Result<(), Error> {
        let io = self.io.as_ref();
        if state.segments.len() + state.jobs.len() >= self.options.files {
            self.compact(state)?;
        }
        state.log.sync()?;
        let id = state.next;
        state.next += 1;
        let segment = Segment::write(
            io,
            &self.name,
            id,
            &self.cache,
            &mut state.memtable.points.iter().map(|(key, place)| {
                Ok((
                    key.clone(),
                    place
                        .as_ref()
                        .map(|place| state.log.read(place))
                        .transpose()?,
                ))
            }),
            &state.memtable.ranges,
        )?;
        let generation = state.manifest.generation + 1;
        let log_name = Log::name(&self.name, generation);
        // A crash after an earlier fold wrote this generation but before it published leaves the
        // file behind; the new log starts empty whatever it held.
        let file = io.open(&log_name)?;
        file.truncate(0)?;
        file.sync().map_err(|_| Error::Indeterminate)?;
        let next = Manifest {
            version: state.manifest.version + 1,
            generation,
            first: state.log.next(),
            segments: std::iter::once(id)
                .chain(state.manifest.segments.iter().copied())
                .collect(),
        };
        state.slots.publish(&next)?;
        let (log, _) = Log::open(io, &log_name, next.first)?;
        let retired = std::mem::replace(&mut state.manifest, next);
        state.log = log;
        state.memtable.clear();
        state.segments.insert(0, segment);
        io.delete(&Log::name(&self.name, retired.generation))?;
        Ok(())
    }

    /// The newest segments to merge: the longest newest run whose bytes reach half the next older
    /// segment's, when that is at least two. Afterwards every segment holds more than twice the
    /// bytes of all newer ones together, so a store keeps at most log3(bytes / fold) + 1 segments
    /// whatever the sizes of its folds, and rewrites each byte about as often. A run must only
    /// reach half: one that had to reach the whole would never merge a fold slightly smaller than
    /// the one before, and a store of shrinking folds would keep one segment per fold.
    fn tier(segments: &[Segment]) -> Option<std::ops::Range<usize>> {
        let mut total = segments.first()?.size;
        let mut end = 1;
        while let Some(older) = segments.get(end) {
            if total.saturating_mul(2) < older.size {
                break;
            }
            total += older.size;
            end += 1;
        }
        (end >= 2).then_some(0..end)
    }

    /// Makes every commit durable and folds the log; the engine is not used after.
    pub fn close(&self) -> Result<(), Error> {
        self.flush()?;
        let mut state = self.state()?;
        let folded = if state.memtable.is_empty() {
            Ok(())
        } else {
            self.fold(&mut state)
        };
        if folded == Err(Error::Indeterminate) {
            state.ended = true;
        }
        self.abandon(&mut state);
        folded
    }
}

/// Writes staged over an engine. Dropping it abandons them.
pub struct Transaction {
    engine: Arc<Engine>,
    overlay: Layer,
}

impl Transaction {
    pub fn read(&self, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        match self.overlay.read(key) {
            Some(value) => Ok(value),
            None => self.engine.read(key),
        }
    }

    pub fn scan(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: Order,
        limit: usize,
    ) -> Result<Vec<Row>, Error> {
        self.engine
            .scan_over(&self.overlay, lower, upper, order, limit)
    }

    pub fn write(&mut self, key: impl Into<Vec<u8>>, value: impl Into<Vec<u8>>) {
        self.overlay.apply(Op::Write(key.into(), value.into()));
    }

    pub fn delete(&mut self, key: impl Into<Vec<u8>>) {
        self.overlay.apply(Op::Delete(key.into()));
    }

    /// Deletes every key in `[lower, upper)`, including what the transaction staged there.
    pub fn delete_range(&mut self, lower: impl Into<Vec<u8>>, upper: impl Into<Vec<u8>>) {
        self.overlay.apply(Op::Range(lower.into(), upper.into()));
    }

    /// Commits every staged write as one frame; nothing staged commits nothing.
    pub fn commit(self, durable: bool) -> Result<(), Error> {
        if self.overlay.is_empty() {
            return if durable { self.engine.flush() } else { Ok(()) };
        }
        self.engine.commit(
            Batch {
                ops: self.overlay.into_ops(),
            },
            durable,
        )
    }
}

/// Sorted sources merged into one, the earliest source winning a key several hold, and a key
/// an earlier source's range deletes left out.
struct Merge<'a> {
    sources: Vec<std::iter::Peekable<Source<'a>>>,
    /// Each source's range deletions, which hide what later sources hold.
    shadows: Vec<&'a Ranges>,
    descending: bool,
}

impl<'a> Merge<'a> {
    fn new(sources: Vec<Source<'a>>, shadows: Vec<&'a Ranges>, descending: bool) -> Self {
        Self {
            sources: sources.into_iter().map(Iterator::peekable).collect(),
            shadows,
            descending,
        }
    }
}

impl Iterator for Merge<'_> {
    type Item = Result<Entry, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let mut best: Option<(usize, Vec<u8>)> = None;
            for (index, source) in self.sources.iter_mut().enumerate() {
                match source.peek() {
                    None => {}
                    Some(Err(_)) => return source.next(),
                    Some(Ok((key, _))) => {
                        let better = best.as_ref().is_none_or(|(_, current)| {
                            if self.descending {
                                key > current
                            } else {
                                key < current
                            }
                        });
                        if better {
                            best = Some((index, key.clone()));
                        }
                    }
                }
            }
            let (winner, key) = best?;
            let entry = self.sources[winner].next();
            for source in &mut self.sources[winner + 1..] {
                while matches!(source.peek(), Some(Ok((other, _))) if *other == key) {
                    source.next();
                }
            }
            if !self.shadows[..winner]
                .iter()
                .any(|ranges| ranges.covers(&key))
            {
                return entry;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Batch, Engine};
    use crate::MemoryIo;

    /// A publish writes the slot not holding the store, so a torn publish leaves the store: every
    /// fold and every merge advances the manifest version.
    #[test]
    fn every_publish_advances_the_manifest_version() {
        let engine = Engine::open(Arc::new(MemoryIo::new()), "store").expect("open");
        let mut last = (0, 0);
        let mut merges = 0;
        for round in 0..12u8 {
            let mut batch = Batch::new();
            batch.write(vec![round], vec![round; 64]);
            engine.commit(batch, false).expect("commit");
            engine.checkpoint().expect("checkpoint");
            let state = engine.state().expect("state");
            let now = (state.manifest.version, state.manifest.segments.len());
            if now.1 <= last.1 {
                merges += 1;
                assert!(
                    now.0 >= last.0 + 2,
                    "a merge published no new version: {last:?} -> {now:?}"
                );
            } else {
                assert_eq!(now.0, last.0 + 1, "a fold published no new version");
            }
            last = now;
        }
        assert!(merges > 0, "no checkpoint merged");
    }
}
