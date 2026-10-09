//! The zero-loss lifecycle of an acknowledged local write under a process kill. A child process
//! runs the lifecycle up to one edge, records what it was acknowledged, and aborts; the parent
//! reopens the store and requires the acknowledged action to be authoritative or queued with the
//! same bytes and identity. Run with `--features testkit`.

use crate::support;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;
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
        args: storage::json::parse(r#"{"title":"kept"}"#).unwrap(),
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
            format!("{:?}", store.remote().envelope().list(1).unwrap()),
        )
        .unwrap();
        match edge {
            Edge::Apply | Edge::Reclaim => settle(
                &store,
                committed.commit_seq,
                RemoteSettlementOutcome::Applied {
                    ids: Vec::new(),
                    refused: Vec::new(),
                    dropped: Vec::new(),
                    schedules: Vec::new(),
                    committed_at: None,
                    projections: Vec::new(),
                    merge: Vec::new(),
                },
            ),
            Edge::Reject => settle(
                &store,
                committed.commit_seq,
                RemoteSettlementOutcome::Rejected {
                    rejection: Rejection::Rejected,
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

fn killed_at(child: &str, edge: impl std::fmt::Debug) -> PathBuf {
    let dir = storage::testkit::Scratch::path(&format!("{child}_{edge:?}"));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("disposition::{child}"), "--nocapture"])
        .env(EDGE, format!("{edge:?}"))
        .env(DIR, &dir)
        .status()
        .unwrap();
    assert!(
        status.code().is_none(),
        "the child must be killed at {edge:?}, not exit: {status}"
    );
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
        let dir = killed_at("disposition_child", edge);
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
            Edge::Apply => Disposition::Committed {
                commit_seq: commit_seq.unwrap(),
                result: Some(storage::json::parse(r#""kept""#).unwrap()),
            },
            Edge::Reject => Disposition::Rejected {
                commit_seq: commit_seq.unwrap(),
                error: "EMBEDDED_REJECTED".into(),
            },
        };
        assert_eq!(disposition, expected, "{edge:?}");
        let queued = store.remote().envelope().list(8).unwrap();
        match &disposition {
            Disposition::Queued { .. } => assert_eq!(
                format!("{queued:?}"),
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
        if matches!(edge, Edge::Reject) {
            let retried = store.mutation().cache().read(&call()).unwrap();
            assert_eq!(
                (retried.status, retried.error.as_deref(), retried.result),
                (MutationStatus::Rejected, Some("EMBEDDED_REJECTED"), None),
                "a same-id retry after restart sees the rejection, never the local result",
            );
            store.mutation().fail(MUTATION, "handler failed").unwrap();
            assert!(
                matches!(
                    store.mutation().disposition(MUTATION).unwrap(),
                    Disposition::Rejected { .. }
                ),
                "a later local failure cannot overwrite a durable rejection",
            );
        }
        if matches!(edge, Edge::Fail | Edge::Reject) {
            assert!(
                store
                    .doc()
                    .commit(
                        doc_writes(vec![issue(&store, "kept", "kept", "open")]),
                        &terminal_options(call(), r#""kept""#, false, None),
                    )
                    .is_err(),
                "a failed or rejected mutation id cannot commit after restart",
            );
        }
        drop(store);
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[test]
fn unknown_and_failed_ids_have_terminal_dispositions() {
    let dir = storage::testkit::Scratch::path("disposition_disagree");
    std::fs::remove_dir_all(&dir).ok();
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

const AT: FieldAt<'static> = FieldAt::new("lists", "list-1", "body");
const KINDS: [&str; 7] = ["cell", "count", "set", "map", "sequence", "text", "tree"];

#[derive(Clone, Copy, Debug)]
enum MergeEdge {
    Pending,
    Accepted,
    Rejected,
}

impl MergeEdge {
    const ALL: [Self; 3] = [Self::Pending, Self::Accepted, Self::Rejected];

    fn decode(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|edge| format!("{edge:?}") == value)
    }
}

pub(crate) fn open_merge(dir: &Path) -> EmbeddedStore {
    let store = EmbeddedStore::open(dir.join("store.db").to_str().unwrap(), "", "").unwrap();
    store
        .setup(&StoreSchema {
            hash: "8".repeat(64),
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "lists".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Doc,
                    optional: false,
                    projection: None,
                    member: None,
                    shape: None,
                }],
                document: None,
                indexes: Vec::new(),
            }],
        })
        .unwrap();
    store
        .id()
        .write(&IdMapping {
            table: "lists".to_owned(),
            local_id: "list-1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-list-1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .unwrap();
    store
}

/// Authors one group from `commands` and commits it with its push envelope under `mutation_id`.
fn author(store: &EmbeddedStore, commands: &serde_json::Value, mutation_id: &str) -> CommitResult {
    let plan = json!({ "commands": commands, "result": {"type": "null"} }).to_string();
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "lists".to_owned(),
                        document_id: "list-1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::Plan {
                        plan: storage::testkit::plan(&plan).expect("plan"),
                        group: None,
                    },
                }],
                ..WriteBatch::default()
            },
            &terminal_options(
                MutationCall {
                    args: storage::json::parse("{}").unwrap(),
                    mutation_id: mutation_id.to_owned(),
                    name: "lists:apply".to_owned(),
                },
                "null",
                true,
                Some((
                    format!(r#"{{"mutationId":"{mutation_id}","commitSeq":0,"merge":[]}}"#),
                    5,
                )),
            ),
        )
        .unwrap()
}

/// One container of every kind published under the root, each written by its own kind's
/// operation.
fn every_kind() -> serde_json::Value {
    let mut commands = Vec::new();
    for (slot, kind) in (0u32..).step_by(2).zip(KINDS) {
        commands.push(json!({"type": "containerCreate", "slot": slot, "kind": kind}));
        commands.push(json!({
            "type": "mapAssign", "slot": slot + 1, "target": {"type": "root"}, "key": kind,
            "value": {"type": "container", "kind": kind,
                      "ref": {"type": "slot", "slot": slot, "output": "container"}},
        }));
    }
    let target = |slot: u32| json!({"type": "slot", "slot": slot});
    let kept = |kind: &str| json!({"type": "string", "value": format!("{kind}-kept")});
    commands.extend([
        json!({"type": "cellAssign", "slot": 14, "target": target(0), "value": kept("cell")}),
        json!({"type": "countAdd", "slot": 15, "target": target(2), "delta": "7"}),
        json!({"type": "setAdd", "slot": 16, "target": target(4), "value": kept("set")}),
        json!({"type": "mapAssign", "slot": 17, "target": target(6), "key": "k",
               "value": kept("map")}),
        json!({"type": "sequenceInsert", "slot": 18, "target": target(8),
               "anchor": {"type": "start"}, "value": kept("sequence")}),
        json!({"type": "textInsert", "slot": 19, "target": target(10),
               "anchor": {"type": "start"}, "text": "text-kept"}),
        json!({"type": "treeInsert", "slot": 20, "target": target(12),
               "anchor": {"type": "start"}, "value": kept("tree")}),
    ]);
    json!(commands)
}

/// What each kind's own operation in [`every_kind`] renders as, in the field's projection.
fn rendered(projected: &serde_json::Value, kind: &str) -> bool {
    let value = &projected[kind];
    let kept = json!(format!("{kind}-kept"));
    match kind {
        "count" => value.as_f64() == Some(7.0),
        "map" => value["k"] == kept,
        "text" | "cell" => *value == kept,
        _ => value.to_string().contains(&format!("{kind}-kept")),
    }
}

/// Each of the groups `ids` names that the field holds, by id.
fn groups(store: &EmbeddedStore, ids: &[String]) -> Vec<MergeEffectRecord> {
    ids.iter()
        .filter_map(|id| store.merge().effect().read(&AT, id).unwrap())
        .collect()
}

fn ids(committed: &CommitResult) -> Vec<String> {
    committed
        .merge_ops
        .iter()
        .map(|op| op.effect_id.clone())
        .collect()
}

fn value(store: &EmbeddedStore) -> String {
    store
        .merge()
        .value()
        .read(&AT, &[])
        .unwrap()
        .map_or_default(|value| storage::json::text(&value))
}

fn merge_child(dir: &Path, edge: MergeEdge) -> ! {
    let store = open_merge(dir);
    let committed = author(&store, &every_kind(), MUTATION);
    let commit_seq = committed.commit_seq;
    let authored = ids(&committed);
    let written = groups(&store, &authored);
    let rejection = match edge {
        MergeEdge::Pending => None,
        MergeEdge::Accepted => Some(false),
        MergeEdge::Rejected => Some(true),
    };
    std::fs::write(dir.join("committed_value"), value(&store)).unwrap();
    if let Some(rejected) = rejection {
        let outcome = if rejected {
            RemoteSettlementOutcome::Rejected {
                rejection: Rejection::Inadmissible(Refusal::LimitExceeded),
                schedules: Vec::new(),
                targets: Vec::new(),
                projections: Vec::new(),
            }
        } else {
            RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                refused: Vec::new(),
                dropped: Vec::new(),
                schedules: Vec::new(),
                committed_at: None,
                projections: Vec::new(),
                merge: written
                    .iter()
                    .map(|effect| MergeRemoteWrite {
                        table: effect.table.clone(),
                        id: effect.row_id.clone(),
                        field: effect.field.clone(),
                        kind: effect.kind,
                        effect_id: effect.effect_id.clone(),
                        payload: effect.payload.clone(),
                        hash: effect.hash.clone(),
                    })
                    .collect(),
            }
        };
        settle(&store, commit_seq, outcome);
    }
    std::fs::write(dir.join("commit_seq"), commit_seq.to_string()).unwrap();
    std::fs::write(dir.join("ids"), authored.join("\n")).unwrap();
    std::fs::write(
        dir.join("effects"),
        format!("{:?}", groups(&store, &authored)),
    )
    .unwrap();
    std::fs::write(dir.join("value"), value(&store)).unwrap();
    std::fs::write(
        dir.join("envelope"),
        format!("{:?}", store.remote().envelope().list(8).unwrap()),
    )
    .unwrap();
    std::process::abort();
}

#[test]
fn merge_disposition_child() {
    let (Ok(edge), Ok(dir)) = (std::env::var(EDGE), std::env::var(DIR)) else {
        return;
    };
    merge_child(Path::new(&dir), MergeEdge::decode(&edge).unwrap());
}

#[test]
fn a_field_group_of_every_kind_survives_a_kill_in_flight_with_its_bytes_and_writer() {
    for edge in MergeEdge::ALL {
        let dir = killed_at("merge_disposition_child", edge);
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
        let commit_seq: i64 = read("commit_seq").parse().unwrap();
        let store = open_merge(&dir);
        let authored: Vec<String> = read("ids").lines().map(str::to_owned).collect();
        let held = groups(&store, &authored);
        assert_eq!(
            format!("{held:?}"),
            read("effects"),
            "{edge:?}: every held group keeps its bytes, hash, actor, and status",
        );
        let [group] = held.as_slice() else {
            panic!("{edge:?}: one authored group, held {}", held.len());
        };
        assert_eq!(
            group.status,
            match edge {
                MergeEdge::Pending => MergeEffectStatus::Pending,
                MergeEdge::Accepted => MergeEffectStatus::Accepted,
                MergeEdge::Rejected => MergeEffectStatus::Rejected,
            },
            "{edge:?}",
        );
        assert_eq!(
            value(&store),
            read("value"),
            "{edge:?}: the visible projection"
        );
        let projected = value(&store);
        if matches!(edge, MergeEdge::Rejected) {
            assert_ne!(
                projected,
                read("committed_value"),
                "a rejected group no longer renders"
            );
        } else {
            let projected: serde_json::Value = serde_json::from_str(&projected).unwrap();
            for kind in KINDS {
                assert!(
                    rendered(&projected, kind),
                    "{edge:?}: {kind}'s own operation renders after the kill: {projected}"
                );
            }
        }
        assert_eq!(
            format!("{:?}", store.remote().envelope().list(8).unwrap()),
            read("envelope"),
            "{edge:?}: the queued envelope is byte-identical",
        );
        assert_eq!(
            store.mutation().disposition(MUTATION).unwrap(),
            match edge {
                MergeEdge::Pending => Disposition::Queued {
                    commit_seq,
                    replay_id: MUTATION.into(),
                },
                MergeEdge::Accepted => Disposition::Committed {
                    commit_seq,
                    result: Some(storage::json::parse("null").unwrap()),
                },
                MergeEdge::Rejected => Disposition::Rejected {
                    commit_seq,
                    error: "EMBEDDED_INADMISSIBLE:limitExceeded".into(),
                },
            },
        );

        let next = author(
            &store,
            &json!([
                {"type": "containerCreate", "slot": 0, "kind": "cell"},
                {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "after",
                 "value": {"type": "container", "kind": "cell",
                           "ref": {"type": "slot", "slot": 0, "output": "container"}}},
            ]),
            "mutation-after-restart",
        );
        let after = groups(&store, &[authored, ids(&next)].concat());
        let next = after
            .iter()
            .find(|effect| effect.effect_id != group.effect_id)
            .expect("the next group is held");
        match edge {
            MergeEdge::Rejected => assert_ne!(
                next.actor_id, group.actor_id,
                "a rejected counter is never a predecessor: the writer rotates",
            ),
            _ => assert_eq!(
                next.actor_id, group.actor_id,
                "{edge:?}: the writer identity survives the kill",
            ),
        }
        assert_eq!(
            after.len(),
            2,
            "{edge:?}: the next group spends a fresh counter"
        );
        drop(store);
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[test]
fn a_rejected_field_group_leaves_its_field_authorable() {
    let dir = storage::testkit::Scratch::path("reject_then_author");
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let store = open_merge(&dir);
    let commit_seq = author(&store, &every_kind(), MUTATION).commit_seq;
    settle(
        &store,
        commit_seq,
        RemoteSettlementOutcome::Rejected {
            rejection: Rejection::Inadmissible(Refusal::LimitExceeded),
            schedules: Vec::new(),
            targets: Vec::new(),
            projections: Vec::new(),
        },
    );
    author(
        &store,
        &json!([{"type": "containerCreate", "slot": 0, "kind": "cell"},
               {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "after",
                "value": {"type": "container", "kind": "cell",
                          "ref": {"type": "slot", "slot": 0, "output": "container"}}}]),
        "mutation-after",
    );
}
