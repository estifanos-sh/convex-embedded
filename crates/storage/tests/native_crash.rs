//! Native crash certification: the vendored engine on real files, configured as the store configures
//! it, is killed at every file operation of a commit-and-checkpoint workload and reopened.
//!
//! A child process runs the workload and acknowledges a transaction only after it is durable (a
//! FULL commit, or a NORMAL commit followed by the WAL fence). The parent reopens what the dead
//! child left and requires three things: every acknowledged transaction is present, the rows form
//! one gapless prefix whose counter agrees (a transaction is all or nothing), and the store accepts
//! and checkpoints a later write. A process kill preserves what reached the OS; power loss, where
//! only synced bytes survive, is modelled byte-for-byte by `wal_checkpoint.rs`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Durability {
    /// `synchronous=FULL`: a commit is durable when it returns.
    Full,
    /// The store's configuration: `synchronous=NORMAL`, durable at the WAL fence.
    Fence,
}

#[derive(Clone, Copy, Debug)]
struct Workload {
    durability: Durability,
    commits: i64,
    /// A checkpoint every `every` commits, alternating TRUNCATE and PASSIVE.
    every: i64,
    vacuum: bool,
    /// Checkpoints run as the store runs them, `PRAGMA wal_checkpoint`, and each is first
    /// abandoned by a statement reset after its first step and then run again.
    cancel: bool,
    /// A table and index older than `t` and `c` are dropped before the first VACUUM, so VACUUM
    /// moves the surviving roots and rewrites their schema rows.
    rearrange: bool,
}

impl Workload {
    fn env(&self, command: &mut Command) {
        command
            .env(
                "CRASH_DURABILITY",
                match self.durability {
                    Durability::Full => "full",
                    Durability::Fence => "fence",
                },
            )
            .env("CRASH_COMMITS", self.commits.to_string())
            .env("CRASH_EVERY", self.every.to_string())
            .env("CRASH_VACUUM", if self.vacuum { "1" } else { "0" })
            .env("CRASH_CANCEL", if self.cancel { "1" } else { "0" })
            .env("CRASH_REARRANGE", if self.rearrange { "1" } else { "0" });
    }

    fn from_env() -> Self {
        let var = |name: &str| std::env::var(name).unwrap();
        Self {
            durability: match var("CRASH_DURABILITY").as_str() {
                "full" => Durability::Full,
                _ => Durability::Fence,
            },
            commits: var("CRASH_COMMITS").parse().unwrap(),
            every: var("CRASH_EVERY").parse().unwrap(),
            vacuum: var("CRASH_VACUUM") == "1",
            cancel: var("CRASH_CANCEL") == "1",
            rearrange: var("CRASH_REARRANGE") == "1",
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
    let (_db, connection) = open(io, &dir.join("store.db"), workload.vacuum);
    if workload.durability == Durability::Full {
        connection.execute("PRAGMA synchronous = FULL").unwrap();
    }
    if workload.rearrange && scalar(&connection, "SELECT COUNT(*) FROM sqlite_master") == 0 {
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
        if matches!(workload.durability, Durability::Fence) {
            connection.wal_sync().unwrap();
        }
        writeln!(acks, "{key}").unwrap();
        acks.sync_all().unwrap();
        if key % workload.every == 0 {
            checkpoints += 1;
            let mode = if checkpoints % 2 == 0 {
                PASSIVE
            } else {
                TRUNCATE
            };
            if workload.cancel {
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
            if workload.vacuum && checkpoints % 3 == 0 {
                if workload.rearrange {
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
    child(Path::new(&dir), Workload::from_env(), kill);
    std::process::exit(0);
}

fn spawn(dir: &Path, workload: Workload, kill: Option<usize>) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["crash_child", "--exact", "--nocapture", "--test-threads=1"])
        .env("CRASH_DIR", dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(at) = kill {
        command.env("CRASH_KILL", at.to_string());
    }
    workload.env(&mut command);
    command
}

fn acknowledged(dir: &Path) -> i64 {
    fs::read_to_string(dir.join("acks"))
        .unwrap_or_default()
        .split_terminator('\n')
        .filter_map(|line| line.parse().ok())
        .max()
        .unwrap_or(0)
}

/// Reopen what a dead child left and check it; then write, checkpoint, and reopen again.
fn certify(dir: &Path, workload: Workload, label: &str) -> i64 {
    let acked = acknowledged(dir);
    let path = dir.join("store.db");
    let rows = {
        let (_db, connection) = open(Arc::new(PlatformIO::new().unwrap()), &path, workload.vacuum);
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
    let (_db, connection) = open(Arc::new(PlatformIO::new().unwrap()), &path, workload.vacuum);
    assert_eq!(
        scalar(&connection, "SELECT COUNT(*) FROM t"),
        rows + 1,
        "{label}: the write after recovery did not survive a reopen"
    );
    rows
}

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "embedded-native-crash-{label}-{}",
        uuid::Uuid::new_v4()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Every write, sync, and truncate the workload issues is a kill point.
fn sweep(workload: Workload, label: &str) -> (usize, usize) {
    let base = scratch(label);
    assert!(spawn(&base, workload, None).status().unwrap().success());
    let total: usize = fs::read_to_string(base.join("operations"))
        .unwrap()
        .parse()
        .unwrap();
    fs::remove_dir_all(&base).unwrap();
    let stride = usize::try_from(
        std::env::var("CRASH_STRIDE")
            .ok()
            .and_then(|stride| stride.parse().ok())
            .unwrap_or(1_u32),
    )
    .unwrap();
    let mut killed = 0;
    for at in (0..total).step_by(stride) {
        let dir = scratch(label);
        let status = spawn(&dir, workload, Some(at)).status().unwrap();
        assert!(
            !status.success(),
            "{label}: kill point {at} of {total} did not fire"
        );
        certify(&dir, workload, &format!("{label} cut {at}/{total}"));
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
        fs::remove_dir_all(&dir).unwrap();
    }
    (total, killed)
}

#[test]
fn a_fenced_store_survives_a_kill_at_every_file_operation() {
    let (total, killed) = sweep(
        Workload {
            durability: Durability::Fence,
            commits: 16,
            every: 3,
            vacuum: false,
            cancel: false,
            rearrange: false,
        },
        "fence",
    );
    eprintln!("fence: {killed} kills over {total} file operations");
    assert!(killed > 0);
}

#[test]
fn a_full_store_survives_a_kill_at_every_file_operation() {
    let (total, killed) = sweep(
        Workload {
            durability: Durability::Full,
            commits: 16,
            every: 3,
            vacuum: false,
            cancel: false,
            rearrange: false,
        },
        "full",
    );
    eprintln!("full: {killed} kills over {total} file operations");
    assert!(killed > 0);
}

#[test]
fn a_vacuumed_store_survives_a_kill_at_every_file_operation() {
    let (total, killed) = sweep(
        Workload {
            durability: Durability::Fence,
            commits: 18,
            every: 2,
            vacuum: true,
            cancel: false,
            rearrange: false,
        },
        "vacuum",
    );
    eprintln!("vacuum: {killed} kills over {total} file operations");
    assert!(killed > 0);
}

#[test]
fn a_store_whose_checkpoints_are_cancelled_survives_a_kill_at_every_file_operation() {
    let (total, killed) = sweep(
        Workload {
            durability: Durability::Fence,
            commits: 12,
            every: 2,
            vacuum: false,
            cancel: true,
            rearrange: false,
        },
        "cancel",
    );
    eprintln!("cancel: {killed} kills over {total} file operations");
    assert!(killed > 0);
}

#[test]
fn a_store_whose_vacuum_moves_its_roots_survives_a_kill_at_every_file_operation() {
    let (total, killed) = sweep(
        Workload {
            durability: Durability::Fence,
            commits: 12,
            every: 2,
            vacuum: true,
            cancel: false,
            rearrange: true,
        },
        "rearrange",
    );
    eprintln!("rearrange: {killed} kills over {total} file operations");
    assert!(killed > 0);
}

/// Kills from outside at arbitrary moments, including mid-syscall, over a longer workload.
#[test]
fn a_store_survives_asynchronous_kills() {
    let workload = Workload {
        durability: Durability::Fence,
        commits: 400,
        every: 7,
        vacuum: false,
        cancel: false,
        rearrange: false,
    };
    let rounds: u64 = std::env::var("CRASH_ROUNDS")
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(24);
    let dir = scratch("async");
    let mut recovered = 0;
    for round in 0..rounds {
        let mut child = spawn(&dir, workload, None).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(5 + round * 37 % 90));
        child.kill().unwrap();
        child.wait().unwrap();
        recovered = certify(&dir, workload, &format!("async round {round}"));
    }
    eprintln!("async: {rounds} kills, {recovered} rows recovered at the end");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn crash_certify_dir() {
    let Ok(dir) = std::env::var("CRASH_CERTIFY_DIR") else {
        return;
    };
    let workload = Workload {
        durability: Durability::Fence,
        commits: 0,
        every: 1,
        vacuum: false,
        cancel: false,
        rearrange: false,
    };
    eprintln!("recovered {}", certify(Path::new(&dir), workload, "probe"));
}
