//! `idle` (docs/spec/storage/maintenance.md, Called, Unit): a store seeded with `n` and `10n`
//! rows, then sessions that each open it, write 700 rows in mutations of ten paying the
//! maintenance each commit owes but the last's, which the kernel's idle loop pays as it runs until
//! it answers idle, then hide (the host's edge, docs/spec/storage/durability.md, Edges) and end
//! unclosed, as an app killed once hidden; a store opened that makes one write and idles; and a
//! store that writes past its backlog and is killed with no hide. Each idle loop ends with no
//! maintenance a wake would pay, each reopen after a hidden session replays no log, the store
//! never hidden replays at most one backlog, and the bytes
//! an idle period writes (the fold, its merges and the outbox compaction its retired batches made
//! due) stay within twice at `10n` what they are at `n`. The reopen's wall time (the best of five)
//! and the idle period's are reported, never judged (`spike-method`).

use std::path::Path;
use std::time::Instant;

use lsm::counted::Class;
use storage::{EmbeddedStore, RunEffects, RunFinish, StorageError};

use super::{insert, items, start};
use crate::fixture::fresh;

const N: usize = 10_000;
const SESSIONS: u32 = 40;
const WRITES: usize = 700;
const BATCH: usize = 10;

/// What a seeded store's sessions cost, summed over them.
#[derive(Default)]
struct Sessions {
    replayed: u64,
    unpaid: u64,
    written: u64,
    reopen: f64,
    idle: f64,
}

fn finish(store: &EmbeddedStore) -> Result<(), StorageError> {
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

fn opened(path: &str) -> Result<EmbeddedStore, StorageError> {
    let inputs = crate::fixture::inputs::Inputs::open(path)?;
    let store = EmbeddedStore::open(
        path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&items())?;
    Ok(store)
}

/// The kernel's idle loop: each step pays its maintenance and hands the fence the store asked,
/// busy while either owes (docs/spec/storage/lifecycle.yaml, Stepped; docs/spec/storage/durability.md,
/// Asked).
fn idled(store: &EmbeddedStore) -> Result<(), StorageError> {
    loop {
        let busy = store.maintenance().idle()?;
        let owes = match store.fence_hand() {
            Some(fence) => {
                fence.sync();
                store.fence_take()?
            }
            None => false,
        };
        if !busy && !owes {
            return Ok(());
        }
    }
}

fn write(
    store: &EmbeddedStore,
    from: usize,
    rows: usize,
    batch: usize,
) -> Result<(), StorageError> {
    for first in (from..from + rows).step_by(batch) {
        start(store)?;
        for at in first..(first + batch).min(from + rows) {
            insert(store, at)?;
        }
        finish(store)?;
        if first + batch >= from + rows {
            break;
        }
        let due = store.maintenance().due();
        if due > 0 {
            store.maintenance().step(due)?;
        }
    }
    Ok(())
}

/// docs/spec/storage/maintenance.md, Unit: a store opened makes one write, whose commit owes a step
/// that leaves its rows in the live log, then idles: whether the idle loop that paid the step
/// answered idle owing their fold.
fn owed(dir: &Path) -> Result<bool, StorageError> {
    let store = opened(&fresh(dir, "scale-idle-owed"))?;
    write(&store, 0, BATCH, BATCH)?;
    idled(&store)?;
    store.maintenance().unpaid()
}

/// docs/spec/storage/maintenance.md, Called: a store that writes `rows` with no hide, idles and is
/// killed once its maintenance is paid; the log bytes its reopen replays.
fn unhidden(dir: &Path, rows: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-idle-unhidden-{rows}"));
    let store = opened(&path)?;
    write(&store, 0, rows, BATCH)?;
    idled(&store)?;
    drop(store);
    let store = opened(&path)?;
    Ok(store.maintenance().census()?[2])
}

/// docs/spec/storage/maintenance.md, Called: a store hidden with writes in its live log writes on
/// until its backlog freezes that log, pays its maintenance, then makes one small write and idles
/// with no hide since: the folds of the live log that idle period makes.
fn stale(dir: &Path) -> Result<u64, StorageError> {
    let store = opened(&fresh(dir, "scale-idle-stale"))?;
    write(&store, 0, BATCH, BATCH)?;
    store.maintenance().hidden()?;
    let mut at = BATCH;
    while store.maintenance().logs()?[1] == 0 {
        write(&store, at, BATCH, BATCH)?;
        at += BATCH;
    }
    idled(&store)?;
    let before = store.maintenance().counters().idled;
    write(&store, at, BATCH, BATCH)?;
    idled(&store)?;
    Ok(store.maintenance().counters().idled - before)
}

fn written() -> u64 {
    let files = storage::FILES.read();
    [Class::Segment, Class::Manifest, Class::Outbox]
        .iter()
        .filter_map(|class| Class::ALL.iter().position(|each| each == class))
        .filter_map(|at| files.get(at))
        .map(|tally| tally.bytes)
        .sum()
}

fn sessions(dir: &Path, n: usize) -> Result<Sessions, StorageError> {
    let path = fresh(dir, &format!("scale-idle-{n}"));
    let store = opened(&path)?;
    write(&store, 0, n, 500)?;
    idled(&store)?;
    drop(store);
    let mut spent = Sessions::default();
    for session in 0..SESSIONS as usize {
        let store = opened(&path)?;
        write(&store, n + session * WRITES, WRITES, BATCH)?;
        let before = written();
        let began = Instant::now();
        idled(&store)?;
        store.replica().edge()?;
        store.maintenance().hidden()?;
        idled(&store)?;
        spent.idle += began.elapsed().as_secs_f64();
        spent.unpaid += u64::from(store.maintenance().unpaid()?);
        spent.written += written() - before;
        drop(store);
        let mut best = f64::MAX;
        for at in 0..5 {
            let began = Instant::now();
            let store = opened(&path)?;
            best = best.min(began.elapsed().as_secs_f64());
            if at == 0 {
                spent.replayed += store.maintenance().census()?[2];
            }
            drop(store);
        }
        spent.reopen += best;
    }
    Ok(spent)
}

pub fn run(dir: &Path) -> Result<(), StorageError> {
    let owing = u64::from(owed(dir)?);
    let stale = stale(dir)?;
    let (few, many) = (unhidden(dir, WRITES)?, unhidden(dir, 200 * WRITES)?);
    let (small, large) = (sessions(dir, N)?, sessions(dir, 10 * N)?);
    let sessions = u64::from(SESSIONS);
    for (n, spent) in [(N, &small), (10 * N, &large)] {
        let ms = |seconds: f64| seconds * 1e3 / f64::from(SESSIONS);
        println!(
            "idle {n} rows: reopen {:.2} ms, idle {:.2} ms a session (reported, not judged)",
            ms(spent.reopen),
            ms(spent.idle),
        );
    }
    let mut pass = bench_trace::none(
        "Called",
        "idle, log bytes a reopen after a hidden idle period replays",
        "bytes",
        N as u64,
        small.replayed,
        large.replayed,
    );
    pass &= bench_trace::none(
        "Unit",
        "idle, sessions whose idle loop answered idle owing maintenance a wake would pay",
        "sessions",
        N as u64,
        small.unpaid,
        large.unpaid,
    );
    pass &= bench_trace::none(
        "Unit",
        "idle, a store's one write after it opens: an idle loop that answered idle owing",
        "stores",
        1,
        owing,
        owing,
    );
    pass &= bench_trace::none(
        "Called",
        "idle, folds of the live log an idle period makes with no hide since a hide the backlog's freeze answered",
        "folds",
        1,
        stale,
        stale,
    );
    let bound = lsm::Options::default().backlog;
    let pass_unhidden = few > 0 && many > 0 && few <= bound && many <= bound;
    println!(
        "gate {}",
        serde_json::json!({
            "item": "Called",
            "gate": "idle, log bytes a reopen replays after writes killed with no hide, maintenance paid: some, never past one backlog",
            "unit": "bytes", "n": WRITES, "m": 200 * WRITES, "at": few, "atM": many,
            "bound": format!("0 < x <= {bound}"), "pass": pass_unhidden,
        })
    );
    pass &= pass_unhidden;
    pass &= bench_trace::flat(
        "Called",
        "idle, bytes an idle period writes",
        "bytes",
        N as u64,
        small.written / sessions,
        large.written / sessions,
    );
    if pass {
        Ok(())
    } else {
        Err(StorageError::Invariant("an idle row is red".to_owned()))
    }
}
