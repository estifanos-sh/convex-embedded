use node::testkit::binding::remote_tick;
use storage::{
    AuthoritativeRow, ColValue, ColumnDef, CommitOptions, DocWrite, EmbeddedStore, IndexDef, Order,
    ReadSpec, StoreSchema, TableDef, TablePlacement, WriteBatch,
};

fn reroot_schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![ColumnDef {
                name: "status".into(),
                field: None,
            }],
            merge_fields: Vec::new(),
            document: None,
            indexes: vec![IndexDef {
                name: "by_status".into(),
                fields: vec!["status".into()],
                columns: None,
            }],
        }],
    }
}

fn parse_docs(text: &str) -> Vec<serde_json::Value> {
    serde_json::from_str(text).unwrap()
}

fn pull(projections: Vec<AuthoritativeRow>, received_time: i64) -> storage::RemotePageWrite {
    let members = projections
        .iter()
        .filter(|projection| projection.row.is_some())
        .map(|projection| storage::RemoteMember {
            table: projection.table.clone(),
            server_document_id: projection.server_document_id.clone(),
        })
        .collect();
    storage::RemotePageWrite {
        subscription: "issues:list:{}".into(),
        members,
        projections,
        merge: Vec::new(),
        blobs: Vec::new(),
        cursor: None,
        received_time,
        result: None,
    }
}

/// Drives one authoritative rejection settlement through storage. The hosted winner, local
/// archive, and hosted rev receipt commit together before the resulting conflict crosses the
/// `JsRemoteTick::encode` -> `JsReroot` boundary.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one linear scenario reads best unsplit"
)]
fn js_remote_tick_maps_a_revision_produced_by_real_rejection_settlement() {
    let path = storage::testkit::Scratch::path("node_real_pull_reroot.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&reroot_schema()).unwrap();
    let server_id = "j575pnjjhzf95ze91djp5v26b188xreb";

    store
        .remote().page().write(&pull(
            vec![AuthoritativeRow {
                current_node_id: Some("node:server-current".into()),
                current_root_id: Some("root:server-current".into()),
                local_document_id: None,
                plain_hash: "plain:server-current".into(),
                projection_hash: "sha256:server-current".into(),
                logical_clock: Some(0.0),
                received_time: 5,
                row: Some(format!(
                    r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"server current"}}"#
                )),
                server_document_id: server_id.into(),
                table: "issues".into(),
            }],
            5,
        ))
        .unwrap();
    let docs = parse_docs(
        &store
            .doc()
            .page()
            .read(&ReadSpec {
                table: "issues".into(),
                order: Order::Asc,
                ..Default::default()
            })
            .unwrap()
            .text,
    );
    let local_id = docs[0]["_id"].as_str().unwrap().to_owned();

    let local_commit = store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    cols: vec![("status".into(), ColValue::Text("local".into()))],
                    creation_time: store.clock().read().unwrap(),
                    data: r#"{"title":"local dirty"}"#.into(),
                    id: local_id.clone(),
                    table: "issues".into(),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();

    storage::testkit::envelope_write(&store, "rejected-dirty", local_commit.commit_seq, "{}", 10)
        .unwrap();
    let produced = store
        .remote().settlement().write(&storage::RemoteSettlementWrite {
            mutation_id: "rejected-dirty".to_owned(),
            expected_commit_seq: local_commit.commit_seq,
            now_ms: 10,
            outcome: storage::RemoteSettlementOutcome::Rejected {
                rejection: storage::Rejection::Rejected,
                schedules: Vec::new(),
                targets: vec![storage::RemoteRowTarget {
                    table: "issues".to_owned(),
                    local_document_id: local_id.clone(),
                    server_rev_id: Some("rev:server-retained".to_owned()),
                    retain: true,
                }],
                projections: vec![AuthoritativeRow {
                    current_node_id: Some("node:server-current".into()),
                    current_root_id: Some("root:server-current".into()),
                    local_document_id: Some(local_id.clone()),
                    plain_hash: "plain:server-current".into(),
                    projection_hash: "sha256:server-current".into(),
                    logical_clock: storage::testkit::dominating_clock(),
                    received_time: 10,
                    row: Some(format!(
                        r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"server current"}}"#
                    )),
                    server_document_id: server_id.into(),
                    table: "issues".into(),
                }],
            },
        })
        .unwrap()
        .projection
        .reroots
        .into_iter()
        .next()
        .expect("a rejected dirty edit must retain one revision");
    let tick = remote::RemoteTick {
        retained_revisions: vec![produced.clone()],
        ..remote::RemoteTick::default()
    };
    let js = remote_tick(tick);

    assert_eq!(js.retained_revisions.len(), 1);
    let mapped = &js.retained_revisions[0];
    assert_eq!(mapped.table, produced.table);
    assert_eq!(mapped.id, produced.local_document_id);
    assert_eq!(mapped.rev_id, "rev:server-retained");
    assert_eq!(mapped.id, local_id);

    drop(store);
    std::fs::remove_file(&path).ok();
}

#[test]
fn js_remote_tick_maps_rev_reroots() {
    let tick = remote::RemoteTick {
        retained_revisions: vec![storage::RetainedRevision {
            table: "todos".to_owned(),
            local_document_id: "todos|local".to_owned(),
            archived_rev_id: "archive:lost".to_owned(),
            server_rev_id: Some("rev:server".to_owned()),
        }],
        ..remote::RemoteTick::default()
    };

    let js = remote_tick(tick);

    assert_eq!(js.retained_revisions.len(), 1);
    let reroot = &js.retained_revisions[0];
    assert_eq!(reroot.table, "todos");
    assert_eq!(reroot.id, "todos|local");
    assert_eq!(reroot.rev_id, "rev:server");
}

#[test]
fn js_remote_tick_keeps_store_write_count_internal() {
    let js = remote_tick(remote::RemoteTick {
        store_writes: 3,
        ..remote::RemoteTick::default()
    });

    assert_eq!(js.store_writes, 3);
}

#[test]
fn js_remote_tick_keeps_the_required_settlement_vector() {
    let js = remote_tick(remote::RemoteTick::default());

    assert!(js.settlements.is_empty());
}
