//! A page of a paged field's text costs the page, not the field: from 1x to 256x retained
//! scalars, the bytes a first page read allocates on a freshly opened store stay flat. Each group
//! marks its own run, so the first run is the same 4,096 scalars at every size. Every byte read
//! from the store lands in an allocated buffer, so the allocation count bounds both peak memory
//! and bytes read.

use crate::support;

use serde_json::{json, Value};
use storage::{
    EmbeddedStore, FieldAt, IdMapping, IdMappingContent, MergeAuthorPlan, MergeFieldAuthorRequest,
    MergeFieldDef, MergeFieldKind, MergeMaterializedReadRequest, MergeOp, MergeOperation,
    MutationCall, RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
};
use support::terminal_options;

use crate::HEAP;

const AT: FieldAt<'static> = FieldAt::new("notes", "n1", "body");
const GROUP_SCALARS: usize = 4_096;

fn open(path: &str) -> EmbeddedStore {
    EmbeddedStore::open(path, "", "").expect("open")
}

fn setup(store: &EmbeddedStore) {
    store
        .setup(&StoreSchema {
            hash: "9".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                name: "notes".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Doc,
                    optional: false,
                    projection: None,
                    paged: true,
                    member: None,
                }],
                local_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
            }],
        })
        .expect("setup");
    store
        .id()
        .write(&IdMapping {
            table: "notes".to_owned(),
            local_id: "n1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-n1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("row mapping");
}

fn author(store: &EmbeddedStore, plan: &Value, mutation: &str) -> Value {
    let executed = store
        .merge()
        .author()
        .execute(
            MergeFieldAuthorRequest {
                table: "notes".to_owned(),
                row_id: "n1".to_owned(),
                field: "body".to_owned(),
                kind: MergeFieldKind::Doc,
            },
            MergeAuthorPlan::from_json(&plan.to_string()).expect("plan"),
        )
        .expect("author");
    let applied = store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: "n1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::FieldMerge {
                        update: executed.update,
                    },
                }],
                ..WriteBatch::default()
            },
            &terminal_options(
                MutationCall {
                    args: "{}".to_owned(),
                    mutation_id: mutation.to_owned(),
                    name: "notes:apply".to_owned(),
                },
                "null",
                true,
                None,
            ),
        )
        .expect("commit");
    assert!(applied.merge_ops.iter().all(|op| op.paged));
    executed.result
}

/// A store whose paged body holds one text of `groups` × `GROUP_SCALARS` scalars.
fn seeded(groups: usize) -> (String, Value) {
    let path = storage::testkit::Scratch::path(&format!("rs_paged_read_{groups}.db"))
        .to_str()
        .expect("temporary path is UTF-8")
        .to_owned();
    let store = open(&path);
    setup(&store);
    let text = author(
        &store,
        &json!({"commands": [
            {"type": "containerCreate", "slot": 0, "kind": "text"},
            {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "text",
             "value": {"type": "container", "kind": "text",
                       "ref": {"type": "slot", "slot": 0, "output": "container"}}},
        ], "result": {"type": "slot", "slot": 0, "output": "container"}}),
        "create",
    );
    for group in 0..groups {
        let letter = char::from(b'a' + u8::try_from(group % 26).expect("letter"));
        author(
            &store,
            &json!({"commands": [
                {"type": "textInsert", "slot": 0, "target": {"type": "external", "token": text},
                 "anchor": {"type": "end"}, "text": letter.to_string().repeat(GROUP_SCALARS)},
                {"type": "textMarkAssign", "slot": 1, "target": {"type": "external", "token": text},
                 "scalars": [{"ref": {"type": "slot", "slot": 0, "output": "scalar", "scalarOffset": 0},
                              "count": GROUP_SCALARS}],
                 "key": "group", "value": {"type": "integer", "value": group.to_string()},
                 "affinity": {"start": "fixed", "end": "fixed"}},
            ], "result": {"type": "null"}}),
            &format!("fill{group}"),
        );
    }
    drop(store);
    (path, text)
}

fn first_page(store: &EmbeddedStore, text: &Value) -> Value {
    let result = store
        .merge()
        .materialized()
        .read(
            &AT,
            MergeMaterializedReadRequest::from_json(
                &json!({
                    "address": {"kind": "text", "ref": {"id": text, "kind": "text"}},
                    "method": "list",
                    "args": {"paginationOpts": {"numItems": 1, "cursor": null}},
                })
                .to_string(),
            )
            .expect("request"),
        )
        .expect("read")
        .expect("field");
    serde_json::from_str(&result.into_json()).expect("json")
}

/// Bytes a fresh store allocates to answer the first one-run page, and bytes a warm repeat costs.
fn page_cost(groups: usize) -> (u64, u64) {
    let (path, text) = seeded(groups);
    let store = open(&path);
    setup(&store);
    let (cold, page) = HEAP.measure(|| first_page(&store, &text));
    let first: String = page["page"]
        .as_array()
        .expect("runs")
        .iter()
        .map(|run| run["text"].as_str().expect("text"))
        .collect();
    assert_eq!(
        first,
        "a".repeat(GROUP_SCALARS),
        "the page is the first group's run"
    );
    let (warm, _) = HEAP.measure(|| first_page(&store, &text));
    (cold.allocated, warm.allocated)
}

#[test]
fn a_paged_text_page_costs_the_page_from_1x_to_256x_state() {
    let (cold_1, warm_1) = page_cost(1);
    let (cold_16, warm_16) = page_cost(16);
    let (cold_256, warm_256) = page_cost(256);
    println!(
        "first one-run page of a paged text, bytes allocated cold/warm: \
         1x={cold_1}/{warm_1} 16x={cold_16}/{warm_16} 256x={cold_256}/{warm_256}"
    );
    for (label, small, large) in [
        ("cold 16x", cold_1, cold_16),
        ("cold 256x", cold_1, cold_256),
        ("warm 16x", warm_1, warm_16),
        ("warm 256x", warm_1, warm_256),
    ] {
        assert!(
            large <= small.saturating_mul(4) + 64 * 1024,
            "{label}: a page read grew with the field: {large} B vs {small} B at 1x"
        );
    }
}
