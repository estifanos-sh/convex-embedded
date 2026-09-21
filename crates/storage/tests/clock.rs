//! clock — migrated from the former inline `src/tests.rs`, reaching private internals only
//! through `storage::testkit`. Run with `--features testkit`.
#![cfg(feature = "testkit")]
#![allow(
    clippy::too_many_lines,
    clippy::unreadable_literal,
    clippy::similar_names
)]

use storage::clock::Clock;

#[test]
fn clock_is_strictly_increasing_within_a_wall_instant() {
    let mut c = Clock::new();
    let a = c.now(1000.0);
    let b = c.now(1000.0);
    let d = c.now(1000.0);
    assert!((a - 1000.0).abs() < f64::EPSILON);
    assert!(a < b && b < d);
}

#[test]
fn clock_never_goes_backward_on_a_stepped_back_wall() {
    let mut c = Clock::new();
    let a = c.now(5000.0);
    let b = c.now(4000.0);
    assert!(b > a);
}

#[test]
fn clock_observe_floors_to_the_high_water_mark() {
    let mut c = Clock::new();
    c.observe(9000.0);
    assert!(c.now(1000.0) >= 9000.0);
}

#[test]
fn clock_advances_after_large_observed_value() {
    let mut c = Clock::new();
    c.observe(4.0e15);
    let next = c.now(1000.0);
    assert!(next > 4.0e15);
}

// The durable creation-time watermark. `EmbeddedStore` persists its high-water mark instead of
// recovering it with `MAX(creation_time_ms)` per doc table, because no doc index leads with that
// column (see `tests/explain.rs`) so the aggregate walked the whole `identity_key` partition on
// every open. These pin the properties that make the persisted value safe to trust.

use storage::testkit::{commit, doc_writes, issue, schema, tmp_path};
use storage::{CommitOptions, DocWrite, EmbeddedStore, WriteBatch};

fn opened(path: &std::path::Path) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
}

#[test]
fn watermark_matches_the_scan_it_replaced() {
    let path = tmp_path("watermark-oracle.db");
    let store = opened(&path);
    let write = issue(&store, "i1", "hello", "open");
    let creation_time = write.creation_time;
    commit(&store, doc_writes(vec![write]));

    assert_eq!(
        store.probe().creation_floor().read().unwrap(),
        Some(creation_time)
    );
    assert!(
        (store.probe().creation_floor().scan().unwrap() - creation_time).abs() < f64::EPSILON,
        "the persisted watermark must be the exact tick the scan would have returned"
    );
}

#[test]
fn watermark_survives_deleting_every_row() {
    let path = tmp_path("watermark-delete.db");
    let high = {
        let store = opened(&path);
        let write = issue(&store, "i1", "hello", "open");
        let high = write.creation_time;
        commit(&store, doc_writes(vec![write]));
        store.identity().clear().unwrap();
        assert!(
            store.probe().creation_floor().scan().unwrap() < high,
            "the scan this replaced loses the high-water mark once the rows are gone"
        );
        high
    };

    let store = opened(&path);
    assert!(
        store.clock().read().unwrap() > high,
        "a reopened empty store must not re-mint a creation time its deleted rows already held"
    );
}

#[test]
fn watermark_recovers_a_store_written_before_it_existed() {
    let path = tmp_path("watermark-recover.db");
    let high = {
        let store = opened(&path);
        let write = DocWrite {
            creation_time: 9.0e14,
            ..issue(&store, "i1", "hello", "open")
        };
        let high = write.creation_time;
        commit(&store, doc_writes(vec![write]));
        store.probe().creation_floor().delete().unwrap();
        high
    };

    let store = opened(&path);
    assert!(
        store.clock().read().unwrap() > high,
        "a store with no watermark must recover the high-water mark by scanning once"
    );
    assert_eq!(
        store.probe().creation_floor().read().unwrap(),
        Some(high),
        "the recovery scan must persist its result so no later open repeats it"
    );
}

#[test]
fn watermark_takes_a_creation_time_this_store_did_not_mint() {
    let path = tmp_path("watermark-remote.db");
    let remote_time = 3.0e14;
    {
        let store = opened(&path);
        let write = DocWrite {
            creation_time: remote_time,
            ..issue(&store, "i1", "hello", "open")
        };
        store
            .doc()
            .commit(doc_writes(vec![write]), &CommitOptions::remote())
            .unwrap();
    }

    let store = opened(&path);
    assert!(
        store.clock().read().unwrap() > remote_time,
        "a replicated row's creation time is part of the high-water mark the clock must clear"
    );
}

#[test]
fn a_rolled_back_batch_never_raises_the_watermark() {
    let path = tmp_path("watermark-rollback.db");
    let store = opened(&path);
    let settled = issue(&store, "i1", "hello", "open");
    let settled_time = settled.creation_time;
    commit(&store, doc_writes(vec![settled]));

    let rejected = DocWrite {
        creation_time: storage::testkit::DOMINATING_CLOCK,
        ..issue(&store, "i2", "world", "open")
    };
    storage::testkit::fail_next_commit();
    assert!(store
        .doc()
        .commit(
            WriteBatch {
                ..doc_writes(vec![rejected])
            },
            &CommitOptions::default(),
        )
        .is_err());

    assert_eq!(
        store.probe().creation_floor().read().unwrap(),
        Some(settled_time),
        "a rejected batch must not pin the clock above every time it will ever mint"
    );
}

#[test]
fn the_persisted_watermark_round_trips_every_tick_exactly() {
    let path = tmp_path("watermark-exact.db");
    let store = opened(&path);
    let mut clock = Clock::new();
    clock.observe(1.7e12);
    for index in 0..64 {
        let creation_time = clock.now(0.0);
        let write = DocWrite {
            creation_time,
            ..issue(&store, &format!("i{index}"), "hello", "open")
        };
        commit(&store, doc_writes(vec![write]));
        assert_eq!(
            store.probe().creation_floor().read().unwrap(),
            Some(creation_time),
            "sub-millisecond ticks must survive the durable encoding bit-for-bit"
        );
    }
}

/// The defect this watermark exists to fix: `migration_prepare`'s unchanged-schema path ran one
/// `MAX(creation_time_ms)` per doc table, and that aggregate has no leading index, so open cost
/// grew with everything the device had ever stored. Asserted on the statements the open path
/// issued rather than on how long it took, so the guard holds on any machine.
#[test]
fn opening_an_unchanged_store_never_scans_a_doc_table_for_the_high_water_mark() {
    let path = tmp_path("watermark-open-statements.db");
    {
        let store = opened(&path);
        commit(
            &store,
            doc_writes(
                (0..200)
                    .map(|index| issue(&store, &format!("i{index}"), "hello", "open"))
                    .collect(),
            ),
        );
    }

    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    storage::testkit::prepare_migration(&store, &schema()).unwrap();

    let issued = store.probe().statements();
    assert!(
        issued
            .iter()
            .any(|sql| sql.contains("__embedded_bootstrap") && sql.starts_with("SELECT")),
        "the open path must read the durable watermark out of the bootstrap plane: {issued:#?}"
    );
    let scans: Vec<&String> = issued
        .iter()
        .filter(|sql| sql.contains("MAX") && sql.contains("creation_time_ms"))
        .collect();
    assert!(
        scans.is_empty(),
        "opening an unchanged store walked the identity partition again: {scans:#?}"
    );
}
