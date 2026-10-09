use remote::{pull::*, RemoteResult};
use serde_json::{json, Value as JsonValue};
use storage::{MergeFieldKind, RowChangeOp};

fn page(value: JsonValue) -> RemoteResult<PullPage> {
    PullPage::decode(remote::sync::decode(value).unwrap())
}

fn merge(entry: &JsonValue) -> RemoteResult<PullMerge> {
    page(json!({ "members": [], "files": [], "changes": [], "merge": [entry] }))
        .map(|page| page.merge.into_iter().next().unwrap())
}

#[test]
fn decode_reads_snapshot_page() {
    let page = page(json!({
        "members": [{ "table": "messages", "rowId": "m1" }],
        "files": [],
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
        page.changes[0].row.row,
        Some(storage::json::parse(r#"{"text":"hi","_id":"m1","_creationTime":3.0}"#).unwrap())
    );
    assert_eq!(page.changes[1].row.op, RowChangeOp::Delete);
    assert!(page.changes[1].row.row.is_none());
    assert!(page.result.is_none());
}

#[test]
fn decode_reads_a_lazy_manifest_and_refuses_one_carrying_history() {
    let lazy = merge(&json!({
        "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
        "lazy": true,
    }))
    .unwrap();
    assert!(lazy.lazy);
    assert!(lazy.latest_cursor.is_none());
    assert!(merge(&json!({
        "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
        "lazy": true, "latestCursor": "cursor-9",
    }))
    .is_err());
}

#[test]
fn decode_reads_a_merge_manifest_and_refuses_a_malformed_cursor() {
    let entry = |cursor: JsonValue| {
        json!({
            "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
            "latestCursor": cursor,
        })
    };
    let read = merge(&entry(json!("cursor-9"))).unwrap();
    assert_eq!((read.table.as_str(), read.id.as_str()), ("documents", "d1"));
    assert_eq!(read.kind, MergeFieldKind::Text);
    assert_eq!(read.latest_cursor.as_deref(), Some("cursor-9"));
    assert!(merge(&entry(json!(""))).is_err());
    assert!(
        merge(&json!({
            "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
            "latestCursor": "cursor-9",
            "checkpoint": { "id": "ready-1", "throughCursor": "cursor-8", "bytes": 2, "hash": "h" },
        }))
        .is_err(),
        "a manifest names no checkpoint: a causal answer offers it"
    );
}

#[test]
fn decode_reads_a_bounded_checkpoint_page_and_a_stale_outcome() {
    let value = remote::sync::decode(json!({
        "checkpoint": { "id": "ready-1", "throughCursor": "cursor-8", "bytes": 3, "hash": "whole" },
        "chunks": [{ "ordinal": 0, "bytes": { "$bytes": "AQI=" }, "hash": "chunk" }],
        "effects": [],
        "continueCursor": "cursor:8",
        "isDone": false,
    }))
    .unwrap();
    let CheckpointAnswer::Page(page) = CheckpointAnswer::decode(value).unwrap() else {
        panic!("a page decodes as a page");
    };
    assert_eq!(page.checkpoint.id, "ready-1");
    assert_eq!(page.chunks[0].ordinal, 0);
    assert_eq!(page.chunks[0].bytes, vec![1, 2]);
    assert_eq!(page.continue_cursor.as_deref(), Some("cursor:8"));
    assert!(!page.is_done);

    let stale = remote::sync::decode(json!({ "kind": "stale" })).unwrap();
    assert!(matches!(
        CheckpointAnswer::decode(stale).unwrap(),
        CheckpointAnswer::Stale(None)
    ));
    let moved = remote::sync::decode(json!({
        "kind": "stale",
        "checkpoint": { "id": "ready-2", "throughCursor": "cursor-9", "bytes": 4, "hash": "h" },
    }))
    .unwrap();
    assert!(matches!(
        CheckpointAnswer::decode(moved).unwrap(),
        CheckpointAnswer::Stale(Some(newest)) if newest.id == "ready-2"
    ));
    assert!(matches!(
        causal(&json!({ "kind": "stale" })).unwrap(),
        CausalAnswer::Stale(None)
    ));
    let offered =
        json!({ "id": "ready-1", "throughCursor": "cursor-8", "bytes": 3, "hash": "whole" });
    assert!(matches!(
        causal(&json!({ "kind": "stale", "checkpoint": offered })).unwrap(),
        CausalAnswer::Stale(Some(PullCheckpoint { bytes: 3, .. }))
    ));
    let CausalAnswer::Page(done) = causal(
        &json!({ "effects": [], "continueCursor": null, "isDone": true, "checkpoint": offered }),
    )
    .unwrap() else {
        panic!("a page decodes as a page");
    };
    assert!(done.is_done && done.checkpoint.is_some());
    assert!(causal(&json!({ "effects": [], "continueCursor": "", "isDone": false })).is_err());
    let batch =
        remote::sync::decode(json!({ "answers": [{ "kind": "stale" }, { "kind": "stale" }] }))
            .unwrap();
    assert_eq!(CausalAnswer::decode_batch(batch).unwrap().len(), 2);
    let unknown = remote::sync::decode(json!({ "answers": [], "more": true })).unwrap();
    assert!(CausalAnswer::decode_batch(unknown).is_err());
}

/// One field's answer, decoded as a batched causal read carries it.
fn causal(answer: &JsonValue) -> RemoteResult<CausalAnswer> {
    let batch = remote::sync::decode(json!({ "answers": [answer] })).unwrap();
    Ok(CausalAnswer::decode_batch(batch)?.remove(0))
}

#[test]
fn decode_reads_the_retained_result_and_its_rows() {
    let result = page(json!({
        "members": [{ "table": "documents", "rowId": "j57" }],
        "files": [],
        "changes": [],
        "merge": [],
        "result": { "latest": null, "total": 42 },
        "resultRows": [{ "path": "/latest", "table": "documents", "rowId": "j57" }],
    }))
    .unwrap()
    .result
    .unwrap();
    assert_eq!(
        result.skeleton,
        remote::sync::decode(json!({ "latest": null, "total": 42.0 })).unwrap()
    );
    assert_eq!(
        result.rows,
        vec![PullResultRow {
            path: "/latest".to_owned(),
            table: "documents".to_owned(),
            row_id: "j57".to_owned(),
        }]
    );
    let scalar =
        page(json!({ "members": [], "files": [], "changes": [], "merge": [], "result": 42 }))
            .unwrap()
            .result
            .unwrap();
    assert_eq!(scalar.skeleton, remote::sync::Value::Float64(42.0));
    assert_eq!(scalar.rows, []);
    let null =
        page(json!({ "members": [], "files": [], "changes": [], "merge": [], "result": null }))
            .unwrap()
            .result
            .unwrap();
    assert_eq!(null.skeleton, remote::sync::Value::Null);
}

#[test]
fn decode_rejects_a_result_without_membership() {
    assert!(page(json!({ "files": [], "changes": [], "merge": [] }))
        .unwrap_err()
        .to_string()
        .contains("members"));
}

#[test]
fn decode_allows_a_merge_cursor_without_a_checkpoint() {
    let merge = merge(&json!({
        "table": "documents", "rowId": "d1", "field": "body", "kind": "text", "lineage": "1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c",
        "latestCursor": "cursor-1",
    }))
    .unwrap();
    assert_eq!(merge.latest_cursor.as_deref(), Some("cursor-1"));
}
