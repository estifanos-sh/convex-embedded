//! Every file operation a store makes, counted by the class of file it reaches, for the bench
//! alone: a write that ends past the file's size grows it, which on APFS is a metadata
//! transaction (`maintenance.md`, Growth), and a sync on Apple is a whole device cache flush.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{Error, File, Io};

/// The files a store keeps, by what they hold.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Log,
    Manifest,
    Segment,
    Arena,
    /// The outbox's files of calls.
    Outbox,
    /// The outbox's kept files, which an open never reads (docs/spec/storage/outbox.md, Shelved).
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

    /// The class of the file `name`, as the engine, the arenas and the outbox name theirs.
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

/// What one class of file was asked to do.
#[derive(Clone, Copy, Default)]
pub struct Tally {
    pub writes: u64,
    pub bytes: u64,
    /// Writes that ended past the file's size, growing it.
    pub extends: u64,
    pub truncates: u64,
    pub syncs: u64,
    pub orders: u64,
    pub reads: u64,
    /// Bytes the reads asked for.
    pub fetched: u64,
    /// Times the file was asked its size, by the store or to count an extend.
    pub sizes: u64,
}

impl Tally {
    /// What was done since `before`.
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

/// The counters of every class.
pub struct Counts {
    classes: [[AtomicU64; 9]; Class::ALL.len()],
    full: AtomicU64,
    failing: AtomicU64,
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
            failing: AtomicU64::new(0),
        }
    }

    /// Fails every write longer than `bytes`, 0 none: a full disk a short write still fits.
    pub fn fill(&self, bytes: u64) {
        self.full.store(bytes, Ordering::Relaxed);
    }

    pub fn fail_after(&self, operations: Option<u64>) {
        self.failing.store(
            operations.map_or_default(|operations| operations.saturating_add(1)),
            Ordering::Relaxed,
        );
    }

    fn operate(&self, class: Class) -> Result<(), Error> {
        match self.failing.load(Ordering::Relaxed) {
            0 => Ok(()),
            1 => Err(Error::Io {
                file: class.label().to_owned(),
                detail: "the disk failed".to_owned(),
            }),
            left => {
                self.failing.store(left - 1, Ordering::Relaxed);
                Ok(())
            }
        }
    }

    /// Each class's tally so far, in [`Class::ALL`]'s order.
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

/// `Io` whose files' operations land in `counts`, each by its file's class.
pub struct Counted {
    io: Arc<dyn Io>,
    counts: &'static Counts,
}

struct CountedFile {
    file: Arc<dyn File>,
    class: Class,
    counts: &'static Counts,
    /// The file's size as its writes and truncates left it, [`UNKNOWN`] until the first learns
    /// it from the file: asking the file on every write would count a `fstat` the store never
    /// makes.
    size: AtomicU64,
}

const UNKNOWN: u64 = u64::MAX;

impl Counted {
    #[must_use]
    pub fn new(io: Arc<dyn Io>, counts: &'static Counts) -> Self {
        Self { io, counts }
    }

    /// `file`, opened outside an `Io`, its operations counted as `class`'s.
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
        Ok(Self::file(
            self.io.open(name)?,
            Class::of(name),
            self.counts,
        ))
    }

    fn delete(&self, name: &str) -> Result<(), Error> {
        self.io.delete(name)
    }

    fn retire(&self, name: &str) -> Result<(), Error> {
        self.io.retire(name)
    }

    fn has(&self, name: &str) -> Result<bool, Error> {
        self.io.has(name)
    }

    fn names(&self) -> Result<Vec<String>, Error> {
        self.io.names()
    }

    fn capacity(&self) -> Option<usize> {
        self.io.capacity()
    }
}

impl File for CountedFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error> {
        self.counts.add(self.class, READS, 1);
        self.counts.add(self.class, FETCHED, buffer.len() as u64);
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), Error> {
        self.counts.operate(self.class)?;
        let mut size = self.size.load(Ordering::Relaxed);
        if size == UNKNOWN {
            self.counts.add(self.class, SIZES, 1);
            size = self.file.size()?;
        }
        let end = at + bytes.len() as u64;
        let room = self.counts.full.load(Ordering::Relaxed);
        if room > 0 && bytes.len() as u64 > room {
            return Err(Error::Io {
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
        self.file.sync()
    }

    fn order(&self) -> Result<(), Error> {
        self.counts.operate(self.class)?;
        self.counts.add(self.class, ORDERS, 1);
        self.file.order()
    }

    fn size(&self) -> Result<u64, Error> {
        self.counts.add(self.class, SIZES, 1);
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        self.counts.operate(self.class)?;
        self.counts.add(self.class, TRUNCATES, 1);
        self.file.truncate(size)?;
        self.size.store(size, Ordering::Relaxed);
        Ok(())
    }
}

/// The cipher's messages, for the bench alone: those sealed and opened since the process began,
/// and, while [`Aead::record`] holds, every nonce drawn, so a gate counts any drawn twice.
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

    /// Messages sealed and opened so far.
    #[must_use]
    pub fn read(&self) -> (u64, u64) {
        (
            self.sealed.load(Ordering::Relaxed),
            self.opened.load(Ordering::Relaxed),
        )
    }

    /// Starts recording every nonce drawn, the record emptied.
    pub fn record(&self) {
        if let Ok(mut drawn) = self.drawn.lock() {
            *drawn = Some(std::collections::HashSet::new());
        }
        self.repeated.store(0, Ordering::Relaxed);
    }

    /// Stops recording: the nonces drawn while it held, and how many of them were drawn before.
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

/// What transactions touch, for the bench alone: while [`Touched::record`] holds, the key of every
/// point read and of every staged write or deletion, in the order made.
pub struct Touched {
    keys: std::sync::Mutex<Option<Keys>>,
}

/// The keys [`Touched`] holds, each with how it was touched.
pub type Keys = Vec<(Touch, Vec<u8>)>;

/// How a transaction touched a key.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Touch {
    Read,
    Write,
    Scan,
}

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

    /// Starts recording, the record emptied.
    pub fn record(&self) {
        if let Ok(mut keys) = self.keys.lock() {
            *keys = Some(Vec::new());
        }
    }

    /// What was recorded since [`Self::record`], recording stopped.
    #[must_use]
    pub fn take(&self) -> Keys {
        self.keys
            .lock()
            .ok()
            .and_then(|mut keys| keys.take())
            .unwrap_or_default()
    }
}

/// The two hooks the bench installs to count the work inside a named phase of the engine: entering
/// it and leaving it, as `storage::PHASES` has them.
pub static PHASES: std::sync::OnceLock<Hooks> = std::sync::OnceLock::new();

/// A phase's hooks: what enters it and what leaves it.
pub type Hooks = (fn(&'static str), fn());

/// A named phase of the engine's work, entered when built and left when dropped.
#[must_use]
pub struct Phase;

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
