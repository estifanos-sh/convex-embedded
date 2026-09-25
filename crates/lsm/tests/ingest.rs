//! Sorted data goes straight into a segment: it is written once, not once to the log and again
//! at every fold and merge, and a power cut anywhere in it leaves the store before or after it.

use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::Arc;

use lsm::{Batch, Cut, Engine, MemoryIo, Order};

fn key(index: u32) -> Vec<u8> {
    format!("k{index:08}").into_bytes()
}

fn content(engine: &Engine) -> BTreeMap<Vec<u8>, Vec<u8>> {
    engine
        .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)
        .expect("scan")
        .into_iter()
        .collect()
}

#[test]
fn an_ingest_writes_each_byte_about_once_at_any_size() {
    for rows in [20_000u32, 200_000] {
        let io = Arc::new(MemoryIo::new());
        let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
        let mut existing = Batch::new();
        existing.write(b"existing".to_vec(), b"row".to_vec());
        engine.commit(existing, true).expect("commit");
        let before = io.written();
        let ingested = rows as usize * (9 + 100);
        engine
            .ingest((0..rows).map(|index| (key(index), vec![b'v'; 100])))
            .expect("ingest");
        let written = io.written() - before;
        let tenths = written * 10 / ingested;
        let amplification = format!("{}.{}", tenths / 10, tenths % 10);
        eprintln!("INGEST {rows} rows: {written} bytes written for {ingested} ingested ({amplification}x)");
        assert!(
            tenths <= 25,
            "{rows} rows: an ingest wrote {amplification}x the bytes it ingested"
        );
        assert_eq!(content(&engine).len(), rows as usize + 1);
    }
}

#[test]
fn an_ingest_overrides_what_it_names_and_later_commits_override_it() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    let mut before = Batch::new();
    before.write(key(1), b"old".to_vec());
    before.write(key(9), b"kept".to_vec());
    engine.commit(before, false).expect("commit");
    engine
        .ingest((0..5).map(|index| (key(index), b"ingested".to_vec())))
        .expect("ingest");
    let mut after = Batch::new();
    after.write(key(2), b"newer".to_vec());
    engine.commit(after, false).expect("commit");
    for engine in [
        engine,
        Engine::open(Arc::clone(&io) as _, "store").expect("reopen"),
    ] {
        assert_eq!(
            engine.read(&key(1)).expect("read"),
            Some(b"ingested".to_vec())
        );
        assert_eq!(engine.read(&key(2)).expect("read"), Some(b"newer".to_vec()));
        assert_eq!(engine.read(&key(9)).expect("read"), Some(b"kept".to_vec()));
        engine.flush().expect("flush");
    }
}

#[test]
fn an_ingest_refuses_keys_out_of_order_and_lands_nothing() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    assert!(engine
        .ingest([(key(2), vec![1]), (key(1), vec![1])].into_iter())
        .is_err());
    assert!(content(&engine).is_empty());
    drop(engine);
    assert!(content(&Engine::open(Arc::clone(&io) as _, "store").expect("reopen")).is_empty());
}

#[test]
fn every_cut_inside_an_ingest_reopens_to_the_store_before_or_after_it() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    let mut batch = Batch::new();
    for index in 0..50 {
        batch.write(key(index), b"before".to_vec());
    }
    engine.commit(batch, true).expect("commit");
    let old = content(&engine);
    let start = io.operations();
    engine
        .ingest((25..2_000).map(|index| (key(index), vec![b'i'; 64])))
        .expect("ingest");
    let new = content(&engine);
    let end = io.operations();
    for at in start..=end {
        for cut in Cut::families(4) {
            let image = Arc::new(io.image(at, |_, _| cut));
            let reopened = Engine::open(image as _, "store")
                .unwrap_or_else(|error| panic!("reopen after {at} operations: {error}"));
            let found = content(&reopened);
            assert!(
                found == old || found == new,
                "after {at} operations the store is neither before nor after the ingest"
            );
        }
    }
}

#[test]
fn an_ingest_survives_a_reopen_and_later_folds() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    let mut before = Batch::new();
    before.write(key(0), b"old".to_vec());
    engine.commit(before, true).expect("commit");
    engine.checkpoint().expect("checkpoint");
    engine
        .ingest((0..100).map(|index| (key(index), b"ingested".to_vec())))
        .expect("ingest");
    drop(engine);
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("reopen");
    assert_eq!(
        engine.read(&key(0)).expect("read"),
        Some(b"ingested".to_vec())
    );
    let mut after = Batch::new();
    after.write(key(200), b"later".to_vec());
    engine.commit(after, true).expect("commit");
    engine.checkpoint().expect("checkpoint");
    drop(engine);
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("reopen");
    assert_eq!(content(&engine).len(), 101);
    assert_eq!(
        engine.read(&key(0)).expect("read"),
        Some(b"ingested".to_vec())
    );
}
