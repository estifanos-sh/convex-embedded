//! A scan reads runs of blocks in one call each, and leaves the cache to the reads that repeat.

use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::Arc;

use hegel::{generators as gs, tuples, Hegel, TestCase};
use lsm::{Batch, Engine, MemoryIo, Options, Order};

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
    engine.maintenance().drain().expect("drain");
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

/// Keys in store order, so a run of them is neighbours.
fn ordered(index: u32) -> Vec<u8> {
    format!("o{index:08x}").into_bytes()
}

/// A batch of `rows` neighbouring keys from a cold store of `total`: its file reads and seeks.
fn batched(total: u32, first: u32, rows: u32) -> (usize, usize) {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    let mut batch = Batch::new();
    for index in 0..total {
        batch.write(ordered(index), vec![b'v'; 200]);
    }
    engine.commit(batch, false).expect("commit");
    engine.maintenance().drain().expect("drain");
    drop(engine);
    let engine = Arc::new(Engine::open(Arc::clone(&io) as _, "store").expect("reopen"));
    let keys: Vec<Vec<u8>> = (first..first + rows).map(ordered).collect();
    let borrowed: Vec<&[u8]> = keys.iter().map(Vec::as_slice).collect();
    let before = io.reads();
    let mut found = 0;
    let seeks = engine
        .transaction()
        .read_many(&borrowed, &mut |_, _| found += 1)
        .expect("read many");
    assert_eq!(found, rows as usize);
    (io.reads() - before, seeks)
}

/// Law: a batched read of neighbouring keys costs the blocks it spans, not a lookup per key, at
/// any store size: one seek per block and one file read for the run of them.
#[test]
fn a_batched_read_of_neighbours_seeks_once_per_block_at_any_size() {
    let rows = 100;
    let blocks = (rows as usize * 212).div_ceil(4_096) + 1;
    for total in [2_000, 20_000] {
        let (reads, seeks) = batched(total, total / 2, rows);
        eprintln!("BATCH {total} keys: {reads} reads, {seeks} seeks for about {blocks} blocks");
        assert!(
            seeks <= blocks,
            "{total} keys: {seeks} seeks for about {blocks} blocks"
        );
        assert!(
            reads <= 1,
            "{total} keys: {reads} file reads for one run of blocks"
        );
    }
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

#[test]
fn a_short_scan_reads_about_the_blocks_it_returns_at_any_size() {
    let mut per = Vec::new();
    for rows in [8_000u32, 80_000] {
        let (io, engine) = store(rows, 48);
        let segments = engine
            .files()
            .expect("files")
            .iter()
            .filter(|name| name.contains("segment"))
            .count();
        let middle = key(rows / 2);
        let before = io.read();
        let found = engine
            .scan(Bound::Included(&middle), Bound::Unbounded, Order::Asc, 10)
            .expect("scan");
        assert_eq!(found.len(), 10);
        let later = key(rows / 3);
        let descending = engine
            .scan(Bound::Unbounded, Bound::Included(&later), Order::Desc, 10)
            .expect("scan");
        assert_eq!(descending.len(), 10);
        let read = (io.read() - before) / 2;
        eprintln!("SCAN 10 rows of {rows}: {read} bytes read a scan over {segments} segments");
        assert!(
            read <= segments.max(1) * 2 * 4_096 + 4_096,
            "{rows} rows: a 10-row scan read {read} bytes over {segments} segments"
        );
        per.push(read);
    }
    assert!(
        per[1] <= per[0] * 2 + 8_192,
        "a 10-row scan grew with the store: {per:?}"
    );
}

#[test]
fn a_full_descending_scan_reads_runs_of_blocks_per_call_at_any_size() {
    for rows in [8_000, 80_000] {
        let (io, engine) = store(rows, 48);
        let blocks = rows as usize * 64 / 4_096;
        let before = io.reads();
        let found = engine
            .scan(Bound::Unbounded, Bound::Unbounded, Order::Desc, usize::MAX)
            .expect("scan");
        assert_eq!(found.len(), rows as usize);
        assert!(found.windows(2).all(|pair| pair[0].0 > pair[1].0));
        let reads = io.reads() - before;
        eprintln!("SCAN {rows} rows descending: {reads} reads for about {blocks} blocks");
        assert!(
            reads * 8 <= blocks,
            "{rows} rows: a descending scan read {reads} times for about {blocks} blocks"
        );
    }
}

#[test]
fn the_cache_holds_at_most_its_budget_of_decoded_blocks() {
    let io = Arc::new(MemoryIo::new());
    let budget = 256 * 1_024;
    let engine = Engine::open_with(
        Arc::clone(&io) as _,
        "store",
        Options {
            cache: budget,
            ..Options::default()
        },
    )
    .expect("open");
    let mut batch = Batch::new();
    for index in 0..40_000 {
        batch.write(key(index), vec![b'v'; 48]);
    }
    engine.commit(batch, false).expect("commit");
    engine.maintenance().drain().expect("drain");
    for index in (0..40_000).step_by(97) {
        engine.read(&key(index)).expect("read");
    }
    let cached = engine.memory().expect("memory").cache;
    eprintln!("SCAN cache after 413 point reads: {cached} bytes of {budget}");
    assert!(cached > budget / 2, "the cache holds only {cached} bytes");
    assert!(
        cached <= budget,
        "the cache holds {cached} bytes past {budget}"
    );
}

/// Keys `r<round>/<index>` for one round's family, so each checkpoint's segment holds a disjoint
/// run of the key space and a gap after it that no segment holds.
fn family(round: u32, index: u32) -> Vec<u8> {
    format!("r{round:04}/{index:06}").into_bytes()
}

/// Blocks decoded by one scan of `[lower, upper)` on an engine that caches none.
fn decoded(engine: &Engine, lower: &[u8], upper: &[u8]) -> (usize, usize) {
    let before = engine.decoded();
    let found = engine
        .scan(
            Bound::Included(lower),
            Bound::Excluded(upper),
            Order::Asc,
            usize::MAX,
        )
        .expect("scan")
        .len();
    (engine.decoded() - before, found)
}

/// Law: a range scan decodes only the blocks whose keys span meets its range, however many
/// segments the store keeps: a family's scan decodes the blocks its rows span, and a scan of the
/// gap after it at most the one block that straddles it, at ten times the rounds as at one.
#[test]
fn a_range_scan_decodes_only_the_blocks_holding_its_keys_at_any_segment_count() {
    const ROWS: u32 = 200;
    // A family's entries (about 60 bytes each) span four blocks, and a fifth when it straddles.
    let spanned = (ROWS as usize * 60).div_ceil(4_096) + 1;
    for rounds in [4u32, 40] {
        let io = Arc::new(MemoryIo::new());
        let options = Options {
            cache: 0,
            ..Options::default()
        };
        let engine = Engine::open_with(Arc::clone(&io) as _, "store", options).expect("open");
        for round in 0..rounds {
            let mut batch = Batch::new();
            for index in 0..ROWS {
                batch.write(family(round, index), vec![b'v'; 48]);
            }
            engine.commit(batch, false).expect("commit");
            engine.maintenance().drain().expect("drain");
        }
        drop(engine);
        let engine = Engine::open_with(Arc::clone(&io) as _, "store", options).expect("reopen");
        let segments = engine
            .files()
            .expect("files")
            .iter()
            .filter(|name| name.contains("segment"))
            .count();
        let (mut family_blocks, mut gap_blocks) = (0, 0);
        for round in 0..rounds {
            let (blocks, found) = decoded(&engine, &family(round, 0), &family(round, ROWS));
            assert_eq!(found, ROWS as usize);
            assert!(
                blocks <= spanned,
                "{rounds} rounds over {segments} segments: a family scan decoded {blocks} blocks"
            );
            family_blocks += blocks;
            let gap = format!("r{round:04}/x").into_bytes();
            let (blocks, found) = decoded(&engine, &gap, format!("r{round:04}/y").as_bytes());
            assert_eq!(found, 0);
            assert!(
                blocks <= 1,
                "{rounds} rounds over {segments} segments: an empty gap's scan decoded {blocks} \
                 blocks, more than the one that can straddle it"
            );
            gap_blocks += blocks;
        }
        eprintln!(
            "RANGE {rounds} rounds over {segments} segments: {family_blocks} blocks for the \
             families, {gap_blocks} for the gaps"
        );
    }
}

/// A drawn scan: its lower and upper bounds, and whether it descends.
type Query = (Bound<Vec<u8>>, Bound<Vec<u8>>, bool);

fn drawn_bound(tc: &TestCase) -> Bound<Vec<u8>> {
    let at = tc.draw(gs::integers::<u16>().max_value(900));
    match tc.draw(gs::integers::<u8>().max_value(2)) {
        0 => Bound::Unbounded,
        1 => Bound::Included(spread(at)),
        _ => Bound::Excluded(spread(at)),
    }
}

/// Every other key of the drawn space is written, so a drawn bound falls in a gap as often as on
/// a key.
fn spread(at: u16) -> Vec<u8> {
    format!("k{at:05}").into_bytes()
}

/// Whether the bounds admit no key; the engine, like a `BTreeMap`, is not asked such a range.
fn inverted(lower: &Bound<Vec<u8>>, upper: &Bound<Vec<u8>>) -> bool {
    match (lower, upper) {
        (Bound::Included(low), Bound::Included(high)) => low > high,
        (
            Bound::Included(low) | Bound::Excluded(low),
            Bound::Included(high) | Bound::Excluded(high),
        ) => low >= high,
        _ => false,
    }
}

fn modelled(
    model: &BTreeMap<Vec<u8>, Vec<u8>>,
    lower: &Bound<Vec<u8>>,
    upper: &Bound<Vec<u8>>,
    order: Order,
) -> Vec<(Vec<u8>, Vec<u8>)> {
    let range = model
        .range::<Vec<u8>, _>((lower.as_ref(), upper.as_ref()))
        .map(|(key, value)| (key.clone(), value.clone()));
    match order {
        Order::Asc => range.collect(),
        Order::Desc => range.rev().collect(),
    }
}

fn as_slice(bound: &Bound<Vec<u8>>) -> Bound<&[u8]> {
    bound.as_ref().map(Vec::as_slice)
}

/// Law: skipping blocks and segments by their first and last keys leaves every scan and point
/// read what the model holds, over drawn writes, deletions and range deletions across several
/// segments and a reopen, in either order and under every kind of bound.
#[test]
fn a_bounded_scan_over_drawn_segments_returns_what_the_model_holds() {
    Hegel::new(|tc: TestCase| {
        let io = Arc::new(MemoryIo::new());
        let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
        let mut model: BTreeMap<Vec<u8>, Vec<u8>> = BTreeMap::new();
        let rounds = tc.draw(gs::integers::<u8>().min_value(1).max_value(5));
        for _ in 0..rounds {
            let ops = tc.draw(
                gs::vecs(tuples!(
                    gs::integers::<u16>().max_value(450),
                    gs::integers::<u8>().max_value(9),
                ))
                .max_size(400),
            );
            let mut batch = Batch::new();
            for (at, op) in ops {
                let key = spread(at * 2);
                match op {
                    0 => {
                        batch.delete(key.clone());
                        model.remove(&key);
                    }
                    1 => {
                        let upper = spread(at * 2 + 9);
                        batch.delete_range(key.clone(), upper.clone());
                        let covered: Vec<Vec<u8>> = model
                            .range(key..upper)
                            .map(|(key, _)| key.clone())
                            .collect();
                        for key in covered {
                            model.remove(&key);
                        }
                    }
                    _ => {
                        let value = vec![op; 40];
                        batch.write(key.clone(), value.clone());
                        model.insert(key, value);
                    }
                }
            }
            engine.commit(batch, false).expect("commit");
            engine.maintenance().drain().expect("drain");
        }
        let queries: Vec<Query> = (0..8)
            .map(|_| (drawn_bound(&tc), drawn_bound(&tc), tc.draw(gs::booleans())))
            .collect();
        let engine = if tc.draw(gs::booleans()) {
            drop(engine);
            Engine::open(Arc::clone(&io) as _, "store").expect("reopen")
        } else {
            engine
        };
        for (lower, upper, descending) in queries
            .iter()
            .filter(|(lower, upper, _)| !inverted(lower, upper))
        {
            let order = if *descending { Order::Desc } else { Order::Asc };
            let scanned = engine
                .scan(as_slice(lower), as_slice(upper), order, usize::MAX)
                .expect("scan");
            assert_eq!(scanned, modelled(&model, lower, upper, order));
            for bound in [lower, upper] {
                if let Bound::Included(key) | Bound::Excluded(key) = bound {
                    assert_eq!(engine.read(key).expect("read"), model.get(key).cloned());
                }
            }
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(200)
            .derandomize(true)
            .database(None),
    )
    .run();
}
