//! The engine's bounds: the log folds once its backlog passes 8 MiB and not before, decoded blocks
//! stay cached within 32 MiB, segments of one size merge so their count grows with the log of the
//! store, a deletion
//! or a range deletion survives every merge that does not reach the oldest segment, `close` fences, and a failed sync
//! inside a fold ends the engine.

use std::ops::Bound;
use std::sync::Arc;

use lsm::{Batch, Cut, Engine, Error, Io, MemoryIo, Order};

const MIB: usize = 1024 * 1024;

fn write(engine: &Engine, from: u32, count: u32, size: usize) {
    for index in from..from + count {
        let mut batch = Batch::new();
        batch.write(format!("k{index:08}").into_bytes(), vec![b'v'; size]);
        engine.commit(batch, false).expect("commit");
    }
}

fn segment_bytes(io: &MemoryIo) -> u64 {
    io.names()
        .iter()
        .filter(|name| name.contains(".segment."))
        .map(|name| io.open(name).and_then(|file| file.size()).expect("size"))
        .sum()
}

fn segments(io: &MemoryIo) -> usize {
    io.names()
        .iter()
        .filter(|name| name.contains(".segment."))
        .count()
}

#[test]
fn the_log_folds_once_its_backlog_passes_eight_mebibytes_and_not_before() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    write(&engine, 0, 7, MIB);
    assert!(engine.backlog().expect("backlog") > (7 * MIB) as u64);
    assert_eq!(segments(&io), 0, "the log folded below its backlog bound");
    write(&engine, 7, 1, MIB);
    assert_eq!(engine.backlog().expect("backlog"), 0);
    assert_eq!(
        segments(&io),
        1,
        "the log did not fold past its backlog bound"
    );
}

#[test]
fn a_log_of_exactly_eight_mebibytes_does_not_fold() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    // Each frame is its 16-byte header, a 1-byte kind, the key's 1-byte length varint, the 9-byte
    // key, the value's 3-byte length varint and the value, so eight of them end the log at exactly
    // 8 MiB.
    write(&engine, 0, 8, MIB - 30);
    assert_eq!(engine.backlog().expect("backlog"), (8 * MIB) as u64);
    assert_eq!(segments(&io), 0, "a log at its backlog bound folded");
}

#[test]
fn equal_checkpoints_rewrite_each_byte_about_log2_times() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    let before = io.written();
    let mut logged = 0;
    for round in 0..16 {
        write(&engine, round * 100, 100, 256);
        logged += engine.backlog().expect("backlog");
        engine.checkpoint().expect("checkpoint");
    }
    let rewritten = u64::try_from(io.written() - before).expect("bytes") - logged;
    assert!(
        rewritten <= logged * 6,
        "16 equal checkpoints wrote {rewritten} segment bytes for {logged} logged"
    );
}

#[test]
fn a_fold_whose_sync_fails_ends_the_engine() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    write(&engine, 0, 7, MIB);
    io.fail_syncs_after(0);
    let mut batch = Batch::new();
    batch.write(b"over".to_vec(), vec![0; 2 * MIB]);
    assert_eq!(
        engine.commit(batch, false),
        Ok(()),
        "a commit whose frame landed reported its fold's failure"
    );
    assert_eq!(engine.read(b"over"), Err(Error::Ended));
    let other = Arc::new(MemoryIo::new());
    let checkpointing = Engine::open(Arc::clone(&other) as _, "store").expect("open");
    write(&checkpointing, 0, 1, 1024);
    other.fail_syncs_after(0);
    assert_eq!(checkpointing.checkpoint(), Err(Error::Indeterminate));
    assert_eq!(checkpointing.checkpoint(), Err(Error::Ended));
}

#[test]
fn a_repeated_scan_within_the_cache_reads_no_file() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    write(&engine, 0, 4_096, 4 * 1024);
    engine.checkpoint().expect("checkpoint");
    let scan = || {
        engine
            .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)
            .expect("scan")
            .len()
    };
    assert_eq!(scan(), 4_096);
    let before = io.reads();
    assert_eq!(scan(), 4_096);
    assert_eq!(
        io.reads(),
        before,
        "a 16 MiB working set fell out of the block cache"
    );
}

#[test]
fn checkpoints_of_one_size_merge_so_segments_stay_few() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    for round in 0..16 {
        write(&engine, round * 100, 100, 256);
        engine.checkpoint().expect("checkpoint");
        assert!(
            segments(&io) <= 5,
            "{} segments after {} checkpoints",
            segments(&io),
            round + 1
        );
    }
    assert!(
        segments(&io) <= 3,
        "16 equal checkpoints left {} segments, past log3(16) + 1",
        segments(&io)
    );
}

/// Checkpoints that each hold a little less than the one before: a policy that merges only a
/// run reaching the next older segment's bytes never merges them, and a pool of files fills.
#[test]
fn checkpoints_that_shrink_a_little_each_time_merge_so_segments_stay_few() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    let mut next = 0;
    for round in 0..64u32 {
        let rows = 200 - round;
        write(&engine, next, rows, 256);
        next += rows;
        engine.checkpoint().expect("checkpoint");
        let bound = 3 + (round + 1).ilog2() as usize;
        assert!(
            segments(&io) <= bound,
            "{} segments after {} shrinking checkpoints (bound {bound})",
            segments(&io),
            round + 1
        );
    }
}

#[test]
fn a_deletion_survives_a_merge_that_does_not_reach_the_oldest_segment() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    write(&engine, 0, 2_000, 1024);
    engine.checkpoint().expect("oldest segment");
    let mut deletion = Batch::new();
    deletion.delete(b"k00000007".to_vec());
    engine.commit(deletion, false).expect("delete");
    engine.checkpoint().expect("small segment");
    for round in 0..3 {
        let mut batch = Batch::new();
        batch.write(format!("small{round}").into_bytes(), vec![1]);
        engine.commit(batch, false).expect("commit");
        engine.checkpoint().expect("small segment");
    }
    assert!(
        (2..5).contains(&segments(&io)),
        "the deletion's segment did not merge apart from the oldest: {} segments",
        segments(&io)
    );
    assert_eq!(engine.read(b"k00000007").expect("read"), None);
    engine.close().expect("close");
    let reopened = Engine::open(Arc::clone(&io) as _, "store").expect("reopen");
    assert_eq!(reopened.read(b"k00000007").expect("read"), None);
}

#[test]
fn a_range_deletion_survives_a_merge_that_does_not_reach_the_oldest_segment() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    write(&engine, 0, 2_000, 1024);
    engine.checkpoint().expect("oldest segment");
    let mut deletion = Batch::new();
    deletion.delete_range(b"k00000100".to_vec(), b"k00000200".to_vec());
    deletion.write(b"k00000150".to_vec(), b"after".to_vec());
    engine.commit(deletion, false).expect("delete range");
    engine.checkpoint().expect("small segment");
    for round in 0..3 {
        let mut batch = Batch::new();
        batch.write(format!("small{round}").into_bytes(), vec![1]);
        engine.commit(batch, false).expect("commit");
        engine.checkpoint().expect("small segment");
    }
    assert!(
        (2..5).contains(&segments(&io)),
        "the range's segment did not merge apart from the oldest: {} segments",
        segments(&io)
    );
    let inside = |engine: &Engine| {
        engine
            .scan(
                Bound::Included(b"k00000090".as_slice()),
                Bound::Excluded(b"k00000210".as_slice()),
                Order::Asc,
                usize::MAX,
            )
            .expect("scan")
            .into_iter()
            .map(|(key, _)| String::from_utf8(key).expect("key"))
            .collect::<Vec<_>>()
    };
    let expected: Vec<String> = (90..100)
        .chain([150])
        .chain(200..210)
        .map(|index| format!("k{index:08}"))
        .collect();
    assert_eq!(inside(&engine), expected);
    assert_eq!(engine.read(b"k00000100").expect("read"), None);
    engine.close().expect("close");
    let reopened = Engine::open(Arc::clone(&io) as _, "store").expect("reopen");
    assert_eq!(inside(&reopened), expected);
    assert_eq!(reopened.read(b"k00000199").expect("read"), None);
    assert_eq!(
        reopened.read(b"k00000150").expect("read"),
        Some(b"after".to_vec())
    );
}

#[test]
fn a_merge_reaching_the_oldest_segment_drops_a_range_and_what_it_covered() {
    let later = |engine: &Engine| {
        for index in 0..150u32 {
            let mut batch = Batch::new();
            batch.write(format!("m{index:08}").into_bytes(), vec![b'v'; 64]);
            engine.commit(batch, false).expect("commit");
        }
    };
    let fresh = Arc::new(MemoryIo::new());
    let alone = Engine::open(Arc::clone(&fresh) as _, "store").expect("open");
    later(&alone);
    alone.checkpoint().expect("checkpoint");

    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    write(&engine, 0, 100, 64);
    engine.checkpoint().expect("oldest segment");
    let mut deletion = Batch::new();
    deletion.delete_range(b"k".to_vec(), b"l".to_vec());
    engine.commit(deletion, false).expect("delete range");
    later(&engine);
    engine
        .checkpoint()
        .expect("a segment outweighing the oldest, merged into it");
    assert_eq!(segments(&io), 1);
    assert_eq!(segment_bytes(&io), segment_bytes(&fresh));
    assert_eq!(
        engine
            .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)
            .expect("scan")
            .len(),
        150
    );
}

#[test]
fn close_fences_every_commit() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    write(&engine, 0, 3, 16);
    engine.close().expect("close");
    let image = Arc::new(io.image(io.operations(), |_, _| Cut::None));
    let reopened = Engine::open(image as _, "store").expect("reopen");
    assert_eq!(
        reopened
            .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)
            .expect("scan")
            .len(),
        3
    );
}

#[test]
fn a_checkpoint_with_nothing_committed_writes_nothing() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    let before = io.written();
    engine.checkpoint().expect("checkpoint");
    assert_eq!(io.written(), before, "an empty checkpoint wrote");
    assert_eq!(segments(&io), 0);
}

#[test]
fn a_checkpoint_folds_a_log_holding_only_a_range_deletion() {
    let io = Arc::new(MemoryIo::new());
    let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
    write(&engine, 0, 10, 16);
    engine.checkpoint().expect("oldest");
    let mut range = Batch::new();
    range.delete_range(b"k".to_vec(), b"l".to_vec());
    engine.commit(range, false).expect("range");
    engine.checkpoint().expect("fold the range");
    assert_eq!(engine.backlog().expect("backlog"), 0);
    let reopened = Engine::open(Arc::clone(&io) as _, "store").expect("reopen");
    assert!(reopened
        .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)
        .expect("scan")
        .is_empty());
}
