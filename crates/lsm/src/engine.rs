use std::ops::{Bound, ControlFlow};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::cache::Cache;
use crate::cipher::{Cipher, Key};
use crate::frame::Framed;
use crate::log::{Journal, Log};
use crate::maintenance::Stage;
use crate::manifest::{Manifest, Slots};
use crate::range::Ranges;
use crate::segment::{self, Builder, Lane, Segment};
use crate::staged::{Layer, Savepoint, Staged};
use crate::version::{Mem, Scratch, Version};
use crate::{Error, Io};

mod clear;
mod commit;
mod flush;
mod plan;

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
    ops: Layer,
}

#[cfg(feature = "counters")]
impl Batch {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn write(&mut self, key: impl AsRef<[u8]>, value: impl AsRef<[u8]>) {
        self.ops.write(key.as_ref(), value.as_ref());
    }
}

/// What of the segment blocks and index and filter partitions a read decodes the block cache
/// keeps (docs/spec/storage/segments.md, Admission). A block or partition the cache already holds
/// is read from it whatever the read admits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    /// The cache keeps both, as a query's reads, which come back to them, want.
    Cache,
    /// The cache keeps the partitions, never the blocks: a write's reads, which look up keys
    /// queries may never read, each through a partition's filter.
    Index,
    /// The cache keeps neither: a merge's reads, and bytes the caller reads once and in sequence
    /// (a file's chunks, an image's), so streaming them evicts nothing reads keep hitting.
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
    /// docs/spec/storage/segments.md, Staged: the buffers the last commit emptied, which the next
    /// transaction stages in.
    staging: Mutex<Layer>,
    /// The version readers pin: the lock is held only to clone or swap the `Arc`, never across
    /// a read, a commit, a maintenance step or the drop of the version a swap replaced.
    current: Mutex<Arc<Version>>,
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
    readers: Vec<Lane>,
    builder: Builder,
    after: Option<Vec<u8>>,
    /// Bytes of work the run's entries stand for.
    total: u64,
    /// Bytes of the run's entries read so far.
    read: u64,
    carried: Carried,
}

/// By the segment and number of each hot block a merge carried output over, the bytes it may
/// still carry over that block (docs/spec/storage/segments.md, Hot).
type Carried = std::collections::BTreeMap<(u64, usize), usize>;

impl Job {
    /// Bytes of work the merge has left: its entries', and its segment's table's.
    fn left(&self) -> u64 {
        self.total.saturating_sub(self.read) + self.builder.sealing()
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
    fold: Fold,
    /// Bytes of work the fold has left, as of its last slice.
    left: u64,
}

/// docs/spec/storage/maintenance.md, Machine
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fold {
    Unplanned,
    /// The newest segments it takes in, which its segment replaces.
    Planned {
        taken: usize,
    },
}

impl Frozen {
    const fn taken(&self) -> usize {
        match self.fold {
            Fold::Unplanned => 0,
            Fold::Planned { taken } => taken,
        }
    }
}

/// docs/spec/storage/maintenance.md, Machine: whether a step the machine asked for has not run
/// yet (at most one is outstanding), and whether maintenance a commit paid failed, so no commit
/// pays again until a step has run, which surfaces the failure or gets past it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    Rest,
    Handed,
    Failed,
    HandedFailed,
}

impl Asked {
    pub(crate) const fn handed(self) -> bool {
        matches!(self, Self::Handed | Self::HandedFailed)
    }

    const fn failed(self) -> bool {
        matches!(self, Self::Failed | Self::HandedFailed)
    }

    pub(crate) const fn hand(self) -> Self {
        if self.failed() {
            Self::HandedFailed
        } else {
            Self::Handed
        }
    }

    const fn fail(self) -> Self {
        if self.handed() {
            Self::HandedFailed
        } else {
            Self::Failed
        }
    }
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
    slots: Slots,
    pub(crate) manifest: Manifest,
    /// Work commits accrued and maintenance has not yet done, never more than the work owed: each
    /// commit accrues the share of the owed work not yet accrued that its bytes take of the room
    /// left before its log reaches the backlog.
    pub(crate) debt: u64,
    pub(crate) stage: Stage,
    pub(crate) asked: Asked,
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
    /// delete cut short leaves an empty store whose open collects the segments left.
    pub fn delete(io: &dyn Io, name: &str) -> Result<(), Error> {
        io.delete(&format!("{name}.manifest"))?;
        let segments = format!("{name}.segment.");
        for file in io.names()? {
            if file.starts_with(&segments) {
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
    /// prefix of its journal, under the bench's one key.
    #[cfg(feature = "counters")]
    pub fn open(io: Arc<dyn Io>, name: &str) -> Result<Self, Error> {
        Self::spooled(io, name, Options::default())
    }

    /// Opens the store named `name` to run by `options` under the bench's one key, its commits in
    /// a [`crate::spool::Spool`], a file of `io`'s beside those `options.reserved` keeps.
    #[cfg(feature = "counters")]
    pub fn spooled(io: Arc<dyn Io>, name: &str, options: Options) -> Result<Self, Error> {
        let journal: Arc<dyn Journal> = Arc::new(crate::spool::Spool::open(
            io.as_ref(),
            &format!("{name}.log.spool"),
        )?);
        let options = Options {
            reserved: options.reserved + 1,
            ..options
        };
        Self::open_with(io, name, options, &crate::cipher::bench(), &journal)
    }

    /// The manifest of the store named `name` and the cipher it is sealed under, a new store's
    /// first manifest published (docs/spec/storage/cipher.md, Store), and whether it was.
    fn keyed(
        io: &dyn Io,
        name: &str,
        key: &Key,
    ) -> Result<(Slots, Manifest, Arc<Cipher>, bool), Error> {
        let mut cipher = Cipher::new(key);
        // Files a crash left that the newest manifest does not name go before any file is opened
        // or created: in a pool of fixed size they could otherwise hold every slot.
        Self::collect(io, name, &Slots::newest(io, name, &cipher)?);
        let (slots, mut manifest) = Slots::open(io, name, &cipher)?;
        let fresh = manifest.version == 0;
        if fresh {
            manifest.version = 1;
            manifest.store = cipher.fresh();
            slots.publish(&manifest, &cipher)?;
        }
        cipher.bind(manifest.store);
        Ok((slots, manifest, Arc::new(cipher), fresh))
    }

    /// Opens the store named `name` to run by `options`, sealed under `key`, its commits in
    /// `journal`. A store whose manifest `key` does not open is refused, corrupt, before any
    /// other file is read.
    pub fn open_with(
        io: Arc<dyn Io>,
        name: &str,
        options: Options,
        key: &Key,
        journal: &Arc<dyn Journal>,
    ) -> Result<Self, Error> {
        let (slots, manifest, cipher, fresh) = Self::keyed(io.as_ref(), name, key)?;
        let cache = Arc::new(Cache::new(options.cache));
        let segments = manifest
            .segments
            .iter()
            .map(|id| Segment::open(io.as_ref(), name, *id, &cache, &cipher).map(Arc::new))
            .collect::<Result<Arc<[_]>, _>>()?;
        let mut stamp = 0;
        let (frozen, live, mut log) = Self::journaled(journal, &manifest, fresh, &mut stamp)?;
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
            slots,
            manifest,
            debt: 0,
            stage: Stage::Open,
            asked: Asked::Rest,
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
            staging: Mutex::default(),
            current,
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

    /// The frozen and live logs of `manifest` as spans of `journal`'s batches, replayed: the
    /// batches from the frozen log's first on, each one sequence past the one before; a batch
    /// out of that order, or a store needing a batch the journal no longer holds, is the store's
    /// own bytes lost (docs/spec/storage/outbox.md, Batch). A store whose first manifest this open
    /// published (`fresh`) never committed, so the journal holds no batch of it.
    fn journaled(
        journal: &Arc<dyn Journal>,
        manifest: &Manifest,
        fresh: bool,
        stamp: &mut u64,
    ) -> Result<(Option<Frozen>, Mem, Log), Error> {
        let from = manifest.frozen.map_or(manifest.first, |(_, first)| first);
        let mut frozen = manifest
            .frozen
            .map(|(generation, _)| (Mem::default(), 0u64, generation));
        let mut live = Mem::default();
        let mut live_bytes = 0u64;
        let mut next = from;
        let mut broken = None;
        let mut unsorted = false;
        let mut durable = from;
        let mut apply = |sequence: u64, synced: u64, payload: &[u8]| {
            if broken.is_some() || unsorted {
                return;
            }
            if sequence != next {
                broken = Some(sequence);
                return;
            }
            let Ok(ops) = crate::frame::ops(payload) else {
                broken = Some(sequence);
                return;
            };
            let span = Log::spanned(payload.len()) as u64;
            let into = match frozen.as_mut() {
                Some((mem, bytes, _)) if sequence < manifest.first => {
                    *bytes += span;
                    mem
                }
                _ => {
                    live_bytes += span;
                    &mut live
                }
            };
            let mut along = into.shelve(ops.iter().filter_map(|op| match op {
                Framed::Write(_, value) => Some(*value),
                Framed::Delete(_) | Framed::Range(..) => None,
            }));
            for op in ops {
                Self::replay(into, op, &mut along, stamp);
            }
            // A frame that opened is the store's: a sort of it that fails answers the open
            // `Indeterminate`, which the owner retries, never `Corrupt`, which resets the store.
            unsorted = into.settle(*stamp).is_err();
            next += 1;
            durable = durable.max(synced);
        };
        if !fresh {
            journal.replay(&manifest.store, from, &mut apply)?;
        }
        if unsorted {
            return Err(Error::Indeterminate);
        }
        if broken.is_some() || next < manifest.first {
            return Err(Error::corrupt(
                "journal",
                format!("batch {next} of the store does not read, and later ones do"),
            ));
        }
        let frozen = match frozen {
            Some((mut mem, bytes, generation)) => {
                mem.sort(*stamp).map_err(|_| Error::Indeterminate)?;
                Some((mem, bytes, generation))
            }
            None => None,
        };
        let frozen = frozen.map(|(mem, bytes, generation)| Frozen {
            left: mem.work(),
            log: Some(Log::journaled(
                journal,
                manifest.store,
                (manifest.first, bytes, durable),
            )),
            mem,
            generation,
            fold: Fold::Unplanned,
        });
        let log = Log::journaled(journal, manifest.store, (next, live_bytes, durable));
        Ok((frozen, live, log))
    }

    /// Applies one replayed operation to `mem`, stamped next.
    fn replay(mem: &mut Mem, op: Framed<'_>, along: &mut crate::memtable::Along, stamp: &mut u64) {
        *stamp += 1;
        match op {
            Framed::Write(key, value) => mem.write(key, Some(along.place(value.len())), *stamp),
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
            stage: state.stage,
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
        state.stage = Stage::Ended;
        self.publish(state);
    }

    /// The version a reader reads, pinned: it stands whatever commits or steps follow.
    pub(crate) fn pin(&self) -> Result<Arc<Version>, Error> {
        let version = Arc::clone(&self.current.lock().unwrap_or_else(PoisonError::into_inner));
        match version.stage {
            Stage::Ended => Err(Error::Ended),
            Stage::Closed => Err(Error::Fenced),
            Stage::Open | Stage::Fenced { .. } => Ok(version),
        }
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
        for file in held {
            let named = file.strip_prefix(&segments).is_none_or(|id| {
                id.parse::<u64>()
                    .is_ok_and(|id| manifest.segments.contains(&id))
            });
            if !named {
                io.delete(&file).ok();
            }
        }
    }

    pub(crate) fn state(&self) -> Result<MutexGuard<'_, State>, Error> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.stage == Stage::Ended {
            return Err(Error::Ended);
        }
        Ok(state)
    }

    /// The engine's version: it moves with every commit and nothing else, so two reads under one
    /// version read one state. Folds and merges move no value and leave it.
    pub fn version(&self) -> Result<u64, Error> {
        Ok(self.pin()?.commits)
    }

    /// The live value of `key` in `version`, copied once out of the memtable or the segment's
    /// block that holds it.
    fn owned(version: &Version, key: &[u8], admit: Admit) -> Result<Option<Vec<u8>>, Error> {
        let mut found = None;
        version.read_with(key, admit, &mut |held| {
            found = Some(held.to_vec());
        })?;
        Ok(found)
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

    /// The bytes the live and frozen memtables and their sorted runs hold, as made and as filled,
    /// for the bench's resident count.
    #[cfg(feature = "counters")]
    pub fn tally(&self) -> Result<[u64; 2], Error> {
        let state = self.state()?;
        let mut tally = [0; 2];
        for mem in std::iter::once(&state.live).chain(state.frozen.as_ref().map(|held| &held.mem)) {
            let made = mem.memtable.tally();
            let sorted = mem
                .sorted
                .as_deref()
                .map_or_default(|sorted| sorted.held() as u64);
            tally[0] += made[0] + sorted;
            tally[1] += made[1] + sorted;
        }
        Ok(tally)
    }

    /// The keys and versions the live and frozen memtables and their sorted runs hold, for the
    /// bench's count of records a write makes.
    #[cfg(feature = "counters")]
    pub fn census(&self) -> Result<[u64; 2], Error> {
        let state = self.state()?;
        let mut census = [0; 2];
        for mem in std::iter::once(&state.live).chain(state.frozen.as_ref().map(|held| &held.mem)) {
            let [keys, versions] = mem.memtable.census();
            let sorted = mem
                .sorted
                .as_deref()
                .map_or_default(|sorted| sorted.len() as u64);
            census[0] += keys + sorted;
            census[1] += versions + sorted;
        }
        Ok(census)
    }

    /// Drops every cached block and partition.
    pub fn uncache(&self) {
        self.cache.clear();
    }

    /// What the engine holds in memory, for the bench's floor: its memtables and sorted runs as
    /// filled, the blocks and partitions its cache holds, its segments' tables (their partitions'
    /// first keys and places, and range deletions), its segments, the bytes of the values its
    /// memtables and runs hold, the sorted runs' share of the first, and the memtables and runs
    /// as made.
    #[cfg(feature = "counters")]
    pub fn resident(&self) -> Result<[u64; 7], Error> {
        let [made, memtables] = self.tally()?;
        let version = self.pin()?;
        let (mut values, mut sorted_held) = (0, 0);
        for mem in version.mems() {
            values += mem.memtable.values();
            if let Some(sorted) = &mem.sorted {
                values += sorted.values()?;
                sorted_held += sorted.held() as u64;
            }
        }
        let tables = version
            .segments
            .iter()
            .map(|segment| segment.table_bytes() as u64)
            .sum();
        Ok([
            memtables,
            self.cache.bytes() as u64,
            tables,
            version.segments.len() as u64,
            values,
            sorted_held,
            made,
        ])
    }

    #[cfg(feature = "counters")]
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
}

/// docs/spec/storage/segments.md, Clear: its freeze, then its merge, the segment it writes.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Clear {
    Idle,
    Frozen(Target),
    Called(Target),
    Merged(u64, Target),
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
    Unfolded,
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
    /// What its scans keep from one to the next, lent by its owner ([`Self::lend`]); a scan
    /// inside another's visit takes none.
    scratch: std::cell::Cell<Scratch>,
    /// What its reads may cache of what they decode: a write's, no block.
    admit: Admit,
}

impl Transaction {
    /// What a read asking `admit` admits: no block in a write's transaction.
    fn admitted(&self, admit: Admit) -> Admit {
        match (self.admit, admit) {
            (_, Admit::Pass) => Admit::Pass,
            (Admit::Cache, admit) => admit,
            _ => Admit::Index,
        }
    }

    fn version(&self) -> Result<Arc<Version>, Error> {
        match &self.pinned {
            Some(version) => Ok(Arc::clone(version)),
            None => self.engine.pin(),
        }
    }

    pub fn read(&self, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        self.engine.operations.fetch_add(1, Ordering::Relaxed);
        #[cfg(feature = "counters")]
        crate::counted::TOUCHED.touch(crate::counted::Touch::Read, key);
        match self.overlay.get(key) {
            Some(Staged::Value(value)) => Ok(Some(value.to_vec())),
            Some(Staged::Deleted) => Ok(None),
            None if self.overlay.ranges.covers(key) => Ok(None),
            None => Engine::owned(&*self.version()?, key, self.admit),
        }
    }

    /// Hands the live value of `key` to `visit`, borrowed from the transaction, the memtable or
    /// a cached block; answers whether there was one.
    #[cfg(feature = "counters")]
    pub fn read_with(&self, key: &[u8], visit: &mut dyn FnMut(&[u8])) -> Result<bool, Error> {
        self.read_as(key, self.admit, visit)
    }

    /// [`Self::read_with`], keeping the blocks it decodes in the cache as `admit` says.
    pub fn read_as(
        &self,
        key: &[u8],
        admit: Admit,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, Error> {
        self.engine.operations.fetch_add(1, Ordering::Relaxed);
        #[cfg(feature = "counters")]
        crate::counted::TOUCHED.touch(crate::counted::Touch::Read, key);
        match self.overlay.get(key) {
            Some(Staged::Value(value)) => {
                visit(value);
                Ok(true)
            }
            Some(Staged::Deleted) => Ok(false),
            None if self.overlay.ranges.covers(key) => Ok(false),
            None => self.version()?.read_with(key, self.admitted(admit), visit),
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
        #[cfg(feature = "counters")]
        for key in keys {
            crate::counted::TOUCHED.touch(crate::counted::Touch::Read, key);
        }
        self.version()?
            .read_many(&self.overlay, keys, self.admit, visit)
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
        self.visit_as(lower, upper, order, limit, self.admit, visit)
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
        #[cfg(feature = "counters")]
        crate::counted::TOUCHED.touch(
            crate::counted::Touch::Scan,
            match lower {
                Bound::Included(key) | Bound::Excluded(key) => key,
                Bound::Unbounded => &[],
            },
        );
        let version = self.version()?;
        let mut scratch = self.scratch.take();
        let walk = version.visit_over(
            (&self.overlay, &mut scratch),
            (lower, upper),
            order,
            limit,
            self.admitted(admit),
            visit,
        );
        self.scratch.set(scratch);
        let walk = walk?;
        self.engine.steps.fetch_add(walk.stepped, Ordering::Relaxed);
        self.engine.mark(walk)
    }

    /// Stages `value` under `key`, both copied into the transaction's buffer.
    pub fn write(&mut self, key: impl AsRef<[u8]>, value: impl AsRef<[u8]>) {
        self.staged_write(key.as_ref(), Some(value.as_ref()));
    }

    /// Stages under `key` the value `encode` appends to the transaction's buffer, which it
    /// writes there rather than into a buffer of its own the engine copies (docs/spec/storage/segments.md,
    /// Staged); answers the value. `encode` only appends: the bytes before it are the
    /// transaction's.
    pub fn write_with(&mut self, key: &[u8], encode: &mut dyn FnMut(&mut Vec<u8>)) -> &[u8] {
        #[cfg(feature = "counters")]
        crate::counted::TOUCHED.touch(crate::counted::Touch::Write, key);
        self.overlay.write_with(key, encode)
    }

    pub fn delete(&mut self, key: impl AsRef<[u8]>) {
        self.staged_write(key.as_ref(), None);
    }

    fn staged_write(&mut self, key: &[u8], value: Option<&[u8]>) {
        #[cfg(feature = "counters")]
        crate::counted::TOUCHED.touch(crate::counted::Touch::Write, key);
        match value {
            Some(value) => self.overlay.write(key, value),
            None => self.overlay.delete(key),
        }
    }

    /// Deletes every key in `[lower, upper)`, including what the transaction staged there.
    pub fn delete_range(&mut self, lower: impl AsRef<[u8]>, upper: impl AsRef<[u8]>) {
        self.overlay.delete_range(lower.as_ref(), upper.as_ref());
    }

    /// Opens a savepoint over what the transaction stages next (docs/spec/storage/durability.md,
    /// Savepoint).
    pub fn savepoint(&mut self) -> Savepoint {
        self.overlay.savepoint()
    }

    /// Takes back what the transaction staged since `savepoint`, and closes it.
    pub fn rollback_to(&mut self, savepoint: Savepoint) {
        self.overlay.rollback_to(savepoint);
    }

    /// Keeps what the transaction staged since `savepoint`, and closes it.
    pub fn release(&mut self, savepoint: Savepoint) {
        self.overlay.release(savepoint);
    }

    /// Whether it staged a write.
    #[must_use]
    pub fn staged(&self) -> bool {
        !self.overlay.is_empty()
    }

    /// Hands its scans what an earlier transaction's set up ([`Self::scratch`]), so a scan
    /// allocates none of it again.
    pub fn lend(&self, scratch: Scratch) {
        self.scratch.set(scratch);
    }

    /// What its scans set up, holding nothing they read, for a later transaction's.
    pub fn scratch(&self) -> Scratch {
        let mut scratch = self.scratch.take();
        scratch.release();
        scratch
    }

    /// Commits every staged write as one frame; nothing staged commits nothing.
    pub fn commit(mut self, durable: bool) -> Result<(), Error> {
        if self.overlay.is_empty() {
            return if durable {
                self.engine.flush(false)
            } else {
                Ok(())
            };
        }
        let ops = std::mem::take(&mut self.overlay);
        self.engine.commit(Batch { ops }, durable)
    }
}

impl Drop for Transaction {
    fn drop(&mut self) {
        if self.overlay.roomy() {
            self.engine.restage(std::mem::take(&mut self.overlay));
        }
    }
}

/// What one in-process comparison of a memtable and the sorted run made from it counted: the log
/// bytes its commits framed, the bytes each holds as filled, the keys and versions the memtable
/// holds, and the median instructions per round of a point read of every key from each.
#[cfg(feature = "counters")]
#[derive(Clone, Copy, Debug, Default)]
pub struct Probe {
    pub logged: u64,
    pub memtable: u64,
    pub sorted: u64,
    pub keys: u64,
    pub versions: u64,
    pub memtable_reads: u64,
    pub sorted_reads: u64,
    pub sorts: Sorts,
}

/// What a log's commits cost in sorts (docs/spec/storage/segments.md, Sorted): the sorts, the
/// bytes they wrote and the instructions their settles took, the most the memtable and run held
/// at once (a sort's new run beside the old one and the memtable), and what the memtable and run
/// held after each commit, summed.
#[cfg(feature = "counters")]
#[derive(Clone, Copy, Debug, Default)]
pub struct Sorts {
    pub sorts: u64,
    pub written: u64,
    pub instructions: u64,
    pub peak: u64,
    pub held: u64,
    pub commits: u64,
}

/// Applies `batches` to one log's memtable as commits do, each settled as a commit settles it.
#[cfg(feature = "counters")]
fn sorts(batches: &[Batch], instructions: &dyn Fn() -> u64) -> Result<Sorts, Error> {
    let held = |mem: &Mem| {
        (mem.memtable.held()
            + mem
                .sorted
                .as_deref()
                .map_or_default(crate::sorted::Sorted::held)) as u64
    };
    let mut mem = Mem::default();
    let mut stamp = 0u64;
    let mut out = Sorts::default();
    for batch in batches {
        let mut along = mem.shelve(batch.ops.points().filter_map(|(_, value)| value));
        for (key, value) in batch.ops.points() {
            stamp += 1;
            let placed = value.map(|value| along.place(value.len()));
            mem.write(key, placed, stamp);
        }
        let before = held(&mem);
        let run = mem.sorted.clone();
        let start = instructions();
        mem.settle(stamp)?;
        let took = instructions() - start;
        if let Some(sorted) = mem.sorted.as_ref()
            && !run.as_ref().is_some_and(|run| Arc::ptr_eq(run, sorted))
        {
            out.sorts += 1;
            out.instructions += took;
            out.written += sorted.held() as u64;
            out.peak = out.peak.max(before + sorted.held() as u64);
        }
        out.commits += 1;
        out.held += held(&mem);
        out.peak = out.peak.max(held(&mem));
    }
    Ok(out)
}

/// Applies `batches` to one memtable as commits do, sorts it into a run, and reads every key from
/// each, the two alternating for `rounds` rounds, `instructions` read around each pass; and
/// counts the sorts the same commits cost, each settled as a commit settles it.
#[cfg(feature = "counters")]
pub fn probe(
    batches: Vec<Batch>,
    instructions: &dyn Fn() -> u64,
    rounds: usize,
) -> Result<Probe, Error> {
    let settled = sorts(&batches, instructions)?;
    let mem = Mem::default();
    let mut stamp = 0u64;
    let mut logged = 0u64;
    for batch in batches {
        logged += crate::frame::size(batch.ops.ops())? as u64;
        let mut along = mem.shelve(batch.ops.points().filter_map(|(_, value)| value));
        for (key, value) in batch.ops.points() {
            stamp += 1;
            let placed = value.map(|value| along.place(value.len()));
            mem.write(key, placed, stamp);
        }
    }
    let sorted = crate::sorted::Sorted::new(&mem.memtable, None, &mem.ranges, stamp)?;
    let mut keys = Vec::new();
    let mut entries = mem
        .memtable
        .range(Bound::Unbounded, Bound::Unbounded, false, u64::MAX);
    loop {
        let mut key = Vec::new();
        if entries.next_into(&mut key).is_none() {
            break;
        }
        keys.push(key);
    }
    let mut reads = [Vec::with_capacity(rounds), Vec::with_capacity(rounds)];
    for _ in 0..rounds {
        let start = instructions();
        for key in &keys {
            std::hint::black_box(
                mem.memtable
                    .get(key, u64::MAX)
                    .map(|spot| mem.memtable.value(spot)),
            );
        }
        let middle = instructions();
        for key in &keys {
            std::hint::black_box(sorted.get(key)?);
        }
        let end = instructions();
        reads[0].push(middle - start);
        reads[1].push(end - middle);
    }
    let median = |counts: &mut Vec<u64>| {
        counts.sort_unstable();
        counts.get(counts.len() / 2).copied().unwrap_or(0)
    };
    let [census_keys, versions] = mem.memtable.census();
    Ok(Probe {
        logged,
        memtable: mem.memtable.held() as u64,
        sorted: sorted.held() as u64,
        keys: census_keys,
        versions,
        memtable_reads: median(&mut reads[0]),
        sorted_reads: median(&mut reads[1]),
        sorts: settled,
    })
}
