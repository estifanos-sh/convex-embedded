//! `scale tails`: each LSM operation's distribution, counted per operation, beside its wall time.
//! A commit (the author's cost: its append, its sort and any backpressure payment) and the step a
//! host runs after it (`Wake::Commit`, as the core's exchange takes one) are measured apart, each
//! over the commits of two shapes until the log has frozen and folded several times: a held
//! page's write, 12 keys of about 58 bytes, and replicated inserts, a row and eleven index keys,
//! 100 rows a commit. For each, p50, p99, p999 and max of allocations, bytes allocated, file
//! writes, file bytes and wall ns, and the operation that paid the max.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use lsm::counted::{Counted, Counts};
use lsm::{Engine, Error, Io, MemoryIo, Next, Options, Wake};

use crate::HEAP;

const COUNTERS: [&str; 5] = [
    "allocations",
    "allocated",
    "file writes",
    "file bytes",
    "ns",
];

struct Ids(u64);

impl Ids {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut drawn = self.0;
        drawn = (drawn ^ (drawn >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        drawn = (drawn ^ (drawn >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        drawn ^ (drawn >> 31)
    }
}

fn files(counts: &Counts) -> [u64; 2] {
    counts
        .read()
        .iter()
        .fold([0, 0], |[w, b], t| [w + t.writes, b + t.bytes])
}

#[derive(Default)]
struct Series {
    samples: Vec<[u64; 5]>,
    phases: Vec<bench_trace::phases::Totals>,
}

impl Series {
    fn measure<R>(&mut self, counts: &Counts, run: impl FnOnce() -> R) -> R {
        bench_trace::phases::clear();
        let before = files(counts);
        let began = Instant::now();
        let (usage, result) = HEAP.measure(run);
        let ns = u64::try_from(began.elapsed().as_nanos()).unwrap_or(u64::MAX);
        let after = files(counts);
        self.samples.push([
            usage.blocks,
            usage.allocated,
            after[0] - before[0],
            after[1] - before[1],
            ns,
        ]);
        self.phases.push(bench_trace::phases::take());
        result
    }

    fn print(&self, label: &str) {
        let n = self.samples.len();
        println!("tails {label}: {n} operations");
        for (at, counter) in COUNTERS.iter().enumerate() {
            let mut values: Vec<(u64, usize)> = self
                .samples
                .iter()
                .enumerate()
                .map(|(op, s)| (s[at], op))
                .collect();
            values.sort_unstable();
            let q = |per_mille: usize| {
                values
                    .get((n * per_mille / 1000).min(n.saturating_sub(1)))
                    .map_or(0, |v| v.0)
            };
            let (max, op) = values.last().copied().unwrap_or((0, 0));
            let phased = self.phases.get(op).map_or_else(String::new, |totals| {
                totals
                    .iter()
                    .map(|(label, [entries, blocks, bytes])| {
                        format!("{label} x{entries} {blocks} allocs {bytes} B")
                    })
                    .collect::<Vec<_>>()
                    .join("; ")
            });
            let total: u64 = values.iter().map(|v| v.0).sum();
            let over = values.iter().filter(|v| v.0 > 2 * q(500).max(1)).count();
            println!(
                "tails {label} {counter}: p50 {} p99 {} p999 {} max {max} (op {op}, {} per mille of the total), mean {}, {over} ops above 2x p50; max op's phases: {phased}",
                q(500),
                q(990),
                q(999),
                max * 1000 / total.max(1),
                total / n.max(1) as u64,
            );
        }
    }
}

/// One commit's keys and values.
type Rows = Vec<(Vec<u8>, Vec<u8>)>;

fn held(ids: &mut Ids, at: usize) -> Rows {
    let subscription = ids.next().to_be_bytes();
    (0..12u8)
        .map(|kind| {
            let mut key = b"\x07held".to_vec();
            key.extend_from_slice(&subscription);
            key.push(kind);
            key.extend_from_slice(&ids.next().to_be_bytes()[..6]);
            (key, vec![u8::try_from(at % 251).unwrap_or(0); 20])
        })
        .collect()
}

fn inserts(ids: &mut Ids, _: usize) -> Rows {
    let mut rows = Vec::new();
    for _ in 0..100 {
        let id = ids.next().to_be_bytes();
        let mut doc = b"\x02doc\x00\x11".to_vec();
        doc.extend_from_slice(&id);
        rows.push((doc, vec![0x61; 120]));
        for index in 0..11u8 {
            let mut key = b"\x03idx\x00\x11".to_vec();
            key.push(index);
            key.extend_from_slice(&ids.next().to_be_bytes()[..4]);
            key.extend_from_slice(&id);
            rows.push((key, id.to_vec()));
        }
    }
    rows
}

fn shape(label: &str, commits: usize, make: fn(&mut Ids, usize) -> Rows) -> Result<(), Error> {
    bench_trace::phased();
    let counts: &'static Counts = Box::leak(Box::default());
    let io: Arc<dyn Io> = Arc::new(Counted::new(Arc::new(MemoryIo::new()), counts));
    let engine = Arc::new(Engine::spooled(io, label, Options::default())?);
    let mut ids = Ids(7);
    let (mut commit, mut step) = (Series::default(), Series::default());
    for at in 0..commits {
        let rows = make(&mut ids, at);
        commit.measure(counts, || {
            let mut txn = engine.transaction();
            for (key, value) in &rows {
                txn.write(key, value);
            }
            txn.commit(false)
        })?;
        let maintenance = engine.maintenance();
        if let Next::Step { budget } = maintenance.wake(Wake::Commit)? {
            step.measure(counts, || maintenance.step(budget))?;
        }
    }
    commit.print(&format!("{label} commit"));
    step.print(&format!("{label} step"));
    Ok(())
}

/// `scale tails backlog`: `commits` commits of `make`, each followed by its wake, a step handed
/// out and never taken, as a host busy with its author's calls leaves it. Each commit past the room
/// pays at once, so the logs an open would replay, live and frozen, stay within three backlogs
/// (docs/spec/storage/lsm.yaml, Bounded; docs/spec/storage/maintenance.md, Backpressure). Answers
/// whether they did.
fn backlog(label: &str, commits: usize, make: fn(&mut Ids, usize) -> Rows) -> Result<bool, Error> {
    let io: Arc<dyn Io> = Arc::new(MemoryIo::new());
    let options = Options::default();
    let engine = Arc::new(Engine::spooled(io, label, options)?);
    let mut ids = Ids(7);
    let (mut most, mut at_most) = (0, 0);
    for at in 0..commits {
        let rows = make(&mut ids, at);
        let mut txn = engine.transaction();
        for (key, value) in &rows {
            txn.write(key, value);
        }
        txn.commit(false)?;
        engine.maintenance().wake(Wake::Commit)?;
        let [live, frozen] = engine.logs()?;
        if live + frozen > most {
            (most, at_most) = (live + frozen, at);
        }
    }
    let bound = 3 * options.backlog;
    let red = most > bound;
    println!(
        "tails backlog {label}: {}{commits} commits never stepped, replayed logs at most {most} B (commit {at_most}) of {bound} B",
        if red { "RED " } else { "" },
    );
    Ok(!red)
}

/// [`backlog`] over both shapes, in the twin's oracle run. Answers whether neither was red.
pub fn backlogged() -> bool {
    match backlog("inserts", 2_000, inserts)
        .and_then(|inserted| Ok(backlog("held", 60_000, held)? && inserted))
    {
        Ok(within) => within,
        Err(error) => {
            println!("tails backlog: RED {error}");
            false
        }
    }
}

/// The outbox's appends and the host's steps after them, `rounds` round trips over `held` unsent
/// calls, `held` at 1,000 and 10,000: an append's tail beside the calls it never touches.
fn outbox(held: usize, rounds: usize) -> Result<(), Error> {
    bench_trace::phased();
    let (mut append, mut step) = (Series::default(), Series::default());
    crate::probe::tails(held, rounds, &mut |name, counts, run| {
        let series = if name == "append" {
            &mut append
        } else {
            &mut step
        };
        series.measure(counts, run)
    })
    .map_err(|error| Error::Io {
        file: "outbox".to_owned(),
        detail: error.to_string(),
    })?;
    append.print(&format!("outbox {held} held append"));
    step.print(&format!("outbox {held} held step"));
    Ok(())
}

/// A scan past `n` keys a range deletion in memory hides, the next live key beyond them: its
/// allocations and wall ns, the median of 21 (lsm.yaml, Merged: a hidden source is moved past the
/// range by its index).
fn ranges(n: usize) -> Result<(), Error> {
    let io: Arc<dyn Io> = Arc::new(MemoryIo::new());
    let engine = Arc::new(Engine::spooled(io, "ranges", Options::default())?);
    let key = |at: usize| format!("k{at:09}").into_bytes();
    for chunk in (0..n).collect::<Vec<_>>().chunks(1_000) {
        let mut txn = engine.transaction();
        for &at in chunk {
            txn.write(key(at), b"v");
        }
        txn.commit(false)?;
    }
    let mut txn = engine.transaction();
    txn.delete_range(key(0), key(n));
    txn.commit(false)?;
    let mut txn = engine.transaction();
    txn.write(key(n), b"live");
    txn.commit(false)?;
    let txn = engine.transaction();
    let lower = key(0);
    let mut samples = Vec::new();
    for _ in 0..21 {
        let began = Instant::now();
        let (usage, rows) = HEAP.measure(|| {
            txn.scan(
                std::ops::Bound::Included(lower.as_slice()),
                std::ops::Bound::Unbounded,
                lsm::Order::Asc,
                1,
            )
        });
        let rows = rows?;
        samples.push((began.elapsed().as_nanos(), usage.blocks, rows.len()));
    }
    samples.sort_unstable();
    let (ns, blocks, rows) = samples[10];
    println!(
        "tails ranges {n} hidden: scan of one live key {ns} ns, {blocks} allocations, {rows} rows"
    );
    Ok(())
}

/// `h` keys under one prefix, then each deleted in a transaction of its own that seeks, before it
/// commits, the first live key under the prefix, limit 1, as a held field's answers each delete
/// their own entry and seek the first one left: the steps the seeks took, total and the last's,
/// with the keys in the memtable and again once a fold laid them in a segment.
fn tombstones(h: usize, folded: bool) -> Result<(), Error> {
    let io: Arc<dyn Io> = Arc::new(MemoryIo::new());
    let engine = Arc::new(Engine::spooled(io, "tombstones", Options::default())?);
    let key = |at: usize| format!("\x05unanswered\x00field\x00{at:09}").into_bytes();
    let mut txn = engine.transaction();
    for at in 0..h {
        txn.write(key(at), b"open");
    }
    txn.commit(false)?;
    if folded {
        let (mut pad, mut most) = (0u64, 0);
        loop {
            let [keys, _] = engine.census()?;
            if keys < most {
                break;
            }
            most = keys;
            let mut txn = engine.transaction();
            for _ in 0..256 {
                pad += 1;
                txn.write(format!("\x09pad{pad:012}").into_bytes(), [7u8; 100]);
            }
            txn.commit(false)?;
            let maintenance = engine.maintenance();
            while let Next::Step { budget } = maintenance.wake(Wake::Commit)? {
                maintenance.step(budget)?;
            }
        }
    }
    let lower = b"\x05unanswered\x00".to_vec();
    let upper = b"\x05unanswered\x01".to_vec();
    let (mut total, mut last) = (0, 0);
    for at in 0..h {
        let mut txn = engine.transaction();
        txn.delete(key(at));
        let before = engine.counters().steps;
        let rows = txn.scan(
            std::ops::Bound::Included(lower.as_slice()),
            std::ops::Bound::Excluded(upper.as_slice()),
            lsm::Order::Asc,
            1,
        )?;
        last = engine.counters().steps - before;
        total += last;
        txn.commit(false)?;
        if rows.len() != usize::from(at + 1 < h) {
            println!("tails tombstones: RED seek {at} found {} rows", rows.len());
        }
    }
    println!(
        "tails tombstones {h} {}: steps {total} total, {last} the last seek",
        if folded {
            "in a segment"
        } else {
            "in the memtable"
        }
    );
    Ok(())
}

fn clock(n: usize, cache: usize) -> Result<(), Error> {
    use std::sync::atomic::Ordering::Relaxed;
    let io: Arc<dyn Io> = Arc::new(MemoryIo::new());
    let engine = Arc::new(Engine::spooled(
        io,
        "clock",
        Options {
            cache,
            ..Options::default()
        },
    )?);
    let key = |at: usize| format!("k{at:09}").into_bytes();
    for chunk in (0..n).collect::<Vec<_>>().chunks(1_000) {
        let mut txn = engine.transaction();
        for &at in chunk {
            txn.write(key(at), [7u8; 100]);
        }
        txn.commit(false)?;
        let maintenance = engine.maintenance();
        while let Next::Step { budget } = maintenance.wake(Wake::Commit)? {
            maintenance.step(budget)?;
        }
    }
    let maintenance = engine.maintenance();
    while let Next::Step { budget } = maintenance.wake(Wake::Idle)? {
        maintenance.step(budget)?;
    }
    let resident = engine.resident()?;
    let mut rng = 0x2545_F491_4F6C_DD1Du64;
    let mut skewed = move || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let hot = rng % 5 != 0;
        let at = (rng >> 8) as usize % n;
        if hot { at % (n / 20) } else { at }
    };
    for (pattern, passes) in [("sequential", 3), ("skewed", 2)] {
        let mut per = Vec::new();
        let (mut hits, mut misses) = (0, 0);
        for pass in 0..passes {
            let counted = engine.counters();
            for at in 0..n {
                let at = if pattern == "skewed" { skewed() } else { at };
                let before = lsm::counted::CACHE.load(Relaxed);
                let txn = engine.transaction();
                txn.read(&key(at))?;
                if pass > 0 {
                    per.push(lsm::counted::CACHE.load(Relaxed) - before);
                }
            }
            if pass > 0 {
                let now = engine.counters();
                hits += now.hits - counted.hits;
                misses += now.misses - counted.misses;
            }
        }
        let total: u64 = per.iter().sum();
        per.sort_unstable();
        let q = |mille: usize| per[(per.len() - 1) * mille / 1000];
        let reads = per.len() as u64;
        let mean = total * 1000 / reads;
        let ratio = hits * 10_000 / (hits + misses);
        println!(
            "tails clock {pattern} {n} keys, cache {cache} B, {} segments: steps a read p50 {} p99 {} p999 {} max {}, mean {}.{:03}; hit ratio 0.{ratio:04} ({hits} / {})",
            resident[3],
            q(500),
            q(990),
            q(999),
            per[per.len() - 1],
            mean / 1000,
            mean % 1000,
            hits + misses
        );
    }
    let [bytes, entries] = engine.cached();
    let held = HEAP.process().live;
    engine.uncache();
    let freed = u64::try_from(held - HEAP.process().live).unwrap_or(0);
    let entries = entries.max(1);
    println!(
        "tails clock {n} keys, cache {cache} B: {entries} entries, {} B live each, of it {} B the units' and {} B the cache's own",
        freed / entries,
        bytes / entries,
        freed.saturating_sub(bytes) / entries
    );
    Ok(())
}

pub fn run() -> ExitCode {
    if std::env::args().any(|arg| arg == "clock") {
        let measured = clock(400_000, 256 << 10)
            .and_then(|()| clock(400_000, 2560 << 10))
            .and_then(|()| clock(400_000, 25600 << 10));
        return match measured {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                println!("tails: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if std::env::args().any(|arg| arg == "tombstones") {
        let measured = [(20, false), (200, false), (20, true), (200, true)]
            .into_iter()
            .try_for_each(|(h, folded)| tombstones(h, folded));
        return match measured {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                println!("tails: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if std::env::args().any(|arg| arg == "backlog") {
        return if backlogged() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if std::env::args().any(|arg| arg == "ranges") {
        return match ranges(10_000).and_then(|()| ranges(100_000)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                println!("tails: {error}");
                ExitCode::FAILURE
            }
        };
    }
    let measured = shape("held", 60_000, held)
        .and_then(|()| shape("inserts", 2_000, inserts))
        .and_then(|()| outbox(1_000, 20_000))
        .and_then(|()| outbox(10_000, 20_000));
    match measured {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("tails: {error}");
            ExitCode::FAILURE
        }
    }
}
