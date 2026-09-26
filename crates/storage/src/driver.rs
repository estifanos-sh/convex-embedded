use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;

use crate::cell::Value;
use rustc_hash::FxHashMap;

use crate::error::StorageError;
use crate::guarded::Guarded;
use crate::keyspace::names::Names;
use crate::keyspace::{engine, Keys};
use crate::kv::exec::Exec;
use crate::kv::shape::Shape;
use crate::kv::sql::Statement;
use crate::row::Row;
use crate::sql::PlanRef;
use crate::sql::Query;

/// A checkpoint the store asks for: one bounded step of folding and merging, or all of it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Checkpoint {
    Step { frames: u64 },
    Truncate,
}

pub(crate) fn text_value(value: impl Into<String>) -> Value {
    Value::build_text(value.into())
}

/// Log bytes one WAL frame stands for, so the host's frame budget reads the engine's backlog: the
/// host's checkpoint falls due at half the backlog past which a commit folds the log itself, so
/// a fold normally runs as bounded steps between commits rather than inside one.
const FRAME: u64 = 2048;

/// The file system a store opens over.
pub(crate) use lsm::Io as Files;

/// The store over the log-structured engine: typed work and statements run inside the open
/// transaction, or alone in one committed at once.
pub(crate) struct Driver {
    engine: Arc<lsm::Engine>,
    open: Guarded<Open>,
    generation: AtomicI64,
    ended: AtomicBool,
    /// Whether a commit returns only once it is durable: a FULL commit.
    full: AtomicBool,
    changes: AtomicI64,
    /// Engine keys every statement read and wrote: the work a cost gate counts.
    work: std::sync::atomic::AtomicU64,
}

struct Open {
    txn: Option<lsm::Transaction>,
    names: Names,
    catalog: FxHashMap<String, Arc<Shape>>,
    /// Each statement's SQL as the engine read it, by its text.
    statements: FxHashMap<String, Arc<Statement>>,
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
                return Err(StorageError::IncompatibleStore(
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
                catalog: FxHashMap::default(),
                statements: FxHashMap::default(),
            }),
            generation: AtomicI64::new(0),
            ended: AtomicBool::new(false),
            full: AtomicBool::new(false),
            changes: AtomicI64::new(0),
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
        if matches!(error, lsm::Error::Indeterminate | lsm::Error::Ended) {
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

    pub(crate) fn execute<I>(&self, query: impl Query, params: I) -> Result<(), StorageError>
    where
        I: IntoIterator<Item = Value>,
    {
        self.run_rows(query, params, |_| Ok(()))
    }

    pub(crate) fn run_rows<I>(
        &self,
        query: impl Query,
        params: I,
        mut on_row: impl FnMut(Row<'_>) -> Result<(), StorageError>,
    ) -> Result<(), StorageError>
    where
        I: IntoIterator<Item = Value>,
    {
        self.run_rows_until(query, params, |row| {
            on_row(row)?;
            Ok(ControlFlow::Continue(()))
        })
    }

    /// Runs the statement's plan, then hands its rows to `on_row` with no lock held, so a
    /// caller may run other statements while it decodes.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "statements are copied constants, passed by value at every call"
    )]
    pub(crate) fn run_rows_until<I>(
        &self,
        query: impl Query,
        params: I,
        mut on_row: impl FnMut(Row<'_>) -> Result<ControlFlow<()>, StorageError>,
    ) -> Result<(), StorageError>
    where
        I: IntoIterator<Item = Value>,
    {
        self.live()?;
        let params: Vec<Value> = params.into_iter().collect();
        let rows = self.step(&query, &params)?;
        for row in &rows {
            if on_row(Row::new(row))?.is_break() {
                break;
            }
        }
        Ok(())
    }

    fn step(&self, query: &impl Query, params: &[Value]) -> Result<Vec<Vec<Value>>, StorageError> {
        let mut open = self.open.lock();
        let Open {
            txn,
            names,
            catalog,
            statements,
        } = &mut *open;
        let plan = query.plan();
        let control = match plan {
            PlanRef::Raw => {
                let sql = query.sql();
                if let Some(statement) = statements.get(sql) {
                    Some(Arc::clone(statement))
                } else {
                    let statement = Arc::new(Statement::read(sql)?);
                    statements.insert(sql.to_owned(), Arc::clone(&statement));
                    Some(statement)
                }
            }
            PlanRef::Plan(_) => None,
        };
        match control.as_deref() {
            Some(Statement::Begin) => {
                if txn.is_some() {
                    return Err(StorageError::Unsatisfiable(
                        "cannot start a transaction within a transaction".into(),
                    ));
                }
                *txn = Some(self.engine.transaction());
                return Ok(Vec::new());
            }
            Some(Statement::Commit) => {
                let staged = txn.take().ok_or_else(|| {
                    StorageError::Unsatisfiable("cannot commit - no transaction is active".into())
                })?;
                if let Err(error) = staged.commit(self.durable()) {
                    names.rollback();
                    return Err(self.failed(error));
                }
                names.commit();
                return Ok(Vec::new());
            }
            Some(Statement::Rollback) => {
                if txn.take().is_none() {
                    return Err(StorageError::Unsatisfiable(
                        "cannot rollback - no transaction is active".into(),
                    ));
                }
                catalog.clear();
                names.rollback();
                return Ok(Vec::new());
            }
            _ => {}
        }
        let generation = self.generation();
        let run = |exec: &mut Exec<'_>| match &control {
            Some(statement) => statement.run(exec, params),
            None => crate::kv::plan::run(exec, plan, params),
        };
        let (rows, changes) = if let Some(open) = txn {
            let mut exec = Exec::new(open, catalog, statements, generation);
            let ran = run(&mut exec);
            self.work.fetch_add(exec.work, Ordering::Relaxed);
            ran?;
            (exec.rows, exec.changes)
        } else {
            {
                let mut alone = self.engine.transaction();
                let mut exec = Exec::new(&mut alone, catalog, statements, generation);
                let ran = run(&mut exec);
                self.work.fetch_add(exec.work, Ordering::Relaxed);
                let (rows, changes) = (exec.rows, exec.changes);
                if let Err(error) = ran {
                    catalog.clear();
                    return Err(error);
                }
                alone
                    .commit(self.durable())
                    .map_err(|error| self.failed(error))?;
                (rows, changes)
            }
        };
        self.changes.store(changes, Ordering::Release);
        Ok(rows)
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
        open.catalog.clear();
        open.names.rollback();
        Ok(())
    }

    /// Runs `work` on the store's keyspaces in the open transaction, or in one committed when
    /// it succeeds. `work` must not reach the driver again.
    pub(crate) fn keys<T>(
        &self,
        work: impl FnOnce(&mut Keys<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut work = Some(work);
        let mut out = None;
        self.keys_run(&mut |keys| {
            if let Some(work) = work.take() {
                out = Some(work(keys)?);
            }
            Ok(())
        })?;
        out.ok_or_else(|| StorageError::Unsatisfiable("keyspace work did not run".to_owned()))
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

    pub(crate) fn run_row<T, I>(
        &self,
        query: impl Query,
        params: I,
        decode: impl FnOnce(Row<'_>) -> Result<T, StorageError>,
    ) -> Result<Option<T>, StorageError>
    where
        I: IntoIterator<Item = Value>,
    {
        let mut decode = Some(decode);
        let mut out = None;
        self.run_rows_until(query, params, |row| {
            if let Some(decode) = decode.take() {
                out = Some(decode(row)?);
            }
            Ok(ControlFlow::Break(()))
        })?;
        Ok(out)
    }

    pub(crate) fn changes(&self) -> i64 {
        self.changes.load(Ordering::Acquire)
    }

    /// Counts `rows` a commit examined outside the engine, such as a batch's rows it looked
    /// through, as work a cost gate counts.
    pub(crate) fn note(&self, rows: u64) {
        self.work.fetch_add(rows, Ordering::Relaxed);
    }

    /// Forgets the tables the last schema change described; the catalog rereads them.
    pub(crate) fn clear_statements(&self) {
        self.open.lock().catalog.clear();
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn memory(&self) -> Result<lsm::Memory, StorageError> {
        self.engine.memory().map_err(engine)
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
