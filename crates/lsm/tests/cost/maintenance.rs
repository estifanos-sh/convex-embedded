//! Maintenance occupies the store's one thread in bounded jobs. Every job (a commit, with what it
//! pays toward folds and merges, or a host's step) is counted by the `Meter` in work units:
//! bytes read and written, and each sync at its weight. A host's queue runs on a `StepClock`
//! that advances by those units, so an author's wait is the work queued ahead of it, never wall
//! time. Each law holds at 1x and 10x the store.
//!
//! The options are the store's scaled down sixteenfold, so a drawn history makes hundreds of
//! folds and merges: a 64 KiB backlog, the host's checkpoint due at half of it, and a step of a
//! sixteenth (`WAL_WRITE_STEP_FRAMES` frames against the 8 MiB backlog).

use std::sync::Arc;

use hegel::generators as gs;
use hegel::{tuples, Hegel, TestCase};
use lsm::{Batch, Engine, MemoryIo, Options};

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
/// Syncs one job may wait on: a freeze's log, fresh log and manifest, then a seal and publish
/// of a fold and of a merge.
const SYNCS: u64 = 8;

/// What one step may occupy: its budget read and written twice over (a merge reads its inputs
/// and writes its output), one entry past the budget, a readahead per input, and its syncs.
fn step_bound(files: usize) -> u64 {
    4 * (STEP as u64 + COMMIT) + 2 * BLOCK * files as u64 + SYNCS * SYNC
}

/// What a commit of `bytes` may occupy: its frame, the merge work it pays for at `PACE`, read
/// and written, and one step's worth beside.
fn commit_bound(bytes: u64, files: usize) -> u64 {
    bytes + 2 * PACE * bytes + step_bound(files)
}

/// A commit's maintenance: what it occupied past its frame and the pacing it owes.
fn excess(occupancy: Occupancy, bytes: u64) -> u64 {
    occupancy.units().saturating_sub(bytes + 2 * PACE * bytes)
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
            gs::sampled_from(vec![6usize, 12])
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
    /// The most log bytes, and the most segment and log files, held between jobs.
    logged: u64,
    files: usize,
    /// Bytes the commits appended, and bytes the engine wrote.
    appended: u64,
    written: u64,
    /// Whether a job passed its bound, and the first that did.
    over: Option<(Job, u64, u64)>,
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
            appended: 0,
            written: 0,
            over: None,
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
                    if host == Host::Paced
                        && (draining || engine.backlog().expect("backlog") >= DUE)
                    {
                        draining = true;
                        if !clock.queued(Job::Step) {
                            clock.push(Job::Step);
                        }
                    }
                    (
                        occupancy,
                        commit_bound(bytes, workload.files),
                        excess(occupancy, bytes),
                    )
                }
                Job::Step => {
                    let (occupancy, step) = meter.job(&engine, || engine.step(STEP).expect("step"));
                    if step.remaining == 0 {
                        draining = false;
                    } else if !clock.queued(Job::Step) {
                        clock.push(Job::Step);
                    }
                    (occupancy, step_bound(workload.files), occupancy.units())
                }
            };
            let units = occupancy.units();
            run.jobs.push(units);
            if units > bound && run.over.is_none() {
                run.over = Some((job, units, bound));
            }
            clock.ran(job, units, maintenance);
            run.logged = run.logged.max(meter.logged());
            run.files = run
                .files
                .max(meter.files(".segment.").len() + meter.files(".log.").len());
        }
        run.written = meter.io.written() as u64;
        run.behind = clock.behind;
        run.stepped = clock.stepped;
        run.waits = clock.waits;
        run
    }

    fn largest(&self) -> u64 {
        self.jobs.iter().copied().max().unwrap_or_default()
    }
}

fn draw_host(tc: &TestCase) -> Host {
    if tc.draw(gs::booleans()) {
        Host::Paced
    } else {
        Host::Absent
    }
}

/// L1: no job, commit or step, occupies more than its bound, and the largest job at 10x the
/// store is no larger than at 1x: no path folds a whole log or runs a merge to its end.
#[test]
#[ignore = "red until slice 2: a commit past the backlog folds the whole log, and a fold at the \
            file bound runs every merge to its end"]
fn every_job_occupies_one_bounded_step_at_1x_and_10x() {
    Hegel::new(|tc: TestCase| {
        let workload = Workload::draw(&tc);
        let host = draw_host(&tc);
        let one = Run::history(&workload, 1, host);
        let ten = Run::history(&workload, 10, host);
        let (small, large) = (Distribution::new(&one.jobs), Distribution::new(&ten.jobs));
        eprintln!(
            "OCCUPANCY {host:?} files={} 1x={small:?} 10x={large:?}",
            workload.files
        );
        assert!(
            one.over.is_none() && ten.over.is_none(),
            "a job passed its bound (job, units, bound): 1x {:?}, 10x {:?}",
            one.over,
            ten.over
        );
        assert!(
            ten.largest() <= one.largest() + one.largest() / 4 + STEP as u64,
            "the largest job grew with the store: {small:?}, then {large:?}"
        );
    })
    .settings(settings(4))
    .run();
}

/// L2: an author waits behind at most one step, and no commit ahead of it does more than a
/// step's work past its own frame and pacing, so the maintenance an author waits behind is one
/// bounded step and the bounded remainders of the commits queued with it, at 1x and 10x. Waits
/// are counted in the `StepClock`'s units, and their distribution is reported.
#[test]
#[ignore = "red until slice 2: a commit past the backlog folds the whole log, and a step at the \
            file bound runs every merge to its end"]
fn an_author_waits_behind_one_bounded_step_at_1x_and_10x() {
    Hegel::new(|tc: TestCase| {
        let workload = Workload::draw(&tc);
        let host = draw_host(&tc);
        for scale in [1, 10] {
            let run = Run::history(&workload, scale, host);
            let behind = Distribution::new(&run.behind);
            let stepped = Distribution::new(&run.stepped);
            let waits = Distribution::new(&run.waits);
            let excess = Distribution::new(&run.excess);
            eprintln!(
                "AUTHOR {host:?} files={} scale={scale}x behind={behind:?} steps={stepped:?} \
                 waits={waits:?} commit-excess={excess:?}",
                workload.files
            );
            let bound = step_bound(workload.files);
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
        }
    })
    .settings(settings(4))
    .run();
}

/// L5 and L9: the engine's segments and logs stay within the file bound and the logs within two
/// backlogs and a commit, whether or not the host steps, at 1x and 10x: the files a pool holds
/// and the bytes an open replays do not grow with the store.
#[test]
fn the_files_and_the_replayed_log_stay_bounded_at_1x_and_10x() {
    Hegel::new(|tc: TestCase| {
        let workload = Workload::draw(&tc);
        let host = draw_host(&tc);
        for scale in [1, 10] {
            let run = Run::history(&workload, scale, host);
            eprintln!(
                "BOUNDS {host:?} files={} scale={scale}x held={} logged={}",
                workload.files, run.files, run.logged
            );
            // The bound counts segments and merge outputs; a fold's segment, the frozen log and
            // the current one come beside them.
            assert!(
                run.files <= workload.files + 3,
                "the engine held {} files past its bound of {}",
                run.files,
                workload.files
            );
            assert!(
                run.logged <= 2 * BACKLOG + 2 * COMMIT,
                "an open would replay {} log bytes",
                run.logged
            );
        }
    })
    .settings(settings(4))
    .run();
}

/// L10: the engine writes each appended byte about once per level of the store and once more to
/// the log: tiering keeps at most log3(store / fold) + 1 levels.
#[test]
fn writes_amplify_by_the_levels_of_the_store_at_1x_and_10x() {
    Hegel::new(|tc: TestCase| {
        let workload = Workload::draw(&tc);
        let host = draw_host(&tc);
        for scale in [1, 10] {
            let run = Run::history(&workload, scale, host);
            let folds = (run.appended / (BACKLOG / 2)).max(1);
            let levels = u64::from(folds.ilog(3)) + 1;
            let percent = run.written * 100 / run.appended.max(1);
            eprintln!(
                "AMPLIFICATION {host:?} files={} scale={scale}x appended={} written={} \
                 written/appended={percent}% levels={levels}",
                workload.files, run.appended, run.written
            );
            assert!(
                run.written <= (levels + 3) * run.appended + 64 * KIB,
                "the engine wrote {} bytes for {} appended over {levels} levels",
                run.written,
                run.appended
            );
        }
    })
    .settings(settings(4))
    .run();
}

/// L6: a merge keeps the blocks reads were hitting. A hot set that fits the cache is read until
/// cached; a later fold merges over the segment holding it; rereading the hot set decodes no
/// block it had cached.
#[test]
#[ignore = "red until slice 3: a merge's publish drops every cached block of its inputs"]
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
            while engine.step(STEP).expect("step").remaining > 0 {}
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
