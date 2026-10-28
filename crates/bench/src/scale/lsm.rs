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
//! - Deletions that hide nothing older (docs/spec/storage/segments.md, Weight): a queue pushes
//!   `n` rows and pops each from its head once a hundred wait, the pop a scan of limit one; an
//!   index churns, each of `n` updates moving one of a thousand rows' index entries (its old
//!   entry deleted, its new one written) and every ten a scan of sixteen from the index's start.
//!   Each operation also writes a row the store keeps, so it deepens with `n`.
//!   Each scan's entries stepped onto, the bytes written per byte changed, and the deletions folds
//!   and merges wrote stay within twice at `10n` what they are at `n`.
//! - A scan parses about the entries it returns: over a store of `n` and `10n` rows at rest, a
//!   scan of limit 1, 16 and 64 from a key parses entries and allocates within twice at `10n`
//!   what it does at `n`.
use std::ops::{Bound, ControlFlow};
use std::process::ExitCode;
use std::sync::Arc;

use lsm::counted::{Counted, Counts};
use lsm::{Engine, Error, Io, MemoryIo, Next, Options, Order, Wake};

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
            &mut |_, _| ControlFlow::Continue(()),
        )
    });
    scanned?;
    Ok((deleted.blocks, read.blocks))
}

/// The bytes every file of `io` named with `part` holds.
fn held(io: &dyn Io, part: &str) -> Result<u64, Error> {
    let mut bytes = 0;
    for name in io.names()? {
        if name.contains(part) {
            bytes += io.open(&name)?.size()?;
        }
    }
    Ok(bytes)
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
    let counts: &'static Counts = Box::leak(Box::default());
    let shared: Arc<dyn Io> = Arc::new(Counted::new(Arc::new(MemoryIo::new()), counts));
    let options = Options {
        backlog: BACKLOG,
        ..Options::default()
    };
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
    let engine = Engine::open_with(Arc::clone(&shared), "churn", options)?;
    host(&engine, Wake::Idle)?;
    drop(engine);
    let live = u64::from(n.div_ceil(10)) * (key(0).len() + VALUE + 9) as u64;
    Ok(Churned {
        segments: held(shared.as_ref(), ".segment.")?,
        live,
        written: counts.read().iter().map(|tally| tally.bytes).sum(),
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

/// The steps of one scan in hundredths, the bytes written per byte changed in hundredths, and
/// the deletions folds and merges wrote, of a queue or an index churn of `n` operations.
struct Drained {
    steps: u64,
    amplified: u64,
    deletions: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Queue,
    Index,
}

/// Rows a queue holds before it pops one per push.
const DEPTH: u32 = 100;
/// Rows an index churn moves the entries of.
const ROWS: u32 = 1_000;

fn queued(at: u32) -> Vec<u8> {
    format!("q{at:08}").into_bytes()
}

fn indexed(value: u64, row: u32) -> Vec<u8> {
    format!("i{value:016x}{row:08}").into_bytes()
}

/// Writes the row a queue or churn keeps beside each operation, so the store deepens as `n`
/// grows and its deletions fold into segments newer than the oldest; answers the bytes changed.
fn kept(txn: &mut lsm::Transaction, at: u32) -> u64 {
    let key = key(at);
    let changed = (key.len() + VALUE) as u64;
    txn.write(key, vec![(at % 251) as u8; VALUE]);
    changed
}

/// A queue or index churn of `n` operations, counted.
fn drain(n: u32, shape: Shape) -> Result<Drained, Error> {
    let counts: &'static Counts = Box::leak(Box::default());
    let options = Options {
        backlog: BACKLOG,
        ..Options::default()
    };
    let shared: Arc<dyn Io> = Arc::new(Counted::new(Arc::new(MemoryIo::new()), counts));
    let engine = Arc::new(Engine::open_with(shared, "drain", options)?);
    let (mut changed, mut scans, mut steps) = (0u64, 0u64, 0u64);
    let mut scan = |engine: &Arc<Engine>, lower: &[u8], upper: &[u8], limit: usize| {
        let before = engine.counters().steps;
        let mut first = None;
        engine.transaction().visit(
            Bound::Included(lower),
            Bound::Excluded(upper),
            Order::Asc,
            limit,
            &mut |key, _| {
                if first.is_none() {
                    first = Some(key.to_vec());
                }
                ControlFlow::Continue(())
            },
        )?;
        scans += 1;
        steps += engine.counters().steps - before;
        Ok::<_, Error>(first)
    };
    match shape {
        Shape::Queue => {
            for at in 0..n {
                let mut txn = engine.transaction();
                let key = queued(at);
                changed += (key.len() + VALUE) as u64;
                txn.write(key, vec![(at % 251) as u8; VALUE]);
                changed += kept(&mut txn, at);
                txn.commit(false)?;
                host(&engine, Wake::Commit)?;
                if at >= DEPTH {
                    if let Some(head) = scan(&engine, b"q", b"r", 1)? {
                        let mut txn = engine.transaction();
                        changed += head.len() as u64;
                        txn.delete(head);
                        txn.commit(false)?;
                        host(&engine, Wake::Commit)?;
                    }
                }
            }
        }
        Shape::Index => {
            let mut values: Vec<u64> = (0..u64::from(ROWS)).collect();
            let mut seed = 0x9e37_79b9_7f4a_7c15u64;
            let mut txn = engine.transaction();
            for row in 0..ROWS {
                let key = indexed(values[row as usize], row);
                changed += key.len() as u64;
                txn.write(key, Vec::new());
            }
            txn.commit(false)?;
            host(&engine, Wake::Commit)?;
            for at in 0..n {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let row = ((seed >> 33) % u64::from(ROWS)) as u32;
                let next = seed >> 8;
                let mut txn = engine.transaction();
                let old = indexed(values[row as usize], row);
                let new = indexed(next, row);
                changed += (old.len() + new.len()) as u64;
                txn.delete(old);
                txn.write(new, Vec::new());
                changed += kept(&mut txn, at);
                values[row as usize] = next;
                txn.commit(false)?;
                host(&engine, Wake::Commit)?;
                if at % 10 == 9 {
                    scan(&engine, b"i", b"j", 16)?;
                }
            }
        }
    }
    let deletions = engine.counters().deletions;
    Ok(Drained {
        steps: 100 * steps / scans.max(1),
        amplified: 100 * counts.read().iter().map(|tally| tally.bytes).sum::<u64>()
            / changed.max(1),
        deletions,
    })
}

/// The queue and index churn gates at `n` and `10n`.
fn drained(n: u32) -> Result<bool, Error> {
    let mut pass = true;
    for (shape, name) in [(Shape::Queue, "queue"), (Shape::Index, "index churn")] {
        let (small, large) = (drain(n, shape)?, drain(10 * n, shape)?);
        pass &= super::flat(
            "deletions",
            &format!("{name} steps per scan"),
            "hundredths",
            u64::from(n),
            small.steps,
            large.steps,
        );
        pass &= super::flat(
            "deletions",
            &format!("{name} written per changed"),
            "hundredths",
            u64::from(n),
            small.amplified,
            large.amplified,
        );
        println!(
            "{}",
            super::gate(
                "deletions",
                &format!("{name} deletions written"),
                "deletions",
                (u64::from(n), 10 * u64::from(n)),
                (small.deletions, large.deletions),
                "reported",
                true,
            )
        );
    }
    Ok(pass)
}

/// Entries parsed, entries returned and allocations per scan of `limit` over a store of `n`
/// rows at rest, from 100 keys spread across it.
fn scanned(n: u32, limits: &[usize]) -> Result<Vec<(u64, u64, u64)>, Error> {
    let options = Options {
        backlog: BACKLOG,
        ..Options::default()
    };
    let io: Arc<dyn Io> = Arc::new(MemoryIo::new());
    let engine = Arc::new(Engine::open_with(Arc::clone(&io), "scanned", options)?);
    for start in (0..n).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(n) {
            txn.write(key(at), vec![(at % 251) as u8; VALUE]);
        }
        txn.commit(false)?;
        host(&engine, Wake::Commit)?;
    }
    engine.close()?;
    drop(engine);
    let engine = Arc::new(Engine::open_with(io, "scanned", options)?);
    host(&engine, Wake::Idle)?;
    let mut out = Vec::new();
    for &limit in limits {
        let before = engine.counters().decoded;
        let (mut returned, mut allocations) = (0u64, 0u64);
        for probe in 0..100 {
            let from = key(probe * (n / 100) + 7);
            let txn = engine.transaction();
            let (usage, visited) = HEAP.measure(|| {
                txn.visit(
                    Bound::Included(&from),
                    Bound::Unbounded,
                    Order::Asc,
                    limit,
                    &mut |_, _| {
                        returned += 1;
                        ControlFlow::Continue(())
                    },
                )
            });
            visited?;
            allocations += usage.blocks;
        }
        out.push((
            (engine.counters().decoded - before) / 100,
            returned / 100,
            allocations / 100,
        ));
    }
    Ok(out)
}

/// The scan gates at `n` and `10n`: entries parsed and allocations per scan flat.
fn scans(n: u32) -> Result<bool, Error> {
    const LIMITS: [usize; 3] = [1, 16, 64];
    let (small, large) = (scanned(n, &LIMITS)?, scanned(10 * n, &LIMITS)?);
    let mut pass = true;
    for ((limit, small), large) in LIMITS.iter().zip(small).zip(large) {
        pass &= super::flat(
            "scan",
            &format!("limit {limit} parsed (returned {}, {})", small.1, large.1),
            "entries",
            u64::from(n),
            small.0,
            large.0,
        );
        pass &= super::flat(
            "scan",
            &format!("limit {limit} allocations"),
            "allocations",
            u64::from(n),
            small.2,
            large.2,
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
    let mut flat = match (churned(20_000), drained(20_000), scans(20_000)) {
        (Ok(churn), Ok(drain), Ok(scan)) => churn & drain & scan,
        (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => {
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
