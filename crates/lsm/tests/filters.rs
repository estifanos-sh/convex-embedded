//! Point reads cost the blocks that hold their key: a segment that cannot hold a key is skipped
//! without reading a block, whatever the store's size.

use std::sync::Arc;

use lsm::{Batch, Engine, MemoryIo};

/// Lookups spread evenly over the keys, so each reads blocks no earlier lookup cached.
const LOOKUPS: u32 = 200;

/// Key `index` of the store, named out of order so every segment spans the whole key range, as a
/// store's segments each span every keyspace.
fn key(index: u32) -> Vec<u8> {
    format!("present-{:08x}", index.wrapping_mul(2_654_435_761)).into_bytes()
}

/// A store of `rows` keys over several segments of shrinking size, reopened so no block is
/// cached. Lookups name the keys in index order, so neighbouring lookups share no block.
fn store(rows: u32) -> (Arc<MemoryIo>, Engine) {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    let mut next = 0;
    for share in [8, 4, 2, 1, 1] {
        let count = rows * share / 16;
        let mut batch = Batch::new();
        for index in next..next + count {
            batch.write(key(index), vec![b'v'; 48]);
        }
        engine.commit(batch, false).expect("commit");
        engine.maintenance().drain().expect("segment");
        next += count;
    }
    drop(engine);
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("reopen");
    (io, engine)
}

/// File reads per lookup, over `lookups` lookups of the keys `pick` names.
fn reads_per_lookup(rows: u32, lookups: u32, pick: impl Fn(u32) -> Vec<u8>) -> f64 {
    let (io, engine) = store(rows);
    let before = io.reads();
    for lookup in 0..lookups {
        engine.read(&pick(lookup)).expect("read");
    }
    f64::from(u32::try_from(io.reads() - before).unwrap_or(u32::MAX)) / f64::from(lookups)
}

#[test]
fn a_point_read_of_an_absent_key_reads_almost_no_block_at_any_size() {
    for rows in [16_000, 160_000] {
        let reads = reads_per_lookup(rows, LOOKUPS, |lookup| {
            let mut absent = key(lookup * (rows / LOOKUPS));
            absent.push(b'~');
            absent
        });
        eprintln!("FILTER absent {rows} rows: {reads:.3} blocks per lookup");
        assert!(
            reads <= 0.1,
            "{rows} rows: an absent key read {reads:.2} blocks per lookup"
        );
    }
}

#[test]
fn a_point_read_of_a_present_key_reads_about_one_block_at_any_size() {
    for rows in [16_000, 160_000] {
        let reads = reads_per_lookup(rows, LOOKUPS, |lookup| key(lookup * (rows / LOOKUPS)));
        eprintln!("FILTER present {rows} rows: {reads:.3} blocks per lookup");
        assert!(
            reads <= 1.1,
            "{rows} rows: a present key read {reads:.2} blocks per lookup"
        );
    }
}
