//! Maintenance occupies the store's one thread in bounded jobs. Every job (a commit, with what it
//! pays toward folds and merges, or a host's step) is counted by the `Meter` in work units:
//! bytes read and written, and each sync at its weight. A host's queue runs on a `StepClock`
//! that advances by those units, so an author's wait is the work queued ahead of it, never wall
//! time. Each law holds however large the store grows, as `testkit::Scaling` draws it.
//!
//! The options are the store's scaled down sixteenfold, so a drawn history makes hundreds of
//! folds and merges: a 64 KiB backlog, the host's checkpoint due at half of it, and a step of a
//! sixteenth (`WAL_WRITE_STEP_FRAMES` frames against the 8 MiB backlog).

use std::sync::Arc;

use hegel::generators as gs;
use hegel::{tuples, Hegel, TestCase};
use lsm::{Batch, Engine, MemoryIo, Options};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support::clock::{Distribution, Job, StepClock};
use crate::support::meter::{Meter, Occupancy, SYNC};
use crate::support::settings;

const KIB: u64 = 1024;
const BACKLOG: u64 = 64 * KIB;
/// The host's step budget: a sixteenth of the backlog, as 256 frames are of 8 MiB.
const STEP: usize = (BACKLOG / 16) as usize;
/// The log bytes past which the host's checkpoint falls due.
const DUE: u64 = BACKLOG / 2;
/// Merge bytes a commit pays per byte it appends (`engine::PACE`).
const PACE: u64 = 8;
/// A segment block; a slice's read of each input overshoots by at most a readahead of two.
const BLOCK: u64 = 4 * KIB;
/// The largest commit a workload draws: four rows of a kibibyte and their keys.
const COMMIT: u64 = 4 * (KIB + 16);
/// Bytes of one segment's table and footer an open reads at most, at these sizes.
const TABLES: u64 = 64 * KIB;
/// Syncs one job may wait on: a freeze's log, fresh log and manifest, then a seal and publish
/// of a fold and of a merge.
const SYNCS: u64 = 8;

/// What one step may occupy: its budget read and written twice over (a merge reads its inputs
/// and writes its output), one entry past the budget, a readahead per input, and its syncs.
fn step_bound(files: usize) -> u64 {
    4 * (STEP as u64 + COMMIT) + 2 * BLOCK * files as u64 + SYNCS * SYNC
}

/// What a commit of `bytes` paces: the fold and merge work it pays for, read and written, at
/// twice `PACE` while the log is past its backlog.
fn paced(bytes: u64) -> u64 {
    2 * 2 * PACE * bytes
}

/// What a commit of `bytes` may occupy: its frame, the work it paces, and one step's worth
/// beside.
fn commit_bound(bytes: u64, files: usize) -> u64 {
    bytes + paced(bytes) + step_bound(files)
}

/// A commit's maintenance: what it occupied past its frame and the pacing it owes.
fn excess(occupancy: Occupancy, bytes: u64) -> u64 {
    occupancy.units().saturating_sub(bytes + paced(bytes))
}

#[derive(Debug, Clone)]
struct Workload {
    /// Rows and value bytes of each commit, cycled.
    shapes: Vec<(u8, u16)>,
    /// Work units between author arrivals, cycled.
    gaps: Vec<u16>,
    stride: u32,
    files: usize,
}

impl Workload {
    fn draw(tc: &TestCase) -> Self {
        let (shapes, gaps, stride, files) = tc.draw(tuples!(
            gs::vecs(tuples!(
                gs::integers::<u8>().min_value(1).max_value(4),
                gs::integers::<u16>().min_value(32).max_value(1024)
            ))
            .min_size(1)
            .max_size(32),
            gs::vecs(gs::integers::<u16>()).min_size(1).max_size(32),
            gs::integers::<u32>(),
            gs::sampled_from(vec![12usize, 16])
        ));
        Self {
            shapes,
            gaps,
            stride: stride | 1,
            files,
        }
    }

    fn options(&self) -> Options {
        Options {
            backlog: BACKLOG,
            cache: 64 * 1024,
            files: self.files,
        }
    }

    /// Commit `index`'s batch and the bytes it appends, keys drawn as a permutation so the store
    /// grows with every commit; values do not compress.
    fn batch(&self, index: usize) -> (Batch, u64) {
        let (rows, size) = self.shapes[index % self.shapes.len()];
        let mut batch = Batch::new();
        let mut bytes = 0;
        for row in 0..u32::from(rows) {
            let at = u32::try_from(index).unwrap_or(u32::MAX).wrapping_mul(4) + row;
            let key = at.wrapping_mul(self.stride);
            let mut state = u64::from(key) | 1;
            let value = (0..size)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    state.to_le_bytes()[0]
                })
                .collect::<Vec<u8>>();
            let key = format!("k{key:010}").into_bytes();
            bytes += (key.len() + value.len()) as u64;
            batch.write(key, value);
        }
        (batch, bytes)
    }

    /// Commits enough to append `scale` times eight backlogs, so even 1x folds and merges.
    fn commits(&self, scale: u64) -> usize {
        let mut bytes = 0;
        let mut commits = 0;
        while bytes < scale * 8 * BACKLOG {
            let (rows, size) = self.shapes[commits % self.shapes.len()];
            bytes += u64::from(rows) * (11 + u64::from(size));
            commits += 1;
        }
        commits
    }

    fn arrivals(&self, commits: usize) -> Vec<u64> {
        let mut at = 0;
        (0..commits)
            .map(|index| {
                at += u64::from(self.gaps[index % self.gaps.len()]);
                at
            })
            .collect()
    }
}

/// How the host paces maintenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Host {
    /// As `browser/recovery.ts` does: a checkpoint falls due at half the backlog, and then a
    /// step of `STEP` runs after each commit, or behind the queue once nothing is left to wait
    /// for, until nothing is pending.
    Paced,
    /// A host that never steps: every bound must hold on commits alone.
    Absent,
}

/// What one history occupied.
#[derive(Debug)]
struct Run {
    /// Each job's units, commits and steps alike.
    jobs: Vec<u64>,
    /// Each commit's units past its own frame and pacing.
    excess: Vec<u64>,
    /// The maintenance units and steps each author waited behind, and its whole wait.
    behind: Vec<u64>,
    stepped: Vec<u64>,
    waits: Vec<u64>,
    /// The most log bytes, and the most segment and log files, held between jobs, and the file
    /// bound the engine kept to.
    logged: u64,
    files: usize,
    bound: usize,
    /// Bytes the commits appended, and bytes the engine wrote.
    appended: u64,
    written: u64,
    /// Whether a job passed its bound, and the first that did.
    over: Option<(Job, u64, u64)>,
    /// What an open after a crash at the end occupied, and the log it replayed.
    recovery: Occupancy,
    replayed: u64,
}

impl Run {
    fn history(workload: &Workload, scale: u64, host: Host) -> Self {
        let commits = workload.commits(scale);
        let io = Arc::new(MemoryIo::new());
        let meter = Meter::new(Arc::clone(&io));
        let engine = Engine::open_with(io, "store", workload.options()).expect("open");
        let mut clock = StepClock::new(workload.arrivals(commits));
        let mut run = Self {
            jobs: Vec::new(),
            excess: Vec::new(),
            behind: Vec::new(),
            stepped: Vec::new(),
            waits: Vec::new(),
            logged: 0,
            files: 0,
            bound: 0,
            appended: 0,
            written: 0,
            over: None,
            recovery: Occupancy::default(),
            replayed: 0,
        };
        let mut draining = false;
        while let Some(job) = clock.pop() {
            let (occupancy, bound, maintenance) = match job {
                Job::Author(index) => {
                    let (batch, bytes) = workload.batch(index);
                    let (occupancy, ()) = meter.job(&engine, || {
                        engine.commit(batch, false).expect("commit");
                    });
                    run.appended += bytes;
                    run.excess.push(excess(occupancy, bytes));
                    (
                        occupancy,
                        commit_bound(bytes, workload.files),
                        excess(occupancy, bytes),
                    )
                }
                Job::Step => {
                    let (occupancy, step) =
                        meter.job(&engine, || engine.maintenance().step(STEP).expect("step"));
                    draining = step.remaining > 0;
                    (occupancy, step_bound(workload.files), occupancy.units())
                }
            };
            let units = occupancy.units();
            run.jobs.push(units);
            if units > bound && run.over.is_none() {
                run.over = Some((job, units, bound));
            }
            clock.ran(job, units, maintenance);
            // The host decides once the job returns, so authors that arrived while it ran are
            // queued ahead of the step it queues.
            if host == Host::Paced {
                draining = draining || engine.maintenance().read().expect("read").log >= DUE;
                if draining && !clock.queued(Job::Step) {
                    clock.push(Job::Step);
                }
            }
            run.logged = run.logged.max(meter.logged());
            run.bound = run
                .bound
                .max(engine.maintenance().read().expect("read").files);
            run.files = run
                .files
                .max(meter.files(".segment.").len() + meter.files(".log.").len());
        }
        run.written = meter.io.written() as u64;
        run.replayed = meter.logged();
        drop(engine);
        let before = (meter.io.read(), meter.io.written(), meter.io.synced());
        let reopened = Engine::open_with(Arc::clone(&meter.io) as _, "store", workload.options())
            .expect("reopen");
        run.recovery = Occupancy {
            read: (meter.io.read() - before.0) as u64,
            written: (meter.io.written() - before.1) as u64,
            syncs: (meter.io.synced() - before.2) as u64,
            decoded: reopened.decoded() as u64,
        };
        run.behind = clock.behind;
        run.stepped = clock.stepped;
        run.waits = clock.waits;
        run
    }

    fn largest(&self) -> u64 {
        self.jobs.iter().copied().max().unwrap_or_default()
    }
}

/// The levels tiering keeps for `appended` bytes folded half a backlog at a time.
fn levels(appended: u64) -> u64 {
    u64::from((appended / (BACKLOG / 2)).max(1).ilog(3)) + 1
}

fn draw_host(tc: &TestCase) -> Host {
    if tc.draw(gs::booleans()) {
        Host::Paced
    } else {
        Host::Absent
    }
}

/// L1: no job, commit or step, occupies more than its bound, and the largest job stays level as
/// the store grows: no path folds a whole log or runs a merge to its end; more of the store adds
/// levels a slice reads from, never a pass over the store.
#[test]
fn every_job_occupies_one_bounded_step_as_it_scales() {
    Hegel::new(|tc: TestCase| {
        let workload = Workload::draw(&tc);
        let host = draw_host(&tc);
        let scaling = Scaling::new(&[Dimension::flat("scale", 1, 2)])
            .slack("largest", step_bound(workload.files));
        scaling.check(&tc, &mut |shape| {
            let run = Run::history(&workload, shape.get("scale"), host);
            eprintln!(
                "OCCUPANCY {host:?} files={} {shape}: {:?}",
                workload.files,
                Distribution::new(&run.jobs)
            );
            assert!(
                run.over.is_none(),
                "a job passed its bound (job, units, bound): {:?}",
                run.over
            );
            Work::new().with("largest", run.largest())
        });
    })
    .settings(settings(4))
    .run();
}

/// L2: an author waits behind at most one step, and no commit ahead of it does more than a
/// step's work past its own frame and pacing, so the maintenance an author waits behind is one
/// bounded step and the bounded remainders of the commits queued with it, however large the
/// store. Waits are counted in the `StepClock`'s units, and their distribution is reported.
#[test]
fn an_author_waits_behind_one_bounded_step_as_it_scales() {
    Hegel::new(|tc: TestCase| {
        let workload = Workload::draw(&tc);
        let host = draw_host(&tc);
        let bound = step_bound(workload.files);
        let scaling = Scaling::new(&[Dimension::flat("scale", 1, 2)]).slack("excess", bound);
        scaling.check(&tc, &mut |shape| {
            let run = Run::history(&workload, shape.get("scale"), host);
            let behind = Distribution::new(&run.behind);
            let stepped = Distribution::new(&run.stepped);
            let waits = Distribution::new(&run.waits);
            let excess = Distribution::new(&run.excess);
            eprintln!(
                "AUTHOR {host:?} files={} {shape}: behind={behind:?} steps={stepped:?} \
                 waits={waits:?} commit-excess={excess:?}",
                workload.files
            );
            assert!(
                stepped.max <= 1,
                "an author waited behind {} steps",
                stepped.max
            );
            assert!(
                excess.max <= bound,
                "a commit did {} units of maintenance past its pacing, more than a step's {bound}",
                excess.max
            );
            assert!(
                run.over.is_none(),
                "a job passed its bound (job, units, bound): {:?}",
                run.over
            );
            Work::new().with("excess", excess.max)
        });
    })
    .settings(settings(4))
    .run();
}

/// L5 and L9: the segments and logs stay within the engine's file bound and three more (the
/// logs and a fold's segment), and the logs an open replays within three backlogs and two
/// commits, whether or not the host steps, however large the store: neither grows with it. A fold
/// at the bound waits on the merges under way while commits pay twice their pace, and the bound
/// grows to three segments per level of the store, so it never waits on a merge that grows with
/// the store. An open after a crash reads the logs and the segments' tables alone, and decodes
/// no block.
#[test]
fn the_files_and_the_replayed_log_stay_bounded_as_it_scales() {
    Hegel::new(|tc: TestCase| {
        let workload = Workload::draw(&tc);
        let host = draw_host(&tc);
        let scaling = Scaling::new(&[Dimension::flat("scale", 1, 2)])
            .slack("files", 3)
            .slack("logged", 2 * COMMIT);
        scaling.check(&tc, &mut |shape| {
            let run = Run::history(&workload, shape.get("scale"), host);
            let levels = levels(run.appended);
            eprintln!(
                "BOUNDS {host:?} files={} {shape}: held={} levels={levels} logged={} \
                 recovery={:?} replayed={}",
                workload.files, run.files, run.logged, run.recovery, run.replayed
            );
            assert!(
                run.files <= run.bound + 3,
                "the engine held {} files past its bound of {} ({levels} levels)",
                run.files,
                run.bound
            );
            assert!(
                run.logged <= 3 * BACKLOG + 2 * COMMIT,
                "an open would replay {} log bytes",
                run.logged
            );
            assert!(
                run.recovery.read <= run.replayed + TABLES * run.files as u64 + 2 * 4 * KIB,
                "an open after a crash read {} bytes to replay {}",
                run.recovery.read,
                run.replayed
            );
            assert_eq!(run.recovery.decoded, 0, "an open decoded a block");
            Work::new()
                .with("files", run.files as u64)
                .with("logged", run.logged)
        });
    })
    .settings(settings(4))
    .run();
}

/// L10: the engine writes each appended byte about once per level of the store and once more to
/// the log: tiering keeps at most log3(store / fold) + 1 levels, so what it writes grows with the
/// store times a logarithm.
#[test]
fn writes_amplify_by_the_levels_of_the_store_as_it_scales() {
    Hegel::new(|tc: TestCase| {
        let workload = Workload::draw(&tc);
        let host = draw_host(&tc);
        let scaling = Scaling::new(&[Dimension::linear("scale", 1, 2)]).slack("written", 64 * KIB);
        scaling.check(&tc, &mut |shape| {
            let run = Run::history(&workload, shape.get("scale"), host);
            let levels = levels(run.appended);
            let percent = run.written * 100 / run.appended.max(1);
            eprintln!(
                "AMPLIFICATION {host:?} files={} {shape}: appended={} written={} \
                 written/appended={percent}% levels={levels}",
                workload.files, run.appended, run.written
            );
            assert!(
                run.written <= (levels + 3) * run.appended + 64 * KIB,
                "the engine wrote {} bytes for {} appended over {levels} levels",
                run.written,
                run.appended
            );
            Work::new().with("written", run.written)
        });
    })
    .settings(settings(4))
    .run();
}

/// L6: a merge keeps the blocks reads were hitting. A hot set that fits the cache is read until
/// cached; a later fold merges over the segment holding it; rereading the hot set decodes no
/// block it had cached.
#[test]
fn a_merge_keeps_the_hot_blocks_cached() {
    Hegel::new(|tc: TestCase| {
        let (rows, size, every) = tc.draw(tuples!(
            gs::integers::<u32>().min_value(200).max_value(2_000),
            gs::integers::<usize>().min_value(16).max_value(256),
            gs::integers::<u32>().min_value(3).max_value(64)
        ));
        let io = Arc::new(MemoryIo::new());
        let meter = Meter::new(Arc::clone(&io));
        let options = Options {
            backlog: u64::MAX,
            cache: 8 * 1024 * 1024,
            files: 12,
        };
        let engine = Engine::open_with(io, "store", options).expect("open");
        let write = |from: u32| {
            for index in from..from + rows {
                let mut batch = Batch::new();
                let mut state = u64::from(index) | 1;
                let value = (0..size)
                    .map(|_| {
                        state ^= state << 13;
                        state ^= state >> 7;
                        state ^= state << 17;
                        state.to_le_bytes()[0]
                    })
                    .collect::<Vec<u8>>();
                batch.write(format!("k{index:08}").into_bytes(), value);
                engine.commit(batch, false).expect("commit");
            }
            while engine.maintenance().step(STEP).expect("step").remaining > 0 {}
        };
        write(0);
        let hot: Vec<Vec<u8>> = (0..rows)
            .step_by(every as usize)
            .map(|index| format!("k{index:08}").into_bytes())
            .collect();
        let read = || {
            meter
                .job(&engine, || {
                    for key in &hot {
                        assert!(
                            engine.read(key).expect("read").is_some(),
                            "a hot key is gone"
                        );
                    }
                })
                .0
                .decoded
        };
        read();
        assert_eq!(read(), 0, "the hot set did not stay cached");
        // Counted from the file names: `stored` scans the store, which would cache every block.
        let before = meter.files(".segment.");
        write(rows);
        let after = meter.files(".segment.");
        assert!(
            after.len() == 1 && after != before,
            "no merge ran over the hot segment: {before:?} then {after:?}"
        );
        let decoded = read();
        eprintln!(
            "CACHE rows={rows} hot={} decoded-after-merge={decoded}",
            hot.len()
        );
        assert_eq!(
            decoded, 0,
            "a merge dropped {decoded} hot blocks from the cache"
        );
    })
    .settings(settings(8))
    .run();
}

/// G7: a slice selects its entries by a heap over its sources: the comparisons it makes are a
/// logarithm of the sources per entry, and its searches of a block index one per source it
/// reads, never a pass over every source per entry or a scan of a segment. The bounds hold per
/// step however large the store.
fn compared(shape: &Shape, size: usize, every: u32) -> Work {
    let entry = 13 + size as u64;
    let io = Arc::new(MemoryIo::new());
    let meter = Meter::new(Arc::clone(&io));
    let options = Options {
        backlog: BACKLOG,
        cache: 64 * 1024,
        files: 16,
    };
    let engine = Engine::open_with(io, "store", options).expect("open");
    let scale = u32::try_from(shape.get("scale")).expect("scale");
    let rows = scale * 8 * u32::try_from(BACKLOG / entry).unwrap_or(1);
    let mut ratio: u64 = 0;
    for index in 0..rows {
        let mut batch = Batch::new();
        let key = index.wrapping_mul(2_654_435_761);
        batch.write(format!("k{key:010}").into_bytes(), vec![b'v'; size]);
        engine.commit(batch, false).expect("commit");
        if index % every != 0 {
            continue;
        }
        let sources = meter.files(".segment.").len() as u64 + 2;
        let (compared, seeks) = engine.compared();
        let step = engine.maintenance().step(STEP).expect("step");
        let (after, sought) = engine.compared();
        let (compared, seeks) = ((after - compared) as u64, (sought - seeks) as u64);
        let entries = step.work as u64 / entry + 1;
        let depth = u64::from((sources + 1).next_power_of_two().ilog2()) + 1;
        assert!(
            compared <= 2 * entries * depth + 2 * sources,
            "a step compared {compared} times for {entries} entries over {sources} sources"
        );
        assert!(
            seeks <= 2 * sources,
            "a step searched {seeks} block indexes over {sources} sources"
        );
        ratio = ratio.max(compared / entries);
    }
    eprintln!("COMPARED per entry {shape}: {ratio}");
    Work::new().with("compared per entry", ratio)
}

#[test]
fn a_slice_compares_a_logarithm_of_its_sources_per_entry_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::flat("scale", 1, 2)]).slack("compared per entry", 4);
    Hegel::new(|tc: TestCase| {
        let (size, every) = tc.draw(tuples!(
            gs::integers::<usize>().min_value(16).max_value(512),
            gs::integers::<u32>().min_value(1).max_value(4)
        ));
        scaling.check(&tc, &mut |shape| compared(shape, size, every));
    })
    .settings(settings(4))
    .run();
}

/// L9 at any depth: a store folded into as many levels as drawn keeps the logs an open replays
/// within three backlogs and two commits, and its files within the engine's bound, whether its
/// files are unbounded or a pool of forty, as the browser keeps. Commits alone pay for the
/// maintenance: no host steps.
#[test]
fn the_log_stays_bounded_at_any_depth() {
    Hegel::new(|tc: TestCase| {
        let (depth, backlog, pooled) = tc.draw(tuples!(
            gs::integers::<u32>().min_value(1).max_value(7),
            gs::sampled_from(vec![2 * KIB, 4 * KIB]),
            gs::booleans()
        ));
        let memory = Arc::new(MemoryIo::new());
        let io: Arc<dyn lsm::Io> = if pooled {
            let slots = (0..40)
                .map(|slot| lsm::Io::open(memory.as_ref(), &format!("pool-{slot}")).expect("slot"))
                .collect();
            Arc::new(lsm::PoolIo::open(slots).expect("pool"))
        } else {
            Arc::clone(&memory) as _
        };
        let options = Options {
            backlog,
            cache: 64 * 1024,
            files: 12,
        };
        let engine = Engine::open_with(Arc::clone(&io), "store", options).expect("open");
        let appended = backlog * 3u64.pow(depth);
        let size = 64;
        let commit = 2 * (11 + size) as u64;
        let (mut logged, mut held, mut bound) = (0, 0, 0);
        let mut index = 0u32;
        while u64::from(index) * commit < appended {
            let mut batch = Batch::new();
            for row in 0..2 {
                let key = (index * 2 + row).wrapping_mul(2_654_435_761);
                batch.write(format!("k{key:010}").into_bytes(), vec![b'v'; size]);
            }
            engine.commit(batch, false).expect("commit");
            index += 1;
            let names = io.names().expect("names");
            let log: u64 = names
                .iter()
                .filter(|name| name.contains(".log."))
                .map(|name| io.open(name).and_then(|file| file.size()).expect("size"))
                .sum();
            logged = logged.max(log);
            held = held.max(
                names
                    .iter()
                    .filter(|name| name.contains(".segment."))
                    .count(),
            );
            bound = bound.max(engine.maintenance().read().expect("read").files);
        }
        eprintln!(
            "DEPTH depth={depth} backlog={backlog} pooled={pooled} logged={logged} held={held} \
             bound={bound}"
        );
        assert!(
            logged <= 3 * backlog + 2 * commit,
            "a store {depth} levels deep kept {logged} log bytes over a backlog of {backlog}"
        );
        assert!(
            held <= bound + 2,
            "{held} segment files past a bound of {bound}"
        );
    })
    .settings(settings(12))
    .run();
}
