use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use turso_core::io::{FileId, FileSyncType};
use turso_core::{
    Buffer, CheckpointMode, Clock, Completion, CompletionError, Database, DatabaseOpts, File,
    MemoryIO, MonotonicInstant, OpenFlags, Result, WallClockInstant, IO,
};

#[derive(Default)]
struct ShutdownIo {
    inner: MemoryIO,
    fail_db_write: Arc<AtomicBool>,
    sync: Arc<Mutex<SyncState>>,
}

#[test]
fn blocking_checkpoint_preserves_first_error_and_cleans_up_after_failed_drain() {
    let io = Arc::new(ShutdownIo::default());
    let path = format!("checkpoint-{}.db", uuid::Uuid::new_v4());
    let db = Database::open_file_with_flags(
        io.clone(),
        &path,
        OpenFlags::Create,
        DatabaseOpts::new(),
        None,
    )
    .unwrap();
    let connection = db.connect().unwrap();
    connection.wal_auto_actions_disable();
    connection
        .execute("CREATE TABLE entries(value INTEGER)")
        .unwrap();
    {
        let mut sync = io.sync.lock().unwrap();
        sync.defer = true;
        sync.step_failures = 2;
    }
    let mode = CheckpointMode::Truncate {
        upper_bound_inclusive: None,
    };

    let error = connection.checkpoint(mode).unwrap_err();
    assert!(io.sync.lock().unwrap().pending.is_some());
    io.step().unwrap();
    io.sync.lock().unwrap().defer = false;
    let settled = connection.checkpoint(mode).unwrap_err();
    let retry = connection.checkpoint(mode);

    assert!(
        error.to_string().contains("shutdown sync first"),
        "original wait error replaced: {error}; checkpoint retry: {retry:?}"
    );
    assert!(
        settled.to_string().contains("shutdown sync first"),
        "settled checkpoint error changed: {settled}"
    );
    assert!(
        retry.is_ok(),
        "completed failed I/O must not poison the next checkpoint: {retry:?}"
    );
}

#[test]
fn blocking_checkpoint_failed_drain_retains_database_until_completion() {
    let io = Arc::new(ShutdownIo::default());
    let path = format!("checkpoint-{}.db", uuid::Uuid::new_v4());
    let db = Database::open_file_with_flags(
        io.clone(),
        &path,
        OpenFlags::Create,
        DatabaseOpts::new(),
        None,
    )
    .unwrap();
    let connection = db.connect().unwrap();
    connection.wal_auto_actions_disable();
    connection
        .execute("CREATE TABLE entries(value INTEGER)")
        .unwrap();
    let weak = Arc::downgrade(&db);
    {
        let mut sync = io.sync.lock().unwrap();
        sync.defer = true;
        sync.step_failures = 2;
    }

    let result = connection.checkpoint(CheckpointMode::Truncate {
        upper_bound_inclusive: None,
    });
    assert!(result.is_err());
    drop(connection);
    drop(db);

    assert!(io.sync.lock().unwrap().pending.is_some());
    assert!(
        weak.upgrade().is_some(),
        "pending checkpoint I/O must retain the database lease"
    );
    io.step().unwrap();
    assert!(
        weak.upgrade().is_none(),
        "completed checkpoint I/O must release the database lease"
    );
}

#[derive(Default)]
struct SyncState {
    defer: bool,
    step_failures: usize,
    pending: Option<(Arc<dyn File>, Completion, FileSyncType)>,
}

impl Clock for ShutdownIo {
    fn current_time_monotonic(&self) -> MonotonicInstant {
        self.inner.current_time_monotonic()
    }

    fn current_time_wall_clock(&self) -> WallClockInstant {
        self.inner.current_time_wall_clock()
    }
}

impl IO for ShutdownIo {
    fn open_file(&self, path: &str, flags: OpenFlags, direct: bool) -> Result<Arc<dyn File>> {
        Ok(Arc::new(ShutdownFile {
            inner: self.inner.open_file(path, flags, direct)?,
            database: !path.ends_with("-wal"),
            fail_db_write: self.fail_db_write.clone(),
            sync: self.sync.clone(),
        }))
    }

    fn remove_file(&self, path: &str) -> Result<()> {
        self.inner.remove_file(path)
    }

    fn file_id(&self, path: &str) -> Result<FileId> {
        self.inner.file_id(path)
    }

    fn step(&self) -> Result<()> {
        let mut sync = self.sync.lock().unwrap();
        if sync.step_failures > 0 {
            let message = if sync.step_failures == 2 {
                "shutdown sync first"
            } else {
                "shutdown sync last"
            };
            sync.step_failures -= 1;
            return Err(CompletionError::IOError(std::io::ErrorKind::Other, message).into());
        }
        if let Some((file, completion, kind)) = sync.pending.take() {
            drop(sync);
            let completion = file.sync(completion, kind)?;
            assert!(completion.succeeded());
        }
        self.inner.step()
    }
}

struct ShutdownFile {
    inner: Arc<dyn File>,
    database: bool,
    fail_db_write: Arc<AtomicBool>,
    sync: Arc<Mutex<SyncState>>,
}

impl File for ShutdownFile {
    fn lock_file(&self, exclusive: bool) -> Result<()> {
        self.inner.lock_file(exclusive)
    }

    fn unlock_file(&self) -> Result<()> {
        self.inner.unlock_file()
    }

    fn pread(&self, pos: u64, completion: Completion) -> Result<Completion> {
        self.inner.pread(pos, completion)
    }

    fn pwrite(&self, pos: u64, buffer: Arc<Buffer>, completion: Completion) -> Result<Completion> {
        if self.database && self.fail_db_write.swap(false, Ordering::SeqCst) {
            return Err(CompletionError::IOError(
                std::io::ErrorKind::Other,
                "shutdown checkpoint write",
            )
            .into());
        }
        self.inner.pwrite(pos, buffer, completion)
    }

    fn sync(&self, completion: Completion, kind: FileSyncType) -> Result<Completion> {
        let mut sync = self.sync.lock().unwrap();
        if !self.database && sync.defer {
            assert!(sync.pending.is_none());
            sync.pending = Some((self.inner.clone(), completion.clone(), kind));
            return Ok(completion);
        }
        drop(sync);
        self.inner.sync(completion, kind)
    }

    fn size(&self) -> Result<u64> {
        self.inner.size()
    }

    fn truncate(&self, len: u64, completion: Completion) -> Result<Completion> {
        self.inner.truncate(len, completion)
    }
}

#[test]
fn failed_shutdown_presync_retains_database_until_completion() {
    let io = Arc::new(ShutdownIo::default());
    let path = format!("shutdown-{}.db", uuid::Uuid::new_v4());
    let db = Database::open_file_with_flags(
        io.clone(),
        &path,
        OpenFlags::Create,
        DatabaseOpts::new(),
        None,
    )
    .unwrap();
    let connection = db.connect().unwrap();
    connection
        .execute("CREATE TABLE entries(value INTEGER)")
        .unwrap();
    let weak = Arc::downgrade(&db);
    {
        let mut sync = io.sync.lock().unwrap();
        sync.defer = true;
        sync.step_failures = 2;
    }

    let error = connection.close().unwrap_err();
    assert!(error.to_string().contains("shutdown sync first"));
    drop(connection);
    drop(db);

    assert!(io.sync.lock().unwrap().pending.is_some());
    assert!(
        weak.upgrade().is_some(),
        "pending shutdown sync must retain database ownership"
    );
    io.sync.lock().unwrap().step_failures = 0;
    io.step().unwrap();
    assert!(
        weak.upgrade().is_none(),
        "completed shutdown sync must release database ownership"
    );
}

#[test]
fn close_returns_shutdown_checkpoint_write_error() {
    let io = Arc::new(ShutdownIo::default());
    let path = format!("shutdown-{}.db", uuid::Uuid::new_v4());
    let db = Database::open_file_with_flags(
        io.clone(),
        &path,
        OpenFlags::Create,
        DatabaseOpts::new(),
        None,
    )
    .unwrap();
    let connection = db.connect().unwrap();
    connection
        .execute("CREATE TABLE entries(value INTEGER)")
        .unwrap();
    connection
        .execute("INSERT INTO entries VALUES (1)")
        .unwrap();
    io.fail_db_write.store(true, Ordering::SeqCst);

    let result = connection.close();

    assert!(
        !io.fail_db_write.load(Ordering::SeqCst),
        "checkpoint did not reach the injected write failure"
    );
    let error = result.expect_err("close must report checkpoint failure");
    assert!(
        error.to_string().contains("shutdown checkpoint write"),
        "unexpected error: {error}"
    );
}
