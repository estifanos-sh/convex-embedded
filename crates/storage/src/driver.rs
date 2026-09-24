use std::{
    num::NonZeroUsize,
    ops::ControlFlow,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc,
    },
    time::Duration,
};

use rustc_hash::FxHashMap;

use crate::error::StorageError;
use crate::guarded::Guarded;
#[cfg(target_arch = "wasm32")]
use crate::opfs::Opfs;
use crate::sql;
#[cfg(not(target_arch = "wasm32"))]
use turso_core::PlatformIO;
use turso_core::{
    Connection, Database, DatabaseOpts, MemoryIO, OpenFlags, Statement, StepResult, Value, IO,
};

use crate::row::Row;
use turso_core::types::Text;

pub(crate) struct Driver {
    io: Arc<dyn IO>,
    /// Keep the database alive for the connection lifetime.
    _keep_alive: Arc<Database>,
    conn: Arc<Connection>,
    generation: AtomicI64,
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
        let io: Arc<dyn IO> = if path.starts_with(":memory:") {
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
        };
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

    pub(crate) fn wal_write(&self) -> Result<(), StorageError> {
        let busy = self
            .run_row("PRAGMA wal_checkpoint(TRUNCATE)", Vec::new(), |row| {
                row.int(0)
            })?
            .ok_or_else(|| {
                StorageError::Unsatisfiable("WAL checkpoint returned no status".into())
            })?;
        if busy != 0 {
            return Err(turso_core::LimboError::Busy.into());
        }
        Ok(())
    }

    pub(crate) fn wal_fence_write(&self) -> Result<(), StorageError> {
        if self.transaction_active() {
            return Err(StorageError::Unsatisfiable(
                "WAL durability fence requires no active transaction".into(),
            ));
        }
        self.conn.wal_sync()?;
        Ok(())
    }

    /// Frames appended to the WAL since its last reset. An in-memory read of the shared WAL header.
    pub(crate) fn wal_frames(&self) -> Result<u64, StorageError> {
        Ok(self.conn.wal_state()?.max_frame)
    }

    pub(crate) fn transaction_active(&self) -> bool {
        !self.conn.get_auto_commit()
    }

    pub(crate) fn execute<I>(&self, sql: &str, params: I) -> Result<(), StorageError>
    where
        I: IntoIterator<Item = Value>,
    {
        self.run_rows(sql, params, |_| Ok(()))
    }

    /// Run a statement, streaming each result row through `on_row` as it is stepped. Rows are
    /// register pointers invalidated by the next step, so `on_row` must decode, not retain.
    /// The statement is always reset before going back to the cache, even on error, so it never
    /// holds locks or registers between runs.
    pub(crate) fn run_rows<I>(
        &self,
        sql: &str,
        params: I,
        mut on_row: impl FnMut(Row<'_>) -> Result<(), StorageError>,
    ) -> Result<(), StorageError>
    where
        I: IntoIterator<Item = Value>,
    {
        self.run_rows_until(sql, params, |row| {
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
        sql: &str,
        params: I,
        mut on_row: impl FnMut(Row<'_>) -> Result<ControlFlow<()>, StorageError>,
    ) -> Result<(), StorageError>
    where
        I: IntoIterator<Item = Value>,
    {
        let sql = sql::bootstrap::generation_sql(sql, self.generation());
        let sql = sql.as_ref();
        let mut stmt = self.take_stmt(sql)?;
        Self::bind(&mut stmt, params)?;
        let result = self.step_rows(&mut stmt, sql, &mut on_row);
        stmt.reset_best_effort();
        if result.is_ok() {
            self.put_stmt(sql, stmt);
        }
        result
    }

    /// Run a statement expected to yield at most one row and decode it.
    pub(crate) fn run_row<T, I>(
        &self,
        sql: &str,
        params: I,
        decode: impl FnOnce(Row<'_>) -> Result<T, StorageError>,
    ) -> Result<Option<T>, StorageError>
    where
        I: IntoIterator<Item = Value>,
    {
        let mut decode = Some(decode);
        let mut out = None;
        self.run_rows_until(sql, params, |row| {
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

    use super::Driver;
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

    const SCAN: &str = "SELECT id FROM half_step ORDER BY id";
    const SEEDED: i64 = 512;

    /// A file-backed driver — the production IO and WAL shape, not `MemoryIO` — seeded with enough
    /// rows that a scan spans several pages, and with `SCAN` already resident in the statement
    /// cache so the half-step below abandons a *reused* prepared statement, not a fresh one.
    fn seeded_driver(name: &str) -> Driver {
        let path = std::env::temp_dir().join(format!("{}-{name}", std::process::id()));
        for suffix in ["", "-wal", "-shm"] {
            std::fs::remove_file(path.with_file_name(format!(
                "{}{suffix}",
                path.file_name().expect("file name").to_string_lossy()
            )))
            .ok();
        }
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
}
