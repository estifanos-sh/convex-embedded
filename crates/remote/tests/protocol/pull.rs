use remote::sync::Value;
use remote::{pull::*, push::RuntimeWireIdentity, RemoteResult};
use serde_json::{json, Value as JsonValue};
use storage::{MergeFieldKind, RowChangeOp};

fn runtime() -> RuntimeWireIdentity {
    RuntimeWireIdentity {
        schema_hash: "schema-1".to_owned(),
        module_graph_hash: "modules-1".to_owned(),
        contract_id: storage::CURRENT_WIRE_CONTRACT_ID.to_owned(),
    }
}

fn page(value: JsonValue) -> RemoteResult<PullPage> {
    PullPage::decode(Value::try_from(value).unwrap())
}

fn merge(entry: &JsonValue) -> RemoteResult<PullMerge> {
    page(json!({ "members": [], "changes": [], "merge": [entry] }))
        .map(|page| page.merge.into_iter().next().unwrap())
}

#[test]
fn args_carry_live_transport_on_the_authored_query_and_nothing_else() {
    let out = remote::pull::args(&runtime(), &json!({ "channel": "live" })).unwrap();
    let out = JsonValue::from(Value::Object(out));
    assert_eq!(out["channel"], "live");
    assert_eq!(out["embeddedTransport"]["kind"], "live");
    assert_eq!(out["embeddedTransport"]["topLevel"], true);
    assert_eq!(
        out["embeddedTransport"]["runtime"]["schemaHash"],
        "schema-1"
    );
    for key in ["functionName", "args", "cursor", "members"] {
        assert!(out["embeddedTransport"].get(key).is_none());
    }
    assert!(remote::pull::args(&runtime(), &json!({ "embeddedTransport": {} })).is_err());
}

#[test]
fn live_args_address_an_authoritative_one_shot_refresh() {
    let out = live_args(&runtime(), "messages:list", &json!({ "channel": "live" })).unwrap();
    let request = JsonValue::from(Value::Object(out))["request"].clone();
    assert_eq!(request["kind"], "live");
    assert_eq!(request["functionName"], "messages:list");
    assert_eq!(request["args"], json!({ "channel": "live" }));
    assert!(request.get("runtime").is_some());
}

#[test]
fn decode_reads_snapshot_page() {
    let page = page(json!({
        "members": [{ "table": "messages", "rowId": "m1" }],
        "changes": [
            { "plainHash": "h1", "op": "put", "table": "messages", "rowId": "m1", "fields": { "text": "hi" }, "creationTime": 3 },
            { "plainHash": "h2", "op": "del", "table": "messages", "rowId": "m2" },
        ],
        "merge": [],
    }))
    .unwrap();
    assert_eq!(
        page.members,
        vec![PullMember {
            table: "messages".to_owned(),
            id: "m1".to_owned(),
        }]
    );
    assert_eq!(page.changes[0].row.op, RowChangeOp::Write);
    assert_eq!(
        page.changes[0].row.row.as_deref(),
        Some(r#"{"text":"hi","_id":"m1","_creationTime":3.0}"#)
    );
    assert_eq!(page.changes[1].row.op, RowChangeOp::Delete);
    assert!(page.changes[1].row.row.is_none());
    assert!(page.result.is_none());
}

#[test]
fn decode_reads_a_lazy_manifest_and_refuses_one_carrying_history() {
    let lazy = merge(&json!({
        "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
        "epoch": 2, "lazy": true,
    }))
    .unwrap();
    assert!(lazy.lazy);
    assert!(lazy.latest_cursor.is_none());
    assert!(merge(&json!({
        "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
        "epoch": 2, "lazy": true, "latestCursor": "cursor-9",
    }))
    .is_err());
}

#[test]
fn decode_reads_the_recent_window_up_to_the_latest_cursor() {
    let effect = |id: &str, cursor: &str| json!({ "effectId": id, "cursor": cursor, "bytes": { "$bytes": "AQ==" }, "hash": "h" });
    let entry = |after: JsonValue, effects: Vec<JsonValue>| {
        json!({
            "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
            "epoch": 2, "latestCursor": "cursor-9",
            "recent": { "after": after, "effects": effects },
        })
    };
    let recent = merge(&entry(
        json!("cursor-7"),
        vec![effect("e8", "cursor-8"), effect("e9", "cursor-9")],
    ))
    .unwrap()
    .recent
    .unwrap();
    assert_eq!(recent.after.as_deref(), Some("cursor-7"));
    assert_eq!(recent.effects.len(), 2);
    assert!(
        merge(&entry(json!(null), vec![effect("e8", "cursor-8")])).is_err(),
        "a window that stops short of the latest cursor is not a window"
    );
    assert!(merge(&entry(json!(""), vec![effect("e9", "cursor-9")])).is_err());
    assert!(merge(&entry(json!(null), vec![effect("", "cursor-9")])).is_err());
    // The effects one commit applied share its cursor: the deployment orders a field's log
    // by commit timestamp, so a window may hold equal consecutive cursors.
    let shared = merge(&entry(
        json!("cursor-7"),
        vec![effect("e8", "cursor-9"), effect("e9", "cursor-9")],
    ))
    .unwrap()
    .recent
    .unwrap();
    assert_eq!(shared.effects.len(), 2);
}

#[test]
fn decode_reads_a_merge_change_and_its_checkpoint_manifest() {
    let merge = merge(&json!({
        "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
        "epoch": 2, "latestCursor": "cursor-9",
        "checkpoint": { "id": "ready-1", "epoch": 2, "throughCursor": "cursor-8", "bytes": 2, "hash": "checkpoint-hash" },
    }))
    .unwrap();
    assert_eq!(
        (merge.table.as_str(), merge.id.as_str()),
        ("documents", "d1")
    );
    assert_eq!(merge.kind, MergeFieldKind::Text);
    assert_eq!(merge.epoch, 2);
    assert_eq!(
        merge.checkpoint,
        Some(PullCheckpoint {
            id: "ready-1".to_owned(),
            epoch: 2,
            through_cursor: Some("cursor-8".to_owned()),
            bytes: 2,
            hash: "checkpoint-hash".to_owned(),
        })
    );
    assert_eq!(merge.latest_cursor.as_deref(), Some("cursor-9"));
}

#[test]
fn decode_rejects_a_malformed_checkpoint_manifest_or_cursor() {
    let entry = |checkpoint: JsonValue, cursor: JsonValue| {
        json!({
            "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
            "epoch": 2, "latestCursor": cursor, "checkpoint": checkpoint,
        })
    };
    let manifest = json!({ "id": "ready-1", "epoch": 2, "throughCursor": "cursor-8", "bytes": 2, "hash": "h" });
    assert!(merge(&entry(manifest.clone(), json!("cursor-9"))).is_ok());
    assert!(merge(&entry(manifest.clone(), json!(""))).is_err());
    let mut no_epoch = manifest.clone();
    no_epoch.as_object_mut().unwrap().remove("epoch");
    assert!(merge(&entry(no_epoch, json!("cursor-9"))).is_err());
    let mut fractional = manifest;
    fractional["bytes"] = json!(1.5);
    assert!(merge(&entry(fractional, json!("cursor-9"))).is_err());
}

#[test]
fn decode_reads_a_bounded_checkpoint_page_and_a_stale_outcome() {
    let value = Value::try_from(json!({
        "checkpoint": { "id": "ready-1", "epoch": 2, "throughCursor": "cursor-8", "bytes": 3, "hash": "whole" },
        "chunks": [{ "ordinal": 0, "bytes": { "$bytes": "AQI=" }, "hash": "chunk" }],
        "effects": [],
        "continueCursor": "cursor:8",
        "isDone": false,
    }))
    .unwrap();
    let page = CheckpointPage::decode(value).unwrap().unwrap();
    assert_eq!(page.checkpoint.id, "ready-1");
    assert_eq!(page.chunks[0].ordinal, 0);
    assert_eq!(page.chunks[0].bytes, vec![1, 2]);
    assert_eq!(page.continue_cursor.as_deref(), Some("cursor:8"));
    assert!(!page.is_done);

    let stale = Value::try_from(json!({ "kind": "stale" })).unwrap();
    assert_eq!(CheckpointPage::decode(stale.clone()).unwrap(), None);
    assert_eq!(CausalPage::decode(stale).unwrap(), None);
    let done =
        Value::try_from(json!({ "effects": [], "continueCursor": null, "isDone": true })).unwrap();
    assert!(CausalPage::decode(done).unwrap().unwrap().is_done);
    let empty =
        Value::try_from(json!({ "effects": [], "continueCursor": "", "isDone": false })).unwrap();
    assert!(CausalPage::decode(empty).is_err());
}

#[test]
fn cursor_request_and_result_keep_the_exact_boundary() {
    let request = cursor_args(
        &runtime(),
        "messages:page",
        &json!({ "paginationOpts": { "cursor": null, "numItems": 1 } }),
        "/paginationOpts/cursor",
        &json!({ "rowId": "hosted-boundary", "values": [{ "field": "_id", "value": "hosted-boundary" }] }),
        Some("hosted-cursor"),
    )
    .unwrap();
    let request = JsonValue::from(Value::Object(request))["request"].clone();
    assert_eq!(request["kind"], "cursor");
    assert!(request["boundary"].is_object());
    assert_eq!(request["cursor"], "hosted-cursor");

    let result =
        Value::try_from(json!({ "found": true, "cursor": "resolved-cursor", "isDone": false }))
            .unwrap();
    assert_eq!(
        CursorPage::decode(result).unwrap(),
        CursorPage {
            found: true,
            cursor: Some("resolved-cursor".to_owned()),
            is_done: false,
        }
    );
}

#[test]
fn decode_reads_the_retained_result_and_its_rows() {
    let result = page(json!({
        "members": [{ "table": "documents", "rowId": "j57" }],
        "changes": [],
        "merge": [],
        "result": { "latest": null, "total": 42 },
        "resultRows": [{ "path": "/latest", "table": "documents", "rowId": "j57" }],
    }))
    .unwrap()
    .result
    .unwrap();
    assert_eq!(result.skeleton, json!({ "latest": null, "total": 42.0 }));
    assert_eq!(
        result.rows,
        vec![PullResultRow {
            path: "/latest".to_owned(),
            table: "documents".to_owned(),
            row_id: "j57".to_owned(),
        }]
    );
    let scalar = page(json!({ "members": [], "changes": [], "merge": [], "result": 42 }))
        .unwrap()
        .result
        .unwrap();
    assert_eq!(scalar.skeleton, json!(42.0));
    assert!(scalar.rows.is_empty());
    let null = page(json!({ "members": [], "changes": [], "merge": [], "result": null }))
        .unwrap()
        .result
        .unwrap();
    assert_eq!(null.skeleton, JsonValue::Null);
}

#[test]
fn decode_rejects_a_result_without_membership() {
    assert!(page(json!({ "changes": [], "merge": [] }))
        .unwrap_err()
        .to_string()
        .contains("members"));
}

#[test]
fn decode_allows_a_merge_cursor_without_a_checkpoint() {
    let merge = merge(&json!({
        "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
        "epoch": 0, "latestCursor": "cursor-1",
    }))
    .unwrap();
    assert_eq!(merge.latest_cursor.as_deref(), Some("cursor-1"));
    assert!(merge.checkpoint.is_none());
}
