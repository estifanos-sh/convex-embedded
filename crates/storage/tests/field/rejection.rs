use serde_json::{json, Value};
use sha2::Digest;
use storage::{
    ColValue, CommitOptions, DocWrite, EmbeddedStore, FieldAt, IdMapping, IdMappingContent,
    MergeAuthorPlan, MergeFieldAuthorRequest, MergeFieldDef, MergeFieldKind,
    MergeMaterializedReadRequest, MergeOp, MergeOperation, MergeRestore, RemoteSettlementOutcome,
    RemoteSettlementWrite, RowKey, StorageError, StoreSchema, TableDef, TablePlacement, WriteBatch,
};

fn store() -> EmbeddedStore {
    let path = storage::testkit::Scratch::path("convex_embedded_rejected_listing.db");
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store
        .setup(&StoreSchema {
            hash: "1".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "issues".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Doc,
                    optional: false,
                    projection: None,
                    paged: false,
                    member: None,
                }],
                local_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
            }],
        })
        .expect("setup");
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "issues".to_owned(),
                    id: "row-1".to_owned(),
                    data: storage::testkit::data(r#"{"body":{}}"#),
                    cols: Vec::<(String, ColValue)>::new(),
                    creation_time: 1.0,
                }],
                fresh_ids: vec![RowKey {
                    table: "issues".to_owned(),
                    document_id: "row-1".to_owned(),
                }],
                ..WriteBatch::default()
            },
            &crate::support::inserting("m-insert"),
        )
        .expect("insert the row");
    store
        .id()
        .write(&IdMapping {
            table: "issues".to_owned(),
            local_id: "row-1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("map the row");
    store
}

/// Authors `title = value` and commits it as one local mutation, queueing its push envelope.
fn title(store: &EmbeddedStore, mutation: &str, value: &str) -> (String, i64) {
    let execution = store
        .merge()
        .author()
        .execute(
            MergeFieldAuthorRequest {
                table: "issues".to_owned(),
                row_id: "row-1".to_owned(),
                field: "body".to_owned(),
                kind: MergeFieldKind::Doc,
            },
            MergeAuthorPlan::from_json(
                &json!({
                    "commands": [{
                        "type": "mapAssign",
                        "slot": 0,
                        "target": { "type": "root" },
                        "key": "title",
                        "value": { "type": "string", "value": value },
                    }],
                    "result": { "type": "null" },
                })
                .to_string(),
            )
            .expect("plan"),
        )
        .expect("author");
    let committed = store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "issues".to_owned(),
                        document_id: "row-1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::FieldMerge {
                        update: execution.update,
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("commit the group");
    let op = committed.merge_ops.first().expect("one merge effect");
    let epoch = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", "row-1", "body"))
        .expect("read the manifest")
        .expect("the field's manifest")
        .epoch;
    let envelope = json!({
        "merge": [{
            "epoch": epoch,
            "table": op.table,
            "rowId": op.row_id,
            "field": op.field,
            "effectId": op.effect_id,
            "hash": op.hash,
        }],
    })
    .to_string();
    storage::testkit::envelope_write(store, mutation, committed.commit_seq, &envelope, 10)
        .expect("queue the push envelope");
    (execution.group_id.key, committed.commit_seq)
}

fn listing(store: &EmbeddedStore) -> Value {
    read(
        store,
        "operation.list",
        &json!({ "key": "title", "paginationOpts": { "numItems": 64, "cursor": null } }),
    )
}

fn conflict(store: &EmbeddedStore) -> Value {
    read(
        store,
        "operation.list",
        &json!({ "key": "title", "maximal": true, "paginationOpts": { "numItems": 64, "cursor": null } }),
    )
}

fn replacers(store: &EmbeddedStore, id: &Value) -> Value {
    read(
        store,
        "operation.replacement.list",
        &json!({ "id": id, "paginationOpts": { "numItems": 64, "cursor": null } }),
    )
}

fn read(store: &EmbeddedStore, method: &str, args: &Value) -> Value {
    let request = MergeMaterializedReadRequest::from_json(
        &json!({
            "address": { "kind": "map", "ref": null },
            "method": method,
            "args": args,
        })
        .to_string(),
    )
    .expect("request");
    let answer = store
        .merge()
        .materialized()
        .read(&FieldAt::new("issues", "row-1", "body"), request)
        .expect("read");
    serde_json::from_str(&answer.into_json()).expect("json")
}

fn groups(listing: &Value) -> Vec<String> {
    listing["page"]
        .as_array()
        .expect("page")
        .iter()
        .map(|entry| {
            entry["groupId"]["key"]
                .as_str()
                .expect("group key")
                .to_owned()
        })
        .collect()
}

#[test]
fn a_rejected_groups_contributions_leave_every_listing() {
    let store = store();
    let (kept, _) = title(&store, "kept", "kept");
    let (refused, commit_seq) = title(&store, "refused", "refused");
    let before = listing(&store);
    assert_eq!(before["total"], "2");
    let conflict_before = conflict(&store)["basis"].clone();
    assert_eq!(groups(&before), vec![refused.clone(), kept.clone()]);
    let refused_id = before["page"][0]["operationId"].clone();
    let kept_id = before["page"][1]["operationId"].clone();
    assert_eq!(groups(&conflict(&store)), vec![refused.clone()]);
    assert_eq!(groups(&replacers(&store, &kept_id)), vec![refused]);
    assert_eq!(
        read(&store, "operation.get", &json!({ "id": refused_id }))["disposition"],
        "current"
    );

    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "refused".to_owned(),
            expected_commit_seq: commit_seq,
            now_ms: 20,
            outcome: RemoteSettlementOutcome::Rejected {
                rejection: storage::Rejection::Rejected,
                schedules: Vec::new(),
                targets: Vec::new(),
                projections: Vec::new(),
            },
        })
        .expect("settle the refused group rejected");

    let after = listing(&store);
    assert_eq!(after["total"], "1");
    assert_eq!(groups(&after), vec![kept.clone()]);
    assert_eq!(after["page"][0]["disposition"], "current");
    let after_conflict = conflict(&store);
    assert_eq!(groups(&after_conflict), vec![kept]);
    assert_eq!(after_conflict["total"], "1");
    assert_ne!(after_conflict["basis"], conflict_before);
    assert_eq!(
        read(&store, "operation.get", &json!({ "id": refused_id })),
        Value::Null
    );
    let links = replacers(&store, &kept_id);
    assert_eq!(links["page"], json!([]));
    assert_eq!(links["isDone"], true);
}

/// A rejected group is not the field's history, so a revision whose snapshot still holds it cannot
/// be restored: the store refuses it as `unadmitted` and the field stands as it was.
#[test]
fn a_snapshot_holding_a_rejected_group_is_refused() {
    let store = store();
    title(&store, "kept", "kept");
    let (_, commit_seq) = title(&store, "refused", "refused");
    let snapshot = store
        .merge()
        .materialization()
        .read("issues", "row-1", &[])
        .expect("snapshot")
        .into_iter()
        .find(|value| value.field == "body")
        .expect("body")
        .bytes;
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "refused".to_owned(),
            expected_commit_seq: commit_seq,
            now_ms: 20,
            outcome: RemoteSettlementOutcome::Rejected {
                rejection: storage::Rejection::Rejected,
                schedules: Vec::new(),
                targets: Vec::new(),
                projections: Vec::new(),
            },
        })
        .expect("settle the refused group rejected");
    let before = listing(&store);
    let refused = store.doc().commit(
        WriteBatch {
            merge_restores: vec![MergeRestore {
                row: RowKey {
                    table: "issues".to_owned(),
                    document_id: "row-1".to_owned(),
                },
                field: "body".to_owned(),
                kind: MergeFieldKind::Doc,
                clear: false,
                hash: Some(merge::bytes::hex(&sha2::Sha256::digest(&snapshot))),
                bytes: Some(snapshot),
            }],
            ..WriteBatch::default()
        },
        &CommitOptions::default(),
    );
    assert!(
        matches!(&refused, Err(StorageError::Inadmissible(refusal)) if refusal.code() == "unadmitted"),
        "{refused:?}",
    );
    assert_eq!(listing(&store), before);
}
