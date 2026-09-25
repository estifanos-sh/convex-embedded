//! Native crash certification: the vendored engine on real files, configured as the store configures
//! it, is killed at every file operation of a commit-and-checkpoint workload and reopened.
//!
//! A child process runs the workload and acknowledges a transaction only after it is durable (a
//! FULL commit, or a NORMAL commit followed by the WAL fence). The parent reopens what the dead
//! child left and requires three things: every acknowledged transaction is present, the rows form
//! one gapless prefix whose counter agrees (a transaction is all or nothing), and the store accepts
//! and checkpoints a later write. A process kill preserves what reached the OS; power loss, where
//! only synced bytes survive, is modelled byte-for-byte by `wal.rs`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use storage::testkit::Scratch;
use turso_core::io::{FileId, FileSyncType};
use turso_core::{
    Buffer, CheckpointMode, Clock, Completion, Connection, Database, DatabaseOpts, File,
    MonotonicInstant, OpenFlags, PlatformIO, Result, WallClockInstant, IO,
};

const TRUNCATE: CheckpointMode = CheckpointMode::Truncate {
    upper_bound_inclusive: None,
};
const PASSIVE: CheckpointMode = CheckpointMode::Passive {
    upper_bound_inclusive: None,
};

/// Aborts the process at the `kill`th write, sync, or truncate of the store's files, before the
/// operation reaches the OS. Without a kill it counts them.
struct KillIo {
    inner: Arc<dyn IO>,
    operations: Arc<AtomicUsize>,
    kill: Option<usize>,
    /// Where each file's bytes are copied when a sync of it completes: what power loss keeps.
    synced: PathBuf,
}

impl KillIo {
    fn tick(&self, what: &str) {
        let at = self.operations.fetch_add(1, Ordering::SeqCst);
        if std::env::var_os("CRASH_TRACE").is_some() {
            eprintln!("op {at}: {what}");
        }
        if self.kill == Some(at) {
            std::process::abort();
        }
    }
}

impl Clock for KillIo {
    fn current_time_monotonic(&self) -> MonotonicInstant {
        self.inner.current_time_monotonic()
    }

    fn current_time_wall_clock(&self) -> WallClockInstant {
        self.inner.current_time_wall_clock()
    }
}

impl IO for KillIo {
    fn open_file(&self, path: &str, flags: OpenFlags, direct: bool) -> Result<Arc<dyn File>> {
        Ok(Arc::new(KillFile {
            inner: self.inner.open_file(path, flags, direct)?,
            io: KillIo {
                inner: self.inner.clone(),
                operations: self.operations.clone(),
                kill: self.kill,
                synced: self.synced.clone(),
            },
            path: PathBuf::from(path),
        }))
    }

    fn remove_file(&self, path: &str) -> Result<()> {
        self.inner.remove_file(path)
    }

    fn file_id(&self, path: &str) -> Result<FileId> {
        self.inner.file_id(path)
    }

    fn step(&self) -> Result<()> {
        self.inner.step()
    }
}

struct KillFile {
    inner: Arc<dyn File>,
    io: KillIo,
    path: PathBuf,
}

impl KillFile {
    fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }
}

impl File for KillFile {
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
        self.io
            .tick(&format!("pwrite {} @{pos} +{}", self.name(), buffer.len()));
        self.inner.pwrite(pos, buffer, completion)
    }

    fn pwritev(
        &self,
        pos: u64,
        buffers: Vec<Arc<Buffer>>,
        completion: Completion,
    ) -> Result<Completion> {
        self.io.tick(&format!(
            "pwritev {} @{pos} x{}",
            self.name(),
            buffers.len()
        ));
        self.inner.pwritev(pos, buffers, completion)
    }

    fn sync(&self, completion: Completion, kind: FileSyncType) -> Result<Completion> {
        self.io.tick(&format!("sync {}", self.name()));
        let completion = self.inner.sync(completion, kind)?;
        assert!(
            completion.finished(),
            "a native sync completes before it returns"
        );
        fs::copy(
            &self.path,
            self.io.synced.join(self.path.file_name().unwrap()),
        )
        .unwrap();
        Ok(completion)
    }

    fn size(&self) -> Result<u64> {
        self.inner.size()
    }

    fn truncate(&self, len: u64, completion: Completion) -> Result<Completion> {
        self.io.tick(&format!("truncate {} to {len}", self.name()));
        self.inner.truncate(len, completion)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Durability {
    /// `synchronous=FULL`: a commit is durable when it returns.
    Full,
    /// The store's configuration: `synchronous=NORMAL`, durable at the WAL fence.
    Fence,
}

/// One named crash workload; the OPFS sweep in the browser lane (`tests/browser/durability.ts`)
/// runs the same names with the same parameters.
#[derive(Clone, Copy, Debug)]
struct Workload {
    durability: Durability,
    commits: i64,
    /// A checkpoint every `every` commits, alternating TRUNCATE and PASSIVE.
    every: i64,
    shape: Shape,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Plain,
    /// Every third checkpoint is followed by VACUUM.
    Vacuum,
    /// As `Vacuum`, and a table and index older than `t` and `c` are dropped before the first
    /// VACUUM, so VACUUM moves the surviving roots and rewrites their schema rows.
    Rearrange,
    /// Checkpoints run as the store runs them, `PRAGMA wal_checkpoint`, and each is first
    /// abandoned by a statement reset after its first step and then run again.
    Cancel,
    /// Every commit is followed by a `journal_mode` change to MVCC, which this build refuses.
    Refuse,
    /// Every odd commit is left unfenced, so the checkpoint after it meets its WAL frames unsynced.
    Loose,
}

impl Shape {
    fn vacuum(self) -> bool {
        matches!(self, Self::Vacuum | Self::Rearrange)
    }
}

impl Workload {
    fn named(name: &str) -> Self {
        let (durability, commits, every, shape) = match name {
            "fence" => (Durability::Fence, 16, 3, Shape::Plain),
            "full" => (Durability::Full, 16, 3, Shape::Plain),
            "vacuum" => (Durability::Fence, 18, 2, Shape::Vacuum),
            "cancel" => (Durability::Fence, 12, 2, Shape::Cancel),
            "rearrange" => (Durability::Fence, 12, 2, Shape::Rearrange),
            "async" => (Durability::Fence, 400, 7, Shape::Plain),
            "refuse" => (Durability::Fence, 9, 3, Shape::Refuse),
            "loose" => (Durability::Fence, 12, 1, Shape::Loose),
            other => panic!("no crash workload {other}"),
        };
        Self {
            durability,
            commits,
            every,
            shape,
        }
    }
}

fn open(io: Arc<dyn IO>, path: &Path, vacuum: bool) -> (Arc<Database>, Arc<Connection>) {
    let db = Database::open_file_with_flags(
        io,
        path.to_str().unwrap(),
        OpenFlags::Create,
        DatabaseOpts::new().with_vacuum(vacuum),
        None,
    )
    .unwrap();
    let connection = db.connect().unwrap();
    connection.wal_auto_actions_disable();
    for pragma in [
        "PRAGMA journal_mode = WAL",
        "PRAGMA synchronous = NORMAL",
        "PRAGMA cache_size = -16384",
        "PRAGMA temp_store = MEMORY",
        "PRAGMA locking_mode = EXCLUSIVE",
    ] {
        connection.execute(pragma).unwrap();
    }
    (db, connection)
}

fn scalar(connection: &Arc<Connection>, sql: &str) -> i64 {
    let mut statement = connection.query(sql).unwrap().unwrap();
    let rows = statement.run_collect_rows().unwrap();
    rows.first()
        .and_then(|row| row.first())
        .and_then(turso_core::Value::as_int)
        .unwrap_or(0)
}

fn rows(connection: &Arc<Connection>, sql: &str) -> Vec<Vec<turso_core::Value>> {
    connection
        .query(sql)
        .unwrap()
        .unwrap()
        .run_collect_rows()
        .unwrap()
}

/// The engine's integrity check agrees; every schema root is a distinct live page; and each index
/// yields exactly the table's rows projected to its key, in key order.
fn coherent(connection: &Arc<Connection>, label: &str) {
    let check = rows(connection, "PRAGMA integrity_check");
    assert_eq!(
        check,
        vec![vec![turso_core::Value::build_text("ok")]],
        "{label}: integrity check"
    );
    let pages = scalar(connection, "PRAGMA page_count");
    let schema = rows(
        connection,
        "SELECT type, name, tbl_name, rootpage, sql FROM sqlite_master WHERE rootpage > 0",
    );
    let mut roots: Vec<i64> = schema.iter().map(|row| row[3].as_int().unwrap()).collect();
    roots.sort_unstable();
    assert!(
        roots.windows(2).all(|pair| pair[0] < pair[1])
            && roots.iter().all(|root| (2..=pages).contains(root)),
        "{label}: schema roots {roots:?} are not distinct live pages of {pages}"
    );
    for row in schema.iter().filter(|row| row[0].to_string() == "index") {
        let Some(sql) = row
            .get(4)
            .map(ToString::to_string)
            .filter(|sql| sql.contains('('))
        else {
            continue;
        };
        let table = row[2].to_string();
        let key = &sql[sql.find('(').unwrap() + 1..sql.rfind(')').unwrap()];
        let indexed = rows(
            connection,
            &format!("SELECT {key}, rowid FROM {table} ORDER BY {key}, rowid"),
        );
        let mut scanned = rows(connection, &format!("SELECT {key}, rowid FROM {table}"));
        scanned.sort();
        assert_eq!(
            indexed, scanned,
            "{label}: index {} diverges from {table}",
            row[1]
        );
    }
}

fn schema(connection: &Arc<Connection>) {
    connection
        .execute("CREATE TABLE IF NOT EXISTS t (k INTEGER PRIMARY KEY, pad TEXT)")
        .unwrap();
    connection
        .execute("CREATE TABLE IF NOT EXISTS c (id INTEGER PRIMARY KEY, n INTEGER)")
        .unwrap();
    connection
        .execute("INSERT OR IGNORE INTO c VALUES (1, 0)")
        .unwrap();
}

/// The child: runs the workload, acknowledging each durable transaction on a synced side file.
fn child(dir: &Path, workload: Workload, kill: Option<usize>) {
    let operations = Arc::new(AtomicUsize::new(0));
    let synced = dir.join("synced");
    fs::create_dir_all(&synced).unwrap();
    let io: Arc<dyn IO> = Arc::new(KillIo {
        inner: Arc::new(PlatformIO::new().unwrap()),
        operations: operations.clone(),
        kill,
        synced,
    });
    let (_db, connection) = open(io, &dir.join("store.db"), workload.shape.vacuum());
    if workload.durability == Durability::Full {
        connection.execute("PRAGMA synchronous = FULL").unwrap();
    }
    if workload.shape == Shape::Rearrange
        && scalar(&connection, "SELECT COUNT(*) FROM sqlite_master") == 0
    {
        connection
            .execute("CREATE TABLE s (k INTEGER PRIMARY KEY, pad TEXT)")
            .unwrap();
        connection.execute("CREATE INDEX s_pad ON s (pad)").unwrap();
        for key in 0..40 {
            connection
                .execute(format!(
                    "INSERT INTO s VALUES ({key}, '{}')",
                    "s".repeat(900)
                ))
                .unwrap();
        }
    }
    schema(&connection);
    connection.wal_sync().unwrap();
    let mut acks = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("acks"))
        .unwrap();
    let start = scalar(&connection, "SELECT COALESCE(MAX(k), 0) FROM t") + 1;
    let mut checkpoints = 0;
    for key in start..start + workload.commits {
        let pad = "x".repeat(300 + usize::try_from(key * 211 % 2_600).unwrap());
        connection.execute("BEGIN").unwrap();
        connection
            .execute(format!("INSERT INTO t VALUES ({key}, '{pad}')"))
            .unwrap();
        connection
            .execute(format!("UPDATE c SET n = {key} WHERE id = 1"))
            .unwrap();
        connection.execute("COMMIT").unwrap();
        if workload.shape != Shape::Loose || key % 2 == 0 {
            if matches!(workload.durability, Durability::Fence) {
                connection.wal_sync().unwrap();
            }
            // One write call per line: `writeln!` issues the digits and the newline separately,
            // and a kill between them leaves a fragment the next child's first ack is appended to.
            acks.write_all(format!("{key}\n").as_bytes()).unwrap();
            acks.sync_all().unwrap();
        }
        if workload.shape == Shape::Refuse {
            let before = operations.load(Ordering::SeqCst);
            assert!(connection.execute("PRAGMA journal_mode = mvcc").is_err());
            assert_eq!(operations.load(Ordering::SeqCst), before);
        }
        if key % workload.every == 0 {
            checkpoints += 1;
            let mode = if checkpoints % 2 == 0 {
                PASSIVE
            } else {
                TRUNCATE
            };
            if workload.shape == Shape::Cancel {
                let sql = if mode == PASSIVE {
                    "PRAGMA wal_checkpoint(PASSIVE)"
                } else {
                    "PRAGMA wal_checkpoint(TRUNCATE)"
                };
                let mut statement = connection.query(sql).unwrap().unwrap();
                statement.step().unwrap();
                statement.reset().unwrap();
                statement.run_collect_rows().unwrap();
            } else {
                connection.checkpoint(mode).unwrap();
            }
            if workload.shape.vacuum() && checkpoints % 3 == 0 {
                if workload.shape == Shape::Rearrange {
                    connection.execute("DROP TABLE IF EXISTS s").unwrap();
                    connection
                        .execute("CREATE INDEX IF NOT EXISTS t_pad ON t (pad)")
                        .unwrap();
                }
                connection.execute("VACUUM").unwrap();
            }
        }
    }
    fs::write(
        dir.join("operations"),
        operations.load(Ordering::SeqCst).to_string(),
    )
    .unwrap();
}

#[test]
fn crash_child() {
    let Ok(dir) = std::env::var("CRASH_DIR") else {
        return;
    };
    let kill = std::env::var("CRASH_KILL")
        .ok()
        .map(|at| at.parse().unwrap());
    let workload = Workload::named(&std::env::var("CRASH_WORKLOAD").unwrap());
    child(Path::new(&dir), workload, kill);
    std::process::exit(0);
}

fn spawn(dir: &Path, name: &str, kill: Option<usize>) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    // A killed child drops nothing, so the engine's own temporaries (VACUUM's copy, a temp store)
    // stay where it made them: inside the directory the parent owns.
    let temporaries = dir.join("tmp");
    fs::create_dir_all(&temporaries).unwrap();
    command
        .args([
            "crash::crash_child",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("CRASH_DIR", dir)
        .env("TMPDIR", &temporaries)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(at) = kill {
        command.env("CRASH_KILL", at.to_string());
    }
    command.env("CRASH_WORKLOAD", name);
    command
}

/// Every child resumes past the recovered maximum, so the acknowledgements only ever increase; a
/// line that breaks that order is a torn ack, not a lost commit.
fn acknowledged(dir: &Path) -> i64 {
    let acks: Vec<i64> = fs::read_to_string(dir.join("acks"))
        .unwrap_or_default()
        .split_terminator('\n')
        .map(|line| line.parse().unwrap())
        .collect();
    assert!(
        acks.windows(2).all(|pair| pair[0] < pair[1]),
        "the ack file is torn or out of order"
    );
    acks.last().copied().unwrap_or(0)
}

/// Reopen what a dead child left and check it; then write, checkpoint, and reopen again.
fn certify(dir: &Path, workload: Workload, label: &str) -> i64 {
    let acked = acknowledged(dir);
    let path = dir.join("store.db");
    let rows = {
        let (_db, connection) = open(
            Arc::new(PlatformIO::new().unwrap()),
            &path,
            workload.shape.vacuum(),
        );
        let tables = scalar(
            &connection,
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('t', 'c')",
        );
        let (count, max, counter) = if tables == 2 {
            (
                scalar(&connection, "SELECT COUNT(*) FROM t"),
                scalar(&connection, "SELECT COALESCE(MAX(k), 0) FROM t"),
                scalar(
                    &connection,
                    "SELECT COALESCE((SELECT n FROM c WHERE id = 1), 0)",
                ),
            )
        } else {
            (0, 0, 0)
        };
        if workload.shape.vacuum() {
            coherent(&connection, label);
        }
        assert_eq!(
            rows(&connection, "PRAGMA journal_mode"),
            vec![vec![turso_core::Value::build_text("wal")]],
            "{label}: journal mode"
        );
        schema(&connection);
        assert_eq!(count, max, "{label}: rows are not one gapless prefix");
        assert_eq!(counter, max, "{label}: a transaction landed in part");
        assert!(
            max >= acked,
            "{label}: acknowledged {acked} but recovered {max}"
        );
        connection.execute("BEGIN").unwrap();
        connection
            .execute(format!("INSERT INTO t VALUES ({}, 'after')", max + 1))
            .unwrap();
        connection
            .execute(format!("UPDATE c SET n = {} WHERE id = 1", max + 1))
            .unwrap();
        connection.execute("COMMIT").unwrap();
        connection.wal_sync().unwrap();
        connection.checkpoint(TRUNCATE).unwrap();
        max
    };
    let (_db, connection) = open(
        Arc::new(PlatformIO::new().unwrap()),
        &path,
        workload.shape.vacuum(),
    );
    if workload.shape.vacuum() {
        coherent(&connection, label);
    }
    assert_eq!(
        scalar(&connection, "SELECT COUNT(*) FROM t"),
        rows + 1,
        "{label}: the write after recovery did not survive a reopen"
    );
    rows
}

/// Every write, sync, and truncate the workload issues is a kill point.
fn sweep(label: &str) -> (usize, usize) {
    let workload = Workload::named(label);
    let scratch = Scratch::new();
    let base = scratch.dir();
    assert!(spawn(base, label, None).status().unwrap().success());
    let total: usize = fs::read_to_string(base.join("operations"))
        .unwrap()
        .parse()
        .unwrap();
    drop(scratch);
    let stride = usize::try_from(
        std::env::var("CRASH_STRIDE")
            .ok()
            .and_then(|stride| stride.parse().ok())
            .unwrap_or(1_u32),
    )
    .unwrap();
    let mut killed = 0;
    for at in (0..total).step_by(stride) {
        let scratch = Scratch::new();
        let dir = scratch.dir();
        let status = spawn(dir, label, Some(at)).status().unwrap();
        assert!(
            !status.success(),
            "{label}: kill point {at} of {total} did not fire"
        );
        certify(dir, workload, &format!("{label} cut {at}/{total}"));
        let power = dir.join("power");
        fs::create_dir_all(&power).unwrap();
        fs::copy(dir.join("acks"), power.join("acks")).ok();
        for name in ["store.db", "store.db-wal"] {
            if dir.join(name).exists() {
                let synced = dir.join("synced").join(name);
                if synced.exists() {
                    fs::copy(synced, power.join(name)).unwrap();
                } else {
                    fs::File::create(power.join(name)).unwrap();
                }
            }
        }
        certify(&power, workload, &format!("{label} power cut {at}/{total}"));
        killed += 1;
    }
    (total, killed)
}

#[test]
fn a_fenced_store_survives_a_kill_at_every_file_operation() {
    let (total, killed) = sweep("fence");
    eprintln!("fence: {killed} kills over {total} file operations");
    assert!(killed > 0);
}

#[test]
fn a_full_store_survives_a_kill_at_every_file_operation() {
    let (total, killed) = sweep("full");
    eprintln!("full: {killed} kills over {total} file operations");
    assert!(killed > 0);
}

#[test]
fn a_vacuumed_store_survives_a_kill_at_every_file_operation() {
    let (total, killed) = sweep("vacuum");
    eprintln!("vacuum: {killed} kills over {total} file operations");
    assert!(killed > 0);
}

#[test]
fn a_store_whose_checkpoints_are_cancelled_survives_a_kill_at_every_file_operation() {
    let (total, killed) = sweep("cancel");
    eprintln!("cancel: {killed} kills over {total} file operations");
    assert!(killed > 0);
}

#[test]
fn a_store_whose_vacuum_moves_its_roots_survives_a_kill_at_every_file_operation() {
    let (total, killed) = sweep("rearrange");
    eprintln!("rearrange: {killed} kills over {total} file operations");
    assert!(killed > 0);
}

/// Kills from outside at arbitrary moments, including mid-syscall, over a longer workload.
#[test]
fn a_store_survives_asynchronous_kills() {
    let workload = Workload::named("async");
    let rounds: u64 = std::env::var("CRASH_ROUNDS")
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(24);
    let scratch = Scratch::new();
    let dir = scratch.dir();
    let mut recovered = 0;
    for round in 0..rounds {
        let mut child = spawn(dir, "async", None).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(5 + round * 37 % 90));
        child.kill().unwrap();
        child.wait().unwrap();
        if std::env::var_os("CRASH_KEEP").is_some() {
            let kept = dir.with_extension(format!("round{round}"));
            fs::create_dir_all(&kept).unwrap();
            for name in ["store.db", "store.db-wal", "acks"] {
                if dir.join(name).exists() {
                    fs::copy(dir.join(name), kept.join(name)).unwrap();
                }
            }
            eprintln!("kept {}", kept.display());
        }
        recovered = certify(dir, workload, &format!("async round {round}"));
    }
    eprintln!("async: {rounds} kills, {recovered} rows recovered at the end");
}

#[test]
fn a_store_whose_commits_reach_their_checkpoints_unfenced_survives_a_kill_at_every_file_operation()
{
    let (total, killed) = sweep("loose");
    eprintln!("loose: {killed} kills over {total} file operations");
    assert!(killed > 0);
}

#[test]
fn a_store_that_refuses_mvcc_survives_a_kill_at_every_file_operation() {
    let (total, killed) = sweep("refuse");
    eprintln!("refuse: {killed} kills over {total} file operations");
    assert!(killed > 0);
}

#[test]
fn coherence_refuses_an_index_that_lost_its_entries() {
    let scratch = Scratch::new();
    let dir = scratch.dir();
    let path = dir.join("store.db");
    let (root, size) = {
        let (_db, connection) = open(Arc::new(PlatformIO::new().unwrap()), &path, true);
        schema(&connection);
        connection.execute("CREATE INDEX t_pad ON t (pad)").unwrap();
        for key in 1..=20 {
            connection
                .execute(format!("INSERT INTO t VALUES ({key}, 'p{key}')"))
                .unwrap();
        }
        connection.checkpoint(TRUNCATE).unwrap();
        coherent(&connection, "intact");
        (
            scalar(
                &connection,
                "SELECT rootpage FROM sqlite_master WHERE name = 't_pad'",
            ),
            scalar(&connection, "PRAGMA page_size"),
        )
    };
    let mut bytes = fs::read(&path).unwrap();
    let cells = usize::try_from((root - 1) * size + 3).unwrap();
    bytes[cells..cells + 2].fill(0);
    fs::write(&path, bytes).unwrap();
    let (_db, connection) = open(Arc::new(PlatformIO::new().unwrap()), &path, true);
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        coherent(&connection, "cut");
    }));
    drop(connection);
    assert!(refused.is_err());
}

#[test]
fn a_torn_ack_file_is_refused_rather_than_read_as_a_larger_ack() {
    let scratch = Scratch::new();
    let dir = scratch.dir();
    fs::write(dir.join("acks"), "36\n3739\n40\n").unwrap();
    let torn = std::panic::catch_unwind(|| acknowledged(dir));
    assert!(torn.is_err());
}

#[test]
fn crash_certify_dir() {
    let Ok(dir) = std::env::var("CRASH_CERTIFY_DIR") else {
        return;
    };
    eprintln!(
        "recovered {}",
        certify(Path::new(&dir), Workload::named("fence"), "probe")
    );
}
