#![cfg_attr(
    not(feature = "counters"),
    expect(
        unreachable_pub,
        reason = "the bench's probes reach these through `counters` (bench/store/src/probe.rs)"
    )
)]
#![cfg_attr(
    feature = "counters",
    expect(
        clippy::must_use_candidate,
        reason = "the probes' hooks, public only with `counters`"
    )
)]

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use crate::arena::Arenas;
use crate::error::StorageError;
use crate::guarded::Guarded;
use crate::keyspace::Keys;
use crate::keyspace::names::Names;
use crate::outbox::{Frame, Handoff, Items, Latest, Outbox, Pinned, RESERVE};

#[cfg(feature = "counters")]
mod asks;
#[cfg(feature = "counters")]
pub use asks::asks_forgotten;

#[cold]
#[optimize(size)]
#[inline(never)]
pub fn engine(error: lsm::Error) -> StorageError {
    match error {
        lsm::Error::Indeterminate | lsm::Error::Withdrawn => {
            StorageError::CommitIndeterminate(Box::new(StorageError::Engine(error)))
        }
        lsm::Error::Ended | lsm::Error::Fenced => StorageError::Ended,
        lsm::Error::Limit { .. } => StorageError::Exceeded(error.to_string()),
        other => StorageError::Engine(other),
    }
}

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
/// docs/spec/storage/end.md, Events
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Life {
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
pub enum End {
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

const CACHE: usize = 8 * 1024 * 1024;

const STORE: &str = "store";

pub(crate) const FRAME: u64 = 2048;

#[derive(Default)]
struct Spare {
    keys: Vec<Vec<u8>>,
    scans: Option<Box<lsm::Scratch>>,
}

/// docs/spec/storage/lifecycle.yaml, Stepped
enum Stepped {
    Idle,
    Open,
    Unread { first: StorageError },
}

#[derive(Clone, Copy)]
pub(crate) enum Scope {
    Outer,
    Nested,
}

pub struct Driver {
    engine: Arc<lsm::Engine>,
    arenas: Arenas,
    pub open: Guarded<Open>,
    // docs/spec/storage/lifecycle.yaml, Stepped
    stepped: RefCell<Stepped>,
    names: Guarded<Names>,
    kept: Guarded<crate::keyspace::kept::Kept>,
    /// docs/spec/storage/outbox.md, Base
    recorded: Guarded<crate::keyspace::recorded::Recorded>,
    /// docs/spec/search/vector.yaml, Resident
    vectors: Guarded<crate::keyspace::vector::Residents>,
    spare: Guarded<Spare>,
    generation: AtomicI64,
    life: Guarded<Life>,
    full: AtomicBool,
    due: AtomicU64,
    /// docs/spec/storage/outbox.md, Batch
    pub outbox: Arc<Guarded<Outbox>>,
    #[cfg(feature = "counters")]
    unsynced: AtomicBool,
    /// docs/spec/sync/pages.yaml, Untaken
    #[cfg(feature = "counters")]
    untake: AtomicBool,
    /// docs/spec/storage/durability.md, Asked
    begun: AtomicU64,
    /// docs/spec/storage/durability.md, Asked
    fences: AtomicU64,
}

/// docs/spec/storage/durability.md, Asked
pub struct Fence {
    file: Arc<dyn lsm::File>,
    done: Arc<OnceLock<Result<(), lsm::Error>>>,
}

impl Fence {
    /// docs/spec/storage/durability.md, Asked
    pub fn sync(self) {
        #[expect(
            clippy::unused_result_ok,
            reason = "docs/spec/storage/durability.md, Asked"
        )]
        self.done.set(self.file.sync()).ok();
    }
}

/// docs/spec/storage/outbox.md, Batch
struct Journal(Arc<Guarded<Outbox>>);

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

    fn draining(&self) -> bool {
        self.0.lock().draining()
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
        reason = "a driver holds one Open, Begun for the length of every transaction"
    )
)]
pub enum Open {
    Idle {
        frames: Vec<Frame>,
    },
    Begun {
        txn: lsm::Transaction,
        /// docs/spec/storage/layout.md, Unstaged
        chunks: crate::keyspace::vector::Unstaged,
        frames: Vec<Frame>,
        creation_time: f64,
        commit_seq: i64,
        queued: i64,
    },
}

type Begun<'a> = (
    &'a mut lsm::Transaction,
    &'a mut crate::keyspace::vector::Unstaged,
    &'a mut Vec<Frame>,
    &'a mut i64,
);

impl Open {
    pub fn txn(&mut self) -> Option<&mut lsm::Transaction> {
        self.begun().map(|(txn, ..)| txn)
    }

    /// docs/spec/storage/durability.md, Savepoint
    fn begun(&mut self) -> Option<Begun<'_>> {
        match self {
            Self::Begun {
                txn,
                chunks,
                frames,
                queued,
                ..
            } => Some((txn, chunks, frames, queued)),
            Self::Idle { .. } => None,
        }
    }

    /// docs/spec/storage/layout.md, Unstaged
    fn end(&mut self) -> Option<(lsm::Transaction, Vec<Frame>)> {
        match std::mem::replace(self, Self::Idle { frames: Vec::new() }) {
            Self::Begun {
                mut txn,
                mut chunks,
                frames,
                ..
            } => {
                chunks.stage(&mut txn);
                Some((txn, frames))
            }
            Self::Idle { mut frames } => {
                frames.clear();
                *self = Self::Idle { frames };
                None
            }
        }
    }
}

/// docs/spec/storage/durability.md, Savepoint
pub(crate) struct Savepoint {
    staged: lsm::Savepoint,
    frames: usize,
    joined: usize,
    names: crate::keyspace::names::Mark,
    kept: crate::keyspace::kept::Mark,
    queued: i64,
}

impl Driver {
    /// docs/spec/storage/cipher.md, Key
    pub fn open(path: &str, key: &lsm::Key) -> Result<Self, StorageError> {
        let io = Self::io(path)?;
        if path.starts_with(":memory:") {
            return Self::named(&io, Self::name(path), Self::outbox(path, false, key)?, key);
        }
        let proved = lsm::Engine::holds(io.as_ref(), STORE).map_err(engine)?;
        let outbox = Self::outbox(path, proved, key)?;
        Self::named(&io, STORE, outbox, key)
    }

    /// docs/spec/storage/outbox.md, Key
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

    pub fn four(files: Vec<Arc<dyn lsm::File>>) -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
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

    pub(crate) fn wipe(path: &str) -> Result<(), StorageError> {
        if path.starts_with(":memory:") {
            return Ok(());
        }
        Self::erase(path, Self::slots(path))
    }

    /// docs/spec/storage/opfs.md, Reset
    pub(crate) fn delete(path: &str) -> Result<(), StorageError> {
        Self::erase(path, Self::slots(path).chain(crate::outbox::names(path)))
    }

    /// docs/spec/storage/opfs.md, Reset; docs/spec/sync/reset.md, Emptied
    fn erase(path: &str, files: impl Iterator<Item = String>) -> Result<(), StorageError> {
        cfg_select! {
            target_arch = "wasm32" => {
                if let Ok(io) = crate::opfs::pool(path) {
                    lsm::Engine::delete(io.as_ref(), STORE).map_err(engine)?;
                }
                crate::opfs::empty(files)
            }
            _ => {
                if let Ok(io) = Self::pool(path) {
                    lsm::Engine::delete(io.as_ref(), STORE).map_err(engine)?;
                }
                Self::remove(files)
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn remove(files: impl Iterator<Item = String>) -> Result<(), StorageError> {
        for file in files {
            match std::fs::remove_file(&file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(engine(lsm::Error::io(&file, &error)));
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
        if lsm::Engine::holds(&pool, STORE).map_err(engine)? {
            files.named();
        }
        Ok(Arc::new(pool))
    }

    pub(crate) fn slots(path: &str) -> impl Iterator<Item = String> + '_ {
        (0..crate::files::Files::POOL).map(move |slot| {
            if slot == 0 {
                path.to_owned()
            } else {
                format!("{path}-{slot}")
            }
        })
    }

    fn name(path: &str) -> &str {
        path.rsplit(['/', '\\']).next().unwrap_or(path)
    }

    pub fn named(
        io: &Arc<dyn lsm::Io>,
        name: &str,
        outbox: Outbox,
        key: &lsm::Key,
    ) -> Result<Self, StorageError> {
        let outbox = Arc::new(Guarded::new(outbox));
        let journal: Arc<dyn lsm::Journal> = Arc::new(Journal(Arc::clone(&outbox)));
        let opened = lsm::Engine::open_with(Arc::clone(io), name, Self::options(), key, &journal)
            .map_err(engine)?;
        let arenas = Arenas::open(io.as_ref(), name, opened.cipher()).map_err(engine)?;
        Ok(Self {
            engine: Arc::new(opened),
            arenas,
            open: Guarded::new(Open::Idle { frames: Vec::new() }),
            stepped: RefCell::new(Stepped::Idle),
            names: Guarded::new(Names::default()),
            kept: Guarded::new(crate::keyspace::kept::Kept::default()),
            recorded: Guarded::default(),
            vectors: Guarded::default(),
            spare: Guarded::new(Spare::default()),
            generation: AtomicI64::new(0),
            life: Guarded::new(Life::Unset),
            full: AtomicBool::new(false),
            due: AtomicU64::new(0),
            outbox,
            #[cfg(feature = "counters")]
            unsynced: AtomicBool::new(false),
            #[cfg(feature = "counters")]
            untake: AtomicBool::new(false),
            begun: AtomicU64::new(0),
            fences: AtomicU64::new(0),
        })
    }

    fn options() -> lsm::Options {
        lsm::Options {
            cache: CACHE,
            files: crate::files::Files::POOL,
            reserved: 2,
            filtered: crate::keyspace::documents::filtered,
            ..lsm::Options::default()
        }
    }

    #[cfg(feature = "counters")]
    pub(crate) fn steps(&self) -> u64 {
        self.engine.steps()
    }

    /// docs/spec/storage/lsm.yaml, Versioned, Transacted
    pub(crate) fn version(&self) -> Result<Option<u64>, StorageError> {
        if matches!(*self.open.lock(), Open::Begun { .. }) {
            return Ok(None);
        }
        self.engine
            .version()
            .map(Some)
            .map_err(|error| self.failed(error))
    }

    /// docs/spec/storage/lsm.yaml, Versioned
    pub(crate) fn commits(&self) -> Result<u64, StorageError> {
        self.engine.version().map_err(|error| self.failed(error))
    }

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
    pub(crate) fn closing(&self) -> Result<[u64; 2], lsm::Error> {
        self.engine.closing()
    }

    #[cfg(feature = "counters")]
    pub(crate) fn census(&self) -> Result<[u64; 3], lsm::Error> {
        let [keys, versions] = self.engine.census()?;
        let [live, frozen] = self.engine.logs()?;
        Ok([keys, versions, live + frozen])
    }

    /// docs/spec/storage/maintenance.md, Called
    #[cfg(feature = "counters")]
    pub(crate) fn logs(&self) -> Result<[u64; 2], StorageError> {
        self.engine.logs().map_err(|error| self.failed(error))
    }

    pub(crate) fn uncache(&self) {
        self.engine.uncache();
    }

    #[cfg(feature = "counters")]
    pub(crate) fn memory(&self) -> Result<[u64; 7], lsm::Error> {
        self.engine.resident()
    }

    #[cfg(feature = "counters")]
    pub(crate) fn batched(&self) -> u64 {
        self.outbox.lock().batched()
    }

    pub fn counters(&self) -> lsm::Counters {
        self.engine.counters()
    }

    pub(crate) fn generation(&self) -> i64 {
        self.generation.load(Ordering::Acquire)
    }

    pub(crate) fn generation_write(&self, generation: i64) {
        self.generation.store(generation, Ordering::Release);
    }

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
        let handed = self.arenas.cleaning.lock().hand(wake);
        Ok(handed.then_some((lsm::STEP as u64).div_ceil(FRAME).max(1)))
    }

    pub(crate) const fn arenas(&self) -> &Arenas {
        &self.arenas
    }

    pub(crate) fn owe(&self) {
        if let Ok(Some(frames)) = self.wake(lsm::Wake::Commit) {
            self.due.store(frames, Ordering::Release);
        }
    }

    pub fn due(&self) -> u64 {
        self.due.swap(0, Ordering::AcqRel)
    }

    /// docs/spec/storage/maintenance.md, Called, Unit
    pub(crate) fn called(&self) -> Result<bool, StorageError> {
        let folds = self
            .engine
            .maintenance()
            .called()
            .map_err(|error| self.failed(error))?;
        Ok(folds || self.outbox.lock().compacts())
    }

    /// docs/spec/storage/maintenance.md, Called
    pub(crate) fn hidden(&self) -> Result<(), StorageError> {
        self.engine
            .maintenance()
            .hidden()
            .map_err(|error| self.failed(error))
    }

    /// docs/spec/storage/maintenance.md, Called, Unit
    #[cfg(feature = "counters")]
    pub(crate) fn unpaid(&self) -> Result<bool, StorageError> {
        let extent = self
            .engine
            .maintenance()
            .read()
            .map_err(|error| self.failed(error))?
            .extent;
        Ok(extent > 0
            || self.owed() > 0
            || self.called()?
            || matches!(self.outbox.lock().fencing, Handoff::Asked))
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/maintenance.md, Called, Ordered
    pub(crate) fn share(&self) -> Result<bool, StorageError> {
        self.live()?;
        let mut outbox = self.outbox.lock();
        outbox.piece()?;
        outbox.share(lsm::STEP as u64)
    }

    pub(crate) fn owed(&self) -> u64 {
        self.due.load(Ordering::Acquire)
    }

    pub fn step(&self, frames: u64) -> Result<(u64, u64), StorageError> {
        self.live()?;
        let reserved = {
            let mut outbox = self.outbox.lock();
            outbox.piece()?;
            outbox.reserve()?.div_ceil(FRAME)
        };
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

    /// docs/spec/sync/pages.yaml, Untaken
    #[cfg(feature = "counters")]
    pub(crate) fn untake(&self) {
        self.untake.store(true, Ordering::Release);
    }

    /// docs/spec/sync/pages.yaml, Untaken
    #[cfg(feature = "counters")]
    pub(crate) fn untaken(&self) -> bool {
        self.untake.swap(false, Ordering::AcqRel)
    }

    pub fn synchronous(&self, full: bool) {
        self.full.store(full, Ordering::Release);
    }

    fn durable(&self) -> bool {
        self.full.load(Ordering::Acquire)
    }

    pub(crate) fn wal_fence_write(&self) -> Result<(), StorageError> {
        self.fence(false)
    }

    /// docs/spec/storage/durability.md, Fence
    pub fn fence(&self, ordered: bool) -> Result<(), StorageError> {
        self.live()?;
        if self.transaction_active() {
            return Err(StorageError::Invariant(
                "WAL durability fence requires no active transaction".into(),
            ));
        }
        let number = self.begun.fetch_add(1, Ordering::AcqRel) + 1;
        let ordered = self.outbox.lock().owes() || ordered;
        self.engine
            .flush(ordered)
            .map_err(|error| self.failed(error))?;
        #[cfg(feature = "counters")]
        self.unsynced.store(false, Ordering::Release);
        self.fences.fetch_max(number, Ordering::AcqRel);
        Ok(())
    }

    /// docs/spec/storage/durability.md, Asked
    pub(crate) fn fences(&self) -> u64 {
        self.fences.load(Ordering::Acquire)
    }

    /// docs/spec/storage/durability.md, Asked
    pub(crate) fn begun(&self) -> u64 {
        self.begun.load(Ordering::Acquire)
    }

    /// docs/spec/storage/durability.md, Asked
    pub fn fence_ask(&self) -> Result<(), StorageError> {
        self.live()?;
        let mut outbox = self.outbox.lock();
        match &mut outbox.fencing {
            Handoff::Idle => outbox.fencing = Handoff::Asked,
            Handoff::Handed { again, .. } => *again = true,
            Handoff::Asked => {}
        }
        Ok(())
    }

    /// docs/spec/storage/durability.md, Asked
    pub fn fence_hand(&self) -> Option<Fence> {
        let mut outbox = self.outbox.lock();
        if !matches!(outbox.fencing, Handoff::Asked) {
            return None;
        }
        let (file, epoch, end) = outbox.log();
        let fence = Fence {
            file,
            done: Arc::new(OnceLock::new()),
        };
        outbox.fencing = Handoff::Handed {
            number: self.begun.fetch_add(1, Ordering::AcqRel) + 1,
            epoch,
            end,
            done: Arc::clone(&fence.done),
            again: false,
        };
        Some(fence)
    }

    /// docs/spec/storage/maintenance.md, Fenced
    pub(crate) fn fence_out(&self) -> bool {
        self.outbox.lock().draining()
    }

    /// docs/spec/storage/durability.md, Asked; docs/spec/storage/maintenance.md, Called
    pub fn fence_take(&self) -> Result<bool, StorageError> {
        let mut outbox = self.outbox.lock();
        let Handoff::Handed {
            number,
            epoch,
            end,
            done,
            again,
        } = &outbox.fencing
        else {
            return Ok(false);
        };
        let Some(synced) = done.get() else {
            return Ok(false);
        };
        let (number, epoch, end, synced, again) = (*number, *epoch, *end, synced.clone(), *again);
        outbox.fencing = if again { Handoff::Asked } else { Handoff::Idle };
        drop(outbox);
        synced.map_err(|error| self.failed(error))?;
        let mut outbox = self.outbox.lock();
        outbox.fence_kept(epoch, end);
        let owes = again || outbox.compacts();
        drop(outbox);
        self.fences.fetch_max(number, Ordering::AcqRel);
        Ok(owes)
    }

    /// docs/spec/storage/outbox.md, Key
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

    pub(crate) fn enter(&self) -> Result<Scope, StorageError> {
        self.live()?;
        let mut step = self.stepped.borrow_mut();
        match *step {
            Stepped::Idle => {
                *step = Stepped::Open;
                Ok(Scope::Outer)
            }
            Stepped::Open | Stepped::Unread { .. } => Ok(Scope::Nested),
        }
    }

    pub(crate) fn leave(&self, scope: Scope) -> Result<(), StorageError> {
        match scope {
            Scope::Nested => self.checked(),
            Scope::Outer => match self.stepped.replace(Stepped::Idle) {
                Stepped::Unread { first } => Err(first),
                Stepped::Idle | Stepped::Open => Ok(()),
            },
        }
    }

    fn checked(&self) -> Result<(), StorageError> {
        match &*self.stepped.borrow() {
            Stepped::Unread { first } => Err(first.clone()),
            Stepped::Idle | Stepped::Open => Ok(()),
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn latch(&self, error: StorageError) -> StorageError {
        let mut step = self.stepped.borrow_mut();
        if let Stepped::Open = *step {
            *step = Stepped::Unread {
                first: error.clone(),
            };
        }
        error
    }

    pub fn life(&self) -> Life {
        self.life.read()
    }

    fn moved(&self, event: Event) {
        let mut life = self.life.lock();
        *life = life.moved(event);
        // docs/spec/storage/segments.md, Admission
        if matches!(*life, Life::Closed | Life::Ended(_) | Life::Freed(_)) {
            self.engine.release_close();
        }
    }

    /// docs/spec/storage/end.md, Corrupt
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
        self.latch(self.found(engine(error)))
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn found(&self, error: StorageError) -> StorageError {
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

    /// docs/spec/storage/segments.md, Admission
    pub fn hold_close(&self) {
        self.engine.hold_close();
    }

    /// docs/spec/storage/segments.md, Admission
    #[cfg(feature = "counters")]
    pub(crate) fn close_held(&self) -> usize {
        self.engine.held_blocks()
    }

    pub fn close_step(&self, durable: bool) -> Result<bool, StorageError> {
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
                    self.shut()?;
                    self.moved(Event::Close);
                }
                Ok(closed)
            }
            lsm::Phase::Closed => {
                self.shut()?;
                self.moved(Event::Close);
                Ok(true)
            }
        }
    }

    /// docs/spec/storage/lifecycle.yaml, Shut
    fn shut(&self) -> Result<(), StorageError> {
        let shut = self.outbox.lock().shut();
        shut.map_err(|error| self.outbox_failed(error))
    }

    pub(crate) fn committing(&self) -> bool {
        self.life.read() == Life::Laid
    }

    pub fn ended(&self) -> bool {
        matches!(self.life.read(), Life::Ended(_) | Life::Freed(_))
    }

    pub(crate) fn end(&self) {
        self.moved(Event::End(End::Failed));
    }

    pub(crate) fn free(&self) {
        self.moved(Event::Free);
    }

    pub(crate) fn laid(&self) {
        self.moved(Event::Found);
    }

    pub fn begin_setup(&self) -> Result<(), StorageError> {
        self.begin_with(true)
    }

    fn writable(&self) -> bool {
        matches!(self.life.read(), Life::Setup | Life::Laid)
    }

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

    pub fn begin(&self) -> Result<(), StorageError> {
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
            chunks: crate::keyspace::vector::Unstaged::default(),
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

    pub fn commit(&self) -> Result<(), StorageError> {
        self.live()?;
        if let Err(error) = self.checked() {
            return Err(error.with_rollback(self.rollback()));
        }
        let mut open = self.open.lock();
        let (staged, frames) = open.end().ok_or_else(|| {
            StorageError::Invariant("cannot commit - no transaction is active".into())
        })?;
        if !self.writable() && staged.staged() {
            self.rolled_back();
            return Err(unset());
        }
        // docs/spec/storage/outbox.md, Batch
        let wrote = staged.staged() || !frames.is_empty();
        self.outbox.lock().carry(frames);
        #[cfg(feature = "counters")]
        crate::STAGED.fetch_add(staged.staged_bytes() as u64, Ordering::Relaxed);
        let recorded = self
            .recorded
            .lock()
            .staged(&staged, self.engine.version().ok());
        let mut vectors = self.vectors.lock();
        vectors.committing(&staged);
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
            vectors.release();
            drop(vectors);
            self.rolled_back();
            self.set_up(false);
            return Err(error);
        }
        self.committed();
        self.recorded
            .lock()
            .commit(self.engine.version().ok(), recorded);
        drop(vectors);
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

    fn committed(&self) {
        self.names.lock().commit();
        self.kept.lock().commit();
    }

    fn rolled_back(&self) {
        self.names.lock().rollback();
        self.kept.lock().rollback();
        self.recorded.lock().rollback();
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

    /// docs/spec/storage/durability.md, Savepoint
    pub(crate) fn savepoint(&self) -> Result<Savepoint, StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        let Some((txn, chunks, frames, queued)) = open.begun() else {
            return Err(unopened());
        };
        chunks.stage(txn);
        Ok(Savepoint {
            staged: txn.savepoint(),
            frames: frames.len(),
            joined: frames.last().map_or_default(Frame::joined),
            names: self.names.lock().mark(),
            kept: self.kept.lock().mark(),
            queued: *queued,
        })
    }

    pub(crate) fn rollback_to(&self, savepoint: &Savepoint) -> Result<(), StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        let Some((txn, chunks, frames, queued)) = open.begun() else {
            return Err(unopened());
        };
        chunks.clear();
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

    /// docs/spec/storage/outbox.md, Kept, Records
    pub(crate) fn outbox_items(
        &self,
        items: crate::outbox::ItemRecord,
    ) -> Result<(), StorageError> {
        self.live()?;
        let frame = self
            .outbox
            .lock()
            .pack_items(items)
            .map_err(|error| self.outbox_failed(error))?;
        self.outbox_stage(frame)
    }

    /// docs/spec/storage/outbox.md, Kept; docs/spec/sync/auth/partitions.yaml, Clear
    pub(crate) fn outbox_clear(&self, identity: &str) -> Result<(), StorageError> {
        self.live()?;
        let frames = self
            .outbox
            .lock()
            .clear(identity)
            .map_err(|error| self.outbox_failed(error))?;
        for frame in frames {
            self.outbox_stage(frame)?;
        }
        Ok(())
    }

    pub fn outbox_stage(&self, frame: Frame) -> Result<(), StorageError> {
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

    pub fn outbox_keep(
        &self,
        work: &mut dyn FnMut(&mut Outbox) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        self.live()?;
        work(&mut self.outbox.lock()).map_err(|error| self.outbox_failed(error))
    }

    /// docs/spec/storage/outbox.md, Kept
    pub fn outbox_keeping(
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
    pub fn outbox_open(
        &self,
        identity: &str,
    ) -> Result<Option<(Items, Latest, Pinned)>, StorageError> {
        let pinned = self.outbox_read(&mut Outbox::pin);
        let Some(items) = self.outbox_read(&mut |outbox| outbox.items(identity)) else {
            return Ok(None);
        };
        let latest = self.outbox_read(&mut |outbox| outbox.latest(identity))?;
        Ok(Some((items, latest, pinned)))
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn outbox_shelve(
        &self,
        pinned: &Pinned,
        identity: &str,
        restored: &[(u64, u64)],
    ) -> Result<(), StorageError> {
        if restored.is_empty() {
            return Ok(());
        }
        self.fence(false)?;
        self.outbox.lock().shelve(pinned, identity, restored);
        self.outbox_write(&[])?;
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn outbox_land(&self) -> Result<(), StorageError> {
        if self.outbox.lock().naming() {
            self.outbox_write(&[])?;
        }
        Ok(())
    }

    pub fn outbox_read<T>(&self, work: &mut dyn FnMut(&mut Outbox) -> T) -> T {
        work(&mut self.outbox.lock())
    }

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
        self.latch(error)
    }

    /// docs/spec/storage/outbox.md, Withdrawn
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn withdrawn(&self, error: lsm::Error) -> StorageError {
        let failure = self
            .outbox
            .lock()
            .failure()
            .map(|failure| self.outbox_failed(failure));
        let error = self.failed(error);
        failure.unwrap_or(error)
    }

    /// docs/engineering/size.yaml, Generics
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

    /// docs/spec/storage/end.md, Failed
    #[cfg(feature = "counters")]
    fn unread(&self) -> Result<(), StorageError> {
        if crate::unread() {
            return Err(self.latch(crate::unread_error()));
        }
        Ok(())
    }

    fn keys_run(
        &self,
        work: &mut dyn FnMut(&mut Keys<'_>) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        self.live()?;
        #[cfg(feature = "counters")]
        self.unread()?;
        let mut open = self.open.lock();
        let generation = self.generation();
        let writable = self.writable();
        let Spare { keys: spare, scans } = std::mem::take(&mut *self.spare.lock());
        if let Open::Begun { txn, chunks, .. } = &mut *open {
            txn.lend(scans);
            let mut keys = Keys::new(
                txn,
                self,
                (&self.names, &self.kept),
                generation,
                writable,
                (spare, std::mem::take(chunks)),
            );
            let done = work(&mut keys);
            keys.names_flush();
            *chunks = keys.chunks_take();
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
            self,
            (&self.names, &self.kept),
            generation,
            writable,
            (spare, crate::keyspace::vector::Unstaged::default()),
        );
        let done = work(&mut keys);
        keys.names_flush();
        keys.chunks_stage();
        let keys = keys.spare();
        self.spare.write(Spare {
            keys,
            scans: alone.scratch(),
        });
        let wrote = alone.staged();
        let done = done.and_then(|()| {
            self.checked()?;
            if wrote && !writable {
                return Err(unset());
            }
            Ok(())
        });
        let mut vectors = self.vectors.lock();
        #[cfg(feature = "counters")]
        crate::STAGED.fetch_add(alone.staged_bytes() as u64, Ordering::Relaxed);
        let recorded = self
            .recorded
            .lock()
            .staged(&alone, self.engine.version().ok());
        let committed = done.and_then(|()| {
            vectors.committing(&alone);
            alone
                .commit(self.durable())
                .map_err(|error| self.withdrawn(error))
        });
        if committed.is_ok() {
            self.committed();
            self.recorded
                .lock()
                .commit(self.engine.version().ok(), recorded);
            drop(vectors);
            if wrote {
                self.owe();
            }
        } else {
            vectors.release();
            drop(vectors);
            self.rolled_back();
        }
        committed.map_err(|error| self.found(error))
    }

    /// docs/spec/storage/outbox.md, Base
    pub(crate) const fn recorded(&self) -> &Guarded<crate::keyspace::recorded::Recorded> {
        &self.recorded
    }

    /// docs/spec/search/vector.yaml, Resident
    pub(crate) fn vectors(&self) -> &Guarded<crate::keyspace::vector::Residents> {
        &self.vectors
    }

    pub(crate) fn snapshot(&self) -> Result<lsm::Transaction, StorageError> {
        self.live()?;
        self.engine.snapshot().map_err(|error| self.failed(error))
    }

    pub fn pinned(&self) -> Result<(lsm::Transaction, Option<u64>), StorageError> {
        let stamp = self.kept.lock().stamp();
        Ok((self.snapshot()?, stamp))
    }

    pub(crate) fn snapshot_keys<T>(
        &self,
        (snapshot, stamp): (&mut lsm::Transaction, Option<u64>),
        work: &mut dyn FnMut(&mut Keys<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        #[cfg(feature = "counters")]
        self.unread()?;
        let Spare { keys: spare, scans } = std::mem::take(&mut *self.spare.lock());
        snapshot.lend(scans);
        let mut keys = Keys::reading(
            snapshot,
            self,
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
