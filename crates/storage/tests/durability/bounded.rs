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
                    data: storage::testkit::data(&format!(
                        r#"{{"v":{round},"payload":"{payload}"}}"#
                    )),
                    cols: vec![("v".into(), ColValue::Integer(round))],
                    creation_time: store.clock().read().unwrap(),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
}

/// Law: once the log is due, a checkpoint runs as steps of at most their frame budget, commits
/// land between the steps, the steps finish and leave the store no longer due, and every commit
/// survives a reopen.
#[test]
fn a_due_log_folds_in_steps_of_at_most_their_budget() {
    let path = storage::testkit::Scratch::path("wal-fold.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&vals_schema()).unwrap();
    let mut round = 0;
    while !store.wal().checkpoint_due() {
        round += 1;
        commit(&store, round);
    }
    let mut steps = Vec::new();
    loop {
        let WalWrite { frames, remaining } = store.wal().write_bounded(64).unwrap();
        steps.push(frames);
        if remaining == 0 {
            break;
        }
        assert!(steps.len() < 10_000, "the steps never finished");
        round += 1;
        commit(&store, round);
    }
    assert!(steps.len() > 1, "one step folded the log: {steps:?}");
    assert!(
        steps.iter().all(|frames| *frames <= 64),
        "a step passed its budget: {steps:?}"
    );
    assert!(!store.wal().checkpoint_due());
    drop(store);
    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&vals_schema()).unwrap();
    let latest = reopened
        .doc()
        .read("vals", &format!("row-{}", round % 8))
        .unwrap()
        .unwrap();
    assert_eq!(
        storage::json::encode(&latest.document().unwrap())["v"],
        round
    );
}
