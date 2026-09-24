//! The zero-loss lifecycle of an acknowledged local write under a process kill. A child process
//! runs the lifecycle up to one edge, records what it was acknowledged, and aborts; the parent
//! reopens the store and requires the acknowledged action to be authoritative or queued with the
//! same bytes and identity. Run with `--features testkit`.

mod support;
use std::path::{Path, PathBuf};
use std::process::Command;

use storage::*;
use support::*;

const MUTATION: &str = "mutation-disposition";
const EDGE: &str = "DISPOSITION_EDGE";
const DIR: &str = "DISPOSITION_DIR";

#[derive(Clone, Copy, Debug)]
enum Edge {
    Accept,
    Commit,
    Rotate,
    Apply,
    Reject,
    Fail,
    Reclaim,
}

impl Edge {
    const ALL: [Self; 7] = [
        Self::Accept,
        Self::Commit,
        Self::Rotate,
        Self::Apply,
        Self::Reject,
        Self::Fail,
        Self::Reclaim,
    ];

    fn decode(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|edge| format!("{edge:?}") == value)
    }
}

fn call() -> MutationCall {
    MutationCall {
        args: r#"{"title":"kept"}"#.into(),
        mutation_id: MUTATION.into(),
        name: "issues:write".into(),
    }
}

fn open(dir: &Path) -> EmbeddedStore {
    let store = EmbeddedStore::open(dir.join("store.db").to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
}

fn settle(store: &EmbeddedStore, commit_seq: i64, outcome: RemoteSettlementOutcome) {
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: MUTATION.into(),
            expected_commit_seq: commit_seq,
            now_ms: 7,
            outcome,
        })
        .unwrap();
}

/// Runs the lifecycle through `edge`, writes the acknowledged facts to `dir`, and aborts.
fn child(dir: &Path, edge: Edge) -> ! {
    let store = open(dir);
    std::fs::write(dir.join("replica"), store.replica().id().unwrap()).unwrap();
    store.mutation().cache().read(&call()).unwrap();
    if matches!(edge, Edge::Fail) {
        store.mutation().fail(MUTATION, "handler failed").unwrap();
    }
    if !matches!(edge, Edge::Accept | Edge::Fail) {
        let committed = store
            .doc()
            .commit(
                doc_writes(vec![issue(&store, "kept", "kept", "open")]),
                &terminal_options(
                    call(),
                    r#""kept""#,
                    false,
                    Some((
                        format!(r#"{{"mutationId":"{MUTATION}","commitSeq":0,"merge":[]}}"#),
                        5,
                    )),
                ),
            )
            .unwrap();
        std::fs::write(dir.join("commit_seq"), committed.commit_seq.to_string()).unwrap();
        if matches!(edge, Edge::Rotate) {
            store
                .remote()
                .replay()
                .write(MUTATION, committed.commit_seq, MUTATION, "replay-2", 6)
                .unwrap();
        }
        std::fs::write(
            dir.join("envelope"),
            store.remote().envelope().list(1).unwrap().concat(),
        )
        .unwrap();
        match edge {
            Edge::Apply | Edge::Reclaim => settle(
                &store,
                committed.commit_seq,
                RemoteSettlementOutcome::Applied {
                    ids: Vec::new(),
                    schedules: Vec::new(),
                    projections: Vec::new(),
                    merge: Vec::new(),
                },
            ),
            Edge::Reject => settle(
                &store,
                committed.commit_seq,
                RemoteSettlementOutcome::Rejected {
                    schedules: Vec::new(),
                    targets: Vec::new(),
                    projections: Vec::new(),
                },
            ),
            _ => {}
        }
        if matches!(edge, Edge::Reclaim) {
            commit(
                &store,
                doc_writes(vec![issue(&store, "later", "later", "open")]),
            );
            store.ledger().delete(committed.commit_seq).unwrap();
        }
    }
    std::process::abort();
}

fn killed_at(edge: Edge) -> PathBuf {
    let dir = tmp_path(&format!("disposition_{edge:?}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "disposition_child", "--nocapture"])
        .env(EDGE, format!("{edge:?}"))
        .env(DIR, &dir)
        .status()
        .unwrap();
    assert!(!status.success(), "the child must die at {edge:?}");
    dir
}

#[test]
fn disposition_child() {
    let (Ok(edge), Ok(dir)) = (std::env::var(EDGE), std::env::var(DIR)) else {
        return;
    };
    child(Path::new(&dir), Edge::decode(&edge).unwrap());
}

#[test]
fn every_lifecycle_edge_survives_a_kill_with_its_acknowledged_disposition() {
    for edge in Edge::ALL {
        let dir = killed_at(edge);
        let store = open(&dir);
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
        let commit_seq = read("commit_seq").map(|value| value.parse::<i64>().unwrap());
        assert_eq!(
            store.replica().id().unwrap().to_vec(),
            std::fs::read(dir.join("replica")).unwrap(),
            "{edge:?}: the replica identity is durable before any write is acknowledged",
        );
        let disposition = store.mutation().disposition(MUTATION).unwrap();
        let expected = match edge {
            Edge::Accept | Edge::Reclaim => Disposition::Absent,
            Edge::Fail => Disposition::Failed {
                error: "handler failed".into(),
            },
            Edge::Commit => Disposition::Queued {
                commit_seq: commit_seq.unwrap(),
                replay_id: MUTATION.into(),
            },
            Edge::Rotate => Disposition::Queued {
                commit_seq: commit_seq.unwrap(),
                replay_id: "replay-2".into(),
            },
            Edge::Apply | Edge::Reject => Disposition::Committed {
                commit_seq: commit_seq.unwrap(),
                result: Some(r#""kept""#.into()),
            },
        };
        assert_eq!(disposition, expected, "{edge:?}");
        let queued = store.remote().envelope().list(8).unwrap();
        match &disposition {
            Disposition::Queued { .. } => assert_eq!(
                queued.concat(),
                read("envelope").unwrap(),
                "{edge:?}: the replayed envelope is byte-identical to the acknowledged one",
            ),
            _ => assert!(queued.is_empty(), "{edge:?}: nothing is left to replay"),
        }
        let row = store.doc().read("issues", "kept").unwrap();
        assert_eq!(
            row.is_some(),
            commit_seq.is_some(),
            "{edge:?}: a committed write's row survives and an uncommitted one never appears",
        );
        if matches!(edge, Edge::Accept) {
            store
                .doc()
                .commit(
                    doc_writes(vec![issue(&store, "kept", "kept", "open")]),
                    &terminal_options(call(), r#""kept""#, false, None),
                )
                .unwrap();
            assert!(matches!(
                store.mutation().disposition(MUTATION).unwrap(),
                Disposition::Committed { .. }
            ));
        }
        if matches!(edge, Edge::Fail) {
            assert!(
                store
                    .doc()
                    .commit(
                        doc_writes(vec![issue(&store, "kept", "kept", "open")]),
                        &terminal_options(call(), r#""kept""#, false, None),
                    )
                    .is_err(),
                "a failed mutation id cannot commit after restart",
            );
        }
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn unknown_and_failed_ids_have_terminal_dispositions() {
    let dir = tmp_path("disposition_disagree");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = open(&dir);
    store.mutation().cache().read(&call()).unwrap();
    store.mutation().fail(MUTATION, "handler failed").unwrap();
    assert_eq!(
        store.mutation().disposition("mutation-unknown").unwrap(),
        Disposition::Absent
    );
    assert!(matches!(
        store.mutation().disposition(MUTATION).unwrap(),
        Disposition::Failed { .. }
    ));
}
