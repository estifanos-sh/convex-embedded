//! Power-loss certification. Every write, truncate, and sync the store issues is journaled; a power
//! cut after any prefix of them keeps, per file, what its last sync covered plus any subset of the
//! writes and truncates issued since, applied in order. The sweep reopens the images of every cut
//! under the subset families that order faults take (none, all, each prefix, each single write
//! kept, each single write lost), and requires that each one holds every acknowledged
//! transaction, holds a prefix of transactions each whole, and accepts, fences, and checkpoints a
//! later write that survives a reopen.

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use storage::testkit::Scratch;
use storage::{testkit, ColValue, CommitOptions, DocWrite, EmbeddedStore, StoreSchema, WriteBatch};
use turso_core::io::{FileId, FileSyncType};
use turso_core::{
    Buffer, Clock, Completion, Connection, Database, DatabaseOpts, File, MemoryIO,
    MonotonicInstant, OpenFlags, Result, StepResult, WallClockInstant, IO,
};

use crate::support::vals_schema;

#[derive(Clone)]
enum Op {
    Write {
        file: String,
        pos: usize,
        bytes: Vec<u8>,
    },
    Truncate {
        file: String,
        len: usize,
    },
    Sync {
        file: String,
    },
}

impl Op {
    fn file(&self) -> &str {
        match self {
            Self::Write { file, .. } | Self::Truncate { file, .. } | Self::Sync { file } => file,
        }
    }

    fn apply(&self, files: &mut BTreeMap<String, Vec<u8>>) {
        match self {
            Self::Write { file, pos, bytes } => {
                let content = files.entry(file.clone()).or_default();
                let end = pos + bytes.len();
                content.resize(content.len().max(end), 0);
                content[*pos..end].copy_from_slice(bytes);
            }
            Self::Truncate { file, len } => {
                files.entry(file.clone()).or_default().resize(*len, 0);
            }
            Self::Sync { file } => {
                files.entry(file.clone()).or_default();
            }
        }
    }
}

/// The file operations a workload issued, in order, and the transaction each acknowledgement
/// promised as durable once the operations before it had been issued.
#[derive(Default)]
struct Journal {
    ops: Vec<Op>,
    acks: Vec<(usize, i64)>,
}

impl Journal {
    fn ack(&mut self, key: i64) {
        self.acks.push((self.ops.len(), key));
    }

    fn acked(&self, cut: usize) -> i64 {
        self.acks
            .iter()
            .filter(|(at, _)| *at <= cut)
            .map(|(_, key)| *key)
            .max()
            .unwrap_or(0)
    }

    /// The operations issued before `cut` that no later sync of their file covers.
    fn unsynced(&self, cut: usize) -> Vec<usize> {
        (0..cut)
            .filter(|&at| {
                !matches!(self.ops[at], Op::Sync { .. })
                    && !self.ops[at + 1..cut].iter().any(
                        |later| matches!(later, Op::Sync { file } if file == self.ops[at].file()),
                    )
            })
            .collect()
    }

    fn image(&self, cut: usize, lost: &HashSet<usize>) -> BTreeMap<String, Vec<u8>> {
        let mut files = BTreeMap::new();
        for (at, op) in self.ops[..cut].iter().enumerate() {
            if !lost.contains(&at) {
                op.apply(&mut files);
            }
        }
        files
    }

    /// What a power cut after the last operation keeps.
    fn durable(&self) -> BTreeMap<String, Vec<u8>> {
        let cut = self.ops.len();
        self.image(cut, &self.unsynced(cut).into_iter().collect())
    }

    /// Every cut, under every subset family of its unsynced operations: the ones `certify` has not
    /// already seen with the same acknowledgement.
    fn sweep(&self, mut certify: impl FnMut(&BTreeMap<String, Vec<u8>>, i64, &str)) -> usize {
        let mut seen = HashSet::new();
        for cut in 0..=self.ops.len() {
            let unsynced = self.unsynced(cut);
            let mut families: Vec<(String, HashSet<usize>)> = vec![
                ("kill".into(), HashSet::new()),
                ("power".into(), unsynced.iter().copied().collect()),
            ];
            for (index, &at) in unsynced.iter().enumerate() {
                families.push((
                    format!("prefix {index}"),
                    unsynced[index..].iter().copied().collect(),
                ));
                families.push((format!("lost {at}"), HashSet::from([at])));
                families.push((
                    format!("kept {at}"),
                    unsynced
                        .iter()
                        .copied()
                        .filter(|&other| other != at)
                        .collect(),
                ));
            }
            let acked = self.acked(cut);
            for (family, lost) in families {
                let image = self.image(cut, &lost);
                let mut hasher = DefaultHasher::new();
                (&image, acked).hash(&mut hasher);
                if seen.insert(hasher.finish()) {
                    certify(
                        &image,
                        acked,
                        &format!("cut {cut}/{} {family}", self.ops.len()),
                    );
                }
            }
        }
        seen.len()
    }
}

type Deferred = Box<dyn FnOnce() + Send>;

/// Journals every file operation over `MemoryIO`. A deferring IO completes each write, sync, and
/// truncate only at a later `step`, one per step, so a statement yields between them.
#[derive(Default)]
struct PowerIo {
    inner: MemoryIO,
    journal: Arc<Mutex<Journal>>,
    queue: Arc<Mutex<VecDeque<Deferred>>>,
    defer: bool,
}

impl PowerIo {
    fn new() -> Self {
        Self::default()
    }

    fn deferring() -> Self {
        Self {
            defer: true,
            ..Self::default()
        }
    }

    /// A fresh IO holding `files`, as a reboot after the cut finds them, journaled as synced.
    fn restored(files: &BTreeMap<String, Vec<u8>>) -> Arc<Self> {
        let io = Arc::new(Self::new());
        for (path, bytes) in files {
            let mut journal = io.journal.lock().unwrap();
            journal.ops.push(Op::Write {
                file: path.clone(),
                pos: 0,
                bytes: bytes.clone(),
            });
            journal.ops.push(Op::Sync { file: path.clone() });
            drop(journal);
            let file = io.inner.open_file(path, OpenFlags::Create, false).unwrap();
            if !bytes.is_empty() {
                let written = file
                    .pwrite(
                        0,
                        Arc::new(Buffer::new(bytes.clone())),
                        Completion::new_write(|_| {}),
                    )
                    .unwrap();
                io.inner.wait_for_completion(written).unwrap();
            }
        }
        io
    }
}

impl Clock for PowerIo {
    fn current_time_monotonic(&self) -> MonotonicInstant {
        self.inner.current_time_monotonic()
    }

    fn current_time_wall_clock(&self) -> WallClockInstant {
        self.inner.current_time_wall_clock()
    }
}

impl IO for PowerIo {
    fn open_file(&self, path: &str, flags: OpenFlags, direct: bool) -> Result<Arc<dyn File>> {
        Ok(Arc::new(PowerFile {
            inner: self.inner.open_file(path, flags, direct)?,
            path: path.into(),
            journal: self.journal.clone(),
            queue: self.defer.then(|| self.queue.clone()),
        }))
    }

    fn remove_file(&self, path: &str) -> Result<()> {
        self.inner.remove_file(path)
    }

    fn file_id(&self, path: &str) -> Result<FileId> {
        self.inner.file_id(path)
    }

    fn step(&self) -> Result<()> {
        let deferred = self.queue.lock().unwrap().pop_front();
        if let Some(deferred) = deferred {
            deferred();
        }
        self.inner.step()
    }
}

struct PowerFile {
    inner: Arc<dyn File>,
    path: String,
    journal: Arc<Mutex<Journal>>,
    queue: Option<Arc<Mutex<VecDeque<Deferred>>>>,
}

impl PowerFile {
    fn journal(&self, op: Op) {
        self.journal.lock().unwrap().ops.push(op);
    }

    /// Runs `operation` now, or queues it for a later step and answers `completion` pending.
    fn submit(
        &self,
        completion: Completion,
        operation: impl FnOnce(Arc<dyn File>, Completion) -> Result<Completion> + Send + 'static,
    ) -> Result<Completion> {
        let Some(queue) = &self.queue else {
            return operation(self.inner.clone(), completion);
        };
        let file = self.inner.clone();
        let pending = completion.clone();
        queue.lock().unwrap().push_back(Box::new(move || {
            drop(operation(file, pending).unwrap());
        }));
        Ok(completion)
    }
}

impl File for PowerFile {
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
        self.journal(Op::Write {
            file: self.path.clone(),
            pos: usize::try_from(pos).unwrap(),
            bytes: buffer.as_slice().to_vec(),
        });
        self.submit(completion, move |file, completion| {
            file.pwrite(pos, buffer, completion)
        })
    }

    fn sync(&self, completion: Completion, kind: FileSyncType) -> Result<Completion> {
        let journal = self.journal.clone();
        let path = self.path.clone();
        self.submit(completion, move |file, completion| {
            let completion = file.sync(completion, kind)?;
            assert!(
                completion.finished(),
                "a memory sync completes when it runs"
            );
            journal.lock().unwrap().ops.push(Op::Sync { file: path });
            Ok(completion)
        })
    }

    fn size(&self) -> Result<u64> {
        self.inner.size()
    }

    fn truncate(&self, len: u64, completion: Completion) -> Result<Completion> {
        self.journal(Op::Truncate {
            file: self.path.clone(),
            len: usize::try_from(len).unwrap(),
        });
        self.submit(completion, move |file, completion| {
            file.truncate(len, completion)
        })
    }
}

/// `vals` holds the rows and `counts` the counter, so a transaction always spans two b-trees.
fn schema() -> StoreSchema {
    let mut schema = vals_schema();
    let mut counts = schema.tables[0].clone();
    counts.name = "counts".into();
    schema.tables.push(counts);
    schema
}

fn commit(store: &EmbeddedStore, key: i64) {
    let doc = |table: &str, id: String| DocWrite {
        table: table.into(),
        id,
        data: format!(r#"{{"v":{key},"pad":"{}"}}"#, "p".repeat(700)),
        cols: vec![("v".into(), ColValue::Integer(key))],
        creation_time: 0.0,
    };
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![
                    doc("vals", format!("row-{key}")),
                    doc("counts", "count".into()),
                ],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
}

/// The transactions a reopened store holds: `count` names the last, and exactly the rows up to it
/// exist.
fn recovered(store: &EmbeddedStore, label: &str) -> i64 {
    let key = store
        .doc()
        .read("counts", "count")
        .unwrap()
        .map_or(0, |data| {
            serde_json::from_str::<serde_json::Value>(&data).unwrap()["v"]
                .as_i64()
                .unwrap()
        });
    for row in 1..=key + 1 {
        assert_eq!(
            store
                .doc()
                .read("vals", &format!("row-{row}"))
                .unwrap()
                .is_some(),
            row <= key,
            "{label}: row {row} disagrees with count {key}"
        );
    }
    key
}

/// The store's lifecycle: every commit is followed by a bounded WAL write of one to seven frames,
/// every second by the durability fence, every third by the full WAL write; close fences the rest.
fn lifecycle(io: &Arc<PowerIo>, path: &str, commits: i64) {
    let store = testkit::open_on(io.clone(), path).unwrap();
    store.setup(&schema()).unwrap();
    store.wal().fence_write().unwrap();
    for key in 1..=commits {
        commit(&store, key);
        if key % 2 == 0 {
            store.wal().fence_write().unwrap();
            io.journal.lock().unwrap().ack(key);
        }
        store
            .wal()
            .write_bounded(1 + key.unsigned_abs() % 7)
            .unwrap();
        if key % 3 == 0 {
            store.wal().write().unwrap();
        }
    }
    store.close().unwrap();
    io.journal.lock().unwrap().ack(commits);
}

/// The engine's integrity check passes on a copy of the image.
fn intact(path: &str, files: &BTreeMap<String, Vec<u8>>, label: &str) {
    let db = Database::open_file_with_flags(
        PowerIo::restored(files),
        path,
        OpenFlags::Create,
        DatabaseOpts::new().with_custom_types(true),
        None,
    )
    .unwrap_or_else(|error| panic!("{label}: the image does not open: {error}"));
    let check = db
        .connect()
        .unwrap()
        .query("PRAGMA integrity_check")
        .unwrap()
        .unwrap()
        .run_collect_rows()
        .unwrap();
    assert_eq!(
        check,
        vec![vec![turso_core::Value::build_text("ok")]],
        "{label}: integrity check"
    );
}

fn certify_store(path: &str, files: &BTreeMap<String, Vec<u8>>, acked: i64, label: &str) {
    intact(path, files, label);
    let io = PowerIo::restored(files);
    let store = testkit::open_on(io.clone(), path)
        .unwrap_or_else(|error| panic!("{label}: the image does not open: {error}"));
    store.setup(&schema()).unwrap();
    let key = recovered(&store, label);
    assert!(
        key >= acked,
        "{label}: acknowledged {acked} but recovered {key}"
    );
    commit(&store, key + 1);
    store.wal().fence_write().unwrap();
    store.wal().write().unwrap();
    store.close().unwrap();
    drop(store);
    let io = PowerIo::restored(&io.journal.lock().unwrap().durable());
    let store = testkit::open_on(io, path).unwrap();
    store.setup(&schema()).unwrap();
    assert_eq!(
        recovered(&store, label),
        key + 1,
        "{label}: the write after recovery did not survive a power cut"
    );
}

const CHECKPOINTS: [&str; 5] = [
    "PRAGMA wal_checkpoint(1)",
    "PRAGMA wal_checkpoint(PASSIVE)",
    "PRAGMA wal_checkpoint(FULL)",
    "PRAGMA wal_checkpoint(RESTART)",
    "PRAGMA wal_checkpoint(TRUNCATE)",
];

fn engine(io: Arc<PowerIo>, path: &str) -> (Arc<Database>, Arc<Connection>) {
    let db = Database::open_file_with_flags(io, path, OpenFlags::Create, DatabaseOpts::new(), None)
        .unwrap();
    let connection = db.connect().unwrap();
    connection.wal_auto_actions_disable();
    for pragma in [
        "PRAGMA journal_mode = WAL",
        "PRAGMA synchronous = NORMAL",
        "PRAGMA locking_mode = EXCLUSIVE",
        "CREATE TABLE IF NOT EXISTS t (k INTEGER PRIMARY KEY, pad TEXT)",
        "CREATE INDEX IF NOT EXISTS t_pad ON t (pad)",
        "CREATE TABLE IF NOT EXISTS c (id INTEGER PRIMARY KEY, n INTEGER)",
        "INSERT OR IGNORE INTO c VALUES (1, 0)",
    ] {
        connection.execute(pragma).unwrap();
    }
    (db, connection)
}

fn scalar(connection: &Arc<Connection>, sql: &str) -> i64 {
    connection
        .query(sql)
        .unwrap()
        .unwrap()
        .run_collect_rows()
        .unwrap()[0][0]
        .as_int()
        .unwrap()
}

fn transact(connection: &Arc<Connection>, key: i64) {
    for sql in [
        "BEGIN".to_owned(),
        format!(
            "INSERT INTO t VALUES ({key}, '{}')",
            "x".repeat(300 + usize::try_from(key * 211 % 2_600).unwrap())
        ),
        format!("UPDATE c SET n = {key} WHERE id = 1"),
        "COMMIT".to_owned(),
    ] {
        connection.execute(sql).unwrap();
    }
}

/// Every second commit is fenced, and every commit is checkpointed by the next `PRAGMA
/// wal_checkpoint` form, which is first abandoned after each count of steps it takes to finish, by
/// a reset, a drop, or an interrupt in turn. An abandoned statement must leave no checkpoint in
/// progress. Answers, per form, how many abandons found their checkpoint in progress.
fn cancelled(io: &Arc<PowerIo>, path: &str, commits: i64) -> BTreeMap<&'static str, usize> {
    let (_db, connection) = engine(io.clone(), path);
    connection.wal_sync().unwrap();
    let mut midway = BTreeMap::new();
    for key in 1..=commits {
        transact(&connection, key);
        if key % 2 == 0 {
            connection.wal_sync().unwrap();
            io.journal.lock().unwrap().ack(key);
        }
        let sql = CHECKPOINTS[usize::try_from(key).unwrap() % CHECKPOINTS.len()];
        for steps in 0.. {
            let mut statement = connection.query(sql).unwrap().unwrap();
            let finished = (0..steps).any(|_| match statement.step().unwrap() {
                StepResult::IO => {
                    io.step().unwrap();
                    false
                }
                StepResult::Row | StepResult::Done => true,
                other => panic!("{sql} stepped to {other:?}"),
            });
            if finished {
                break;
            }
            *midway.entry(sql).or_insert(0) +=
                usize::from(connection.get_pager().is_checkpointing());
            match steps % 3 {
                0 => statement.reset().unwrap(),
                1 => drop(statement),
                _ => {
                    statement.interrupt();
                    assert!(matches!(statement.step().unwrap(), StepResult::Interrupt));
                }
            }
            assert!(
                !connection.get_pager().is_checkpointing(),
                "{sql} abandoned after {steps} steps kept its checkpoint"
            );
        }
        connection.execute(sql).unwrap();
    }
    midway
}

fn certify_engine(path: &str, files: &BTreeMap<String, Vec<u8>>, acked: i64, label: &str) {
    intact(path, files, label);
    let io = PowerIo::restored(files);
    let key = {
        let (_db, connection) = engine(io.clone(), path);
        let count = scalar(&connection, "SELECT COUNT(*) FROM t");
        let key = scalar(&connection, "SELECT COALESCE(MAX(k), 0) FROM t");
        let counter = scalar(&connection, "SELECT n FROM c WHERE id = 1");
        assert_eq!(count, key, "{label}: rows are not one gapless prefix");
        assert_eq!(counter, key, "{label}: a transaction landed in part");
        assert!(
            key >= acked,
            "{label}: acknowledged {acked} but recovered {key}"
        );
        transact(&connection, key + 1);
        connection.wal_sync().unwrap();
        connection
            .execute("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        key
    };
    let (_db, connection) = engine(
        PowerIo::restored(&io.journal.lock().unwrap().durable()),
        path,
    );
    assert_eq!(
        scalar(&connection, "SELECT COUNT(*) FROM t"),
        key + 1,
        "{label}: the write after recovery did not survive a power cut"
    );
}

/// Law: from the moment a fence or close returns, every power cut keeps the transactions it
/// acknowledged, and every image, whatever unsynced writes reached the disk, holds a prefix of
/// whole transactions and accepts later work.
#[test]
fn a_fenced_store_survives_a_power_cut_at_every_file_operation() {
    let io = Arc::new(PowerIo::deferring());
    let path = Scratch::path("power.db");
    let path = path.to_str().unwrap();
    lifecycle(&io, path, 12);
    let journal = io.journal.lock().unwrap();
    assert_eq!(journal.acked(journal.ops.len()), 12);
    let images = journal.sweep(|files, acked, label| certify_store(path, files, acked, label));
    eprintln!(
        "store: {images} images over {} file operations",
        journal.ops.len()
    );
}

/// The sweep's oracle can fail: holding the image before any commit to the last acknowledgement
/// is refused.
#[test]
fn a_power_cut_image_that_lost_an_acknowledged_commit_is_refused() {
    let io = Arc::new(PowerIo::new());
    let path = Scratch::path("power.db");
    let path = path.to_str().unwrap();
    lifecycle(&io, path, 4);
    let journal = io.journal.lock().unwrap();
    let image = journal.image(0, &HashSet::new());
    let refused = std::panic::catch_unwind(|| certify_store(path, &image, 4, "control"));
    assert!(refused.is_err());
}

/// Law: a checkpoint statement abandoned at any step leaves no checkpoint in progress, and a power
/// cut at any file operation of a workload whose every checkpoint form is first abandoned keeps
/// every fenced transaction whole.
#[test]
fn abandoned_checkpoints_survive_a_power_cut_at_every_file_operation() {
    let io = Arc::new(PowerIo::deferring());
    let path = Scratch::path("power.db");
    let path = path.to_str().unwrap();
    let midway = cancelled(&io, path, 16);
    assert!(
        CHECKPOINTS
            .iter()
            .all(|sql| midway.get(sql).is_some_and(|&count| count > 0)),
        "a checkpoint form was never abandoned midway: {midway:?}"
    );
    let journal = io.journal.lock().unwrap();
    assert_eq!(journal.acked(journal.ops.len()), 16);
    let images = journal.sweep(|files, acked, label| certify_engine(path, files, acked, label));
    eprintln!(
        "engine: abandoned midway {midway:?}, {images} images over {} file operations",
        journal.ops.len()
    );
}
