use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;

use crate::error::StorageError;
use crate::guarded::Guarded;
use crate::keyspace::names::Names;
use crate::keyspace::{engine, Keys};

#[cold]
#[inline(never)]
fn not_run() -> StorageError {
    StorageError::Unsatisfiable("keyspace work did not run".to_owned())
}

/// A checkpoint the store asks for: one bounded step of folding and merging, or all of it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Checkpoint {
    Step { frames: u64 },
    Truncate,
}

/// Log bytes one WAL frame stands for, so the host's frame budget reads the engine's backlog: the
/// host's checkpoint falls due at half the backlog past which a commit folds the log itself, so
/// a fold normally runs as bounded steps between commits rather than inside one.
const FRAME: u64 = 2048;

/// The file system a store opens over.
pub(crate) use lsm::Io as Files;

/// The store over the log-structured engine: typed keyspace work runs inside the open
/// transaction, or alone in one committed at once.
pub(crate) struct Driver {
    engine: Arc<lsm::Engine>,
    open: Guarded<Open>,
    generation: AtomicI64,
    ended: AtomicBool,
    /// Whether a commit returns only once it is durable: a FULL commit.
    full: AtomicBool,
    /// Engine keys the store read and wrote: the work a cost gate counts.
    work: std::sync::atomic::AtomicU64,
}

struct Open {
    txn: Option<lsm::Transaction>,
    names: Names,
}

impl Driver {
    pub(crate) fn open(path: &str) -> Result<Self, StorageError> {
        let io = Self::io(path)?;
        #[cfg(target_arch = "wasm32")]
        if !path.starts_with(":memory:") {
            // The pool is the store's alone, so its files are named for no path: a store's pool
            // copied to another path, as a crash image is, opens as the same store.
            return Self::named(io, "store");
        }
        Self::open_on(path, io)
    }

    fn io(path: &str) -> Result<Arc<dyn lsm::Io>, StorageError> {
        if path.starts_with(":memory:") {
            return Ok(Arc::new(lsm::MemoryIo::new()));
        }
        #[cfg(target_arch = "wasm32")]
        {
            crate::opfs::pool(path)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let path = std::path::Path::new(path);
            if std::fs::metadata(path).is_ok_and(|held| held.len() > 0) {
                return Err(StorageError::Layout(
                    "the path holds a SQL database, not a store on the log-structured engine; the store was preserved"
                        .to_owned(),
                ));
            }
            let dir = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::Path::new("."));
            Ok(Arc::new(lsm::FsIo::open(dir).map_err(engine)?))
        }
    }

    /// Deletes the store at `path`: the engine's files, and a SQL database an earlier layout left
    /// at the path itself with its log and shared memory.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn delete(path: &str) -> Result<(), StorageError> {
        let at = std::path::Path::new(path);
        let dir = at
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let io = lsm::FsIo::open(dir).map_err(engine)?;
        lsm::Engine::delete(&io, Self::name(path)).map_err(engine)?;
        for suffix in ["", "-wal", "-shm"] {
            let file = format!("{path}{suffix}");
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

    /// The store's files are named after the path's last component.
    fn name(path: &str) -> &str {
        path.rsplit(['/', '\\']).next().unwrap_or(path)
    }

    pub(crate) fn open_on(path: &str, io: Arc<dyn lsm::Io>) -> Result<Self, StorageError> {
        Self::named(io, Self::name(path))
    }

    fn named(io: Arc<dyn lsm::Io>, name: &str) -> Result<Self, StorageError> {
        let engine = lsm::Engine::open(io, name).map_err(|error| match error {
            lsm::Error::Corrupt { .. } => {
                StorageError::IncompatibleStore(format!("{error}; the store was preserved"))
            }
            other => engine(other),
        })?;
        Ok(Self {
            engine: Arc::new(engine),
            open: Guarded::new(Open {
                txn: None,
                names: Names::default(),
            }),
            generation: AtomicI64::new(0),
            ended: AtomicBool::new(false),
            full: AtomicBool::new(false),
            work: std::sync::atomic::AtomicU64::new(0),
        })
    }

    pub(crate) fn generation(&self) -> i64 {
        self.generation.load(Ordering::Acquire)
    }

    pub(crate) fn generation_write(&self, generation: i64) {
        self.generation.store(generation, Ordering::Release);
    }

    /// Folds the engine's log into a segment and runs the merges that calls for, whole or in one
    /// step of at most `frames` frames of work; answers the frames still pending and those done.
    pub(crate) fn checkpoint(&self, checkpoint: Checkpoint) -> Result<(u64, u64), StorageError> {
        self.live()?;
        match checkpoint {
            Checkpoint::Step { frames } => {
                let budget = usize::try_from(frames.saturating_mul(FRAME)).unwrap_or(usize::MAX);
                let step = self
                    .engine
                    .step(budget)
                    .map_err(|error| self.failed(error))?;
                Ok((
                    step.remaining.div_ceil(FRAME),
                    (step.work as u64).div_ceil(FRAME),
                ))
            }
            Checkpoint::Truncate => {
                let frames = self.wal_frames()?;
                self.engine
                    .checkpoint()
                    .map_err(|error| self.failed(error))?;
                Ok((0, frames))
            }
        }
    }

    /// Makes every later commit durable before it returns (FULL), or not (NORMAL).
    pub(crate) fn synchronous(&self, full: bool) {
        self.full.store(full, Ordering::Release);
    }

    fn durable(&self) -> bool {
        self.full.load(Ordering::Acquire)
    }

    pub(crate) fn wal_fence_write(&self) -> Result<(), StorageError> {
        self.live()?;
        if self.transaction_active() {
            return Err(StorageError::Unsatisfiable(
                "WAL durability fence requires no active transaction".into(),
            ));
        }
        self.engine.flush().map_err(|error| self.failed(error))
    }

    fn live(&self) -> Result<(), StorageError> {
        if self.ended.load(Ordering::Acquire) {
            return Err(StorageError::Ended);
        }
        Ok(())
    }

    /// An engine error, ending the instance when the engine ended: a failed sync, not a
    /// withdrawn write.
    fn failed(&self, error: lsm::Error) -> StorageError {
        if matches!(
            error,
            lsm::Error::Indeterminate | lsm::Error::Ended | lsm::Error::Closing
        ) {
            self.ended.store(true, Ordering::Release);
        }
        engine(error)
    }

    pub(crate) fn close(&self, durable: bool) -> Result<(), StorageError> {
        {
            let mut open = self.open.lock();
            open.txn = None;
            open.names.rollback();
        }
        self.live()?;
        if durable {
            self.engine.close().map_err(|error| self.failed(error))
        } else {
            Ok(())
        }
    }

    pub(crate) fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    pub(crate) fn wal_frames(&self) -> Result<u64, StorageError> {
        Ok(self.engine.backlog().map_err(engine)?.div_ceil(FRAME))
    }

    pub(crate) fn transaction_active(&self) -> bool {
        self.open.lock().txn.is_some()
    }

    pub(crate) fn begin(&self) -> Result<(), StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        if open.txn.is_some() {
            return Err(StorageError::Unsatisfiable(
                "cannot start a transaction within a transaction".into(),
            ));
        }
        open.txn = Some(self.engine.transaction());
        Ok(())
    }

    pub(crate) fn commit(&self) -> Result<(), StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        let staged = open.txn.take().ok_or_else(|| {
            StorageError::Unsatisfiable("cannot commit - no transaction is active".into())
        })?;
        if let Err(error) = staged.commit(self.durable()) {
            open.names.rollback();
            return Err(self.failed(error));
        }
        open.names.commit();
        Ok(())
    }

    pub(crate) fn rollback(&self) -> Result<(), StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        if open.txn.take().is_none() {
            return Err(StorageError::Unsatisfiable(
                "cannot rollback - no transaction is active".into(),
            ));
        }
        open.names.rollback();
        Ok(())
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
        let Open { txn, names, .. } = &mut *open;
        if let Some(txn) = txn {
            let mut keys = Keys::new(txn, names, generation);
            let done = work(&mut keys);
            self.work.fetch_add(keys.work, Ordering::Relaxed);
            return done;
        }
        let mut alone = self.engine.transaction();
        let mut keys = Keys::new(&mut alone, names, generation);
        let done = work(&mut keys);
        self.work.fetch_add(keys.work, Ordering::Relaxed);
        let committed = done.and_then(|()| {
            alone
                .commit(self.durable())
                .map_err(|error| self.failed(error))
        });
        match committed {
            Ok(()) => names.commit(),
            Err(_) => names.rollback(),
        }
        committed
    }

    /// Counts `rows` a commit examined outside the engine, such as a batch's rows it looked
    /// through, as work a cost gate counts.
    pub(crate) fn note(&self, rows: u64) {
        self.work.fetch_add(rows, Ordering::Relaxed);
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn memory(&self) -> Result<lsm::Memory, StorageError> {
        self.engine.memory().map_err(engine)
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn stored(&self) -> Result<lsm::Stored, StorageError> {
        self.engine.stored().map_err(engine)
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn decoded(&self) -> usize {
        self.engine.decoded()
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn work(&self) -> u64 {
        self.work.load(Ordering::Relaxed)
    }
}
