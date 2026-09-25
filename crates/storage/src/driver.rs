use std::{
    num::NonZeroUsize,
    ops::ControlFlow,
    sync::{
        atomic::{AtomicBool, AtomicI64, Ordering},
        Arc,
    },
    time::Duration,
};

use rustc_hash::FxHashMap;

use crate::error::StorageError;
use crate::guarded::Guarded;
#[cfg(target_arch = "wasm32")]
use crate::opfs::Opfs;
use crate::sql::{self, Query};
#[cfg(not(target_arch = "wasm32"))]
use turso_core::PlatformIO;
use turso_core::{
    Connection, Database, DatabaseOpts, MemoryIO, OpenFlags, Statement, StepResult, Value, IO,
};

use crate::row::Row;
use turso_core::types::Text;

/// A checkpoint the store runs: one bounded PASSIVE step, or the whole log backfilled and the
/// WAL truncated.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Checkpoint {
    Step { frames: u64 },
    Truncate,
}

/// The file system a store opens over.
pub(crate) use turso_core::IO as Files;

pub(crate) struct Driver {
    io: Arc<dyn IO>,
    /// Keep the database alive for the connection lifetime.
    _keep_alive: Arc<Database>,
    conn: Arc<Connection>,
    generation: AtomicI64,
    /// Set when a durable sync failed. The instance never runs another statement: the pages that
    /// sync covered may be gone from the OS cache, so only a reopen reads what storage holds.
    ended: AtomicBool,
    /// Prepared statements keyed by SQL text. The key stays resident while the statement is checked
    /// out, avoiding a key allocation on every hot statement execution. Failed statements are left as
    /// empty slots and re-prepared on the next run.
    stmts: Guarded<FxHashMap<Box<str>, Option<Statement>>>,
    /// Virtual-machine instructions every statement on this connection has executed: the SQL
    /// work a cost gate counts in place of time.
    #[cfg(feature = "testkit")]
    vm_steps: std::sync::atomic::AtomicU64,
}

impl Driver {
    /// Open the physical store, tune the connection, and prove the file is readable. The first
    /// read forces turso to parse the database header inside this boundary, so unreadable bytes
    /// fail here rather than during schema setup.
    pub(crate) fn open(path: &str) -> Result<Self, StorageError> {
        #[cfg(not(target_arch = "wasm32"))]
        if std::path::Path::new(&format!("{path}.manifest")).exists() {
            return Err(StorageError::IncompatibleStore(
                "the path holds a store on the log-structured engine, not a SQL database; the store was preserved"
                    .to_owned(),
            ));
        }
        Self::open_on(path, Self::io(path)?)
    }

    fn io(path: &str) -> Result<Arc<dyn IO>, StorageError> {
        Ok(if path.starts_with(":memory:") {
            Arc::new(MemoryIO::new())
        } else {
            #[cfg(target_arch = "wasm32")]
            {
                Arc::new(Opfs)
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                Arc::new(PlatformIO::new()?)
            }
        })
    }

    pub(crate) fn open_on(path: &str, io: Arc<dyn IO>) -> Result<Self, StorageError> {
        let driver = Self::new(path, io)?;
        driver.conn.wal_auto_actions_disable();
        for pragma in sql::bootstrap::PRAGMAS {
            driver.execute(pragma, Vec::new())?;
        }
        driver.conn.set_busy_timeout(Duration::from_secs(5));
        // The store owns WAL maintenance: checkpoints run through `wal_write` when the caller has
        // no interactive work, and again on close. The engine's own auto-checkpoint instead runs
        // inside whichever commit crosses its frame threshold, copying every page of the WAL back
        // into the database in that commit — on the browser's OPFS that is one synchronous write
        // per backfilled page and turns a 6ms commit into a 25ms one at a fixed period. Disabling
        // the engine's auto actions also stops it restarting the WAL header underneath the
        // watermarks this store publishes, which is the reason sync-engine consumers opt out.
        driver.run_rows(sql::bootstrap::LIST_TABLES, Vec::new(), |_| Ok(()))?;
        Ok(driver)
    }

    fn new(path: &str, io: Arc<dyn IO>) -> Result<Self, StorageError> {
        let db = Database::open_file_with_flags(
            io.clone(),
            path,
            OpenFlags::Create,
            DatabaseOpts::new().with_custom_types(true),
            None,
        )?;
        let conn = db.connect()?;
        Ok(Self {
            io,
            _keep_alive: db,
            conn,
            generation: AtomicI64::new(0),
            ended: AtomicBool::new(false),
            stmts: Guarded::new(FxHashMap::default()),
            #[cfg(feature = "testkit")]
            vm_steps: std::sync::atomic::AtomicU64::new(0),
        })
    }

    pub(crate) fn generation(&self) -> i64 {
        self.generation.load(Ordering::Acquire)
    }

    pub(crate) fn generation_write(&self, generation: i64) {
        let previous = self.generation.swap(generation, Ordering::AcqRel);
        if previous != generation {
            self.clear_statements();
        }
    }

    /// Runs one checkpoint operation as a `PRAGMA wal_checkpoint` statement, so its guards,
    /// leased IO, and failed-IO drain are owned by the statement. A step answers `(frames still
    /// to backfill, frames it backfilled)`; a truncate `(frames in the log, frames backfilled)`.
    pub(crate) fn checkpoint(&self, checkpoint: Checkpoint) -> Result<(u64, u64), StorageError> {
        let step;
        let sql = match checkpoint {
            Checkpoint::Step { frames } => {
                step = format!("PRAGMA wal_checkpoint({})", frames.max(1));
                step.as_str()
            }
            Checkpoint::Truncate => "PRAGMA wal_checkpoint(TRUNCATE)",
        };
        let (busy, log, backfilled) = self
            .run_row(sql, Vec::new(), |row| {
                Ok((row.int(0)?, row.int(1)?, row.int(2)?))
            })?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("WAL checkpoint returned no status".into())
            })?;
        if busy != 0 {
            return Err(turso_core::LimboError::Busy.into());
        }
        let frames = |count: i64| u64::try_from(count).unwrap_or(0);
        Ok((frames(log), frames(backfilled)))
    }

    pub(crate) fn wal_fence_write(&self) -> Result<(), StorageError> {
        self.live()?;
        if self.transaction_active() {
            return Err(StorageError::Unsatisfiable(
                "WAL durability fence requires no active transaction".into(),
            ));
        }
        self.conn.wal_sync().map_err(|source| {
            self.ended.store(true, Ordering::Release);
            StorageError::CommitIndeterminate(Box::new(source.into()))
        })
    }

    /// Refuses every call once a durable sync failed. The call whose sync failed answered
    /// `CommitIndeterminate`; every later one answers `Ended`.
    fn live(&self) -> Result<(), StorageError> {
        if self.ended.load(Ordering::Acquire) {
            return Err(StorageError::Ended);
        }
        Ok(())
    }

    /// A statement's error, or the instance's end when the engine ended the connection under it.
    fn failed(&self, error: StorageError) -> StorageError {
        if !self.conn.is_closed()
            || matches!(
                error,
                StorageError::CommitIndeterminate(_) | StorageError::Ended
            )
        {
            return error;
        }
        self.ended.store(true, Ordering::Release);
        StorageError::CommitIndeterminate(Box::new(error))
    }

    /// Fence every deferred commit and checkpoint it into the database, then close the connection.
    /// Either failure is returned rather than left to a destructor that cannot report it. An ended
    /// instance attempts no durable work, since only a reopen may read storage, and answers with its
    /// end. Either way the statements are cleared and the connection closed, so close is terminal.
    pub(crate) fn close(&self, durable: bool) -> Result<(), StorageError> {
        let durable = match self.live() {
            Err(ended) => Err(ended),
            Ok(()) if durable => self
                .wal_fence_write()
                .and_then(|()| self.checkpoint(Checkpoint::Truncate).map(drop)),
            Ok(()) => Ok(()),
        };
        self.clear_statements();
        let closed = if self.ended() {
            Ok(())
        } else {
            self.conn.close().map_err(StorageError::from)
        };
        durable.and(closed)
    }

    /// Whether a failed durable sync ended this instance.
    pub(crate) fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    /// Frames appended to the WAL since its last reset. An in-memory read of the shared WAL header.
    pub(crate) fn wal_frames(&self) -> Result<u64, StorageError> {
        Ok(self.conn.wal_state()?.max_frame)
    }

    pub(crate) fn transaction_active(&self) -> bool {
        !self.conn.get_auto_commit()
    }

    pub(crate) fn execute<I>(&self, query: impl Query, params: I) -> Result<(), StorageError>
    where
        I: IntoIterator<Item = Value>,
    {
        self.run_rows(query, params, |_| Ok(()))
    }

    /// Run a statement, streaming each result row through `on_row` as it is stepped. Rows are
    /// register pointers invalidated by the next step, so `on_row` must decode, not retain.
    /// The statement is always reset before going back to the cache, even on error, so it never
    /// holds locks or registers between runs.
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

    /// Run a statement, streaming each result row through `on_row` until it asks to stop by
    /// returning `ControlFlow::Break`. Callers driving a byte or record budget break as soon as the
    /// budget is reached, so large trailing rows are never stepped. Rows are register pointers
    /// invalidated by the next step, so `on_row` must decode, not retain.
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
        let sql = sql::bootstrap::generation_sql(query.sql(), self.generation());
        let sql = sql.as_ref();
        let mut stmt = self.take_stmt(sql)?;
        Self::bind(&mut stmt, params)?;
        let result = self.step_rows(&mut stmt, sql, &mut on_row);
        stmt.reset_best_effort();
        if result.is_ok() {
            self.put_stmt(sql, stmt);
        }
        result.map_err(|error| self.failed(error))
    }

    /// Run a statement expected to yield at most one row and decode it.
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

    /// Rows affected by the most recent statement.
    pub(crate) fn changes(&self) -> i64 {
        self.conn.changes()
    }

    /// Drop all cached prepared statements (called when the schema changes).
    pub(crate) fn clear_statements(&self) {
        self.stmts.lock().clear();
    }

    fn take_stmt(&self, sql: &str) -> Result<Statement, StorageError> {
        if let Some(slot) = self.stmts.lock().get_mut(sql) {
            if let Some(mut stmt) = slot.take() {
                stmt.clear_bindings();
                return Ok(stmt);
            }
        }
        Ok(self.conn.prepare(sql)?)
    }

    fn put_stmt(&self, sql: &str, stmt: Statement) {
        let mut stmts = self.stmts.lock();
        match stmts.get_mut(sql) {
            Some(slot) => *slot = Some(stmt),
            None => {
                stmts.insert(sql.into(), Some(stmt));
            }
        }
    }
}

impl Driver {
    fn bind<I>(stmt: &mut Statement, params: I) -> Result<(), StorageError>
    where
        I: IntoIterator<Item = Value>,
    {
        for (i, value) in params.into_iter().enumerate() {
            stmt.bind_at(NonZeroUsize::MIN.saturating_add(i), value)?;
        }
        Ok(())
    }

    #[cfg(feature = "testkit")]
    pub(crate) fn vm_steps(&self) -> u64 {
        self.vm_steps.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn step_rows(
        &self,
        stmt: &mut Statement,
        sql: &str,
        on_row: &mut impl FnMut(Row<'_>) -> Result<ControlFlow<()>, StorageError>,
    ) -> Result<(), StorageError> {
        #[cfg(feature = "testkit")]
        let before = stmt.stmt_status(turso_core::StatementStatusCounter::VmStep);
        let stepped = self.step_rows_counted(stmt, sql, on_row);
        #[cfg(feature = "testkit")]
        self.vm_steps.fetch_add(
            stmt.stmt_status(turso_core::StatementStatusCounter::VmStep)
                .saturating_sub(before),
            std::sync::atomic::Ordering::Relaxed,
        );
        stepped
    }

    fn step_rows_counted(
        &self,
        stmt: &mut Statement,
        sql: &str,
        on_row: &mut impl FnMut(Row<'_>) -> Result<ControlFlow<()>, StorageError>,
    ) -> Result<(), StorageError> {
        loop {
            match stmt.step()? {
                StepResult::Done => return Ok(()),
                StepResult::IO | StepResult::Yield => self.io_step("run", sql)?,
                StepResult::Row => {
                    let Some(row) = stmt.row() else {
                        return Err(turso_core::LimboError::InternalError(
                            "step returned row without row data".to_owned(),
                        )
                        .into());
                    };
                    if on_row(Row::new(row))?.is_break() {
                        return Ok(());
                    }
                }
                StepResult::Interrupt | StepResult::Busy => {
                    return Err(turso_core::LimboError::Busy.into());
                }
            }
        }
    }

    fn io_step(&self, operation: &'static str, sql: &str) -> Result<(), StorageError> {
        self.io.step().map_err(|source| StorageError::IoStep {
            operation,
            sql: sql.to_owned(),
            source: Box::new(source),
        })
    }
}

pub(crate) fn text_value(value: impl Into<String>) -> Value {
    Value::Text(Text::new(value.into()))
}

#[cfg(test)]
mod tests {
    use std::ops::ControlFlow;

    use turso_core::{Numeric, Value};

    use super::{Checkpoint, Driver};
    use crate::sql;

    #[test]
    fn memory_path_uses_the_memory_backend() {
        let driver = Driver::open(":memory:storage-driver").expect("open memory store");
        driver
            .run_rows("SELECT 1", Vec::new(), |_| Ok(()))
            .expect("read memory store");
    }

    #[test]
    fn transaction_state_tracks_explicit_rollback() {
        let driver = Driver::open(":memory:storage-transaction-state").unwrap();
        assert!(!driver.transaction_active());
        driver
            .execute(sql::bootstrap::BEGIN_TRANSACTION, [])
            .unwrap();
        assert!(driver.transaction_active());
        driver.execute(sql::bootstrap::ROLLBACK, []).unwrap();
        assert!(!driver.transaction_active());
    }

    /// The store owns WAL maintenance, so the engine's auto-checkpoint never runs on a product
    /// store: past twice the engine's 1000-frame threshold nothing is backfilled into the database
    /// file and the WAL is never reset.
    #[test]
    fn a_product_store_never_auto_checkpoints() {
        let path = crate::testkit::Scratch::path("auto-checkpoint");
        let driver = Driver::open(path.to_str().expect("utf-8 temp path")).expect("open store");
        driver
            .execute("CREATE TABLE auto (id INTEGER PRIMARY KEY) STRICT", [])
            .expect("create table");
        let size = std::fs::metadata(&path).map_or(0, |meta| meta.len());
        let mut frames = driver.wal_frames().unwrap();
        for id in 1..=2_100 {
            driver
                .execute("INSERT INTO auto VALUES (?)", [Value::from_i64(id)])
                .expect("insert row");
            let next = driver.wal_frames().unwrap();
            assert!(next > frames, "the WAL was reset at commit {id}");
            frames = next;
        }
        assert!(frames > 2_000);
        assert_eq!(std::fs::metadata(&path).map_or(0, |meta| meta.len()), size);
        drop(driver);
        for suffix in ["", "-wal"] {
            std::fs::remove_file(format!("{}{suffix}", path.display())).ok();
        }
    }

    const SCAN: &str = "SELECT id FROM half_step ORDER BY id";
    const SEEDED: i64 = 512;

    /// A file-backed driver — the production IO and WAL shape, not `MemoryIO` — seeded with enough
    /// rows that a scan spans several pages, and with `SCAN` already resident in the statement
    /// cache so the half-step below abandons a *reused* prepared statement, not a fresh one.
    fn seeded_driver(name: &str) -> Driver {
        let path = crate::testkit::Scratch::path(name);
        let driver = Driver::open(path.to_str().expect("utf-8 temp path")).expect("open store");
        driver
            .execute("CREATE TABLE half_step (id INTEGER PRIMARY KEY) STRICT", [])
            .expect("create table");
        driver
            .execute(sql::bootstrap::BEGIN_TRANSACTION, [])
            .expect("open seed transaction");
        for id in 1..=SEEDED {
            driver
                .execute("INSERT INTO half_step VALUES (?)", [Value::from_i64(id)])
                .expect("seed row");
        }
        driver
            .execute(sql::bootstrap::COMMIT, [])
            .expect("commit seed rows");
        driver.run_rows(SCAN, [], |_| Ok(())).expect("warm cache");
        driver
    }

    fn seeded_ids() -> Vec<i64> {
        (1..=SEEDED).collect()
    }

    fn scan_ids(driver: &Driver) -> Vec<i64> {
        let mut ids = Vec::new();
        driver
            .run_rows(SCAN, [], |row| {
                let Value::Numeric(Numeric::Integer(id)) = row.value(0) else {
                    panic!("id column is an integer");
                };
                ids.push(*id);
                Ok(())
            })
            .expect("scan");
        ids
    }

    fn break_after_first_row(driver: &Driver) {
        let mut seen = 0;
        driver
            .run_rows_until(SCAN, [], |_| {
                seen += 1;
                Ok(ControlFlow::Break(()))
            })
            .expect("half-step the cached scan");
        assert_eq!(seen, 1, "the scan stops at the first row");
    }

    #[test]
    fn breaking_out_of_a_cached_read_inside_a_transaction_still_commits() {
        let driver = seeded_driver("storage-driver-break-commit");
        driver
            .execute(sql::bootstrap::BEGIN_TRANSACTION, [])
            .expect("open transaction");
        break_after_first_row(&driver);
        driver
            .execute(
                "INSERT INTO half_step VALUES (?)",
                [Value::from_i64(SEEDED + 1)],
            )
            .expect("write inside the transaction");
        driver
            .execute(sql::bootstrap::COMMIT, [])
            .expect("commit after a half-stepped cached read");
        assert_eq!(scan_ids(&driver), [seeded_ids(), vec![SEEDED + 1]].concat());
    }

    #[test]
    fn breaking_out_of_a_cached_read_after_a_write_still_commits() {
        let driver = seeded_driver("storage-driver-write-then-break");
        driver
            .execute(sql::bootstrap::BEGIN_TRANSACTION, [])
            .expect("open transaction");
        driver
            .execute(
                "INSERT INTO half_step VALUES (?)",
                [Value::from_i64(SEEDED + 1)],
            )
            .expect("write inside the transaction");
        break_after_first_row(&driver);
        driver
            .execute(sql::bootstrap::COMMIT, [])
            .expect("commit after a half-stepped cached read");
        assert_eq!(scan_ids(&driver), [seeded_ids(), vec![SEEDED + 1]].concat());
    }

    #[test]
    fn breaking_out_of_a_cached_read_inside_a_transaction_still_rolls_back() {
        let driver = seeded_driver("storage-driver-break-rollback");
        driver
            .execute(sql::bootstrap::BEGIN_TRANSACTION, [])
            .expect("open transaction");
        driver
            .execute(
                "INSERT INTO half_step VALUES (?)",
                [Value::from_i64(SEEDED + 1)],
            )
            .expect("write inside the transaction");
        break_after_first_row(&driver);
        driver
            .execute(sql::bootstrap::ROLLBACK, [])
            .expect("roll back after a half-stepped cached read");
        assert_eq!(scan_ids(&driver), seeded_ids());
    }

    #[test]
    fn a_cached_statement_half_stepped_in_a_transaction_replays_every_row_on_reuse() {
        let driver = seeded_driver("storage-driver-break-reuse");
        driver
            .execute(sql::bootstrap::BEGIN_TRANSACTION, [])
            .expect("open transaction");
        break_after_first_row(&driver);
        assert_eq!(scan_ids(&driver), seeded_ids());
        driver.execute(sql::bootstrap::COMMIT, []).expect("commit");
    }

    /// Memory storage whose WAL syncs fail while `fail` is set, reporting it on the completion.
    struct FailingSync {
        inner: std::sync::Arc<dyn turso_core::IO>,
        fail: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    struct FailingFile {
        inner: std::sync::Arc<dyn turso_core::File>,
        fail: std::sync::Arc<std::sync::atomic::AtomicBool>,
        wal: bool,
    }

    impl turso_core::Clock for FailingSync {
        fn current_time_monotonic(&self) -> turso_core::MonotonicInstant {
            self.inner.current_time_monotonic()
        }

        fn current_time_wall_clock(&self) -> turso_core::WallClockInstant {
            self.inner.current_time_wall_clock()
        }
    }

    impl turso_core::IO for FailingSync {
        fn open_file(
            &self,
            path: &str,
            flags: turso_core::OpenFlags,
            direct: bool,
        ) -> turso_core::Result<std::sync::Arc<dyn turso_core::File>> {
            Ok(std::sync::Arc::new(FailingFile {
                inner: self.inner.open_file(path, flags, direct)?,
                fail: self.fail.clone(),
                wal: path.ends_with("-wal"),
            }))
        }

        fn remove_file(&self, path: &str) -> turso_core::Result<()> {
            self.inner.remove_file(path)
        }

        fn file_id(&self, path: &str) -> turso_core::Result<turso_core::io::FileId> {
            self.inner.file_id(path)
        }

        fn step(&self) -> turso_core::Result<()> {
            self.inner.step()
        }
    }

    impl turso_core::File for FailingFile {
        fn lock_file(&self, exclusive: bool) -> turso_core::Result<()> {
            self.inner.lock_file(exclusive)
        }

        fn unlock_file(&self) -> turso_core::Result<()> {
            self.inner.unlock_file()
        }

        fn pread(
            &self,
            pos: u64,
            c: turso_core::Completion,
        ) -> turso_core::Result<turso_core::Completion> {
            self.inner.pread(pos, c)
        }

        fn pwrite(
            &self,
            pos: u64,
            buffer: std::sync::Arc<turso_core::Buffer>,
            c: turso_core::Completion,
        ) -> turso_core::Result<turso_core::Completion> {
            self.inner.pwrite(pos, buffer, c)
        }

        fn sync(
            &self,
            c: turso_core::Completion,
            kind: turso_core::io::FileSyncType,
        ) -> turso_core::Result<turso_core::Completion> {
            if self.wal && self.fail.load(std::sync::atomic::Ordering::SeqCst) {
                c.error(turso_core::CompletionError::IOError(
                    std::io::ErrorKind::Other,
                    "sync",
                ));
                return Ok(c);
            }
            self.inner.sync(c, kind)
        }

        fn size(&self) -> turso_core::Result<u64> {
            self.inner.size()
        }

        fn truncate(
            &self,
            len: u64,
            c: turso_core::Completion,
        ) -> turso_core::Result<turso_core::Completion> {
            self.inner.truncate(len, c)
        }
    }

    fn keys(driver: &Driver) -> i64 {
        driver
            .run_row("SELECT COUNT(*) FROM t", [], |row| row.int(0))
            .expect("count")
            .expect("row")
    }

    /// Only a failed durable sync ends the driver: a statement that fails for its own reason on a
    /// live connection answers its own error, and the next call runs.
    #[test]
    fn a_statement_failure_leaves_the_driver_live() {
        let driver = Driver::open(":memory:storage-statement-failure").expect("open");
        driver
            .execute("CREATE TABLE t (k INTEGER PRIMARY KEY)", [])
            .expect("schema");
        driver
            .execute("INSERT INTO t VALUES (1)", [])
            .expect("insert");
        let failed = driver.execute("INSERT INTO t VALUES (1)", []).unwrap_err();
        assert_ne!(failed.code(), "EMBEDDED_COMMIT_INDETERMINATE", "{failed}");
        assert!(!driver.ended());
        driver
            .execute("INSERT INTO t VALUES (2)", [])
            .expect("the next write runs");
    }

    /// Prepared statements survive a write of the generation they were prepared under and are
    /// dropped by a change of it, so a schema change never leaves stale plans resident.
    #[test]
    fn only_a_changed_generation_drops_prepared_statements() {
        let driver = Driver::open(":memory:storage-generation-cache").expect("open");
        driver
            .execute("CREATE TABLE t (k INTEGER PRIMARY KEY)", [])
            .expect("schema");
        keys(&driver);
        let cached = driver.stmts.lock().len();
        assert!(cached > 0);

        driver.generation_write(driver.generation());
        assert_eq!(
            driver.stmts.lock().len(),
            cached,
            "same generation keeps the cache"
        );

        driver.generation_write(driver.generation() + 1);
        assert_eq!(
            driver.stmts.lock().len(),
            0,
            "a new generation drops the cache"
        );
    }

    /// A failed durable sync — a FULL commit's or the WAL fence's — ends the driver: the call that
    /// issued it answers indeterminate, every later one answers ended, and a reopen of the
    /// same storage reads the acknowledged row with the doubtful one whole or absent.
    #[test]
    fn a_failed_durable_sync_ends_the_driver_until_a_reopen() {
        for full in [true, false] {
            let fail = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let io: std::sync::Arc<dyn turso_core::IO> = std::sync::Arc::new(FailingSync {
                inner: std::sync::Arc::new(turso_core::MemoryIO::new()),
                fail: fail.clone(),
            });
            let path = format!("sync-ends-{full}.db");
            {
                let driver = Driver::new(&path, io.clone()).expect("open");
                driver.conn.wal_auto_actions_disable();
                for pragma in sql::bootstrap::PRAGMAS {
                    driver.execute(pragma, []).expect("pragma");
                }
                if full {
                    driver
                        .execute("PRAGMA synchronous = FULL", [])
                        .expect("full");
                }
                driver
                    .execute("CREATE TABLE t (k INTEGER PRIMARY KEY)", [])
                    .expect("schema");
                driver
                    .execute("INSERT INTO t VALUES (1)", [])
                    .expect("insert");
                driver.wal_fence_write().expect("fence");
                fail.store(true, std::sync::atomic::Ordering::SeqCst);
                let failed = if full {
                    driver.execute("INSERT INTO t VALUES (2)", []).unwrap_err()
                } else {
                    driver
                        .execute("INSERT INTO t VALUES (2)", [])
                        .expect("insert");
                    driver.wal_fence_write().unwrap_err()
                };
                assert_eq!(failed.code(), "EMBEDDED_COMMIT_INDETERMINATE", "{failed}");
                fail.store(false, std::sync::atomic::Ordering::SeqCst);
                for later in [
                    driver.execute("INSERT INTO t VALUES (3)", []).unwrap_err(),
                    driver.run_rows("SELECT 1", [], |_| Ok(())).unwrap_err(),
                    driver.wal_fence_write().unwrap_err(),
                    driver.checkpoint(Checkpoint::Truncate).unwrap_err(),
                    driver.close(true).unwrap_err(),
                ] {
                    assert_eq!(later.code(), "EMBEDDED_STORE_ENDED", "{later}");
                }
            }
            let reopened = Driver::new(&path, io).expect("reopen");
            let held = keys(&reopened);
            assert!(held == 1 || held == 2, "{held}");
            reopened
                .execute("INSERT INTO t VALUES (3)", [])
                .expect("write after reopen");
        }
    }
}
