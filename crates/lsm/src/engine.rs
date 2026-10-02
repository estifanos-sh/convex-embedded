use std::collections::{btree_map, BTreeMap};
use std::iter::Peekable;
use std::ops::Bound;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::cache::Cache;
use crate::frame::{Held, Item, Op, Place, Source};
use crate::log::Log;
use crate::maintenance::{Maintenance, Phase};
use crate::manifest::{Manifest, Slots};
use crate::range::{Layer, Ranges};
use crate::segment::{Block, Builder, Reach, Segment};
use crate::{Error, Io};

/// Bytes of fold and merge work a commit pays for each byte it appends: tiering rewrites each
/// byte about log3(bytes / fold) times, so work paced at a multiple of the write rate keeps up.
const PACE: u64 = 8;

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

/// What one checkpoint step did: the bytes of log it folded and merge input it read, and the
/// bytes of that work still pending.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub work: usize,
    pub remaining: u64,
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

/// Where the bytes of an engine's files go: its logs, and its segments' blocks (as stored, and
/// decoded: their entries' whole keys and values), tables (block index, range deletions and
/// filter) and footers.
#[cfg(feature = "testkit")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stored {
    pub log: u64,
    /// Segments the engine holds.
    pub count: u64,
    pub segments: u64,
    pub blocks: u64,
    pub block_bytes: u64,
    pub decoded: u64,
    pub entries: u64,
    pub live: u64,
    pub keys: u64,
    pub values: u64,
    pub table: u64,
    pub filter: u64,
    pub footer: u64,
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
    /// Bytes of work the run's segments stand for, so what remains is `total - read`.
    total: u64,
    /// Whether the run reaches the oldest segment, so its deletions go.
    oldest: bool,
    ranges: Ranges,
    builder: Builder,
    after: Option<Vec<u8>>,
    /// Bytes of the run's entries read so far.
    read: u64,
    /// Whether every entry of the run is written, leaving the segment's table to write.
    exhausted: bool,
}

/// A log frozen for a fold under way: commits land in the next log while this one's memtable is
/// written into a segment in slices, and reads see it between the two.
struct Frozen {
    log: Log,
    memtable: Layer<Held>,
    generation: u64,
    fold: Option<Fold>,
}

/// The segment a fold is writing, and the last key it wrote, where the next slice resumes.
struct Fold {
    builder: Builder,
    after: Option<Vec<u8>>,
    /// Bytes of the frozen memtable's entries written so far.
    read: u64,
    /// Whether every entry is written, leaving the segment's table to write.
    exhausted: bool,
}

pub(crate) struct State {
    /// Where in the current log each key's newest value sits.
    memtable: Layer<Held>,
    frozen: Option<Frozen>,
    /// Newest first.
    segments: Vec<Segment>,
    pub(crate) log: Log,
    slots: Slots,
    pub(crate) manifest: Manifest,
    pub(crate) ended: bool,
    /// Log bytes below which a commit pays no maintenance, after its maintenance failed.
    retry: u64,
    /// Work commits paid for and maintenance has not yet done: `PACE` units per appended byte,
    /// less the fold and merge bytes since written.
    pub(crate) debt: u64,
    pub(crate) phase: Phase,
    /// Whether a step the machine asked for has not run yet: at most one is outstanding.
    pub(crate) stepping: bool,
    /// Merges under way on disjoint runs, newest run first.
    jobs: Vec<Job>,
    /// The id the next segment written takes.
    next: u64,
}

impl Engine {
    /// Deletes every file the store named `name` keeps in `io`. The manifest goes first, so a
    /// delete cut short leaves an empty store whose open collects the logs and segments left.
    pub fn delete(io: &dyn Io, name: &str) -> Result<(), Error> {
        io.delete(&format!("{name}.manifest"))?;
        let segments = format!("{name}.segment.");
        let logs = format!("{name}.log.");
        for file in io.names()? {
            if file.starts_with(&segments) || file.starts_with(&logs) {
                io.delete(&file)?;
            }
        }
        Ok(())
    }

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
        let frozen = manifest
            .frozen
            .map(|(generation, first)| {
                Log::open(io.as_ref(), &Log::name(name, generation), first).map(
                    |(log, memtable)| Frozen {
                        log,
                        memtable,
                        generation,
                        fold: None,
                    },
                )
            })
            .transpose()?;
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
                frozen,
                segments,
                log,
                slots,
                manifest,
                ended: false,
                retry: 0,
                debt: 0,
                phase: Phase::Open,
                stepping: false,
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
        let frozen = manifest
            .frozen
            .map(|(generation, _)| Log::name(name, generation));
        for file in held {
            let named = if let Some(id) = file.strip_prefix(&segments) {
                id.parse::<u64>()
                    .is_ok_and(|id| manifest.segments.contains(&id))
            } else if file.starts_with(&logs) {
                file == current || frozen.as_ref() == Some(&file)
            } else {
                true
            };
            if !named {
                io.delete(&file).ok();
            }
        }
    }

    pub(crate) fn state(&self) -> Result<MutexGuard<'_, State>, Error> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.ended {
            return Err(Error::Ended);
        }
        Ok(state)
    }

    pub fn read(&self, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        let mut out = None;
        self.read_with(key, &mut |value| out = Some(value.to_vec()))?;
        Ok(out)
    }

    /// Hands the live value of `key` to `visit`, borrowed from where the engine keeps it;
    /// answers whether there was one.
    pub(crate) fn read_with(
        &self,
        key: &[u8],
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, Error> {
        let state = self.state()?;
        let frozen = state
            .frozen
            .as_ref()
            .map(|frozen| (&frozen.memtable, &frozen.log));
        for (layer, log) in std::iter::once((&state.memtable, &state.log)).chain(frozen) {
            match layer.points.get(key) {
                Some(None) => return Ok(false),
                Some(Some(Held::Value(value))) => {
                    visit(value);
                    return Ok(true);
                }
                Some(Some(held)) => {
                    visit(&log.read(held)?);
                    return Ok(true);
                }
                None if layer.ranges.covers(key) => return Ok(false),
                None => {}
            }
        }
        let mut live = false;
        for segment in &state.segments {
            let held = segment.read(key, &mut |value| {
                if let Some(value) = value {
                    visit(value);
                    live = true;
                }
            })?;
            if held {
                return Ok(live);
            }
            if segment.ranges().covers(key) {
                return Ok(false);
            }
        }
        Ok(false)
    }

    /// Hands the live value of each of `keys` to `visit` with its position among them, borrowed
    /// from where the engine keeps it, under one lock. Keys in ascending order share their
    /// lookups: a key the memtable walk reaches within `STEPS` entries of the last, or one within
    /// the block a segment last decoded, is found without a seek, so a batch of neighbouring keys
    /// costs about one seek per block it spans. Answers the seeks it made.
    pub(crate) fn read_many(
        &self,
        overlay: &Layer,
        keys: &[&[u8]],
        visit: &mut dyn FnMut(usize, &[u8]),
    ) -> Result<usize, Error> {
        let state = self.state()?;
        let mut walks = vec![Walk::new(&state.memtable, &state.log)];
        if let Some(frozen) = &state.frozen {
            walks.push(Walk::new(&frozen.memtable, &frozen.log));
        }
        let mut held: Vec<Option<(usize, Arc<Block>)>> =
            state.segments.iter().map(|_| None).collect();
        let last = keys.last().copied().unwrap_or_default();
        let mut seeks = 0;
        let mut previous: Option<&[u8]> = None;
        'keys: for (at, &key) in keys.iter().enumerate() {
            let ascending = previous.is_some_and(|previous| previous < key);
            previous = Some(key);
            match overlay.points.get(key) {
                Some(Some(value)) => {
                    visit(at, value);
                    continue;
                }
                Some(None) => continue,
                None if overlay.ranges.covers(key) => continue,
                None => {}
            }
            for walk in &mut walks {
                match walk.find(key, ascending, &mut seeks) {
                    Some(None) => continue 'keys,
                    Some(Some(Held::Value(value))) => {
                        visit(at, value);
                        continue 'keys;
                    }
                    Some(Some(place)) => {
                        visit(at, &walk.log.read(place)?);
                        continue 'keys;
                    }
                    None => {}
                }
            }
            let reach = Reach {
                last,
                remaining: keys.len() - at,
            };
            for (segment, block) in state.segments.iter().zip(&mut held) {
                let found = segment.read_near(key, block, reach, &mut seeks, &mut |value| {
                    if let Some(value) = value {
                        visit(at, value);
                    }
                })?;
                if found || segment.ranges().covers(key) {
                    break;
                }
            }
        }
        Ok(seeks)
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
        let mut out = Vec::new();
        self.visit_over(overlay, lower, upper, order, limit, &mut |key, value| {
            out.push((key.to_vec(), value.to_vec()));
        })?;
        Ok(out)
    }

    /// Whether no key lies within the bounds, which `BTreeMap::range` refuses by panicking.
    fn crossed(lower: Bound<&[u8]>, upper: Bound<&[u8]>) -> bool {
        match (lower, upper) {
            (Bound::Included(low), Bound::Included(high)) => low > high,
            (
                Bound::Included(low) | Bound::Excluded(low),
                Bound::Included(high) | Bound::Excluded(high),
            ) => low >= high,
            _ => false,
        }
    }

    /// Hands up to `limit` live entries within the bounds to `visit`, in `order`, each borrowed
    /// from where the engine keeps it, so a caller copies only what it keeps.
    pub(crate) fn visit_over(
        &self,
        overlay: &Layer,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: Order,
        limit: usize,
        visit: &mut dyn FnMut(&[u8], &[u8]),
    ) -> Result<(), Error> {
        let state = self.state()?;
        if Self::crossed(lower, upper) {
            return Ok(());
        }
        let descending = order == Order::Desc;
        let mut sources = vec![
            Self::ordered(&overlay.points, lower, upper, descending),
            Self::logged(&state.memtable.points, &state.log, lower, upper, descending),
        ];
        let mut ranges = vec![&overlay.ranges, &state.memtable.ranges];
        if let Some(frozen) = &state.frozen {
            sources.push(Self::logged(
                &frozen.memtable.points,
                &frozen.log,
                lower,
                upper,
                descending,
            ));
            ranges.push(&frozen.memtable.ranges);
        }
        for segment in &state.segments {
            sources.push(segment.range(lower, upper, descending));
            ranges.push(segment.ranges());
        }
        let mut visited = 0;
        for item in Merge::new(sources, ranges, descending) {
            if visited >= limit {
                break;
            }
            let item = item?;
            if let Some(value) = item.value() {
                visit(item.key(), value);
                visited += 1;
            }
        }
        Ok(())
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
            .map(move |(key, held)| match held {
                None => Ok(Item::Borrowed(key, None)),
                Some(Held::Value(value)) => Ok(Item::Borrowed(key, Some(value))),
                Some(held) => Ok(Item::Logged(key, Some(log.read(held)?))),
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
            .map(|(key, value)| Ok(Item::Borrowed(key, value.as_deref())));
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
        if state.phase != Phase::Open {
            return Err(Error::Closing);
        }
        let State { log, memtable, .. } = &mut *state;
        let before = log.size();
        if let Err(error) = log.append(batch.ops, memtable, durable) {
            if error == Error::Indeterminate {
                state.ended = true;
            }
            return Err(error);
        }
        let appended = state.log.size().saturating_sub(before);
        state.debt = state.debt.saturating_add(appended.saturating_mul(PACE));
        // The commit is done once its frame landed: maintenance that fails after it never
        // becomes the commit's error. One that leaves durability unknown ends the engine; any
        // other is retried once the log grows, and surfaces from `checkpoint`.
        if state.log.size() >= state.retry {
            match self.pay(&mut state, appended) {
                Ok(()) => state.retry = 0,
                Err(Error::Indeterminate) => state.ended = true,
                Err(_) => {
                    self.abandon(&mut state);
                    state.retry = state.log.size() + self.options.backlog / 8;
                }
            }
        }
        Ok(())
    }

    /// A commit's payment toward the work it adds: `PACE` bytes of fold and merge for each byte
    /// it appended, twice that while a fold is under way and the log is past its backlog or the
    /// file bound holds the fold back.
    /// A log past its backlog freezes, so its fold runs in these payments rather than whole.
    fn pay(&self, state: &mut State, appended: u64) -> Result<(), Error> {
        let over = state.log.size() > self.options.backlog;
        if over && state.frozen.is_none() {
            self.freeze(state)?;
        }
        let pace = if state.frozen.is_some() && (over || self.held(state)) {
            2 * PACE
        } else {
            PACE
        };
        let budget = usize::try_from(appended.saturating_mul(pace)).unwrap_or(usize::MAX);
        let work = self.work(state, budget)?;
        state.debt = state.debt.saturating_sub(work as u64);
        Ok(())
    }

    /// One bounded step of a checkpoint, which the host runs as its own job so commits land
    /// between steps: with nothing pending it freezes the log, then writes up to about `budget`
    /// bytes of the frozen log's fold, then of the merges the segments call for. Answers the work
    /// done and the work still pending, which commits since the freeze do not add to.
    pub fn step(&self, budget: usize) -> Result<Step, Error> {
        let mut state = self.state()?;
        self.step_locked(&mut state, budget)
    }

    pub(crate) fn step_locked(&self, state: &mut State, budget: usize) -> Result<Step, Error> {
        state.stepping = false;
        match self.stepped(state, budget) {
            Err(Error::Indeterminate) => {
                state.ended = true;
                Err(Error::Indeterminate)
            }
            Err(error) => {
                self.abandon(state);
                Err(error)
            }
            Ok(work) => {
                state.debt = state.debt.saturating_sub(work as u64);
                if state.phase != Phase::Open && state.frozen.is_none() && state.memtable.is_empty()
                {
                    self.abandon(state);
                    state.phase = Phase::Closed;
                }
                Ok(Step {
                    work,
                    remaining: Self::pending(state),
                })
            }
        }
    }

    /// A host's step: with nothing pending it freezes the log first. While closing it folds
    /// the log to the close target and merges only what the file bound holds that fold behind.
    fn stepped(&self, state: &mut State, budget: usize) -> Result<usize, Error> {
        match state.phase {
            Phase::Closed => Ok(0),
            Phase::Closing { .. } => {
                if state.frozen.is_none() && !state.memtable.is_empty() {
                    self.freeze(state)?;
                }
                let (work, progress) = self.fold_step(state, budget)?;
                if progress != Progress::Held || work >= budget {
                    return Ok(work);
                }
                Ok(work + self.advance(state, budget - work)?)
            }
            Phase::Open => {
                if state.frozen.is_none() && !state.memtable.is_empty() && Self::pending(state) == 0
                {
                    self.freeze(state)?;
                }
                self.work(state, budget)
            }
        }
    }

    /// Up to about `budget` bytes of maintenance: the frozen log's fold first, then the merges.
    /// A fold the file bound holds back waits on merges instead of running them all to their end.
    fn work(&self, state: &mut State, budget: usize) -> Result<usize, Error> {
        let (work, progress) = self.fold_step(state, budget)?;
        if progress == Progress::Pending || work >= budget {
            return Ok(work);
        }
        Ok(work + self.advance(state, budget - work)?)
    }

    /// Bytes of fold and merge work under way or called for. It reads each merge's own total
    /// and the newest run, so it costs the merges under way and the file bound, never the store.
    pub(crate) fn pending(state: &State) -> u64 {
        let folding = state.frozen.as_ref().map_or(0, |frozen| {
            let read = frozen.fold.as_ref().map_or(0, |fold| fold.read);
            frozen.log.size().saturating_sub(read).max(1)
        });
        let merging = state
            .jobs
            .iter()
            .map(|job| job.total.saturating_sub(job.read).max(1))
            .sum::<u64>();
        let planned = Self::tier(Self::free(state)).map_or(0, |run| {
            Self::free(state)[run]
                .iter()
                .map(|segment| segment.work)
                .sum()
        });
        folding + merging + planned
    }

    /// Whether the file bound holds a fold back: the segments and merge outputs reach it and a
    /// merge under way or called for would bring them back under it. Commits pay twice their
    /// pace while it does, and the newest merges run first, so the hold ends soon whenever the
    /// bound holds the store's levels twice over.
    fn held(&self, state: &State) -> bool {
        state.segments.len() + state.jobs.len() >= self.options.files && Self::merging(state)
    }

    pub(crate) fn merging(state: &State) -> bool {
        !state.jobs.is_empty() || Self::tier(Self::free(state)).is_some()
    }

    /// Plans a merge of the newest run when the segments call for one, then writes up to
    /// `budget` bytes toward the merges under way, the newest run's first: small merges then
    /// finish within a commit or two and keep the segments few while a large one runs. Answers
    /// the bytes of work done.
    fn advance(&self, state: &mut State, budget: usize) -> Result<usize, Error> {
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
        Ok(budget - left)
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
                ranges.extend(segment.ranges());
            }
        }
        let inputs = members.iter().map(|segment| segment.id).collect();
        let total = members.iter().map(|segment| segment.work).sum();
        let id = state.next;
        state.next += 1;
        let builder = match Builder::open(self.io.as_ref(), &self.name, id) {
            Ok(builder) => builder,
            Err(error) => {
                self.io.delete(&Segment::name(&self.name, id)).ok();
                return Err(error);
            }
        };
        state.jobs.insert(
            0,
            Job {
                inputs,
                total,
                oldest,
                ranges,
                builder,
                after: None,
                read: 0,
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
        let id = state.jobs[index].builder.id();
        let sliced = self.slice_job(state, index, budget);
        if sliced.is_err() {
            self.io.delete(&Segment::name(&self.name, id)).ok();
        }
        sliced
    }

    /// [`Self::slice`], with the merge taken out of those under way: it goes back unless it
    /// finished or failed.
    fn slice_job(
        &self,
        state: &mut State,
        index: usize,
        budget: usize,
    ) -> Result<(usize, bool), Error> {
        let mut job = state.jobs.remove(index);
        let mut written: usize = 0;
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
            let shadows = members.iter().map(|segment| segment.ranges()).collect();
            let mut merged = Merge::new(sources, shadows, false);
            loop {
                let Some(entry) = merged.next() else {
                    if job.after.is_none() {
                        job.after.clone_from(&resume);
                    }
                    job.exhausted = true;
                    break true;
                };
                let entry = entry?;
                let (key, value) = (entry.key(), entry.value());
                // An entry past the budget is left for the next slice, which resumes after the
                // last key written; a slice always writes one, so a large entry still advances.
                let cost = key.len() + value.map_or(0, <[u8]>::len) + 9;
                if written > 0 && written.saturating_add(cost) > budget {
                    if job.after.is_none() {
                        job.after.clone_from(&resume);
                    }
                    break false;
                }
                if !(job.oldest && value.is_none()) {
                    job.builder.push(key, value)?;
                }
                written += cost;
                job.read += cost as u64;
                job.after = Some(key.to_vec());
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
            frozen: state.manifest.frozen,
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
        while Self::merging(state) {
            self.advance(state, usize::MAX)?;
        }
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
        if !state.memtable.is_empty() || state.frozen.is_some() {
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
            frozen: None,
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
        let held = |held: &Held| match held {
            Held::Value(value) => value.len(),
            Held::At(_) => std::mem::size_of::<Place>(),
        };
        Ok(Memory {
            memtable: state.memtable.bytes(held)
                + state
                    .frozen
                    .as_ref()
                    .map_or(0, |frozen| frozen.memtable.bytes(held)),
            cache: self.cache.bytes(),
            indexes: state.segments.iter().map(Segment::index_bytes).sum(),
        })
    }

    /// Segment blocks the engine has decoded since it opened, from a read or a cache miss alike.
    #[cfg(feature = "testkit")]
    pub fn decoded(&self) -> usize {
        self.cache.blocks()
    }

    /// Where the bytes of the engine's files go.
    #[cfg(feature = "testkit")]
    pub fn stored(&self) -> Result<Stored, Error> {
        let state = self.state()?;
        let mut stored = Stored {
            log: state.log.size() + state.frozen.as_ref().map_or(0, |frozen| frozen.log.size()),
            ..Stored::default()
        };
        for segment in &state.segments {
            segment.stored(&mut stored)?;
        }
        drop(state);
        let mut live = 0;
        self.visit_over(
            &Layer::default(),
            Bound::Unbounded,
            Bound::Unbounded,
            Order::Asc,
            usize::MAX,
            &mut |_, _| live += 1,
        )?;
        stored.live = live;
        Ok(stored)
    }

    /// The files the engine keeps: its manifest, its current log, and the segments the manifest
    /// names.
    pub fn files(&self) -> Result<Vec<String>, Error> {
        let state = self.state()?;
        let mut files = vec![
            format!("{}.manifest", self.name),
            Log::name(&self.name, state.manifest.generation),
        ];
        if let Some(frozen) = &state.frozen {
            files.push(Log::name(&self.name, frozen.generation));
        }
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
        let done = self
            .fold(&mut state)
            .and_then(|()| self.compact(&mut state));
        match done {
            Ok(()) => {
                state.retry = 0;
                state.debt = 0;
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

    /// Folds every log: the frozen one's fold to its end, then the current one whole, finishing
    /// the merges under way first when the file bound holds a fold back.
    fn fold(&self, state: &mut State) -> Result<(), Error> {
        self.folded(state)?;
        if state.memtable.is_empty() {
            return Ok(());
        }
        self.freeze(state)?;
        self.folded(state)
    }

    fn folded(&self, state: &mut State) -> Result<(), Error> {
        loop {
            match self.fold_step(state, usize::MAX)?.1 {
                Progress::Done => return Ok(()),
                Progress::Held => self.compact(state)?,
                Progress::Pending => {}
            }
        }
    }

    /// A fresh, empty log file: a crash after an earlier fold or freeze wrote this generation but
    /// before it published leaves the file behind, and the new log starts empty whatever it held.
    fn fresh(io: &dyn Io, name: &str) -> Result<(), Error> {
        let file = io.open(name)?;
        file.truncate(0)?;
        file.sync().map_err(|_| Error::Indeterminate)
    }

    /// Freezes the log for a sliced fold: syncs it, starts the next log, and publishes a manifest
    /// naming both, so later commits land in the next log while the frozen one is folded.
    fn freeze(&self, state: &mut State) -> Result<(), Error> {
        let io = self.io.as_ref();
        state.log.sync()?;
        let generation = state.manifest.generation + 1;
        let name = Log::name(&self.name, generation);
        let next = Manifest {
            version: state.manifest.version + 1,
            generation,
            first: state.log.next(),
            frozen: Some((state.manifest.generation, state.manifest.first)),
            segments: state.manifest.segments.clone(),
        };
        if let Err(error) = Self::fresh(io, &name).and_then(|()| state.slots.publish(&next)) {
            // A published manifest would name an empty log a reopen recreates, so the file is
            // freed unless the publish left the store unknown.
            if error != Error::Indeterminate {
                io.delete(&name).ok();
            }
            return Err(error);
        }
        let (log, _) = Log::open(io, &name, next.first)?;
        let retired = std::mem::replace(&mut state.manifest, next);
        state.frozen = Some(Frozen {
            log: std::mem::replace(&mut state.log, log),
            memtable: std::mem::take(&mut state.memtable),
            generation: retired.generation,
            fold: None,
        });
        Ok(())
    }

    /// Writes up to about `budget` bytes of the frozen log's fold, starting one when none is under
    /// way; once the segment is whole, publishes it in the frozen log's place and deletes that
    /// log. Answers the work done and where the fold stands. A failed fold deletes its segment
    /// and starts over at the next step.
    fn fold_step(&self, state: &mut State, budget: usize) -> Result<(usize, Progress), Error> {
        let Some(mut frozen) = state.frozen.take() else {
            return Ok((0, Progress::Done));
        };
        if frozen.fold.is_none() && self.held(state) {
            state.frozen = Some(frozen);
            return Ok((0, Progress::Held));
        }
        let mut sliced = self.fold_slice(state, &mut frozen, budget);
        if let Ok((_, Some(segment))) = &sliced {
            let next = Manifest {
                version: state.manifest.version + 1,
                generation: state.manifest.generation,
                first: state.manifest.first,
                frozen: None,
                segments: std::iter::once(segment.id)
                    .chain(state.manifest.segments.iter().copied())
                    .collect(),
            };
            if let Err(error) = state.slots.publish(&next) {
                if error != Error::Indeterminate {
                    self.io.delete(&Segment::name(&self.name, segment.id)).ok();
                }
                sliced = Err(error);
            } else {
                state.manifest = next;
            }
        }
        match sliced {
            Ok((work, Some(segment))) => {
                state.segments.insert(0, segment);
                self.io.delete(&Log::name(&self.name, frozen.generation))?;
                Ok((work, Progress::Done))
            }
            Ok((work, None)) => {
                state.frozen = Some(frozen);
                Ok((work, Progress::Pending))
            }
            Err(error) => {
                if let Some(fold) = frozen.fold.take() {
                    if error != Error::Indeterminate {
                        self.io
                            .delete(&Segment::name(&self.name, fold.builder.id()))
                            .ok();
                    }
                }
                state.frozen = Some(frozen);
                Err(error)
            }
        }
    }

    fn fold_slice(
        &self,
        state: &mut State,
        frozen: &mut Frozen,
        budget: usize,
    ) -> Result<(usize, Option<Segment>), Error> {
        if frozen.fold.is_none() {
            let id = state.next;
            state.next += 1;
            let builder = match Builder::open(self.io.as_ref(), &self.name, id) {
                Ok(builder) => builder,
                Err(error) => {
                    self.io.delete(&Segment::name(&self.name, id)).ok();
                    return Err(error);
                }
            };
            frozen.fold = Some(Fold {
                builder,
                after: None,
                read: 0,
                exhausted: false,
            });
        }
        let Frozen {
            log,
            memtable,
            fold: slot,
            ..
        } = frozen;
        let Some(fold) = slot.as_mut() else {
            return Ok((0, None));
        };
        let mut work: usize = 0;
        if !fold.exhausted {
            let lower = fold
                .after
                .as_deref()
                .map_or(Bound::Unbounded, Bound::Excluded);
            let mut last = None;
            let mut exhausted = true;
            for (key, held) in memtable.points.range::<[u8], _>((lower, Bound::Unbounded)) {
                let size = held.as_ref().map_or(0, |held| match held {
                    Held::Value(value) => value.len(),
                    Held::At(place) => place.len as usize,
                });
                let cost = key.len() + size + 9;
                if work > 0 && work.saturating_add(cost) > budget {
                    exhausted = false;
                    break;
                }
                let value = held.as_ref().map(|held| log.read(held)).transpose()?;
                fold.builder.push(key, value.as_deref())?;
                work += cost;
                fold.read += cost as u64;
                last = Some(key);
            }
            if let Some(last) = last {
                fold.after = Some(last.clone());
            }
            fold.exhausted = exhausted;
            if !exhausted {
                return Ok((work, None));
            }
        }
        let (sealed, whole) = fold
            .builder
            .seal(&memtable.ranges, budget.saturating_sub(work))?;
        work += sealed;
        if !whole {
            return Ok((work, None));
        }
        match slot.take() {
            Some(fold) => Ok((work, Some(fold.builder.finish(&self.cache)?))),
            None => Ok((work, None)),
        }
    }

    /// The newest segments to merge: the longest newest run whose work reaches half the next older
    /// segment's, when that is at least two. Afterwards every segment holds more than twice the
    /// bytes of all newer ones together, so a store keeps at most log3(bytes / fold) + 1 segments
    /// whatever the sizes of its folds, and rewrites each byte about as often. A run must only
    /// reach half: one that had to reach the whole would never merge a fold slightly smaller than
    /// the one before, and a store of shrinking folds would keep one segment per fold.
    fn tier(segments: &[Segment]) -> Option<std::ops::Range<usize>> {
        let mut total = segments.first()?.work;
        let mut end = 1;
        while let Some(older) = segments.get(end) {
            if total.saturating_mul(2) < older.work {
                break;
            }
            total += older.work;
            end += 1;
        }
        (end >= 2).then_some(0..end)
    }

    /// Captures the log's end as the close target, makes every commit to it durable, and
    /// folds the log to it in bounded steps; the engine takes no commit after, and is not used
    /// once closed. A close of a closed engine does nothing.
    pub fn close(&self) -> Result<(), Error> {
        let maintenance = self.maintenance();
        maintenance.close()?;
        let budget = usize::try_from(self.options.backlog / 16).unwrap_or(usize::MAX);
        while maintenance.read()?.phase != Phase::Closed {
            maintenance.step(budget.max(1))?;
        }
        Ok(())
    }

    /// Captures the close target and syncs the log to it: answers the target, or the one an
    /// earlier close captured.
    pub(crate) fn close_capture(state: &mut State) -> Result<(u64, u64), Error> {
        if let Phase::Closing { target } = state.phase {
            return Ok(target);
        }
        let target = (state.manifest.generation, state.log.next());
        let synced = state.log.sync();
        if synced.is_err() {
            state.ended = true;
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

    pub(crate) fn options(&self) -> Options {
        self.options
    }
}

/// Where a frozen log's fold stands after a slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Progress {
    /// No frozen log remains.
    Done,
    /// The fold is under way.
    Pending,
    /// The file bound holds the fold back until the merges under way finish.
    Held,
}

/// Entries a batched read steps a memtable walk forward before it seeks instead.
const STEPS: usize = 8;

/// A batched read's place in one memtable: the entries at and after the last key it looked up.
struct Walk<'a> {
    layer: &'a Layer<Held>,
    log: &'a Log,
    cursor: Option<Peekable<btree_map::Range<'a, Vec<u8>, Option<Held>>>>,
}

impl<'a> Walk<'a> {
    fn new(layer: &'a Layer<Held>, log: &'a Log) -> Self {
        Self {
            layer,
            log,
            cursor: None,
        }
    }

    /// What the memtable holds for `key`: `Some(None)` when it deletes it, `None` when it says
    /// nothing. A key `ascending` past the last one walks on from it, within `STEPS` entries.
    #[expect(
        clippy::option_option,
        reason = "a layer that deletes a key and one that says nothing of it differ"
    )]
    fn find(&mut self, key: &[u8], ascending: bool, seeks: &mut usize) -> Option<Option<&'a Held>> {
        let points = &self.layer.points;
        if !points.is_empty() {
            let seek = |seeks: &mut usize| {
                *seeks += 1;
                points
                    .range::<[u8], _>((Bound::Included(key), Bound::Unbounded))
                    .peekable()
            };
            let mut cursor = match self.cursor.take() {
                Some(cursor) if ascending => cursor,
                _ => seek(seeks),
            };
            let mut steps = 0;
            while cursor.peek().is_some_and(|(held, _)| held.as_slice() < key) {
                if steps == STEPS {
                    cursor = seek(seeks);
                    break;
                }
                cursor.next();
                steps += 1;
            }
            let hit = cursor
                .peek()
                .filter(|(held, _)| held.as_slice() == key)
                .map(|(_, value)| value.as_ref());
            self.cursor = Some(cursor);
            if hit.is_some() {
                return hit;
            }
        }
        self.layer.ranges.covers(key).then_some(None)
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

    /// Hands the live value of `key` to `visit`, borrowed from the transaction, the memtable or
    /// a cached block; answers whether there was one.
    pub fn read_with(&self, key: &[u8], visit: &mut dyn FnMut(&[u8])) -> Result<bool, Error> {
        match self.overlay.points.get(key) {
            Some(Some(value)) => {
                visit(value);
                Ok(true)
            }
            Some(None) => Ok(false),
            None if self.overlay.ranges.covers(key) => Ok(false),
            None => self.engine.read_with(key, visit),
        }
    }

    /// Hands the live value of each of `keys` to `visit` with its position among them; keys in
    /// ascending order share lookups. Answers the seeks the engine made.
    pub fn read_many(
        &self,
        keys: &[&[u8]],
        visit: &mut dyn FnMut(usize, &[u8]),
    ) -> Result<usize, Error> {
        self.engine.read_many(&self.overlay, keys, visit)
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

    /// Hands up to `limit` live entries within the bounds to `visit`, in `order`, borrowed from
    /// the transaction, the memtable or a cached block: the caller copies what it keeps.
    pub fn visit(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: Order,
        limit: usize,
        visit: &mut dyn FnMut(&[u8], &[u8]),
    ) -> Result<(), Error> {
        self.engine
            .visit_over(&self.overlay, lower, upper, order, limit, visit)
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
    sources: Vec<Source<'a>>,
    /// Each source's next entry, once read: `None` before the first read and past the last.
    heads: Vec<Option<Item<'a>>>,
    /// Whether each source's head was read, so an exhausted source is not read again.
    started: Vec<bool>,
    /// Each source's range deletions, which hide what later sources hold.
    shadows: Vec<&'a Ranges>,
    descending: bool,
}

impl<'a> Merge<'a> {
    fn new(sources: Vec<Source<'a>>, shadows: Vec<&'a Ranges>, descending: bool) -> Self {
        let count = sources.len();
        Self {
            sources,
            heads: (0..count).map(|_| None).collect(),
            started: vec![false; count],
            shadows,
            descending,
        }
    }

    /// Reads the next entry of source `index` into its head.
    fn advance(&mut self, index: usize) -> Result<(), Error> {
        self.started[index] = true;
        self.heads[index] = self.sources[index].next().transpose()?;
        Ok(())
    }
}

impl<'a> Iterator for Merge<'a> {
    type Item = Result<Item<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            for index in 0..self.sources.len() {
                if !self.started[index] {
                    if let Err(error) = self.advance(index) {
                        return Some(Err(error));
                    }
                }
            }
            let mut best: Option<usize> = None;
            for (index, head) in self.heads.iter().enumerate() {
                let Some(item) = head else { continue };
                let better = best.is_none_or(|current| {
                    let held = self.heads[current].as_ref().map_or(&[][..], Item::key);
                    if self.descending {
                        item.key() > held
                    } else {
                        item.key() < held
                    }
                });
                if better {
                    best = Some(index);
                }
            }
            let winner = best?;
            let item = self.heads[winner].take()?;
            self.started[winner] = false;
            for index in winner + 1..self.sources.len() {
                while self.heads[index]
                    .as_ref()
                    .is_some_and(|other| other.key() == item.key())
                {
                    if let Err(error) = self.advance(index) {
                        return Some(Err(error));
                    }
                }
            }
            if !self.shadows[..winner]
                .iter()
                .any(|ranges| ranges.covers(item.key()))
            {
                return Some(Ok(item));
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
                assert!(now.0 > last.0, "a fold published no new version");
            }
            last = now;
        }
        assert!(merges > 0, "no checkpoint merged");
    }
}
