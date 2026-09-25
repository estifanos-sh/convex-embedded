//! A scan reads runs of blocks in one call each, and leaves the cache to the reads that repeat.

use std::ops::Bound;
use std::sync::Arc;

use lsm::{Batch, Engine, MemoryIo, Order};

fn key(index: u32) -> Vec<u8> {
    format!("k{:08x}", index.wrapping_mul(2_654_435_761)).into_bytes()
}

/// A store of `rows` keys with `size`-byte values in a few segments, reopened cold.
fn store(rows: u32, size: usize) -> (Arc<MemoryIo>, Engine) {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    for chunk in (0..rows).collect::<Vec<_>>().chunks(4_096) {
        let mut batch = Batch::new();
        for &index in chunk {
            batch.write(key(index), vec![b'v'; size]);
        }
        engine.commit(batch, false).expect("commit");
    }
    engine.checkpoint().expect("checkpoint");
    drop(engine);
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("reopen");
    (io, engine)
}

fn scan(engine: &Engine) -> usize {
    engine
        .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)
        .expect("scan")
        .len()
}

#[test]
fn a_full_scan_reads_runs_of_blocks_per_call_at_any_size() {
    for rows in [8_000, 80_000] {
        let (io, engine) = store(rows, 48);
        let blocks = rows as usize * 64 / 4_096;
        let before = io.reads();
        assert_eq!(scan(&engine), rows as usize);
        let reads = io.reads() - before;
        eprintln!("SCAN {rows} rows: {reads} reads for about {blocks} blocks");
        assert!(
            reads * 8 <= blocks,
            "{rows} rows: a full scan read {reads} times for about {blocks} blocks"
        );
    }
}

#[test]
fn a_scan_larger_than_the_cache_leaves_the_point_working_set_cached() {
    let rows = 48_000;
    let (io, engine) = store(rows, 1_024);
    let working: Vec<Vec<u8>> = (0..200).map(|lookup| key(lookup * (rows / 200))).collect();
    for key in &working {
        engine.read(key).expect("warm");
    }
    let before = io.reads();
    for key in &working {
        engine.read(key).expect("warm again");
    }
    assert_eq!(io.reads(), before, "the working set was not cached");
    assert_eq!(scan(&engine), rows as usize);
    let before = io.reads();
    for key in &working {
        engine.read(key).expect("after the scan");
    }
    let reads = io.reads() - before;
    eprintln!("SCAN working set after a scan: {reads} reads for 200 point reads");
    assert!(
        reads <= 20,
        "a scan evicted the working set: {reads} reads for 200 point reads"
    );
}

#[test]
fn reads_and_scans_of_small_recent_values_read_no_file() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    let mut batch = Batch::new();
    for index in 0..2_000 {
        batch.write(key(index), vec![b'v'; 300]);
    }
    batch.write(b"large".to_vec(), vec![b'l'; 4_096]);
    engine.commit(batch, false).expect("commit");
    let before = io.reads();
    for index in 0..2_000 {
        engine.read(&key(index)).expect("read");
    }
    assert_eq!(scan(&engine), 2_001);
    let reads = io.reads() - before;
    eprintln!("SCAN small recent values: {reads} file reads for 2,000 reads and a scan");
    assert!(
        reads <= 2,
        "reads of small values the memtable holds read {reads} times"
    );
    assert_eq!(
        engine
            .read(b"large")
            .expect("read")
            .map(|value| value.len()),
        Some(4_096)
    );
}
