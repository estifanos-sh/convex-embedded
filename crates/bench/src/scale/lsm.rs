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
//! - A first page past `n` deleted rows, with no close since, steps onto about what it returns,
//!   and a walk past a quarter of the rows deleted lasts as many pages at `n` and `10n`
//!   (docs/spec/storage/segments.md, Clear).
//! - A close (docs/spec/storage/close.md, Steps): its syncs, time and every cut of it, and every
//!   cut of a clear's fold and merge, of every key and of the keys a scan marked.
use std::collections::BTreeMap;
use std::ops::{Bound, ControlFlow};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use lsm::counted::{Class, Counted, Counts};
use lsm::{Engine, Error, File, FsIo, Io, MemoryIo, Next, Options, Order, Phase, PoolIo, Wake};

use crate::HEAP;

pub(super) fn key(at: u32) -> Vec<u8> {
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
pub(super) const VALUE: usize = 100;
/// Rows a commit writes or deletes.
pub(super) const BATCH: u32 = 100;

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

/// Entries a first page steps onto once the `n` rows before it are deleted, with no close since.
fn walked(n: u32) -> Result<u64, Error> {
    let io: Arc<dyn Io> = Arc::new(MemoryIo::new());
    let engine = Arc::new(Engine::open_with(io, "walked", Options::default())?);
    for start in (0..n + 64).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(n + 64) {
            txn.write(key(at), vec![(at % 251) as u8; VALUE]);
        }
        txn.commit(false)?;
        host(&engine, Wake::Commit)?;
    }
    for start in (0..n).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(n) {
            txn.delete(key(at));
        }
        txn.commit(false)?;
        host(&engine, Wake::Commit)?;
    }
    let before = engine.steps();
    let txn = engine.transaction();
    txn.visit(
        Bound::Unbounded,
        Bound::Unbounded,
        Order::Asc,
        64,
        &mut |_, _| ControlFlow::Continue(()),
    )?;
    Ok(engine.steps() - before)
}

/// Pages read, a host's idle turns behind each, until a walk past a quarter of `n` rows deleted ends.
fn repaid(n: u32) -> Result<u64, Error> {
    let engine = Arc::new(Engine::open(Arc::new(MemoryIo::new()), "repaid")?);
    for start in (0..n).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(n) {
            txn.write(key(at), vec![(at % 251) as u8; VALUE]);
        }
        txn.commit(false)?;
        host(&engine, Wake::Commit)?;
    }
    host(&engine, Wake::Idle)?;
    for start in (0..n / 4).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(n / 4) {
            txn.delete(key(at));
        }
        txn.commit(false)?;
        host(&engine, Wake::Commit)?;
    }
    host(&engine, Wake::Idle)?;
    let mut pages = 0;
    loop {
        let before = engine.steps();
        engine.transaction().visit(
            Bound::Unbounded,
            Bound::Unbounded,
            Order::Asc,
            64,
            &mut |_, _| ControlFlow::Continue(()),
        )?;
        if engine.steps() - before <= 64 {
            return Ok(pages);
        }
        pages += 1;
        host(&engine, Wake::Idle)?;
    }
}

struct Closed {
    syncs: u64,
    orders: u64,
    log: u64,
    manifest: u64,
    segment: u64,
    replayed: u64,
    cut: u64,
}

fn closed(commits: u32) -> Result<Closed, Error> {
    let counts: &'static Counts = Box::leak(Box::default());
    let shared: Arc<dyn Io> = Arc::new(Counted::new(Arc::new(MemoryIo::new()), counts));
    let engine = Arc::new(Engine::open(Arc::clone(&shared), "closed")?);
    for at in 0..commits {
        let mut txn = engine.transaction();
        txn.write(key(at), vec![1; VALUE]);
        txn.commit(false)?;
    }
    let before = counts.read();
    engine.close()?;
    let after = counts.read();
    drop(engine);
    let took = |class: Class| after[class as usize].since(before[class as usize]);
    let ops = |class: Class| class_ops(&took(class));
    let opened = counts.read();
    drop(Engine::open(Arc::clone(&shared), "closed")?);
    let log = counts.read()[Class::Log as usize].since(opened[Class::Log as usize]);
    Ok(Closed {
        syncs: Class::ALL.iter().map(|&at| took(at).syncs).sum(),
        orders: Class::ALL.iter().map(|&at| took(at).orders).sum(),
        log: ops(Class::Log),
        manifest: ops(Class::Manifest),
        segment: ops(Class::Segment),
        replayed: log.fetched,
        cut: log.truncates + log.orders,
    })
}

const fn class_ops(tally: &lsm::counted::Tally) -> u64 {
    tally.syncs + tally.orders
}

fn close_time(commits: u32, stores: u32) -> Result<(u64, u64), Error> {
    let dir = std::env::temp_dir().join("device-harness").join("closing");
    let (mut whole, mut first) = (0, 0);
    for store in 0..stores {
        let at = dir.join(format!("store-{commits}-{store}"));
        std::fs::remove_dir_all(&at).ok();
        let names: Vec<String> = (0..16).map(|slot| format!("slot-{slot}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let pool = PoolIo::open(FsIo::open(&at)?.files(&names)?)?;
        let engine = Arc::new(Engine::open(Arc::new(pool), "closed")?);
        for at in 0..commits {
            let mut txn = engine.transaction();
            txn.write(key(at), vec![1; VALUE]);
            txn.commit(false)?;
        }
        let maintenance = engine.maintenance();
        let started = Instant::now();
        maintenance.close()?;
        first += u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        while maintenance.read()?.phase != Phase::Closed {
            maintenance.step(lsm::STEP)?;
        }
        whole += u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        drop(engine);
        std::fs::remove_dir_all(&at).ok();
    }
    Ok((whole, first))
}

enum Taped {
    Write {
        file: String,
        at: u64,
        bytes: Vec<u8>,
    },
    Truncate {
        file: String,
        size: u64,
    },
    Delete {
        file: String,
    },
    Order,
    Sync {
        file: String,
    },
}

#[derive(Default)]
struct Tape {
    ops: Mutex<Vec<Taped>>,
    fail: AtomicUsize,
}

impl Tape {
    fn push(&self, op: Taped) {
        self.ops
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(op);
    }

    fn len(&self) -> usize {
        self.ops
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    fn failing(&self) -> bool {
        self.fail
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                (left > 0).then(|| left - 1)
            })
            == Ok(1)
    }
}

struct TapedIo {
    io: MemoryIo,
    tape: Arc<Tape>,
}

struct TapedFile {
    file: Arc<dyn File>,
    name: String,
    tape: Arc<Tape>,
}

fn refused() -> Error {
    Error::Io {
        file: "tape".to_owned(),
        detail: "the probe's failure".to_owned(),
    }
}

impl Io for TapedIo {
    fn open(&self, name: &str) -> Result<Arc<dyn File>, Error> {
        Ok(Arc::new(TapedFile {
            file: self.io.open(name)?,
            name: name.to_owned(),
            tape: Arc::clone(&self.tape),
        }))
    }

    fn delete(&self, name: &str) -> Result<(), Error> {
        self.tape.push(Taped::Delete {
            file: name.to_owned(),
        });
        self.io.delete(name)
    }

    fn has(&self, name: &str) -> Result<bool, Error> {
        self.io.has(name)
    }

    fn names(&self) -> Result<Vec<String>, Error> {
        self.io.names()
    }
}

impl File for TapedFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error> {
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), Error> {
        if self.tape.failing() {
            return Err(refused());
        }
        self.tape.push(Taped::Write {
            file: self.name.clone(),
            at,
            bytes: bytes.to_vec(),
        });
        self.file.write(at, bytes)
    }

    fn sync(&self) -> Result<(), Error> {
        self.tape.push(Taped::Sync {
            file: self.name.clone(),
        });
        self.file.sync()
    }

    fn order(&self) -> Result<(), Error> {
        self.tape.push(Taped::Order);
        self.file.order()
    }

    fn size(&self) -> Result<u64, Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        self.tape.push(Taped::Truncate {
            file: self.name.clone(),
            size,
        });
        self.file.truncate(size)
    }
}

/// A fate: 2 landed, 1 torn in half, 0 lost.
fn fates(ops: &[Taped], seed: u64) -> Vec<u8> {
    let last_order = ops
        .iter()
        .rposition(|op| matches!(op, Taped::Sync { .. }))
        .map_or(0, |sync| {
            ops[..sync]
                .iter()
                .rposition(|op| matches!(op, Taped::Order))
                .map_or(0, |order| order + 1)
        });
    let mut durable = vec![false; ops.len()];
    durable[..last_order].fill(true);
    for (at, op) in ops.iter().enumerate() {
        if let Taped::Sync { file } = op {
            for (before, fate) in durable.iter_mut().enumerate().take(at) {
                let (Taped::Write { file: of, .. }
                | Taped::Truncate { file: of, .. }
                | Taped::Delete { file: of }) = &ops[before]
                else {
                    continue;
                };
                *fate |= of == file;
            }
        }
    }
    let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut broken = false;
    let mut lost = false;
    ops.iter()
        .zip(durable)
        .map(|(op, durable)| {
            if matches!(op, Taped::Order) {
                broken |= lost;
            }
            if durable {
                return 2;
            }
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            let fate = match (broken, seed) {
                (true, _) | (_, 0) => 0,
                (_, 1) => 2,
                _ => [0, 1, 2, 2][(random % 4) as usize],
            };
            lost |= fate < 2 && !matches!(op, Taped::Order | Taped::Sync { .. });
            fate
        })
        .collect()
}

/// The image a cut leaves, and whether it tore a frame written over a recycled log's old frames.
fn cut_image(ops: &[Taped], seed: u64) -> Result<(MemoryIo, bool), Error> {
    let io = MemoryIo::new();
    let mut recycled = false;
    for (op, fate) in ops.iter().zip(fates(ops, seed)) {
        match op {
            Taped::Write { file, at, bytes } => {
                let log = file.contains(".log.");
                let file = io.open(file)?;
                if log && fate == 1 {
                    let mut held = vec![0; bytes.len()];
                    let read = file.read(*at, &mut held)?;
                    recycled |= held[..read].iter().any(|byte| *byte != 0);
                }
                let landed = match fate {
                    2 => bytes.as_slice(),
                    1 => &bytes[..bytes.len() / 2],
                    _ => &[],
                };
                if !landed.is_empty() {
                    file.write(*at, landed)?;
                }
            }
            Taped::Truncate { file, size } if fate > 0 => io.open(file)?.truncate(*size)?,
            Taped::Delete { file } if fate > 0 => io.delete(file)?,
            _ => {}
        }
    }
    Ok((io, recycled))
}

type Rows = BTreeMap<Vec<u8>, Vec<u8>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scripted {
    Held,
    Folding,
    Clearing,
    Marked,
}

const CLEARING: u32 = 24;
/// A deletion of a row hides a quarter of a step, so the deletions call for a clear.
const CLEARED: usize = 64 * 1024;

fn apply_clearing(commit: u32, txn: &mut lsm::Transaction, rows: &mut Rows) {
    let half = CLEARING / 2;
    if commit < half {
        let value = vec![(commit % 251) as u8; CLEARED];
        txn.write(key(commit), value.clone());
        rows.insert(key(commit), value);
    } else if commit < CLEARING - 2 {
        txn.delete(key(commit - half));
        rows.remove(&key(commit - half));
    }
}

/// Forty of a hundred such rows deleted stay under half the store, and a scan past them wastes a step.
const MARKED: usize = 16 * 1024;

fn apply_marked(commit: u32, txn: &mut lsm::Transaction, rows: &mut Rows) {
    for at in commit * 10..commit * 10 + 10 {
        if commit < 10 {
            let value = vec![(at % 251) as u8; MARKED];
            txn.write(key(at), value.clone());
            rows.insert(key(at), value);
        } else {
            txn.delete(key(at - 100));
            rows.remove(&key(at - 100));
        }
    }
}

fn apply(commit: u32, keys: u32, txn: &mut lsm::Transaction, rows: &mut Rows) {
    let at = key(commit % keys);
    match commit % 7 {
        5 => {
            txn.delete(at.clone());
            rows.remove(&at);
        }
        6 => {
            let upper = key(commit % keys + 2);
            txn.delete_range(at.clone(), upper.clone());
            rows.retain(|key, _| *key < at || *key >= upper);
        }
        _ => {
            let value = commit.to_le_bytes().to_vec();
            txn.write(at.clone(), value.clone());
            rows.insert(at, value);
        }
    }
}

struct Script {
    tape: Arc<Tape>,
    states: Vec<Rows>,
    committed: Vec<usize>,
    fences: Vec<(usize, usize)>,
    closed: usize,
    failed: bool,
}

fn script(commits: u32, scripted: Scripted, fail: usize) -> Result<Script, Error> {
    let tape = Arc::new(Tape::default());
    let io: Arc<dyn Io> = Arc::new(TapedIo {
        io: MemoryIo::new(),
        tape: Arc::clone(&tape),
    });
    let options = Options {
        backlog: if scripted == Scripted::Folding {
            512
        } else {
            BACKLOG
        },
        ..Options::default()
    };
    let engine = Arc::new(Engine::open_with(io, "cut", options)?);
    tape.fail.store(fail, Ordering::Relaxed);
    let keys = (commits / 2).max(4);
    let mut rows = Rows::new();
    let mut made = Script {
        tape: Arc::clone(&tape),
        states: vec![Rows::new()],
        committed: vec![0],
        fences: Vec::new(),
        closed: usize::MAX,
        failed: false,
    };
    for commit in 0..commits {
        let mut txn = engine.transaction();
        let mut next = rows.clone();
        match scripted {
            Scripted::Clearing => apply_clearing(commit, &mut txn, &mut next),
            Scripted::Marked => apply_marked(commit, &mut txn, &mut next),
            Scripted::Held | Scripted::Folding => apply(commit, keys, &mut txn, &mut next),
        }
        if txn.commit(false).is_err() {
            made.failed = true;
            continue;
        }
        rows = next;
        made.states.push(rows.clone());
        made.committed.push(tape.len());
        if commit == commits / 2 && engine.flush(false).is_ok() {
            made.fences.push((tape.len(), made.states.len() - 1));
        }
        if scripted != Scripted::Held {
            let maintenance = engine.maintenance();
            if let Ok(Next::Step { budget }) = maintenance.wake(Wake::Commit) {
                made.failed |= maintenance.step(budget).is_err();
            }
        }
    }
    let maintenance = engine.maintenance();
    if matches!(scripted, Scripted::Clearing | Scripted::Marked) {
        if scripted == Scripted::Marked {
            made.failed |= engine
                .transaction()
                .visit(
                    Bound::Unbounded,
                    Bound::Unbounded,
                    Order::Asc,
                    1,
                    &mut |_, _| ControlFlow::Continue(()),
                )
                .is_err();
        }
        while let Ok(Next::Step { budget }) = maintenance.wake(Wake::Idle) {
            if maintenance.step(budget).is_err() {
                made.failed = true;
                break;
            }
        }
        let counters = engine.counters();
        made.failed |= if scripted == Scripted::Marked {
            counters.marked == 0
        } else {
            counters.clears == counters.marked
        };
    }
    if maintenance.close().is_ok() {
        made.fences.push((tape.len(), made.states.len() - 1));
    } else {
        made.failed = true;
    }
    for _ in 0..16_384 {
        match maintenance.read() {
            Ok(load) if load.phase != Phase::Closed => {
                made.failed |= maintenance.step(lsm::STEP).is_err();
            }
            Ok(_) => {
                made.closed = tape.len();
                break;
            }
            Err(_) => break,
        }
    }
    Ok(made)
}

#[derive(Default)]
struct CutTally {
    cuts: u64,
    recycled: u64,
    lost: u64,
    doubled: u64,
    unopened: u64,
    again: u64,
    failed: u64,
}

fn rows_of(engine: &Arc<Engine>) -> Result<Rows, Error> {
    Ok(engine
        .transaction()
        .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)?
        .into_iter()
        .collect())
}

fn cut_once(made: &Script, ops: &[Taped], seed: u64, tally: &mut CutTally) -> Result<(), Error> {
    tally.cuts += 1;
    let at = ops.len();
    let last = made
        .committed
        .partition_point(|&committed| committed <= at)
        .min(made.states.len() - 1);
    let first = made
        .fences
        .iter()
        .take_while(|(fenced, _)| *fenced <= at)
        .last()
        .map_or(0, |&(_, state)| state);
    let (image, recycled) = cut_image(ops, seed)?;
    tally.recycled += u64::from(recycled);
    let io: Arc<dyn Io> = Arc::new(image);
    let Ok(engine) = Engine::open(Arc::clone(&io), "cut").map(Arc::new) else {
        tally.unopened += 1;
        return Ok(());
    };
    let read = rows_of(&engine)?;
    if !made.states[first..=last.max(first)].contains(&read) {
        let newest = &made.states[last.max(first)];
        if read.keys().any(|key| !newest.contains_key(key)) {
            tally.doubled += 1;
        } else {
            tally.lost += 1;
        }
    }
    let mut txn = engine.transaction();
    txn.write(b"after".to_vec(), vec![1]);
    txn.commit(false)?;
    engine.close()?;
    drop(engine);
    let engine = Arc::new(Engine::open(io, "cut")?);
    let mut expected = read;
    expected.insert(b"after".to_vec(), vec![1]);
    tally.again += u64::from(rows_of(&engine)? != expected);
    Ok(())
}

fn cuts(commits: u32) -> Result<CutTally, Error> {
    let mut tally = CutTally::default();
    for scripted in [
        Scripted::Held,
        Scripted::Folding,
        Scripted::Clearing,
        Scripted::Marked,
    ] {
        let commits = match scripted {
            Scripted::Clearing => CLEARING,
            Scripted::Marked => 14,
            Scripted::Held | Scripted::Folding => commits,
        };
        let made = script(commits, scripted, 0)?;
        if made.failed || made.closed == usize::MAX {
            tally.failed += 1;
        }
        let ops = made.tape.ops.lock().unwrap_or_else(PoisonError::into_inner);
        for at in 0..=ops.len() {
            for seed in 0..4 {
                cut_once(&made, &ops[..at], seed, &mut tally)?;
            }
        }
        let writes = ops
            .iter()
            .filter(|op| matches!(op, Taped::Write { .. }))
            .count();
        drop(ops);
        for fail in (1..=writes).rev().take(64) {
            let made = script(commits, scripted, fail)?;
            let ops = made.tape.ops.lock().unwrap_or_else(PoisonError::into_inner);
            for seed in 0..2 {
                cut_once(&made, &ops, seed, &mut tally)?;
            }
        }
    }
    Ok(tally)
}

/// Prints the cuts tried, and answers whether one tore a frame written over a recycled log's old
/// frames at `10n` (docs/spec/storage/maintenance.md, Recycle).
fn recycled(n: u32, small: &CutTally, large: &CutTally) -> bool {
    println!(
        "{}",
        super::gate(
            "close",
            "close: cuts and failed writes tried",
            "cuts",
            (u64::from(n), 10 * u64::from(n)),
            (small.cuts, large.cuts),
            "printed",
            true
        )
    );
    let recycled = large.recycled > 0;
    println!(
        "{}",
        super::gate(
            "close",
            "close: cuts tearing a frame written over a recycled log's",
            "cuts",
            (u64::from(n), 10 * u64::from(n)),
            (small.recycled, large.recycled),
            "> 0 at 10n",
            recycled
        )
    );
    recycled
}

fn closing(n: u32) -> Result<bool, Error> {
    let (small, large) = (closed(n)?, closed(10 * n)?);
    let printed = |name: &str, unit: &str, one: u64, ten: u64| {
        println!(
            "{}",
            super::gate(
                "close",
                name,
                unit,
                (u64::from(n), 10 * u64::from(n)),
                (one, ten),
                "printed",
                true
            )
        );
    };
    printed("close: syncs", "syncs", small.syncs, large.syncs);
    printed("close: barriers", "orders", small.orders, large.orders);
    printed("close: log's", "syncs and orders", small.log, large.log);
    printed(
        "close: manifest's",
        "syncs and orders",
        small.manifest,
        large.manifest,
    );
    printed(
        "close: segment's",
        "syncs and orders",
        small.segment,
        large.segment,
    );
    let (one, ten) = (close_time(n, 32)?, close_time(10 * n, 32)?);
    printed("close: 32 closes on real files", "us", one.0, ten.0);
    printed("close: their first fences alone", "us", one.1, ten.1);
    let total = |closed: &Closed| closed.syncs + closed.orders;
    let bound = total(&small) <= 3 && total(&large) <= 3;
    println!(
        "{}",
        super::gate(
            "close",
            "close: syncs and barriers",
            "operations",
            (u64::from(n), 10 * u64::from(n)),
            (total(&small), total(&large)),
            "<= 3: the first fence, the segment, the manifest",
            bound
        )
    );
    let mut pass = bound;
    pass &= super::none(
        "close",
        "close: bytes the next open reads of the log",
        "bytes",
        u64::from(n),
        small.replayed,
        large.replayed,
    );
    pass &= super::none(
        "close",
        "close: cuts and barriers the next open makes of the log",
        "operations",
        u64::from(n),
        small.cut,
        large.cut,
    );
    let (small, large) = (cuts(n)?, cuts(10 * n)?);
    pass &= recycled(n, &small, &large);
    for (name, one, ten) in [
        (
            "a script's close that did not end",
            small.failed,
            large.failed,
        ),
        ("opens refused", small.unopened, large.unopened),
        (
            "a commit past the last fence's prefix lost",
            small.lost,
            large.lost,
        ),
        ("a deleted row revived", small.doubled, large.doubled),
        (
            "a commit and close after, read otherwise",
            small.again,
            large.again,
        ),
    ] {
        pass &= super::none(
            "close",
            &format!("close: {name}"),
            "cuts",
            u64::from(n),
            one,
            ten,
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
    match (walked(20_000), walked(200_000)) {
        (Ok(small), Ok(large)) => {
            flat &= super::flat(
                "walk",
                "first page past deletions",
                "entries",
                20_000,
                small,
                large,
            );
        }
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("scale: {error}");
            return ExitCode::FAILURE;
        }
    }
    match (repaid(20_000), repaid(200_000)) {
        (Ok(small), Ok(large)) => {
            flat &= super::flat(
                "walk",
                "pages a walk lasts past a quarter deleted",
                "pages",
                20_000,
                small,
                large,
            );
        }
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("scale: {error}");
            return ExitCode::FAILURE;
        }
    }
    match closing(40) {
        Ok(pass) => flat &= pass,
        Err(error) => {
            eprintln!("scale: {error}");
            return ExitCode::FAILURE;
        }
    }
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
