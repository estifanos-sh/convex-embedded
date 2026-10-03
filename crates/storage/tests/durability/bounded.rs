#![cfg(feature = "testkit")]

use crate::support;

use storage::{
    ColValue, CommitOptions, CommitResult, DocWrite, EmbeddedStore, MaintenanceWake, WriteBatch,
};
use support::vals_schema;

fn commit(store: &EmbeddedStore, round: i64) -> CommitResult {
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
        .unwrap()
}

/// Law: a commit's wake hands the host at most one step at a time, each doing at most about its
/// budget of frames, with commits landing between the steps; once the host's queue drains, idle
/// wakes finish the work and then ask for nothing; and every commit survives a reopen.
#[test]
fn maintenance_runs_in_steps_of_at_most_their_budget_between_commits() {
    let path = storage::testkit::Scratch::path("wal-fold.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&vals_schema()).unwrap();
    let mut steps = Vec::new();
    let mut queued = 0;
    let mut round = 0;
    while round < 400 {
        round += 1;
        let woken = commit(&store, round).maintenance;
        if queued > 0 {
            assert_eq!(woken, 0, "a commit's wake handed out a second step");
        } else {
            queued = woken;
        }
        if queued > 0 {
            let step = store.maintenance().step(queued).unwrap();
            assert!(
                step.frames <= 2 * queued,
                "a step of {queued} did {}",
                step.frames
            );
            steps.push(step.frames);
            queued = step.next;
        }
    }
    assert!(!steps.is_empty(), "no commit woke the maintenance");
    loop {
        let budget = store.maintenance().wake(MaintenanceWake::Idle).unwrap();
        if budget == 0 {
            break;
        }
        let step = store.maintenance().step(budget).unwrap();
        assert!(
            step.frames <= 2 * budget,
            "a step of {budget} did {}",
            step.frames
        );
        assert!(steps.len() < 100_000, "the idle steps never finished");
        steps.push(step.frames);
    }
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
