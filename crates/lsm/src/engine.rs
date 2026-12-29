use std::cell::{Cell, RefCell};
use std::ops::{Bound, ControlFlow, Range};
use std::rc::Rc;
use std::sync::Arc;

use crate::cache::Cache;
use crate::cipher::{Cipher, Key};
use crate::frame::Framed;
use crate::log::{Journal, Log};
use crate::manifest::{Manifest, Slots};
use crate::probe::Probe;
use crate::range::Ranges;
use crate::segment::{self, Segment};
use crate::staged::{Layer, Savepoint, Staged};
use crate::version::{Below, Mem, Scratch, Version};
use crate::{Error, Io};

#[cfg(feature = "counters")]
#[path = "../../../bench/lsm/census.rs"]
mod census;
mod clear;
mod commit;
mod flush;
mod kept;
mod plan;
mod state;

pub use kept::{Kept, Passed, Replayed};
use state::{Asked, Claim, Clear, Files, Fold, Frozen, Journaled, Life, Published, Unnamed};
pub(crate) use state::{Hide, Opened};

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
    /// docs/spec/storage/lsm.yaml, Bounded; docs/spec/storage/segments.md, Pool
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
            files: 48,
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
    cache: Rc<Cache>,
    /// docs/spec/storage/lsm.yaml, Sealed
    cipher: Arc<Cipher>,
    /// docs/spec/storage/maintenance.md, Locks
    pub(crate) life: RefCell<state::Life>,
    /// docs/spec/storage/segments.md, Staged
    staging: RefCell<Layer>,
    /// docs/spec/storage/segments.md, Arc
    current: RefCell<Published>,
    /// docs/spec/storage/reads.md, Counts
    steps: Cell<u64>,
    /// docs/spec/storage/reads.md, Counts
    operations: Cell<u64>,
    /// docs/spec/storage/reads.md, Counts
    deletions: Cell<u64>,
    clears: Cell<u64>,
    marked: Cell<u64>,
    planned: Cell<u64>,
    beside: Cell<u64>,
    published: Cell<u64>,
    /// docs/spec/storage/lsm.yaml, Built
    built: RefCell<segment::Scratch>,
    idled: Cell<u64>,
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
    fn mean(&self) -> u64 {
        self.valued / self.values.max(1)
    }
}

/// docs/spec/storage/segments.md, Sorted
type Settle = fn(&mut Mem, usize, u64, &mut Below<'_>) -> Result<(), Error>;

/// docs/spec/storage/lsm.yaml, Opened
struct Recovered {
    live: Mem,
    log: Log,
    fold: Fold,
    stamp: u64,
    replayed: Replayed,
}

/// docs/spec/storage/end.md, Torn
#[cold]
#[optimize(size)]
#[inline(never)]
fn torn(next: u64) -> Error {
    Error::corrupt(
        "journal",
        format!("batch {next} of the store does not read, and later ones do"),
    )
}

impl Engine {
    /// docs/spec/storage/lsm.yaml, Opened
    pub fn delete(io: &dyn Io, name: &str) -> Result<(), Error> {
        io.delete(&format!("{name}.manifest"))?;
        Self::collect(io, &Self::unkept(io, name, &[])?)
    }

    /// docs/spec/storage/lsm.yaml, Opened
    pub fn holds(io: &dyn Io, name: &str) -> Result<bool, Error> {
        io.has(&format!("{name}.manifest"))
    }

    fn unkept(io: &dyn Io, name: &str, kept: &[u64]) -> Result<Vec<String>, Error> {
        let segments = format!("{name}.segment.");
        let mut files = io.names()?;
        files.retain(|file| {
            file.strip_prefix(&segments)
                .is_some_and(|id| !id.parse().is_ok_and(|id| kept.contains(&id)))
        });
        Ok(files)
    }

    fn collect(io: &dyn Io, files: &[String]) -> Result<(), Error> {
        let mut collected = Ok(());
        for file in files {
            let deleted = io.delete(file);
            collected = collected.and(deleted);
        }
        collected
    }

    /// docs/spec/storage/lsm.yaml, Opened; docs/spec/storage/cipher.md, Store
    #[expect(
        clippy::unused_result_ok,
        reason = "a file left behind is one no manifest names, which the next open's collection \
            deletes"
    )]
    fn keyed(
        io: &dyn Io,
        name: &str,
        key: &Key,
    ) -> Result<(Slots, Manifest, Arc<Cipher>, bool), Error> {
        let mut cipher = Cipher::new(key);
        // docs/spec/storage/lsm.yaml, Opened
        let mut manifest = Slots::newest(io, name, &cipher)?;
        let unkept = Self::unkept(io, name, &manifest.segments)?;
        let slots = Slots::open(io, name)?;
        slots.order()?;
        Self::collect(io, &unkept).ok();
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
        match Self::logged(io, name, options, key, journal, Mem::settle)? {
            (engine, Replayed::Whole, _) => Ok(engine),
            (_, Replayed::Holed { at }, _) => Err(torn(at)),
        }
    }

    /// docs/spec/storage/lsm.yaml, Opened; docs/spec/storage/end.md, Torn
    fn logged(
        io: Arc<dyn Io>,
        name: &str,
        options: Options,
        key: &Key,
        journal: &Arc<dyn Journal>,
        settle: Settle,
    ) -> Result<(Self, Replayed, [u8; 16]), Error> {
        let (slots, manifest, cipher, fresh) = Self::keyed(io.as_ref(), name, key)?;
        let store = manifest.store;
        let cache = Rc::new(Cache::new(options.cache));
        let segments = manifest
            .segments
            .iter()
            .map(|id| Segment::open(io.as_ref(), name, *id, &cache, &cipher).map(Rc::new))
            .collect::<Result<Rc<[_]>, _>>()?;
        let Recovered {
            live,
            log,
            fold,
            stamp,
            replayed,
        } = Self::replayed(
            journal,
            &manifest,
            &segments,
            (options.filtered, settle),
            fresh,
        )?;
        let running = Box::new(Opened {
            live,
            log,
            fold,
            merges: Vec::new(),
            clear: Clear::Idle,
            files: Files {
                slots,
                manifest,
                segments,
                retired: Vec::new(),
            },
            marked: Ranges::default(),
            wasted: 0,
            stamp,
            commits: 0,
            debt: 0,
            asked: Asked::Rest,
            hide: Hide::Unasked,
        });
        let current = Published::Reads(Rc::new(running.version(options.filtered)));
        let engine = Self {
            name: name.to_owned(),
            options,
            cache,
            cipher,
            life: RefCell::new(Life::Open(running)),
            staging: RefCell::default(),
            current: RefCell::new(current),
            steps: Cell::new(0),
            deletions: Cell::new(0),
            clears: Cell::new(0),
            marked: Cell::new(0),
            planned: Cell::new(0),
            beside: Cell::new(0),
            published: Cell::new(0),
            built: RefCell::new(segment::Scratch::default()),
            idled: Cell::new(0),
            operations: Cell::new(0),
            io,
        };
        Ok((engine, replayed, store))
    }

    /// docs/spec/storage/lsm.yaml, Opened; docs/spec/storage/end.md, Torn
    fn replayed(
        journal: &Arc<dyn Journal>,
        manifest: &Manifest,
        segments: &[Rc<Segment>],
        (filtered, settle): (fn(&[u8]) -> bool, Settle),
        fresh: bool,
    ) -> Result<Recovered, Error> {
        let from = manifest.frozen.map_or(manifest.first, |(_, first)| first);
        let mut frozen = manifest.frozen.map(|_| (Mem::default(), 0u64));
        let mut live = Mem::default();
        let mut live_bytes = 0u64;
        let mut stamp = 0;
        let mut next = from;
        let mut durable = from;
        let mut apply = |sequence: u64, synced: u64, payload: &[u8]| -> Result<Replayed, Error> {
            let (true, Ok(ops)) = (sequence == next, crate::frame::ops(payload)) else {
                return Ok(Replayed::Holed { at: next });
            };
            let span = Log::spanned(payload.len()) as u64;
            let (into, below) = match &mut frozen {
                Some((mem, bytes)) if sequence < manifest.first => {
                    *bytes += span;
                    (mem, None)
                }
                _ => {
                    live_bytes += span;
                    (&mut live, frozen.as_ref().map(|(mem, _)| mem))
                }
            };
            let before = into.memtable.held();
            let mut along = into.shelve(ops.iter().filter_map(|op| match op {
                Framed::Write(key, value) => Some((*key, Some(*value))),
                Framed::Delete(key) => Some((*key, None)),
                Framed::Range(..) => None,
            }));
            for op in ops {
                Self::replay(into, op, &mut along, &mut stamp);
            }
            // docs/spec/storage/segments.md, Sorted
            settle(
                into,
                before,
                stamp,
                &mut Below::new(below, segments, filtered),
            )
            .map_err(Error::sorted)?;
            next += 1;
            durable = durable.max(synced);
            Ok(Replayed::Whole)
        };
        let mut applied = Ok(Replayed::Whole);
        let walked = if fresh {
            Ok(())
        } else {
            journal.replay(&manifest.store, from, &mut |sequence, synced, payload| {
                if matches!(applied, Ok(Replayed::Whole)) {
                    applied = apply(sequence, synced, payload);
                }
            })
        };
        // docs/spec/storage/end.md, Torn
        let cut = match walked {
            Ok(()) => false,
            Err(Error::Corrupt { .. }) => true,
            Err(error) => return Err(error),
        };
        let replayed = match applied? {
            Replayed::Whole if cut || next < manifest.first => Replayed::Holed { at: next },
            replayed => replayed,
        };
        let mut log = Log::journaled(journal, manifest.store, (next, live_bytes, durable));
        let fold = match manifest.frozen.zip(frozen) {
            Some(((generation, _), (mut mem, bytes))) => {
                mem.hold();
                let rotated =
                    Log::journaled(journal, manifest.store, (manifest.first, bytes, durable));
                log.inherit(&rotated);
                Fold::Frozen(Frozen {
                    mem,
                    generation,
                    log: Journaled::Rotated(rotated),
                })
            }
            None => Fold::Rest,
        };
        Ok(Recovered {
            live,
            log,
            fold,
            stamp,
            replayed,
        })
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
    fn publish(&self, running: &mut Opened) {
        let mut version = running.version(self.options.filtered);
        let mut current = self.current.borrow_mut();
        // docs/spec/storage/lsm.yaml, Versioned
        if let Published::Reads(held) = &mut *current
            && let Some(held) = Rc::get_mut(held)
        {
            std::mem::swap(held, &mut version);
            drop(current);
            drop(version);
        } else {
            let replaced = std::mem::replace(&mut *current, Published::Reads(Rc::new(version)));
            drop(current);
            drop(replaced);
        }
        self.sweep(&mut running.files);
    }

    fn unnamed(&self, id: u64) -> Unnamed {
        Unnamed(Claim::Written {
            io: Arc::clone(&self.io),
            cache: Rc::clone(&self.cache),
            file: Segment::name(&self.name, id),
            id,
        })
    }

    /// docs/spec/storage/lsm.yaml, Versioned
    fn sweep(&self, files: &mut Files) {
        files
            .retired
            .extract_if(.., |segment| Rc::strong_count(segment) == 1)
            .for_each(|segment| drop(self.unnamed(segment.id)));
    }

    fn name_file(
        &self,
        files: &mut Files,
        next: Manifest,
        file: &mut Unnamed,
    ) -> Result<(), Error> {
        let published = files.slots.publish(&next, &self.cipher);
        if matches!(published, Ok(()) | Err(Error::Indeterminate)) {
            file.0 = Claim::Kept;
        }
        published?;
        files.manifest = next;
        Ok(())
    }

    fn splice(files: &mut Files, replaced: Range<usize>, segment: Segment) {
        let mut segments = files.segments.to_vec();
        files
            .retired
            .extend(segments.splice(replaced, std::iter::once(Rc::new(segment))));
        files.segments = segments.into();
    }

    /// docs/spec/storage/lsm.yaml, Failures
    fn end(&self, life: &mut Life) {
        drop(self.current.replace(Published::Ended));
        if let Ok(Some((_, running))) = life.running() {
            running.forsake();
            self.sweep(&mut running.files);
        }
        *life = Life::Ended;
        self.cache.closed();
    }

    /// docs/spec/storage/close.md, Terminal
    fn shut(&self, life: &mut Life, target: (u64, u64)) {
        drop(self.current.replace(Published::Closed));
        *life = Life::Closed { target };
        self.cache.clear();
        self.cache.closed();
    }

    /// docs/spec/storage/segments.md, Pin
    pub(crate) fn pin(&self) -> Result<Rc<Version>, Error> {
        match &*self.current.borrow() {
            Published::Reads(version) => Ok(Rc::clone(version)),
            Published::Closed => Err(Error::Fenced),
            Published::Ended => Err(Error::Ended),
        }
    }

    /// docs/spec/storage/lsm.yaml, Versioned
    pub fn version(&self) -> Result<u64, Error> {
        Ok(self.pin()?.commits)
    }

    /// docs/spec/storage/reads.md, Counts
    pub fn counters(&self) -> Counters {
        let (hits, misses, decoded) = self.cache.counts();
        Counters {
            operations: self.operations.get(),
            steps: self.steps(),
            hits,
            misses,
            decoded,
            deletions: self.deletions.get(),
            clears: self.clears.get(),
            marked: self.marked.get(),
            planned: self.planned.get(),
            beside: self.beside.get(),
            published: self.published.get(),
            idled: self.idled.get(),
        }
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub fn uncache(&self) {
        self.cache.clear();
    }

    /// docs/spec/storage/lsm.yaml, Sealed
    #[must_use]
    pub const fn cipher(&self) -> &Arc<Cipher> {
        &self.cipher
    }

    /// docs/spec/storage/reads.md, Counts
    pub fn steps(&self) -> u64 {
        self.steps.get()
    }
}

/// docs/spec/storage/lsm.yaml, Transacted
pub struct Transaction {
    engine: Rc<Engine>,
    overlay: Layer,
    /// docs/spec/storage/lsm.yaml, Transacted
    pinned: Option<Rc<Version>>,
    /// docs/spec/storage/lsm.yaml, Scanned
    scratch: Cell<Option<Box<Scratch>>>,
    /// docs/spec/storage/segments.md, Admission
    admit: Admit,
}

impl Transaction {
    /// docs/spec/storage/segments.md, Admission
    fn admitted(&self, admit: Admit) -> Admit {
        if admit == Admit::Pass || self.admit == Admit::Cache {
            admit
        } else {
            Admit::Index
        }
    }

    fn version(&self) -> Result<Rc<Version>, Error> {
        match &self.pinned {
            Some(version) => Ok(Rc::clone(version)),
            None => self.engine.pin(),
        }
    }

    pub fn read(&self, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        let mut found = None;
        self.read_as(key, self.admit, &mut |held| found = Some(held.to_vec()))?;
        Ok(found)
    }

    /// docs/spec/storage/lsm.yaml, Point
    pub fn read_as(
        &self,
        key: &[u8],
        admit: Admit,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, Error> {
        self.engine.operations.set(self.engine.operations.get() + 1);
        Probe::read(key);
        match self.overlaid(key) {
            Some(Staged::Value(value)) => {
                visit(value);
                Ok(true)
            }
            Some(Staged::Deleted) => Ok(false),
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
            .set(self.engine.operations.get() + keys.len() as u64);
        for key in keys {
            Probe::read(key);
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
        self.engine.operations.set(self.engine.operations.get() + 1);
        let version = self.version()?;
        let mut scratch = self.scratch.take().unwrap_or_default();
        let walk = Probe::scan(lower, visit, |visit| {
            version.visit_over(
                (&self.overlay, &mut scratch),
                (lower, upper),
                order,
                limit,
                self.admitted(admit),
                visit,
            )
        });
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
        self.engine
            .steps
            .set(self.engine.steps.get() + walk.stepped);
        self.engine.mark(walk)
    }

    /// docs/spec/storage/segments.md, Staged
    pub fn write(&mut self, key: impl AsRef<[u8]>, value: impl AsRef<[u8]>) {
        Probe::write(key.as_ref());
        self.overlay.write(key.as_ref(), value.as_ref());
    }

    /// docs/spec/storage/segments.md, Staged
    pub fn write_with(&mut self, key: &[u8], encode: &mut dyn FnMut(&mut Vec<u8>)) -> &[u8] {
        Probe::write(key);
        self.overlay.write_with(key, encode)
    }

    pub fn delete(&mut self, key: impl AsRef<[u8]>) {
        Probe::write(key.as_ref());
        self.overlay.delete(key.as_ref());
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

    /// docs/spec/storage/lsm.yaml, Transacted
    #[must_use]
    pub fn staged(&self) -> bool {
        !self.overlay.is_empty()
    }

    /// docs/spec/storage/segments.md, Staged
    #[must_use]
    pub fn overlaid(&self, key: &[u8]) -> Option<Staged<'_>> {
        self.overlay.get(key)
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
        let staged = self
            .overlay
            .within(Bound::Included(lower), Bound::Excluded(upper), false);
        for item in staged.flatten() {
            visit(item.key(), item.value());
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

/// docs/spec/storage/lsm.yaml, Opened
impl Drop for Engine {
    fn drop(&mut self) {
        if let Ok(Some((_, running))) = self.life.get_mut().running() {
            running.forsake();
        }
    }
}

impl Drop for Transaction {
    fn drop(&mut self) {
        // docs/spec/storage/segments.md, Admission
        if self.admit == Admit::Index {
            self.engine.cache.wrote();
            self.engine.cache.probe.ended();
        }
        if self.overlay.roomy() {
            self.engine.restage(std::mem::take(&mut self.overlay));
        }
    }
}
