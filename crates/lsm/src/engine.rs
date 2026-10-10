use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::cache::Cache;
use crate::filter;
use crate::frame::{Item, Op, Source};
use crate::log::Log;
use crate::maintenance::{Maintenance, Phase};
use crate::manifest::{Manifest, Slots};
use crate::memtable::{Held, Memtable, Spot};
use crate::merge::Merge;
use crate::range::{Layer, Ranges};
use crate::segment::{Builder, Reach, Run, Segment};
use crate::{Error, Io};

/// Bytes of fold and merge work a commit pays for each byte it appends, at least: tiering
/// rewrites each byte about log3(bytes / fold) times, so a deeper store pays more.
const PACE: u64 = 8;

/// How an engine runs; `Options::default()` is what the store runs with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Log bytes past which a commit folds the log into a segment, bounding replay and the
    /// memtable.
    pub backlog: u64,
    /// Bytes of decoded segment blocks the engine keeps.
    pub cache: usize,
    /// Segments and merge outputs past which a fold waits on the merges under way, at least: the
    /// engine raises the bound to three per level of the store, so a fold never waits on a merge
    /// that grows with the store, and keeps it within the files its `Io` can hold beside the
    /// manifest, both logs and a fold's segment.
    pub files: usize,
}

impl Options {
    /// Bytes of work one maintenance step does at most: a sixteenth of the backlog, so a fold
    /// spans about sixteen steps.
    #[must_use]
    pub fn step(&self) -> usize {
        usize::try_from(self.backlog / 16)
            .unwrap_or(usize::MAX)
            .max(1)
    }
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
        self.ops.push(Op::Write(
            key.into().into_boxed_slice(),
            value.into().into_boxed_slice(),
        ));
    }

    pub fn delete(&mut self, key: impl Into<Vec<u8>>) {
        self.ops.push(Op::Delete(key.into().into_boxed_slice()));
    }

    /// Deletes every key in `[lower, upper)`, whatever writes before it in the batch staged.
    pub fn delete_range(&mut self, lower: impl Into<Vec<u8>>, upper: impl Into<Vec<u8>>) {
        self.ops.push(Op::Range(
            lower.into().into_boxed_slice(),
            upper.into().into_boxed_slice(),
        ));
    }
}

/// Whether a read keeps the segment blocks it decodes in the block cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    /// The cache keeps them, as reads that come back to them want.
    Cache,
    /// The caller reads these bytes once and in sequence (a file's chunks, an image's): the
    /// cache passes them by, so streaming them evicts nothing reads keep hitting. A block the
    /// cache already holds is still read from it.
    Pass,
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
    memtable: Memtable,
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
    memtable: Memtable,
    frozen: Option<Frozen>,
    /// Newest first.
    segments: Vec<Segment>,
    pub(crate) log: Log,
    slots: Slots,
    pub(crate) manifest: Manifest,
    pub(crate) ended: bool,
    /// Log bytes below which a commit pays no maintenance, after its maintenance failed.
    retry: u64,
    /// Work commits paid for and maintenance has not yet done: the pace per appended byte,
    /// less the fold and merge bytes since written.
    pub(crate) debt: u64,
    pub(crate) phase: Phase,
    /// Whether a step the machine asked for has not run yet: at most one is outstanding.
    pub(crate) stepping: bool,
    /// Merges under way on disjoint runs, newest run first.
    jobs: Vec<Job>,
    /// The id the next segment written takes.
    next: u64,
    /// Commits attempted since open: while it holds, every read answers the same state.
    commits: u64,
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
                commits: 0,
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

    /// The state, for a read: a closed engine has let go of what it held and answers none.
    fn readable(&self) -> Result<MutexGuard<'_, State>, Error> {
        let state = self.state()?;
        if state.phase == Phase::Closed {
            return Err(Error::Closing);
        }
        Ok(state)
    }

    /// The engine's version: it moves with every commit and nothing else, so two reads under one
    /// version read one state. Folds and merges move no value and leave it.
    pub fn version(&self) -> Result<u64, Error> {
        Ok(self.readable()?.commits)
    }

    pub fn read(&self, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        let mut out = None;
        self.read_with(key, Admit::Cache, &mut |value| out = Some(value.to_vec()))?;
        Ok(out)
    }

    /// Hands the live value of `key` to `visit`, borrowed from where the engine keeps it;
    /// answers whether there was one.
    pub(crate) fn read_with(
        &self,
        key: &[u8],
        admit: Admit,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, Error> {
        let state = self.readable()?;
        let frozen = state
            .frozen
            .as_ref()
            .map(|frozen| (&frozen.memtable, &frozen.log));
        for (layer, log) in std::iter::once((&state.memtable, &state.log)).chain(frozen) {
            match layer.get(key) {
                Some(None) => return Ok(false),
                Some(Some(Held::Value(value))) => {
                    visit(value);
                    return Ok(true);
                }
                Some(Some(Held::At(place))) => {
                    visit(&log.read(place)?);
                    return Ok(true);
                }
                None => {}
            }
        }
        let mut live = false;
        let hash = filter::hash(key);
        for segment in &state.segments {
            let held = segment.read(key, hash, admit, &mut |value| {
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
        let state = self.readable()?;
        let mut walks = vec![Walk::new(&state.memtable, &state.log)];
        if let Some(frozen) = &state.frozen {
            walks.push(Walk::new(&frozen.memtable, &frozen.log));
        }
        let mut held: Vec<Option<Run>> = state.segments.iter().map(|_| None).collect();
        let last = keys.last().copied().unwrap_or_default();
        let mut seeks = 0;
        let mut logged = Vec::new();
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
                    Some(Some(Held::At(place))) => {
                        walk.log.read_into(place, &mut logged)?;
                        visit(at, &logged);
                        continue 'keys;
                    }
                    None => {}
                }
            }
            let reach = Reach {
                last,
                remaining: keys.len() - at,
            };
            let hash = filter::hash(key);
            for (segment, block) in state.segments.iter().zip(&mut held) {
                let found =
                    segment.read_near(key, hash, block, reach, &mut seeks, &mut |value| {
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
        self.visit_over(
            overlay,
            (lower, upper),
            order,
            limit,
            Admit::Cache,
            &mut |key, value| {
                out.push((key.to_vec(), value.to_vec()));
            },
        )?;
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
        (lower, upper): (Bound<&[u8]>, Bound<&[u8]>),
        order: Order,
        limit: usize,
        admit: Admit,
        visit: &mut dyn FnMut(&[u8], &[u8]),
    ) -> Result<(), Error> {
        let state = self.readable()?;
        if Self::crossed(lower, upper) {
            return Ok(());
        }
        let descending = order == Order::Desc;
        let mut sources = vec![
            Self::ordered(&overlay.points, lower, upper, descending),
            Self::logged(&state.memtable, &state.log, lower, upper, descending),
        ];
        let mut ranges = vec![&overlay.ranges, &state.memtable.ranges];
        if let Some(frozen) = &state.frozen {
            sources.push(Self::logged(
                &frozen.memtable,
                &frozen.log,
                lower,
                upper,
                descending,
            ));
            ranges.push(&frozen.memtable.ranges);
        }
        let readahead = Segment::readahead(state.segments.len());
        for segment in &state.segments {
            sources.push(segment.range(lower, upper, descending, readahead, admit));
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
        memtable: &'a Memtable,
        log: &'a Log,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
    ) -> Source<'a> {
        Box::new(
            memtable
                .range(lower, upper, descending)
                .map(move |(key, held)| match held {
                    None => Ok(Item::Borrowed(key, None)),
                    Some(Held::Value(value)) => Ok(Item::Borrowed(key, Some(value))),
                    Some(Held::At(place)) => Ok(Item::Logged(key, Some(log.read(place)?))),
                }),
        )
    }

    fn ordered<'a>(
        entries: &'a BTreeMap<Box<[u8]>, Option<Box<[u8]>>>,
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
        // Counted before the append: a failed one may have moved the memtable.
        state.commits += 1;
        let State { log, memtable, .. } = &mut *state;
        let before = log.size();
        let appended = log.append(&batch.ops, memtable, durable);
        // The memtable holds its own copy, so the batch goes before maintenance runs.
        drop(batch);
        if let Err(error) = appended {
            if error == Error::Indeterminate {
                state.ended = true;
            }
            return Err(error);
        }
        let appended = state.log.size().saturating_sub(before);
        let pace = self.pace(&state);
        state.debt = state.debt.saturating_add(appended.saturating_mul(pace));
        // The commit is done once its frame landed: maintenance that fails after it never
        // becomes the commit's error. One that leaves durability unknown ends the engine; any
        // other is retried once the log grows, and surfaces from a maintenance step.
        if state.log.size() >= state.retry {
            match self.pay(&mut state, appended, pace) {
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

    /// A commit's payment toward the work it adds: `pace` bytes of fold and merge for each byte
    /// it appended, twice that while a fold is under way and the log is past its backlog or the
    /// file bound holds the fold back.
    /// A log past its backlog freezes, so its fold runs in these payments rather than whole.
    fn pay(&self, state: &mut State, appended: u64, pace: u64) -> Result<(), Error> {
        let over = state.log.size() > self.options.backlog;
        if over && state.frozen.is_none() {
            self.freeze(state)?;
        }
        let pace = if state.frozen.is_some() && (over || self.held(state)) {
            2 * pace
        } else {
            pace
        };
        let budget = usize::try_from(appended.saturating_mul(pace)).unwrap_or(usize::MAX);
        let work = self.work(state, budget)?;
        state.debt = state.debt.saturating_sub(work as u64);
        Ok(())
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
                    state.segments = Vec::new();
                    self.cache.clear();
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
        let free = Self::free(state);
        let planned =
            Self::tier(free).map_or(0, |run| free[run].iter().map(|segment| segment.work).sum());
        folding + merging + planned
    }

    /// Whether the file bound holds a fold back: the segments and merge outputs reach it and a
    /// merge under way or called for would bring them back under it. Commits pay twice their
    /// pace while it does, and the newest merges run first, so the hold ends soon: the bound
    /// grows with the store's depth.
    fn held(&self, state: &State) -> bool {
        state.segments.len() + state.jobs.len() >= self.bound(state) && Self::merging(state)
    }

    /// The segments and merge outputs a fold may add to: the option's bound, raised to three per
    /// level of the store (its levels, those the folds landing during its largest merge make,
    /// and the merges' outputs), so a fold never waits on a merge that grows with the store; and
    /// within what the files hold beside the manifest, both logs and a fold's segment.
    pub(crate) fn bound(&self, state: &State) -> usize {
        let wanted = self.options.files.max(4 * self.levels(state) + 2);
        self.io
            .capacity()
            .map_or(wanted, |capacity| wanted.min(capacity.saturating_sub(4)))
    }

    /// The levels tiering keeps for what the segments hold, folded a backlog at a time.
    fn levels(&self, state: &State) -> usize {
        let stored: u64 = state.segments.iter().map(|segment| segment.work).sum();
        let folds = (stored / self.options.backlog.max(1)).max(1);
        folds.ilog(3) as usize + 1
    }

    /// Bytes of fold and merge work a commit pays per byte it appends: tiering rewrites each byte
    /// once per level, so the pace keeps twice the levels ahead of it, and `PACE` at least.
    fn pace(&self, state: &State) -> u64 {
        PACE.max(2 * self.levels(state) as u64)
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
            self.cache.delete(job.builder.id());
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
        let keys = members.iter().map(Segment::keys).sum();
        let id = state.next;
        state.next += 1;
        let builder = match Builder::open(self.io.as_ref(), &self.name, id, keys) {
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
            self.cache.delete(id);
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
        let members: Vec<&Segment> = job
            .inputs
            .iter()
            .filter_map(|id| state.segments.iter().find(|segment| segment.id == *id))
            .collect();
        let mut written: usize = 0;
        let finished = job.exhausted || {
            let resume = job.after.take();
            let lower = resume.as_deref().map_or(Bound::Unbounded, Bound::Excluded);
            let readahead = Segment::readahead(members.len());
            let sources = members
                .iter()
                .map(|segment| {
                    segment.range(lower, Bound::Unbounded, false, readahead, Admit::Cache)
                })
                .collect();
            let shadows = members.iter().map(|segment| segment.ranges()).collect();
            let mut merged = Merge::new(sources, shadows, false);
            let mut last = Vec::new();
            let exhausted = loop {
                let Some(entry) = merged.next() else {
                    break true;
                };
                let entry = entry?;
                let (key, value) = (entry.key(), entry.value());
                // An entry past the budget is left for the next slice, which resumes after the
                // last key written; a slice always writes one, so a large entry still advances.
                let cost = key.len() + value.map_or(0, <[u8]>::len) + 9;
                if written > 0 && written.saturating_add(cost) > budget {
                    break false;
                }
                if !(job.oldest && value.is_none()) {
                    job.builder.push(key, value)?;
                    self.carry(&mut job.builder, &members)?;
                }
                written += cost;
                job.read += cost as u64;
                last.clear();
                last.extend_from_slice(key);
            };
            drop(merged);
            job.after = if written > 0 { Some(last) } else { resume };
            job.exhausted = exhausted;
            exhausted
        };
        if !finished {
            state.jobs.insert(index, job);
            return Ok((written, false));
        }
        let (sealed, whole) = job
            .builder
            .seal(&job.ranges, budget.saturating_sub(written))?;
        written += sealed;
        self.carry(&mut job.builder, &members)?;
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

    /// Caches the block a merge just closed when reads kept hitting a block of its inputs that
    /// held the same keys, so the publish that drops the inputs' blocks keeps what reads hit.
    fn carry(&self, builder: &mut Builder, members: &[&Segment]) -> Result<(), Error> {
        let Some((_, first, last)) = builder.closed() else {
            return Ok(());
        };
        if members.iter().any(|segment| segment.hot(first, last)) {
            builder.carry(&self.cache)?;
        }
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
            let builder =
                match Builder::open(self.io.as_ref(), &self.name, id, frozen.memtable.len()) {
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
            let mut logged = Vec::new();
            for (key, held) in memtable.range(lower, Bound::Unbounded, false) {
                let size = held.as_ref().map_or(0, |held| match held {
                    Held::Value(value) => value.len(),
                    Held::At(place) => place.len as usize,
                });
                let cost = key.len() + size + 9;
                if work > 0 && work.saturating_add(cost) > budget {
                    exhausted = false;
                    break;
                }
                match held {
                    None => fold.builder.push(key, None)?,
                    Some(Held::Value(value)) => fold.builder.push(key, Some(value))?,
                    Some(Held::At(place)) => {
                        log.read_into(place, &mut logged)?;
                        fold.builder.push(key, Some(&logged))?;
                    }
                }
                work += cost;
                fold.read += cost as u64;
                last = Some(key);
            }
            if let Some(last) = last {
                fold.after = Some(last.to_vec());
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
    /// folds the log to it in bounded steps; the engine takes no commit after, and once closed
    /// lets go of its segments and cache and answers no read. A close of a closed engine does
    /// nothing.
    pub fn close(&self) -> Result<(), Error> {
        let maintenance = self.maintenance();
        maintenance.close()?;
        let budget = self.options.step();
        while maintenance.read()?.phase != Phase::Closed {
            maintenance.step(budget.max(1))?;
        }
        Ok(())
    }

    /// Ends the engine without making anything durable, for a store that keeps nothing past its
    /// close: lets go of its memtables, segments and cache, and deletes its files, so a store in
    /// memory frees what it held. Later calls answer as after a close.
    pub fn discard(&self) -> Result<(), Error> {
        let mut state = self.state()?;
        self.abandon(&mut state);
        state.phase = Phase::Closed;
        state.memtable = Memtable::default();
        state.frozen = None;
        state.segments = Vec::new();
        self.cache.clear();
        Self::delete(self.io.as_ref(), &self.name)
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

    #[must_use]
    pub fn options(&self) -> Options {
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

/// A batched read's place in one memtable: the entry at or after the last key it looked up.
struct Walk<'a> {
    memtable: &'a Memtable,
    log: &'a Log,
    cursor: Option<Spot>,
    /// Whether the walk has sought yet: before it has, `cursor` is no place.
    placed: bool,
}

impl<'a> Walk<'a> {
    fn new(memtable: &'a Memtable, log: &'a Log) -> Self {
        Self {
            memtable,
            log,
            cursor: None,
            placed: false,
        }
    }

    /// What the memtable holds for `key`: `Some(None)` when it deletes it, `None` when it says
    /// nothing. A key `ascending` past the last one walks on from it, within `STEPS` entries.
    #[expect(
        clippy::option_option,
        reason = "a layer that deletes a key and one that says nothing of it differ"
    )]
    fn find(&mut self, key: &[u8], ascending: bool, seeks: &mut usize) -> Option<Option<Held<'a>>> {
        let memtable = self.memtable;
        if !memtable.is_empty() {
            let seek = |seeks: &mut usize| {
                *seeks += 1;
                memtable.seek(key)
            };
            let mut cursor = if ascending && self.placed {
                self.cursor
            } else {
                seek(seeks)
            };
            let mut steps = 0;
            while let Some(spot) = cursor.filter(|spot| memtable.entry(*spot).0 < key) {
                if steps == STEPS {
                    cursor = seek(seeks);
                    break;
                }
                cursor = memtable.after(spot);
                steps += 1;
            }
            self.cursor = cursor;
            self.placed = true;
            if let Some((held, value)) = cursor.map(|spot| memtable.entry(spot)) {
                if held == key {
                    return Some(value);
                }
            }
        }
        memtable.ranges.covers(key).then_some(None)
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
            Some(value) => Ok(value.map(<[u8]>::into_vec)),
            None => self.engine.read(key),
        }
    }

    /// Hands the live value of `key` to `visit`, borrowed from the transaction, the memtable or
    /// a cached block; answers whether there was one.
    pub fn read_with(&self, key: &[u8], visit: &mut dyn FnMut(&[u8])) -> Result<bool, Error> {
        self.read_as(key, Admit::Cache, visit)
    }

    /// [`Self::read_with`], keeping the blocks it decodes in the cache as `admit` says.
    pub fn read_as(
        &self,
        key: &[u8],
        admit: Admit,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, Error> {
        match self.overlay.points.get(key) {
            Some(Some(value)) => {
                visit(value);
                Ok(true)
            }
            Some(None) => Ok(false),
            None if self.overlay.ranges.covers(key) => Ok(false),
            None => self.engine.read_with(key, admit, visit),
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
        self.visit_as(lower, upper, order, limit, Admit::Cache, visit)
    }

    /// [`Self::visit`], keeping the blocks it decodes in the cache as `admit` says.
    pub fn visit_as(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: Order,
        limit: usize,
        admit: Admit,
        visit: &mut dyn FnMut(&[u8], &[u8]),
    ) -> Result<(), Error> {
        self.engine
            .visit_over(&self.overlay, (lower, upper), order, limit, admit, visit)
    }

    pub fn write(&mut self, key: impl Into<Vec<u8>>, value: impl Into<Vec<u8>>) {
        self.overlay.write(
            key.into().into_boxed_slice(),
            value.into().into_boxed_slice(),
        );
    }

    pub fn delete(&mut self, key: impl Into<Vec<u8>>) {
        self.overlay.delete(key.into().into_boxed_slice());
    }

    /// Deletes every key in `[lower, upper)`, including what the transaction staged there.
    pub fn delete_range(&mut self, lower: impl Into<Vec<u8>>, upper: impl Into<Vec<u8>>) {
        self.overlay.delete_range(
            lower.into().into_boxed_slice(),
            upper.into().into_boxed_slice(),
        );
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
