//! Law: whatever history of commits, fences, checkpoints, steps, ingests and reopens the engine
//! runs, over any options and files, every read path answers what the committed writes, deletes
//! and range deletions leave, in key order: a point read, a batched read, and a scan with any
//! bounds, order and limit, before and after every reopen.

mod support;

use std::ops::Bound;
use std::sync::Arc;

use hegel::generators as gs;
use hegel::TestCase;
use lsm::{Batch, Engine, MemoryIo, Order};
use support::{key, settings, Dir, Files, History, Model, KEYS};

fn bound(kind: u8, at: u8) -> Bound<Vec<u8>> {
    match kind % 3 {
        0 => Bound::Unbounded,
        1 => Bound::Included(key(at)),
        _ => Bound::Excluded(key(at)),
    }
}

fn borrowed(bound: &Bound<Vec<u8>>) -> Bound<&[u8]> {
    match bound {
        Bound::Unbounded => Bound::Unbounded,
        Bound::Included(key) => Bound::Included(key),
        Bound::Excluded(key) => Bound::Excluded(key),
    }
}

fn inner(bound: &Bound<Vec<u8>>) -> Option<&Vec<u8>> {
    match bound {
        Bound::Unbounded => None,
        Bound::Included(key) | Bound::Excluded(key) => Some(key),
    }
}

/// The model's rows within the bounds; bounds that cross hold none.
fn within(
    model: &Model,
    lower: &Bound<Vec<u8>>,
    upper: &Bound<Vec<u8>>,
) -> Vec<(Vec<u8>, Vec<u8>)> {
    if let (Some(low), Some(high)) = (inner(lower), inner(upper)) {
        if low > high || (low == high && matches!(lower, Bound::Excluded(_))) {
            return Vec::new();
        }
    }
    model
        .range::<Vec<u8>, _>((lower.clone(), upper.clone()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// Every read path of `engine` against `model`, with drawn bounds, order, limit and batch.
fn agree(tc: &TestCase, engine: &Arc<Engine>, model: &Model) {
    for index in 0..=KEYS {
        let held = format!("k{index:02}").into_bytes();
        assert_eq!(engine.read(&held).expect("read"), model.get(&held).cloned());
    }
    let (lower_kind, lower, upper_kind, upper, descending, limit) = tc.draw(hegel::tuples!(
        gs::integers::<u8>(),
        gs::integers::<u8>(),
        gs::integers::<u8>(),
        gs::integers::<u8>(),
        gs::booleans(),
        gs::integers::<usize>().min_value(1).max_value(64),
    ));
    let (lower, upper) = (bound(lower_kind, lower), bound(upper_kind, upper));
    let order = if descending { Order::Desc } else { Order::Asc };
    let mut expected = within(model, &lower, &upper);
    if descending {
        expected.reverse();
    }
    let all = engine
        .scan(borrowed(&lower), borrowed(&upper), order, usize::MAX)
        .expect("scan");
    assert_eq!(all, expected, "{lower:?}..{upper:?} {order:?}");
    expected.truncate(limit);
    let transaction = engine.transaction();
    assert_eq!(
        transaction
            .scan(borrowed(&lower), borrowed(&upper), order, limit)
            .expect("scan"),
        expected
    );
    let mut visited = Vec::new();
    transaction
        .visit(
            borrowed(&lower),
            borrowed(&upper),
            order,
            limit,
            &mut |key, value| visited.push((key.to_vec(), value.to_vec())),
        )
        .expect("visit");
    assert_eq!(visited, expected);
    let mut batch = tc.draw(gs::vecs(gs::integers::<u8>().max_value(KEYS)).max_size(16));
    if tc.draw(gs::booleans()) {
        batch.sort_unstable();
    }
    let keys: Vec<Vec<u8>> = batch
        .iter()
        .map(|index| format!("k{index:02}").into_bytes())
        .collect();
    let refs: Vec<&[u8]> = keys.iter().map(Vec::as_slice).collect();
    let mut read = vec![None; keys.len()];
    transaction
        .read_many(&refs, &mut |at, value| read[at] = Some(value.to_vec()))
        .expect("read many");
    let wanted: Vec<_> = keys.iter().map(|held| model.get(held).cloned()).collect();
    assert_eq!(read, wanted);
}

#[test]
fn every_read_path_answers_what_a_drawn_history_committed_across_reopens() {
    hegel::Hegel::new(|tc: TestCase| {
        let history = History::draw(&tc, 6, 32, true);
        let memory = Arc::new(MemoryIo::new());
        let dir = Dir::new();
        let options = history.options;
        let open = || {
            let io = match history.files {
                Files::Memory => Arc::clone(&memory) as _,
                Files::Pool => support::files(&memory, true),
                Files::Directory => dir.io(),
            };
            Engine::open_with(io, "store", options).expect("open")
        };
        let mut engine = Arc::new(open());
        let mut model = Model::new();
        for step in &history.steps {
            step.apply(&mut model);
            engine = support::run(engine, step, &open);
            agree(&tc, &engine, &model);
        }
        engine.close().expect("close");
        drop(engine);
        agree(&tc, &Arc::new(open()), &model);
    })
    .settings(settings(300))
    .run();
}

/// The law's first counterexample: a scan whose bounds cross panicked in the memtable's
/// `BTreeMap::range` instead of answering no rows.
#[test]
fn a_scan_whose_bounds_cross_answers_no_rows() {
    let engine = Arc::new(Engine::open(Arc::new(MemoryIo::new()), "store").expect("open"));
    let mut batch = lsm::Batch::new();
    batch.write(key(0), Vec::new());
    engine.commit(batch, false).expect("commit");
    for (lower, upper) in [
        (Bound::Included(key(1)), Bound::Included(key(0))),
        (Bound::Excluded(key(0)), Bound::Excluded(key(0))),
        (Bound::Excluded(key(0)), Bound::Included(key(0))),
        (Bound::Included(key(0)), Bound::Excluded(key(0))),
    ] {
        for order in [Order::Asc, Order::Desc] {
            assert_eq!(
                engine
                    .scan(borrowed(&lower), borrowed(&upper), order, usize::MAX)
                    .expect("scan"),
                Vec::new(),
                "{lower:?}..{upper:?} {order:?}"
            );
        }
    }
}

/// A durable commit returns once its log is synced, with one sync; a commit that is not durable
/// syncs nothing, so its author never waits on the device.
#[test]
fn a_durable_commit_syncs_its_log_once_and_another_never() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    let mut syncs = Vec::new();
    for durable in [false, true, false, true] {
        let before = io.synced();
        let mut batch = Batch::new();
        batch.write(b"key".to_vec(), b"value".to_vec());
        engine.commit(batch, durable).expect("commit");
        syncs.push(io.synced() - before);
    }
    assert_eq!(syncs, [0, 1, 0, 1]);
}
