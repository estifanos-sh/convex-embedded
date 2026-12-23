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
//! - A write transaction fetches no block it holds again (docs/spec/storage/segments.md,
//!   Admission): over `n` and `10n` rows at rest it looks up scattered rows, alone and in batches,
//!   then reads every row, a scan each way, one that admits nothing and one batch of every key,
//!   and its files hand over every block's bytes but those its lookups hold; a lookup or a scan of
//!   its first two blocks repeated reads nothing. A scan leaves its first two blocks held and no
//!   more, and nothing is held once the transaction ends. The counter other gates read
//!   (`lsm::counted::SPANS`) finds the same.
//! - Scans and merges past range deletions that end at every offset of a block read the rows
//!   written (docs/spec/storage/segments.md, Clear).
//! - A sort past damage (docs/spec/storage/end.md, Corrupt): `n` rows written and the store
//!   reopened, every segment file's bytes flipped past what the open read, then each row deleted. The
//!   commit whose sort weighs a deletion against a flipped block answers `Corrupt`, the store's own
//!   bytes refused, never `Indeterminate`.
//! - A builder's scratch (docs/spec/storage/lsm.yaml, Built): its write buffer and index pages are
//!   reserved once a store, so at `n` and `10n` writes each folded into a segment alone, the scratch
//!   reserved, the bytes allocated a write and the median one write allocates stay within twice; a
//!   value larger than its write, folded alone, grows the write buffer only through a hold; after a
//!   fold of `n` rows of 1 KiB keys into one segment of many partitions, the scratch keeps one index
//!   page a list.
//! - A close (docs/spec/storage/close.md, Steps): its syncs, time and every cut of it, and every
//!   cut of a clear's fold and merge, each `Scripted` one, its commits in a spool the cuts
//!   tear as they tear the outbox (docs/spec/storage/outbox.md, Tail).
//! - The file bound (docs/spec/storage/lsm.yaml, Bounded): a writer streams `n` and `10n` scattered
//!   rows into a pooled store with no idle wake, and no fold waits on a merge; its files stay
//!   within the pool's bound, and a point read's filter probes and misses are reported.
use std::collections::BTreeMap;
use std::ops::{Bound, ControlFlow};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use lsm::counted::{Class, Counted, Counts};
use lsm::{Engine, Error, File, Io, MemoryIo, Next, Options, Order, Phase, Wake};

use crate::HEAP;

pub fn key(at: u32) -> Vec<u8> {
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
pub const VALUE: usize = 100;
/// Rows a commit writes or deletes.
pub const BATCH: u32 = 100;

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
    let engine = Arc::new(Engine::spooled(Arc::clone(&shared), "churn", options)?);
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
    let engine = Engine::spooled(Arc::clone(&shared), "churn", options)?;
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

/// Writes `n` rows a commit each, a hide and an idle host running every step after each, so each write folds
/// into a segment of its own, and answers the builder scratch reserved, the bytes allocated a
/// write, and the median bytes one write and its steps allocate.
fn stepped(n: u32) -> Result<(u64, u64, u64), Error> {
    let engine = Arc::new(Engine::spooled(
        Arc::new(MemoryIo::new()),
        "stepped",
        Options::default(),
    )?);
    let reserved = lsm::counted::RESERVED.load(Ordering::Relaxed);
    let mut each = Vec::with_capacity(n as usize);
    for at in 0..n {
        let (usage, ran) = HEAP.measure(|| {
            let mut txn = engine.transaction();
            txn.write(key(at), vec![(at % 251) as u8; VALUE]);
            txn.commit(false)?;
            engine.maintenance().hidden()?;
            host(&engine, Wake::Idle)
        });
        ran?;
        each.push(usage.allocated);
    }
    let reserved = lsm::counted::RESERVED.load(Ordering::Relaxed) - reserved;
    let mean = each.iter().sum::<u64>() / u64::from(n.max(1));
    each.sort_unstable();
    Ok((
        reserved,
        mean,
        each.get(each.len() / 2).copied().unwrap_or_default(),
    ))
}

/// docs/spec/storage/lifecycle.yaml, Asked: a fold whose seal failed, retried by a step of budget
/// 1 over one small open block, tries its write again and answers the failure, never a success
/// with no write tried.
fn resurfaced() -> Result<bool, Error> {
    let counts: &'static Counts = Box::leak(Box::default());
    let shared: Arc<dyn Io> = Arc::new(Counted::new(Arc::new(MemoryIo::new()), counts));
    let engine = Arc::new(Engine::spooled(shared, "resurfaced", Options::default())?);
    let mut txn = engine.transaction();
    txn.write(key(0), vec![1; VALUE]);
    txn.commit(false)?;
    let maintenance = engine.maintenance();
    maintenance.hidden()?;
    counts.refuse(Some(Class::Segment));
    let mut failed = false;
    while let Next::Step { budget } = maintenance.wake(Wake::Idle)? {
        if maintenance.step(budget).is_err() {
            failed = true;
            break;
        }
    }
    let retried = maintenance.step(1).is_err();
    counts.refuse(None);
    let pass = failed && retried;
    println!(
        "{}",
        super::gate(
            "asked",
            "a step of budget 1 after a failed seal over one small open block answers the failure",
            "failures",
            (1, 1),
            (u64::from(retried), u64::from(retried)),
            "= 1",
            pass,
        )
    );
    Ok(pass)
}

/// Commits `values` incompressible values of `size` bytes, one a commit under fresh keys, with
/// the default 4 MiB backlog, and answers the most the live and frozen logs reserved, sampled
/// after each commit and step, before each payment and freeze, and as a sort installs its new run
/// beside the sealed memtable and the run it replaces (docs/spec/storage/lsm.yaml, Slabs, Backlog),
/// the most they reserved past what their backlogs may reach after a commit, the open draft's laid
/// bytes and an installing sort's new run, the logs it froze, the bytes its segments wrote, the most the logs' backlogs held after a commit,
/// before its payment, the most they passed three backlogs, the most one commit added to each log
/// and the open draft's slack by, and the commits that landed on a frozen log a whole payment left.
fn backlogged(size: usize, values: u32) -> Result<Backlogged, Error> {
    let counts: &'static Counts = Box::leak(Box::default());
    let shared: Arc<dyn Io> = Arc::new(Counted::new(Arc::new(MemoryIo::new()), counts));
    let engine = Arc::new(Engine::spooled(shared, "backlogged", Options::default())?);
    let first = engine.generation()?;
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    lsm::counted::REPLACED.store(0, Ordering::Relaxed);
    lsm::counted::LOGGED.store(0, Ordering::Relaxed);
    lsm::counted::PASSED.store(0, Ordering::Relaxed);
    lsm::counted::UNRETIRED.store(0, Ordering::Relaxed);
    lsm::counted::EXCEEDED.store(0, Ordering::Relaxed);
    for at in 0..values {
        let value = (0..size)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()[0]
            })
            .collect::<Vec<u8>>();
        let mut txn = engine.transaction();
        txn.write(key(at), value);
        txn.commit(false)?;
        engine.logged()?;
        host(&engine, Wake::Commit)?;
        engine.logged()?;
    }
    Ok(Backlogged {
        peak: lsm::counted::REPLACED.load(Ordering::Relaxed),
        exceeded: lsm::counted::EXCEEDED.load(Ordering::Relaxed),
        frozen: engine.generation()? - first,
        written: counts.read()[lsm::counted::Class::Segment as usize].bytes,
        logged: lsm::counted::LOGGED.load(Ordering::Relaxed),
        passed: lsm::counted::PASSED.load(Ordering::Relaxed),
        unretired: lsm::counted::UNRETIRED.load(Ordering::Relaxed),
    })
}

struct Backlogged {
    peak: u64,
    exceeded: u64,
    frozen: u64,
    written: u64,
    logged: u64,
    passed: u64,
    unretired: u64,
}

/// docs/spec/storage/lsm.yaml, Backlog: the logs of a store of small values, of values just over a
/// span (a shallow store and one whose folds lag), of values just over half a slab, of values
/// between half a slab and a slab, whose steps leave the most draft slack, and of values past a
/// backlog reserve no more than their backlogs may reach after a commit, the open draft's laid bytes
/// and an installing sort's new run; after every commit, of those and of a batch past three
/// backlogs followed by small values, the logs' backlogs pass three backlogs by no more than the
/// most one commit added to each log and the open draft's slack; and no commit lands on a frozen
/// log a whole payment left.
fn backlogs() -> Result<bool, Error> {
    let mut pass = true;
    for (size, values) in [
        (100, 100_000),
        (65_600, 400),
        (65_600, 4_000),
        (131_072, 200),
        (200_000, 1_312),
        (5_000_000, 60),
    ] {
        let Backlogged {
            peak,
            exceeded,
            frozen,
            written,
            logged,
            passed,
            unretired,
        } = backlogged(size, values)?;
        println!(
            "{}",
            super::gate(
                "backlog",
                &format!(
                    "bytes the logs reserve past what their backlogs may reach after a commit, the open draft's laid bytes and an installing sort's new run, {size} B values (at most {peak} B reserved, {frozen} logs frozen, {written} B of segments written)"
                ),
                "bytes",
                (u64::from(values), u64::from(values)),
                (exceeded, exceeded),
                "= 0",
                exceeded == 0,
            )
        );
        pass &= exceeded == 0;
        println!(
            "{}",
            super::gate(
                "backlog",
                &format!(
                    "bytes the logs' backlogs pass three backlogs, the most one commit added to each log and the open draft's slack by after a commit, {size} B values (at most {logged} B reached)"
                ),
                "bytes",
                (u64::from(values), u64::from(values)),
                (passed, passed),
                "= 0",
                passed == 0,
            )
        );
        println!(
            "{}",
            super::gate(
                "backlog",
                &format!("commits that land on a frozen log a whole payment left, {size} B values"),
                "commits",
                (u64::from(values), u64::from(values)),
                (unretired, unretired),
                "= 0",
                unretired == 0,
            )
        );
        pass &= passed == 0 && unretired == 0;
    }
    let (passed, logged, unretired) = mixed()?;
    println!(
        "{}",
        super::gate(
            "backlog",
            &format!(
                "bytes the logs' backlogs pass three backlogs, the most one commit added to each log and the open draft's slack by, batches of 16 900000 B values beside 100 B ones (at most {logged} B reached, {unretired} commits on a frozen log a whole payment left)"
            ),
            "bytes",
            (16, 100),
            (passed, passed),
            "= 0",
            passed == 0 && unretired == 0,
        )
    );
    Ok(pass && passed == 0 && unretired == 0 && singles()?)
}

/// docs/spec/storage/lsm.yaml, Backlog: a commit of many tiny entries reserves no more than the
/// bound with their own storage; and a commit after one past three backlogs, the store reopened
/// between or not, passes and reserves nothing past the bound, both reaching the same bytes.
fn singles() -> Result<bool, Error> {
    let (exceeded, peak) = tiny()?;
    println!(
        "{}",
        super::gate(
            "backlog",
            &format!(
                "bytes the logs reserve past what their backlogs may reach after a commit, the open draft's laid bytes, an installing sort's new run and the entries' own storage, a commit of 500000 4 B keys with 1 B values (at most {peak} B reserved)"
            ),
            "bytes",
            (1, 1),
            (exceeded, exceeded),
            "= 0",
            exceeded == 0,
        )
    );
    let mut reopens = exceeded == 0;
    let [before, after] = [fresh()?, {
        let replayed = installed()?;
        let after = fresh()?;
        println!(
            "{}",
            super::gate(
                "backlog",
                &format!(
                    "bytes reserved past the bound by an open replaying a sort's install after commits of 3 and 16 900000 B values (at most {} B reserved)",
                    replayed.1
                ),
                "bytes",
                (1, 1),
                (replayed.0, replayed.0),
                "= 0",
                replayed.0 == 0,
            )
        );
        reopens &= replayed.0 == 0;
        after
    }];
    println!(
        "{}",
        super::gate(
            "backlog",
            &format!(
                "bytes a fresh store's 1 B commit reserves past the bound, and the most it reserves, before and after another store's open replayed a sort's install (at most {} and {} B reserved)",
                before.1, after.1
            ),
            "bytes",
            (1, 1),
            (before.0, after.0),
            "= 0, the same most reserved",
            before == (0, after.1) && after.0 == 0,
        )
    );
    reopens &= before == (0, after.1) && after.0 == 0;
    let [
        (kept, kept_logged, kept_over),
        (opened, opened_logged, opened_over),
    ] = [reopened(false)?, reopened(true)?];
    for (case, passed, over) in [
        ("kept open", kept, kept_over),
        ("reopened", opened, opened_over),
    ] {
        println!(
            "{}",
            super::gate(
                "backlog",
                &format!(
                    "bytes the logs' backlogs pass three backlogs, the most one commit added to each log and the open draft's slack by, a 100 B commit after one of 16 900000 B values, {case} between (at most {kept_logged} and {opened_logged} B reached)"
                ),
                "bytes",
                (1, 1),
                (passed, passed),
                "= 0, both reaching the same bytes, nothing reserved past the bound",
                passed == 0 && over == 0 && kept_logged == opened_logged,
            )
        );
        reopens &= passed == 0 && over == 0 && kept_logged == opened_logged;
    }
    Ok(reopens)
}

/// A fresh store's one-byte commit and its host's step: answers the most its logs reserved past their
/// bound and the most they reserved (docs/spec/storage/lsm.yaml, Backlog).
fn fresh() -> Result<(u64, u64), Error> {
    let engine = Arc::new(Engine::spooled(
        Arc::new(MemoryIo::new()),
        "fresh",
        Options::default(),
    )?);
    lsm::counted::REPLACED.store(0, Ordering::Relaxed);
    lsm::counted::EXCEEDED.store(0, Ordering::Relaxed);
    let mut txn = engine.transaction();
    txn.write(key(0), vec![1]);
    txn.commit(false)?;
    host(&engine, Wake::Commit)?;
    engine.logged()?;
    Ok((
        lsm::counted::EXCEEDED.load(Ordering::Relaxed),
        lsm::counted::REPLACED.load(Ordering::Relaxed),
    ))
}

/// Commits of 3 and then 16 incompressible 900,000-byte values, each with its host's step, then a
/// reopen whose replay installs a sort: answers the most the logs reserved past their bound and the
/// most they reserved, through the open (docs/spec/storage/lsm.yaml, Backlog).
fn installed() -> Result<(u64, u64), Error> {
    let io: Arc<dyn Io> = Arc::new(MemoryIo::new());
    let engine = Arc::new(Engine::spooled(
        Arc::clone(&io),
        "installed",
        Options::default(),
    )?);
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut at = 0;
    for count in [3, 16] {
        let mut txn = engine.transaction();
        for _ in 0..count {
            let value = (0..900_000)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    state.to_le_bytes()[0]
                })
                .collect::<Vec<u8>>();
            txn.write(key(at), value);
            at += 1;
        }
        txn.commit(false)?;
        host(&engine, Wake::Commit)?;
    }
    drop(engine);
    lsm::counted::REPLACED.store(0, Ordering::Relaxed);
    lsm::counted::EXCEEDED.store(0, Ordering::Relaxed);
    let engine = Engine::spooled(io, "installed", Options::default())?;
    engine.logged()?;
    drop(engine);
    Ok((
        lsm::counted::EXCEEDED.load(Ordering::Relaxed),
        lsm::counted::REPLACED.load(Ordering::Relaxed),
    ))
}

/// One commit of 500,000 four-byte keys with one-byte values and its host's step: answers the most
/// the logs reserved past their bound and the most they reserved, so an entry's own storage, which
/// its journal does not record, is in the bound (docs/spec/storage/lsm.yaml, Backlog).
fn tiny() -> Result<(u64, u64), Error> {
    let engine = Arc::new(Engine::spooled(
        Arc::new(MemoryIo::new()),
        "tiny",
        Options::default(),
    )?);
    lsm::counted::REPLACED.store(0, Ordering::Relaxed);
    lsm::counted::EXCEEDED.store(0, Ordering::Relaxed);
    let mut txn = engine.transaction();
    for at in 0..500_000_u32 {
        txn.write(at.to_be_bytes(), vec![(at % 251) as u8]);
    }
    txn.commit(false)?;
    engine.logged()?;
    host(&engine, Wake::Commit)?;
    engine.logged()?;
    Ok((
        lsm::counted::EXCEEDED.load(Ordering::Relaxed),
        lsm::counted::REPLACED.load(Ordering::Relaxed),
    ))
}

/// A commit of 16 incompressible 900,000-byte values and its host's step, the store reopened
/// between or not, then a 100-byte commit: answers the most the logs passed three backlogs, the
/// most one commit added to each log and the open draft's slack by, and the most they reached,
/// and the most they reserved past their bound, so an open's replay counts what each replayed commit
/// added and a commit's samples follow its own crossing (docs/spec/storage/lsm.yaml, Backlog).
fn reopened(reopen: bool) -> Result<(u64, u64, u64), Error> {
    let io: Arc<dyn Io> = Arc::new(MemoryIo::new());
    let mut engine = Arc::new(Engine::spooled(
        Arc::clone(&io),
        "reopened",
        Options::default(),
    )?);
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut fill = |size: usize| {
        (0..size)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()[0]
            })
            .collect::<Vec<u8>>()
    };
    lsm::counted::LOGGED.store(0, Ordering::Relaxed);
    lsm::counted::PASSED.store(0, Ordering::Relaxed);
    lsm::counted::EXCEEDED.store(0, Ordering::Relaxed);
    let mut txn = engine.transaction();
    for at in 0..16 {
        txn.write(key(at), fill(900_000));
    }
    txn.commit(false)?;
    host(&engine, Wake::Commit)?;
    if reopen {
        drop(engine);
        engine = Arc::new(Engine::spooled(io, "reopened", Options::default())?);
    }
    let mut txn = engine.transaction();
    txn.write(key(16), fill(100));
    txn.commit(false)?;
    host(&engine, Wake::Commit)?;
    Ok((
        lsm::counted::PASSED.load(Ordering::Relaxed),
        lsm::counted::LOGGED.load(Ordering::Relaxed),
        lsm::counted::EXCEEDED.load(Ordering::Relaxed),
    ))
}

/// A commit of 16 incompressible 900,000-byte values, past three backlogs alone, a 100-byte one,
/// another of 16 900,000-byte values and then 101 100-byte ones, every commit followed by its
/// host's step: answers the most the logs passed three backlogs, the most one commit added to each
/// log and the open draft's slack by, the most they reached, and the commits that landed on a frozen
/// log a whole payment left.
fn mixed() -> Result<(u64, u64, u64), Error> {
    let engine = Arc::new(Engine::spooled(
        Arc::new(MemoryIo::new()),
        "mixed",
        Options::default(),
    )?);
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut fill = |size: usize| {
        (0..size)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()[0]
            })
            .collect::<Vec<u8>>()
    };
    lsm::counted::LOGGED.store(0, Ordering::Relaxed);
    lsm::counted::PASSED.store(0, Ordering::Relaxed);
    lsm::counted::UNRETIRED.store(0, Ordering::Relaxed);
    let mut at = 0;
    for batch in [16, 1, 16, 1] {
        let size = if batch == 1 { 100 } else { 900_000 };
        let mut txn = engine.transaction();
        for _ in 0..batch {
            txn.write(key(at), fill(size));
            at += 1;
        }
        txn.commit(false)?;
        host(&engine, Wake::Commit)?;
    }
    for _ in 0..100 {
        let mut txn = engine.transaction();
        txn.write(key(at), fill(100));
        at += 1;
        txn.commit(false)?;
        host(&engine, Wake::Commit)?;
    }
    Ok((
        lsm::counted::PASSED.load(Ordering::Relaxed),
        lsm::counted::LOGGED.load(Ordering::Relaxed),
        lsm::counted::UNRETIRED.load(Ordering::Relaxed),
    ))
}

/// `bench-store scale lsm backlog`: the backlog rows alone (docs/spec/storage/lsm.yaml, Backlog).
pub fn backlog() -> ExitCode {
    match backlogs() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("scale: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `bench-store scale lsm bound`: the file bound's rows alone (docs/spec/storage/lsm.yaml, Bounded).
pub fn bound() -> ExitCode {
    match bounds(60_000) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("scale: {error}");
            ExitCode::FAILURE
        }
    }
}

/// docs/spec/storage/lsm.yaml, Bounded: a writer streams `n` and `10n` scattered rows with no
/// idle wake, so merges lag as far as the engine's payments let them, and a fold waits on none of
/// them, the store's files staying within its pool. Reported: the most files held, and the
/// filter probes and block misses a point read of a written row makes.
fn bounds(n: u32) -> Result<bool, Error> {
    let (small, large) = (bounded(n)?, bounded(10 * n)?);
    for (n, out) in [(n, &small), (10 * n, &large)] {
        println!(
            "bound n={n} files={} levels={} bound={} filter probes a read x100={} most={} block misses a read x1000={}",
            out.files, out.levels, out.bound, out.probes, out.most, out.misses,
        );
    }
    let mut pass = bench_trace::none(
        "P7",
        "a fold waits on no merge while a writer streams",
        "steps a fold waited",
        u64::from(n),
        small.waited,
        large.waited,
    );
    pass &= bench_trace::within(
        "P7",
        "a streaming writer's store holds files within its pool's bound",
        "files",
        u64::from(n),
        small.bound.max(large.bound) as u64,
        small.files as u64,
        large.files as u64,
    );
    Ok(pass)
}

struct Bounded {
    files: usize,
    levels: usize,
    bound: usize,
    probes: u64,
    most: u64,
    misses: u64,
    waited: u64,
}

fn scattered(at: u32) -> Vec<u8> {
    (u64::from(at).wrapping_mul(0x9e37_79b9_7f4a_7c15))
        .to_be_bytes()
        .to_vec()
}

fn bounded(n: u32) -> Result<Bounded, Error> {
    let memory: Arc<dyn Io> = Arc::new(MemoryIo::new());
    let slots = (0..48)
        .map(|slot| memory.open(&format!("slot-{slot}")))
        .collect::<Result<Vec<_>, Error>>()?;
    let io: Arc<dyn Io> = Arc::new(lsm::PoolIo::open(slots)?);
    let options = Options {
        backlog: 64 * 1024,
        ..Options::default()
    };
    let engine = Arc::new(Engine::spooled(io, "bound", options)?);
    lsm::counted::WAITED.store(0, Ordering::Relaxed);
    let mut out = Bounded {
        files: 0,
        levels: 0,
        bound: 0,
        probes: 0,
        most: 0,
        misses: 0,
        waited: 0,
    };
    let (mut probes, mut misses, mut reads) = (0_u64, 0_u64, 0_u64);
    let samples = 40;
    let every = (n / BATCH / samples).max(1);
    let mut random = 0x2545_f491_4f6c_dd1d_u64;
    for (commit, start) in (0..n).step_by(BATCH as usize).enumerate() {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(n) {
            txn.write(scattered(at), vec![(at % 251) as u8; VALUE]);
        }
        txn.commit(false)?;
        host(&engine, Wake::Commit)?;
        let [files, levels, bound] = engine.files()?;
        out.files = out.files.max(files);
        out.levels = out.levels.max(levels);
        out.bound = out.bound.max(bound);
        if u32::try_from(commit).unwrap_or(u32::MAX) % every == every - 1 {
            let written = start + BATCH;
            let (filtered, missing) = (
                lsm::counted::FILTERED.load(Ordering::Relaxed),
                engine.counters().misses,
            );
            for _ in 0..200 {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                let at = u32::try_from(random % u64::from(written)).unwrap_or(0);
                let txn = engine.transaction();
                txn.read_as(&scattered(at), lsm::Admit::Cache, &mut |_| {})?;
            }
            let here = lsm::counted::FILTERED.load(Ordering::Relaxed) - filtered;
            probes += here;
            misses += engine.counters().misses - missing;
            reads += 200;
            out.most = out.most.max(here / 2);
        }
    }
    out.probes = probes * 100 / reads.max(1);
    out.misses = misses * 1000 / reads.max(1);
    out.waited = lsm::counted::WAITED.load(Ordering::Relaxed);
    Ok(out)
}

/// Folds one incompressible value larger than the builder's write alone and answers the times
/// its write buffer grew past what a hold reserved.
fn lone() -> Result<u64, Error> {
    let engine = Arc::new(Engine::spooled(
        Arc::new(MemoryIo::new()),
        "lone",
        Options::default(),
    )?);
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let value = (0..600_000)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect::<Vec<u8>>();
    let mut txn = engine.transaction();
    txn.write(key(0), value);
    txn.commit(false)?;
    let outgrown = lsm::counted::OUTGROWN.load(Ordering::Relaxed);
    engine.maintenance().hidden()?;
    host(&engine, Wake::Idle)?;
    Ok(lsm::counted::OUTGROWN.load(Ordering::Relaxed) - outgrown)
}

/// The builder's scratch is reserved once a store, not once a segment: at `n` and `10n` writes
/// each folded alone, the scratch reserved stays flat, and so do the bytes allocated a write.
pub fn built(n: u32) -> Result<bool, Error> {
    let (small, large) = (stepped(n)?, stepped(10 * n)?);
    let reserved = super::flat(
        "built",
        "builder scratch reserved",
        "reservations",
        u64::from(n),
        small.0,
        large.0,
    );
    let allocated = super::flat(
        "built",
        "bytes allocated a write, its steps run",
        "bytes",
        u64::from(n),
        small.1,
        large.1,
    );
    let fold = super::flat(
        "built",
        "bytes one write, its commit, hide and fold, allocates (median)",
        "bytes",
        u64::from(n),
        small.2,
        large.2,
    );
    let outgrown = lone()?;
    let held = outgrown == 0;
    println!(
        "{}",
        super::gate(
            "built",
            "write buffer growths no hold reserved, one 600,000 B value folded alone",
            "growths",
            (1, 1),
            (outgrown, outgrown),
            "0",
            held,
        )
    );
    let (_, short) = retained(40 * n, 0)?;
    let (kept, wide) = retained(10 * n, 1024)?;
    let written = short > 0 && wide > 0 && wide <= short;
    println!(
        "{}",
        super::gate(
            "built",
            "write buffer a sealed builder of 1 KiB keys keeps",
            "bytes",
            (u64::from(40 * n), u64::from(10 * n)),
            (short, wide),
            "<= the buffer of short keys under one backlog, both sealed",
            written,
        )
    );
    let reusable = kept <= LISTS;
    println!(
        "{}",
        super::gate(
            "built",
            "index pages a sealed builder's scratch keeps",
            "pages",
            (u64::from(n), u64::from(n)),
            (kept, kept),
            &format!("<= {LISTS}: one page a list"),
            reusable,
        )
    );
    Ok(reserved & allocated & fold & held & reusable & written)
}

/// The page lists a builder's scratch keeps: each `Closed` list's places, its first keys' places
/// and their bytes, for blocks and for partitions.
const LISTS: u64 = 6;

/// The index pages and the write buffer a builder's scratch keeps once its segments are sealed:
/// `n` rows of keys `width` bytes wide (unpadded at 0) written and folded, 1 KiB keys into
/// segments of many partitions, whose first keys fill many pages.
fn retained(n: u32, width: usize) -> Result<(u64, u64), Error> {
    let engine = Arc::new(Engine::spooled(
        Arc::new(MemoryIo::new()),
        "retained",
        Options::default(),
    )?);
    lsm::counted::RETAINED.store(0, Ordering::Relaxed);
    lsm::counted::WRITTEN.store(0, Ordering::Relaxed);
    for start in (0..n).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(n) {
            let mut wide = key(at);
            if width > 0 {
                wide.resize(width, b'x');
            }
            txn.write(wide, vec![(at % 251) as u8; VALUE]);
        }
        txn.commit(false)?;
        host(&engine, Wake::Commit)?;
    }
    host(&engine, Wake::Idle)?;
    Ok((
        lsm::counted::RETAINED.load(Ordering::Relaxed),
        lsm::counted::WRITTEN.load(Ordering::Relaxed),
    ))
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

/// The steps of one scan in hundredths and the bytes written per byte changed in hundredths, of a
/// queue or an index churn of `n` operations.
struct Drained {
    steps: u64,
    amplified: u64,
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
    let engine = Arc::new(Engine::spooled(shared, "drain", options)?);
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
                if at >= DEPTH
                    && let Some(head) = scan(&engine, b"q", b"r", 1)?
                {
                    let mut txn = engine.transaction();
                    changed += head.len() as u64;
                    txn.delete(head);
                    txn.commit(false)?;
                    host(&engine, Wake::Commit)?;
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
    Ok(Drained {
        steps: 100 * steps / scans.max(1),
        amplified: 100 * counts.read().iter().map(|tally| tally.bytes).sum::<u64>()
            / changed.max(1),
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
    }
    Ok(pass)
}

/// Entries parsed, entries returned and allocations per scan of `limit` over a store of `n`
/// rows at rest, from 100 keys spread across it, each in a fresh transaction lent what the one
/// before set up, as the store lends it.
fn scanned(n: u32, limits: &[usize]) -> Result<Vec<(u64, u64, u64)>, Error> {
    let options = Options {
        backlog: BACKLOG,
        ..Options::default()
    };
    let io: Arc<dyn Io> = Arc::new(MemoryIo::new());
    let engine = Arc::new(Engine::spooled(Arc::clone(&io), "scanned", options)?);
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
    let engine = Arc::new(Engine::spooled(io, "scanned", options)?);
    host(&engine, Wake::Idle)?;
    let mut out = Vec::new();
    let mut scratch: Option<Box<lsm::Scratch>> = None;
    for &limit in limits {
        let before = engine.counters().decoded;
        let (mut returned, mut allocations) = (0u64, 0u64);
        for probe in 0..100 {
            let from = key(probe * (n / 100) + 7);
            let txn = engine.transaction();
            txn.lend(scratch);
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
            scratch = txn.scratch();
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

/// What one read cost, averaged over its probes: blocks and partitions decoded from files, the
/// bytes the files were asked for, the entries parsed from blocks, and allocations and the bytes
/// they asked for.
#[derive(Clone, Copy, Default)]
struct Read {
    misses: u64,
    fetched: u64,
    parsed: u64,
    allocations: u64,
    allocated: u64,
    /// A cold open's alone: its segments' footers and the tables it keeps resident.
    held: u64,
}

/// A cold open, then cold and warm point reads and scans of sixteen, over a store of `n` rows at
/// rest, each read from one of 100 keys spread across it: a cold read follows `uncache`, a warm
/// one the same read.
fn reads(n: u32) -> Result<[Read; 5], Error> {
    let counts: &'static Counts = Box::leak(Box::default());
    let io: Arc<dyn Io> = Arc::new(Counted::new(Arc::new(MemoryIo::new()), counts));
    let options = Options {
        backlog: BACKLOG,
        ..Options::default()
    };
    let engine = Arc::new(Engine::spooled(Arc::clone(&io), "reads", options)?);
    for start in (0..n).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(n) {
            txn.write(key(at), vec![(at % 251) as u8; VALUE]);
        }
        txn.commit(false)?;
        host(&engine, Wake::Commit)?;
    }
    host(&engine, Wake::Idle)?;
    engine.close()?;
    drop(engine);
    let fetched = || counts.read()[Class::Segment as usize].fetched;
    let (bytes, open) = (fetched(), 0);
    let (usage, opened) = HEAP.measure(|| Engine::spooled(Arc::clone(&io), "reads", options));
    let engine = Arc::new(opened?);
    let [_, _, tables, segments, ..] = engine.resident()?;
    let mut out = [Read::default(); 5];
    out[open] = Read {
        misses: engine.counters().misses,
        fetched: fetched() - bytes,
        parsed: 0,
        allocations: usage.blocks,
        allocated: usage.allocated,
        held: segments * lsm::FOOTER as u64 + tables,
    };
    let mut scratch: Option<Box<lsm::Scratch>> = None;
    for (slot, cold, limit) in [(1, true, 0), (2, false, 0), (3, true, 16), (4, false, 16)] {
        let mut total = Read::default();
        for probe in 0..100 {
            let at = key(probe * (n / 100) + 7);
            let txn = engine.transaction();
            txn.lend(scratch);
            let once = || {
                if limit == 0 {
                    txn.read_as(&at, lsm::Admit::Cache, &mut |_| {}).map(drop)
                } else {
                    txn.visit(
                        Bound::Included(&at),
                        Bound::Unbounded,
                        Order::Asc,
                        limit,
                        &mut |_, _| ControlFlow::Continue(()),
                    )
                }
            };
            if cold {
                engine.uncache();
            } else {
                once()?;
            }
            let (before, bytes) = (engine.counters(), fetched());
            let (usage, read) = HEAP.measure(once);
            read?;
            scratch = txn.scratch();
            let after = engine.counters();
            total.misses += after.misses - before.misses;
            total.fetched += fetched() - bytes;
            total.parsed += after.decoded - before.decoded;
            total.allocations += usage.blocks;
            total.allocated += usage.allocated;
        }
        out[slot] = Read {
            misses: total.misses / 100,
            fetched: total.fetched / 100,
            parsed: total.parsed / 100,
            allocations: total.allocations / 100,
            allocated: total.allocated / 100,
            held: 0,
        };
    }
    Ok(out)
}

/// The read gates at `n` and `10n`: what a cold open, a point read and a scan of sixteen cost,
/// cold and warm, each flat, but for the bytes a cold open fetches. Those are each segment's
/// footer and its table, which the open keeps resident (docs/spec/storage/segments.md,
/// Partitions): they grow with the depth at rest and the partitions, and every read routes and
/// every commit paces by them, so deferring them moves their bytes and saves none; the open is
/// held to fetching nothing past them (docs/spec/principles.yaml, Usage).
fn read(n: u32) -> Result<bool, Error> {
    const NAMES: [&str; 5] = [
        "cold open",
        "cold get",
        "warm get",
        "cold scan 16",
        "warm scan 16",
    ];
    let (small, large) = (reads(n)?, reads(10 * n)?);
    let mut pass = true;
    for ((name, small), large) in NAMES.iter().zip(small).zip(large) {
        if *name == "cold open" {
            let held = small.fetched <= small.held && large.fetched <= large.held;
            println!(
                "{}",
                super::gate(
                    "read",
                    name,
                    "fetched bytes",
                    (u64::from(n), 10 * u64::from(n)),
                    (small.fetched, large.fetched),
                    &format!(
                        "<= footers and resident tables ({}, {})",
                        small.held, large.held
                    ),
                    held,
                )
            );
            pass &= held;
        } else {
            pass &= super::flat(
                "read",
                name,
                "fetched bytes",
                u64::from(n),
                small.fetched,
                large.fetched,
            );
        }
        for (unit, small, large) in [
            ("decoded", small.misses, large.misses),
            ("parsed", small.parsed, large.parsed),
            ("allocations", small.allocations, large.allocations),
            ("allocated bytes", small.allocated, large.allocated),
        ] {
            pass &= super::flat("read", name, unit, u64::from(n), small, large);
        }
    }
    Ok(pass)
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

/// Entries a first page steps onto once the `n` rows before it are deleted, with no close since:
/// the deletions since the last clear's freeze, which the dead count calls once they weigh a
/// step's work, so a page and a step's worth of them at most, wherever the deletions stopped
/// (docs/spec/storage/segments.md, Clear).
fn walked(n: u32) -> Result<u64, Error> {
    let io: Arc<dyn Io> = Arc::new(MemoryIo::new());
    let engine = Arc::new(Engine::spooled(io, "walked", Options::default())?);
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

/// What a row's kilobyte holds: one byte, a short pattern, or bytes nothing repeats.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fill {
    Constant,
    Repeated,
    Drawn,
}

impl Fill {
    const ALL: [(Self, &'static str); 3] = [
        (Self::Constant, "constant"),
        (Self::Repeated, "repeated"),
        (Self::Drawn, "drawn"),
    ];

    fn value(self, at: u32) -> Vec<u8> {
        const SIZE: usize = 1024;
        match self {
            Self::Constant => vec![(at % 251) as u8; SIZE],
            Self::Repeated => (0..16u8)
                .cycle()
                .take(SIZE)
                .map(|byte| byte + (at % 7) as u8)
                .collect(),
            Self::Drawn => {
                let mut random = u64::from(at).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
                (0..SIZE)
                    .map(|_| {
                        random ^= random << 13;
                        random ^= random >> 7;
                        random ^= random << 17;
                        random.to_le_bytes()[0]
                    })
                    .collect()
            }
        }
    }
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

fn misread(txn: &lsm::Transaction, rows: &Rows, n: u32) -> Result<u64, Error> {
    let mut wrong = 0;
    let whole: Vec<lsm::Row> = rows.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let read = txn.scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)?;
    wrong += u64::from(read != whole);
    let read = txn.scan(Bound::Unbounded, Bound::Unbounded, Order::Desc, usize::MAX)?;
    wrong += u64::from(!read.iter().eq(whole.iter().rev()));
    for at in (0..n).step_by(3) {
        let from = key(at);
        let read = txn.scan(Bound::Included(&from), Bound::Unbounded, Order::Asc, 24)?;
        let expected = rows.range::<[u8], _>((Bound::Included(&from[..]), Bound::Unbounded));
        wrong += u64::from(!read.iter().map(|(k, v)| (k, v)).eq(expected.take(24)));
        let read = txn.scan(Bound::Unbounded, Bound::Excluded(&from), Order::Desc, 24)?;
        let expected = rows.range::<[u8], _>((Bound::Unbounded, Bound::Excluded(&from[..])));
        wrong += u64::from(!read.iter().map(|(k, v)| (k, v)).eq(expected.rev().take(24)));
    }
    Ok(wrong)
}

/// Kilobyte rows a range deletion takes, so a clear merges every segment at every size.
const FILLER: u32 = 320;

/// Range deletions of zero to four keys over `n` rows, scanned beside a memtable and a transaction,
/// then merged: answers the scans that misread and the segments left.
fn sought(n: u32, fill: Fill) -> Result<(u64, u64, u64), Error> {
    let io: Arc<dyn Io> = Arc::new(MemoryIo::new());
    let reopen = || Engine::open(Arc::clone(&io), "sought").map(Arc::new);
    let mut random = 0x2545_f491_4f6c_dd1du64;
    let mut draw = |below: u64| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        u32::try_from(random % below).unwrap_or(0)
    };
    let mut rows = Rows::new();
    let engine = reopen()?;
    for start in (0..n).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(n) {
            let value = vec![(at % 251) as u8; 8 + (at % 5) as usize];
            txn.write(key(at), value.clone());
            rows.insert(key(at), value);
        }
        txn.commit(false)?;
    }
    for at in 0..FILLER {
        let mut txn = engine.transaction();
        txn.write(format!("y{at:08}"), fill.value(at));
        txn.commit(false)?;
    }
    engine.close()?;
    drop(engine);
    let engine = reopen()?;
    let mut txn = engine.transaction();
    let mut at = 0;
    while at < n {
        let length = draw(5);
        let (lower, upper) = if length == 0 {
            let (mut lower, mut upper) = (key(at), key(at));
            lower.push(0);
            upper.push(1);
            (lower, upper)
        } else {
            (key(at), key(at + length))
        };
        rows.retain(|key, _| *key < lower || *key >= upper);
        txn.delete_range(lower, upper);
        at += length + draw(2) + 1;
    }
    txn.delete_range(b"y", b"z");
    txn.commit(false)?;
    engine.close()?;
    drop(engine);
    let engine = reopen()?;
    let mut txn = engine.transaction();
    for at in (0..n).step_by(11) {
        txn.write(key(at), vec![7]);
        rows.insert(key(at), vec![7]);
    }
    for at in (5..n).step_by(13) {
        txn.delete(key(at));
        rows.remove(&key(at));
    }
    txn.commit(false)?;
    let mut txn = engine.transaction();
    for at in (3..n).step_by(17) {
        txn.write(key(at), vec![9]);
        rows.insert(key(at), vec![9]);
    }
    for at in (8..n).step_by(19) {
        txn.delete(key(at));
        rows.remove(&key(at));
    }
    let mut wrong = misread(&txn, &rows, n)?;
    txn.commit(false)?;
    engine.close()?;
    drop(engine);
    let engine = reopen()?;
    host(&engine, Wake::Idle)?;
    wrong += misread(&engine.transaction(), &rows, n)?;
    let segments = io
        .names()?
        .iter()
        .filter(|name| name.contains(".segment."))
        .count();
    let before = engine.steps();
    engine.transaction().visit(
        Bound::Included(b"y"),
        Bound::Unbounded,
        Order::Asc,
        64,
        &mut |_, _| ControlFlow::Continue(()),
    )?;
    Ok((wrong, segments as u64, engine.steps() - before))
}

fn seeks(n: u32) -> Result<bool, Error> {
    let mut pass = true;
    for (fill, name) in Fill::ALL {
        let (small, large) = (sought(n, fill)?, sought(10 * n, fill)?);
        let sizes = (u64::from(n), 10 * u64::from(n));
        let merged = small.1 == 1 && large.1 == 1;
        println!(
            "{}",
            super::gate(
                "seek",
                &format!("{name} rows: segments left once merged past range deletions"),
                "segments",
                sizes,
                (small.1, large.1),
                "= 1",
                merged,
            )
        );
        pass &= merged
            & super::flat(
                "seek",
                &format!("{name} rows: entries a walk past the deleted range steps onto"),
                "entries",
                u64::from(n),
                small.2,
                large.2,
            )
            & super::none(
                "seek",
                &format!("{name} rows: scans past range deletions misread"),
                "scans",
                u64::from(n),
                small.0,
                large.0,
            );
    }
    Ok(pass)
}

struct Closed {
    syncs: u64,
    orders: u64,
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
    let opened = counts.read();
    drop(Engine::open(Arc::clone(&shared), "closed")?);
    let log = counts.read()[Class::Log as usize].since(opened[Class::Log as usize]);
    Ok(Closed {
        syncs: Class::ALL.iter().map(|&at| took(at).syncs).sum(),
        orders: Class::ALL.iter().map(|&at| took(at).orders).sum(),
        replayed: log.fetched,
        cut: log.truncates + log.orders,
    })
}

/// The segment bytes a fold's read of one block fetches after a close's write read that block,
/// found `cached` or missed, and the cache evicted what it holds before the fold, over `n` rows at
/// rest.
fn rehit(n: u32, cached: bool) -> Result<u64, Error> {
    let counts: &'static Counts = Box::leak(Box::default());
    let io: Arc<dyn Io> = Arc::new(Counted::new(Arc::new(MemoryIo::new()), counts));
    let options = Options {
        backlog: BACKLOG,
        cache: 16 * 1024,
        ..Options::default()
    };
    let engine = Arc::new(Engine::spooled(io, "rehit", options)?);
    for start in (0..n).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(n) {
            txn.write(key(at), vec![(at % 251) as u8; VALUE]);
        }
        txn.commit(false)?;
        host(&engine, Wake::Commit)?;
    }
    host(&engine, Wake::Idle)?;
    let read = |at: u32, admit: lsm::Admit| {
        engine
            .transaction()
            .read_as(&key(at), admit, &mut |_| {})
            .map(drop)
    };
    if cached {
        read(0, lsm::Admit::Cache)?;
    }
    engine.hold_close();
    read(0, lsm::Admit::Index)?;
    for at in 1..n {
        read(at, lsm::Admit::Cache)?;
    }
    let fetched = || counts.read()[Class::Segment as usize].fetched;
    let before = fetched();
    read(0, lsm::Admit::Pass)?;
    Ok(fetched() - before)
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

/// A write past a barrier whose earlier writes a cut lost: it never lands, torn or whole.
const BROKEN: u8 = 3;

/// A fate: 2 landed, 1 torn in half, 0 lost, or `BROKEN`.
fn fates(ops: &[Taped], seed: u64) -> Vec<u8> {
    let last_order = ops
        .iter()
        .rposition(|op| matches!(op, Taped::Sync { .. }))
        .map_or_default(|sync| {
            ops[..sync]
                .iter()
                .rposition(|op| matches!(op, Taped::Order))
                .map_or_default(|order| order + 1)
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
                (true, _) => BROKEN,
                (_, 0) => 0,
                (_, 1) => 2,
                _ => [0, 1, 2, 2][(random % 4) as usize],
            };
            lost |= fate != 2 && !matches!(op, Taped::Order | Taped::Sync { .. });
            fate
        })
        .collect()
}

/// The image a cut leaves, and whether it lost a truncate of the journal's file: a retire
/// whose frames below the retired sequence the next open finds again.
fn cut_image(ops: &[Taped], seed: u64) -> Result<(MemoryIo, bool), Error> {
    let io = MemoryIo::new();
    let mut retired = false;
    for (op, fate) in ops.iter().zip(fates(ops, seed)) {
        match op {
            Taped::Truncate { file, .. } if !matches!(fate, 1 | 2) => {
                retired |= file.ends_with(".log.spool");
            }
            Taped::Write { file, at, bytes } => {
                let landed = match fate {
                    2 => bytes.as_slice(),
                    1 => &bytes[..bytes.len() / 2],
                    _ => &[],
                };
                if !landed.is_empty() {
                    io.open(file)?.write(*at, landed)?;
                }
            }
            Taped::Truncate { file, size } if matches!(fate, 1 | 2) => {
                io.open(file)?.truncate(*size)?;
            }
            Taped::Delete { file } if matches!(fate, 1 | 2) => io.delete(file)?,
            _ => {}
        }
    }
    Ok((io, retired))
}

type Rows = BTreeMap<Vec<u8>, Vec<u8>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scripted {
    Held,
    Folded,
    Cleared,
    Marked,
    Beside,
    Raced,
    Landed,
    Called,
    Merged,
}

const CLEARING: u32 = 24;
/// The steps a race's commits land between, each deleting a row, idle or not.
const RACED: u32 = 20;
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

fn apply_between(
    scripted: Scripted,
    step: u32,
    (counters, landed): (lsm::Counters, u64),
    txn: &mut lsm::Transaction,
    rows: &mut Rows,
) -> bool {
    let merging = counters.planned > counters.published;
    let past = usize::try_from(BACKLOG).unwrap_or(usize::MAX);
    match scripted {
        Scripted::Beside if counters.planned == 0 && step < 512 => {
            let value = vec![(step % 251) as u8; past];
            txn.write(key(100 + step), value.clone());
            rows.insert(key(100 + step), value);
            true
        }
        Scripted::Raced if step < RACED => {
            txn.delete(key(40 + step));
            rows.remove(&key(40 + step));
            if step % 2 == 0 {
                txn.write(key(step), vec![1; 8]);
                rows.insert(key(step), vec![1; 8]);
            }
            true
        }
        Scripted::Landed if counters.published == 0 && step < 512 => {
            let size = if merging && landed == 2 { past } else { 8 };
            let value = vec![(step % 251) as u8; size];
            txn.write(key(step % 40), value.clone());
            rows.insert(key(step % 40), value);
            true
        }
        _ => false,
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
    landed: u64,
    misread: u64,
}

impl Script {
    fn commit(&mut self, txn: lsm::Transaction, rows: &mut Rows, next: Rows) {
        if txn.commit(false).is_err() {
            self.failed = true;
            return;
        }
        *rows = next;
        self.states.push(rows.clone());
        self.committed.push(self.tape.len());
    }
}

fn misreads(engine: &Arc<Engine>, rows: &Rows) -> u64 {
    let txn = engine.transaction();
    (0..100)
        .filter(|at| txn.read(&key(*at)).ok() != Some(rows.get(&key(*at)).cloned()))
        .count() as u64
}

fn clear(
    engine: &Arc<Engine>,
    scripted: Scripted,
    fail: usize,
    made: &mut Script,
    rows: &mut Rows,
) {
    let maintenance = engine.maintenance();
    // A clear planned while a fold is due inherits the fold's debt and publishes within its step:
    // the fold settles first, so the clear's merge spans the steps commits land between.
    if scripted == Scripted::Landed {
        while engine.logs().is_ok_and(|[_, frozen]| frozen > 0) {
            if maintenance.step(lsm::STEP).is_err() {
                made.failed = true;
                break;
            }
        }
    }
    if scripted != Scripted::Cleared {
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
    // docs/spec/storage/segments.md, Clear
    if scripted == Scripted::Landed {
        let mut txn = engine.transaction();
        let mut next = rows.clone();
        for at in 0..4 {
            txn.write(key(at), vec![1; lsm::STEP]);
            next.insert(key(at), vec![1; lsm::STEP]);
        }
        made.commit(txn, rows, next);
    }
    let mut steps = 0;
    let mut halted = false;
    let sliced = matches!(
        scripted,
        Scripted::Beside | Scripted::Landed | Scripted::Called | Scripted::Merged
    );
    loop {
        match maintenance.wake(Wake::Idle) {
            Ok(Next::Step { budget }) => {
                if maintenance.step(if sliced { 1 } else { budget }).is_err() {
                    made.failed = true;
                    break;
                }
            }
            Ok(_) if scripted == Scripted::Raced && steps < RACED => {}
            _ => break,
        }
        let mut txn = engine.transaction();
        let mut next = rows.clone();
        let counters = engine.counters();
        halted = match scripted {
            Scripted::Called => counters.clears > counters.planned,
            Scripted::Merged => counters.planned > counters.published,
            _ => false,
        };
        if halted {
            break;
        }
        if apply_between(
            scripted,
            steps,
            (counters, made.landed),
            &mut txn,
            &mut next,
        ) {
            made.landed += u64::from(counters.planned > counters.published);
            made.commit(txn, rows, next);
            if fail == 0 {
                made.misread += misreads(engine, rows);
            }
        }
        steps += 1;
    }
    let counters = engine.counters();
    made.failed |= match scripted {
        Scripted::Cleared => counters.clears == counters.marked,
        Scripted::Beside => counters.beside == 0,
        Scripted::Raced => counters.marked == 0 || counters.clears <= counters.marked,
        Scripted::Landed => made.landed == 0,
        Scripted::Called | Scripted::Merged => !halted,
        _ => counters.marked == 0,
    };
}

fn script(commits: u32, scripted: Scripted, fail: usize) -> Result<Script, Error> {
    let tape = Arc::new(Tape::default());
    let io: Arc<dyn Io> = Arc::new(TapedIo {
        io: MemoryIo::new(),
        tape: Arc::clone(&tape),
    });
    let options = Options {
        // docs/spec/storage/lsm.yaml, Backlog: Merged's commits stay under a whole payment, which
        // would finish the clear they set up before an idle step meets it.
        backlog: match scripted {
            Scripted::Folded => 512,
            Scripted::Merged => 4 * BACKLOG,
            _ => BACKLOG,
        },
        // docs/spec/storage/lsm.yaml, Bounded: a pool of fifteen files bounds the spooled store at
        // twelve, so a script's folds reach the bound within its few commits.
        files: 15,
        ..Options::default()
    };
    let engine = Arc::new(Engine::spooled(Arc::clone(&io), "cut", options)?);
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
        landed: 0,
        misread: 0,
    };
    for commit in 0..commits {
        let mut txn = engine.transaction();
        let mut next = rows.clone();
        match scripted {
            Scripted::Cleared => apply_clearing(commit, &mut txn, &mut next),
            Scripted::Marked
            | Scripted::Beside
            | Scripted::Raced
            | Scripted::Landed
            | Scripted::Called
            | Scripted::Merged => apply_marked(commit, &mut txn, &mut next),
            Scripted::Held | Scripted::Folded => apply(commit, keys, &mut txn, &mut next),
        }
        made.commit(txn, &mut rows, next);
        if commit == commits / 2 && engine.flush(false).is_ok() {
            made.fences.push((tape.len(), made.states.len() - 1));
        }
        if scripted != Scripted::Held {
            let maintenance = engine.maintenance();
            if let Ok(Next::Step { budget }) = maintenance.wake(Wake::Commit) {
                let budget = if scripted == Scripted::Beside {
                    1
                } else {
                    budget
                };
                made.failed |= maintenance.step(budget).is_err();
            }
        }
    }
    let maintenance = engine.maintenance();
    if !matches!(scripted, Scripted::Held | Scripted::Folded) {
        clear(&engine, scripted, fail, &mut made, &mut rows);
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
    lost: u64,
    doubled: u64,
    unopened: u64,
    again: u64,
    failed: u64,
    landed: u64,
    misread: u64,
    retired: u64,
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
        .map_or_default(|&(_, state)| state);
    let (image, retired) = cut_image(ops, seed)?;
    tally.retired += u64::from(retired);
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
    txn.write(b"after", vec![1]);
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
        Scripted::Folded,
        Scripted::Cleared,
        Scripted::Marked,
        Scripted::Beside,
        Scripted::Raced,
        Scripted::Landed,
        Scripted::Called,
        Scripted::Merged,
    ] {
        let commits = match scripted {
            Scripted::Cleared => CLEARING,
            Scripted::Marked
            | Scripted::Beside
            | Scripted::Raced
            | Scripted::Landed
            | Scripted::Called
            | Scripted::Merged => 14,
            Scripted::Held | Scripted::Folded => commits,
        };
        let made = script(commits, scripted, 0)?;
        if made.failed || made.closed == usize::MAX {
            tally.failed += 1;
        }
        tally.landed += made.landed;
        tally.misread += made.misread;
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

/// Prints the cuts tried, and answers whether each path the scripts must take was taken.
fn tried(n: u32, small: &CutTally, large: &CutTally) -> bool {
    let sizes = (u64::from(n), 10 * u64::from(n));
    let lost = small.retired > 0 && large.retired > 0;
    println!(
        "{}",
        super::gate(
            "close",
            "close: cuts that lost a journal's retire",
            "cuts",
            sizes,
            (small.retired, large.retired),
            "> 0",
            lost
        )
    );
    let held = lost && small.landed > 0 && large.landed > 0;
    println!(
        "{}",
        super::gate(
            "close",
            "close: writes landed between a clear's plan and publish",
            "commits",
            sizes,
            (small.landed, large.landed),
            "> 0",
            held
        )
    );
    held
}

pub fn closing(n: u32) -> Result<bool, Error> {
    let (small, large) = (closed(n)?, closed(10 * n)?);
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
        "close: segment bytes a fold reads past a miss's of a block the close's write found cached",
        "bytes",
        u64::from(25 * n),
        rehit(25 * n, true)?.saturating_sub(rehit(25 * n, false)?),
        rehit(250 * n, true)?.saturating_sub(rehit(250 * n, false)?),
    );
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
    pass &= tried(n, &small, &large);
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
        (
            "a point read between a clear's steps answered otherwise",
            small.misread,
            large.misread,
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

/// Whether the first commit whose sort met a flipped segment block answered `Corrupt`.
pub fn unsorted(n: u32) -> Result<bool, Error> {
    let io: Arc<dyn Io> = Arc::new(MemoryIo::new());
    let options = Options {
        backlog: BACKLOG,
        ..Options::default()
    };
    let engine = Arc::new(Engine::spooled(Arc::clone(&io), "unsorted", options)?);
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
    let engine = Arc::new(Engine::spooled(Arc::clone(&io), "unsorted", options)?);
    for name in io.names()? {
        if name.contains(".segment.") {
            let file = io.open(&name)?;
            let mut bytes = vec![0; usize::try_from(file.size()?).unwrap_or_default()];
            file.read(0, &mut bytes)?;
            for at in (0..bytes.len()).step_by(512) {
                bytes[at] ^= 0xff;
            }
            file.write(0, &bytes)?;
        }
    }
    let mut met = None;
    for start in (0..n).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(n) {
            txn.delete(key(at));
        }
        if let Err(error) = txn.commit(false) {
            met = Some(error);
            break;
        }
    }
    let pass = matches!(met, Some(Error::Corrupt { .. }));
    println!(
        "{}",
        super::gate(
            "sort",
            "a sort past damage answers Corrupt",
            "commits",
            (u64::from(n), u64::from(n)),
            (u64::from(pass), u64::from(pass)),
            "= 1",
            pass,
        )
    );
    Ok(pass)
}

/// What the reads of write transactions over `n` rows at rest fetched past what they do not hold.
#[derive(Default)]
struct Refetched {
    /// The bytes of blocks held, read again from the file.
    bytes: u64,
    /// The held blocks read again, as `lsm::counted::SPANS` counts them.
    blocks: u64,
    /// The blocks a scan of every row left held, its first two aside.
    kept: u64,
    /// The blocks held once each transaction ended.
    left: u64,
    /// Whether every lookup read a file and the counter recorded a hold.
    seen: bool,
}

/// A way a write transaction reads every row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Walk {
    Scan(Order),
    /// Bytes read once in sequence, which admit nothing.
    Once,
    Many,
}

impl Walk {
    fn over(self, txn: &lsm::Transaction, keys: &[Vec<u8>]) -> Result<(), Error> {
        match self {
            Self::Scan(order) => txn.visit(
                Bound::Unbounded,
                Bound::Unbounded,
                order,
                usize::MAX,
                &mut |_, _| ControlFlow::Continue(()),
            ),
            Self::Once => txn.visit_as(
                Bound::Unbounded,
                Bound::Unbounded,
                Order::Asc,
                usize::MAX,
                lsm::Admit::Pass,
                &mut |_, _| ControlFlow::Continue(()),
            ),
            Self::Many => {
                let keys: Vec<&[u8]> = keys.iter().map(Vec::as_slice).collect();
                txn.read_many(&keys, &mut |_, _| {}).map(|_| ())
            }
        }
    }
}

/// Reads over `n` rows at rest in transactions of their own, each block, partition and filter the
/// walks go through admitted before any is counted. The bytes are the files' own, whatever the
/// engine counts: a walk past blocks held reads every block's bytes but theirs, and a read
/// repeated reads none.
fn refetched(n: u32) -> Result<Refetched, Error> {
    let io: Arc<dyn Io> = Arc::new(Counted::new(Arc::new(MemoryIo::new()), &storage::FILES));
    let engine = Arc::new(Engine::open(Arc::clone(&io), "refetched")?);
    let keys: Vec<Vec<u8>> = (0..n).map(key).collect();
    for rows in keys.chunks(BATCH as usize) {
        let mut txn = engine.transaction();
        for key in rows {
            txn.write(key.clone(), vec![7; VALUE]);
        }
        txn.commit(false)?;
    }
    engine.close()?;
    drop(engine);
    let engine = Arc::new(Engine::open(io, "refetched")?);
    let read = || storage::FILES.read()[Class::Segment as usize].fetched;
    let spans = &lsm::counted::SPANS;
    let (counted, held) = (spans.reheld(), spans.held());
    let mut found = Refetched {
        seen: true,
        ..Refetched::default()
    };
    let walks = [
        Walk::Scan(Order::Asc),
        Walk::Scan(Order::Desc),
        Walk::Once,
        Walk::Many,
    ];
    let warm = engine.writing();
    for key in &keys {
        warm.read(key)?;
    }
    drop(warm);
    spans.begin();
    for walk in walks {
        walk.over(&engine.writing(), &keys)?;
        let began = read();
        walk.over(&engine.writing(), &keys)?;
        let every = read() - began;
        for batch in [1, 100] {
            let txn = engine.writing();
            let some: Vec<&[u8]> = keys
                .chunks(400)
                .filter_map(|rows| rows.get(150..150 + batch))
                .flatten()
                .map(Vec::as_slice)
                .collect();
            let looks = |txn: &lsm::Transaction| -> Result<u64, Error> {
                let began = read();
                if batch == 1 {
                    for key in &some {
                        txn.read(key)?;
                    }
                } else {
                    for keys in some.chunks(batch) {
                        txn.read_many(keys, &mut |_, _| {})?;
                    }
                }
                Ok(read() - began)
            };
            let looked = looks(&txn)?;
            let blocks = engine.held_blocks() as u64;
            let began = read();
            walk.over(&txn, &keys)?;
            let walked = read() - began;
            found.bytes += (walked + looked).abs_diff(every) + looks(&txn)?;
            if let Walk::Scan(_) = walk {
                let left = engine.held_blocks() as u64;
                found.kept = found.kept.max(left.saturating_sub(blocks + 2));
            }
            drop(txn);
            found.left += engine.held_blocks() as u64;
            found.seen &= looked > 0 && every > looked;
        }
    }
    let txn = engine.writing();
    for order in [Order::Asc, Order::Desc] {
        for from in keys.chunks(400).filter_map(|rows| rows.get(199)) {
            let mut fetched = [0; 2];
            for fetched in &mut fetched {
                let began = read();
                let (lower, upper) = match order {
                    Order::Asc => (Bound::Included(from.as_slice()), Bound::Unbounded),
                    Order::Desc => (Bound::Unbounded, Bound::Included(from.as_slice())),
                };
                txn.visit(lower, upper, order, 30, &mut |_, _| {
                    ControlFlow::Continue(())
                })?;
                *fetched = read() - began;
            }
            found.bytes += fetched[1];
        }
    }
    drop(txn);
    spans.end();
    found.left += engine.held_blocks() as u64;
    found.blocks = spans.reheld() - counted;
    found.seen &= spans.held() > held && !spans.full();
    Ok(found)
}

/// A write transaction's reads past the blocks it holds, at `n` and `10n` rows.
fn reheld(n: u32) -> Result<bool, Error> {
    let (small, large) = (refetched(n)?, refetched(10 * n)?);
    let held = |name: &str, unit: &str, at: fn(&Refetched) -> u64| {
        bench_trace::none("P7", name, unit, u64::from(n), at(&small), at(&large))
    };
    let again = "a write transaction fetches no block it holds again";
    let mut pass = held(again, "bytes of held blocks read again", |found| {
        found.bytes
    });
    pass &= held(again, "held blocks counted as fetched again", |found| {
        found.blocks
    });
    pass &= held(
        "a write transaction's scan holds its first two blocks alone",
        "blocks held past them",
        |found| found.kept,
    );
    pass &= held(
        "a write transaction's holds end with it",
        "blocks held after it",
        |found| found.left,
    );
    if !(small.seen && large.seen) {
        println!("scale: RED a lookup read no segment or no hold was counted");
        pass = false;
    }
    Ok(pass)
}

pub fn run() -> ExitCode {
    let (small, large) = match (deletions(1_000), deletions(10_000)) {
        (Ok(small), Ok(large)) => (small, large),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("scale: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut flat = match (
        churned(20_000),
        drained(20_000),
        scans(20_000),
        read(20_000),
        built(2_000),
    ) {
        (Ok(churn), Ok(drain), Ok(scan), Ok(read), Ok(once)) => churn & drain & scan & read & once,
        (Err(error), _, _, _, _)
        | (_, Err(error), _, _, _)
        | (_, _, Err(error), _, _)
        | (_, _, _, Err(error), _)
        | (_, _, _, _, Err(error)) => {
            eprintln!("scale: {error}");
            return ExitCode::FAILURE;
        }
    };
    flat &= closing(40).unwrap_or_else(|error| (eprintln!("scale: {error}"), false).1);
    flat &= reheld(2_000).unwrap_or_else(|error| (eprintln!("scale: {error}"), false).1);
    flat &= resurfaced().unwrap_or_else(|error| (eprintln!("scale: {error}"), false).1);
    flat &= backlogs().unwrap_or_else(|error| (eprintln!("scale: {error}"), false).1);
    flat &= bounds(60_000).unwrap_or_else(|error| (eprintln!("scale: {error}"), false).1);
    match (walked(20_000), walked(200_000)) {
        (Ok(small), Ok(large)) => {
            let most = 64 + (lsm::STEP / VALUE) as u64;
            let pass = small.max(large) <= most;
            println!(
                "{}",
                super::gate(
                    "walk",
                    "first page past deletions",
                    "entries",
                    (20_000, 200_000),
                    (small, large),
                    &format!("<= {most}: a page and a step of dead entries"),
                    pass,
                )
            );
            flat &= pass;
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
    match seeks(2_000) {
        Ok(pass) => flat &= pass,
        Err(error) => {
            eprintln!("scale: {error}");
            return ExitCode::FAILURE;
        }
    }
    match unsorted(2_000) {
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
