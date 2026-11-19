use std::ops::{Bound, ControlFlow};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::cache::Cache;
use crate::cipher::{Cipher, Key};
use crate::filter;
use crate::frame::{self, Framed, Op};
use crate::log::Log;
use crate::maintenance::{Maintenance, Phase};
use crate::manifest::{Manifest, Slots};
use crate::merge::Merge;
use crate::range::{Layer, Ranges, Shadow};
use crate::segment::{self, Builder, Reader, Segment};
use crate::version::{Hit, Mem, Version, Walk};
use crate::{Error, Io};

/// Bytes of work one maintenance step does at most: one write of the segment its fold or merge
/// builds, so a step's output reaches its file in one write.
pub const STEP: usize = segment::WRITE;

/// Backlogs the logs an open replays stay within: the frozen log's, the next log's up to its
/// backlog, and the room past it in which a commit pays its share of the fold the frozen log
/// still owes.
const REPLAYED: u64 = 3;

/// docs/spec/storage/segments.md, Clear: what a deletion accrues while a clear is under way.
const PACE: u64 = 4;

/// How an engine runs; `Options::default()` is what the store runs with.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Log bytes past which a commit folds the log into a segment, bounding replay and the
    /// memtable.
    pub backlog: u64,
    /// Bytes of segment blocks the engine keeps cached, as they lie in their files.
    pub cache: usize,
    /// Segments and merge outputs past which a fold waits on the merges under way, at least: the
    /// engine raises the bound to three per level of the store, so a fold never waits on a merge
    /// that grows with the store, and keeps it within the files its `Io` can hold beside the
    /// manifest, both logs and a fold's segment.
    pub files: usize,
    /// Files of a fixed pool its owner keeps beside the engine's, which no bound of it counts on.
    pub reserved: usize,
    /// Whether a segment's Bloom filter holds `key`: a key only ever read by range needs none,
    /// and a point read of a key it leaves out searches each segment's blocks without one. A
    /// function of the key's bytes alone, the same for every segment a store holds.
    pub filtered: fn(&[u8]) -> bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            backlog: 8 * 1024 * 1024,
            cache: 32 * 1024 * 1024,
            files: 12,
            reserved: 0,
            filtered: |_| true,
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

/// What a scan hands each live entry to, borrowed: its key and value. It answers whether the
/// scan goes on.
pub type Visit<'v> = dyn FnMut(&[u8], &[u8]) -> ControlFlow<()> + 'v;

/// The writes of one commit, applied together or not at all.
#[derive(Default)]
pub struct Batch {
    ops: Vec<Op>,
}

#[cfg(feature = "bench")]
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
    /// The store's key, which seals every unit it writes.
    cipher: Arc<Cipher>,
    state: Mutex<State>,
    /// The fold and merges under way: only a step takes it, so steps run one at a time. A step
    /// writes its slices holding it alone and takes `state` only to read its inputs and to
    /// publish, so a commit or a wake waits on a publish, never a slice. `work` is always taken
    /// before `state`.
    work: Mutex<Work>,
    /// The version readers pin: the lock is held only to clone or swap the `Arc`, never across
    /// a read, a commit, a maintenance step or the drop of the version a swap replaced.
    current: Mutex<Arc<Version>>,
    /// Whether durability became unknown and the engine answers nothing more.
    ended: AtomicBool,
    /// Entries scans stepped onto, live or deleted (`Engine::steps`).
    steps: AtomicU64,
    /// Point lookups and scans transactions asked of the store (`Engine::counters`).
    operations: AtomicU64,
    /// Deletions and range deletions folds and merges wrote (`Engine::counters`).
    deletions: AtomicU64,
    clears: AtomicU64,
    marked: AtomicU64,
    planned: AtomicU64,
    beside: AtomicU64,
    published: AtomicU64,
}

/// What reads cost: see [`Engine::counters`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub operations: u64,
    pub steps: u64,
    pub hits: u64,
    pub misses: u64,
    /// Entries scans and merges parsed from segment blocks, returned or not.
    pub decoded: u64,
    /// Deletions and range deletions folds and merges wrote into segments.
    pub deletions: u64,
    /// Clears begun (docs/spec/storage/segments.md, Clear).
    pub clears: u64,
    /// Those of them of the keys scans marked.
    pub marked: u64,
    /// Clears whose merge began, those of them beside a merge under way, and those published.
    pub planned: u64,
    pub beside: u64,
    pub published: u64,
}

/// What steps write between publishes: the frozen log's fold and the merges under way, each
/// mirrored in `State` by what a wake reads of it.
#[derive(Default)]
struct Work {
    fold: Option<Job>,
    /// Newest run first, as `State::merges`.
    jobs: Vec<Job>,
}

/// A merge under way: its run's segments, the segment it writes, and the last key written, where
/// the next slice resumes. The run stays contiguous in the manifest, which grows only at its front
/// while the merge runs, and the output is named by no manifest until it is whole. A fold is the
/// merge whose newest source is the frozen memtable, before the newest segments it takes in.
struct Job {
    /// The frozen memtable a fold writes.
    mem: Option<Mem>,
    /// Newest first.
    members: Vec<Arc<Segment>>,
    /// Whether the run reaches the oldest segment, so its deletions go.
    oldest: bool,
    /// A clear's keys, the only ones it reads (docs/spec/storage/segments.md, Clear).
    spans: Option<Ranges>,
    ranges: Ranges,
    /// What each member's scan read ahead, kept from one slice to the next.
    readers: Vec<Reader>,
    builder: Builder,
    after: Option<Vec<u8>>,
    /// Bytes of work the run's entries stand for.
    total: u64,
    /// Bytes of the run's entries read so far.
    read: u64,
    /// Whether every entry of the run is written, leaving the segment's table to write.
    exhausted: bool,
}

impl Job {
    /// Bytes of work the merge has left: its entries', and its segment's table's.
    fn left(&self) -> u64 {
        let entries = if self.exhausted {
            0
        } else {
            self.total.saturating_sub(self.read)
        };
        entries + self.builder.sealing()
    }
}

/// What a wake reads of a merge under way.
struct Run {
    /// The run's newest segment.
    first: u64,
    /// Bytes of work the merge has left, as of its last slice.
    left: u64,
}

/// A log frozen for a fold under way: commits land in the next log while this one's memtable is
/// written into a segment in slices, and reads see it between the two; a close's has none
/// (docs/spec/storage/close.md, Steps).
struct Frozen {
    log: Option<Log>,
    mem: Mem,
    generation: u64,
    /// The newest segments the fold takes in, which its segment replaces.
    taken: usize,
    /// Bytes of work the fold has left, as of its last slice.
    left: u64,
}

pub(crate) struct State {
    /// The current log's writes and deletions, every value resident.
    live: Mem,
    frozen: Option<Frozen>,
    /// Newest first, shared with every version published since the last change to them, so a
    /// commit's publish copies none of them.
    segments: Arc<[Arc<Segment>]>,
    /// Segments a merge replaced that a pinned version may still read: each file goes once
    /// nothing but this list holds it.
    retired: Vec<Arc<Segment>>,
    /// The stamp of the last operation applied: each operation of a commit takes the next.
    stamp: u64,
    pub(crate) log: Log,
    /// docs/spec/storage/maintenance.md, Recycle: the last folded log's file and generation.
    spare: Option<(u64, Log)>,
    slots: Slots,
    pub(crate) manifest: Manifest,
    pub(crate) ended: bool,
    /// Whether maintenance a commit paid failed: no commit pays again until a step has run, which
    /// surfaces the failure or gets past it.
    failed: bool,
    /// Work commits accrued and maintenance has not yet done, never more than the work owed: each
    /// commit accrues the share of the owed work not yet accrued that its bytes take of the room
    /// left before its log reaches the backlog.
    pub(crate) debt: u64,
    pub(crate) phase: Phase,
    /// Whether a step the machine asked for has not run yet: at most one is outstanding.
    pub(crate) stepping: bool,
    /// Merges under way on disjoint runs, newest run first: `Work::jobs`, as a wake reads them.
    merges: Vec<Run>,
    clear: Clear,
    /// docs/spec/storage/segments.md, Clear: the keys scans marked, the most one wasted there.
    marked: Ranges,
    wasted: u64,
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

    /// Whether `io` holds a store named `name`: the file of its manifest, which a delete takes
    /// first.
    pub fn holds(io: &dyn Io, name: &str) -> Result<bool, Error> {
        io.has(&format!("{name}.manifest"))
    }

    /// Opens the store named `name`: its newest manifest, the segments it names, and the valid
    /// prefix of its log, under the bench's one key.
    #[cfg(feature = "bench")]
    pub fn open(io: Arc<dyn Io>, name: &str) -> Result<Self, Error> {
        Self::open_with(io, name, Options::default(), &crate::cipher::bench())
    }

    /// The manifest of the store named `name` and the cipher it is sealed under, a new store's
    /// first manifest published (docs/spec/storage/cipher.md, Store).
    fn keyed(io: &dyn Io, name: &str, key: &Key) -> Result<(Slots, Manifest, Arc<Cipher>), Error> {
        let mut cipher = Cipher::new(key);
        // Files a crash left that the newest manifest does not name go before any file is opened
        // or created: in a pool of fixed size they could otherwise hold every slot.
        Self::collect(io, name, &Slots::newest(io, name, &cipher)?);
        let (slots, mut manifest) = Slots::open(io, name, &cipher)?;
        if manifest.version == 0 {
            manifest.version = 1;
            manifest.store = cipher.fresh();
            slots.publish(&manifest, &cipher)?;
        }
        cipher.bind(manifest.store);
        Ok((slots, manifest, Arc::new(cipher)))
    }

    /// Opens the store named `name` to run by `options`, sealed under `key`. A store whose
    /// manifest `key` does not open is refused, corrupt, before any other file is read.
    pub fn open_with(
        io: Arc<dyn Io>,
        name: &str,
        options: Options,
        key: &Key,
    ) -> Result<Self, Error> {
        let (slots, manifest, cipher) = Self::keyed(io.as_ref(), name, key)?;
        let cache = Arc::new(Cache::new(options.cache));
        let segments = manifest
            .segments
            .iter()
            .map(|id| Segment::open(io.as_ref(), name, *id, &cache, &cipher).map(Arc::new))
            .collect::<Result<Arc<[_]>, _>>()?;
        let mut stamp = 0;
        let frozen = manifest
            .frozen
            .map(|(generation, first)| {
                let mut mem = Mem::default();
                Log::open(
                    io.as_ref(),
                    &Log::name(name, generation),
                    first,
                    &cipher,
                    &mut |op| {
                        Self::replay(&mut mem, op, &mut stamp);
                    },
                )
                .map(|log| Frozen {
                    left: mem.memtable.work(),
                    log: Some(log),
                    mem,
                    generation,
                    taken: 0,
                })
            })
            .transpose()?;
        let mut live = Mem::default();
        let mut log = Log::open(
            io.as_ref(),
            &Log::name(name, manifest.generation),
            manifest.first,
            &cipher,
            &mut |op| Self::replay(&mut live, op, &mut stamp),
        )?;
        if let Some(frozen) = frozen.as_ref().and_then(|frozen| frozen.log.as_ref()) {
            log.inherit(frozen);
        }
        let next = manifest
            .segments
            .iter()
            .max()
            .map_or(1, |newest| newest + 1);
        let state = State {
            live,
            frozen,
            segments,
            retired: Vec::new(),
            stamp,
            log,
            spare: None,
            slots,
            manifest,
            ended: false,
            failed: false,
            debt: 0,
            phase: Phase::Open,
            stepping: false,
            merges: Vec::new(),
            clear: Clear::Idle,
            marked: Ranges::default(),
            wasted: 0,
            next,
            commits: 0,
        };
        let current = Mutex::new(Arc::new(Self::captured(&state, options.filtered)));
        Ok(Self {
            name: name.to_owned(),
            options,
            cache,
            cipher,
            state: Mutex::new(state),
            work: Mutex::new(Work::default()),
            current,
            ended: AtomicBool::new(false),
            steps: AtomicU64::new(0),
            deletions: AtomicU64::new(0),
            clears: AtomicU64::new(0),
            marked: AtomicU64::new(0),
            planned: AtomicU64::new(0),
            beside: AtomicU64::new(0),
            published: AtomicU64::new(0),
            operations: AtomicU64::new(0),
            io,
        })
    }

    /// Applies one replayed operation to `mem`, stamped next.
    fn replay(mem: &mut Mem, op: Framed<'_>, stamp: &mut u64) {
        *stamp += 1;
        match op {
            Framed::Write(key, value) => mem.write(key, Some(value), *stamp),
            Framed::Delete(key) => mem.write(key, None, *stamp),
            Framed::Range(lower, upper) => mem.delete_range(lower, upper, *stamp),
        }
    }

    /// What `state` holds, as a version readers pin.
    fn captured(state: &State, filtered: fn(&[u8]) -> bool) -> Version {
        Version {
            filtered,
            live: state.live.clone(),
            frozen: state.frozen.as_ref().map(|frozen| frozen.mem.clone()),
            segments: Arc::clone(&state.segments),
            stamp: state.stamp,
            commits: state.commits,
            closed: state.phase == Phase::Closed,
        }
    }

    /// Publishes what `state` holds to readers, and lets go of each replaced segment no pinned
    /// version still reads.
    fn publish(&self, state: &mut State) {
        let version = Arc::new(Self::captured(state, self.options.filtered));
        // The replaced version may hold the last reference to a folded memtable: it is dropped
        // after the pin's lock is released, and before the sweep counts the segments it held.
        let replaced = std::mem::replace(
            &mut *self.current.lock().unwrap_or_else(PoisonError::into_inner),
            version,
        );
        drop(replaced);
        self.sweep(state);
    }

    /// Lets go of each replaced segment no pinned version still reads.
    #[expect(
        clippy::unused_result_ok,
        reason = "a file left behind is one no manifest names, which the next open's collection \
            deletes"
    )]
    fn sweep(&self, state: &mut State) {
        let io = self.io.as_ref();
        let cache = &self.cache;
        let name = &self.name;
        state.retired.retain(|segment| {
            if Arc::strong_count(segment) > 1 {
                return true;
            }
            io.retire(&Segment::name(name, segment.id)).ok();
            cache.delete(segment.id);
            false
        });
    }

    /// Ends the engine: durability became unknown, and nothing answers after.
    fn end(&self, state: &mut State) {
        state.ended = true;
        self.ended.store(true, Ordering::Release);
    }

    /// The version a reader reads, pinned: it stands whatever commits or steps follow.
    pub(crate) fn pin(&self) -> Result<Arc<Version>, Error> {
        if self.ended.load(Ordering::Acquire) {
            return Err(Error::Ended);
        }
        let version = Arc::clone(&self.current.lock().unwrap_or_else(PoisonError::into_inner));
        if version.closed {
            return Err(Error::Closing);
        }
        Ok(version)
    }

    /// Deletes every segment and log of the store that `manifest` does not name: what a crash
    /// between a publish and its deletes, or during a fold or merge, left behind. A pool of
    /// files holds a fixed number, so each would otherwise hold a slot for good. A delete that
    /// fails leaves its file for the next open.
    #[expect(
        clippy::unused_result_ok,
        reason = "a file left behind is one no manifest names, which the next open's collection \
            deletes"
    )]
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

    /// The engine's version: it moves with every commit and nothing else, so two reads under one
    /// version read one state. Folds and merges move no value and leave it.
    pub fn version(&self) -> Result<u64, Error> {
        Ok(self.pin()?.commits)
    }

    /// The live value of `key` in `version`, copied once: from the memtable straight into the
    /// value answered, or from a segment's block.
    fn owned(version: &Version, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        let mut value = Vec::new();
        let mut found = None;
        Ok(
            match version.lookup(key, Admit::Cache, &mut value, &mut |held| {
                found = Some(held.to_vec());
            })? {
                Hit::Copied => Some(value),
                Hit::Visited => found,
                Hit::Missing => None,
            },
        )
    }

    /// What reads cost so far, as plain integers: lookups and scans asked, entries scans stepped
    /// onto, the segment blocks reads found cached or decoded from a file, the entries scans and
    /// merges parsed from blocks, and the deletions folds and merges wrote.
    pub fn counters(&self) -> Counters {
        let (hits, misses, decoded) = self.cache.counts();
        Counters {
            operations: self.operations.load(Ordering::Relaxed),
            steps: self.steps(),
            hits,
            misses,
            decoded,
            deletions: self.deletions.load(Ordering::Relaxed),
            clears: self.clears.load(Ordering::Relaxed),
            marked: self.marked.load(Ordering::Relaxed),
            planned: self.planned.load(Ordering::Relaxed),
            beside: self.beside.load(Ordering::Relaxed),
            published: self.published.load(Ordering::Relaxed),
        }
    }

    /// Bytes the engine holds in memory beside its files: its memtables' chunks and the blocks it
    /// caches, each within its budget (`Options`), and its open segments' tables, which grow with
    /// the keys stored, in that order.
    pub fn resident(&self) -> Result<[u64; 3], Error> {
        let state = self.state()?;
        let frozen = state
            .frozen
            .as_ref()
            .map_or_default(|frozen| frozen.mem.memtable.bytes());
        let tables: usize = state
            .segments
            .iter()
            .chain(&state.retired)
            .map(|segment| segment.table())
            .sum();
        let bytes = |bytes: usize| u64::try_from(bytes).unwrap_or(u64::MAX);
        Ok([
            bytes(state.live.memtable.bytes() + frozen),
            bytes(self.cache.bytes()),
            bytes(tables),
        ])
    }

    #[cfg(feature = "bench")]
    pub fn logs(&self) -> Result<[u64; 2], Error> {
        let state = self.state()?;
        let frozen = state
            .frozen
            .as_ref()
            .and_then(|frozen| frozen.log.as_ref())
            .map_or_default(Log::size);
        Ok([state.log.size(), frozen])
    }

    /// The store's key, which the store's arenas seal their records under.
    #[must_use]
    pub const fn cipher(&self) -> &Arc<Cipher> {
        &self.cipher
    }

    /// Entries every scan so far stepped onto, deletions included: a scan's cost, which grows
    /// with the deletions it steps over until a merge drops them, counted for the store's gates.
    pub fn steps(&self) -> u64 {
        self.steps.load(Ordering::Relaxed)
    }

    /// A transaction over the engine: its reads see its own writes, and its commit is one frame.
    #[must_use]
    pub fn transaction(self: &Arc<Self>) -> Transaction {
        Transaction {
            engine: Arc::clone(self),
            overlay: Layer::default(),
            pinned: None,
        }
    }

    /// A transaction whose every read answers from the engine's current version, whatever
    /// commits or steps follow: one state, read on any thread without the engine's lock.
    pub fn snapshot(self: &Arc<Self>) -> Result<Transaction, Error> {
        Ok(Transaction {
            engine: Arc::clone(self),
            overlay: Layer::default(),
            pinned: Some(self.pin()?),
        })
    }

    /// Appends the batch as one frame; a durable commit returns only once the frame is synced.
    /// A commit does no maintenance, unless its log is past its backlog while that log's fold or
    /// the step that freezes it is still owed: then it pays at once its share of that fold against
    /// the room left before the logs an open replays reach `REPLAYED` backlogs.
    pub fn commit(&self, batch: Batch, durable: bool) -> Result<(), Error> {
        let Some(budget) = self.append(batch, durable)? else {
            return Ok(());
        };
        let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        let paid = self.run(&mut work, budget);
        let Ok(mut state) = self.state() else {
            return Ok(());
        };
        // The commit is done once its frame landed: maintenance that fails after it never
        // becomes the commit's error. One that leaves durability unknown ends the engine; any
        // other is left to the next step, which retries it and surfaces it.
        match paid {
            Ok(done) => state.debt = state.debt.saturating_sub(done as u64),
            Err(Error::Indeterminate) => self.end(&mut state),
            Err(_) => {
                self.abandon(&mut work, &mut state);
                state.failed = true;
            }
        }
        self.sweep(&mut state);
        Ok(())
    }

    /// [`Self::commit`] under the state lock: appends the frame, applies it to the memtable and
    /// accrues the commit's quota, the share of the work owed that its bytes take of the room left
    /// before the log reaches its backlog, recalculated at every commit as
    /// `tigerbeetle/src/lsm/compaction.zig` paces compaction (values remaining over beats
    /// remaining), so the work owed is accrued by the time the log reaches its backlog and no
    /// commit owes the late rest at once. Answers the budget the commit pays at once, if any.
    fn append(&self, batch: Batch, durable: bool) -> Result<Option<usize>, Error> {
        let size = frame::size(&batch.ops)?;
        let mut state = self.state()?;
        if state.phase != Phase::Open {
            return Err(Error::Closing);
        }
        // Counted before the append: a failed one may have moved the log.
        state.commits += 1;
        let before = state.log.size();
        let deleted = state.live.memtable.deleted();
        if let Err(error) = state.log.append(&batch.ops, size, durable) {
            if error == Error::Indeterminate {
                self.end(&mut state);
            }
            self.publish(&mut state);
            return Err(error);
        }
        for op in &batch.ops {
            state.stamp += 1;
            let stamp = state.stamp;
            match op {
                Op::Write(key, value) => state.live.write(key, Some(value), stamp),
                Op::Delete(key) => state.live.write(key, None, stamp),
                Op::Range(lower, upper) => state.live.delete_range(lower, upper, stamp),
            }
        }
        drop(batch);
        let appended = state.log.size().saturating_sub(before);
        let owed = Self::owed(&state);
        let accrued = state.debt.min(owed);
        let room = self.options.backlog.saturating_sub(before);
        let fresh = state.live.memtable.deleted().saturating_sub(deleted);
        let paced = if fresh > 0 && state.clear != Clear::Idle {
            fresh.saturating_mul(Self::stored(&state).mean().saturating_mul(PACE))
        } else {
            0
        };
        state.debt = accrued
            + Self::share(owed - accrued, appended, room)
                .max(paced)
                .min(owed - accrued);
        let pay = if state.log.size() <= self.options.backlog || state.failed {
            None
        } else if let Some(frozen) = &state.frozen {
            let frozen = frozen.log.as_ref().map_or_default(Log::size);
            let room = (REPLAYED * self.options.backlog).saturating_sub(frozen + before);
            Some(Self::share(self.due(&state), appended, room)).filter(|pay| *pay > 0)
        } else {
            // The step that freezes the log is queued behind this commit: it freezes it now.
            state.stepping.then_some(0)
        };
        self.publish(&mut state);
        Ok(pay.map(|pay| usize::try_from(pay).unwrap_or(usize::MAX)))
    }

    /// The share of `work` that `part` bytes take of `room`, rounded down: all of it once they
    /// fill the room.
    fn share(work: u64, part: u64, room: u64) -> u64 {
        if part >= room {
            return work;
        }
        u64::try_from(u128::from(work) * u128::from(part) / u128::from(room)).unwrap_or(work)
    }

    /// One bounded step of about `budget` bytes of work, or of the debt when that is more, up to
    /// the most a step does, so steps keep pace with commits queued ahead of them: the log's
    /// zeros when it calls for them, then fold and merge work with what the budget leaves. It
    /// writes the zeros under the state lock, so no frame lands among them, and the rest holding
    /// only the work lock, taking the state lock to read what it slices and to publish what it
    /// finished.
    pub(crate) fn step(&self, budget: usize) -> Result<Step, Error> {
        let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        let (phase, budget, reserved) = {
            let mut state = self.state()?;
            state.stepping = false;
            state.failed = false;
            let reserved = if Self::reserving(&state) {
                state.log.reserve(STEP)?;
                STEP
            } else {
                0
            };
            let owed = usize::try_from(state.debt).unwrap_or(usize::MAX);
            (state.phase, budget.max(owed.min(STEP)), reserved)
        };
        let stepped = match budget.saturating_sub(reserved) {
            0 => Ok(0),
            left => self.stepped(&mut work, phase, left),
        };
        let mut state = self.state()?;
        let result = match stepped {
            Err(Error::Indeterminate) => {
                self.end(&mut state);
                Err(Error::Indeterminate)
            }
            Err(error) => {
                self.abandon(&mut work, &mut state);
                Err(error)
            }
            Ok(done) => {
                state.debt = state.debt.saturating_sub(done as u64);
                if state.phase != Phase::Open
                    && state.frozen.is_none()
                    && state.live.is_empty()
                    && work.jobs.is_empty()
                {
                    self.abandon(&mut work, &mut state);
                    state.phase = Phase::Closed;
                    state.segments = Arc::new([]);
                    self.publish(&mut state);
                    self.cache.clear();
                }
                Ok(Step {
                    work: done + reserved,
                    remaining: self.pending(&state),
                })
            }
        };
        self.sweep(&mut state);
        result
    }

    /// A host's step: the fold or merges under way or called for. While closing it folds the log
    /// to the close target, finishes the merges under way, and plans one only when the file bound
    /// holds that fold behind: a merge left unfinished would be written again from its start once
    /// the store reopens.
    fn stepped(&self, work: &mut Work, phase: Phase, budget: usize) -> Result<usize, Error> {
        match phase {
            Phase::Closed => Ok(0),
            Phase::Closing { .. } | Phase::Open => self.run(work, budget),
        }
    }

    /// Up to about `budget` bytes of maintenance: the frozen log's fold first, then the merges.
    /// A fold the file bound holds back waits on merges instead of running them all to their end.
    fn run(&self, work: &mut Work, budget: usize) -> Result<usize, Error> {
        let (done, progress) = self.fold_step(work, budget)?;
        if progress == Progress::Pending || done >= budget {
            return Ok(done);
        }
        Ok(done + self.advance(work, budget - done)?)
    }

    /// Bytes of fold and merge work under way or called for. It reads each merge's own total
    /// and the newest run, so it costs the merges under way and the file bound, never the store.
    pub(crate) fn pending(&self, state: &State) -> u64 {
        let called = if state.frozen.is_none() && self.folds(state) {
            state.log.size().max(1)
        } else {
            0
        };
        let reserving = if Self::reserving(state) {
            STEP as u64
        } else {
            0
        };
        called + Self::owed(state) + reserving + u64::from(Self::clearing(state))
    }

    fn stored(state: &State) -> Stored {
        let mems = std::iter::once(&state.live).chain(state.frozen.as_ref().map(|held| &held.mem));
        let mut stored = Stored::default();
        for mem in mems {
            let deleted = mem.memtable.deleted();
            stored.work += mem.memtable.work();
            stored.values += (mem.memtable.len() as u64).saturating_sub(deleted);
            stored.valued += mem
                .memtable
                .work()
                .saturating_sub(mem.memtable.deleted_work());
            stored.deleted += deleted;
        }
        for segment in state.segments.iter() {
            stored.work += segment.work;
            stored.valued += segment.work;
            stored.values += segment.values;
            stored.hidden += segment.hidden;
        }
        stored
    }

    /// docs/spec/storage/segments.md, Clear: whether one is called for, and of every key.
    fn clears(state: &State) -> Option<bool> {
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
    fn clear_due(state: &State) -> bool {
        let beside = match &state.clear {
            Clear::Called(Target::Spans(..)) => true,
            Clear::Called(Target::Whole) => state.merges.is_empty(),
            _ => false,
        };
        beside && state.phase == Phase::Open && state.frozen.is_none()
    }

    fn clear_freezes(state: &State) -> bool {
        matches!(state.clear, Clear::Folding(_)) && state.frozen.is_none()
    }

    /// Answers whether the step freezes the live log for a clear.
    fn clear_begin(&self, state: &mut State) -> bool {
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
    fn mark(&self, walk: Walk) -> Result<(), Error> {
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
    fn reserving(state: &State) -> bool {
        state.phase == Phase::Open && state.log.ahead() < STEP as u64
    }

    /// Bytes of work due by the time the log reaches its backlog: the frozen log's fold and the
    /// merges under way or called for. The fold a log past its backlog calls for is the next
    /// log's commits' to owe.
    fn owed(state: &State) -> u64 {
        Self::folding(state) + Self::merges(state)
    }

    /// Bytes of work the logs an open replays wait on: the frozen log's fold, and while the file
    /// bound holds it back, the merges it waits on.
    fn due(&self, state: &State) -> u64 {
        if state.frozen.is_some() && self.held(state) {
            Self::owed(state)
        } else {
            Self::folding(state)
        }
    }

    /// Bytes of the frozen log's fold left to write.
    fn folding(state: &State) -> u64 {
        state
            .frozen
            .as_ref()
            .map_or_default(|frozen| frozen.left.max(1))
    }

    /// Bytes of the merges under way left to write, and of the merge the segments or a clear call
    /// for.
    fn merges(state: &State) -> u64 {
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
    fn held(&self, state: &State) -> bool {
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
    fn levels(&self, state: &State) -> usize {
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
    fn advance(&self, work: &mut Work, budget: usize) -> Result<usize, Error> {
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
    fn free(state: &State) -> &[Arc<Segment>] {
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
    fn abandon(&self, work: &mut Work, state: &mut State) {
        state.merges.clear();
        Self::recall(state);
        for job in work.jobs.drain(..) {
            self.io
                .retire(&Segment::name(&self.name, job.builder.id()))
                .ok();
            self.cache.delete(job.builder.id());
        }
    }

    fn plan(&self, work: &mut Work) -> Result<(), Error> {
        let (members, oldest, id, target) = {
            let mut state = self.state()?;
            if state.phase != Phase::Open && !self.held(&state) {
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
            state.clear = Clear::Merging(id, target);
        }
        drop(state);
        work.jobs.insert(0, job);
        Ok(())
    }

    /// Calls again for the clear a merge that failed or was dropped was writing.
    fn recall(state: &mut State) {
        if let Clear::Merging(_, target) = std::mem::replace(&mut state.clear, Clear::Idle) {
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
    fn job(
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
        let keys = mem.as_ref().map_or_default(|mem| mem.memtable.len())
            + members.iter().map(|segment| segment.keys()).sum::<usize>();
        let builder = match Builder::open(
            self.io.as_ref(),
            &self.name,
            id,
            keys,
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
        let readers = members.iter().map(|_| Reader::new(sources)).collect();
        let total = mem.as_ref().map_or_default(|mem| mem.memtable.work())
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
            exhausted: false,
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
    fn slice(&self, work: &mut Work, budget: usize) -> Result<(usize, bool), Error> {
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
            Ok((written, true)) => job
                .builder
                .finish(&self.cache)
                .map(|segment| (written, segment, job.members)),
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
            if matches!(state.clear, Clear::Merging(merging, _) if merging == id) {
                state.clear = Clear::Idle;
                self.published.fetch_add(1, Ordering::Relaxed);
            }
            self.publish(&mut state);
            Ok(written)
        });
        published.map(|written| (written, true)).inspect_err(|_| {
            if let Ok(mut state) = self.state() {
                state.merges.remove(0);
                if matches!(state.clear, Clear::Merging(merging, _) if merging == id) {
                    Self::recall(&mut state);
                }
            }
            self.io.retire(&Segment::name(&self.name, id)).ok();
            self.cache.delete(id);
        })
    }

    /// Publishes a finished merge's segment in its run's place: in the manifest, synced, then to
    /// the segments, its run's retired.
    fn splice(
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
    fn insert(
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
    fn slice_job(&self, job: &mut Job, budget: usize) -> Result<(usize, bool), Error> {
        let run = job.members.clone();
        let members: Vec<&Segment> = run.iter().map(|segment| &**segment).collect();
        let version = if job.oldest { None } else { Some(self.pin()?) };
        let older = match version.as_deref() {
            Some(version) => Self::older(version, &run)?,
            None => &[][..],
        };
        let spans = job.spans.take();
        let shadowed = if spans.is_some() { &run[..] } else { older };
        let mut held = vec![None; shadowed.len()];
        let mut slice = Slice {
            budget,
            written: 0,
            last: Vec::new(),
        };
        let finished = job.exhausted || {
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
            job.exhausted = exhausted;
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
        let written = slice.written;
        if !finished {
            return Ok((written, false));
        }
        let (sealed, whole) = job
            .builder
            .seal(&job.ranges, budget.saturating_sub(written))?;
        self.carry(&mut job.builder, &members)?;
        Ok((written + sealed, whole))
    }

    /// Writes the run's entries within `bounds` until the slice's budget is spent, each deletion
    /// kept only if it hides something in `older`; answers whether the bounds are exhausted.
    fn pass(
        &self,
        job: &mut Job,
        members: &[&Segment],
        older: &[Arc<Segment>],
        (lower, upper): (Bound<&[u8]>, Bound<&[u8]>),
        slice: &mut Slice,
    ) -> Result<bool, Error> {
        let mut held = vec![None; older.len()];
        let mut sources = Vec::with_capacity(members.len() + 1);
        let mut shadows: Vec<&dyn Shadow> = Vec::with_capacity(members.len() + 1);
        if let Some(mem) = &job.mem {
            sources.push(mem.source(lower, upper, false, u64::MAX));
            shadows.push(&mem.ranges);
        }
        for (segment, reader) in members.iter().zip(job.readers.iter_mut()) {
            sources.push(segment.range(lower, upper, false, reader, Admit::Pass));
            shadows.push(segment.ranges());
        }
        let mut merged = Merge::new(sources, shadows, false);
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
                self.carry(&mut job.builder, members)?;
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
    fn older<'v>(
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
    fn hidden(
        older: &[Arc<Segment>],
        key: &[u8],
        filtered: fn(&[u8]) -> bool,
        held: &mut [Option<(usize, Arc<segment::Block>)>],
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
    fn fresh(io: &dyn Io, name: &str) -> Result<(), Error> {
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
    fn freeze(&self, state: &mut State, segments: Vec<u64>) -> Result<Option<Frozen>, Error> {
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
            None => Log::open(io, &name, next.first, &self.cipher, &mut |_| {})?,
        };
        log.inherit(&state.log);
        let retired = std::mem::replace(&mut state.manifest, next);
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
    fn folds(&self, state: &State) -> bool {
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
    fn fold_step(&self, work: &mut Work, budget: usize) -> Result<(usize, Progress), Error> {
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
    fn fold_plan(&self, state: &mut State) -> Option<(Mem, Vec<Arc<Segment>>, bool, u64)> {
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
    fn fold_publish(&self, state: &mut State, segment: Segment) -> Result<Option<Frozen>, Error> {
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
    fn tier(weight: u64, older: &[Arc<Segment>], most: u64) -> usize {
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
    fn planned(free: &[Arc<Segment>]) -> Option<usize> {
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

    fn called(state: &State) -> Option<usize> {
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

/// docs/spec/storage/segments.md, Clear: its freeze, then its merge, the segment it writes.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Clear {
    Idle,
    Folding(Target),
    Called(Target),
    Merging(u64, Target),
}

/// docs/spec/storage/segments.md, Clear: every key, or the marked ones and the work wasted there.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Whole,
    Spans(Ranges, u64),
}

#[derive(Default)]
struct Stored {
    work: u64,
    values: u64,
    valued: u64,
    hidden: u64,
    deleted: u64,
}

impl Stored {
    /// docs/spec/storage/segments.md, Clear: what a deletion the logs hold hides.
    const fn mean(&self) -> u64 {
        self.valued / if self.values == 0 { 1 } else { self.values }
    }
}

/// What a merge's slice may write, has written, and the last key it wrote.
struct Slice {
    budget: usize,
    written: usize,
    last: Vec<u8>,
}

/// Where a frozen log's fold stands after a slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Progress {
    /// No fold is under way: no frozen log remains, or the one the step froze is folded from the
    /// next step on.
    Done,
    /// The fold is under way.
    Pending,
    /// The file bound holds the fold back until the merges under way finish.
    Held,
}

/// Writes staged over an engine. Dropping it abandons them.
pub struct Transaction {
    engine: Arc<Engine>,
    overlay: Layer,
    /// The version every read answers from, for a snapshot; otherwise each read pins the
    /// engine's current one.
    pinned: Option<Arc<Version>>,
}

impl Transaction {
    fn version(&self) -> Result<Arc<Version>, Error> {
        match &self.pinned {
            Some(version) => Ok(Arc::clone(version)),
            None => self.engine.pin(),
        }
    }

    pub fn read(&self, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        self.engine.operations.fetch_add(1, Ordering::Relaxed);
        match self.overlay.points.get(key) {
            Some(value) => Ok(value.as_deref().map(<[u8]>::to_vec)),
            None if self.overlay.ranges.covers(key) => Ok(None),
            None => Engine::owned(&*self.version()?, key),
        }
    }

    /// Hands the live value of `key` to `visit`, borrowed from the transaction, the memtable or
    /// a cached block; answers whether there was one.
    #[cfg(feature = "bench")]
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
        self.engine.operations.fetch_add(1, Ordering::Relaxed);
        match self.overlay.points.get(key) {
            Some(Some(value)) => {
                visit(value);
                Ok(true)
            }
            Some(None) => Ok(false),
            None if self.overlay.ranges.covers(key) => Ok(false),
            None => self.version()?.read_with(key, admit, visit),
        }
    }

    /// Hands the live value of each of `keys` to `visit` with its position among them; keys in
    /// ascending order share lookups. Answers the seeks the engine made.
    pub fn read_many(
        &self,
        keys: &[&[u8]],
        visit: &mut dyn FnMut(usize, &[u8]),
    ) -> Result<usize, Error> {
        self.engine
            .operations
            .fetch_add(keys.len() as u64, Ordering::Relaxed);
        self.version()?.read_many(&self.overlay, keys, visit)
    }

    pub fn scan(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: Order,
        limit: usize,
    ) -> Result<Vec<Row>, Error> {
        let mut out = Vec::new();
        self.visit(lower, upper, order, limit, &mut |key, value| {
            out.push((key.to_vec(), value.to_vec()));
            ControlFlow::Continue(())
        })?;
        Ok(out)
    }

    /// Hands up to `limit` live entries within the bounds to `visit`, in `order`, borrowed from
    /// the transaction, the memtable or a cached block, until it breaks: the caller copies what it
    /// keeps.
    pub fn visit(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: Order,
        limit: usize,
        visit: &mut Visit<'_>,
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
        visit: &mut Visit<'_>,
    ) -> Result<(), Error> {
        self.engine.operations.fetch_add(1, Ordering::Relaxed);
        let walk = self.version()?.visit_over(
            &self.overlay,
            (lower, upper),
            order,
            limit,
            admit,
            visit,
        )?;
        self.engine.steps.fetch_add(walk.stepped, Ordering::Relaxed);
        self.engine.mark(walk)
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

    /// Whether it staged a write.
    #[must_use]
    pub fn staged(&self) -> bool {
        !self.overlay.is_empty()
    }

    /// Commits every staged write as one frame; nothing staged commits nothing.
    pub fn commit(self, durable: bool) -> Result<(), Error> {
        if self.overlay.is_empty() {
            return if durable {
                self.engine.flush(false)
            } else {
                Ok(())
            };
        }
        self.engine.commit(
            Batch {
                ops: self.overlay.into_ops(),
            },
            durable,
        )
    }
}
