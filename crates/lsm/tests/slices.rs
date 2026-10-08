//! Merges run in bounded slices off the commit path: no commit writes more than a fold and a
//! slice, whatever the store's size, and a power cut inside a sliced merge loses nothing.

use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::Arc;

use lsm::{Batch, Cut, Engine, MemoryIo, Options, Order};
use testkit::{Dimension, Scaling, Shape, Work};

const KIB: usize = 1024;

/// A fold bound far below the store, so a load makes hundreds of folds and merges; and no file
/// bound, which a directory or memory does not need, so no fold finishes merges early.
fn options() -> Options {
    Options {
        backlog: 64 * KIB as u64,
        files: usize::MAX,
        ..Options::default()
    }
}

/// Four rows of a kibibyte each, drawn so segment blocks do not compress and each byte a commit
/// appends stays a byte of every fold and merge.
fn batch(commit: u32) -> Batch {
    let mut batch = Batch::new();
    for row in 0..4 {
        let key = (commit * 4 + row).wrapping_mul(2_654_435_761);
        let mut state = u64::from(key) | 1;
        let value = (0..KIB)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()[0]
            })
            .collect::<Vec<u8>>();
        batch.write(format!("k{key:08x}").into_bytes(), value);
    }
    batch
}

fn segments(io: &MemoryIo) -> usize {
    io.names()
        .iter()
        .filter(|name| name.contains(".segment."))
        .count()
}

fn content(engine: &Engine) -> BTreeMap<Vec<u8>, Vec<u8>> {
    engine
        .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)
        .expect("scan")
        .into_iter()
        .collect()
}

/// A fold writes the backlog and its table; the slice a commit pays for is its pace times its
/// own bytes, eight at least and twice the store's levels, since tiering rewrites each byte once
/// per level. The fold never grows with the store, and the slice grows only with its depth.
const BOUND: usize = 2 * 64 * KIB;

/// The pace of a store of `commits` commits: twice its levels, eight at least.
fn pace(commits: u32) -> usize {
    let folds = (commits as usize * 4 * KIB / (64 * KIB)).max(1);
    8.max(2 * (folds.ilog(3) as usize + 1))
}

/// The most one commit of a load of `commits` wrote, against the pace of a store that size.
fn loaded(shape: &Shape) -> Work {
    let commits = u32::try_from(shape.get("commits")).expect("commits");
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open_with(Arc::clone(&io) as _, "store", options()).expect("open");
    let mut most = 0;
    for commit in 0..commits {
        let before = io.written();
        engine.commit(batch(commit), false).expect("commit");
        most = most.max(io.written() - before);
    }
    eprintln!("SLICE {commits} commits: at most {most} bytes written by one commit");
    assert!(
        most <= BOUND * pace(commits) / 8,
        "{commits} commits: one commit wrote {most} bytes"
    );
    // Twice the tiering bound, log3(folds) + 2, for the outputs of merges under way.
    let folds = commits as usize * 4 * KIB / (64 * KIB);
    let bound = 2 * (folds.ilog(3) as usize + 2);
    let segments = segments(&io);
    eprintln!("SLICE {commits} commits: {segments} segment files, bound {bound}");
    assert!(
        segments <= bound,
        "{commits} commits: sliced merges alone left {segments} segment files"
    );
    engine.maintenance().drain().expect("drain");
    assert_eq!(content(&engine).len(), commits as usize * 4);
    let files = engine.files().expect("files").len();
    assert!(
        files <= 12,
        "{commits} commits left {files} files after a checkpoint"
    );
    let paced = most * 8 / pace(commits);
    Work::new().with("paced", u64::try_from(paced).expect("bytes"))
}

/// No commit writes more than a fold and a slice of its pace, whatever the store's size; a commit
/// pays twice its pace while the log is past its backlog.
#[test]
fn no_commit_writes_more_than_a_fold_and_a_slice_as_it_scales() {
    Scaling::new(&[Dimension::flat("commits", 500, 1_000)])
        .steady("paced")
        .slack("paced", BOUND as u64)
        .run(testkit::settings(2), loaded);
}

#[test]
fn every_cut_inside_sliced_merges_reopens_to_a_fenced_commit_prefix() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open_with(Arc::clone(&io) as _, "store", options()).expect("open");
    let mut states = vec![BTreeMap::new()];
    let mut marks = vec![(io.operations(), 0)];
    for commit in 0..160 {
        let durable = commit % 16 == 15;
        engine.commit(batch(commit), durable).expect("commit");
        states.push(content(&engine));
        let fenced = if durable {
            states.len() - 1
        } else {
            marks.last().map_or(0, |mark| mark.1)
        };
        marks.push((io.operations(), fenced));
    }
    for at in (0..=io.operations()).step_by(7) {
        let fenced = marks
            .iter()
            .filter(|mark| mark.0 <= at)
            .map(|mark| mark.1)
            .max()
            .unwrap_or(0);
        for cut in [Cut::None, Cut::All, Cut::Lost(0), Cut::Torn(1)] {
            let image = Arc::new(io.image(at, |_, _| cut));
            let reopened = Engine::open_with(image as _, "store", options())
                .unwrap_or_else(|error| panic!("reopen after {at} operations: {error}"));
            let found = content(&reopened);
            let prefix = states
                .iter()
                .rposition(|state| *state == found)
                .unwrap_or_else(|| panic!("after {at} operations the image is no commit prefix"));
            assert!(
                prefix >= fenced,
                "after {at} operations the image holds {prefix} commits, {fenced} were fenced"
            );
        }
    }
}

#[test]
fn a_small_commit_pays_merge_work_in_proportion_to_its_bytes() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open_with(Arc::clone(&io) as _, "store", options()).expect("open");
    let mut most = 0;
    for commit in 0..400 {
        engine.commit(batch(commit), false).expect("commit");
        if commit % 10 != 9 {
            continue;
        }
        let backlog = engine.maintenance().read().expect("read").log;
        let (read, written) = (io.read(), io.written());
        for row in 0..20u32 {
            let mut small = Batch::new();
            small.write(
                format!("small{commit:04}{row:04}").into_bytes(),
                vec![b's'; 48],
            );
            engine.commit(small, false).expect("commit");
        }
        // A window whose commits fold the log pays the fold, which the gate above bounds.
        if engine.maintenance().read().expect("read").log < backlog {
            continue;
        }
        most = most.max(io.read() - read + io.written() - written);
    }
    eprintln!("SLICE 20 small commits: at most {most} bytes read and written");
    assert!(
        most <= 64 * KIB,
        "20 commits of 57 bytes each read and wrote {most} bytes"
    );
}

#[test]
fn steps_finish_every_merge_under_way_and_then_answer_none_remains() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open_with(Arc::clone(&io) as _, "store", options()).expect("open");
    let mut commits = 0;
    while io.names().len() <= engine.files().expect("files").len() {
        engine.commit(batch(commits), false).expect("commit");
        commits += 1;
        assert!(commits < 400, "no merge was under way while committing");
    }
    let before = io.written();
    let mut steps = 0;
    while engine.maintenance().step(16 * KIB).expect("step").remaining > 0 {
        steps += 1;
        assert!(steps < 10_000, "steps never finished the merges");
    }
    assert!(io.written() > before, "the steps wrote no merge");
    assert_eq!(
        engine.maintenance().step(16 * KIB).expect("step").remaining,
        0
    );
    let after = io.written();
    let mut small = Batch::new();
    small.write(b"small".to_vec(), vec![b's'; 48]);
    engine.commit(small, false).expect("commit");
    assert!(
        io.written() - after < KIB,
        "a commit after every merge finished still merged"
    );
    assert_eq!(content(&engine).len(), commits as usize * 4 + 1);
}

#[test]
fn close_leaves_only_the_files_the_engine_names() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open_with(Arc::clone(&io) as _, "store", options()).expect("open");
    let mut commits = 0;
    while io.names().len() <= engine.files().expect("files").len() {
        engine.commit(batch(commits), false).expect("commit");
        commits += 1;
        assert!(commits < 400, "no merge was under way while committing");
    }
    engine.close().expect("close");
    let mut named = engine.files().expect("files");
    let mut held = io.names();
    named.sort();
    held.sort();
    assert_eq!(held, named, "close left a merge's output behind");
}

/// A pool holds a fixed number of files: the engine keeps its segments and merge outputs within
/// what the pool holds beside the manifest, both logs and a fold's segment, however deep the
/// store grows past what its option's bound covers, and loses nothing waiting on merges.
#[test]
fn a_fold_at_a_full_pool_waits_on_the_merges_and_never_overflows_it() {
    let memory = MemoryIo::new();
    let slots = (0..8)
        .map(|slot| lsm::Io::open(&memory, &format!("pool-{slot}")).expect("slot"))
        .collect();
    let pool = Arc::new(lsm::PoolIo::open(slots).expect("pool"));
    let options = Options {
        files: 4,
        ..options()
    };
    let engine = Engine::open_with(Arc::clone(&pool) as _, "store", options).expect("open");
    let mut most = 0;
    for commit in 0..400 {
        engine.commit(batch(commit), false).expect("commit");
        most = most.max(lsm::Io::names(pool.as_ref()).expect("names").len());
        assert!(
            engine.maintenance().read().expect("read").files <= 4,
            "the bound outgrew the pool"
        );
    }
    assert!(most <= 8, "{most} files in a pool of eight");
    engine.maintenance().drain().expect("drain");
    assert_eq!(content(&engine).len(), 1_600);
}

/// A checkpoint step's budget: the host's 256 frames of 2 KiB, scaled to this store.
const STEP: usize = 64 * KIB;

/// Bytes a step writes past its budget, at most: the builder's buffered blocks, the entry that
/// crosses the budget, and a manifest slot.
const SLACK: usize = 24 * KIB;

/// A fold bound above the backlog a host checkpoints, so the checkpoint, not a commit, folds it.
fn stepped() -> Options {
    Options {
        backlog: 1024 * KIB as u64,
        files: usize::MAX,
        ..Options::default()
    }
}

/// The most one checkpoint step writes over a store of `commits` commits and 200 more in its log.
fn stepped_through(shape: &Shape) -> Work {
    let commits = u32::try_from(shape.get("commits")).expect("commits");
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open_with(Arc::clone(&io) as _, "store", stepped()).expect("open");
    for commit in 0..commits {
        engine.commit(batch(commit), false).expect("commit");
    }
    let mut next = commits;
    for _ in 0..200 {
        engine.commit(batch(next), false).expect("commit");
        next += 1;
    }
    let mut most = 0;
    let mut steps = 0;
    loop {
        let before = io.written();
        let step = engine.maintenance().step(STEP).expect("step");
        most = most.max(io.written() - before);
        steps += 1;
        if step.remaining == 0 {
            break;
        }
        assert!(
            steps < 10_000,
            "{commits} commits: the steps never finished"
        );
        engine
            .commit(batch(next), false)
            .expect("commit between steps");
        next += 1;
    }
    eprintln!("STEP {commits} commits: {steps} steps, at most {most} bytes written by one");
    assert!(
        most <= STEP + SLACK,
        "{commits} commits: one checkpoint step wrote {most} bytes"
    );
    assert!(
        steps > 1,
        "{commits} commits: one step folded the whole log"
    );
    assert_eq!(content(&engine).len(), next as usize * 4);
    drop(engine);
    let reopened = Engine::open_with(Arc::clone(&io) as _, "store", stepped()).expect("reopen");
    assert_eq!(content(&reopened).len(), next as usize * 4);
    Work::new().with("most", u64::try_from(most).expect("bytes"))
}

/// Law: a checkpoint step folds the log and runs merges in slices of its budget, so an author
/// queued behind one waits for at most that budget of writes, however large the store and the
/// merges the fold calls for; commits land between the steps, and the steps finish.
#[test]
fn a_checkpoint_step_writes_at_most_its_budget_as_it_scales() {
    Scaling::new(&[Dimension::flat("commits", 250, 500)])
        .steady("most")
        .slack("most", (STEP / 4) as u64)
        .run(testkit::settings(2), stepped_through);
}

#[test]
fn every_cut_inside_checkpoint_steps_reopens_to_a_fenced_commit_prefix() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open_with(Arc::clone(&io) as _, "store", options()).expect("open");
    let mut states = vec![BTreeMap::new()];
    let mut marks = vec![(io.operations(), 0)];
    for commit in 0..120 {
        let durable = commit % 16 == 15;
        engine.commit(batch(commit), durable).expect("commit");
        if commit % 3 == 0 {
            engine.maintenance().step(8 * KIB).expect("step");
        }
        states.push(content(&engine));
        let fenced = if durable {
            states.len() - 1
        } else {
            marks.last().map_or(0, |mark| mark.1)
        };
        marks.push((io.operations(), fenced));
    }
    for at in (0..=io.operations()).step_by(5) {
        let fenced = marks
            .iter()
            .filter(|mark| mark.0 <= at)
            .map(|mark| mark.1)
            .max()
            .unwrap_or(0);
        for cut in [Cut::None, Cut::All, Cut::Lost(0), Cut::Torn(1)] {
            let image = Arc::new(io.image(at, |_, _| cut));
            let reopened = Engine::open_with(image as _, "store", options())
                .unwrap_or_else(|error| panic!("reopen after {at} operations: {error}"));
            let found = content(&reopened);
            let prefix = states
                .iter()
                .rposition(|state| *state == found)
                .unwrap_or_else(|| panic!("after {at} operations the image is no commit prefix"));
            assert!(
                prefix >= fenced,
                "after {at} operations the image holds {prefix} commits, {fenced} were fenced"
            );
            let mut more = Batch::new();
            more.write(b"more".to_vec(), b"work".to_vec());
            reopened.commit(more, true).expect("more work");
            while reopened
                .maintenance()
                .step(8 * KIB)
                .expect("step")
                .remaining
                > 0
            {}
        }
    }
}
