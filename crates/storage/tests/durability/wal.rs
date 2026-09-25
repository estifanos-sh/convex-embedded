use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use turso_core::io::{CompletionGroup, FileId, FileSyncType};
use turso_core::{
    Buffer, CheckpointHookPhase, CheckpointMode, Clock, Completion, CompletionError, Connection,
    Database, DatabaseOpts, File, IOResult, MemoryIO, MonotonicInstant, OpenFlags, Result,
    Statement, StepResult, SyncMode, WallClockInstant, IO,
};

const TRUNCATE: CheckpointMode = CheckpointMode::Truncate {
    upper_bound_inclusive: None,
};
const PARTIAL: CheckpointMode = CheckpointMode::Passive {
    upper_bound_inclusive: Some(1),
};

#[derive(Clone)]
struct Image {
    db: Vec<u8>,
    wal: Vec<u8>,
}

impl Image {
    fn values(&self) -> [i64; 2] {
        let io = Arc::new(MemoryIO::new());
        let path = format!("recovered-{}.db", uuid::Uuid::new_v4());
        let wal = format!("{path}-wal");
        for (path, bytes) in [(path.as_str(), &self.db), (wal.as_str(), &self.wal)] {
            let file = io.open_file(path, OpenFlags::Create, false).unwrap();
            let completion = file
                .pwrite(
                    0,
                    Arc::new(Buffer::new(bytes.clone())),
                    Completion::new_write(|_| {}),
                )
                .unwrap();
            io.wait_for_completion(completion).unwrap();
        }
        let db =
            Database::open_file_with_flags(io, &path, OpenFlags::Create, DatabaseOpts::new(), None)
                .unwrap();
        values(&db.connect().unwrap())
    }
}

struct PendingSync {
    file: Arc<dyn File>,
    path: String,
    completion: Completion,
    kind: FileSyncType,
    image: Vec<u8>,
}

struct PendingWrite {
    file: Arc<dyn File>,
    path: String,
    pos: u64,
    buffer: Arc<Buffer>,
    completion: Completion,
}

#[derive(Default, PartialEq, Eq)]
enum SyncFault {
    #[default]
    None,
    Submission,
    Completion,
    Step,
}

#[derive(Default)]
struct Record {
    path: String,
    live: BTreeMap<String, Vec<u8>>,
    synced: BTreeMap<String, Vec<u8>>,
    capture: bool,
    cuts: Vec<Image>,
    defer_wal: bool,
    defer_db: bool,
    fault: SyncFault,
    step_failures: usize,
    pending: Option<PendingSync>,
    pending_writes: Option<VecDeque<PendingWrite>>,
    queued_write_path: Option<String>,
    write_fault: Option<usize>,
    write_submissions: usize,
    wal_syncs: usize,
    db_writes: usize,
}

impl Record {
    fn write(&mut self, path: &str, pos: u64, buffer: &Buffer) {
        let bytes = self.live.entry(path.into()).or_default();
        let start = usize::try_from(pos).unwrap();
        let end = start + buffer.len();
        bytes.resize(bytes.len().max(end), 0);
        bytes[start..end].copy_from_slice(buffer.as_slice());
        if self.capture && path == self.path {
            self.db_writes += 1;
            self.cuts.push(self.image());
        }
    }

    fn durable(&self) -> Image {
        Image {
            db: self.synced.get(&self.path).cloned().unwrap_or_default(),
            wal: self
                .synced
                .get(&format!("{}-wal", self.path))
                .cloned()
                .unwrap_or_default(),
        }
    }

    fn image(&self) -> Image {
        Image {
            db: self.live.get(&self.path).cloned().unwrap_or_default(),
            wal: self
                .synced
                .get(&format!("{}-wal", self.path))
                .cloned()
                .unwrap_or_default(),
        }
    }
}

#[derive(Default)]
struct CrashIo {
    inner: MemoryIO,
    record: Arc<Mutex<Record>>,
    read_fault: Arc<AtomicBool>,
}

impl Clock for CrashIo {
    fn current_time_monotonic(&self) -> MonotonicInstant {
        self.inner.current_time_monotonic()
    }

    fn current_time_wall_clock(&self) -> WallClockInstant {
        self.inner.current_time_wall_clock()
    }
}

impl IO for CrashIo {
    fn open_file(&self, path: &str, flags: OpenFlags, direct: bool) -> Result<Arc<dyn File>> {
        Ok(Arc::new(CrashFile {
            inner: self.inner.open_file(path, flags, direct)?,
            path: path.into(),
            record: self.record.clone(),
            read_fault: self.read_fault.clone(),
        }))
    }

    fn remove_file(&self, path: &str) -> Result<()> {
        self.inner.remove_file(path)
    }

    fn file_id(&self, path: &str) -> Result<FileId> {
        self.inner.file_id(path)
    }

    fn step(&self) -> Result<()> {
        let mut record = self.record.lock().unwrap();
        if record.step_failures > 0 {
            let message = if record.step_failures == 1 {
                "IO driver last"
            } else {
                "IO driver first"
            };
            record.step_failures -= 1;
            return Err(CompletionError::IOError(std::io::ErrorKind::Other, message).into());
        }
        if record.fault == SyncFault::Step {
            record.fault = SyncFault::None;
            return Err(CompletionError::IOError(std::io::ErrorKind::Other, "IO step").into());
        }
        if let Some(pending) = record.pending_writes.as_mut().and_then(VecDeque::pop_front) {
            record.write(&pending.path, pending.pos, &pending.buffer);
            drop(record);
            let completion =
                pending
                    .file
                    .pwrite(pending.pos, pending.buffer, pending.completion)?;
            assert!(completion.succeeded());
            return Ok(());
        }
        if let Some(pending) = record.pending.take() {
            if record.fault == SyncFault::Completion {
                record.fault = SyncFault::None;
                drop(record);
                pending.completion.error(CompletionError::IOError(
                    std::io::ErrorKind::Other,
                    "checkpoint WAL sync",
                ));
            } else {
                record.synced.insert(pending.path, pending.image);
                drop(record);
                let completion = pending.file.sync(pending.completion, pending.kind)?;
                assert!(completion.succeeded());
            }
        }
        Ok(())
    }
}

struct CrashFile {
    inner: Arc<dyn File>,
    path: String,
    record: Arc<Mutex<Record>>,
    read_fault: Arc<AtomicBool>,
}

impl File for CrashFile {
    fn lock_file(&self, exclusive: bool) -> Result<()> {
        self.inner.lock_file(exclusive)
    }

    fn unlock_file(&self) -> Result<()> {
        self.inner.unlock_file()
    }

    fn pread(&self, pos: u64, completion: Completion) -> Result<Completion> {
        if self.read_fault.swap(false, Ordering::SeqCst) {
            completion.error(CompletionError::IOError(std::io::ErrorKind::Other, "read"));
            return Ok(completion);
        }
        self.inner.pread(pos, completion)
    }

    fn pwrite(&self, pos: u64, buffer: Arc<Buffer>, completion: Completion) -> Result<Completion> {
        let mut record = self.record.lock().unwrap();
        if self.path == record.path
            || record.queued_write_path.as_deref() == Some(self.path.as_str())
        {
            let submission = record.write_submissions;
            record.write_submissions += 1;
            if record.write_fault == Some(submission) {
                record.write_fault = None;
                return Err(
                    CompletionError::IOError(std::io::ErrorKind::Other, "write submit").into(),
                );
            }
            if let Some(writes) = record.pending_writes.as_mut() {
                writes.push_back(PendingWrite {
                    file: self.inner.clone(),
                    path: self.path.clone(),
                    pos,
                    buffer,
                    completion: completion.clone(),
                });
                return Ok(completion);
            }
        }
        record.write(&self.path, pos, &buffer);
        drop(record);
        self.inner.pwrite(pos, buffer, completion)
    }

    fn sync(&self, completion: Completion, kind: FileSyncType) -> Result<Completion> {
        let mut record = self.record.lock().unwrap();
        let image = record.live.get(&self.path).cloned().unwrap_or_default();
        if self.path.ends_with("-wal") {
            record.wal_syncs += 1;
            if record.fault == SyncFault::Submission {
                record.fault = SyncFault::None;
                return Err(
                    CompletionError::IOError(std::io::ErrorKind::Other, "sync submit").into(),
                );
            }
        }
        if (self.path.ends_with("-wal") && record.defer_wal)
            || (self.path == record.path && record.defer_db)
        {
            assert!(record.pending.is_none(), "sync submitted twice");
            record.pending = Some(PendingSync {
                file: self.inner.clone(),
                path: self.path.clone(),
                completion: completion.clone(),
                kind,
                image,
            });
            return Ok(completion);
        }
        record.synced.insert(self.path.clone(), image);
        drop(record);
        self.inner.sync(completion, kind)
    }

    fn size(&self) -> Result<u64> {
        self.inner.size()
    }

    fn truncate(&self, len: u64, completion: Completion) -> Result<Completion> {
        self.record
            .lock()
            .unwrap()
            .live
            .entry(self.path.clone())
            .or_default()
            .resize(usize::try_from(len).unwrap(), 0);
        self.inner.truncate(len, completion)
    }
}

struct Fixture {
    io: Arc<CrashIo>,
    db: Arc<Database>,
    connection: Arc<Connection>,
}

#[derive(Default)]
struct HandoffState {
    owner: Option<thread::ThreadId>,
    paused: bool,
    contender_entered: bool,
    release: bool,
}

struct HandoffGate {
    io: Arc<CrashIo>,
    state: Mutex<HandoffState>,
    wake: Condvar,
}

impl HandoffGate {
    fn new(io: Arc<CrashIo>) -> Self {
        Self {
            io,
            state: Mutex::new(HandoffState::default()),
            wake: Condvar::new(),
        }
    }

    fn hit(&self, phase: CheckpointHookPhase) {
        let mut state = self.state.lock().unwrap();
        match phase {
            CheckpointHookPhase::Entry
                if state.owner.is_some_and(|id| id != thread::current().id()) =>
            {
                state.contender_entered = true;
                self.wake.notify_all();
            }
            CheckpointHookPhase::Handoff
                if state.owner.is_none()
                    && self
                        .io
                        .record
                        .lock()
                        .unwrap()
                        .pending_writes
                        .as_ref()
                        .is_some_and(|writes| writes.len() == 2) =>
            {
                state.owner = Some(thread::current().id());
                state.paused = true;
                self.wake.notify_all();
                while !state.release {
                    state = self.wake.wait(state).unwrap();
                }
            }
            _ => {}
        }
    }

    fn wait(&self, ready: impl Fn(&HandoffState) -> bool) {
        let (state, _) = self
            .wake
            .wait_timeout_while(
                self.state.lock().unwrap(),
                Duration::from_secs(5),
                |state| !ready(state),
            )
            .unwrap();
        assert!(ready(&state), "checkpoint handoff barrier was not reached");
    }

    fn release(&self) {
        self.state.lock().unwrap().release = true;
        self.wake.notify_all();
    }
}

impl Fixture {
    fn new(sync: &str) -> Self {
        let io = Arc::new(CrashIo::default());
        let path = format!("checkpoint-{}.db", uuid::Uuid::new_v4());
        io.record.lock().unwrap().path.clone_from(&path);
        let db = Database::open_file_with_flags(
            io.clone(),
            &path,
            OpenFlags::Create,
            DatabaseOpts::new().with_attach(true).with_vacuum(true),
            None,
        )
        .unwrap();
        let connection = db.connect().unwrap();
        connection.wal_auto_actions_disable();
        for sql in [
            "PRAGMA journal_mode=WAL",
            "CREATE TABLE a(value INTEGER)",
            "CREATE TABLE b(value INTEGER)",
            "INSERT INTO a VALUES (0)",
            "INSERT INTO b VALUES (0)",
        ] {
            connection.execute(sql).unwrap();
        }
        connection.checkpoint(TRUNCATE).unwrap();
        connection
            .execute(format!("PRAGMA synchronous={sync}"))
            .unwrap();
        for sql in [
            "BEGIN",
            "UPDATE a SET value=1",
            "UPDATE b SET value=1",
            "COMMIT",
        ] {
            connection.execute(sql).unwrap();
        }
        assert_eq!(connection.wal_state().unwrap().max_frame, 2);
        let mut record = io.record.lock().unwrap();
        record.capture = true;
        record.wal_syncs = 0;
        drop(record);
        Self { io, db, connection }
    }

    fn pending_checkpoint(&self, wal: bool, sql: &str) -> Statement {
        let mut record = self.io.record.lock().unwrap();
        record.defer_wal = wal;
        record.defer_db = !wal;
        drop(record);
        let mut statement = self.connection.query(sql).unwrap().unwrap();
        for _ in 0..100 {
            assert!(matches!(statement.step().unwrap(), StepResult::IO));
            if self.io.record.lock().unwrap().pending.is_some() {
                return statement;
            }
            self.io.step().unwrap();
        }
        panic!("checkpoint never reached its sync");
    }

    fn pending_raw_checkpoint(&self) -> turso_core::types::IOCompletions {
        self.io.record.lock().unwrap().pending_writes = Some(VecDeque::new());
        let pager = self.connection.get_pager();
        loop {
            match pager.checkpoint(TRUNCATE, SyncMode::Full, true).unwrap() {
                IOResult::Done(_) => panic!("checkpoint completed before queued database writes"),
                IOResult::IO(completions) => {
                    if self
                        .io
                        .record
                        .lock()
                        .unwrap()
                        .pending_writes
                        .as_ref()
                        .unwrap()
                        .len()
                        == 2
                    {
                        return completions;
                    }
                    self.io.step().unwrap();
                }
            }
        }
    }

    fn pending_auto_checkpoint(&self, sync: bool) -> (Arc<Connection>, Statement) {
        for index in 0..1001 {
            self.connection
                .execute(format!("UPDATE a SET value={}", index % 2))
                .unwrap();
        }
        assert_eq!(self.connection.wal_state().unwrap().max_frame, 1003);
        let writer = self.db.connect().unwrap();
        writer.execute("PRAGMA synchronous=FULL").unwrap();
        {
            let mut record = self.io.record.lock().unwrap();
            record.pending_writes = (!sync).then(VecDeque::new);
            record.defer_db = sync;
        }
        let mut statement = writer.query("UPDATE a SET value=2").unwrap().unwrap();
        for _ in 0..100 {
            assert!(matches!(statement.step().unwrap(), StepResult::IO));
            let ready = {
                let record = self.io.record.lock().unwrap();
                if sync {
                    record.pending.is_some()
                } else {
                    record.pending_writes.as_ref().unwrap().len() == 2
                }
            };
            if ready {
                assert!(writer.get_pager().is_checkpointing());
                assert_eq!(self.io.record.lock().unwrap().durable().values(), [2, 1]);
                return (writer, statement);
            }
            self.io.step().unwrap();
        }
        panic!("auto-checkpoint never reached physical IO");
    }
}

fn values(connection: &Arc<Connection>) -> [i64; 2] {
    let mut statement = connection
        .query("SELECT (SELECT value FROM a), (SELECT value FROM b)")
        .unwrap()
        .unwrap();
    assert!(matches!(statement.step().unwrap(), StepResult::Row));
    let row = statement.row().unwrap();
    [
        row.get_value(0).as_int().unwrap(),
        row.get_value(1).as_int().unwrap(),
    ]
}

#[test]
fn first_full_commit_on_a_fresh_connection_is_durable() {
    let fixture = Fixture::new("NORMAL");
    fixture.connection.checkpoint(TRUNCATE).unwrap();
    let writer = fixture.db.connect().unwrap();
    writer.wal_auto_actions_disable();
    writer.execute("PRAGMA synchronous=FULL").unwrap();
    fixture.io.record.lock().unwrap().wal_syncs = 0;
    writer.execute("UPDATE a SET value=3").unwrap();
    let record = fixture.io.record.lock().unwrap();
    assert_eq!(values(&writer), [3, 1]);
    assert_eq!(record.durable().values(), [3, 1]);
    assert_eq!(record.wal_syncs, 2);
}

#[test]
fn first_full_commit_after_crash_recovery_is_durable() {
    let fixture = Fixture::new("NORMAL");
    fixture.connection.wal_sync().unwrap();
    let image = fixture.io.record.lock().unwrap().durable();
    assert!(!image.wal.is_empty());
    assert_eq!(image.values(), [1, 1]);

    let io = Arc::new(CrashIo::default());
    let path = format!("recovered-{}.db", uuid::Uuid::new_v4());
    io.record.lock().unwrap().path.clone_from(&path);
    for (file, bytes) in [(path.clone(), image.db), (format!("{path}-wal"), image.wal)] {
        let file = io.open_file(&file, OpenFlags::Create, false).unwrap();
        let written = file
            .pwrite(
                0,
                Arc::new(Buffer::new(bytes)),
                Completion::new_write(|_| {}),
            )
            .unwrap();
        io.wait_for_completion(written).unwrap();
        let synced = file
            .sync(Completion::new_sync(|_| {}), FileSyncType::Fsync)
            .unwrap();
        io.wait_for_completion(synced).unwrap();
    }
    let db = Database::open_file_with_flags(
        io.clone(),
        &path,
        OpenFlags::Create,
        DatabaseOpts::new(),
        None,
    )
    .unwrap();
    let writer = db.connect().unwrap();
    writer.wal_auto_actions_disable();
    writer.execute("PRAGMA synchronous=FULL").unwrap();
    assert_eq!(values(&writer), [1, 1]);
    io.record.lock().unwrap().wal_syncs = 0;
    writer.execute("UPDATE a SET value=3").unwrap();
    let record = io.record.lock().unwrap();
    assert!(record.wal_syncs > 0);
    assert_eq!(record.durable().values(), [3, 1]);
}

#[test]
fn multi_batch_wal_submission_failure_drains_before_rollback_and_frame_reuse() {
    for teardown in 0..4 {
        let fixture = Fixture::new("FULL");
        fixture.io.record.lock().unwrap().capture = false;
        fixture
            .connection
            .execute("PRAGMA cache_size=10000")
            .unwrap();
        fixture
            .connection
            .execute("CREATE TABLE large(value BLOB)")
            .unwrap();
        fixture.connection.execute("BEGIN").unwrap();
        for _ in 0..1100 {
            fixture
                .connection
                .execute("INSERT INTO large VALUES (zeroblob(4000))")
                .unwrap();
        }
        fixture.connection.execute("COMMIT").unwrap();
        fixture.connection.checkpoint(TRUNCATE).unwrap();
        fixture.connection.execute("UPDATE a SET value=1").unwrap();
        fixture.connection.execute("BEGIN").unwrap();
        fixture
            .connection
            .execute("UPDATE large SET value=randomblob(4000)")
            .unwrap();
        fixture.connection.execute("UPDATE a SET value=3").unwrap();
        {
            let mut record = fixture.io.record.lock().unwrap();
            record.queued_write_path = Some(format!("{}-wal", record.path));
            record.pending_writes = Some(VecDeque::new());
            record.write_fault = Some(record.write_submissions + 1024);
        }
        let mut commit = fixture.connection.query("COMMIT").unwrap().unwrap();
        assert!(matches!(commit.step().unwrap(), StepResult::IO));
        {
            let record = fixture.io.record.lock().unwrap();
            assert_eq!(record.pending_writes.as_ref().unwrap().len(), 1024);
            assert!(record.write_fault.is_none());
        }
        match teardown {
            0 => {
                while !fixture
                    .io
                    .record
                    .lock()
                    .unwrap()
                    .pending_writes
                    .as_ref()
                    .unwrap()
                    .is_empty()
                {
                    fixture.io.step().unwrap();
                }
                let error = commit.step().unwrap_err();
                assert!(matches!(
                    error,
                    turso_core::LimboError::CompletionError(CompletionError::IOError(
                        std::io::ErrorKind::Other,
                        "write submit"
                    ))
                ));
                drop(commit);
            }
            1 => {
                commit.reset().unwrap();
            }
            2 => {
                drop(commit);
            }
            3 => {
                commit.interrupt();
                assert!(matches!(commit.step().unwrap(), StepResult::Interrupt));
                drop(commit);
            }
            _ => unreachable!(),
        }
        {
            let mut record = fixture.io.record.lock().unwrap();
            assert!(record.pending_writes.as_ref().unwrap().is_empty());
            record.pending_writes = None;
            record.queued_write_path = None;
        }
        let retry = fixture.db.connect().unwrap();
        retry.wal_auto_actions_disable();
        retry.execute("PRAGMA synchronous=FULL").unwrap();
        retry.execute("UPDATE a SET value=4").unwrap();
        for _ in 0..3 {
            fixture.io.step().unwrap();
        }
        assert_eq!(fixture.io.record.lock().unwrap().durable().values(), [4, 1]);
    }
}

#[test]
fn full_commit_waits_for_wal_sync_before_acknowledging() {
    let fixture = Fixture::new("NORMAL");
    fixture.connection.checkpoint(TRUNCATE).unwrap();
    fixture.connection.execute("UPDATE a SET value=1").unwrap();
    let writer = fixture.db.connect().unwrap();
    writer.wal_auto_actions_disable();
    writer.execute("PRAGMA synchronous=FULL").unwrap();
    writer.execute("BEGIN").unwrap();
    writer.execute("UPDATE a SET value=3").unwrap();
    {
        let mut record = fixture.io.record.lock().unwrap();
        record.defer_wal = true;
        record.wal_syncs = 0;
    }
    let mut commit = writer.query("COMMIT").unwrap().unwrap();
    for _ in 0..3 {
        assert!(matches!(commit.step().unwrap(), StepResult::IO));
        let record = fixture.io.record.lock().unwrap();
        assert_eq!(record.wal_syncs, 1);
        assert_eq!(record.durable().values(), [1, 1]);
    }
    fixture.io.step().unwrap();
    assert!(matches!(commit.step().unwrap(), StepResult::Done));
    assert_eq!(fixture.io.record.lock().unwrap().durable().values(), [3, 1]);
}

/// The store's configuration keeps `data_sync_retry` off: a failed FULL commit sync is never
/// acknowledged and ends the connection, since the pages it covered may already be gone from the
/// OS cache. Every later statement on it fails rather than hanging or trapping, and a reopen of
/// either crash image holds the acknowledged state with the failed commit whole or absent.
#[test]
fn full_commit_sync_failures_end_the_connection_and_reopen_to_the_acknowledged_state() {
    for deferred in [false, true] {
        let fixture = Fixture::new("NORMAL");
        fixture.connection.checkpoint(TRUNCATE).unwrap();
        fixture.connection.execute("UPDATE a SET value=1").unwrap();
        let writer = fixture.db.connect().unwrap();
        writer.wal_auto_actions_disable();
        writer.execute("PRAGMA synchronous=FULL").unwrap();
        writer.execute("BEGIN").unwrap();
        writer.execute("UPDATE a SET value=3").unwrap();
        {
            let mut record = fixture.io.record.lock().unwrap();
            record.defer_wal = deferred;
            record.fault = if deferred {
                SyncFault::Completion
            } else {
                SyncFault::Submission
            };
            record.wal_syncs = 0;
        }
        let failed = writer.execute("COMMIT").unwrap_err();
        assert!(
            matches!(failed, turso_core::LimboError::SyncFailed),
            "{failed:?}"
        );
        assert!(writer.is_closed());
        assert!(writer.execute("UPDATE a SET value=4").is_err());
        assert!(writer.query("SELECT value FROM a").is_err());
        let record = fixture.io.record.lock().unwrap();
        assert_eq!(record.wal_syncs, 1);
        assert_eq!(record.durable().values(), [1, 1]);
        assert!(matches!(record.image().values(), [1 | 3, 1]));
    }
}

#[test]
fn normal_commit_remains_unsynced_until_checkpoint() {
    let fixture = Fixture::new("NORMAL");
    fixture.connection.checkpoint(TRUNCATE).unwrap();
    fixture.connection.execute("UPDATE a SET value=1").unwrap();
    let writer = fixture.db.connect().unwrap();
    writer.wal_auto_actions_disable();
    writer.execute("PRAGMA synchronous=NORMAL").unwrap();
    writer.execute("BEGIN").unwrap();
    writer.execute("UPDATE a SET value=3").unwrap();
    fixture.io.record.lock().unwrap().wal_syncs = 0;
    writer.execute("COMMIT").unwrap();
    {
        let record = fixture.io.record.lock().unwrap();
        assert_eq!(record.wal_syncs, 0);
        assert_eq!(record.durable().values(), [1, 1]);
    }
    writer.checkpoint(TRUNCATE).unwrap();
    assert_eq!(fixture.io.record.lock().unwrap().durable().values(), [3, 1]);
}

#[test]
fn normal_commit_becomes_durable_at_a_wal_fence_without_checkpointing() {
    let fixture = Fixture::new("NORMAL");
    fixture.connection.checkpoint(TRUNCATE).unwrap();
    fixture.connection.execute("UPDATE a SET value=1").unwrap();
    let writer = fixture.db.connect().unwrap();
    writer.wal_auto_actions_disable();
    writer.execute("PRAGMA synchronous=NORMAL").unwrap();
    writer.execute("UPDATE a SET value=3").unwrap();
    {
        let mut record = fixture.io.record.lock().unwrap();
        record.wal_syncs = 0;
        record.db_writes = 0;
        assert_eq!(record.durable().values(), [1, 1]);
    }
    writer.wal_sync().unwrap();
    let record = fixture.io.record.lock().unwrap();
    assert_eq!(record.wal_syncs, 1);
    assert_eq!(record.db_writes, 0);
    assert_eq!(record.durable().values(), [3, 1]);
}

#[test]
fn wal_fence_reports_sync_failures_without_claiming_durability() {
    for deferred in [false, true] {
        let fixture = Fixture::new("NORMAL");
        fixture.connection.checkpoint(TRUNCATE).unwrap();
        fixture.connection.execute("UPDATE a SET value=1").unwrap();
        let writer = fixture.db.connect().unwrap();
        writer.wal_auto_actions_disable();
        writer.execute("PRAGMA synchronous=NORMAL").unwrap();
        writer.execute("UPDATE a SET value=3").unwrap();
        {
            let mut record = fixture.io.record.lock().unwrap();
            record.defer_wal = deferred;
            record.fault = if deferred {
                SyncFault::Completion
            } else {
                SyncFault::Submission
            };
        }
        assert!(writer.wal_sync().is_err());
        assert_eq!(fixture.io.record.lock().unwrap().durable().values(), [1, 1]);
        fixture.io.record.lock().unwrap().defer_wal = false;
        writer.wal_sync().unwrap();
        assert_eq!(fixture.io.record.lock().unwrap().durable().values(), [3, 1]);
    }
}

#[test]
fn normal_partial_checkpoint_recovers_a_complete_transaction() {
    let fixture = Fixture::new("NORMAL");
    assert_eq!(fixture.io.record.lock().unwrap().image().wal.len(), 32);
    let result = fixture.connection.checkpoint(PARTIAL).unwrap();
    assert_eq!(result.wal_total_backfilled, 1);
    let record = fixture.io.record.lock().unwrap();
    assert_eq!(record.wal_syncs, 1);
    assert_eq!(record.image().values(), [1, 1]);
    assert_eq!(record.cuts.len(), 1);
    assert_eq!(record.cuts[0].values(), [1, 1]);
}

#[test]
fn checkpoint_modes_recover_atomic_images_after_every_database_write() {
    for sync in ["NORMAL", "FULL"] {
        for mode in [CheckpointMode::Full, CheckpointMode::Restart, TRUNCATE] {
            let fixture = Fixture::new(sync);
            fixture.connection.checkpoint(mode).unwrap();
            let record = fixture.io.record.lock().unwrap();
            let syncs = if matches!(mode, CheckpointMode::Truncate { .. }) {
                2
            } else {
                1
            };
            assert_eq!(record.wal_syncs, syncs, "{sync} {mode:?}");
            assert_eq!(record.cuts.len(), 2, "{sync} {mode:?}");
            for image in &record.cuts {
                assert_eq!(image.values(), [1, 1], "{sync} {mode:?}");
            }
            assert_eq!(record.image().values(), [1, 1], "{sync} {mode:?}");
        }
    }
}

#[test]
fn pragma_checkpoint_recovers_after_the_first_database_write() {
    let fixture = Fixture::new("NORMAL");
    fixture
        .connection
        .execute("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap();
    let record = fixture.io.record.lock().unwrap();
    assert_eq!(record.cuts[0].values(), [1, 1]);
}

#[test]
fn checkpoint_waits_for_one_wal_sync_before_copying_pages() {
    let fixture = Fixture::new("NORMAL");
    fixture.io.record.lock().unwrap().defer_wal = true;
    let pager = fixture.connection.get_pager();
    for _ in 0..3 {
        assert!(matches!(
            pager.checkpoint(PARTIAL, SyncMode::Normal, false).unwrap(),
            IOResult::IO(_)
        ));
        let record = fixture.io.record.lock().unwrap();
        assert_eq!(record.wal_syncs, 1);
        assert_eq!(record.db_writes, 0);
    }
    fixture.io.step().unwrap();
    fixture.connection.checkpoint(PARTIAL).unwrap();
    assert_eq!(fixture.io.record.lock().unwrap().image().values(), [1, 1]);
}

#[test]
fn wal_sync_failures_copy_nothing_and_release_checkpoint_locks_for_retry() {
    for deferred in [false, true] {
        for mode in [PARTIAL, TRUNCATE] {
            let fixture = Fixture::new("NORMAL");
            let mut record = fixture.io.record.lock().unwrap();
            record.defer_wal = deferred;
            record.fault = if deferred {
                SyncFault::Completion
            } else {
                SyncFault::Submission
            };
            drop(record);
            assert!(fixture.connection.checkpoint(mode).is_err());
            let record = fixture.io.record.lock().unwrap();
            assert_eq!(record.db_writes, 0);
            assert_eq!(record.image().values(), [0, 0]);
            drop(record);
            let other = fixture.db.connect().unwrap();
            other.wal_auto_actions_disable();
            other.execute("PRAGMA synchronous=NORMAL").unwrap();
            other.checkpoint(mode).unwrap();
            fixture.connection.checkpoint(TRUNCATE).unwrap();
            assert_eq!(fixture.io.record.lock().unwrap().image().values(), [1, 1]);
        }
    }
}

#[test]
fn synchronous_off_does_not_gain_a_hidden_checkpoint_sync() {
    let fixture = Fixture::new("OFF");
    fixture.connection.checkpoint(PARTIAL).unwrap();
    assert_eq!(fixture.io.record.lock().unwrap().wal_syncs, 0);
}

#[test]
fn pragma_wal_sync_failure_is_an_error_and_releases_locks() {
    for deferred in [false, true] {
        let fixture = Fixture::new("NORMAL");
        let mut record = fixture.io.record.lock().unwrap();
        record.defer_wal = deferred;
        record.fault = if deferred {
            SyncFault::Completion
        } else {
            SyncFault::Submission
        };
        drop(record);
        assert!(fixture
            .connection
            .execute("PRAGMA wal_checkpoint(TRUNCATE)")
            .is_err());
        assert_eq!(fixture.io.record.lock().unwrap().db_writes, 0);
        fixture.db.connect().unwrap().checkpoint(TRUNCATE).unwrap();
        assert_eq!(fixture.io.record.lock().unwrap().image().values(), [1, 1]);
    }
}

#[test]
fn passive_sync_preserves_its_horizon_when_another_writer_appends() {
    let fixture = Fixture::new("NORMAL");
    let writer = fixture.db.connect().unwrap();
    writer.wal_auto_actions_disable();
    writer.execute("PRAGMA synchronous=NORMAL").unwrap();
    fixture.io.record.lock().unwrap().defer_wal = true;
    let pager = fixture.connection.get_pager();
    assert!(matches!(
        pager.checkpoint(PARTIAL, SyncMode::Normal, false).unwrap(),
        IOResult::IO(_)
    ));
    for sql in [
        "BEGIN",
        "UPDATE a SET value=2",
        "UPDATE b SET value=2",
        "COMMIT",
    ] {
        writer.execute(sql).unwrap();
    }
    fixture.io.step().unwrap();
    fixture.connection.checkpoint(PARTIAL).unwrap();
    assert_eq!(fixture.io.record.lock().unwrap().image().values(), [1, 1]);
    assert_eq!(values(&writer), [2, 2]);
    fixture.io.record.lock().unwrap().defer_wal = false;
    let writer_pager = writer.get_pager();
    loop {
        match writer_pager
            .commit_wal(turso_core::WalAutoActions::empty(), SyncMode::Full, true)
            .unwrap()
        {
            IOResult::Done(()) => break,
            IOResult::IO(_) => fixture.io.step().unwrap(),
        }
    }
    writer_pager.commit_wal_end();
    assert_eq!(fixture.io.record.lock().unwrap().image().values(), [2, 2]);
}

#[test]
fn resetting_a_checkpoint_drains_its_sync_and_releases_its_locks() {
    for wal in [true, false] {
        let fixture = Fixture::new("NORMAL");
        let mut statement = fixture.pending_checkpoint(wal, "PRAGMA wal_checkpoint(TRUNCATE)");
        assert_eq!(
            fixture.io.record.lock().unwrap().db_writes,
            if wal { 0 } else { 2 }
        );
        statement.reset().unwrap();
        assert!(!fixture.connection.get_pager().is_checkpointing());
        assert!(fixture.io.record.lock().unwrap().pending.is_none());
        let other = fixture.db.connect().unwrap();
        other.execute("UPDATE a SET value=3").unwrap();
        other.checkpoint(TRUNCATE).unwrap();
        assert_eq!(values(&other), [3, 1]);
        while !matches!(statement.step().unwrap(), StepResult::Done) {
            fixture.io.step().unwrap();
        }
    }
}

#[test]
fn dropping_a_checkpoint_drains_its_sync_and_releases_its_locks() {
    for wal in [true, false] {
        let fixture = Fixture::new("NORMAL");
        let statement = fixture.pending_checkpoint(wal, "PRAGMA wal_checkpoint(TRUNCATE)");
        drop(statement);
        assert!(!fixture.connection.get_pager().is_checkpointing());
        assert!(fixture.io.record.lock().unwrap().pending.is_none());
        let other = fixture.db.connect().unwrap();
        other.execute("UPDATE a SET value=3").unwrap();
        other.checkpoint(TRUNCATE).unwrap();
        assert_eq!(values(&other), [3, 1]);
    }
}

#[test]
fn interrupting_a_checkpoint_drains_its_sync_before_releasing_locks() {
    for wal in [true, false] {
        let fixture = Fixture::new("NORMAL");
        let mut statement = fixture.pending_checkpoint(wal, "PRAGMA wal_checkpoint(TRUNCATE)");
        statement.interrupt();
        assert!(matches!(statement.step().unwrap(), StepResult::Interrupt));
        assert!(!fixture.connection.get_pager().is_checkpointing());
        assert!(fixture.io.record.lock().unwrap().pending.is_none());
        let other = fixture.db.connect().unwrap();
        other.execute("UPDATE a SET value=3").unwrap();
        other.checkpoint(TRUNCATE).unwrap();
        assert_eq!(values(&other), [3, 1]);
    }
}

#[test]
fn a_sync_failure_during_reset_still_releases_the_checkpoint() {
    for wal in [true, false] {
        let fixture = Fixture::new("NORMAL");
        let mut statement = fixture.pending_checkpoint(wal, "PRAGMA wal_checkpoint(TRUNCATE)");
        fixture.io.record.lock().unwrap().fault = SyncFault::Completion;
        assert!(statement.reset().is_err());
        assert!(!fixture.connection.get_pager().is_checkpointing());
        assert!(fixture.io.record.lock().unwrap().pending.is_none());
        let other = fixture.db.connect().unwrap();
        other.execute("UPDATE a SET value=3").unwrap();
        other.checkpoint(TRUNCATE).unwrap();
        assert_eq!(values(&other), [3, 1]);
    }
}

#[test]
fn a_failed_database_sync_keeps_the_durable_wal_for_the_next_writer() {
    for sync in ["NORMAL", "FULL"] {
        for mode in ["RESTART", "TRUNCATE"] {
            for fail in [false, true] {
                let fixture = Fixture::new(sync);
                let mut statement =
                    fixture.pending_checkpoint(false, &format!("PRAGMA wal_checkpoint({mode})"));
                assert_eq!(fixture.connection.wal_state().unwrap().max_frame, 2);
                if fail {
                    fixture.io.record.lock().unwrap().fault = SyncFault::Completion;
                }
                assert_eq!(statement.reset().is_err(), fail);
                assert!(!fixture.connection.get_pager().is_checkpointing());
                let other = fixture.db.connect().unwrap();
                other.wal_auto_actions_disable();
                other.execute("PRAGMA synchronous=FULL").unwrap();
                other.execute("UPDATE a SET value=3").unwrap();
                // Isolate WAL reuse from ordinary commit's separate prepared-frame sync path.
                let pager = other.get_pager();
                loop {
                    match pager
                        .commit_wal(turso_core::WalAutoActions::empty(), SyncMode::Full, true)
                        .unwrap()
                    {
                        IOResult::Done(()) => break,
                        IOResult::IO(_) => fixture.io.step().unwrap(),
                    }
                }
                pager.commit_wal_end();
                let image = {
                    let record = fixture.io.record.lock().unwrap();
                    Image {
                        db: record.synced.get(&record.path).cloned().unwrap(),
                        wal: record
                            .synced
                            .get(&format!("{}-wal", record.path))
                            .cloned()
                            .unwrap(),
                    }
                };
                assert_eq!(image.values(), [3, 1], "{sync}/{mode}/failure={fail}");
                other.checkpoint(TRUNCATE).unwrap();
                assert_eq!(fixture.io.record.lock().unwrap().image().values(), [3, 1]);
            }
        }
    }
}

#[test]
fn failed_direct_checkpoints_preserve_previously_synced_history() {
    for sync in ["NORMAL", "FULL"] {
        for mode in [CheckpointMode::Restart, TRUNCATE] {
            let fixture = Fixture::new(sync);
            fixture.io.record.lock().unwrap().defer_db = true;
            fixture.io.record.lock().unwrap().fault = SyncFault::Completion;
            assert!(fixture.connection.checkpoint(mode).is_err());
            assert!(!fixture.connection.get_pager().is_checkpointing());
            assert_eq!(fixture.connection.wal_state().unwrap().max_frame, 2);
            let writer = fixture.db.connect().unwrap();
            writer.wal_auto_actions_disable();
            writer.execute("UPDATE a SET value=3").unwrap();
            // Isolate checkpoint recovery from ordinary commit's prepared-frame sync path.
            let pager = writer.get_pager();
            loop {
                match pager
                    .commit_wal(turso_core::WalAutoActions::empty(), SyncMode::Full, true)
                    .unwrap()
                {
                    IOResult::Done(()) => break,
                    IOResult::IO(_) => fixture.io.step().unwrap(),
                }
            }
            pager.commit_wal_end();
            let image = {
                let record = fixture.io.record.lock().unwrap();
                Image {
                    db: record.synced.get(&record.path).cloned().unwrap(),
                    wal: record
                        .synced
                        .get(&format!("{}-wal", record.path))
                        .cloned()
                        .unwrap(),
                }
            };
            assert_eq!(image.values(), [3, 1], "{sync}/{mode:?}");
            writer.checkpoint(TRUNCATE).unwrap();
            assert_eq!(values(&writer), [3, 1]);
        }
    }
}

#[test]
fn blocking_checkpoint_driver_errors_drain_before_unlock_and_durable_retry() {
    for mode in [
        PARTIAL,
        CheckpointMode::Full,
        CheckpointMode::Restart,
        TRUNCATE,
    ] {
        for failures in [1, 2, 3] {
            let fixture = Fixture::new("NORMAL");
            {
                let mut record = fixture.io.record.lock().unwrap();
                record.pending_writes = Some(VecDeque::new());
                record.step_failures = failures;
            }
            assert!(fixture.connection.checkpoint(mode).is_err());
            if failures > 1 {
                assert!(fixture.connection.get_pager().is_checkpointing());
                assert!(!fixture
                    .io
                    .record
                    .lock()
                    .unwrap()
                    .pending_writes
                    .as_ref()
                    .unwrap()
                    .is_empty());
                let other = fixture.db.connect().unwrap();
                assert!(matches!(
                    other.checkpoint(PARTIAL),
                    Err(turso_core::LimboError::Busy)
                ));
                assert!(fixture.connection.checkpoint(mode).is_err());
            }
            assert!(!fixture.connection.get_pager().is_checkpointing());
            {
                let mut record = fixture.io.record.lock().unwrap();
                assert!(record.pending_writes.as_ref().unwrap().is_empty());
                record.pending_writes = None;
            }
            let retry = fixture.db.connect().unwrap();
            retry.wal_auto_actions_disable();
            retry.execute("PRAGMA synchronous=FULL").unwrap();
            retry.execute("UPDATE a SET value=4").unwrap();
            retry.checkpoint(TRUNCATE).unwrap();
            for _ in 0..3 {
                fixture.io.step().unwrap();
            }
            assert_eq!(fixture.io.record.lock().unwrap().durable().values(), [4, 1]);
        }
    }
}

#[test]
fn dropping_a_failed_blocking_checkpointer_retains_guards_until_physical_io_finishes() {
    for mode in [
        PARTIAL,
        CheckpointMode::Full,
        CheckpointMode::Restart,
        TRUNCATE,
    ] {
        for sync in [false, true] {
            let Fixture { io, db, connection } = Fixture::new("NORMAL");
            {
                let mut record = io.record.lock().unwrap();
                if sync {
                    record.defer_db = true;
                } else {
                    record.pending_writes = Some(VecDeque::new());
                }
                record.step_failures = 2;
            }
            assert!(connection.checkpoint(mode).is_err());
            drop(connection);
            let retry = db.connect().unwrap();
            retry.wal_auto_actions_disable();
            assert!(matches!(
                retry.checkpoint(PARTIAL),
                Err(turso_core::LimboError::Busy)
            ));
            loop {
                let pending = {
                    let record = io.record.lock().unwrap();
                    record.pending.is_some()
                        || record
                            .pending_writes
                            .as_ref()
                            .is_some_and(|writes| !writes.is_empty())
                };
                if !pending {
                    break;
                }
                io.step().unwrap();
            }
            {
                let mut record = io.record.lock().unwrap();
                record.pending_writes = None;
                record.defer_db = false;
            }
            retry.execute("PRAGMA synchronous=FULL").unwrap();
            retry.execute("UPDATE a SET value=4").unwrap();
            retry.checkpoint(TRUNCATE).unwrap();
            for _ in 0..3 {
                io.step().unwrap();
            }
            assert_eq!(io.record.lock().unwrap().durable().values(), [4, 1]);
        }
    }
}

#[test]
fn raw_pager_checkpoint_retains_ownership_after_abandoned_io() {
    for teardown in 0..2 {
        for fail in [false, true] {
            let fixture = Fixture::new("NORMAL");
            let pending = fixture.pending_raw_checkpoint();
            let Fixture { io, db, connection } = fixture;
            let path = io.record.lock().unwrap().path.clone();
            let weak = Arc::downgrade(&db);
            let pager = connection.get_pager();
            assert!(pager.is_checkpointing());
            assert!(matches!(
                pager.checkpoint(TRUNCATE, SyncMode::Full, true).unwrap(),
                IOResult::IO(_)
            ));
            assert_eq!(
                io.record
                    .lock()
                    .unwrap()
                    .pending_writes
                    .as_ref()
                    .unwrap()
                    .len(),
                2
            );
            if fail {
                let failed = io
                    .record
                    .lock()
                    .unwrap()
                    .pending_writes
                    .as_mut()
                    .unwrap()
                    .pop_front()
                    .unwrap();
                failed.completion.error(CompletionError::IOError(
                    std::io::ErrorKind::Other,
                    "checkpoint child write",
                ));
            }
            match teardown {
                0 => drop(pending),
                1 => {
                    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let _pending = pending;
                        panic!("abandon raw pager checkpoint");
                    }))
                    .is_err());
                }
                _ => unreachable!(),
            }
            drop(pager);
            drop(connection);
            drop(db);
            assert!(weak.upgrade().is_some());
            let reopened = Database::open_file_with_flags(
                io.clone(),
                &path,
                OpenFlags::Create,
                DatabaseOpts::new(),
                None,
            )
            .unwrap();
            assert!(Arc::ptr_eq(&reopened, &weak.upgrade().unwrap()));
            let retry = reopened.connect().unwrap();
            retry.wal_auto_actions_disable();
            assert!(matches!(
                retry.checkpoint(PARTIAL),
                Err(turso_core::LimboError::Busy)
            ));
            drop(retry);
            drop(reopened);
            if !fail {
                io.step().unwrap();
                assert!(weak.upgrade().is_some());
            }
            io.step().unwrap();
            assert!(weak.upgrade().is_none());
            io.record.lock().unwrap().pending_writes = None;
            let recovered = Database::open_file_with_flags(
                io.clone(),
                &path,
                OpenFlags::Create,
                DatabaseOpts::new(),
                None,
            )
            .unwrap();
            let writer = recovered.connect().unwrap();
            writer.wal_auto_actions_disable();
            writer.execute("UPDATE a SET value=4").unwrap();
            writer.checkpoint(TRUNCATE).unwrap();
            assert_eq!(io.record.lock().unwrap().durable().values(), [4, 1]);
        }
    }
}

#[test]
fn aborting_raw_checkpoint_waits_for_physical_writes_before_releasing_lease() {
    for fail in [false, true] {
        let fixture = Fixture::new("NORMAL");
        let pending = fixture.pending_raw_checkpoint();
        let Fixture { io, db, connection } = fixture;
        let path = io.record.lock().unwrap().path.clone();
        let weak = Arc::downgrade(&db);
        let pager = connection.get_pager();

        pending.abort();
        pending.abort();
        assert!(!pending.finished());
        drop(pending);
        drop(pager);
        drop(connection);
        drop(db);

        let reopened = Database::open_file_with_flags(
            io.clone(),
            &path,
            OpenFlags::Create,
            DatabaseOpts::new(),
            None,
        )
        .unwrap();
        assert!(Arc::ptr_eq(&reopened, &weak.upgrade().unwrap()));
        let retry = reopened.connect().unwrap();
        retry.wal_auto_actions_disable();
        assert!(matches!(
            retry.checkpoint(PARTIAL),
            Err(turso_core::LimboError::Busy)
        ));
        drop(retry);
        drop(reopened);

        if fail {
            let failed = io
                .record
                .lock()
                .unwrap()
                .pending_writes
                .as_mut()
                .unwrap()
                .pop_front()
                .unwrap();
            failed.completion.error(CompletionError::IOError(
                std::io::ErrorKind::Other,
                "checkpoint child write",
            ));
        } else {
            io.step().unwrap();
        }
        assert!(weak.upgrade().is_some());
        io.step().unwrap();
        assert!(weak.upgrade().is_none());

        io.record.lock().unwrap().pending_writes = None;
        let recovered = Database::open_file_with_flags(
            io.clone(),
            &path,
            OpenFlags::Create,
            DatabaseOpts::new(),
            None,
        )
        .unwrap();
        let writer = recovered.connect().unwrap();
        writer.wal_auto_actions_disable();
        writer.execute("UPDATE a SET value=4").unwrap();
        writer.checkpoint(TRUNCATE).unwrap();
        assert_eq!(io.record.lock().unwrap().durable().values(), [4, 1]);
    }
}

#[test]
fn aborting_completion_group_waits_for_children_and_finished_abort_is_noop() {
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let mut group = CompletionGroup::new(move |result| {
        assert_eq!(result, Err(CompletionError::Aborted));
        observed.fetch_add(1, Ordering::SeqCst);
    });
    let first = Completion::new_write(|_| {});
    let second = Completion::new_write(|_| {});
    group.add(&first);
    group.add(&second);
    let completion = group.build();

    completion.abort();
    completion.abort();
    assert!(!completion.finished());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    first.complete(0);
    assert!(!completion.finished());
    second.error(CompletionError::IOError(
        std::io::ErrorKind::Other,
        "child write",
    ));
    assert!(completion.finished());
    assert_eq!(completion.get_error(), Some(CompletionError::Aborted));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let mut finished = CompletionGroup::new(|result| assert_eq!(result, Ok(0)));
    let child = Completion::new_write(|_| {});
    child.complete(0);
    finished.add(&child);
    let finished = finished.build();
    finished.abort();
    assert!(finished.succeeded());
}

#[test]
fn raw_pager_checkpoint_releases_owner_when_io_finished_before_handoff() {
    let Fixture { io, db, connection } = Fixture::new("NORMAL");
    let weak = Arc::downgrade(&db);
    let pager = connection.get_pager();
    let mut finished_yields = 0;
    loop {
        match pager.checkpoint(TRUNCATE, SyncMode::Full, true).unwrap() {
            IOResult::Done(_) => break,
            IOResult::IO(completions) => {
                if completions.finished() {
                    finished_yields += 1;
                }
                completions.wait(io.as_ref()).unwrap();
            }
        }
    }
    assert!(finished_yields > 0);
    drop(pager);
    drop(connection);
    drop(db);
    assert!(weak.upgrade().is_none());
}

#[test]
fn raw_pager_checkpoint_refuses_io_after_database_owner_is_gone() {
    let Fixture { io, db, connection } = Fixture::new("NORMAL");
    let weak = Arc::downgrade(&db);
    let pager = connection.get_pager();
    drop(connection);
    drop(db);
    assert!(weak.upgrade().is_none());
    let writes = io.record.lock().unwrap().db_writes;
    let error = pager
        .checkpoint(TRUNCATE, SyncMode::Full, true)
        .unwrap_err();
    assert!(error
        .to_string()
        .contains("checkpoint owner is no longer open"));
    assert_eq!(io.record.lock().unwrap().db_writes, writes);
}

#[test]
fn simultaneous_raw_checkpoint_callers_share_the_queued_write_handoff() {
    let Fixture { io, db, connection } = Fixture::new("NORMAL");
    let path = io.record.lock().unwrap().path.clone();
    let weak = Arc::downgrade(&db);
    io.record.lock().unwrap().pending_writes = Some(VecDeque::new());
    let pager = connection.get_pager();
    let gate = Arc::new(HandoffGate::new(io.clone()));
    let observer = gate.clone();
    pager.set_checkpoint_hook(Arc::new(move |phase| observer.hit(phase)));

    let first_pager = pager.clone();
    let first_io = io.clone();
    let first = thread::spawn(move || loop {
        match first_pager
            .checkpoint(TRUNCATE, SyncMode::Full, true)
            .unwrap()
        {
            IOResult::Done(_) => panic!("checkpoint completed before queued writes"),
            IOResult::IO(completions) => {
                if first_io
                    .record
                    .lock()
                    .unwrap()
                    .pending_writes
                    .as_ref()
                    .unwrap()
                    .len()
                    == 2
                {
                    return completions;
                }
                completions.wait(first_io.as_ref()).unwrap();
            }
        }
    });
    gate.wait(|state| state.paused);
    let second_pager = pager.clone();
    let second = thread::spawn(move || second_pager.checkpoint(TRUNCATE, SyncMode::Full, true));
    gate.wait(|state| state.contender_entered);
    gate.release();
    let first = first.join().unwrap();
    let second = second.join().unwrap().unwrap();
    let IOResult::IO(second) = second else {
        panic!("contending checkpoint completed before queued writes");
    };
    assert_eq!(
        io.record
            .lock()
            .unwrap()
            .pending_writes
            .as_ref()
            .unwrap()
            .len(),
        2
    );
    assert!(!first.finished());
    assert!(!second.finished());
    drop(first);
    drop(pager);
    drop(connection);
    drop(db);
    assert!(weak.upgrade().is_some());
    let reopened = Database::open_file_with_flags(
        io.clone(),
        &path,
        OpenFlags::Create,
        DatabaseOpts::new(),
        None,
    )
    .unwrap();
    assert!(Arc::ptr_eq(&reopened, &weak.upgrade().unwrap()));
    drop(reopened);
    io.step().unwrap();
    assert!(weak.upgrade().is_some());
    assert!(!second.finished());
    io.step().unwrap();
    assert!(second.finished());
    drop(second);
    assert!(weak.upgrade().is_none());
    io.record.lock().unwrap().pending_writes = None;
    let recovered = Database::open_file_with_flags(
        io.clone(),
        &path,
        OpenFlags::Create,
        DatabaseOpts::new(),
        None,
    )
    .unwrap();
    let writer = recovered.connect().unwrap();
    writer.wal_auto_actions_disable();
    writer.execute("UPDATE a SET value=4").unwrap();
    writer.checkpoint(TRUNCATE).unwrap();
    assert_eq!(io.record.lock().unwrap().durable().values(), [4, 1]);
}

#[test]
fn last_database_drop_cannot_open_a_new_domain_before_checkpoint_io_finishes() {
    for (mode, shutdown) in [
        (PARTIAL, false),
        (CheckpointMode::Full, false),
        (CheckpointMode::Restart, false),
        (TRUNCATE, false),
        (TRUNCATE, true),
    ] {
        let Fixture { io, db, connection } = Fixture::new("NORMAL");
        let connection = if shutdown {
            let closer = db.connect().unwrap();
            drop(connection);
            closer
        } else {
            connection
        };
        let weak = Arc::downgrade(&db);
        let path = io.record.lock().unwrap().path.clone();
        {
            let mut record = io.record.lock().unwrap();
            record.pending_writes = Some(VecDeque::new());
            record.step_failures = 2;
        }
        if shutdown {
            let error = connection.close().unwrap_err();
            assert!(error.to_string().contains("IO driver first"), "{error}");
        } else {
            assert!(connection.checkpoint(mode).is_err());
        }
        let pending = io
            .record
            .lock()
            .unwrap()
            .pending_writes
            .as_ref()
            .unwrap()
            .len();
        assert!(pending > 0);
        drop(connection);
        drop(db);
        assert!(weak.upgrade().is_some());
        let reopened = Database::open_file_with_flags(
            io.clone(),
            &path,
            OpenFlags::Create,
            DatabaseOpts::new(),
            None,
        )
        .unwrap();
        assert!(Arc::ptr_eq(&reopened, &weak.upgrade().unwrap()));
        let retry = reopened.connect().unwrap();
        retry.wal_auto_actions_disable();
        assert!(matches!(
            retry.checkpoint(mode),
            Err(turso_core::LimboError::Busy)
        ));
        drop(retry);
        drop(reopened);
        assert!(weak.upgrade().is_some());
        for _ in 0..pending - 1 {
            io.step().unwrap();
            assert!(weak.upgrade().is_some());
        }
        io.step().unwrap();
        assert!(weak.upgrade().is_none());
        io.record.lock().unwrap().pending_writes = None;
        let reopened = Database::open_file_with_flags(
            io.clone(),
            &path,
            OpenFlags::Create,
            DatabaseOpts::new(),
            None,
        )
        .unwrap();
        let writer = reopened.connect().unwrap();
        writer.wal_auto_actions_disable();
        writer.execute("PRAGMA synchronous=FULL").unwrap();
        writer.execute("UPDATE a SET value=4").unwrap();
        writer.checkpoint(TRUNCATE).unwrap();
        for _ in 0..3 {
            io.step().unwrap();
        }
        assert_eq!(io.record.lock().unwrap().durable().values(), [4, 1]);
    }
}

#[test]
fn statement_teardown_pins_the_exact_checkpoint_database_until_io_finishes() {
    for (attached, sync) in [(false, false), (false, true), (true, false), (true, true)] {
        for teardown in 0..3 {
            let Fixture { io, db, connection } = Fixture::new("NORMAL");
            let path = io.record.lock().unwrap().path.clone();
            let weak = Arc::downgrade(&db);
            let (host, connection) = if attached {
                let host = Database::open_file_with_flags(
                    io.clone(),
                    &format!("host-{}.db", uuid::Uuid::new_v4()),
                    OpenFlags::Create,
                    DatabaseOpts::new().with_attach(true),
                    None,
                )
                .unwrap();
                let owner = host.connect().unwrap();
                owner.wal_auto_actions_disable();
                owner.execute(format!("ATTACH '{path}' AS aux")).unwrap();
                drop(connection);
                (Some(host), owner)
            } else {
                (None, connection)
            };
            let host_weak = host.as_ref().map(Arc::downgrade);
            {
                let mut record = io.record.lock().unwrap();
                record.pending_writes = (!sync).then(VecDeque::new);
                record.defer_db = sync;
            }
            let sql = if attached {
                "PRAGMA aux.wal_checkpoint(TRUNCATE)"
            } else {
                "PRAGMA wal_checkpoint(TRUNCATE)"
            };
            let mut statement = connection.query(sql).unwrap().unwrap();
            for _ in 0..10 {
                assert!(matches!(statement.step().unwrap(), StepResult::IO));
                let ready = {
                    let record = io.record.lock().unwrap();
                    if sync {
                        record.pending.is_some()
                    } else {
                        record.pending_writes.as_ref().unwrap().len() == 2
                    }
                };
                if ready {
                    break;
                }
                io.step().unwrap();
            }
            {
                let record = io.record.lock().unwrap();
                if sync {
                    assert!(record.pending.is_some());
                } else {
                    assert_eq!(record.pending_writes.as_ref().unwrap().len(), 2);
                }
            }
            io.record.lock().unwrap().step_failures = 2;
            if teardown == 1 {
                let error = statement.reset().unwrap_err();
                assert!(error.to_string().contains("IO driver first"), "{error}");
                io.record.lock().unwrap().step_failures = 2;
            } else if teardown == 2 {
                statement.interrupt();
                let error = statement.step().unwrap_err();
                assert!(error.to_string().contains("IO driver first"), "{error}");
                io.record.lock().unwrap().step_failures = 2;
            }
            drop(statement);
            drop(connection);
            drop(db);
            drop(host);
            assert!(host_weak.is_none_or(|weak| weak.upgrade().is_none()));
            assert_checkpoint_lease(&io, &path, &weak, sync, false);
        }
    }
}

fn assert_checkpoint_lease(
    io: &Arc<CrashIo>,
    path: &str,
    weak: &std::sync::Weak<Database>,
    sync: bool,
    vacuum: bool,
) {
    assert!(weak.upgrade().is_some());
    let reopened = Database::open_file_with_flags(
        io.clone(),
        path,
        OpenFlags::Create,
        DatabaseOpts::new(),
        None,
    )
    .unwrap();
    assert!(Arc::ptr_eq(&reopened, &weak.upgrade().unwrap()));
    if vacuum {
        assert!(matches!(
            reopened.connect(),
            Err(turso_core::LimboError::Busy)
        ));
    } else {
        let retry = reopened.connect().unwrap();
        retry.wal_auto_actions_disable();
        assert!(matches!(
            retry.checkpoint(TRUNCATE),
            Err(turso_core::LimboError::Busy)
        ));
        drop(retry);
    }
    drop(reopened);
    if !sync {
        io.step().unwrap();
        assert!(weak.upgrade().is_some());
    }
    io.step().unwrap();
    assert!(weak.upgrade().is_none());
    {
        let mut record = io.record.lock().unwrap();
        record.pending_writes = None;
        record.defer_db = false;
    }
    let reopened = Database::open_file_with_flags(
        io.clone(),
        path,
        OpenFlags::Create,
        DatabaseOpts::new(),
        None,
    )
    .unwrap();
    let writer = reopened.connect().unwrap();
    writer.wal_auto_actions_disable();
    writer.execute("PRAGMA synchronous=FULL").unwrap();
    writer.execute("UPDATE a SET value=4").unwrap();
    writer.checkpoint(TRUNCATE).unwrap();
    for _ in 0..3 {
        io.step().unwrap();
    }
    assert_eq!(io.record.lock().unwrap().durable().values(), [4, 1]);
}

#[test]
fn automatic_checkpoint_teardown_retains_published_commit_and_database_lease() {
    for sync in [false, true] {
        for teardown in 0..3 {
            let fixture = Fixture::new("NORMAL");
            let (writer, mut statement) = fixture.pending_auto_checkpoint(sync);
            let weak = Arc::downgrade(&fixture.db);
            let path = fixture.io.record.lock().unwrap().path.clone();
            fixture.io.record.lock().unwrap().step_failures = 2;
            if teardown == 1 {
                assert!(statement
                    .reset()
                    .unwrap_err()
                    .to_string()
                    .contains("IO driver first"));
                fixture.io.record.lock().unwrap().step_failures = 2;
            } else if teardown == 2 {
                statement.interrupt();
                assert!(statement
                    .step()
                    .unwrap_err()
                    .to_string()
                    .contains("IO driver first"));
                fixture.io.record.lock().unwrap().step_failures = 2;
            }
            drop(statement);
            writer.wal_auto_actions_disable();
            drop(writer);
            let Fixture { io, db, connection } = fixture;
            drop(connection);
            drop(db);
            assert_eq!(io.record.lock().unwrap().durable().values(), [2, 1]);
            assert_checkpoint_lease(&io, &path, &weak, sync, false);
        }
    }
}

#[test]
fn resetting_an_automatic_checkpoint_never_rolls_back_the_published_value() {
    for failures in 0..2 {
        let fixture = Fixture::new("NORMAL");
        let (writer, mut statement) = fixture.pending_auto_checkpoint(false);
        fixture.io.record.lock().unwrap().step_failures = failures;
        assert_eq!(statement.reset().is_err(), failures != 0);
        assert_eq!(values(&writer), [2, 1]);
        assert_eq!(fixture.io.record.lock().unwrap().durable().values(), [2, 1]);
        assert!(!writer.get_pager().is_checkpointing());
        fixture.io.record.lock().unwrap().pending_writes = None;
        writer.wal_auto_actions_disable();
        writer.execute("UPDATE a SET value=4").unwrap();
        writer.checkpoint(TRUNCATE).unwrap();
        assert_eq!(fixture.io.record.lock().unwrap().durable().values(), [4, 1]);
    }
}

#[test]
fn failed_automatic_checkpoint_reset_can_finish_after_physical_io() {
    let fixture = Fixture::new("NORMAL");
    let (writer, mut statement) = fixture.pending_auto_checkpoint(false);
    for _ in 0..2 {
        fixture.io.record.lock().unwrap().step_failures = 2;
        let error = statement.reset().unwrap_err();
        assert!(error.to_string().contains("IO driver first"), "{error}");
    }
    fixture.io.step().unwrap();
    fixture.io.step().unwrap();
    fixture.io.record.lock().unwrap().pending_writes = None;
    writer.wal_auto_actions_disable();
    statement.reset().unwrap();
    assert_eq!(values(&writer), [2, 1]);
    writer.execute("UPDATE a SET value=4").unwrap();
    writer.checkpoint(TRUNCATE).unwrap();
    assert_eq!(fixture.io.record.lock().unwrap().durable().values(), [4, 1]);
}

#[test]
fn attached_commits_do_not_enter_the_main_automatic_checkpoint_path() {
    let fixture = Fixture::new("NORMAL");
    for index in 0..1001 {
        fixture
            .connection
            .execute(format!("UPDATE a SET value={}", index % 2))
            .unwrap();
    }
    let path = fixture.io.record.lock().unwrap().path.clone();
    let host = Database::open_file_with_flags(
        fixture.io.clone(),
        &format!("auto-host-{}.db", uuid::Uuid::new_v4()),
        OpenFlags::Create,
        DatabaseOpts::new().with_attach(true),
        None,
    )
    .unwrap();
    let writer = host.connect().unwrap();
    writer.execute(format!("ATTACH '{path}' AS aux")).unwrap();
    fixture.io.record.lock().unwrap().pending_writes = Some(VecDeque::new());
    writer.execute("UPDATE aux.a SET value=2").unwrap();
    assert!(fixture
        .io
        .record
        .lock()
        .unwrap()
        .pending_writes
        .as_ref()
        .unwrap()
        .is_empty());
    assert_eq!(values(&fixture.connection), [2, 1]);
    fixture.io.record.lock().unwrap().pending_writes = None;
}

#[test]
fn automatic_checkpoint_sync_failure_reports_the_published_sql_commit_as_success() {
    let fixture = Fixture::new("NORMAL");
    let (writer, mut statement) = fixture.pending_auto_checkpoint(true);
    let pending = fixture.io.record.lock().unwrap().pending.take().unwrap();
    pending.completion.error(CompletionError::IOError(
        std::io::ErrorKind::Other,
        "checkpoint sync",
    ));
    assert!(matches!(statement.step().unwrap(), StepResult::Done));
    assert_eq!(values(&writer), [2, 1]);
    assert_eq!(fixture.io.record.lock().unwrap().durable().values(), [2, 1]);
    assert!(!writer.get_pager().is_checkpointing());
    drop(statement);
    fixture.io.record.lock().unwrap().defer_db = false;
    writer.wal_auto_actions_disable();
    writer.execute("UPDATE a SET value=4").unwrap();
    writer.checkpoint(TRUNCATE).unwrap();
    assert_eq!(fixture.io.record.lock().unwrap().durable().values(), [4, 1]);
}

#[test]
fn failed_automatic_checkpoint_drop_releases_statement_counts_on_the_same_connection() {
    let fixture = Fixture::new("NORMAL");
    let (writer, statement) = fixture.pending_auto_checkpoint(false);
    fixture.io.record.lock().unwrap().step_failures = 2;
    drop(statement);
    fixture.io.step().unwrap();
    fixture.io.step().unwrap();
    fixture.io.record.lock().unwrap().pending_writes = None;
    writer.wal_auto_actions_disable();
    writer.execute("UPDATE a SET value=4").unwrap();
    assert!(writer.checkpoint(TRUNCATE).is_err());
    writer.checkpoint(TRUNCATE).unwrap();
    writer.execute("VACUUM").unwrap();
    assert_eq!(values(&writer), [4, 1]);
}

#[test]
fn checkpoint_teardown_drains_every_database_write_in_the_completion_group() {
    for teardown in 0..4 {
        for fail_step in [false, true] {
            let fixture = Fixture::new("NORMAL");
            fixture.io.record.lock().unwrap().pending_writes = Some(VecDeque::new());
            let mut statement = fixture
                .connection
                .query("PRAGMA wal_checkpoint(TRUNCATE)")
                .unwrap()
                .unwrap();
            for _ in 0..10 {
                assert!(matches!(statement.step().unwrap(), StepResult::IO));
                if fixture
                    .io
                    .record
                    .lock()
                    .unwrap()
                    .pending_writes
                    .as_ref()
                    .unwrap()
                    .len()
                    == 2
                {
                    break;
                }
                fixture.io.step().unwrap();
            }
            {
                let record = fixture.io.record.lock().unwrap();
                assert_eq!(record.pending_writes.as_ref().unwrap().len(), 2);
                assert_eq!(record.db_writes, 0);
            }
            assert!(matches!(statement.step().unwrap(), StepResult::IO));
            if fail_step {
                fixture.io.record.lock().unwrap().fault = SyncFault::Step;
            }
            match teardown {
                0 => assert_eq!(statement.reset().is_err(), fail_step),
                1 => drop(statement),
                2 | 3 => {
                    if teardown == 2 {
                        statement.interrupt();
                    } else {
                        fixture.connection.interrupt();
                    }
                    let result = statement.step();
                    if fail_step {
                        assert!(result.is_err());
                    } else {
                        assert!(matches!(result.unwrap(), StepResult::Interrupt));
                    }
                    drop(statement);
                }
                _ => unreachable!(),
            }
            assert!(!fixture.connection.get_pager().is_checkpointing());
            {
                let record = fixture.io.record.lock().unwrap();
                assert!(record.pending_writes.as_ref().unwrap().is_empty());
                assert_eq!(record.db_writes, 2);
            }
            fixture.io.step().unwrap();
            assert_eq!(fixture.io.record.lock().unwrap().db_writes, 2);
            let other = fixture.db.connect().unwrap();
            other.execute("UPDATE a SET value=3").unwrap();
            other.checkpoint(TRUNCATE).unwrap();
            assert_eq!(values(&other), [3, 1]);
        }
    }
}

#[test]
fn checkpoint_child_failure_cannot_leave_a_write_that_overwrites_a_later_checkpoint() {
    for failed_child in 0..2 {
        for teardown in 0..4 {
            let fixture = Fixture::new("NORMAL");
            fixture.io.record.lock().unwrap().pending_writes = Some(VecDeque::new());
            let mut statement = fixture
                .connection
                .query("PRAGMA wal_checkpoint(TRUNCATE)")
                .unwrap()
                .unwrap();
            assert!(matches!(statement.step().unwrap(), StepResult::IO));
            let failed = fixture
                .io
                .record
                .lock()
                .unwrap()
                .pending_writes
                .as_mut()
                .unwrap()
                .remove(failed_child)
                .unwrap();
            failed.completion.error(CompletionError::IOError(
                std::io::ErrorKind::Other,
                "child write",
            ));
            assert!(fixture.connection.get_pager().is_checkpointing());
            match teardown {
                0 => assert!(statement.reset().is_err()),
                1 => drop(statement),
                2 => {
                    statement.interrupt();
                    assert!(statement.step().is_err());
                }
                3 => {
                    fixture.connection.interrupt();
                    assert!(statement.step().is_err());
                }
                _ => unreachable!(),
            }
            assert!(!fixture.connection.get_pager().is_checkpointing());
            assert!(fixture
                .io
                .record
                .lock()
                .unwrap()
                .pending_writes
                .as_ref()
                .unwrap()
                .is_empty());
            let writer = fixture.db.connect().unwrap();
            writer.wal_auto_actions_disable();
            writer.execute("UPDATE b SET value=3").unwrap();
            writer.checkpoint(TRUNCATE).unwrap();
            assert_eq!(fixture.io.record.lock().unwrap().image().values(), [1, 3]);
            fixture.io.step().unwrap();
            assert_eq!(fixture.io.record.lock().unwrap().image().values(), [1, 3]);
        }
    }
}

#[test]
fn checkpoint_partial_submission_failure_drains_the_already_queued_child() {
    for teardown in 0..3 {
        let fixture = Fixture::new("NORMAL");
        {
            let mut record = fixture.io.record.lock().unwrap();
            record.pending_writes = Some(VecDeque::new());
            record.write_fault = Some(record.write_submissions + 1);
        }
        let mut statement = fixture
            .connection
            .query("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap()
            .unwrap();
        assert!(matches!(statement.step().unwrap(), StepResult::IO));
        assert_eq!(
            fixture
                .io
                .record
                .lock()
                .unwrap()
                .pending_writes
                .as_ref()
                .unwrap()
                .len(),
            1
        );
        assert!(fixture.connection.get_pager().is_checkpointing());
        match teardown {
            0 => assert!(statement.reset().is_err()),
            1 => drop(statement),
            2 => {
                statement.interrupt();
                assert!(statement.step().is_err());
            }
            _ => unreachable!(),
        }
        assert!(!fixture.connection.get_pager().is_checkpointing());
        assert!(fixture
            .io
            .record
            .lock()
            .unwrap()
            .pending_writes
            .as_ref()
            .unwrap()
            .is_empty());
        let writer = fixture.db.connect().unwrap();
        writer.execute("UPDATE a SET value=3").unwrap();
        writer.checkpoint(TRUNCATE).unwrap();
        assert_eq!(fixture.io.record.lock().unwrap().image().values(), [3, 1]);
        fixture.io.step().unwrap();
        assert_eq!(fixture.io.record.lock().unwrap().image().values(), [3, 1]);
    }
}

#[test]
fn a_sibling_statement_cannot_resume_or_release_anothers_checkpoint() {
    let fixture = Fixture::new("NORMAL");
    let mut checkpoint = fixture.pending_checkpoint(true, "PRAGMA wal_checkpoint(TRUNCATE)");
    let mut read = fixture.connection.query("SELECT 1").unwrap().unwrap();
    assert!(matches!(read.step().unwrap(), StepResult::Row));
    drop(read);
    let mut sibling = fixture
        .connection
        .query("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap()
        .unwrap();
    assert!(matches!(sibling.step().unwrap(), StepResult::Row));
    assert_eq!(sibling.row().unwrap().get_value(0).as_int(), Some(1));
    drop(sibling);
    assert!(fixture.connection.get_pager().is_checkpointing());
    assert!(fixture.io.record.lock().unwrap().pending.is_some());
    checkpoint.reset().unwrap();
    fixture.db.connect().unwrap().checkpoint(TRUNCATE).unwrap();
}

#[test]
fn resetting_an_attached_checkpoint_releases_the_attached_pager() {
    let fixture = Fixture::new("NORMAL");
    let path = format!("attached-{}.db", uuid::Uuid::new_v4());
    fixture
        .connection
        .execute(format!("ATTACH '{path}' AS aux"))
        .unwrap();
    fixture
        .connection
        .execute("CREATE TABLE aux.item(value INTEGER)")
        .unwrap();
    fixture
        .connection
        .execute("INSERT INTO aux.item VALUES (1)")
        .unwrap();
    let mut statement = fixture.pending_checkpoint(true, "PRAGMA aux.wal_checkpoint(TRUNCATE)");
    assert!(!fixture.connection.get_pager().is_checkpointing());
    statement.reset().unwrap();
    assert!(fixture.io.record.lock().unwrap().pending.is_none());
    fixture
        .connection
        .execute("UPDATE aux.item SET value=2")
        .unwrap();
    fixture
        .connection
        .execute("PRAGMA aux.wal_checkpoint(TRUNCATE)")
        .unwrap();
    let mut read = fixture
        .connection
        .query("SELECT value FROM aux.item")
        .unwrap()
        .unwrap();
    assert!(matches!(read.step().unwrap(), StepResult::Row));
    assert_eq!(read.row().unwrap().get_value(0).as_int(), Some(2));
}

#[test]
fn vacuum_teardown_drains_its_held_lock_checkpoint() {
    for interrupt in [false, true] {
        let fixture = Fixture::new("NORMAL");
        fixture.io.record.lock().unwrap().defer_wal = true;
        let mut statement = fixture.connection.query("VACUUM").unwrap().unwrap();
        let mut reached_checkpoint = false;
        for _ in 0..1000 {
            let step = statement.step().unwrap();
            if fixture.connection.get_pager().is_checkpointing()
                && fixture.io.record.lock().unwrap().pending.is_some()
            {
                reached_checkpoint = true;
                break;
            }
            assert!(!matches!(step, StepResult::Done));
            fixture.io.step().unwrap();
        }
        assert!(reached_checkpoint);
        if interrupt {
            statement.interrupt();
            assert!(matches!(statement.step().unwrap(), StepResult::Interrupt));
        } else {
            statement.reset().unwrap();
        }
        assert!(fixture.io.record.lock().unwrap().pending.is_none());
        assert!(!fixture.connection.get_pager().is_checkpointing());
        let other = fixture.db.connect().unwrap();
        other.execute("UPDATE a SET value=3").unwrap();
        other.checkpoint(TRUNCATE).unwrap();
        assert_eq!(values(&other), [3, 1]);
    }
}

#[test]
fn vacuum_checkpoint_teardown_retains_the_published_image_and_database_lease() {
    for sync in [false, true] {
        for teardown in 0..3 {
            let Fixture { io, db, connection } = Fixture::new("NORMAL");
            let path = io.record.lock().unwrap().path.clone();
            let weak = Arc::downgrade(&db);
            {
                let mut record = io.record.lock().unwrap();
                record.pending_writes = (!sync).then(VecDeque::new);
                record.defer_db = sync;
            }
            let mut statement = connection.query("VACUUM").unwrap().unwrap();
            for _ in 0..1000 {
                let step = statement.step().unwrap();
                assert!(!matches!(step, StepResult::Done));
                let reached = {
                    let record = io.record.lock().unwrap();
                    if sync {
                        record.pending.is_some()
                    } else {
                        record.pending_writes.as_ref().unwrap().len() == 2
                    }
                };
                if reached {
                    break;
                }
                io.step().unwrap();
            }
            io.record.lock().unwrap().step_failures = 2;
            if teardown == 1 {
                let error = statement.reset().unwrap_err();
                assert!(error.to_string().contains("IO driver first"), "{error}");
                io.record.lock().unwrap().step_failures = 2;
            } else if teardown == 2 {
                statement.interrupt();
                let error = statement.step().unwrap_err();
                assert!(error.to_string().contains("IO driver first"), "{error}");
                io.record.lock().unwrap().step_failures = 2;
            }
            drop(statement);
            drop(connection);
            drop(db);
            assert_checkpoint_lease(&io, &path, &weak, sync, true);
        }
    }
}

#[test]
fn vacuum_checkpoint_failed_drop_releases_the_same_connection_after_io_finishes() {
    let fixture = Fixture::new("NORMAL");
    for sql in [
        "CREATE TABLE vacant(value INTEGER)",
        "CREATE TABLE moved(value INTEGER)",
        "INSERT INTO moved VALUES (9)",
        "DROP TABLE vacant",
    ] {
        fixture.connection.execute(sql).unwrap();
    }
    let peer = fixture.db.connect().unwrap();
    let root_page = |connection: &Arc<Connection>, table: &str| {
        let mut statement = connection
            .query(format!(
                "SELECT rootpage FROM sqlite_schema WHERE name='{table}'"
            ))
            .unwrap()
            .unwrap();
        assert!(matches!(statement.step().unwrap(), StepResult::Row));
        statement.row().unwrap().get_value(0).as_int().unwrap()
    };
    let root_before = root_page(&fixture.connection, "moved");
    assert_eq!(root_page(&peer, "moved"), root_before);
    fixture.io.record.lock().unwrap().pending_writes = Some(VecDeque::new());
    let mut statement = fixture.connection.query("VACUUM").unwrap().unwrap();
    for _ in 0..1000 {
        assert!(matches!(statement.step().unwrap(), StepResult::IO));
        if fixture
            .io
            .record
            .lock()
            .unwrap()
            .pending_writes
            .as_ref()
            .unwrap()
            .len()
            == 2
        {
            break;
        }
        fixture.io.step().unwrap();
    }
    fixture.io.record.lock().unwrap().step_failures = 2;
    drop(statement);
    fixture.io.step().unwrap();
    fixture.io.step().unwrap();
    fixture.io.record.lock().unwrap().pending_writes = None;
    fixture.connection.execute("UPDATE a SET value=4").unwrap();
    assert!(fixture.connection.checkpoint(TRUNCATE).is_err());
    fixture.connection.checkpoint(TRUNCATE).unwrap();
    assert_eq!(values(&fixture.connection), [4, 1]);
    let root_after = root_page(&fixture.connection, "moved");
    assert_ne!(root_after, root_before);
    assert_eq!(root_page(&peer, "moved"), root_after);
    let mut moved = fixture
        .connection
        .query("SELECT value FROM moved")
        .unwrap()
        .unwrap();
    assert!(matches!(moved.step().unwrap(), StepResult::Row));
    assert_eq!(moved.row().unwrap().get_value(0).as_int(), Some(9));
    drop(moved);
    let mut peer_moved = peer.query("SELECT value FROM moved").unwrap().unwrap();
    assert!(matches!(peer_moved.step().unwrap(), StepResult::Row));
    assert_eq!(peer_moved.row().unwrap().get_value(0).as_int(), Some(9));
    drop(peer_moved);
    fixture.connection.execute("VACUUM").unwrap();
}

#[test]
fn failed_vacuum_reset_can_resume_after_its_physical_io_finishes() {
    let fixture = Fixture::new("NORMAL");
    fixture.io.record.lock().unwrap().pending_writes = Some(VecDeque::new());
    let mut statement = fixture.connection.query("VACUUM").unwrap().unwrap();
    for _ in 0..1000 {
        assert!(matches!(statement.step().unwrap(), StepResult::IO));
        if fixture
            .io
            .record
            .lock()
            .unwrap()
            .pending_writes
            .as_ref()
            .unwrap()
            .len()
            == 2
        {
            break;
        }
        fixture.io.step().unwrap();
    }
    fixture.io.record.lock().unwrap().step_failures = 2;
    assert!(statement.reset().is_err());
    fixture.io.step().unwrap();
    fixture.io.step().unwrap();
    fixture.io.record.lock().unwrap().pending_writes = None;
    assert!(statement.step().is_err());
    drop(statement);
    fixture.connection.execute("UPDATE a SET value=4").unwrap();
    fixture.connection.checkpoint(TRUNCATE).unwrap();
    assert_eq!(values(&fixture.connection), [4, 1]);
}

#[test]
fn refused_mvcc_journal_mode_leaves_the_wal_store_reopenable() {
    let Fixture { io, db, connection } = Fixture::new("FULL");
    let path = io.record.lock().unwrap().path.clone();
    assert_eq!(values(&connection), [1, 1]);
    let before = io.record.lock().unwrap().durable();
    let live_before = io.record.lock().unwrap().live.clone();
    assert!(connection.execute("PRAGMA journal_mode=mvcc").is_err());
    let after = io.record.lock().unwrap().durable();
    assert_eq!(after.db, before.db);
    assert_eq!(after.wal, before.wal);
    assert_eq!(io.record.lock().unwrap().live, live_before);
    drop(connection);
    drop(db);
    let reopened =
        Database::open_file_with_flags(io, &path, OpenFlags::Create, DatabaseOpts::new(), None)
            .unwrap();
    assert_eq!(values(&reopened.connect().unwrap()), [1, 1]);
}

#[test]
fn a_statement_failure_cannot_release_an_unowned_checkpoint_on_its_pager() {
    let Fixture { io, db, connection } = Fixture::new("NORMAL");
    io.record.lock().unwrap().pending_writes = Some(VecDeque::new());
    let pager = connection.get_pager();
    let passive = CheckpointMode::Passive {
        upper_bound_inclusive: None,
    };
    let pending = loop {
        match pager.checkpoint(passive, SyncMode::Full, true).unwrap() {
            IOResult::Done(_) => panic!("checkpoint completed before queued database writes"),
            IOResult::IO(completions) => {
                if io
                    .record
                    .lock()
                    .unwrap()
                    .pending_writes
                    .as_ref()
                    .unwrap()
                    .len()
                    == 2
                {
                    break completions;
                }
                io.step().unwrap();
            }
        }
    };
    let abandoned = io.record.lock().unwrap().pending_writes.take().unwrap();
    connection.execute("PRAGMA synchronous=FULL").unwrap();
    {
        let mut record = io.record.lock().unwrap();
        record.defer_wal = true;
        record.fault = SyncFault::Completion;
    }
    let mut update = connection.query("UPDATE a SET value=3").unwrap().unwrap();
    let failed = loop {
        match update.step() {
            Ok(StepResult::IO) => io.step().unwrap(),
            Ok(StepResult::Done) => break false,
            Ok(_) => {}
            Err(_) => break true,
        }
    };
    assert!(failed);
    drop(update);
    io.record.lock().unwrap().defer_wal = false;
    let other = db.connect().unwrap();
    other.wal_auto_actions_disable();
    assert!(matches!(
        other.checkpoint(PARTIAL),
        Err(turso_core::LimboError::Busy)
    ));
    drop(other);
    io.record.lock().unwrap().pending_writes = Some(abandoned);
    pending.wait(io.as_ref()).unwrap();
    loop {
        match pager.checkpoint(passive, SyncMode::Full, true).unwrap() {
            IOResult::Done(_) => break,
            IOResult::IO(completions) => completions.wait(io.as_ref()).unwrap(),
        }
    }
    io.record.lock().unwrap().pending_writes = None;
    let writer = db.connect().unwrap();
    writer.wal_auto_actions_disable();
    writer.execute("PRAGMA synchronous=FULL").unwrap();
    writer.execute("UPDATE a SET value=4").unwrap();
    writer.checkpoint(TRUNCATE).unwrap();
    assert_eq!(io.record.lock().unwrap().durable().values(), [4, 1]);
}

#[test]
fn a_failing_sibling_statement_cannot_release_a_pending_pragma_checkpoint() {
    for wal in [true, false] {
        let fixture = Fixture::new("NORMAL");
        let mut checkpoint = fixture.pending_checkpoint(wal, "PRAGMA wal_checkpoint(TRUNCATE)");
        fixture.connection.get_pager().clear_page_cache(false);
        fixture.io.read_fault.store(true, Ordering::SeqCst);
        let mut read = fixture
            .connection
            .query("SELECT value FROM a")
            .unwrap()
            .unwrap();
        let failed = loop {
            match read.step() {
                Ok(StepResult::IO | StepResult::Row) => {}
                Ok(_) => break false,
                Err(_) => break true,
            }
        };
        assert!(failed);
        drop(read);
        assert!(fixture.connection.get_pager().is_checkpointing());
        assert!(fixture.io.record.lock().unwrap().pending.is_some());
        let other = fixture.db.connect().unwrap();
        other.wal_auto_actions_disable();
        assert!(matches!(
            other.checkpoint(PARTIAL),
            Err(turso_core::LimboError::Busy)
        ));
        fixture.io.step().unwrap();
        loop {
            match checkpoint.step().unwrap() {
                StepResult::IO => fixture.io.step().unwrap(),
                StepResult::Row => {}
                _ => break,
            }
        }
        drop(checkpoint);
        other.execute("PRAGMA synchronous=FULL").unwrap();
        other.execute("UPDATE a SET value=4").unwrap();
        other.checkpoint(TRUNCATE).unwrap();
        assert_eq!(fixture.io.record.lock().unwrap().durable().values(), [4, 1]);
    }
}

#[test]
fn a_sibling_writer_rollback_leaves_a_pending_passive_checkpoint_and_its_sync_intact() {
    for wal in [true, false] {
        for explicit in [false, true] {
            let fixture = Fixture::new("NORMAL");
            let mut checkpoint = fixture.pending_checkpoint(wal, "PRAGMA wal_checkpoint(PASSIVE)");
            let syncs = fixture.io.record.lock().unwrap().wal_syncs;
            if explicit {
                fixture.connection.execute("BEGIN").unwrap();
                fixture.connection.execute("UPDATE a SET value=7").unwrap();
                fixture.connection.execute("ROLLBACK").unwrap();
            } else {
                assert!(fixture
                    .connection
                    .execute("INSERT INTO a VALUES (json('x'))")
                    .is_err());
            }
            assert!(fixture.connection.get_pager().is_checkpointing());
            assert!(fixture.io.record.lock().unwrap().pending.is_some());
            let other = fixture.db.connect().unwrap();
            other.wal_auto_actions_disable();
            assert!(matches!(
                other.checkpoint(PARTIAL),
                Err(turso_core::LimboError::Busy)
            ));
            loop {
                match checkpoint.step().unwrap() {
                    StepResult::IO => fixture.io.step().unwrap(),
                    StepResult::Row => {}
                    _ => break,
                }
            }
            drop(checkpoint);
            {
                let record = fixture.io.record.lock().unwrap();
                assert!(record.pending.is_none());
                assert_eq!(record.wal_syncs, syncs);
                assert_eq!(record.durable().values(), [1, 1]);
            }
            assert_eq!(values(&fixture.connection), [1, 1]);
            fixture.io.record.lock().unwrap().defer_wal = false;
            fixture.io.record.lock().unwrap().defer_db = false;
            other.execute("PRAGMA synchronous=FULL").unwrap();
            other.execute("UPDATE a SET value=4").unwrap();
            other.checkpoint(TRUNCATE).unwrap();
            assert_eq!(fixture.io.record.lock().unwrap().durable().values(), [4, 1]);
        }
    }
}
