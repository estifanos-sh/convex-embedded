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
use crate::version::{Below, Mem, Scratch, Version};
use crate::{Error, Io};

mod clear;
mod commit;
mod flush;
mod plan;

/// docs/spec/storage/maintenance.md, Bounded
pub const STEP: usize = segment::WRITE;

/// docs/spec/storage/lsm.yaml, Bounded
const REPLAYED: u64 = 3;

/// docs/spec/storage/segments.md, Clear
const PACE: u64 = 4;

/// docs/spec/storage/lsm.yaml, Bounded
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// docs/spec/storage/lsm.yaml, Bounded
    pub backlog: u64,
    /// docs/spec/storage/lsm.yaml, Bounded
    pub cache: usize,
    /// docs/spec/storage/lsm.yaml, Bounded
    pub files: usize,
    /// docs/spec/storage/lsm.yaml, Bounded
    pub reserved: usize,
    /// docs/spec/storage/lsm.yaml, Filtered
    pub filtered: fn(&[u8]) -> bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            backlog: 4 * 1024 * 1024,
            cache: 32 * 1024 * 1024,
            files: 12,
            reserved: 0,
            filtered: |_| true,
        }
    }
}

/// docs/spec/storage/maintenance.md, Bounded
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub work: usize,
    pub remaining: u64,
}

/// docs/spec/storage/lsm.yaml, Transacted
pub type Row = (Vec<u8>, Vec<u8>);

/// docs/spec/storage/lsm.yaml, Transacted
pub type Visit<'v> = dyn FnMut(&[u8], &[u8]) -> ControlFlow<()> + 'v;
/// docs/spec/search/vector.yaml, Resident
pub type Point<'v> = dyn FnMut(&[u8], Option<&[u8]>) + 'v;

/// docs/spec/storage/lsm.yaml, Transacted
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

/// docs/spec/storage/segments.md, Admission
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    /// docs/spec/storage/segments.md, Admission
    Cache,
    /// docs/spec/storage/segments.md, Admission
    Index,
    /// docs/spec/storage/segments.md, Admission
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
    /// docs/spec/storage/lsm.yaml, Sealed
    cipher: Arc<Cipher>,
    state: Mutex<State>,
    /// docs/spec/storage/maintenance.md, Locks
    work: Mutex<Work>,
    /// docs/spec/storage/segments.md, Staged
    staging: Mutex<Layer>,
    /// docs/spec/storage/segments.md, Arc
    current: Mutex<Arc<Version>>,
    /// docs/spec/storage/reads.md, Counts
    steps: AtomicU64,
    /// docs/spec/storage/reads.md, Counts
    operations: AtomicU64,
    /// docs/spec/storage/reads.md, Counts
    deletions: AtomicU64,
    clears: AtomicU64,
    marked: AtomicU64,
    planned: AtomicU64,
    beside: AtomicU64,
    published: AtomicU64,
    /// docs/spec/storage/lsm.yaml, Built
    built: Mutex<segment::Scratch>,
    idled: AtomicU64,
}

/// docs/spec/storage/reads.md, Counts
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub operations: u64,
    pub steps: u64,
    pub hits: u64,
    pub misses: u64,
    /// docs/spec/storage/reads.md, Counts
    pub decoded: u64,
    /// docs/spec/storage/reads.md, Counts
    pub deletions: u64,
    /// docs/spec/storage/reads.md, Counts
    pub clears: u64,
    /// docs/spec/storage/reads.md, Counts
    pub marked: u64,
    /// docs/spec/storage/reads.md, Counts
    pub planned: u64,
    pub beside: u64,
    pub published: u64,
    /// docs/spec/storage/maintenance.md, Called
    pub idled: u64,
}

/// docs/spec/storage/lsm.yaml, Planned
#[derive(Default)]
struct Work {
    fold: Option<Job>,
    /// docs/spec/storage/lsm.yaml, Planned
    jobs: Vec<Job>,
}

/// docs/spec/storage/lsm.yaml, Planned
struct Job {
    /// docs/spec/storage/segments.md, Fold
    mem: Option<Mem>,
    /// docs/spec/storage/lsm.yaml, Planned
    members: Vec<Arc<Segment>>,
    /// docs/spec/storage/lsm.yaml, Planned
    oldest: bool,
    /// docs/spec/storage/segments.md, Clear
    spans: Option<Ranges>,
    ranges: Ranges,
    /// docs/spec/storage/lsm.yaml, Scanned
    readers: Vec<Lane>,
    builder: Builder,
    /// docs/spec/storage/lsm.yaml, Planned
    resume: Resume,
    /// docs/spec/storage/lsm.yaml, Planned
    total: u64,
    /// docs/spec/storage/lsm.yaml, Planned
    read: u64,
    carried: Carried,
}

/// docs/spec/storage/lsm.yaml, Planned; docs/spec/storage/maintenance.md, Bounded
enum Resume {
    From(Option<Vec<u8>>),
    Drained,
}

/// docs/spec/storage/segments.md, Hot
type Carried = std::collections::BTreeMap<(u64, usize), usize>;

impl Job {
    /// docs/spec/storage/maintenance.md, Owed
    fn left(&self) -> u64 {
        self.total.saturating_sub(self.read) + self.builder.sealing()
    }
}

/// docs/spec/storage/lsm.yaml, Woken
struct Run {
    /// docs/spec/storage/lsm.yaml, Woken
    first: u64,
    /// docs/spec/storage/lsm.yaml, Woken
    left: u64,
}

/// docs/spec/storage/lsm.yaml, Opened
struct Journaled {
    frozen: Option<Frozen>,
    live: Mem,
    log: Log,
    /// docs/spec/storage/lsm.yaml, Backlog
    #[cfg(feature = "counters")]
    crossed: [u64; 2],
}

/// docs/spec/storage/segments.md, Fold; docs/spec/storage/close.md, Steps
struct Frozen {
    log: Option<Log>,
    mem: Mem,
    generation: u64,
    fold: Fold,
    /// docs/spec/storage/maintenance.md, Owed
    left: u64,
}

/// docs/spec/storage/maintenance.md, Machine
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fold {
    Unplanned,
    /// docs/spec/storage/segments.md, Fold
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

/// docs/spec/storage/lifecycle.yaml, Asked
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

    const fn stepped(self) -> Self {
        if self.failed() {
            Self::Failed
        } else {
            Self::Rest
        }
    }

    const fn wrote(self) -> Self {
        if self.handed() {
            Self::Handed
        } else {
            Self::Rest
        }
    }
}

pub(crate) struct State {
    /// docs/spec/storage/segments.md, Sorted
    live: Mem,
    frozen: Option<Frozen>,
    /// docs/spec/storage/lsm.yaml, Versioned
    segments: Arc<[Arc<Segment>]>,
    /// docs/spec/storage/segments.md, Retired
    retired: Vec<Arc<Segment>>,
    /// docs/spec/storage/lsm.yaml, Versioned
    stamp: u64,
    pub(crate) log: Log,
    slots: Slots,
    pub(crate) manifest: Manifest,
    /// docs/spec/storage/maintenance.md, Debt
    pub(crate) debt: u64,
    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    pub(crate) crossed: [u64; 2],
    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    pub(crate) whole: Option<u64>,
    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    target: u64,
    pub(crate) stage: Stage,
    pub(crate) asked: Asked,
    /// docs/spec/storage/lsm.yaml, Planned
    merges: Vec<Run>,
    clear: Clear,
    /// docs/spec/storage/segments.md, Clear
    marked: Ranges,
    wasted: u64,
    /// docs/spec/storage/lsm.yaml, Format
    next: u64,
    /// docs/spec/storage/lsm.yaml, Versioned
    commits: u64,
    /// docs/spec/storage/maintenance.md, Called
    pub(crate) hide: Hide,
}

/// docs/spec/storage/maintenance.md, Called
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hide {
    Unasked,
    Asked,
}

impl State {
    /// docs/spec/storage/maintenance.md, Called
    pub(crate) fn hidden(&mut self) {
        if !self.live.is_empty() {
            self.hide = Hide::Asked;
        }
    }

    /// docs/spec/storage/segments.md, Sorted
    fn settle(&mut self, before: usize, filtered: fn(&[u8]) -> bool) -> Result<(), Error> {
        let frozen = self.frozen.as_ref().map(|frozen| &frozen.mem);
        let mut below = Below::new(frozen, &self.segments, filtered);
        self.live.settle(before, self.stamp, &mut below)
    }

    /// docs/spec/storage/segments.md, Sorted
    fn sort(&mut self, budget: u64, filtered: fn(&[u8]) -> bool) -> Result<bool, Error> {
        let frozen = self.frozen.as_ref().map(|frozen| &frozen.mem);
        let mut below = Below::new(frozen, &self.segments, filtered);
        let sorted = self.live.sort(budget, &mut below);
        #[cfg(feature = "counters")]
        self.replaced();
        sorted
    }

    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    pub(crate) fn logged(&self) {
        sampled(
            self.target + self.crossed[0] + self.crossed[1],
            &self.live,
            None,
            self.frozen.as_ref().map(|frozen| &frozen.mem),
        );
    }

    /// docs/spec/storage/lsm.yaml, Counted, Slabs, Backlog
    #[cfg(feature = "counters")]
    pub(crate) fn replaced(&mut self) {
        if let Some(installing) = self.live.installing.take() {
            sampled(
                self.target + self.crossed[0] + self.crossed[1],
                &self.live,
                Some(&installing),
                self.frozen.as_ref().map(|frozen| &frozen.mem),
            );
        }
    }
}

/// docs/spec/storage/lsm.yaml, Counted, Slabs, Backlog
#[cfg(feature = "counters")]
fn sampled(
    base: u64,
    mem: &Mem,
    installing: Option<&crate::version::Install>,
    other: Option<&Mem>,
) {
    let (reserved, own) = installing.map_or_else(
        || (mem.reserved(), mem.own()),
        |installing| (installing.reserved, installing.own + installing.installed),
    );
    let reserved = reserved + other.map_or_default(Mem::reserved);
    crate::counted::REPLACED.fetch_max(reserved, std::sync::atomic::Ordering::Relaxed);
    let drafts = [Some(mem), other]
        .into_iter()
        .flatten()
        .map(|mem| mem.drafted() + mem.laid())
        .sum::<u64>();
    crate::counted::EXCEEDED.fetch_max(
        reserved.saturating_sub(base + drafts + own + other.map_or_default(Mem::own)),
        std::sync::atomic::Ordering::Relaxed,
    );
}

impl Engine {
    /// docs/spec/storage/lsm.yaml, Opened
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

    /// docs/spec/storage/lsm.yaml, Opened
    pub fn holds(io: &dyn Io, name: &str) -> Result<bool, Error> {
        io.has(&format!("{name}.manifest"))
    }

    /// docs/spec/storage/lsm.yaml, Opened, Journaled
    #[cfg(feature = "counters")]
    pub fn open(io: Arc<dyn Io>, name: &str) -> Result<Self, Error> {
        Self::spooled(io, name, Options::default())
    }

    /// docs/spec/storage/lsm.yaml, Opened, Journaled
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

    /// docs/spec/storage/lsm.yaml, Opened; docs/spec/storage/cipher.md, Store
    fn keyed(
        io: &dyn Io,
        name: &str,
        key: &Key,
    ) -> Result<(Slots, Manifest, Arc<Cipher>, bool), Error> {
        let mut cipher = Cipher::new(key);
        // docs/spec/storage/lsm.yaml, Opened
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

    /// docs/spec/storage/lsm.yaml, Opened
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
        let Journaled {
            frozen,
            live,
            mut log,
            #[cfg(feature = "counters")]
            crossed,
        } = Self::journaled(journal, &manifest, &segments, &options, fresh, &mut stamp)?;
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
            #[cfg(feature = "counters")]
            crossed,
            #[cfg(feature = "counters")]
            whole: None,
            #[cfg(feature = "counters")]
            target: REPLAYED * options.backlog,
            stage: Stage::Open,
            asked: Asked::Rest,
            merges: Vec::new(),
            clear: Clear::Idle,
            marked: Ranges::default(),
            wasted: 0,
            next,
            commits: 0,
            hide: Hide::Unasked,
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
            built: Mutex::new(segment::Scratch::default()),
            idled: AtomicU64::new(0),
            operations: AtomicU64::new(0),
            io,
        })
    }

    /// docs/spec/storage/lsm.yaml, Opened; docs/spec/storage/end.md, Torn
    fn journaled(
        journal: &Arc<dyn Journal>,
        manifest: &Manifest,
        segments: &[Arc<Segment>],
        options: &Options,
        fresh: bool,
        stamp: &mut u64,
    ) -> Result<Journaled, Error> {
        let filtered = options.filtered;
        let from = manifest.frozen.map_or(manifest.first, |(_, first)| first);
        #[cfg(feature = "counters")]
        let mut crossed = [0u64; 2];
        let mut frozen = manifest
            .frozen
            .map(|(generation, _)| (Mem::default(), 0u64, generation));
        let mut live = Mem::default();
        let mut live_bytes = 0u64;
        let mut next = from;
        let mut broken = None;
        let mut unsorted = None;
        let mut durable = from;
        let mut apply = |sequence: u64, synced: u64, payload: &[u8]| {
            if broken.is_some() || unsorted.is_some() {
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
            #[cfg(feature = "counters")]
            let side = usize::from(frozen.is_some() && sequence < manifest.first);
            let (into, below) = match &mut frozen {
                Some((mem, bytes, _)) if sequence < manifest.first => {
                    *bytes += span;
                    (mem, None)
                }
                _ => {
                    live_bytes += span;
                    (&mut live, frozen.as_ref().map(|(mem, _, _)| mem))
                }
            };
            let before = into.memtable.held();
            #[cfg(feature = "counters")]
            let slack = into.slack();
            let mut along = into.shelve(ops.iter().filter_map(|op| match op {
                Framed::Write(key, value) => Some((*key, Some(*value))),
                Framed::Delete(key) => Some((*key, None)),
                Framed::Range(..) => None,
            }));
            for op in ops {
                Self::replay(into, op, &mut along, stamp);
            }
            // docs/spec/storage/segments.md, Sorted
            unsorted = into
                .settle(before, *stamp, &mut Below::new(below, segments, filtered))
                .err();
            // docs/spec/storage/lsm.yaml, Backlog
            #[cfg(feature = "counters")]
            {
                crossed[side] = crossed[side].max((span + into.slack()).saturating_sub(slack));
                Self::resampled(
                    REPLAYED * options.backlog + crossed[0] + crossed[1],
                    side,
                    frozen.as_mut().map(|(mem, _, _)| mem),
                    &mut live,
                );
            }
            next += 1;
            durable = durable.max(synced);
        };
        if !fresh {
            journal.replay(&manifest.store, from, &mut apply)?;
        }
        if let Some(error) = unsorted {
            return Err(error.sorted());
        }
        if broken.is_some() || next < manifest.first {
            return Err(Error::corrupt(
                "journal",
                format!("batch {next} of the store does not read, and later ones do"),
            ));
        }
        let frozen = frozen.map(|(mut mem, bytes, generation)| {
            mem.hold();
            (mem, bytes, generation)
        });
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
        Ok(Journaled {
            frozen,
            live,
            log,
            #[cfg(feature = "counters")]
            crossed,
        })
    }

    /// docs/spec/storage/lsm.yaml, Counted, Slabs, Backlog
    #[cfg(feature = "counters")]
    fn resampled(base: u64, side: usize, frozen: Option<&mut Mem>, live: &mut Mem) {
        let (mem, other) = match frozen {
            Some(frozen) if side == 1 => (frozen, Some(&*live)),
            frozen => (live, frozen.map(|frozen| &*frozen)),
        };
        let installing = mem.installing.take();
        sampled(base, mem, installing.as_ref(), other);
    }

    /// docs/spec/storage/lsm.yaml, Opened
    fn replay(mem: &mut Mem, op: Framed<'_>, along: &mut crate::memtable::Along, stamp: &mut u64) {
        *stamp += 1;
        match op {
            Framed::Write(key, value) => mem.write(key, Some(along.place(value.len())), *stamp),
            Framed::Delete(key) => mem.write(key, None, *stamp),
            Framed::Range(lower, upper) => mem.delete_range(lower, upper, *stamp),
        }
    }

    /// docs/spec/storage/lsm.yaml, Versioned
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

    /// docs/spec/storage/lsm.yaml, Versioned
    fn publish(&self, state: &mut State) {
        let mut version = Self::captured(state, self.options.filtered);
        // docs/spec/storage/lsm.yaml, Versioned
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(held) = Arc::get_mut(&mut current) {
            std::mem::swap(held, &mut version);
            drop(current);
            drop(version);
        } else {
            let replaced = std::mem::replace(&mut *current, Arc::new(version));
            drop(current);
            drop(replaced);
        }
        self.sweep(state);
    }

    /// docs/spec/storage/lsm.yaml, Versioned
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

    /// docs/spec/storage/lsm.yaml, Failures
    fn end(&self, state: &mut State) {
        state.stage = Stage::Ended;
        self.publish(state);
        self.cache.closed();
    }

    /// docs/spec/storage/segments.md, Pin
    pub(crate) fn pin(&self) -> Result<Arc<Version>, Error> {
        let version = Arc::clone(&self.current.lock().unwrap_or_else(PoisonError::into_inner));
        match version.stage {
            Stage::Ended => Err(Error::Ended),
            Stage::Closed => Err(Error::Fenced),
            Stage::Open | Stage::Fenced { .. } => Ok(version),
        }
    }

    /// docs/spec/storage/lsm.yaml, Opened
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
        #[cfg(feature = "counters")]
        let state = crate::counted::locked(&self.state, "lsm state wait");
        #[cfg(not(feature = "counters"))]
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.stage == Stage::Ended {
            return Err(Error::Ended);
        }
        Ok(state)
    }

    /// docs/spec/storage/lsm.yaml, Versioned
    pub fn version(&self) -> Result<u64, Error> {
        Ok(self.pin()?.commits)
    }

    /// docs/spec/storage/lsm.yaml, Point
    fn owned(version: &Version, key: &[u8], admit: Admit) -> Result<Option<Vec<u8>>, Error> {
        let mut found = None;
        version.read_with(key, admit, &mut |held| {
            found = Some(held.to_vec());
        })?;
        Ok(found)
    }

    /// docs/spec/storage/reads.md, Counts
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
            idled: self.idled.load(Ordering::Relaxed),
        }
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[cfg(feature = "counters")]
    pub fn tally(&self) -> Result<[u64; 2], Error> {
        let state = self.state()?;
        let mut tally = [0; 2];
        for mem in std::iter::once(&state.live).chain(state.frozen.as_ref().map(|held| &held.mem)) {
            let made = mem.memtables().fold([0, 0], |[a, b], memtable| {
                let [c, d] = memtable.tally();
                [a + c, b + d]
            });
            let sorted = mem
                .sorted
                .as_deref()
                .map_or_default(|sorted| sorted.held() as u64);
            tally[0] += made[0] + sorted;
            tally[1] += made[1] + sorted;
        }
        Ok(tally)
    }

    /// docs/spec/storage/close.md, Steps; docs/spec/storage/maintenance.md, Owed
    #[cfg(feature = "counters")]
    pub fn closing(&self) -> Result<[u64; 2], Error> {
        let state = self.state()?;
        let held = state.live.work() + Self::folding(&state);
        let owed = state.merges.iter().map(|run| run.left).sum();
        Ok([held, owed])
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[cfg(feature = "counters")]
    pub fn census(&self) -> Result<[u64; 2], Error> {
        let state = self.state()?;
        let mut census = [0; 2];
        for mem in std::iter::once(&state.live).chain(state.frozen.as_ref().map(|held| &held.mem)) {
            let [keys, versions] = mem.memtables().fold([0, 0], |[a, b], memtable| {
                let [c, d] = memtable.census();
                [a + c, b + d]
            });
            let sorted = mem
                .sorted
                .as_deref()
                .map_or_default(|sorted| sorted.len() as u64);
            census[0] += keys + sorted;
            census[1] += versions + sorted;
        }
        Ok(census)
    }

    /// docs/spec/storage/lsm.yaml, Clock
    #[cfg(feature = "counters")]
    pub fn cached(&self) -> [u64; 2] {
        [self.cache.bytes() as u64, self.cache.entries() as u64]
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub fn uncache(&self) {
        self.cache.clear();
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[cfg(feature = "counters")]
    pub fn resident(&self) -> Result<[u64; 7], Error> {
        let [made, memtables] = self.tally()?;
        let version = self.pin()?;
        let (mut values, mut sorted_held) = (0, 0);
        for mem in version.mems() {
            values += mem
                .memtables()
                .map(crate::memtable::Memtable::values)
                .sum::<u64>();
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

    /// docs/spec/storage/lsm.yaml, Bounded: the files the bound counts, the levels and the bound.
    #[cfg(feature = "counters")]
    pub fn files(&self) -> Result<[usize; 3], Error> {
        let state = self.state()?;
        Ok([
            state.segments.len() + state.merges.len() + state.retired.len(),
            Self::levels(&state),
            self.bound(&state),
        ])
    }

    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    pub fn logged(&self) -> Result<(), Error> {
        self.state()?.logged();
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[cfg(feature = "counters")]
    pub fn generation(&self) -> Result<u64, Error> {
        Ok(self.state()?.manifest.generation)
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

    /// docs/spec/storage/lsm.yaml, Sealed
    #[must_use]
    pub const fn cipher(&self) -> &Arc<Cipher> {
        &self.cipher
    }

    /// docs/spec/storage/reads.md, Counts
    pub fn steps(&self) -> u64 {
        self.steps.load(Ordering::Relaxed)
    }
}

/// docs/spec/storage/segments.md, Clear
#[derive(Clone, Debug, PartialEq, Eq)]
enum Clear {
    Idle,
    Frozen(Target),
    Called(Target),
    Merged(u64, Target),
}

/// docs/spec/storage/segments.md, Clear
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
    /// docs/spec/storage/segments.md, Clear
    const fn mean(&self) -> u64 {
        self.valued / if self.values == 0 { 1 } else { self.values }
    }
}

/// docs/spec/storage/lsm.yaml, Planned
struct Slice {
    budget: usize,
    written: usize,
    last: Vec<u8>,
}

/// docs/spec/storage/lsm.yaml, Planned
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Progress {
    /// docs/spec/storage/lsm.yaml, Planned
    Done,
    /// docs/spec/storage/lsm.yaml, Planned
    Unfolded,
    /// docs/spec/storage/lsm.yaml, Bounded
    Held,
}

/// docs/spec/storage/lsm.yaml, Transacted
pub struct Transaction {
    engine: Arc<Engine>,
    overlay: Layer,
    /// docs/spec/storage/lsm.yaml, Transacted
    pinned: Option<Arc<Version>>,
    /// docs/spec/storage/lsm.yaml, Scanned
    scratch: std::cell::Cell<Option<Box<Scratch>>>,
    /// docs/spec/storage/segments.md, Admission
    admit: Admit,
}

impl Transaction {
    /// docs/spec/storage/segments.md, Admission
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

    /// docs/spec/storage/lsm.yaml, Point
    #[cfg(feature = "counters")]
    pub fn read_with(&self, key: &[u8], visit: &mut dyn FnMut(&[u8])) -> Result<bool, Error> {
        self.read_as(key, self.admit, visit)
    }

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Scanned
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

    /// docs/spec/storage/lsm.yaml, Scanned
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
        #[cfg(feature = "counters")]
        let counted = &mut |key: &[u8], value: &[u8]| {
            crate::counted::TOUCHED.touch(crate::counted::Touch::Visited, key);
            visit(key, value)
        };
        #[cfg(feature = "counters")]
        let visit: &mut Visit<'_> = counted;
        let version = self.version()?;
        let mut scratch = self.scratch.take().unwrap_or_default();
        let walk = version.visit_over(
            (&self.overlay, &mut scratch),
            (lower, upper),
            order,
            limit,
            self.admitted(admit),
            visit,
        );
        let walk = walk.and_then(|walk| {
            if walk.run {
                let (lower, upper) = scratch.run();
                let upper = self
                    .overlay
                    .staged_from(lower)
                    .map_or(upper, |staged| staged.min(upper));
                if lower < upper {
                    self.engine.paint(version.stamp, lower, upper)?;
                }
            }
            Ok(walk)
        });
        self.scratch.set(Some(scratch));
        let walk = walk?;
        self.engine.steps.fetch_add(walk.stepped, Ordering::Relaxed);
        self.engine.mark(walk)
    }

    /// docs/spec/storage/segments.md, Staged
    pub fn write(&mut self, key: impl AsRef<[u8]>, value: impl AsRef<[u8]>) {
        self.staged_write(key.as_ref(), Some(value.as_ref()));
    }

    /// docs/spec/storage/segments.md, Staged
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

    /// docs/spec/storage/segments.md, Staged
    pub fn delete_range(&mut self, lower: impl AsRef<[u8]>, upper: impl AsRef<[u8]>) {
        self.overlay.delete_range(lower.as_ref(), upper.as_ref());
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub fn savepoint(&mut self) -> Savepoint {
        self.overlay.savepoint()
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub fn rollback_to(&mut self, savepoint: Savepoint) {
        self.overlay.rollback_to(savepoint);
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub fn release(&mut self, savepoint: Savepoint) {
        self.overlay.release(savepoint);
    }

    /// docs/spec/storage/segments.md, Staged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn staged_bytes(&self) -> usize {
        self.overlay.staged_bytes()
    }

    /// docs/spec/storage/lsm.yaml, Transacted
    #[must_use]
    pub fn staged(&self) -> bool {
        !self.overlay.is_empty()
    }

    /// docs/spec/storage/segments.md, Staged
    #[must_use]
    pub fn overlaid(&self, key: &[u8]) -> Option<Staged<'_>> {
        match self.overlay.get(key) {
            None if self.overlay.ranges.covers(key) => Some(Staged::Deleted),
            staged => staged,
        }
    }

    /// docs/spec/search/vector.yaml, Resident
    #[must_use]
    pub fn staged_within(&self, lower: &[u8], upper: &[u8]) -> bool {
        self.overlay
            .staged_from(lower)
            .is_some_and(|first| first < upper)
    }

    /// docs/spec/search/vector.yaml, Resident
    pub fn staged_points(&self, lower: &[u8], upper: &[u8], visit: &mut Point<'_>) -> bool {
        if self
            .overlay
            .ranges
            .from(lower)
            .is_some_and(|first| first < upper)
        {
            return false;
        }
        for item in self.overlay.within(
            std::ops::Bound::Included(lower),
            std::ops::Bound::Excluded(upper),
            false,
        ) {
            if let Ok(crate::frame::Item::Borrowed(key, value)) = item {
                visit(key, value);
            }
        }
        true
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    pub fn lend(&self, scratch: Option<Box<Scratch>>) {
        self.scratch.set(scratch);
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    pub fn scratch(&self) -> Option<Box<Scratch>> {
        let mut scratch = self.scratch.take();
        if let Some(scratch) = &mut scratch {
            scratch.release();
        }
        scratch
    }

    /// docs/spec/storage/lsm.yaml, Transacted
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
        // docs/spec/storage/segments.md, Admission
        if self.admit == Admit::Index {
            self.engine.cache.wrote();
            #[cfg(feature = "counters")]
            self.engine.cache.ended();
        }
        if self.overlay.roomy() {
            self.engine.restage(std::mem::take(&mut self.overlay));
        }
    }
}

/// docs/spec/storage/lsm.yaml, Counted; docs/spec/storage/segments.md, Sorted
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

/// docs/spec/storage/lsm.yaml, Counted; docs/spec/storage/segments.md, Sorted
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

/// docs/spec/storage/lsm.yaml, Counted; docs/spec/storage/segments.md, Sorted
#[cfg(feature = "counters")]
fn sorts(batches: &[Batch], instructions: &dyn Fn() -> u64) -> Result<Sorts, Error> {
    let held = |mem: &Mem| {
        (mem.memtables()
            .map(crate::memtable::Memtable::held)
            .sum::<usize>()
            + mem
                .sorted
                .as_deref()
                .map_or_default(crate::sorted::Sorted::held)) as u64
    };
    let mut mem = Mem::default();
    let mut stamp = 0u64;
    let mut out = Sorts::default();
    for batch in batches {
        let fresh = mem.memtable.held();
        let mut along = mem.shelve(batch.ops.points());
        for (key, value) in batch.ops.points() {
            stamp += 1;
            let placed = value.map(|value| along.place(value.len()));
            mem.write(key, placed, stamp);
        }
        let before = held(&mem);
        let run = mem.sorted.clone();
        let start = instructions();
        mem.settle(fresh, stamp, &mut Below::new(None, &[], |_| true))?;
        out.instructions += instructions() - start;
        if let Some(sorted) = mem.sorted.as_ref()
            && !run.as_ref().is_some_and(|run| Arc::ptr_eq(run, sorted))
        {
            out.sorts += 1;
            out.written += sorted.held() as u64;
            out.peak = out.peak.max(before + sorted.held() as u64);
        }
        out.commits += 1;
        out.held += held(&mem);
        out.peak = out.peak.max(held(&mem));
    }
    Ok(out)
}

/// docs/spec/storage/lsm.yaml, Counted; docs/spec/storage/segments.md, Sorted
#[cfg(feature = "counters")]
pub fn probe(
    batches: Vec<Batch>,
    instructions: &dyn Fn() -> u64,
    rounds: usize,
) -> Result<Probe, Error> {
    let settled = sorts(&batches, instructions)?;
    let mut mem = Mem::default();
    let mut stamp = 0u64;
    let mut logged = 0u64;
    for batch in batches {
        logged += crate::frame::size(batch.ops.ops())? as u64;
        let mut along = mem.shelve(batch.ops.points());
        for (key, value) in batch.ops.points() {
            stamp += 1;
            let placed = value.map(|value| along.place(value.len()));
            mem.write(key, placed, stamp);
        }
    }
    let sorted = crate::sorted::Draft::new(&mem.memtable, None, stamp)
        .advance(
            &mem.memtable,
            None,
            &mem.ranges,
            &mut Below::new(None, &[], |_| true),
            u64::MAX,
        )?
        .ok_or_else(|| Error::corrupt("a sorted run", "a whole sort left work"))?;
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
