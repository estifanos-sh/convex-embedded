//! Law: whatever history of commits, fences, checkpoints, steps, ingests and reopens the engine
//! runs, over any options and files, every read path answers what the committed writes, deletes
//! and range deletions leave, in key order: a point read, a batched read, and a scan with any
//! bounds, order and limit, before and after every reopen.

mod support;

use std::ops::Bound;
use std::sync::Arc;

use hegel::generators as gs;
use hegel::TestCase;
use lsm::{Batch, Engine, Error, MemoryIo, Next, Options, Order, Phase, Pressure, Wake};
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

/// A close captures its target, the log's end when it is called: a commit after it answers
/// `Closing` and lands nothing, the reads answer every commit up to the target while the close
/// drains in steps, a second close changes nothing, and a reopen holds exactly those commits.
#[test]
fn a_close_drains_to_its_captured_target_and_takes_no_commit_past_it() {
    hegel::Hegel::new(|tc: TestCase| {
        let history = History::draw(&tc, 2, 24, false);
        let memory = Arc::new(MemoryIo::new());
        let pooled = matches!(history.files, Files::Pool);
        let options = history.options;
        let open = || Engine::open_with(support::files(&memory, pooled), "store", options);
        let mut engine = Arc::new(open().expect("open"));
        let mut model = Model::new();
        for step in &history.steps {
            step.apply(&mut model);
            engine = support::run(engine, step, &|| open().expect("open"));
        }
        let maintenance = engine.maintenance();
        let target = maintenance.close().expect("close");
        assert_eq!(
            maintenance.close(),
            Ok(target),
            "a second close moved the target"
        );
        let budget = tc.draw(gs::integers::<usize>().min_value(1).max_value(64 * 1024));
        loop {
            let mut batch = Batch::new();
            batch.write(key(0), b"late".to_vec());
            assert_eq!(engine.commit(batch, true), Err(Error::Closing));
            agree(&tc, &engine, &model);
            if maintenance.read().expect("read").phase == Phase::Closed {
                break;
            }
            assert_eq!(
                maintenance.read().expect("read").phase,
                Phase::Closing { target }
            );
            maintenance.step(budget).expect("step");
        }
        engine.close().expect("a closed engine closes again");
        drop(engine);
        agree(&tc, &Arc::new(open().expect("reopen")), &model);
    })
    .settings(settings(200))
    .run();
}

/// The maintenance machine hands out one step at a time to commits: a commit's wake while a
/// step it handed out has not run answers `None`, so a host that queues each step at its queue's
/// tail runs every job queued before it first; an idle host has no step queued, so it may take
/// one. A commit wakes it under pressure only; an idle host is asked to step
/// while work is under way or called for, until none is; a closed engine asks for nothing.
#[test]
fn maintenance_hands_out_one_step_at_a_time_and_only_for_work() {
    hegel::Hegel::new(|tc: TestCase| {
        let sizes: Vec<u16> = tc.draw(
            gs::vecs(gs::integers::<u16>().min_value(1).max_value(2048))
                .min_size(1)
                .max_size(64),
        );
        let options = Options {
            backlog: 16 * 1024,
            cache: 64 * 1024,
            files: 12,
        };
        let engine = Engine::open_with(Arc::new(MemoryIo::new()), "store", options).expect("open");
        let maintenance = engine.maintenance();
        assert_eq!(
            maintenance.wake(Wake::Idle),
            Ok(Next::None),
            "an empty store stepped"
        );
        assert_eq!(maintenance.wake(Wake::Commit), Ok(Next::None));
        for (index, size) in sizes.iter().enumerate() {
            let mut batch = Batch::new();
            batch.write(
                format!("k{index:04}").into_bytes(),
                vec![7; usize::from(*size)],
            );
            engine.commit(batch, false).expect("commit");
            let load = maintenance.read().expect("read");
            let next = maintenance.wake(Wake::Commit).expect("wake");
            assert_eq!(
                matches!(next, Next::Step { .. }),
                load.pressure > Pressure::None,
                "a commit's wake under {load:?} answered {next:?}"
            );
            if let Next::Step { budget } = next {
                assert!((1..=1024).contains(&budget), "a step of {budget}");
                assert_eq!(
                    maintenance.wake(Wake::Commit),
                    Ok(Next::None),
                    "a commit's wake handed out a second step"
                );
                maintenance.step(budget).expect("step");
            }
        }
        let mut steps = 0;
        while let Next::Step { budget } = maintenance.wake(Wake::Idle).expect("wake") {
            assert_eq!(
                maintenance.wake(Wake::Commit),
                Ok(Next::None),
                "a commit's wake handed out a second step"
            );
            maintenance.step(budget).expect("step");
            steps += 1;
            assert!(steps < 10_000, "idle steps never caught up");
        }
        let load = maintenance.read().expect("read");
        assert_eq!(
            load.extent, 0,
            "idle steps stopped with work left: {load:?}"
        );
        assert!(
            load.log < options.backlog / 8,
            "an idle store kept a log worth folding"
        );
        engine.close().expect("close");
        assert_eq!(maintenance.read().expect("read").phase, Phase::Closed);
        assert_eq!(
            maintenance.wake(Wake::Idle),
            Ok(Next::None),
            "a closed engine stepped"
        );
    })
    .settings(settings(100))
    .run();
}
