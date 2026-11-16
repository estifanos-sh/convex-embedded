//! `scale walk`: what a first page behind deleted rows costs, per read, at 10k, 100k and 1M
//! deletions, what a small flushed write costs behind them, what a queue's head costs at its
//! depth, and the bytes and syncs plain workloads write. A table, not a gate: `lsm.rs` holds the
//! gates.
use std::ops::{Bound, ControlFlow};
use std::process::ExitCode;
use std::sync::Arc;

use lsm::counted::{Class, Counted, Counts};
use lsm::{Engine, Error, Io, MemoryIo, Next, Order, Wake};

use super::lsm::{BATCH, VALUE, key};
use crate::HEAP;

const PAGE: u32 = 64;
const READS: u64 = 20;
const WRITES: u32 = 20;

fn store(name: &str) -> Result<(Arc<Engine>, &'static Counts), Error> {
    let counts: &'static Counts = Box::leak(Box::default());
    let io: Arc<dyn Io> = Arc::new(Counted::new(Arc::new(MemoryIo::new()), counts));
    Ok((Arc::new(Engine::open(io, name)?), counts))
}

fn turn(engine: &Engine) -> Result<u64, Error> {
    let maintenance = engine.maintenance();
    for wake in [Wake::Commit, Wake::Idle] {
        if let Next::Step { budget } = maintenance.wake(wake)? {
            maintenance.step(budget)?;
            return Ok(1);
        }
    }
    Ok(0)
}

fn owed(engine: &Engine) -> Result<(), Error> {
    let maintenance = engine.maintenance();
    if let Next::Step { budget } = maintenance.wake(Wake::Commit)? {
        maintenance.step(budget)?;
    }
    Ok(())
}

fn drained(engine: &Engine) -> Result<u64, Error> {
    let maintenance = engine.maintenance();
    let mut steps = 0;
    while let Next::Step { budget } = maintenance.wake(Wake::Idle)? {
        maintenance.step(budget)?;
        steps += 1;
    }
    Ok(steps)
}

struct Page {
    steps: u64,
    bytes: u64,
    blocks: u64,
    misses: u64,
}

fn page(engine: &Arc<Engine>) -> Result<Page, Error> {
    let before = engine.counters();
    let txn = engine.transaction();
    let (usage, read) = HEAP.measure(|| {
        txn.visit(
            Bound::Unbounded,
            Bound::Unbounded,
            Order::Asc,
            PAGE as usize,
            &mut |_, _| ControlFlow::Continue(()),
        )
    });
    read?;
    let after = engine.counters();
    Ok(Page {
        steps: after.steps - before.steps,
        bytes: usage.allocated,
        blocks: after.hits + after.misses - before.hits - before.misses,
        misses: after.misses - before.misses,
    })
}

fn line(name: &str, n: u32, page: &Page) {
    println!(
        "{name} n={n}: steps {} rust bytes {} blocks {} misses {}",
        page.steps, page.bytes, page.blocks, page.misses
    );
}

fn behind(n: u32) -> Result<(), Error> {
    let (engine, counts) = store("walk")?;
    for start in (0..n + PAGE).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(n + PAGE) {
            txn.write(key(at), vec![(at % 251) as u8; VALUE]);
        }
        txn.commit(false)?;
        owed(&engine)?;
    }
    let written = |counts: &Counts| counts.read().iter().map(|tally| tally.bytes).sum::<u64>();
    let filled = written(counts);
    for start in (0..n).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(n) {
            txn.delete(key(at));
        }
        txn.commit(false)?;
        owed(&engine)?;
    }
    println!(
        "deleting n={n}: bytes written {} per deletion {} clears {}",
        written(counts) - filled,
        (written(counts) - filled) / u64::from(n),
        engine.counters().clears,
    );
    line("first page", n, &page(&engine)?);
    let (mut steps, mut bytes, mut misses) = (0, 0, 0);
    for _ in 1..READS {
        let read = page(&engine)?;
        steps += read.steps;
        bytes += read.bytes;
        misses += read.misses;
    }
    println!(
        "next {} pages, mean n={n}: steps {} rust bytes {} misses {}",
        READS - 1,
        steps / (READS - 1),
        bytes / (READS - 1),
        misses / (READS - 1)
    );
    let (mut bytes, mut calls, mut work, mut misses) = (0, 0, 0, 0);
    let maintenance = engine.maintenance();
    for at in 0..WRITES {
        let mut txn = engine.transaction();
        txn.write(key(n + PAGE + at), vec![1; VALUE]);
        let before = engine.counters().misses;
        let (usage, done) = HEAP.measure(|| -> Result<(), Error> {
            txn.commit(true)?;
            for wake in [Wake::Commit, Wake::Idle] {
                if let Next::Step { budget } = maintenance.wake(wake)? {
                    calls += 1;
                    work += maintenance.step(budget)?.work as u64;
                }
            }
            Ok(())
        });
        done?;
        bytes += usage.allocated;
        misses += engine.counters().misses - before;
    }
    println!(
        "flushed write, a commit's step and an idle one, mean n={n}: rust bytes {} steps {}.{:02} \
         work {} misses {}",
        bytes / u64::from(WRITES),
        calls / u64::from(WRITES),
        100 * calls / u64::from(WRITES) % 100,
        work / u64::from(WRITES),
        misses / u64::from(WRITES)
    );
    line("page after the writes", n, &page(&engine)?);
    let steps = drained(&engine)?;
    println!("idle n={n}: steps {steps}");
    line("page after idle", n, &page(&engine)?);
    Ok(())
}

fn amplified(name: &str, n: u32, row: &dyn Fn(u32) -> u32) -> Result<(), Error> {
    let (engine, counts) = store("plain")?;
    let mut changed = 0u64;
    for at in 0..n {
        let start = at * BATCH;
        let mut txn = engine.transaction();
        for offset in 0..BATCH {
            let key = key(row(start + offset));
            changed += (key.len() + VALUE) as u64;
            txn.write(key, vec![(offset % 251) as u8; VALUE]);
        }
        txn.commit(false)?;
        turn(&engine)?;
    }
    engine.close()?;
    let tallies = counts.read();
    let written: u64 = tallies.iter().map(|tally| tally.bytes).sum();
    let syncs: u64 = tallies.iter().map(|tally| tally.syncs + tally.orders).sum();
    println!(
        "{name} {} rows: written {written} changed {changed} amplification {}.{:02} syncs {syncs}",
        u64::from(n) * u64::from(BATCH),
        written / changed,
        100 * written / changed % 100
    );
    Ok(())
}

fn queue(depth: u32, ops: u32) -> Result<(), Error> {
    let (engine, counts) = store("queue")?;
    for start in (0..depth).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(depth) {
            txn.write(key(at), vec![1; VALUE]);
        }
        txn.commit(false)?;
        turn(&engine)?;
    }
    drained(&engine)?;
    let tally = |counts: &Counts| {
        counts.read().iter().fold((0u64, 0u64), |sum, tally| {
            (sum.0 + tally.bytes, sum.1 + tally.syncs + tally.orders)
        })
    };
    let before = tally(counts);
    let (mut steps, mut most, mut misses) = (0u64, 0u64, 0u64);
    let mut changed = 0u64;
    for at in 0..ops {
        let mut txn = engine.transaction();
        let pushed = key(depth + at);
        changed += (pushed.len() + VALUE) as u64;
        txn.write(pushed, vec![1; VALUE]);
        txn.commit(false)?;
        turn(&engine)?;
        let read = page(&engine)?;
        steps += read.steps;
        misses += read.misses;
        most = most.max(read.steps);
        let mut txn = engine.transaction();
        let popped = key(at);
        changed += popped.len() as u64;
        txn.delete(popped);
        txn.commit(false)?;
        turn(&engine)?;
    }
    let after = tally(counts);
    println!(
        "queue depth {depth} ops {ops}: steps per page {} most {most} misses per page {}.{:02} \
         written per changed {}.{:02} syncs per op {}.{:03} clears {}",
        steps / u64::from(ops),
        misses / u64::from(ops),
        100 * misses / u64::from(ops) % 100,
        (after.0 - before.0) / changed,
        100 * (after.0 - before.0) / changed % 100,
        (after.1 - before.1) / u64::from(ops),
        1000 * (after.1 - before.1) / u64::from(ops) % 1000,
        engine.counters().clears,
    );
    Ok(())
}

fn mixed(rows: u32, depth: u32, ops: u32) -> Result<(), Error> {
    let (engine, counts) = store("mixed")?;
    for start in (0..rows).step_by(1_000) {
        let mut txn = engine.transaction();
        for at in start..(start + 1_000).min(rows) {
            txn.write(format!("s{at:08}").into_bytes(), vec![1; VALUE]);
        }
        txn.commit(false)?;
        turn(&engine)?;
    }
    for start in (0..depth).step_by(BATCH as usize) {
        let mut txn = engine.transaction();
        for at in start..(start + BATCH).min(depth) {
            txn.write(queued(at), vec![1; VALUE]);
        }
        txn.commit(false)?;
        turn(&engine)?;
    }
    drained(&engine)?;
    let before = counts.read();
    let (mut steps, mut most, mut changed) = (0u64, 0u64, 0u64);
    for at in 0..ops {
        let mut txn = engine.transaction();
        let pushed = queued(depth + at);
        changed += (pushed.len() + VALUE) as u64;
        txn.write(pushed, vec![1; VALUE]);
        txn.commit(false)?;
        turn(&engine)?;
        let before = engine.counters().steps;
        let mut head = None;
        engine.transaction().visit(
            Bound::Included(b"q"),
            Bound::Excluded(b"r"),
            Order::Asc,
            PAGE as usize,
            &mut |key, _| {
                if head.is_none() {
                    head = Some(key.to_vec());
                }
                ControlFlow::Continue(())
            },
        )?;
        let walked = engine.counters().steps - before;
        steps += walked;
        most = most.max(walked);
        let mut txn = engine.transaction();
        if let Some(head) = head {
            changed += head.len() as u64;
            txn.delete(head);
        }
        txn.commit(false)?;
        turn(&engine)?;
    }
    let after = counts.read();
    let per = |part: u64| format!("{}.{:02}", part / changed, 100 * part / changed % 100);
    let (mut bytes, mut syncs, mut parts) = (0, 0, Vec::new());
    for (class, (after, before)) in Class::ALL.iter().zip(after.iter().zip(before.iter())) {
        bytes += after.bytes - before.bytes;
        syncs += after.syncs + after.orders - before.syncs - before.orders;
        if after.bytes > before.bytes {
            parts.push(format!(
                "{} {}",
                class.label(),
                per(after.bytes - before.bytes)
            ));
        }
    }
    println!(
        "mixed {rows} static rows, queue depth {depth} ops {ops}: steps per page {} most {most} \
         written per changed {} ({}) syncs per 1000 ops {} clears {}",
        steps / u64::from(ops),
        per(bytes),
        parts.join(", "),
        1000 * syncs / u64::from(ops),
        engine.counters().clears,
    );
    Ok(())
}

fn queued(at: u32) -> Vec<u8> {
    format!("q{at:08}").into_bytes()
}

fn table() -> Result<(), Error> {
    for n in [10_000, 100_000, 1_000_000] {
        behind(n)?;
    }
    amplified("insert", 2_000, &|at| at)?;
    amplified("insert", 20_000, &|at| at)?;
    amplified("overwrite", 2_000, &|at| at % 20_000)?;
    amplified("overwrite", 20_000, &|at| at % 200_000)?;
    queue(2_000, 4_000)?;
    queue(20_000, 20_000)?;
    Ok(())
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let ran = if args.get(1).map(String::as_str) == Some("mixed") {
        let depths = args.get(2).and_then(|depth| depth.parse().ok());
        depths.map_or_else(
            || mixed(850_000, 2_000, 80_000).and_then(|()| mixed(850_000, 20_000, 80_000)),
            |depth| mixed(850_000, depth, 80_000),
        )
    } else {
        table()
    };
    match ran {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("scale: {error}");
            ExitCode::FAILURE
        }
    }
}
