use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

use crate::arena::Arenas;
use crate::error::StorageError;
use crate::guarded::Guarded;
use crate::keyspace::names::Names;
use crate::keyspace::{Keys, engine};
use crate::outbox::{Frame, Outbox, RESERVE, Restored, Restorer};

#[cfg(feature = "counters")]
mod cuts;
#[cfg(feature = "counters")]
pub use cuts::{Cuts, cuts};
#[cfg(feature = "counters")]
mod misheld;
#[cfg(feature = "counters")]
pub use misheld::{Misheld, misheld};

#[cold]
#[optimize(size)]
#[inline(never)]
fn not_run() -> StorageError {
    StorageError::Invariant("keyspace work did not run".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unopened() -> StorageError {
    StorageError::Invariant("a savepoint names no open transaction".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unset() -> StorageError {
    StorageError::Invariant("a write reached a store its setup has not laid out".to_owned())
}

/// docs/spec/storage/close.md, Steps
/// docs/spec/storage/lifecycle.yaml, Store
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Life {
    Unset,
    Setup,
    Laid,
    Fenced,
    Closed,
    Ended(End),
    Freed(End),
}

/// docs/spec/storage/end.md, Corrupt
/// docs/spec/storage/lifecycle.yaml, End
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Failed,
    Corrupt,
}

#[derive(Clone, Copy)]
enum Event {
    Begun,
    Set(bool),
    Found,
    Fence,
    Close,
    End(End),
    Free,
}

impl Life {
    const fn moved(self, event: Event) -> Self {
        match (self, event) {
            (Self::Unset, Event::Begun) => Self::Setup,
            (Self::Setup, Event::Set(true))
            | (Self::Unset | Self::Setup | Self::Laid, Event::Found) => Self::Laid,
            (Self::Setup, Event::Set(false)) => Self::Unset,
            (Self::Unset | Self::Setup | Self::Laid, Event::Fence) => Self::Fenced,
            (Self::Fenced, Event::Close) => Self::Closed,
            (
                Self::Unset | Self::Setup | Self::Laid | Self::Fenced | Self::Ended(End::Failed),
                Event::End(end),
            ) => Self::Ended(end),
            (Self::Ended(end), Event::Free) => Self::Freed(end),
            (
                Self::Setup
                | Self::Laid
                | Self::Fenced
                | Self::Closed
                | Self::Ended(_)
                | Self::Freed(_),
                Event::Begun,
            )
            | (
                Self::Unset
                | Self::Laid
                | Self::Fenced
                | Self::Closed
                | Self::Ended(_)
                | Self::Freed(_),
                Event::Set(_),
            )
            | (
                Self::Fenced | Self::Closed | Self::Ended(_) | Self::Freed(_),
                Event::Found | Event::Fence,
            )
            | (
                Self::Unset
                | Self::Setup
                | Self::Laid
                | Self::Closed
                | Self::Ended(_)
                | Self::Freed(_),
                Event::Close,
            )
            | (Self::Ended(End::Corrupt) | Self::Closed | Self::Freed(_), Event::End(_))
            | (
                Self::Unset
                | Self::Setup
                | Self::Laid
                | Self::Fenced
                | Self::Closed
                | Self::Freed(_),
                Event::Free,
            ) => self,
        }
    }

    /// docs/spec/storage/close.md, Ended
    pub(crate) const fn refusal(self) -> Option<StorageError> {
        match self {
            Self::Unset | Self::Setup | Self::Laid => None,
            Self::Fenced | Self::Closed => Some(StorageError::Closed),
            Self::Ended(_) | Self::Freed(_) => Some(StorageError::Ended),
        }
    }
}

// The engine's blocks and the partitions of its segments' block indexes and filters are held
// within `CACHE` bytes, evicted by CLOCK, one whose reference bit is clear first (`lsm` `Cache`),
// and only a query's reads admit them (docs/spec/storage/segments.md, Admission); beside them the
// writes of the current log and of one frozen while it folds, each a sorted run of one entry a
// key, the live one under a memtable of every version within a third of the two
// (docs/spec/storage/segments.md, Sorted), at most three `BACKLOG`s of log between them, and each
// segment's table, some 20 bytes and a key for each 4 KiB of index and filter. The field store
// caches no decoded field: each is decoded for the operation that reads it (`store/fields.rs`,
// `Residents`). Maintenance scales with the backlog and holds its laws at any size: a store of
// `S` bytes keeps `log3(S / BACKLOG) + 1` levels and rewrites each byte once a level, and a commit
// accrues the share of the work owed that its bytes take of the room left before the backlog, so
// each threefold shrink of the backlog costs one more rewrite of each byte; a 200 MB store keeps 4
// levels, and the browser's 48 file handles hold a store of ten. Every budget is a whole number of
// pages: 64 KiB in WebAssembly, 16 KiB on iOS, 4 or 16 KiB on Android.
//
// One budget on every host (owner, 2026-11-30). The browser: linear memory only grows
// (WebAssembly `Memory.grow`, MDN), so every byte the engine ever holds stays the worker's until
// the page goes, in a renderer the OS reclaims under pressure (iOS Safari's WebContent process
// runs under jetsam). iOS: jetsam ends an app whose footprint passes a limit Apple does not
// publish, far lower for extensions and in the background ("Identifying high-memory use with
// jetsam event reports", "Reducing your app's memory use", Apple Developer Documentation), and
// Apple's malloc keeps the pages a peak dirtied charged to the footprint after they are freed.
// Android: the low-memory killer ends processes by `oom_score_adj` under pressure, background and
// cached first, native heap counted in their PSS, and `ActivityManager.getMemoryClass` grants as
// little as a 16 MiB heap on the smallest devices ("Overview of memory management", "Manage your
// app's memory", Android Developers). Desktop and Node hold the same: a store is one library
// inside an application that owns the rest of the memory, and a deeper cache or backlog there
// saved 7% of the segment writes for some 9.6 MiB of footprint at 100,000 rows.
const BACKLOG: u64 = 4 * 1024 * 1024;
const CACHE: usize = 8 * 1024 * 1024;

/// Files a store's pool holds, on every host: the browser worker opens as many OPFS sync access
/// handles, enough for a store of ten levels, where `WebKit` refuses one past about 250.
#[cfg(not(target_arch = "wasm32"))]
const SLOTS: usize = 48;

/// The name of the store's engine in its pool, which names no path: a store's pool copied to
/// another path, as a crash image is, opens as the same store.
const STORE: &str = "store";

/// Bytes of engine work one frame of a host's step budget stands for.
pub(crate) const FRAME: u64 = 2048;

/// What one store operation sets up and the next reuses: the buffers the keyspaces build keys
/// in, and what the engine's scans set up (`lsm::Scratch`), which holds nothing a scan read.
#[derive(Default)]
struct Spare {
    keys: Vec<Vec<u8>>,
    scans: lsm::Scratch,
}

/// The store over the log-structured engine: typed keyspace work runs inside the open
/// transaction, or alone in one committed at once.
pub(crate) struct Driver {
    engine: Arc<lsm::Engine>,
    /// The arenas a file's bytes lie in, two files of the same pool beside the engine's.
    arenas: Arenas,
    open: Guarded<Open>,
    names: Guarded<Names>,
    kept: Guarded<crate::keyspace::kept::Kept>,
    /// What one operation sets up and the next reuses.
    spare: Guarded<Spare>,
    generation: AtomicI64,
    life: Guarded<Life>,
    /// Whether a commit returns only once it is durable: a FULL commit.
    full: AtomicBool,
    /// The budget in frames of the step the last commit's wake handed out, until a host takes it:
    /// every commit wakes the machine, so whatever committed, its debt is owed a queued step.
    due: AtomicU64,
    /// The outbox, which is the engine's log too (docs/spec/storage/outbox.md, Batch).
    outbox: Arc<Guarded<Outbox>>,
    #[cfg(feature = "counters")]
    unsynced: AtomicBool,
    fences: AtomicU64,
}

/// The outbox as the engine's journal (docs/spec/storage/outbox.md, Batch): each commit's batch
/// rides in the outbox frame of the calls it committed.
struct Journal(Arc<Guarded<Outbox>>);

/// An outbox failure as the engine's: its own engine error, else a read or write that failed.
#[cold]
#[optimize(size)]
#[inline(never)]
fn journal(error: StorageError) -> lsm::Error {
    match error {
        StorageError::Engine(error) => error,
        other => lsm::Error::Io {
            file: "outbox".to_owned(),
            detail: other.to_string(),
        },
    }
}

impl lsm::Journal for Journal {
    fn append(
        &self,
        store: &[u8; 16],
        sequence: u64,
        synced: u64,
        size: usize,
        encode: &mut dyn FnMut(&mut Vec<u8>),
    ) -> Result<(), lsm::Error> {
        self.0.lock().batch(store, sequence, synced, size, encode)
    }

    fn sync(&self) -> Result<(), lsm::Error> {
        self.0
            .lock()
            .synced()
            .map_err(|_| lsm::Error::Indeterminate)
    }

    fn order(&self) -> Result<(), lsm::Error> {
        self.0
            .lock()
            .order()
            .map(|_| ())
            .map_err(|_| lsm::Error::Indeterminate)
    }

    fn replay(
        &self,
        store: &[u8; 16],
        from: u64,
        apply: &mut dyn FnMut(u64, u64, &[u8]),
    ) -> Result<(), lsm::Error> {
        self.0.lock().replay(store, from, apply).map_err(journal)
    }

    fn retire(&self, store: &[u8; 16], sequence: u64) {
        self.0.lock().retire(store, sequence);
    }
}

#[cfg_attr(
    target_pointer_width = "64",
    expect(
        clippy::large_enum_variant,
        reason = "on 64-bit targets the transaction outweighs the idle frames; boxing adds an allocation on every begin"
    )
)]
enum Open {
    Idle {
        frames: Vec<Frame>,
    },
    Begun {
        txn: lsm::Transaction,
        /// What the open transaction writes to the outbox, in its commit's frame.
        frames: Vec<Frame>,
        /// The highest creation time and commit sequence the open transaction wrote, which its
        /// commit raises the store's marks to.
        creation_time: f64,
        commit_seq: i64,
        /// The highest commit sequence whose push the open transaction queued: the queue's entry
        /// keeps that sequence durably, so the commit writes no mark for it.
        queued: i64,
    },
}

impl Open {
    fn txn(&mut self) -> Option<&mut lsm::Transaction> {
        match self {
            Self::Begun { txn, .. } => Some(txn),
            Self::Idle { .. } => None,
        }
    }

    fn end(&mut self) -> Option<(lsm::Transaction, Vec<Frame>)> {
        match std::mem::replace(self, Self::Idle { frames: Vec::new() }) {
            Self::Begun { txn, frames, .. } => Some((txn, frames)),
            Self::Idle { mut frames } => {
                frames.clear();
                *self = Self::Idle { frames };
                None
            }
        }
    }
}

/// A point in the open transaction a unit of its work is taken back to alone: its staged keys,
/// outbox frames and names (docs/spec/storage/durability.md, Savepoint).
pub(crate) struct Savepoint {
    staged: lsm::Savepoint,
    frames: usize,
    joined: usize,
    names: crate::keyspace::names::Mark,
    kept: crate::keyspace::kept::Mark,
    queued: i64,
}

impl Driver {
    /// Opens the store at `path` under `key` (docs/spec/storage/cipher.md, Key).
    pub(crate) fn open(path: &str, key: &lsm::Key) -> Result<Self, StorageError> {
        let io = Self::io(path)?;
        if path.starts_with(":memory:") {
            return Self::named(&io, Self::name(path), Self::outbox(path, false, key)?, key);
        }
        let proved = lsm::Engine::holds(io.as_ref(), STORE).map_err(engine)?;
        let outbox = Self::outbox(path, proved, key)?;
        Self::named(&io, STORE, outbox, key)
    }

    /// The outbox's four files beside the store at `path`; they lie outside the pool, so nothing
    /// the engine writes can reach them. `proved` is whether the pool holds the store's manifest.
    /// The outbox is sealed under the store's key (docs/spec/storage/outbox.md, Key).
    fn outbox(path: &str, proved: bool, key: &lsm::Key) -> Result<Outbox, StorageError> {
        let files = if path.starts_with(":memory:") {
            let memory = lsm::MemoryIo::new();
            let names = crate::outbox::names(Self::name(path));
            let mut files = Vec::with_capacity(names.len());
            for name in &names {
                files.push(lsm::Io::open(&memory, name).map_err(engine)?);
            }
            Self::four(files)?
        } else {
            Self::outbox_files(path, proved)?
        };
        Outbox::open(Self::counted(files), Arc::new(lsm::Cipher::beside(key)))
    }

    cfg_select! {
        target_arch = "wasm32" => {
            fn outbox_files(
                path: &str,
                _proved: bool,
            ) -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
                let names = crate::outbox::names(path);
                let mut files = Vec::with_capacity(names.len());
                for name in &names {
                    files.push(crate::opfs::file(name)?);
                }
                Self::four(files)
            }
        }
        _ => {
            fn outbox_files(
                path: &str,
                proved: bool,
            ) -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
                let files = lsm::FsIo::open(Self::dir(path)).map_err(engine)?;
                let names = crate::outbox::names(Self::name(path));
                let outbox = files
                    .files(&names.each_ref().map(String::as_str))
                    .map_err(engine)?;
                if proved {
                    files.named();
                }
                Self::four(outbox)
            }
        }
    }

    fn four(files: Vec<Arc<dyn lsm::File>>) -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
        files
            .try_into()
            .map_err(|_| StorageError::Invariant("the outbox is four files".to_owned()))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn dir(path: &str) -> &std::path::Path {
        std::path::Path::new(path)
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."))
    }

    /// Empties the store's pool at `path`, whatever wrote it, and leaves the outbox beside it:
    /// what a version that cannot read the store does before it opens one empty. The manifest goes
    /// first, as a delete's does, so a wipe cut short leaves a pool that opens empty, never one that
    /// opens on some of what it held.
    pub(crate) fn wipe(path: &str) -> Result<(), StorageError> {
        if path.starts_with(":memory:") {
            return Ok(());
        }
        cfg_select! {
            target_arch = "wasm32" => {
                if let Ok(io) = crate::opfs::pool(path) {
                    lsm::Engine::delete(io.as_ref(), STORE).map_err(engine)?;
                }
                crate::opfs::wipe(path)
            }
            _ => {
                if let Ok(io) = Self::pool(path) {
                    lsm::Engine::delete(io.as_ref(), STORE).map_err(engine)?;
                }
                Self::remove(Self::slots(path))
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn remove(files: impl Iterator<Item = String>) -> Result<(), StorageError> {
        for file in files {
            match std::fs::remove_file(&file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(engine(lsm::Error::Io {
                        file,
                        detail: error.to_string(),
                    }));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn io(path: &str) -> Result<Arc<dyn lsm::Io>, StorageError> {
        let io: Arc<dyn lsm::Io> = if path.starts_with(":memory:") {
            Arc::new(lsm::MemoryIo::new())
        } else {
            cfg_select! {
                target_arch = "wasm32" => crate::opfs::pool(path)?,
                _ => Self::pool(path)?,
            }
        };
        #[cfg(feature = "counters")]
        let io: Arc<dyn lsm::Io> = Arc::new(lsm::counted::Counted::new(io, &crate::FILES));
        Ok(io)
    }

    cfg_select! {
        feature = "counters" => {
            /// The outbox's files, their operations counted under the bench, each by its class as
            /// [`crate::outbox::names`] orders them: two of calls, then two kept.
            fn counted(files: [Arc<dyn lsm::File>; 4]) -> [Arc<dyn lsm::File>; 4] {
                let [calls, other, kept, shelf] = files;
                let counted = |file, class| lsm::counted::Counted::file(file, class, &crate::FILES);
                [
                    counted(calls, lsm::counted::Class::Outbox),
                    counted(other, lsm::counted::Class::Outbox),
                    counted(kept, lsm::counted::Class::Kept),
                    counted(shelf, lsm::counted::Class::Kept),
                ]
            }
        }
        _ => {
            const fn counted(files: [Arc<dyn lsm::File>; 4]) -> [Arc<dyn lsm::File>; 4] {
                files
            }
        }
    }

    /// The file pool at `path`, as the browser's: the path itself and `SLOTS - 1` files beside
    /// it, each named `{path}-{n}`, made once and reused, so a fold or merge creates and unlinks
    /// no file. A slot another format wrote, a SQL database among them, refuses the open.
    #[cfg(not(target_arch = "wasm32"))]
    fn pool(path: &str) -> Result<Arc<dyn lsm::Io>, StorageError> {
        let files = lsm::FsIo::open(Self::dir(path)).map_err(engine)?;
        let slots = Self::slots(path).collect::<Vec<_>>();
        let names = slots
            .iter()
            .map(|slot| Self::name(slot))
            .collect::<Vec<_>>();
        let slots = files.files(&names).map_err(engine)?;
        let pool = lsm::PoolIo::open(slots).map_err(|error| match error {
            lsm::Error::Corrupt { .. } => StorageError::Layout(error.to_string()),
            other => engine(other),
        })?;
        // A slot's header is written only after the sync that named every slot of the pool, and
        // slots are made only where none is, which a delete or wipe leaves only after it took the
        // manifest: a pool holding one has every slot named durably.
        if lsm::Engine::holds(&pool, STORE).map_err(engine)? {
            files.named();
        }
        Ok(Arc::new(pool))
    }

    /// The paths of the pool's files: the browser worker registers the same names.
    #[cfg(not(target_arch = "wasm32"))]
    fn slots(path: &str) -> impl Iterator<Item = String> + '_ {
        (0..SLOTS).map(move |slot| {
            if slot == 0 {
                path.to_owned()
            } else {
                format!("{path}-{slot}")
            }
        })
    }

    /// Deletes the store at `path`: the engine's files, the outbox, and a SQL database an earlier
    /// layout left at the path itself with its log and shared memory.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn delete(path: &str) -> Result<(), StorageError> {
        // The manifest goes first, so a delete cut short leaves a pool that opens empty.
        if let Ok(io) = Self::pool(path) {
            lsm::Engine::delete(io.as_ref(), STORE).map_err(engine)?;
        }
        Self::remove(Self::slots(path).chain(crate::outbox::names(path)))
    }

    /// The store's files are named after the path's last component.
    fn name(path: &str) -> &str {
        path.rsplit(['/', '\\']).next().unwrap_or(path)
    }

    fn named(
        io: &Arc<dyn lsm::Io>,
        name: &str,
        outbox: Outbox,
        key: &lsm::Key,
    ) -> Result<Self, StorageError> {
        let outbox = Arc::new(Guarded::new(outbox));
        let journal: Arc<dyn lsm::Journal> = Arc::new(Journal(Arc::clone(&outbox)));
        // The engine's open frees the slots of files a crash left before the arenas take theirs.
        let opened = lsm::Engine::open_with(Arc::clone(io), name, Self::options(), key, &journal)
            .map_err(|error| match error {
            lsm::Error::Corrupt { .. } => StorageError::IncompatibleStore(error.to_string()),
            other => engine(other),
        })?;
        let arenas = Arenas::open(io.as_ref(), name, opened.cipher()).map_err(engine)?;
        Ok(Self {
            engine: Arc::new(opened),
            arenas,
            open: Guarded::new(Open::Idle { frames: Vec::new() }),
            names: Guarded::new(Names::default()),
            kept: Guarded::new(crate::keyspace::kept::Kept::default()),
            spare: Guarded::new(Spare::default()),
            generation: AtomicI64::new(0),
            life: Guarded::new(Life::Unset),
            full: AtomicBool::new(false),
            due: AtomicU64::new(0),
            outbox,
            #[cfg(feature = "counters")]
            unsynced: AtomicBool::new(false),
            fences: AtomicU64::new(0),
        })
    }

    /// The engine's memory budgets ([`BACKLOG`], [`CACHE`]).
    fn options() -> lsm::Options {
        lsm::Options {
            backlog: BACKLOG,
            cache: CACHE,
            reserved: 2,
            filtered: crate::keyspace::documents::filtered,
            ..lsm::Options::default()
        }
    }

    /// Entries the engine's scans stepped onto so far, deletions included.
    #[cfg(feature = "counters")]
    pub(crate) fn steps(&self) -> u64 {
        self.engine.steps()
    }

    /// The commits the engine attempted since it opened.
    #[cfg(feature = "counters")]
    pub(crate) fn commits(&self) -> Result<u64, StorageError> {
        self.engine.version().map_err(|error| self.failed(error))
    }

    /// The key buffers kept between operations, and the bytes they hold.
    #[cfg(feature = "counters")]
    pub(crate) fn spared(&self) -> (u64, u64) {
        let spare = self.spare.lock();
        (
            spare.keys.len() as u64,
            spare.keys.iter().map(|bytes| bytes.capacity() as u64).sum(),
        )
    }

    #[cfg(feature = "counters")]
    pub(crate) fn tally(&self) -> Result<[u64; 2], lsm::Error> {
        self.engine.tally()
    }

    #[cfg(feature = "counters")]
    pub(crate) fn census(&self) -> Result<[u64; 3], lsm::Error> {
        let [keys, versions] = self.engine.census()?;
        let [live, frozen] = self.engine.logs()?;
        Ok([keys, versions, live + frozen])
    }

    pub(crate) fn uncache(&self) {
        self.engine.uncache();
    }

    #[cfg(feature = "counters")]
    pub(crate) fn memory(&self) -> Result<[u64; 7], lsm::Error> {
        self.engine.resident()
    }

    /// The bytes the outbox's index of unfolded batches holds, as made.
    #[cfg(feature = "counters")]
    pub(crate) fn batched(&self) -> u64 {
        self.outbox.lock().batched()
    }

    /// What reads cost the engine so far.
    pub(crate) fn counters(&self) -> lsm::Counters {
        self.engine.counters()
    }

    pub(crate) fn generation(&self) -> i64 {
        self.generation.load(Ordering::Acquire)
    }

    pub(crate) fn generation_write(&self, generation: i64) {
        self.generation.store(generation, Ordering::Release);
    }

    /// Asks the engine's maintenance machine whether the host should run a step, and the
    /// arenas when it does not: the step's budget in frames, or nothing. The arenas hand out one
    /// step at a time, as the engine does, while something may want cleaning or cleaning is
    /// under way.
    pub(crate) fn wake(&self, wake: lsm::Wake) -> Result<Option<u64>, StorageError> {
        self.live()?;
        let next = self
            .engine
            .maintenance()
            .wake(wake)
            .map_err(|error| self.failed(error))?;
        if let lsm::Next::Step { budget } = next {
            return Ok(Some((budget as u64).div_ceil(FRAME).max(1)));
        }
        if self.outbox.lock().reserving() {
            return Ok(Some((RESERVE as u64).div_ceil(FRAME)));
        }
        let mut cleaning = self.arenas.cleaning.lock();
        if !cleaning.due()
            || (cleaning.hand == crate::arena::Hand::Handed && wake == lsm::Wake::Commit)
        {
            return Ok(None);
        }
        cleaning.hand = crate::arena::Hand::Handed;
        Ok(Some((lsm::STEP as u64).div_ceil(FRAME).max(1)))
    }

    /// The arenas a file's bytes lie in.
    pub(crate) const fn arenas(&self) -> &Arenas {
        &self.arenas
    }

    /// Wakes the machine after a commit or a step, keeping the step it hands out for a host to
    /// take. A wake that fails leaves the engine's error to the next call.
    pub(crate) fn owe(&self) {
        if let Ok(Some(frames)) = self.wake(lsm::Wake::Commit) {
            self.due.store(frames, Ordering::Release);
        }
    }

    /// The step the last commits' wakes handed out, taken once: its budget in frames, or 0.
    pub(crate) fn due(&self) -> u64 {
        self.due.swap(0, Ordering::AcqRel)
    }

    /// [`Self::due`], left for a host to take.
    pub(crate) fn owed(&self) -> u64 {
        self.due.load(Ordering::Acquire)
    }

    /// One bounded step of at most about `frames` frames of fold and merge work, after the
    /// outbox's zeros when it calls for them; answers the frames done and the frames of work
    /// still under way or called for.
    pub(crate) fn step(&self, frames: u64) -> Result<(u64, u64), StorageError> {
        self.live()?;
        let reserved = self.outbox.lock().reserve()?.div_ceil(FRAME);
        let budget = usize::try_from(frames.saturating_mul(FRAME)).unwrap_or(usize::MAX);
        let step = self
            .engine
            .maintenance()
            .step(budget)
            .map_err(|error| self.failed(error))?;
        Ok((
            (step.work as u64).div_ceil(FRAME) + reserved,
            step.remaining.div_ceil(FRAME),
        ))
    }

    /// Makes every later commit durable before it returns (FULL), or not (NORMAL).
    pub(crate) fn synchronous(&self, full: bool) {
        self.full.store(full, Ordering::Release);
    }

    fn durable(&self) -> bool {
        self.full.load(Ordering::Acquire)
    }

    pub(crate) fn wal_fence_write(&self) -> Result<(), StorageError> {
        self.fence(false)
    }

    /// Makes every commit durable, the outbox's frames before the log's, and with `ordered` the
    /// writes the caller ordered on other files. Every file but the log is only ordered and the
    /// log's one sync makes them all durable: on Apple one flush of the device's cache, not one
    /// a file (docs/spec/storage/durability.md, Fence).
    pub(crate) fn fence(&self, ordered: bool) -> Result<(), StorageError> {
        self.live()?;
        if self.transaction_active() {
            return Err(StorageError::Invariant(
                "WAL durability fence requires no active transaction".into(),
            ));
        }
        let ordered = self.outbox.lock().owes() || ordered;
        self.engine
            .flush(ordered)
            .map_err(|error| self.failed(error))?;
        #[cfg(feature = "counters")]
        self.unsynced.store(false, Ordering::Release);
        self.fences.fetch_add(1, Ordering::Release);
        Ok(())
    }

    pub(crate) fn fences(&self) -> u64 {
        self.fences.load(Ordering::Acquire)
    }

    /// docs/spec/storage/outbox.md, Key and Left: writes an outbox of an earlier format again in
    /// this one, then rejoins a left file of calls a reopen read whole.
    pub(crate) fn outbox_trust(&self) -> Result<(), StorageError> {
        self.outbox.lock().upgrade()?;
        if !self.outbox.lock().rejoining() {
            return Ok(());
        }
        self.outbox.lock().rejoin()?;
        self.fence(false)
    }

    pub(crate) fn live(&self) -> Result<(), StorageError> {
        self.life.read().refusal().map_or(Ok(()), Err)
    }

    pub(crate) fn life(&self) -> Life {
        self.life.read()
    }

    fn moved(&self, event: Event) {
        let mut life = self.life.lock();
        *life = life.moved(event);
    }

    /// An engine error, ending the instance when the engine ended (a failed sync, not a
    /// withdrawn write) or found its bytes corrupt (docs/spec/storage/end.md, Corrupt).
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn failed(&self, error: lsm::Error) -> StorageError {
        if matches!(
            error,
            lsm::Error::Indeterminate | lsm::Error::Ended | lsm::Error::Fenced
        ) {
            self.moved(Event::End(End::Failed));
        }
        self.found(engine(error))
    }

    /// docs/spec/storage/end.md, Corrupt.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn found(&self, error: StorageError) -> StorageError {
        if matches!(error, StorageError::Engine(lsm::Error::Corrupt { .. })) {
            self.moved(Event::End(End::Corrupt));
        }
        error
    }

    pub(crate) fn corrupt(&self) -> bool {
        matches!(
            self.life.read(),
            Life::Ended(End::Corrupt) | Life::Freed(End::Corrupt)
        )
    }

    /// One unit of the engine's close: the first captures the target and syncs the log to it, each
    /// after it is one bounded step of the fold and the merges under way. Answers whether the
    /// engine has closed.
    pub(crate) fn close_step(&self, durable: bool) -> Result<bool, StorageError> {
        {
            let mut open = self.open.lock();
            if let Some((_, mut frames)) = open.end() {
                frames.clear();
                *open = Open::Idle { frames };
            }
            self.rolled_back();
        }
        self.moved(Event::Fence);
        match self.life.read() {
            Life::Fenced => {}
            Life::Closed => return Ok(true),
            life @ (Life::Unset | Life::Setup | Life::Laid | Life::Ended(_) | Life::Freed(_)) => {
                return life.refusal().map_or(Ok(false), Err);
            }
        }
        if !durable {
            self.engine.discard().map_err(|error| self.failed(error))?;
            self.moved(Event::Close);
            return Ok(true);
        }
        let maintenance = self.engine.maintenance();
        let phase = maintenance
            .read()
            .map_err(|error| self.failed(error))?
            .phase;
        match phase {
            lsm::Phase::Open => {
                if self.outbox.lock().owes() {
                    self.engine
                        .flush(true)
                        .map_err(|error| self.failed(error))?;
                }
                maintenance
                    .close()
                    .map(|_| false)
                    .map_err(|error| self.failed(error))
            }
            lsm::Phase::Fenced { .. } => {
                maintenance
                    .step(lsm::STEP)
                    .map_err(|error| self.failed(error))?;
                let closed = maintenance
                    .read()
                    .map_err(|error| self.failed(error))?
                    .phase
                    == lsm::Phase::Closed;
                if closed {
                    self.moved(Event::Close);
                }
                Ok(closed)
            }
            lsm::Phase::Closed => {
                self.moved(Event::Close);
                Ok(true)
            }
        }
    }

    /// Whether a commit still lands: the store laid out, live, and its close not begun.
    pub(crate) fn committing(&self) -> bool {
        self.life.read() == Life::Laid
    }

    pub(crate) fn ended(&self) -> bool {
        matches!(self.life.read(), Life::Ended(_) | Life::Freed(_))
    }

    pub(crate) fn end(&self) {
        self.moved(Event::End(End::Failed));
    }

    pub(crate) fn free(&self) {
        self.moved(Event::Free);
    }

    /// The store holds its bootstrap layout.
    pub(crate) fn laid(&self) {
        self.moved(Event::Found);
    }

    /// Begins the setup's transaction, which lays an unset store out once it commits.
    pub(crate) fn begin_setup(&self) -> Result<(), StorageError> {
        self.begin_with(true)
    }

    fn writable(&self) -> bool {
        matches!(self.life.read(), Life::Setup | Life::Laid)
    }

    /// Ends the setup's transaction: committed, the store is laid out; else it stands unset.
    fn set_up(&self, committed: bool) {
        self.moved(Event::Set(committed));
    }

    pub(crate) fn transaction_active(&self) -> bool {
        matches!(*self.open.lock(), Open::Begun { .. })
    }

    pub(crate) fn creation_time_note(&self, value: f64) {
        if let Open::Begun { creation_time, .. } = &mut *self.open.lock()
            && value > *creation_time
        {
            *creation_time = value;
        }
    }

    pub(crate) fn commit_seq_note(&self, value: i64) {
        if let Open::Begun { commit_seq, .. } = &mut *self.open.lock()
            && value > *commit_seq
        {
            *commit_seq = value;
        }
    }

    pub(crate) fn queued_note(&self, value: i64) {
        if let Open::Begun { queued, .. } = &mut *self.open.lock()
            && value > *queued
        {
            *queued = value;
        }
    }

    /// The highest creation time and commit sequence the open transaction wrote, and the highest
    /// commit sequence whose push it queued.
    pub(crate) fn pending(&self) -> (f64, i64, i64) {
        match &*self.open.lock() {
            Open::Begun {
                creation_time,
                commit_seq,
                queued,
                ..
            } => (*creation_time, *commit_seq, *queued),
            Open::Idle { .. } => (0.0, 0, 0),
        }
    }

    pub(crate) fn begin(&self) -> Result<(), StorageError> {
        self.begin_with(false)
    }

    fn begin_with(&self, setup: bool) -> Result<(), StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        let Open::Idle { frames } = &mut *open else {
            return Err(StorageError::Invariant(
                "cannot start a transaction within a transaction".into(),
            ));
        };
        *open = Open::Begun {
            txn: self.engine.writing(),
            frames: std::mem::take(frames),
            creation_time: 0.0,
            commit_seq: 0,
            queued: 0,
        };
        self.kept.lock().begin();
        if setup {
            self.moved(Event::Begun);
        }
        Ok(())
    }

    pub(crate) fn commit(&self) -> Result<(), StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        let (staged, frames) = open.end().ok_or_else(|| {
            StorageError::Invariant("cannot commit - no transaction is active".into())
        })?;
        if !self.writable() && staged.staged() {
            self.rolled_back();
            return Err(unset());
        }
        // docs/spec/storage/outbox.md, Batch: the transaction's frames ride in the frame of its
        // batch, one write and one seal; a transaction that writes no key writes them alone.
        let wrote = staged.staged() || !frames.is_empty();
        self.outbox.lock().carry(frames);
        let committed = staged.commit(self.durable());
        let (mut frames, laid) = self.outbox.lock().uncarry();
        let committed = match committed {
            Ok(()) if laid || frames.is_empty() => Ok(()),
            Ok(()) => self.outbox_write(&frames).map(|_| ()),
            Err(error) => Err(self.withdrawn(error)),
        };
        lsm::keep(&mut frames);
        *open = Open::Idle { frames };
        if let Err(error) = committed {
            self.rolled_back();
            self.set_up(false);
            return Err(error);
        }
        self.committed();
        self.set_up(true);
        #[cfg(feature = "counters")]
        if wrote && !self.durable() {
            self.unsynced.store(true, Ordering::Release);
        }
        if wrote {
            self.owe();
        }
        Ok(())
    }

    /// The transaction in flight committed: what it named and kept is the store's.
    fn committed(&self) {
        self.names.lock().commit();
        self.kept.lock().commit();
    }

    /// The transaction in flight is gone, and what it named and kept with it.
    fn rolled_back(&self) {
        self.names.lock().rollback();
        self.kept.lock().rollback();
    }

    pub(crate) fn rollback(&self) -> Result<(), StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        let Some((_, mut frames)) = open.end() else {
            return Err(StorageError::Invariant(
                "cannot rollback - no transaction is active".into(),
            ));
        };
        frames.clear();
        *open = Open::Idle { frames };
        self.rolled_back();
        self.set_up(false);
        Ok(())
    }

    /// Opens a savepoint in the open transaction (docs/spec/storage/durability.md, Savepoint).
    pub(crate) fn savepoint(&self) -> Result<Savepoint, StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        let Open::Begun {
            txn,
            frames,
            queued,
            ..
        } = &mut *open
        else {
            return Err(unopened());
        };
        Ok(Savepoint {
            staged: txn.savepoint(),
            frames: frames.len(),
            joined: frames.last().map_or_default(Frame::joined),
            names: self.names.lock().mark(),
            kept: self.kept.lock().mark(),
            queued: *queued,
        })
    }

    /// Takes back what the open transaction staged since `savepoint`, and closes it.
    pub(crate) fn rollback_to(&self, savepoint: &Savepoint) -> Result<(), StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        let Open::Begun {
            txn,
            frames,
            queued,
            ..
        } = &mut *open
        else {
            return Err(unopened());
        };
        txn.rollback_to(savepoint.staged);
        frames.truncate(savepoint.frames);
        if frames.len() == savepoint.frames
            && let Some(last) = frames.last_mut()
        {
            last.unjoin(savepoint.joined);
        }
        *queued = savepoint.queued;
        self.names.lock().rollback_to(&savepoint.names);
        self.kept.lock().rollback_to(&savepoint.kept);
        Ok(())
    }

    /// Keeps what the open transaction staged since `savepoint`, and closes it.
    pub(crate) fn release(&self, savepoint: &Savepoint) -> Result<(), StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        let Some(txn) = open.txn() else {
            return Err(unopened());
        };
        txn.release(savepoint.staged);
        self.kept.lock().release(&savepoint.kept);
        Ok(())
    }

    /// Stages `frame` for the outbox: in the open transaction, written just before it commits,
    /// or at once outside one. A frame that binds joins the one staged before it.
    pub(crate) fn outbox_stage(&self, frame: Frame) -> Result<(), StorageError> {
        let mut open = self.open.lock();
        let Open::Begun { frames, .. } = &mut *open else {
            drop(open);
            return self.outbox_write(std::slice::from_ref(&frame)).map(|_| ());
        };
        match (frames.last_mut(), frame) {
            (
                Some(Frame::Bound { identity, pairs }),
                Frame::Bound {
                    identity: next,
                    pairs: more,
                },
            ) if *identity == next => pairs.extend(more),
            (_, frame) => frames.push(frame),
        }
        Ok(())
    }

    /// Runs a step of a keep on the outbox: what it writes the caller's [`Self::fence`] makes
    /// durable.
    pub(crate) fn outbox_keep(
        &self,
        work: &mut dyn FnMut(&mut Outbox) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        self.live()?;
        work(&mut self.outbox.lock()).map_err(|error| self.outbox_failed(error))
    }

    /// docs/spec/storage/outbox.md, Kept
    pub(crate) fn outbox_keeping(
        &self,
        items: &mut dyn FnMut() -> Result<usize, StorageError>,
    ) -> Result<usize, StorageError> {
        let kept = self
            .outbox_keep(&mut Outbox::keep_begin)
            .and_then(|()| items())
            .and_then(|kept| {
                self.outbox_keep(&mut Outbox::keep_end)?;
                self.fence(false)?;
                Ok(kept)
            });
        if kept.is_err() && self.outbox.lock().unkeep() {
            #[expect(
                clippy::unused_result_ok,
                reason = "the keep's own failure is returned; the index before it still waits, and \
                    the next outbox write writes it"
            )]
            self.outbox_write(&[]).ok();
        }
        kept
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn outbox_restoring(
        &self,
        identity: &str,
        work: Restorer<'_>,
    ) -> Result<Restored, StorageError> {
        self.outbox_keep(&mut |outbox| outbox.unleft(identity))?;
        self.outbox_land()?;
        let Some(mut items) = self.outbox_read(&mut |outbox| outbox.items(identity)) else {
            return Ok(Restored::default());
        };
        let latest = self.outbox_read(&mut |outbox| outbox.latest(identity))?;
        let mut held = Vec::new();
        let written = work(&mut items, &latest, &mut held);
        let damaged = items.damaged();
        let shelved = if held.is_empty() {
            Ok(())
        } else {
            self.fence(false)
                .and_then(|()| self.outbox_shelve(identity, &held))
        };
        let written = written?;
        shelved.map(|()| Restored { written, damaged })
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn outbox_shelve(
        &self,
        identity: &str,
        restored: &[(u64, u64)],
    ) -> Result<(), StorageError> {
        if restored.is_empty() {
            return Ok(());
        }
        self.outbox.lock().shelve(identity, restored);
        self.outbox_write(&[])?;
        self.outbox
            .lock()
            .tidy()
            .map_err(|error| self.outbox_failed(error))
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn outbox_land(&self) -> Result<(), StorageError> {
        if self.outbox.lock().naming() {
            self.outbox_write(&[])?;
        }
        Ok(())
    }

    /// Runs `work` on the outbox as it stands.
    pub(crate) fn outbox_read<T>(&self, work: &mut dyn FnMut(&mut Outbox) -> T) -> T {
        work(&mut self.outbox.lock())
    }

    /// Appends `frames` alone, made durable in a FULL store, and answers where they begin.
    fn outbox_write(&self, frames: &[Frame]) -> Result<u64, StorageError> {
        #[cfg(feature = "counters")]
        self.ahead();
        let mut outbox = self.outbox.lock();
        let naming = outbox.naming();
        let at = outbox
            .append(frames)
            .map_err(|error| self.outbox_failed(error))?;
        if !naming && (frames.is_empty() || !self.durable()) {
            return Ok(at);
        }
        outbox
            .sync()
            .map(|()| at)
            .map_err(|error| self.outbox_failed(outbox.retract(at).err().unwrap_or(error)))
    }

    #[cfg(feature = "counters")]
    fn ahead(&self) {
        if self.unsynced.load(Ordering::Acquire) {
            let named = self.outbox.lock().naming_restored();
            crate::AHEAD.fetch_add(named as u64, Ordering::Relaxed);
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn outbox_failed(&self, error: StorageError) -> StorageError {
        if matches!(error, StorageError::CommitIndeterminate(_)) {
            self.moved(Event::End(End::Failed));
        }
        error
    }

    /// docs/spec/storage/outbox.md, Withdrawn: a commit whose batch the outbox did not take
    /// answers what failed it there, a withdrawn write or an indeterminate one.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn withdrawn(&self, error: lsm::Error) -> StorageError {
        let failure = self.outbox.lock().failure();
        let error = self.failed(error);
        failure.map_or(error, |failure| self.outbox_failed(failure))
    }

    /// Runs `work` on the store's keyspaces in the open transaction, or in one committed when
    /// it succeeds. `work` must not reach the driver again.
    pub(crate) fn keys<T>(
        &self,
        work: &mut dyn FnMut(&mut Keys<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut out = None;
        self.keys_run(&mut |keys| {
            out = Some(work(keys)?);
            Ok(())
        })?;
        out.ok_or_else(not_run)
    }

    fn keys_run(
        &self,
        work: &mut dyn FnMut(&mut Keys<'_>) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        let generation = self.generation();
        let writable = self.writable();
        let Spare { keys: spare, scans } = std::mem::take(&mut *self.spare.lock());
        if let Some(txn) = open.txn() {
            txn.lend(scans);
            let mut keys = Keys::new(txn, (&self.names, &self.kept), generation, writable, spare);
            let done = work(&mut keys);
            keys.names_flush();
            let keys = keys.spare();
            self.spare.write(Spare {
                keys,
                scans: txn.scratch(),
            });
            return done.map_err(|error| self.found(error));
        }
        let mut alone = self.engine.transaction();
        alone.lend(scans);
        self.kept.lock().begin();
        let mut keys = Keys::new(
            &mut alone,
            (&self.names, &self.kept),
            generation,
            writable,
            spare,
        );
        let done = work(&mut keys);
        keys.names_flush();
        let keys = keys.spare();
        self.spare.write(Spare {
            keys,
            scans: alone.scratch(),
        });
        let wrote = alone.staged();
        let done = done.and_then(|()| {
            if wrote && !writable {
                return Err(unset());
            }
            Ok(())
        });
        let committed = done.and_then(|()| {
            alone
                .commit(self.durable())
                .map_err(|error| self.withdrawn(error))
        });
        match committed {
            Ok(()) => {
                self.committed();
                if wrote {
                    self.owe();
                }
            }
            Err(_) => self.rolled_back(),
        }
        committed.map_err(|error| self.found(error))
    }

    /// The engine's current version, pinned: every read of the snapshot answers that one state,
    /// on any thread, without the store's lock or the open transaction's.
    pub(crate) fn snapshot(&self) -> Result<lsm::Transaction, StorageError> {
        self.live()?;
        self.engine.snapshot().map_err(|error| self.failed(error))
    }

    /// [`Self::snapshot`], with the stamp what memory keeps had before it was pinned
    /// ([`crate::keyspace::kept::Kept::stamp`]).
    pub(crate) fn pinned(&self) -> Result<(lsm::Transaction, Option<u64>), StorageError> {
        let stamp = self.kept.lock().stamp();
        Ok((self.snapshot()?, stamp))
    }

    /// Runs `work`, which only reads, on the store's keyspaces in `snapshot`.
    pub(crate) fn snapshot_keys<T>(
        &self,
        (snapshot, stamp): (&mut lsm::Transaction, Option<u64>),
        work: &mut dyn FnMut(&mut Keys<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let Spare { keys: spare, scans } = std::mem::take(&mut *self.spare.lock());
        snapshot.lend(scans);
        let mut keys = Keys::reading(
            snapshot,
            (&self.names, &self.kept),
            self.generation(),
            stamp,
            spare,
        );
        let out = work(&mut keys);
        let keys = keys.spare();
        self.spare.write(Spare {
            keys,
            scans: snapshot.scratch(),
        });
        let out = out.map_err(|error| self.found(error))?;
        if snapshot.staged() {
            return Err(StorageError::Invariant(
                "a snapshot read staged a write".to_owned(),
            ));
        }
        Ok(out)
    }
}

/// What one fence costs after a commit that wrote a row and a call (docs/spec/storage/
/// durability.md, Fence): the syncs (each a flush of the device's cache on Apple) and the orders
/// its files took, every class together. With `ordered`, the caller ordered a file of its own
/// first, as an arena's cleaning does.
#[cfg(feature = "counters")]
pub fn fenced(ordered: bool) -> Result<(u64, u64), StorageError> {
    let path = ":memory:fenced";
    let driver = Driver::open(path, &lsm::bench_key())?;
    driver.begin_setup()?;
    if let Some(txn) = driver.open.lock().txn() {
        txn.write(b"fenced", vec![1]);
    }
    driver.outbox_stage(Frame::call(
        "fenced".to_owned(),
        "probe".to_owned(),
        "probe:write",
        &value::Value::Object(value::Object::new()),
        &[],
        &[],
        None,
    ))?;
    driver.commit()?;
    let before = crate::FILES.read();
    driver.fence(ordered)?;
    let after = crate::FILES.read();
    Ok(before
        .iter()
        .zip(after)
        .fold((0, 0), |(syncs, orders), (before, after)| {
            let done = after.since(*before);
            (syncs + done.syncs, orders + done.orders)
        }))
}

/// The syncs and orders of one phase of [`committed`], every file class together.
#[cfg(feature = "counters")]
#[derive(Clone, Copy, Default)]
pub struct Synced {
    pub syncs: u64,
    pub orders: u64,
}

/// What [`committed`] counted: its commits', its host steps' and its closing fence's.
#[cfg(feature = "counters")]
#[derive(Clone, Copy, Default)]
pub struct Committed {
    pub commits: Synced,
    pub steps: Synced,
    pub fence: Synced,
}

/// `commits` commits on the store at `path`, each a row and a call with the host's maintenance
/// step after it as a host takes it, then one fence (docs/spec/storage/durability.md, Commit):
/// what each phase synced and ordered. With `full`, every commit is durable before it returns,
/// as a migration's cutover commits.
#[cfg(feature = "counters")]
pub fn committed(path: &str, commits: usize, full: bool) -> Result<Committed, StorageError> {
    let driver = Driver::open(path, &lsm::bench_key())?;
    driver.synchronous(full);
    let since = |before: &[lsm::counted::Tally; lsm::counted::Class::ALL.len()],
                 into: &mut Synced| {
        for (before, after) in before.iter().zip(crate::FILES.read()) {
            let done = after.since(*before);
            into.syncs += done.syncs;
            into.orders += done.orders;
        }
    };
    let mut counted = Committed::default();
    let row = vec![7; 256];
    for at in 0..commits {
        if at == 0 {
            driver.begin_setup()?;
        } else {
            driver.begin()?;
        }
        if let Some(txn) = driver.open.lock().txn() {
            txn.write(format!("row{at:08}").into_bytes(), row.clone());
        }
        driver.outbox_stage(Frame::call(
            format!("call{at:08}"),
            "probe".to_owned(),
            "probe:write",
            &value::Value::Object(value::Object::new()),
            &[],
            &[],
            None,
        ))?;
        let before = crate::FILES.read();
        driver.commit()?;
        since(&before, &mut counted.commits);
        let before = crate::FILES.read();
        let due = driver.due();
        if due > 0 {
            driver.step(due)?;
        }
        since(&before, &mut counted.steps);
    }
    let before = crate::FILES.read();
    driver.fence(false)?;
    since(&before, &mut counted.fence);
    Ok(counted)
}

/// Armed, every write fails, or with `growing` one past the file's size, landing all but a byte.
#[cfg(feature = "counters")]
struct Breaker {
    io: Arc<lsm::MemoryIo>,
    armed: Arc<AtomicBool>,
    growing: bool,
}

#[cfg(feature = "counters")]
impl lsm::Io for Breaker {
    fn open(&self, name: &str) -> Result<Arc<dyn lsm::File>, lsm::Error> {
        Ok(Arc::new(FailingFile {
            file: lsm::Io::open(self.io.as_ref(), name)?,
            failing: Arc::clone(&self.armed),
            growing: self.growing,
        }))
    }

    fn delete(&self, name: &str) -> Result<(), lsm::Error> {
        self.io.delete(name)
    }

    fn has(&self, name: &str) -> Result<bool, lsm::Error> {
        self.io.has(name)
    }

    fn names(&self) -> Result<Vec<String>, lsm::Error> {
        self.io.names()
    }
}

#[cfg(feature = "counters")]
struct FailingFile {
    file: Arc<dyn lsm::File>,
    failing: Arc<AtomicBool>,
    growing: bool,
}

#[cfg(feature = "counters")]
impl lsm::File for FailingFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        if self.failing.load(Ordering::Acquire) {
            if self.growing {
                if at + bytes.len() as u64 <= self.file.size()? {
                    return self.file.write(at, bytes);
                }
                if let Some((_, landed)) = bytes.split_last() {
                    self.file.write(at, landed)?;
                }
            }
            return Err(lsm::Error::Io {
                file: "log".to_owned(),
                detail: "an input/output error".to_owned(),
            });
        }
        self.file.write(at, bytes)
    }

    fn sync(&self) -> Result<(), lsm::Error> {
        self.file.sync()
    }

    fn order(&self) -> Result<(), lsm::Error> {
        self.file.order()
    }

    fn size(&self) -> Result<u64, lsm::Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), lsm::Error> {
        self.file.truncate(size)
    }
}

/// docs/spec/storage/outbox.md, Order and Withdrawn: the calls live at reopen after the frame
/// carrying their settlement and its batch failed to write, and whether the instance ended.
#[cfg(feature = "counters")]
pub fn withdrawn(calls: usize) -> Result<(usize, bool), StorageError> {
    let memory = Arc::new(lsm::MemoryIo::new());
    let names = crate::outbox::names("withdrawn");
    let files = |io: &dyn lsm::Io| -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
        Ok([
            io.open(&names[0]).map_err(engine)?,
            io.open(&names[1]).map_err(engine)?,
            io.open(&names[2]).map_err(engine)?,
            io.open(&names[3]).map_err(engine)?,
        ])
    };
    let failing = Arc::new(AtomicBool::new(false));
    let io: Arc<dyn lsm::Io> = Arc::new(Breaker {
        io: Arc::clone(&memory),
        armed: Arc::clone(&failing),
        growing: false,
    });
    let driver = Driver::named(
        &io,
        "withdrawn",
        Outbox::open(files(io.as_ref())?, crate::outbox::keyed())?,
        &lsm::bench_key(),
    )?;
    let write = |key: &str| {
        if let Some(txn) = driver.open.lock().txn() {
            txn.write(key.as_bytes(), vec![1]);
        }
    };
    driver.begin_setup()?;
    write("setup");
    driver.commit()?;
    let ids: Vec<String> = (0..calls).map(|at| format!("call{at}")).collect();
    for id in &ids {
        driver.begin()?;
        write(id);
        driver.outbox_stage(Frame::call(
            id.clone(),
            "probe".to_owned(),
            "probe:write",
            &value::Value::Object(value::Object::new()),
            &[],
            &[],
            None,
        ))?;
        driver.commit()?;
    }
    failing.store(true, Ordering::Release);
    driver.begin()?;
    write("settlement");
    for id in &ids {
        driver.outbox_stage(Frame::Settled(id.clone()))?;
    }
    if driver.commit().is_ok() {
        return Err(StorageError::Invariant(
            "the probe's failing outbox took a commit".to_owned(),
        ));
    }
    let ended = driver.ended();
    drop(driver);
    let mut outbox = Outbox::open(files(memory.as_ref())?, crate::outbox::keyed())?;
    let live = ids
        .iter()
        .filter(|id| outbox.holds(id).unwrap_or(false))
        .count();
    Ok((live, ended))
}

/// `bytes` bytes no compression shrinks, drawn from `seed`, so the batch they ride in fills the
/// disk by their length (docs/spec/storage/outbox.md, Batch: its operations as one LZ4 block).
#[cfg(feature = "counters")]
fn noise(seed: &str, bytes: usize) -> Vec<u8> {
    let mut state = seed.bytes().fold(0x9E37_79B9_7F4A_7C15_u64, |state, byte| {
        (state ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
    }) | 1;
    (0..bytes)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect()
}

#[cfg(feature = "counters")]
pub struct Filled {
    pub lost: usize,
    pub doubled: usize,
    pub split: usize,
    pub answered: (usize, usize, usize),
    pub ended: bool,
    pub served: bool,
}

/// docs/spec/storage/outbox.md, Withdrawn and Order: 64 commits on a filling disk, or until the
/// instance ends, reopened full and once space returns, each answer checked against the store and
/// the outbox.
#[cfg(feature = "counters")]
pub fn filled(calls: usize) -> Result<Filled, StorageError> {
    let memory = Arc::new(lsm::MemoryIo::new());
    let full = Arc::new(AtomicBool::new(false));
    let open = || -> Result<Driver, StorageError> {
        let io: Arc<dyn lsm::Io> = Arc::new(Breaker {
            io: Arc::clone(&memory),
            armed: Arc::clone(&full),
            growing: true,
        });
        let names = crate::outbox::names("filled");
        let files = [
            io.open(&names[0]).map_err(engine)?,
            io.open(&names[1]).map_err(engine)?,
            io.open(&names[2]).map_err(engine)?,
            io.open(&names[3]).map_err(engine)?,
        ];
        Driver::named(
            &io,
            "filled",
            Outbox::open(files, crate::outbox::keyed())?,
            &lsm::bench_key(),
        )
    };
    let commit = |driver: &Driver, id: &str, bytes: usize| -> Result<(), StorageError> {
        driver.begin()?;
        if let Some(txn) = driver.open.lock().txn() {
            txn.write(id.as_bytes(), noise(id, bytes));
        }
        driver.outbox_stage(Frame::call(
            id.to_owned(),
            "probe".to_owned(),
            "probe:write",
            &value::Value::Object(value::Object::new()),
            &[],
            &[],
            None,
        ))?;
        driver.commit()
    };
    let driver = open()?;
    driver.begin_setup()?;
    if let Some(txn) = driver.open.lock().txn() {
        txn.write(b"setup", vec![1]);
    }
    driver.commit()?;
    let mut answers: Vec<(String, Option<&'static str>)> = Vec::new();
    for at in 0..calls {
        let id = format!("call{at}");
        commit(&driver, &id, 1024)?;
        answers.push((id, None));
    }
    full.store(true, Ordering::Release);
    let mut answered = (0, 0, 0);
    for at in 0..64 {
        if driver.ended() {
            break;
        }
        let id = format!("late{at}");
        let code = commit(&driver, &id, 4096).err().map(|error| error.code());
        match code {
            None => answered.0 += 1,
            Some("EMBEDDED_COMMIT_INDETERMINATE") => answered.2 += 1,
            Some(_) => answered.1 += 1,
        }
        answers.push((id, code));
    }
    let ended = driver.ended();
    drop(driver);
    let served = open().is_ok();
    full.store(false, Ordering::Release);
    let driver = open()?;
    driver.begin()?;
    let (mut lost, mut doubled, mut split) = (0, 0, 0);
    for (id, code) in &answers {
        let live = driver.outbox_read(&mut |outbox| outbox.holds(id))?;
        let held = match driver.open.lock().txn() {
            Some(txn) => txn.read(id.as_bytes()).map_err(engine)?.is_some(),
            None => false,
        };
        match code {
            None => lost += usize::from(!(live && held)),
            Some("EMBEDDED_COMMIT_INDETERMINATE") => split += usize::from(live != held),
            Some(_) => doubled += usize::from(live || held),
        }
    }
    Ok(Filled {
        lost,
        doubled,
        split,
        answered,
        ended,
        served,
    })
}

/// docs/spec/storage/close.md, Settled
#[cfg(feature = "counters")]
pub struct Unclosed {
    pub failed: Option<&'static str>,
    pub refused: Option<&'static str>,
    pub fenced: bool,
    pub closed: bool,
    pub again: bool,
}

#[cfg(feature = "counters")]
pub fn unclosed(rows: usize) -> Result<Unclosed, StorageError> {
    let memory = Arc::new(lsm::MemoryIo::new());
    let failing = Arc::new(AtomicBool::new(false));
    let io: Arc<dyn lsm::Io> = Arc::new(Breaker {
        io: Arc::clone(&memory),
        armed: Arc::clone(&failing),
        growing: false,
    });
    let names = crate::outbox::names("unclosed");
    let files = [
        io.open(&names[0]).map_err(engine)?,
        io.open(&names[1]).map_err(engine)?,
        io.open(&names[2]).map_err(engine)?,
        io.open(&names[3]).map_err(engine)?,
    ];
    let driver = Driver::named(
        &io,
        "unclosed",
        Outbox::open(files, crate::outbox::keyed())?,
        &lsm::bench_key(),
    )?;
    for at in 0..=rows {
        if at == 0 {
            driver.begin_setup()?;
        } else {
            driver.begin()?;
        }
        if let Some(txn) = driver.open.lock().txn() {
            txn.write(format!("row{at:08}").into_bytes(), noise("unclosed", 256));
        }
        driver.commit()?;
    }
    failing.store(true, Ordering::Release);
    let mut failed = None;
    while failed.is_none() {
        match driver.close_step(true) {
            Ok(true) => break,
            Ok(false) => {}
            Err(error) => failed = Some(error.code()),
        }
    }
    let refused = driver.begin().err().map(|error| error.code());
    let fenced = driver.life() == Life::Fenced;
    failing.store(false, Ordering::Release);
    let mut closed = false;
    while !closed {
        closed = driver.close_step(true)?;
    }
    Ok(Unclosed {
        failed,
        refused,
        fenced,
        closed: driver.life() == Life::Closed,
        again: driver.close_step(true).is_ok_and(|closed| closed),
    })
}
