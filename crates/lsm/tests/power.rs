//! A power cut keeps each file's synced bytes plus any subset of its later writes. After every file
//! operation of any drawn history of commits (with range deletions), flushes, checkpoints, bounded
//! steps, ingests and reopens, over any options and either files, every such cut reopens to:
//!
//! - Fence: every commit a returned durable commit, `flush`, checkpoint, ingest or close covered.
//! - Atomicity: a prefix of the commits and ingests, each whole.
//! - Order: the two above even when the cut falls inside a checkpoint, a sliced merge or an
//!   ingest, which sync the log before they write a segment, and the segment before the manifest
//!   that names it.
//! - and a store that accepts, fences, and checkpoints later work.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use hegel::TestCase;
use lsm::{Batch, Cut, Engine, Error, Io, MemoryIo, Options, PoolIo};
use support::{content, files, settings, Files, History, Model};

/// Which unsynced operations of each file a cut keeps.
type Choice = Box<dyn Fn(&str, usize) -> Cut>;

/// After each step: the operations journaled, the states made, and the states fenced.
struct Mark {
    operations: usize,
    made: usize,
    fenced: usize,
}

/// A drawn history run to its end: its journal, every state it made, and its marks.
struct Run {
    io: Arc<MemoryIo>,
    options: Options,
    pooled: bool,
    states: Vec<Model>,
    marks: Vec<Mark>,
}

impl Run {
    fn draw(tc: &TestCase) -> Self {
        let history = History::draw(tc, 4, 16, false);
        let io = Arc::new(MemoryIo::new());
        let pooled = matches!(history.files, Files::Pool);
        let options = history.options;
        let open = || Engine::open_with(files(&io, pooled), "store", options).expect("open");
        let mut engine = Arc::new(open());
        let mut model = Model::new();
        let mut states = vec![model.clone()];
        let mut marks = vec![Mark {
            operations: io.operations(),
            made: 0,
            fenced: 0,
        }];
        for step in &history.steps {
            step.apply(&mut model);
            engine = support::run(engine, step, &open);
            if step.changes() {
                states.push(model.clone());
            }
            let made = states.len() - 1;
            let fenced = if step.fences() {
                made
            } else {
                marks.last().map_or(0, |mark| mark.fenced)
            };
            marks.push(Mark {
                operations: io.operations(),
                made,
                fenced,
            });
        }
        Self {
            io,
            options,
            pooled,
            states,
            marks,
        }
    }

    /// The states fenced once `at` operations are journaled, and the most made by then.
    fn window(&self, at: usize) -> (usize, usize) {
        let fenced = self
            .marks
            .iter()
            .filter(|mark| mark.operations <= at)
            .map(|mark| mark.fenced)
            .max()
            .unwrap_or(0);
        let made = self
            .marks
            .iter()
            .find(|mark| mark.operations >= at)
            .map_or(self.states.len() - 1, |mark| mark.made);
        (fenced, made)
    }

    fn reopen(&self, image: &Arc<MemoryIo>, what: &str) -> Engine {
        Engine::open_with(files(image, self.pooled), "store", self.options)
            .unwrap_or_else(|error| panic!("reopen {what}: {error}"))
    }

    /// The image holds a prefix of the states no shorter than `fenced`, and accepts more work.
    fn check(&self, image: &Arc<MemoryIo>, fenced: usize, made: usize, what: &str) {
        let engine = self.reopen(image, what);
        let found = content(&engine);
        let prefix = self.states[..=made]
            .iter()
            .rposition(|state| *state == found)
            .unwrap_or_else(|| panic!("{what}: the image is no prefix of the history"));
        assert!(
            prefix >= fenced,
            "{what}: the image holds {prefix} states, {fenced} were fenced"
        );
        let mut later = Batch::new();
        later.write(b"later".to_vec(), b"work".to_vec());
        engine.commit(later, true).expect("later commit");
        engine.checkpoint().expect("later checkpoint");
        drop(engine);
        let again = self.reopen(image, what);
        assert_eq!(again.read(b"later").expect("read"), Some(b"work".to_vec()));
    }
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
fn every_cut_after_every_operation_of_a_drawn_history_reopens_to_a_fenced_prefix() {
    hegel::Hegel::new(|tc: TestCase| {
        let run = Run::draw(&tc);
        for at in 0..=run.io.operations() {
            let (fenced, made) = run.window(at);
            for cut in cuts(&run.io.pending(at)) {
                let image = Arc::new(run.io.image(at, cut.as_ref()));
                run.check(&image, fenced, made, &format!("after {at} operations"));
            }
        }
    })
    .settings(settings(120))
    .run();
}

/// Storage that loses recent synced writes in any order, as Safari and Firefox on macOS can
/// (`fsync` there neither empties the drive cache nor orders writes): after every operation, the
/// last `lost` syncs never reached storage, and each file keeps any subset of what they would
/// have made durable, whatever later syncs kept. Fence cannot hold; every image reopens to a
/// prefix of the history, each state whole, and accepts more work.
///
/// Storage that loses whole flushes in order (Chrome on macOS, whose `F_BARRIERFSYNC` orders
/// writes without emptying the drive cache) leaves exactly the images the law above takes at an
/// earlier sync, so that law certifies it.
#[test]
#[ignore = "red until a manifest's predecessor files outlive it, so a lost segment falls back"]
fn every_image_that_loses_recent_synced_writes_in_any_order_reopens_to_a_prefix() {
    hegel::Hegel::new(|tc: TestCase| {
        let run = Run::draw(&tc);
        for lost in 1..=2 {
            for at in 0..=run.io.operations() {
                let syncs = run.io.syncs(at);
                if syncs < lost {
                    continue;
                }
                let (_, made) = run.window(at);
                for cut in Cut::families(8) {
                    let image = Arc::new(run.io.image_before(at, syncs - lost, |_, _| cut));
                    run.check(
                        &image,
                        0,
                        made,
                        &format!("after {at} operations losing {lost} flushes"),
                    );
                }
            }
        }
    })
    .settings(settings(24))
    .run();
}

fn batch(commit: usize, model: &mut Model) -> Batch {
    let mut batch = Batch::new();
    for index in 0..40usize {
        let key = format!("k{:03}", (index * 7 + commit * 13) % 97).into_bytes();
        let value = format!("c{commit}i{index}").into_bytes();
        batch.write(key.clone(), value.clone());
        model.insert(key, value);
    }
    batch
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
