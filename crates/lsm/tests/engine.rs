//! The engine reads what it committed, in key order, across the memtable, segments, a merge, and
//! a reopen.

use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::Arc;

use lsm::{Batch, Engine, FsIo, MemoryIo, Order};

fn key(index: u32) -> Vec<u8> {
    format!("k{index:06}").into_bytes()
}

fn value(index: u32, round: u32) -> Vec<u8> {
    format!("v{index}-{round}")
        .repeat(1 + (index % 7) as usize)
        .into_bytes()
}

/// A model and an engine driven through the same rounds of writes, deletes and checkpoints.
fn driven(io: &Arc<MemoryIo>) -> (Engine, BTreeMap<Vec<u8>, Vec<u8>>) {
    let engine = Engine::open(Arc::clone(io) as _, "store").expect("open");
    let mut model = BTreeMap::new();
    for round in 0..9u32 {
        for chunk in 0..10u32 {
            let mut batch = Batch::new();
            for index in (0..600u32).skip(chunk as usize).step_by(10) {
                if (index + round) % 5 == 0 {
                    batch.delete(key(index));
                    model.remove(&key(index));
                } else {
                    batch.write(key(index), value(index, round));
                    model.insert(key(index), value(index, round));
                }
            }
            engine.commit(batch, chunk % 3 == 0).expect("commit");
        }
        if round % 2 == 1 {
            engine.checkpoint().expect("checkpoint");
        }
    }
    (engine, model)
}

fn all(engine: &Engine, order: Order) -> Vec<(Vec<u8>, Vec<u8>)> {
    engine
        .scan(Bound::Unbounded, Bound::Unbounded, order, usize::MAX)
        .expect("scan")
}

#[test]
fn reads_and_scans_match_a_model_across_checkpoints_merges_and_reopen() {
    let io = Arc::new(MemoryIo::new());
    let (engine, model) = driven(&io);
    let expected: Vec<_> = model.clone().into_iter().collect();
    assert_eq!(all(&engine, Order::Asc), expected);
    let mut reversed = expected.clone();
    reversed.reverse();
    assert_eq!(all(&engine, Order::Desc), reversed);
    for index in 0..600 {
        assert_eq!(
            engine.read(&key(index)).expect("read"),
            model.get(&key(index)).cloned()
        );
    }
    engine.close().expect("close");
    let reopened = Engine::open(Arc::clone(&io) as _, "store").expect("reopen");
    assert_eq!(all(&reopened, Order::Asc), expected);
}

#[test]
fn a_bounded_scan_takes_its_range_and_limit_in_either_order() {
    let io = Arc::new(MemoryIo::new());
    let (engine, model) = driven(&io);
    let (lower, upper) = (key(100), key(300));
    let inside: Vec<_> = model
        .range::<Vec<u8>, _>((
            Bound::Excluded(lower.clone()),
            Bound::Included(upper.clone()),
        ))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let bounds = (
        Bound::Excluded(lower.as_slice()),
        Bound::Included(upper.as_slice()),
    );
    assert_eq!(
        engine
            .scan(bounds.0, bounds.1, Order::Asc, 17)
            .expect("asc"),
        inside[..17].to_vec()
    );
    let tail: Vec<_> = inside.iter().rev().take(17).cloned().collect();
    assert_eq!(
        engine
            .scan(bounds.0, bounds.1, Order::Desc, 17)
            .expect("desc"),
        tail
    );
}

/// A directory the test owns, removed when it drops.
struct Dir(std::path::PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_store_in_a_directory_reopens_to_what_it_committed_and_folded() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = Dir(std::env::temp_dir().join(format!("lsm-fs-{stamp}")));
    let open = || Engine::open(Arc::new(FsIo::open(&dir.0).expect("dir")), "store").expect("open");
    let engine = open();
    let mut model = BTreeMap::new();
    for round in 0..4u32 {
        let mut batch = Batch::new();
        for index in 0..200u32 {
            batch.write(key(index), value(index, round));
            model.insert(key(index), value(index, round));
        }
        batch.delete_range(key(50 + round), key(60 + round));
        model.retain(|held, _| *held < key(50 + round) || *held >= key(60 + round));
        engine.commit(batch, round % 2 == 0).expect("commit");
        if round == 1 {
            engine.checkpoint().expect("checkpoint");
        }
    }
    engine.flush().expect("flush");
    drop(engine);
    let expected: Vec<_> = model.into_iter().collect();
    assert_eq!(all(&open(), Order::Asc), expected);
}
