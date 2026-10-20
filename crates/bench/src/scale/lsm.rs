//! `scale`: the LSM's gates.
//!
//! - The quadratics audit's eleventh item: a memtable keeps its range deletions in a persistent
//!   tree, so one more deletion copies the path it changes and a read past them visits a
//!   logarithm of them, where a list copied whole by each deletion cost every deletion before it.
//!   Each is counted on the allocator at `n` and `10n` deletions held in one memtable, and is flat
//!   when its allocations at `10n` are at most twice those at `n`.
//! - The complexity audit's B2: a deletion weighs the bytes it hides, so the tier rule merges the
//!   segments it hides bytes in. After `n` rows are written and nine in ten deleted, by key or by
//!   range, and the store closed, reopened and left idle, its segments hold at most twice the work
//!   of its live rows (each key, value and nine bytes, as the engine counts them): a run joins the
//!   one older once it reaches half its weight, so at rest every segment outweighs all newer ones
//!   twice over, the bytes they hide are under half the oldest's, and the dead bytes under the
//!   live ones. The bytes written per byte changed (a write's key and value, a deletion's keys)
//!   grow with the store's depth alone, so at `10n` they stay within twice those at `n`.
use std::ops::Bound;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use lsm::{Engine, Error, File, Io, MemoryIo, Next, Options, Order, Wake};

use crate::HEAP;

fn key(at: u32) -> Vec<u8> {
    format!("k{at:08}").into_bytes()
}

/// The allocations of one more range deletion committed, and of one scan across every range,
/// with `n` held.
fn deletions(n: u32) -> Result<(u64, u64), Error> {
    let engine = Arc::new(Engine::open(Arc::new(MemoryIo::new()), "scale")?);
    for at in 0..n {
        let mut txn = engine.transaction();
        txn.write(key(2 * at), vec![1]);
        txn.delete_range(key(2 * at + 1), key(2 * at + 2));
        txn.commit(false)?;
    }
    let (deleted, committed) = HEAP.measure(|| {
        let mut txn = engine.transaction();
        txn.delete_range(key(2 * n + 1), key(2 * n + 2));
        txn.commit(false)
    });
    committed?;
    let txn = engine.transaction();
    let (read, scanned) = HEAP.measure(|| {
        txn.visit(
            Bound::Included(&key(n)),
            Bound::Unbounded,
            Order::Asc,
            1,
            &mut |_, _| {},
        )
    });
    scanned?;
    Ok((deleted.blocks, read.blocks))
}

/// Files in memory whose writes are counted.
#[derive(Default)]
struct Counted {
    files: MemoryIo,
    written: Arc<AtomicU64>,
}

struct CountedFile {
    file: Arc<dyn File>,
    written: Arc<AtomicU64>,
}

impl Counted {
    /// The bytes every file named with `part` holds.
    fn held(&self, part: &str) -> Result<u64, Error> {
        let mut bytes = 0;
        for name in self.files.names()? {
            if name.contains(part) {
                bytes += self.files.open(&name)?.size()?;
            }
        }
        Ok(bytes)
    }
}

impl Io for Counted {
    fn open(&self, name: &str) -> Result<Arc<dyn File>, Error> {
        Ok(Arc::new(CountedFile {
            file: self.files.open(name)?,
            written: Arc::clone(&self.written),
        }))
    }

    fn delete(&self, name: &str) -> Result<(), Error> {
        self.files.delete(name)
    }

    fn has(&self, name: &str) -> Result<bool, Error> {
        self.files.has(name)
    }

    fn names(&self) -> Result<Vec<String>, Error> {
        self.files.names()
    }
}

impl File for CountedFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error> {
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), Error> {
        self.written
            .fetch_add(bytes.len() as u64, Ordering::Relaxed);
        self.file.write(at, bytes)
    }

    fn sync(&self) -> Result<(), Error> {
        self.file.sync()
    }

    fn order(&self) -> Result<(), Error> {
        self.file.order()
    }

    fn size(&self) -> Result<u64, Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        self.file.truncate(size)
    }
}

/// A backlog small enough that `n` rows fold many times and merge across levels.
const BACKLOG: u64 = 64 * 1024;
const VALUE: usize = 100;
/// Rows a commit writes or deletes.
const BATCH: u32 = 100;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Deletes {
    Keys,
    Ranges,
}

/// What a churn left: its segments' bytes at rest, the work its live rows stand for, the bytes
/// it wrote and the bytes it changed.
struct Churned {
    segments: u64,
    live: u64,
    written: u64,
    changed: u64,
}

/// Runs the step a wake asks for, as a host does: one after a commit, and every one an idle host
/// is handed until none is.
fn host(engine: &Engine, wake: Wake) -> Result<(), Error> {
    let maintenance = engine.maintenance();
    while let Next::Step { budget } = maintenance.wake(wake)? {
        maintenance.step(budget)?;
        if wake == Wake::Commit {
            break;
        }
    }
    Ok(())
}

/// Writes `n` rows, deletes nine in ten, closes, reopens and idles.
fn churn(n: u32, deletes: Deletes) -> Result<Churned, Error> {
    let io = Arc::new(Counted::default());
    let options = Options {
        backlog: BACKLOG,
        ..Options::default()
    };
    let shared: Arc<dyn Io> = Arc::clone(&io) as Arc<dyn Io>;
    let engine = Arc::new(Engine::open_with(Arc::clone(&shared), "churn", options)?);
    let mut changed = 0;
    for start in (0..n).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(n) {
            let key = key(at);
            changed += (key.len() + VALUE) as u64;
            txn.write(key, vec![(at % 251) as u8; VALUE]);
        }
        txn.commit(false)?;
        host(&engine, Wake::Commit)?;
    }
    for start in (0..n).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        let end = (start + BATCH).min(n);
        match deletes {
            Deletes::Keys => {
                for at in (start..end).filter(|at| at % 10 != 0) {
                    let key = key(at);
                    changed += key.len() as u64;
                    txn.delete(key);
                }
            }
            Deletes::Ranges => {
                for group in (start..end).step_by(10) {
                    let (lower, upper) = (key(group + 1), key(group + 10));
                    changed += (lower.len() + upper.len()) as u64;
                    txn.delete_range(lower, upper);
                }
            }
        }
        txn.commit(false)?;
        host(&engine, Wake::Commit)?;
    }
    engine.close()?;
    drop(engine);
    let engine = Engine::open_with(shared, "churn", options)?;
    host(&engine, Wake::Idle)?;
    drop(engine);
    let live = u64::from(n.div_ceil(10)) * (key(0).len() + VALUE + 9) as u64;
    Ok(Churned {
        segments: io.held(".segment.")?,
        live,
        written: io.written.load(Ordering::Relaxed),
        changed,
    })
}

/// The churn gates at `n` and `10n`: segment bytes within twice the live work at both, and bytes
/// written per byte changed (in hundredths) flat.
fn churned(n: u32) -> Result<bool, Error> {
    let mut pass = true;
    for (deletes, name) in [(Deletes::Keys, "keys"), (Deletes::Ranges, "ranges")] {
        let (small, large) = (churn(n, deletes)?, churn(10 * n, deletes)?);
        let held = small.segments <= 2 * small.live && large.segments <= 2 * large.live;
        println!(
            "{}",
            super::gate(
                "B2",
                &format!("churn {name} segment bytes"),
                "bytes",
                (u64::from(n), 10 * u64::from(n)),
                (small.segments, large.segments),
                &format!("<= 2x live ({}, {})", small.live, large.live),
                held,
            )
        );
        let amplified = |churned: &Churned| 100 * churned.written / churned.changed.max(1);
        pass &= held
            & super::flat(
                "B2",
                &format!("churn {name} written per changed"),
                "hundredths",
                u64::from(n),
                amplified(&small),
                amplified(&large),
            );
    }
    Ok(pass)
}

pub(crate) fn run() -> ExitCode {
    let (small, large) = match (deletions(1_000), deletions(10_000)) {
        (Ok(small), Ok(large)) => (small, large),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("scale: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut flat = match churned(20_000) {
        Ok(pass) => pass,
        Err(error) => {
            eprintln!("scale: {error}");
            return ExitCode::FAILURE;
        }
    };
    for (name, small, large) in [("delete", small.0, large.0), ("read", small.1, large.1)] {
        flat &= super::flat(
            11,
            &format!("ranges {name}"),
            "allocations",
            1_000,
            small,
            large,
        );
    }
    if flat {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
