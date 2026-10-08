//! Faults outside a power cut: a fold that fails after a commit's frame landed, a log write that
//! lands and reports failure, files a crash left between a publish and its deletes, and a pool
//! slot whose header never reached storage.

use std::ops::Bound;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use lsm::{Batch, Engine, Error, File, Io, MemoryIo, Order, PoolIo};

const MIB: usize = 1024 * 1024;

fn big(engine: &Engine, from: u32, count: u32, durable: bool) -> Result<(), Error> {
    for index in from..from + count {
        let mut batch = Batch::new();
        batch.write(format!("k{index:08}").into_bytes(), vec![b'v'; MIB]);
        engine.commit(batch, durable)?;
    }
    Ok(())
}

fn keys(engine: &Engine) -> usize {
    engine
        .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)
        .expect("scan")
        .len()
}

#[test]
fn a_commit_answers_committed_when_the_fold_it_triggers_fails() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    big(&engine, 0, 7, false).expect("below the fold bound");
    assert!(engine.maintenance().read().expect("read").log < 8 * MIB as u64);
    io.fail_writes_after(1);
    assert_eq!(
        big(&engine, 7, 1, true),
        Ok(()),
        "a commit whose frame landed and synced reported the fold's failure"
    );
    assert_eq!(
        engine
            .read(b"k00000007")
            .expect("read")
            .map(|value| value.len()),
        Some(MIB)
    );
    assert!(
        engine.maintenance().drain().is_err(),
        "the fold's failure never surfaced"
    );
    io.heal();
    engine
        .maintenance()
        .drain()
        .expect("a fold once writes succeed again");
    assert_eq!(engine.maintenance().read().expect("read").log, 0);
    drop(engine);
    let reopened = Engine::open(Arc::clone(&io) as _, "store").expect("reopen");
    assert_eq!(keys(&reopened), 8);
}

/// Files whose writes to the log land and then report failure while `failing`, as an OPFS write
/// that reports a short or overreported count after its bytes reached the file.
struct Landing {
    memory: MemoryIo,
    failing: Arc<AtomicBool>,
}

struct LandingFile {
    file: Arc<dyn File>,
    log: bool,
    failing: Arc<AtomicBool>,
}

impl Io for Landing {
    fn open(&self, name: &str) -> Result<Arc<dyn File>, Error> {
        Ok(Arc::new(LandingFile {
            file: Io::open(&self.memory, name)?,
            log: name.contains(".log."),
            failing: Arc::clone(&self.failing),
        }))
    }

    fn delete(&self, name: &str) -> Result<(), Error> {
        Io::delete(&self.memory, name)
    }

    fn has(&self, name: &str) -> Result<bool, Error> {
        Io::has(&self.memory, name)
    }

    fn names(&self) -> Result<Vec<String>, Error> {
        Io::names(&self.memory)
    }
}

impl File for LandingFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error> {
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), Error> {
        self.file.write(at, bytes)?;
        if self.log && self.failing.swap(false, Ordering::Relaxed) {
            return Err(Error::Io {
                file: "log".to_owned(),
                detail: "the write landed and reported failure".to_owned(),
            });
        }
        Ok(())
    }

    fn sync(&self) -> Result<(), Error> {
        self.file.sync()
    }

    fn size(&self) -> Result<u64, Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        self.file.truncate(size)
    }
}

/// Law: a commit whose log write fails may have landed, so the engine cuts its frame from the
/// log and answers `Withdrawn`, not a plain failure: the commit is not applied, the engine keeps
/// committing, and neither a later sync nor a reopen brings the frame back.
#[test]
fn a_log_write_that_lands_and_fails_is_cut_and_the_engine_keeps_committing() {
    let failing = Arc::new(AtomicBool::new(false));
    let io = Arc::new(Landing {
        memory: MemoryIo::new(),
        failing: Arc::clone(&failing),
    });
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    let mut first = Batch::new();
    first.write(b"acknowledged".to_vec(), b"v".to_vec());
    engine.commit(first, true).expect("first commit");
    failing.store(true, Ordering::Relaxed);
    let mut doubtful = Batch::new();
    doubtful.write(b"doubtful".to_vec(), vec![b'd'; 4096]);
    assert_eq!(engine.commit(doubtful, false), Err(Error::Withdrawn));
    assert_eq!(engine.read(b"doubtful"), Ok(None));
    engine.flush().expect("a sync after the cut");
    let mut later = Batch::new();
    later.write(b"later".to_vec(), b"v".to_vec());
    engine.commit(later, true).expect("a later commit");
    drop(engine);
    let reopened = Engine::open(Arc::clone(&io) as _, "store").expect("reopen");
    assert!(reopened.read(b"acknowledged").expect("read").is_some());
    assert!(reopened.read(b"later").expect("read").is_some());
    assert_eq!(
        reopened.read(b"doubtful"),
        Ok(None),
        "a withdrawn commit came back after a sync"
    );
}

/// Files over a pool whose deletes fail while `failing`, as if the worker died between a
/// manifest's publish and the deletes of what it retired.
struct Crashing {
    pool: PoolIo,
    failing: AtomicBool,
}

impl Io for Crashing {
    fn open(&self, name: &str) -> Result<Arc<dyn File>, Error> {
        self.pool.open(name)
    }

    fn delete(&self, name: &str) -> Result<(), Error> {
        if self.failing.load(Ordering::Relaxed) {
            return Err(Error::Io {
                file: name.to_owned(),
                detail: "the worker died before this delete".to_owned(),
            });
        }
        self.pool.delete(name)
    }

    fn has(&self, name: &str) -> Result<bool, Error> {
        self.pool.has(name)
    }

    fn names(&self) -> Result<Vec<String>, Error> {
        self.pool.names()
    }
}

fn pooled(memory: &MemoryIo, failing: bool) -> Arc<Crashing> {
    let slots = (0..12)
        .map(|slot| memory.open(&format!("pool-{slot}")).expect("slot"))
        .collect();
    Arc::new(Crashing {
        pool: PoolIo::open(slots).expect("pool"),
        failing: AtomicBool::new(failing),
    })
}

#[test]
fn files_a_crash_left_between_a_publish_and_its_deletes_are_collected_at_open() {
    let memory = MemoryIo::new();
    for round in 0..20u8 {
        let files = pooled(&memory, false);
        let engine = Engine::open(Arc::clone(&files) as _, "store")
            .unwrap_or_else(|error| panic!("open after {round} crashes: {error}"));
        let mut held = files.names().expect("names");
        let mut kept = engine.files().expect("files");
        held.sort();
        kept.sort();
        assert_eq!(
            held, kept,
            "after {round} rounds the pool holds files the engine does not"
        );
        let crash = round % 2 == 0;
        files.failing.store(crash, Ordering::Relaxed);
        let mut batch = Batch::new();
        batch.write(vec![b'k', round], vec![round; 64]);
        engine.commit(batch, true).expect("commit");
        assert_eq!(
            engine.maintenance().drain().is_err(),
            crash,
            "a fold whose deletes fail reported success, or one whose deletes succeeded failed"
        );
    }
    let files = pooled(&memory, false);
    let engine = Engine::open(Arc::clone(&files) as _, "store").expect("open after 20 rounds");
    let mut held = files.names().expect("names");
    let mut kept = engine.files().expect("files");
    held.sort();
    kept.sort();
    assert_eq!(held, kept, "the pool holds files the engine does not");
    let mut batch = Batch::new();
    batch.write(b"later".to_vec(), b"work".to_vec());
    engine.commit(batch, true).expect("later commit");
    engine
        .maintenance()
        .drain()
        .expect("a later fold finds a free slot");
    assert_eq!(keys(&engine), 21);
}

#[test]
fn a_pool_slot_holding_zeros_where_its_header_should_be_is_free() {
    let memory = MemoryIo::new();
    let torn = memory.open("pool-3").expect("slot");
    torn.write(0, &[0; 8192]).expect("zeros");
    let slots = (0..12)
        .map(|slot| memory.open(&format!("pool-{slot}")).expect("slot"))
        .collect();
    let files = Arc::new(PoolIo::open(slots).expect("a zeroed header is a free slot"));
    let engine = Engine::open(files, "store").expect("open");
    let mut batch = Batch::new();
    batch.write(b"k".to_vec(), b"v".to_vec());
    engine.commit(batch, true).expect("commit");
    engine.maintenance().drain().expect("drain");
}

type Model = Vec<(Vec<u8>, Vec<u8>)>;

/// A store whose next fold also merges: two equal segments, and a log one write short of its
/// fold bound.
fn primed(io: &Arc<MemoryIo>) -> (Engine, Model) {
    let engine = Engine::open(Arc::clone(io) as _, "store").expect("open");
    let mut model = std::collections::BTreeMap::new();
    let mut put = |engine: &Engine, index: u32, size: usize| {
        let (key, value) = (format!("k{index:08}").into_bytes(), vec![b'v'; size]);
        let mut batch = Batch::new();
        batch.write(key.clone(), value.clone());
        engine.commit(batch, false).expect("commit");
        model.insert(key, value);
    };
    for round in 0..2 {
        put(&engine, round, 64 * 1024);
        engine.maintenance().drain().expect("segment");
    }
    for index in 2..9 {
        put(&engine, index, MIB);
    }
    (engine, model.into_iter().collect())
}

#[test]
fn a_full_disk_at_any_write_of_a_fold_and_merge_leaves_the_commit_and_the_store_whole() {
    let clean = Arc::new(MemoryIo::new());
    let (engine, _) = primed(&clean);
    let before = clean.operations();
    big(&engine, 9, 1, true).expect("the triggering commit");
    let writes = clean.operations() - before;
    for spare in 0..writes {
        let io = Arc::new(MemoryIo::new());
        let (engine, mut model) = primed(&io);
        io.fail_writes_after(1 + spare);
        assert_eq!(
            big(&engine, 9, 1, true),
            Ok(()),
            "a full disk after {spare} of the fold's writes failed the commit"
        );
        model.push((format!("k{:08}", 9).into_bytes(), vec![b'v'; MIB]));
        model.sort();
        let all = |engine: &Engine| {
            engine
                .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)
                .expect("scan")
        };
        assert_eq!(
            all(&engine),
            model,
            "after {spare} writes the store reads wrong"
        );
        io.heal();
        engine
            .maintenance()
            .drain()
            .expect("a fold once space frees");
        assert_eq!(all(&engine), model);
        drop(engine);
        let reopened = Engine::open(Arc::clone(&io) as _, "store").expect("reopen");
        assert_eq!(
            all(&reopened),
            model,
            "after {spare} writes the reopened store reads wrong"
        );
    }
}

/// Files over a sixteen-slot pool whose segment writes fail while `failing`, as a full disk
/// refuses a fold after its segment took a slot.
struct Refusing {
    pool: PoolIo,
    failing: Arc<AtomicBool>,
}

struct RefusingFile {
    file: Arc<dyn File>,
    segment: bool,
    failing: Arc<AtomicBool>,
}

impl Io for Refusing {
    fn open(&self, name: &str) -> Result<Arc<dyn File>, Error> {
        Ok(Arc::new(RefusingFile {
            file: self.pool.open(name)?,
            segment: name.contains(".segment."),
            failing: Arc::clone(&self.failing),
        }))
    }

    fn delete(&self, name: &str) -> Result<(), Error> {
        self.pool.delete(name)
    }

    fn has(&self, name: &str) -> Result<bool, Error> {
        self.pool.has(name)
    }

    fn names(&self) -> Result<Vec<String>, Error> {
        self.pool.names()
    }
}

impl File for RefusingFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error> {
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), Error> {
        if self.segment && self.failing.load(Ordering::Relaxed) {
            return Err(Error::Io {
                file: "segment".to_owned(),
                detail: "the disk is full".to_owned(),
            });
        }
        self.file.write(at, bytes)
    }

    fn sync(&self) -> Result<(), Error> {
        self.file.sync()
    }

    fn size(&self) -> Result<u64, Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        self.file.truncate(size)
    }
}

/// Law: a fold that fails partway frees the slot its segment took, so failed folds never fill a
/// pool: the pool holds only what the engine keeps, and a fold succeeds once writes do.
#[test]
fn repeated_failed_folds_never_exhaust_the_pool() {
    let memory = MemoryIo::new();
    let slots = (0..16)
        .map(|slot| memory.open(&format!("pool-{slot}")).expect("slot"))
        .collect();
    let failing = Arc::new(AtomicBool::new(false));
    let files = Arc::new(Refusing {
        pool: PoolIo::open(slots).expect("pool"),
        failing: Arc::clone(&failing),
    });
    let engine = Engine::open(Arc::clone(&files) as _, "store").expect("open");
    for round in 0..40u8 {
        let mut batch = Batch::new();
        batch.write(vec![b'k', round], vec![round; 64 * 1024]);
        engine.commit(batch, true).expect("commit");
        failing.store(true, Ordering::Relaxed);
        assert!(
            engine.maintenance().drain().is_err(),
            "round {round}: the fold succeeded"
        );
        failing.store(false, Ordering::Relaxed);
        let mut held = files.names().expect("names");
        held.retain(|name| name.contains(".segment."));
        let mut kept = engine.files().expect("files");
        kept.retain(|name| name.contains(".segment."));
        held.sort();
        kept.sort();
        assert_eq!(held, kept, "round {round}: a failed fold kept a slot");
    }
    engine
        .maintenance()
        .drain()
        .expect("a fold once writes succeed");
    assert_eq!(keys(&engine), 40);
}
