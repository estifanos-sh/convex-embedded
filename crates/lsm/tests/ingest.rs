//! Sorted data goes straight into a segment: it is written once, not once to the log and again
//! at every fold and merge, and keys out of order land nothing. What an ingest leaves readable,
//! and that a power cut anywhere in it leaves the store before or after it, are the laws of
//! `engine.rs` and `power.rs`.

use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::Arc;

use lsm::{Batch, Engine, MemoryIo, Order};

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
