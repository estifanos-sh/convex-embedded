//! A power cut keeps each file's synced bytes plus any subset of its later writes. After every file
//! operation of a workload of commits (with range deletions), flushes and checkpoints, every such cut reopens to:
//!
//! - Fence: every commit a returned durable commit, `flush`, or checkpoint covered.
//! - Atomicity: a prefix of the commits, each whole.
//! - Order: the two above even when the cut falls inside a checkpoint, which syncs the log before
//!   it writes a segment, and the segment before the manifest that names it.
//! - and a store that accepts, fences, and checkpoints later work.

use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::Arc;

use lsm::{Batch, Cut, Engine, Error, Io, MemoryIo, Order, PoolIo};

type Model = BTreeMap<Vec<u8>, Vec<u8>>;
/// Which unsynced operations of each file a cut keeps.
type Choice = Box<dyn Fn(&str, usize) -> Cut>;

enum Step {
    Commit { durable: bool },
    Flush,
    Checkpoint,
}

const STEPS: &[Step] = &[
    Step::Commit { durable: false },
    Step::Commit { durable: true },
    Step::Commit { durable: false },
    Step::Commit { durable: false },
    Step::Checkpoint,
    Step::Commit { durable: false },
    Step::Flush,
    Step::Commit { durable: false },
    Step::Checkpoint,
    Step::Commit { durable: true },
    Step::Checkpoint,
    Step::Commit { durable: false },
    Step::Checkpoint,
    Step::Commit { durable: false },
    Step::Checkpoint,
    Step::Commit { durable: false },
];

/// After each step: the operations journaled, the commits made, and the commits fenced.
struct Mark {
    operations: usize,
    commits: usize,
    fenced: usize,
}

fn batch(commit: usize, model: &mut Model) -> Batch {
    let mut batch = Batch::new();
    if commit % 3 == 2 {
        let (lower, upper) = (
            format!("k{:03}", commit * 11 % 60),
            format!("k{:03}", commit * 11 % 60 + 30),
        );
        model.retain(|key, _| {
            key.as_slice() < lower.as_bytes() || key.as_slice() >= upper.as_bytes()
        });
        batch.delete_range(lower.into_bytes(), upper.into_bytes());
    }
    for index in 0..40usize {
        let key = format!("k{:03}", (index * 7 + commit * 13) % 97).into_bytes();
        if (index + commit).is_multiple_of(6) {
            batch.delete(key.clone());
            model.remove(&key);
        } else {
            let value = format!("c{commit}i{index}")
                .repeat(1 + index % 5)
                .into_bytes();
            batch.write(key.clone(), value.clone());
            model.insert(key, value);
        }
    }
    batch
}

fn content(engine: &Engine) -> Model {
    engine
        .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)
        .expect("scan")
        .into_iter()
        .collect()
}

/// The engine's files: the memory files themselves, or a pool of twelve over them, as the browser
/// keeps its OPFS handles.
fn files(memory: &Arc<MemoryIo>, pooled: bool) -> Arc<dyn Io> {
    if !pooled {
        return Arc::clone(memory) as _;
    }
    let slots = (0..12)
        .map(|slot| memory.open(&format!("pool-{slot}")).expect("slot"))
        .collect();
    Arc::new(PoolIo::open(slots).expect("pool"))
}

fn run(pooled: bool) -> (Arc<MemoryIo>, Vec<Model>, Vec<Mark>) {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(files(&io, pooled), "store").expect("open");
    let mut model = Model::new();
    let mut states = vec![model.clone()];
    let mut marks = vec![Mark {
        operations: io.operations(),
        commits: 0,
        fenced: 0,
    }];
    for step in STEPS {
        let commits = states.len() - 1;
        let fenced = match step {
            Step::Commit { durable } => {
                engine
                    .commit(batch(commits, &mut model), *durable)
                    .expect("commit");
                states.push(model.clone());
                if *durable {
                    commits + 1
                } else {
                    marks.last().map_or(0, |mark| mark.fenced)
                }
            }
            Step::Flush => {
                engine.flush().expect("flush");
                commits
            }
            Step::Checkpoint => {
                engine.checkpoint().expect("checkpoint");
                commits
            }
        };
        marks.push(Mark {
            operations: io.operations(),
            commits: states.len() - 1,
            fenced,
        });
    }
    (io, states, marks)
}

fn cuts(pending: &BTreeMap<String, usize>) -> Vec<Choice> {
    let most = pending.values().copied().max().unwrap_or(0);
    let mut out: Vec<Choice> = Cut::families(most)
        .into_iter()
        .map(|cut| Box::new(move |_: &str, _: usize| cut) as Choice)
        .collect();
    for file in pending.keys() {
        let only = file.clone();
        out.push(Box::new(
            move |name: &str, _| if name == only { Cut::All } else { Cut::None },
        ));
        let lost = file.clone();
        out.push(Box::new(
            move |name: &str, _| if name == lost { Cut::None } else { Cut::All },
        ));
    }
    out
}

#[test]
fn every_cut_after_every_operation_reopens_to_a_fenced_prefix_that_accepts_more_work() {
    sweep(false);
}

#[test]
fn every_cut_of_the_file_pool_reopens_to_a_fenced_prefix_that_accepts_more_work() {
    sweep(true);
}

fn sweep(pooled: bool) {
    let (io, states, marks) = run(pooled);
    let mut images = 0;
    for at in 0..=io.operations() {
        let fenced = marks
            .iter()
            .filter(|mark| mark.operations <= at)
            .map(|mark| mark.fenced)
            .max()
            .unwrap_or(0);
        let made = marks
            .iter()
            .find(|mark| mark.operations >= at)
            .map_or(states.len() - 1, |mark| mark.commits);
        for cut in cuts(&io.pending(at)) {
            let image = Arc::new(io.image(at, cut.as_ref()));
            images += 1;
            let engine = Engine::open(files(&image, pooled), "store")
                .unwrap_or_else(|error| panic!("reopen after {at} operations: {error}"));
            let found = content(&engine);
            let prefix = states[..=made]
                .iter()
                .rposition(|state| *state == found)
                .unwrap_or_else(|| panic!("after {at} operations the image is no commit prefix"));
            assert!(
                prefix >= fenced,
                "after {at} operations the image holds {prefix} commits, {fenced} were fenced"
            );
            let mut later = Batch::new();
            later.write(b"later".to_vec(), b"work".to_vec());
            engine.commit(later, true).expect("later commit");
            engine.checkpoint().expect("later checkpoint");
            let again = Engine::open(files(&image, pooled), "store").expect("reopen after work");
            assert_eq!(again.read(b"later").expect("read"), Some(b"work".to_vec()));
        }
    }
    assert!(
        images > 2 * io.operations(),
        "the sweep reopened only {images} images over {} operations",
        io.operations()
    );
}

/// Storage that loses recent synced writes in any order, as Safari and Firefox on macOS can
/// (`fsync` there neither empties the drive cache nor orders writes): after every operation, the
/// last `lost` syncs never reached storage, and each file keeps any subset of what they would
/// have made durable, whatever later syncs kept. Fence cannot hold; every image reopens to a
/// prefix of the commits, each whole, and accepts more work.
///
/// Storage that loses whole flushes in order (Chrome on macOS, whose `F_BARRIERFSYNC` orders
/// writes without emptying the drive cache) leaves exactly the images the sweep above takes at an
/// earlier sync, so that sweep certifies it.
fn sweep_lost(pooled: bool, lost: usize) {
    let (io, states, marks) = run(pooled);
    let mut images = 0;
    for at in 0..=io.operations() {
        let syncs = io.syncs(at);
        if syncs < lost {
            continue;
        }
        let made = marks
            .iter()
            .find(|mark| mark.operations >= at)
            .map_or(states.len() - 1, |mark| mark.commits);
        for cut in Cut::families(8) {
            let image = Arc::new(io.image_before(at, syncs - lost, |_, _| cut));
            images += 1;
            let engine = Engine::open(files(&image, pooled), "store").unwrap_or_else(|error| {
                panic!("reopen after {at} operations losing {lost} flushes: {error}")
            });
            let found = content(&engine);
            assert!(
                states[..=made].contains(&found),
                "after {at} operations losing {lost} flushes the image is no commit prefix"
            );
            let mut later = Batch::new();
            later.write(b"later".to_vec(), b"work".to_vec());
            engine.commit(later, true).expect("later commit");
            engine.checkpoint().expect("later checkpoint");
        }
    }
    assert!(
        images > io.operations(),
        "the sweep reopened only {images} images"
    );
}

#[test]
#[ignore = "red until a manifest's predecessor files outlive it, so a lost segment falls back"]
fn every_image_that_loses_recent_synced_writes_in_any_order_reopens_to_a_commit_prefix() {
    for lost in 1..=2 {
        sweep_lost(false, lost);
        sweep_lost(true, lost);
    }
}

#[test]
fn a_failed_durable_sync_ends_the_engine_and_the_files_reopen_to_what_was_fenced() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    let mut model = Model::new();
    engine
        .commit(batch(0, &mut model), true)
        .expect("first commit");
    let fenced = model.clone();
    io.fail_syncs_after(0);
    let mut lost = model.clone();
    assert_eq!(
        engine.commit(batch(1, &mut lost), true),
        Err(Error::Indeterminate)
    );
    assert_eq!(engine.read(b"k000"), Err(Error::Ended));
    assert_eq!(engine.checkpoint(), Err(Error::Ended));
    let image = Arc::new(io.image(io.operations(), |_, _| Cut::None));
    assert_eq!(
        content(&Engine::open(image as _, "store").expect("reopen")),
        fenced
    );
}

#[test]
fn a_pool_refuses_a_slot_holding_bytes_it_did_not_write() {
    let memory = Arc::new(MemoryIo::new());
    let foreign = memory.open("pool-0").expect("slot");
    foreign.write(0, b"SQLite format 3\0").expect("write");
    let slots = (0..12)
        .map(|slot| memory.open(&format!("pool-{slot}")).expect("slot"))
        .collect();
    assert!(matches!(PoolIo::open(slots), Err(Error::Corrupt { .. })));
}
