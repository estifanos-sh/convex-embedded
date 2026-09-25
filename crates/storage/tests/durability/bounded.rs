#![cfg(feature = "testkit")]

use crate::support;

use storage::{ColValue, CommitOptions, DocWrite, EmbeddedStore, WalWrite, WriteBatch};
use support::vals_schema;

fn commit(store: &EmbeddedStore, round: i64) {
    let payload = "a".repeat(64 * 1024);
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "vals".into(),
                    id: format!("row-{}", round % 8),
                    data: format!(r#"{{"v":{round},"payload":"{payload}"}}"#),
                    cols: vec![("v".into(), ColValue::Integer(round))],
                    creation_time: store.clock().read().unwrap(),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
}

/// Law: once the log is due, one write folds all of it into a
/// segment whatever its bound, the store is no longer due, and every commit survives a reopen.
#[test]
fn a_due_log_folds_whole_in_one_write() {
    let path = storage::testkit::Scratch::path("wal-fold.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&vals_schema()).unwrap();
    let mut round = 0;
    while !store.wal().checkpoint_due() {
        round += 1;
        commit(&store, round);
    }
    let WalWrite { frames, remaining } = store.wal().write_bounded(64).unwrap();
    assert_eq!(remaining, 0);
    assert!(frames > 64, "the fold reported {frames} frames");
    assert!(!store.wal().checkpoint_due());
    drop(store);
    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&vals_schema()).unwrap();
    let latest = reopened
        .doc()
        .read("vals", &format!("row-{}", round % 8))
        .unwrap()
        .unwrap();
    assert!(latest.contains(&format!("\"v\":{round},")));
}
