//! docs/spec/storage/lsm.yaml, Counted; docs/spec/storage/maintenance.md, Growth

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::{Error, File, Io};

/// docs/spec/storage/lsm.yaml, Counted
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Log,
    Manifest,
    Segment,
    Arena,
    /// docs/spec/storage/lsm.yaml, Counted
    Outbox,
    /// docs/spec/storage/lsm.yaml, Counted; docs/spec/storage/outbox.md, Shelved
    Kept,
}

impl Class {
    pub const ALL: [Self; 6] = [
        Self::Log,
        Self::Manifest,
        Self::Segment,
        Self::Arena,
        Self::Outbox,
        Self::Kept,
    ];

    /// docs/spec/storage/lsm.yaml, Counted
    #[must_use]
    pub fn of(name: &str) -> Self {
        if name.contains(".log.") {
            Self::Log
        } else if name.ends_with(".manifest") {
            Self::Manifest
        } else if name.contains(".blob.") {
            Self::Arena
        } else if name.contains("-outbox-kept-") {
            Self::Kept
        } else if name.contains("-outbox-") {
            Self::Outbox
        } else {
            Self::Segment
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Log => "log",
            Self::Manifest => "manifest",
            Self::Segment => "segment",
            Self::Arena => "arena",
            Self::Outbox => "outbox",
            Self::Kept => "kept",
        }
    }
}

/// docs/spec/storage/lsm.yaml, Counted
#[derive(Clone, Copy, Default)]
pub struct Tally {
    pub writes: u64,
    pub bytes: u64,
    /// docs/spec/storage/lsm.yaml, Counted
    pub extends: u64,
    pub truncates: u64,
    pub syncs: u64,
    pub orders: u64,
    pub reads: u64,
    /// docs/spec/storage/lsm.yaml, Counted
    pub fetched: u64,
    /// docs/spec/storage/lsm.yaml, Counted
    pub sizes: u64,
}

impl Tally {
    /// docs/spec/storage/lsm.yaml, Counted
    #[must_use]
    pub const fn since(self, before: Self) -> Self {
        Self {
            writes: self.writes - before.writes,
            bytes: self.bytes - before.bytes,
            extends: self.extends - before.extends,
            truncates: self.truncates - before.truncates,
            syncs: self.syncs - before.syncs,
            orders: self.orders - before.orders,
            reads: self.reads - before.reads,
            fetched: self.fetched - before.fetched,
            sizes: self.sizes - before.sizes,
        }
    }
}

const WRITES: usize = 0;
const BYTES: usize = 1;
const EXTENDS: usize = 2;
const TRUNCATES: usize = 3;
const SYNCS: usize = 4;
const ORDERS: usize = 5;
const READS: usize = 6;
const FETCHED: usize = 7;
const SIZES: usize = 8;

/// docs/spec/storage/lsm.yaml, Counted
pub struct Counts {
    classes: [[AtomicU64; 9]; Class::ALL.len()],
    full: AtomicU64,
    refused: AtomicU64,
    failing: AtomicU64,
    once: AtomicBool,
}

impl Default for Counts {
    fn default() -> Self {
        Self::new()
    }
}

impl Counts {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            classes: [const { [const { AtomicU64::new(0) }; 9] }; Class::ALL.len()],
            full: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            failing: AtomicU64::new(0),
            once: AtomicBool::new(false),
        }
    }

    /// docs/spec/storage/lsm.yaml, Counted
    pub fn fill(&self, bytes: u64) {
        self.full.store(bytes, Ordering::Relaxed);
    }

    /// docs/spec/storage/lsm.yaml, Counted
    pub fn refuse(&self, class: Option<Class>) {
        self.refused.store(
            class.map_or_default(|class| class as u64 + 1),
            Ordering::Relaxed,
        );
    }

    /// docs/spec/storage/end.md, Failed
    pub fn fail_once(&self, operations: u64) {
        self.fail_after(Some(operations));
        self.once.store(true, Ordering::Relaxed);
    }

    pub fn fail_after(&self, operations: Option<u64>) {
        self.once.store(false, Ordering::Relaxed);
        self.failing.store(
            operations.map_or_default(|operations| operations.saturating_add(1)),
            Ordering::Relaxed,
        );
    }

    fn operate(&self, class: Class) -> Result<(), Error> {
        match self.failing.load(Ordering::Relaxed) {
            0 => Ok(()),
            1 => {
                if self.once.swap(false, Ordering::Relaxed) {
                    self.failing.store(0, Ordering::Relaxed);
                }
                Err(Error::Io {
                    file: class.label().to_owned(),
                    detail: "the disk failed".to_owned(),
                })
            }
            left => {
                self.failing.store(left - 1, Ordering::Relaxed);
                Ok(())
            }
        }
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[must_use]
    pub fn read(&self) -> [Tally; Class::ALL.len()] {
        self.classes.each_ref().map(|class| {
            let at = |field: usize| class[field].load(Ordering::Relaxed);
            Tally {
                writes: at(WRITES),
                bytes: at(BYTES),
                extends: at(EXTENDS),
                truncates: at(TRUNCATES),
                syncs: at(SYNCS),
                orders: at(ORDERS),
                reads: at(READS),
                fetched: at(FETCHED),
                sizes: at(SIZES),
            }
        })
    }

    fn add(&self, class: Class, field: usize, count: u64) {
        self.classes[class as usize][field].fetch_add(count, Ordering::Relaxed);
    }
}

/// docs/spec/storage/lsm.yaml, Counted
pub struct Counted {
    io: Arc<dyn Io>,
    counts: &'static Counts,
}

struct CountedFile {
    file: Arc<dyn File>,
    class: Class,
    counts: &'static Counts,
    /// docs/spec/storage/lsm.yaml, Counted
    size: AtomicU64,
}

const UNKNOWN: u64 = u64::MAX;

impl Counted {
    #[must_use]
    pub fn new(io: Arc<dyn Io>, counts: &'static Counts) -> Self {
        Self { io, counts }
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[must_use]
    pub fn file(file: Arc<dyn File>, class: Class, counts: &'static Counts) -> Arc<dyn File> {
        Arc::new(CountedFile {
            file,
            class,
            counts,
            size: AtomicU64::new(UNKNOWN),
        })
    }
}

impl Io for Counted {
    fn open(&self, name: &str) -> Result<Arc<dyn File>, Error> {
        let _open = Phase::enter("file open");
        Ok(Self::file(
            self.io.open(name)?,
            Class::of(name),
            self.counts,
        ))
    }

    fn delete(&self, name: &str) -> Result<(), Error> {
        let _delete = Phase::enter("file delete");
        self.io.delete(name)
    }

    fn retire(&self, name: &str) -> Result<(), Error> {
        let _retire = Phase::enter("file retire");
        self.io.retire(name)
    }

    fn has(&self, name: &str) -> Result<bool, Error> {
        self.io.has(name)
    }

    fn names(&self) -> Result<Vec<String>, Error> {
        self.io.names()
    }
}

impl File for CountedFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error> {
        self.counts.add(self.class, READS, 1);
        self.counts.add(self.class, FETCHED, buffer.len() as u64);
        let _read = Phase::enter("file read");
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), Error> {
        let _write = Phase::enter("file write");
        self.counts.operate(self.class)?;
        let mut size = self.size.load(Ordering::Relaxed);
        if size == UNKNOWN {
            self.counts.add(self.class, SIZES, 1);
            size = self.file.size()?;
        }
        let end = at + bytes.len() as u64;
        let room = self.counts.full.load(Ordering::Relaxed);
        let refused = self.counts.refused.load(Ordering::Relaxed) == self.class as u64 + 1;
        if refused || (room > 0 && end.saturating_sub(size) > room) {
            return Err(Error::Full {
                file: self.class.label().to_owned(),
                detail: "the disk is full".to_owned(),
            });
        }
        self.counts.add(self.class, WRITES, 1);
        self.counts.add(self.class, BYTES, bytes.len() as u64);
        if end > size {
            self.counts.add(self.class, EXTENDS, 1);
        }
        self.file.write(at, bytes)?;
        self.size.store(size.max(end), Ordering::Relaxed);
        Ok(())
    }

    fn sync(&self) -> Result<(), Error> {
        self.counts.operate(self.class)?;
        self.counts.add(self.class, SYNCS, 1);
        let _sync = Phase::enter("file sync");
        self.file.sync()
    }

    fn order(&self) -> Result<(), Error> {
        self.counts.operate(self.class)?;
        self.counts.add(self.class, ORDERS, 1);
        let _order = Phase::enter("file order");
        self.file.order()
    }

    fn start(&self, at: u64, len: u64) -> Result<(), Error> {
        self.file.start(at, len)
    }

    fn size(&self) -> Result<u64, Error> {
        self.counts.add(self.class, SIZES, 1);
        let _size = Phase::enter("file size");
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        let _truncate = Phase::enter("file truncate");
        self.counts.operate(self.class)?;
        self.counts.add(self.class, TRUNCATES, 1);
        self.file.truncate(size)?;
        self.size.store(size, Ordering::Relaxed);
        Ok(())
    }
}

/// docs/spec/storage/lsm.yaml, Counted
pub struct Aead {
    sealed: AtomicU64,
    opened: AtomicU64,
    drawn: std::sync::Mutex<Option<std::collections::HashSet<[u8; crate::NONCE]>>>,
    repeated: AtomicU64,
}

pub static AEAD: Aead = Aead {
    sealed: AtomicU64::new(0),
    opened: AtomicU64::new(0),
    drawn: std::sync::Mutex::new(None),
    repeated: AtomicU64::new(0),
};

impl Aead {
    pub(crate) fn seal(&self, nonce: &[u8; crate::NONCE]) {
        self.sealed.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut drawn) = self.drawn.lock()
            && let Some(drawn) = drawn.as_mut()
            && !drawn.insert(*nonce)
        {
            self.repeated.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn open(&self) {
        self.opened.fetch_add(1, Ordering::Relaxed);
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[must_use]
    pub fn read(&self) -> (u64, u64) {
        (
            self.sealed.load(Ordering::Relaxed),
            self.opened.load(Ordering::Relaxed),
        )
    }

    /// docs/spec/storage/lsm.yaml, Counted
    pub fn record(&self) {
        if let Ok(mut drawn) = self.drawn.lock() {
            *drawn = Some(std::collections::HashSet::new());
        }
        self.repeated.store(0, Ordering::Relaxed);
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[must_use]
    pub fn recorded(&self) -> (u64, u64) {
        let drawn = self
            .drawn
            .lock()
            .ok()
            .and_then(|mut drawn| drawn.take())
            .map_or_default(|drawn| drawn.len() as u64);
        let repeated = self.repeated.swap(0, Ordering::Relaxed);
        (drawn + repeated, repeated)
    }
}

/// docs/spec/storage/lsm.yaml, Counted
pub struct Touched {
    keys: std::sync::Mutex<Option<Keys>>,
}

/// docs/spec/storage/lsm.yaml, Counted
pub type Keys = Vec<(Touch, Vec<u8>)>;

/// docs/spec/storage/lsm.yaml, Counted
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Touch {
    Read,
    Write,
    Scan,
    Visited,
}

/// docs/spec/storage/lsm.yaml, Clock
pub static CACHE: AtomicU64 = AtomicU64::new(0);

/// docs/spec/storage/lsm.yaml, Counted
pub static HELD: AtomicU64 = AtomicU64::new(0);

/// docs/spec/storage/lsm.yaml, Counted, Backlog
pub static REPLACED: AtomicU64 = AtomicU64::new(0);

/// docs/spec/storage/lsm.yaml, Counted, Backlog
pub static LOGGED: AtomicU64 = AtomicU64::new(0);

/// docs/spec/storage/lsm.yaml, Counted, Backlog
pub static PASSED: AtomicU64 = AtomicU64::new(0);

/// docs/spec/storage/lsm.yaml, Counted, Backlog
pub static UNRETIRED: AtomicU64 = AtomicU64::new(0);

/// docs/spec/storage/lsm.yaml, Counted, Backlog
pub static EXCEEDED: AtomicU64 = AtomicU64::new(0);

/// docs/spec/storage/lsm.yaml, Built
pub static RESERVED: AtomicU64 = AtomicU64::new(0);

/// docs/spec/storage/lsm.yaml, Built
pub static COLD: AtomicU64 = AtomicU64::new(0);

/// docs/spec/storage/lsm.yaml, Built
pub static OUTGROWN: AtomicU64 = AtomicU64::new(0);

/// docs/spec/storage/lsm.yaml, Built
pub(crate) fn outgrown(held: usize, now: usize) {
    if now != held {
        OUTGROWN.fetch_add(1, Ordering::Relaxed);
    }
}

/// docs/spec/storage/lsm.yaml, Built
pub static RETAINED: AtomicU64 = AtomicU64::new(0);

/// docs/spec/storage/lsm.yaml, Built
pub static WRITTEN: AtomicU64 = AtomicU64::new(0);

/// docs/spec/storage/lsm.yaml, Bounded
pub static FILTERED: AtomicU64 = AtomicU64::new(0);

/// docs/spec/storage/lsm.yaml, Bounded
pub static WAITED: AtomicU64 = AtomicU64::new(0);

/// docs/spec/storage/lsm.yaml, Counted
pub static SPANS: Spans = Spans::new(&SLOTS_HELD);

/// docs/spec/storage/lsm.yaml, Counted
static SLOTS_HELD: Slots = [const { Slot::vacant() }; SLOTS];

/// docs/spec/storage/lsm.yaml, Counted
pub const SLOTS: usize = 1 << 17;

/// docs/spec/storage/lsm.yaml, Counted
pub type Slots = [Slot; SLOTS];

/// docs/spec/storage/lsm.yaml, Counted
pub const UNITS: u64 = 1 << 16;

/// docs/spec/storage/lsm.yaml, Counted
pub(crate) const PARTITION: u64 = 1 << 32;
/// docs/spec/storage/lsm.yaml, Counted
pub(crate) const FILTER: u64 = 2 << 32;
/// docs/spec/storage/lsm.yaml, Counted
pub(crate) const TABLE: u64 = 3 << 32;
/// docs/spec/storage/segments.md, Admission
const FETCH: u64 = 1 << 62;
/// docs/spec/storage/segments.md, Admission
const HELD_BY: u64 = 1 << 61;
/// docs/spec/storage/segments.md, Admission
const BLOCKS: u32 = 32;
/// docs/spec/storage/segments.md, Admission
pub(crate) const SCANNED: usize = 2;
/// docs/spec/storage/segments.md, Admission
const BEGUN: u64 = 1 << 29;

/// docs/spec/storage/lsm.yaml, Counted
pub struct Slot {
    owner: AtomicU64,
    unit: AtomicU64,
    epoch: AtomicU64,
}

impl Slot {
    #[must_use]
    pub const fn vacant() -> Self {
        Self {
            owner: AtomicU64::new(0),
            unit: AtomicU64::new(0),
            epoch: AtomicU64::new(0),
        }
    }
}

/// docs/spec/storage/lsm.yaml, Counted
pub struct Spans {
    slots: &'static Slots,
    probed: AtomicU64,
    epochs: AtomicU64,
    open: AtomicU64,
    placed: AtomicU64,
    caches: AtomicU64,
    reached: AtomicU64,
    refetched: AtomicU64,
    writes: AtomicU64,
    held: AtomicU64,
    reheld: AtomicU64,
    full: std::sync::atomic::AtomicBool,
}

impl Spans {
    #[must_use]
    pub const fn new(slots: &'static Slots) -> Self {
        Self {
            slots,
            probed: AtomicU64::new(0),
            epochs: AtomicU64::new(0),
            open: AtomicU64::new(0),
            placed: AtomicU64::new(0),
            caches: AtomicU64::new(0),
            reached: AtomicU64::new(0),
            refetched: AtomicU64::new(0),
            writes: AtomicU64::new(0),
            held: AtomicU64::new(0),
            reheld: AtomicU64::new(0),
            full: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// docs/spec/storage/lsm.yaml, Counted
    pub fn begin(&self) {
        self.placed.store(0, Ordering::Relaxed);
        let epoch = self.epochs.fetch_add(1, Ordering::Relaxed) + 1;
        self.open.store(epoch, Ordering::Relaxed);
    }

    /// docs/spec/storage/lsm.yaml, Counted
    pub fn end(&self) {
        self.open.store(0, Ordering::Relaxed);
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[must_use]
    pub fn reached(&self) -> u64 {
        self.reached.load(Ordering::Relaxed)
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[must_use]
    pub fn probed(&self) -> u64 {
        self.probed.load(Ordering::Relaxed)
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[must_use]
    pub fn full(&self) -> bool {
        self.full.load(Ordering::Relaxed)
    }

    /// docs/spec/storage/lsm.yaml, Counted
    pub fn cache(&self) -> u64 {
        self.caches.fetch_add(1, Ordering::Relaxed)
    }

    /// docs/spec/storage/lsm.yaml, Counted
    pub fn reach(&self, cache: u64, segment: u64, unit: u64) {
        if self.place(cache, segment, unit, true) == Some(true) {
            self.reached.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// docs/spec/storage/segments.md, Admission
    pub fn fetch(&self, cache: u64, segment: u64, unit: u64) {
        if self.place(cache, segment, unit | FETCH, true) == Some(false) {
            self.refetched.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// docs/spec/storage/segments.md, Admission
    #[must_use]
    pub fn refetched(&self) -> u64 {
        self.refetched.load(Ordering::Relaxed)
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn write(&self) -> u64 {
        self.writes.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn hold(&self, (cache, write): (u64, u64), (segment, block): (u64, u64)) {
        if self.place(cache, segment, Self::held_by(write, block), true) == Some(true) {
            self.held.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// docs/spec/storage/segments.md, Admission
    #[must_use]
    pub fn held(&self) -> u64 {
        self.held.load(Ordering::Relaxed)
    }

    /// docs/spec/storage/segments.md, Admission
    pub(crate) fn hold_fetched(&self, (cache, write): (u64, u64), (segment, block): (u64, u64)) {
        if self.place(cache, segment, Self::held_by(write, block), false) == Some(false) {
            self.reheld.fetch_add(1, Ordering::Relaxed);
        }
    }

    const fn held_by(write: u64, block: u64) -> u64 {
        HELD_BY | (write % BEGUN) << BLOCKS | block
    }

    /// docs/spec/storage/segments.md, Admission
    #[must_use]
    pub fn reheld(&self) -> u64 {
        self.reheld.load(Ordering::Relaxed)
    }

    /// docs/spec/storage/lsm.yaml, Counted
    fn place(&self, cache: u64, segment: u64, unit: u64, keeps: bool) -> Option<bool> {
        let slots = self.slots;
        let owner = cache << 40 | segment;
        let epoch = self.open.load(Ordering::Relaxed);
        if epoch == 0 {
            return None;
        }
        let hash = (owner ^ unit.rotate_left(29)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut at = usize::try_from(hash >> (u64::BITS - SLOTS.trailing_zeros())).unwrap_or(0);
        for _ in 0..SLOTS {
            let Some(slot) = slots.get(at) else {
                break;
            };
            self.probed.fetch_add(1, Ordering::Relaxed);
            if slot.epoch.load(Ordering::Relaxed) != epoch {
                if !keeps {
                    return None;
                }
                if self.placed.fetch_add(1, Ordering::Relaxed) >= UNITS {
                    break;
                }
                slot.owner.store(owner, Ordering::Relaxed);
                slot.unit.store(unit, Ordering::Relaxed);
                slot.epoch.store(epoch, Ordering::Relaxed);
                return Some(true);
            }
            if slot.owner.load(Ordering::Relaxed) == owner
                && slot.unit.load(Ordering::Relaxed) == unit
            {
                return Some(false);
            }
            at = (at + 1) % SLOTS;
        }
        self.full.store(true, Ordering::Relaxed);
        None
    }
}

/// docs/spec/storage/lsm.yaml, Counted
pub static UNPACKED: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

pub static TOUCHED: Touched = Touched {
    keys: std::sync::Mutex::new(None),
};

impl Touched {
    pub(crate) fn touch(&self, touch: Touch, key: &[u8]) {
        if let Ok(mut keys) = self.keys.lock()
            && let Some(keys) = keys.as_mut()
        {
            keys.push((touch, key.to_vec()));
        }
    }

    /// docs/spec/storage/lsm.yaml, Counted
    pub fn record(&self) {
        if let Ok(mut keys) = self.keys.lock() {
            *keys = Some(Vec::new());
        }
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[must_use]
    pub fn take(&self) -> Keys {
        self.keys
            .lock()
            .ok()
            .and_then(|mut keys| keys.take())
            .unwrap_or_default()
    }
}

/// docs/spec/storage/lsm.yaml, Counted
pub static PHASES: std::sync::OnceLock<Hooks> = std::sync::OnceLock::new();

/// docs/spec/storage/lsm.yaml, Counted
pub type Hooks = (fn(&'static str), fn());

/// docs/spec/storage/lsm.yaml, Counted
#[must_use]
pub struct Phase;

/// docs/spec/storage/lsm.yaml, Counted
pub fn locked<'a, T>(
    mutex: &'a std::sync::Mutex<T>,
    label: &'static str,
) -> std::sync::MutexGuard<'a, T> {
    match mutex.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            let _wait = Phase::enter(label);
            mutex
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        }
    }
}

impl Phase {
    pub fn enter(label: &'static str) -> Self {
        if let Some((enter, _)) = PHASES.get() {
            enter(label);
        }
        Self
    }
}

impl Drop for Phase {
    fn drop(&mut self) {
        if let Some((_, leave)) = PHASES.get() {
            leave();
        }
    }
}
