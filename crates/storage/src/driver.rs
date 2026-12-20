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
fn engine(error: lsm::Error) -> StorageError {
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

// docs/spec/storage/segments.md, Admission, Sorted
const BACKLOG: u64 = 4 * 1024 * 1024;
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

pub(crate) struct Driver {
    engine: Arc<lsm::Engine>,
    arenas: Arenas,
    open: Guarded<Open>,
    // docs/spec/storage/lifecycle.yaml, Stepped
    stepped: RefCell<Stepped>,
    names: Guarded<Names>,
    kept: Guarded<crate::keyspace::kept::Kept>,
    spare: Guarded<Spare>,
    generation: AtomicI64,
    life: Guarded<Life>,
    full: AtomicBool,
    due: AtomicU64,
    /// docs/spec/storage/outbox.md, Batch
    outbox: Arc<Guarded<Outbox>>,
    #[cfg(feature = "counters")]
    unsynced: AtomicBool,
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

enum Open {
    Idle {
        frames: Vec<Frame>,
    },
    Begun {
        txn: lsm::Transaction,
        frames: Vec<Frame>,
        creation_time: f64,
        commit_seq: i64,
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
    pub(crate) fn open(path: &str, key: &lsm::Key) -> Result<Self, StorageError> {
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

    fn named(
        io: &Arc<dyn lsm::Io>,
        name: &str,
        outbox: Outbox,
        key: &lsm::Key,
    ) -> Result<Self, StorageError> {
        let outbox = Arc::new(Guarded::new(outbox));
        let journal: Arc<dyn lsm::Journal> = Arc::new(Journal(Arc::clone(&outbox)));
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
            stepped: RefCell::new(Stepped::Idle),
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
            begun: AtomicU64::new(0),
            fences: AtomicU64::new(0),
        })
    }

    fn options() -> lsm::Options {
        lsm::Options {
            backlog: BACKLOG,
            cache: CACHE,
            reserved: 2,
            filtered: crate::keyspace::documents::filtered,
            ..lsm::Options::default()
        }
    }

    #[cfg(feature = "counters")]
    pub(crate) fn steps(&self) -> u64 {
        self.engine.steps()
    }

    #[cfg(feature = "counters")]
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

    pub(crate) fn counters(&self) -> lsm::Counters {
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

    pub(crate) fn due(&self) -> u64 {
        self.due.swap(0, Ordering::AcqRel)
    }

    pub(crate) fn owed(&self) -> u64 {
        self.due.load(Ordering::Acquire)
    }

    pub(crate) fn step(&self, frames: u64) -> Result<(u64, u64), StorageError> {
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

    pub(crate) fn synchronous(&self, full: bool) {
        self.full.store(full, Ordering::Release);
    }

    fn durable(&self) -> bool {
        self.full.load(Ordering::Acquire)
    }

    pub(crate) fn wal_fence_write(&self) -> Result<(), StorageError> {
        self.fence(false)
    }

    /// docs/spec/storage/durability.md, Fence
    pub(crate) fn fence(&self, ordered: bool) -> Result<(), StorageError> {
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
    pub(crate) fn fence_ask(&self) -> Result<(), StorageError> {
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
    pub(crate) fn fence_hand(&self) -> Option<Fence> {
        let mut outbox = self.outbox.lock();
        if !matches!(outbox.fencing, Handoff::Asked) {
            return None;
        }
        let (file, epoch) = outbox.log();
        let fence = Fence {
            file,
            done: Arc::new(OnceLock::new()),
        };
        outbox.fencing = Handoff::Handed {
            number: self.begun.fetch_add(1, Ordering::AcqRel) + 1,
            epoch,
            done: Arc::clone(&fence.done),
            again: false,
        };
        Some(fence)
    }

    /// docs/spec/storage/maintenance.md, Fenced
    pub(crate) fn fence_out(&self) -> bool {
        self.outbox.lock().draining()
    }

    /// docs/spec/storage/durability.md, Asked
    pub(crate) fn fence_take(&self) -> Result<(), StorageError> {
        let mut outbox = self.outbox.lock();
        let Handoff::Handed {
            number,
            epoch,
            done,
            again,
        } = &outbox.fencing
        else {
            return Ok(());
        };
        let Some(synced) = done.get() else {
            return Ok(());
        };
        let (number, epoch, synced, again) = (*number, *epoch, synced.clone(), *again);
        outbox.fencing = if again { Handoff::Asked } else { Handoff::Idle };
        drop(outbox);
        synced.map_err(|error| self.failed(error))?;
        self.outbox.lock().fence_kept(epoch);
        self.fences.fetch_max(number, Ordering::AcqRel);
        Ok(())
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

    pub(crate) fn life(&self) -> Life {
        self.life.read()
    }

    fn moved(&self, event: Event) {
        let mut life = self.life.lock();
        *life = life.moved(event);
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

    pub(crate) fn ended(&self) -> bool {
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

    pub(crate) fn begin_setup(&self) -> Result<(), StorageError> {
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

    fn committed(&self) {
        self.names.lock().commit();
        self.kept.lock().commit();
    }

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

    /// docs/spec/storage/durability.md, Savepoint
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
    pub(crate) fn outbox_unleave(&self, identity: &str) -> Result<(), StorageError> {
        self.outbox_keep(&mut |outbox| outbox.unleft(identity))?;
        self.outbox_land()
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn outbox_open(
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
    pub(crate) fn outbox_shelve(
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
    pub(crate) fn outbox_land(&self) -> Result<(), StorageError> {
        if self.outbox.lock().naming() {
            self.outbox_write(&[])?;
        }
        Ok(())
    }

    pub(crate) fn outbox_read<T>(&self, work: &mut dyn FnMut(&mut Outbox) -> T) -> T {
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

    fn keys_run(
        &self,
        work: &mut dyn FnMut(&mut Keys<'_>) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        self.live()?;
        #[cfg(feature = "counters")]
        if crate::unread() {
            return Err(self.failed(lsm::Error::Io {
                file: "segment".to_owned(),
                detail: "the bench failed this read".to_owned(),
            }));
        }
        let mut open = self.open.lock();
        let generation = self.generation();
        let writable = self.writable();
        let Spare { keys: spare, scans } = std::mem::take(&mut *self.spare.lock());
        if let Some(txn) = open.txn() {
            txn.lend(scans);
            let mut keys = Keys::new(
                txn,
                self,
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
            self.checked()?;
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

    pub(crate) fn snapshot(&self) -> Result<lsm::Transaction, StorageError> {
        self.live()?;
        self.engine.snapshot().map_err(|error| self.failed(error))
    }

    pub(crate) fn pinned(&self) -> Result<(lsm::Transaction, Option<u64>), StorageError> {
        let stamp = self.kept.lock().stamp();
        Ok((self.snapshot()?, stamp))
    }

    pub(crate) fn snapshot_keys<T>(
        &self,
        (snapshot, stamp): (&mut lsm::Transaction, Option<u64>),
        work: &mut dyn FnMut(&mut Keys<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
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

/// docs/spec/storage/maintenance.md, Fenced
#[cfg(feature = "counters")]
pub fn drained(n: usize) -> Result<(u64, u64), StorageError> {
    let path = ":memory:drained";
    let driver = Driver::open(path, &lsm::bench_key())?;
    let at = lsm::counted::Class::ALL
        .iter()
        .position(|class| *class == lsm::counted::Class::Outbox)
        .unwrap_or(0);
    let orders = || crate::FILES.read()[at].orders;
    let commit = |key: usize, size: usize| -> Result<(), StorageError> {
        driver.begin_setup()?;
        if let Some(txn) = driver.open.lock().txn() {
            txn.write(format!("drained{key:08}").as_bytes(), vec![7; size]);
        }
        driver.commit()
    };
    commit(0, 1)?;
    driver.fence_ask()?;
    let fence = driver
        .fence_hand()
        .ok_or_else(|| StorageError::Invariant("the probe's fence was not handed".to_owned()))?;
    let size = usize::try_from(2 * BACKLOG).unwrap_or(usize::MAX) / n;
    let before = orders();
    for key in 1..=n {
        commit(key, size)?;
    }
    let out = orders() - before;
    fence.sync();
    driver.fence_take()?;
    let before = orders();
    while driver.step(u64::MAX)?.1 > 0 {}
    Ok((out, orders() - before))
}

/// docs/spec/storage/maintenance.md, Fenced; docs/spec/storage/segments.md, Clear
#[cfg(feature = "counters")]
pub fn cleared(n: usize) -> Result<(u64, u64), StorageError> {
    let driver = Driver::open(":memory:cleared", &lsm::bench_key())?;
    let size = usize::try_from(BACKLOG).unwrap_or(usize::MAX) / n;
    let commit = |key: usize, value: Option<usize>| -> Result<(), StorageError> {
        driver.begin_setup()?;
        if let Some(txn) = driver.open.lock().txn() {
            let key = format!("cleared{key:08}");
            match value {
                Some(size) => txn.write(key.as_bytes(), vec![7; size]),
                None => txn.delete(key.as_bytes()),
            }
        }
        driver.commit()
    };
    for key in 0..2 * n {
        commit(key, Some(size))?;
    }
    while driver.step(u64::MAX)?.1 > 0 {}
    for key in 0..2 * n {
        commit(key, None)?;
    }
    driver.fence_ask()?;
    let fence = driver
        .fence_hand()
        .ok_or_else(|| StorageError::Invariant("the probe's fence was not handed".to_owned()))?;
    for key in 2 * n..4 * n {
        commit(key, Some(size / 2))?;
    }
    let out = driver.counters().clears;
    fence.sync();
    driver.fence_take()?;
    while driver.step(u64::MAX)?.1 > 0 {}
    for key in 4 * n..6 * n {
        commit(key, Some(size / 2))?;
    }
    while driver.step(u64::MAX)?.1 > 0 {}
    Ok((out, driver.counters().planned))
}

#[cfg(feature = "counters")]
#[derive(Clone, Copy, Default)]
pub struct Synced {
    pub syncs: u64,
    pub orders: u64,
}

#[cfg(feature = "counters")]
#[derive(Clone, Copy, Default)]
pub struct Committed {
    pub commits: Synced,
    pub steps: Synced,
    pub fence: Synced,
}

/// docs/spec/storage/durability.md, Commit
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

/// docs/spec/storage/lifecycle.yaml, Shut
#[cfg(feature = "counters")]
pub struct Reopened {
    pub written: u64,
    pub syncs: u64,
    pub size: u64,
}

/// docs/spec/storage/lifecycle.yaml, Shut
#[cfg(feature = "counters")]
pub fn shut(path: &str, calls: usize, closed: bool) -> Result<(), StorageError> {
    let title = value::Value::String("t".repeat(1024));
    let driver = Driver::open(path, &lsm::bench_key())?;
    for at in 0..calls.div_ceil(100) {
        if at == 0 {
            driver.begin_setup()?;
        } else {
            driver.begin()?;
        }
        for call in at * 100..calls.min(at * 100 + 100) {
            let mut args = value::Object::new();
            args.insert("title", title.clone());
            driver.outbox_stage(Frame::call(
                format!("call{call:08}"),
                "probe".to_owned(),
                "probe:write",
                &value::Value::Object(args),
                &[],
                &[],
                None,
            ))?;
        }
        driver.commit()?;
    }
    driver.fence(false)?;
    while closed && !driver.close_step(true)? {}
    Ok(())
}

/// docs/spec/storage/lifecycle.yaml, Shut
#[cfg(feature = "counters")]
pub fn reopened(path: &str) -> Result<Reopened, StorageError> {
    let before = crate::FILES.read()[lsm::counted::Class::Outbox as usize];
    let driver = Driver::open(path, &lsm::bench_key())?;
    let done = crate::FILES.read()[lsm::counted::Class::Outbox as usize].since(before);
    let size = driver.outbox.lock().log().0.size().map_err(engine)?;
    Ok(Reopened {
        written: done.bytes,
        syncs: done.syncs,
        size,
    })
}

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

/// docs/spec/storage/outbox.md, Order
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

/// docs/spec/storage/outbox.md, Batch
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

/// docs/spec/storage/outbox.md, Withdrawn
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
