//! A mark `assign({ basis })` resolves a mark conflict only while every scalar it names still has
//! exactly the maximal set the basis sealed.

mod support;

use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{json, Value};
use storage::{
    EmbeddedStore, FieldAt, IdMapping, IdMappingContent, MergeAuthorPlan, MergeFieldAuthorRequest,
    MergeFieldDef, MergeFieldKind, MergeMaterializedReadRequest, MergeOp, MergeOperation,
    MutationCall, RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
};
use support::terminal_options;

const AT: FieldAt<'static> = FieldAt::new("notes", "note-1", "body");

fn store(name: &str) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(name);
    let store =
        EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "").expect("open");
    store
        .setup(&StoreSchema {
            hash: "7".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                name: "notes".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Doc,
                    optional: false,
                    paged: false,
                    projection: None,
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
            local_id: "note-1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-note-1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("row mapping");
    store
}

fn request() -> MergeFieldAuthorRequest {
    MergeFieldAuthorRequest {
        table: "notes".to_owned(),
        row_id: "note-1".to_owned(),
        field: "body".to_owned(),
        kind: MergeFieldKind::Doc,
    }
}

fn plan(mut value: Value) -> MergeAuthorPlan {
    if value.get("result").is_none() {
        value["result"] = json!({"type": "null"});
    }
    MergeAuthorPlan::from_json(&value.to_string()).expect("plan")
}

fn commit(store: &EmbeddedStore, update: Vec<u8>, mutation_id: &str) {
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: "note-1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::FieldMerge { update },
                }],
                ..WriteBatch::default()
            },
            &terminal_options(
                MutationCall {
                    args: "{}".to_owned(),
                    mutation_id: mutation_id.to_owned(),
                    name: "notes:applyNativeGroup".to_owned(),
                },
                "null",
                true,
                None,
            ),
        )
        .expect("commit");
}

fn author(store: &EmbeddedStore, commands: Value, result: Value) -> Result<Value, String> {
    let executed = store
        .merge()
        .author()
        .execute(
            request(),
            plan(if result.is_null() {
                json!({ "commands": commands })
            } else {
                json!({"commands": commands, "result": result})
            }),
        )
        .map_err(|error| error.to_string())?;
    static MUTATIONS: AtomicUsize = AtomicUsize::new(0);
    let mutation = MUTATIONS.fetch_add(1, Ordering::Relaxed);
    commit(store, executed.update, &format!("mutation-{mutation}"));
    Ok(executed.result)
}

/// A text in the doc's `text` key holding "abcd": the text's token and its insertion's.
fn text(store: &EmbeddedStore) -> (Value, Value) {
    let text = author(
        store,
        json!([
            {"type": "containerCreate", "slot": 0, "kind": "text"},
            {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "text",
             "value": {"type": "container", "kind": "text", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
        ]),
        json!({"type": "slot", "slot": 0, "output": "container"}),
    )
    .expect("create text");
    let insert = author(
        store,
        json!([{
            "type": "textInsert",
            "slot": 0,
            "target": {"type": "external", "token": text},
            "anchor": {"type": "end"},
            "text": "abcd",
        }]),
        json!({"type": "slot", "slot": 0, "output": "operation"}),
    )
    .expect("insert");
    (text, insert)
}

fn run(insert: &Value, offset: u16, count: u32) -> Value {
    json!({"ref": {"type": "externalScalar", "selector": {"operationId": insert, "scalarOffset": offset}}, "count": count})
}

fn mark(text: &Value, runs: Vec<Value>, value: bool, basis: Option<&str>) -> Value {
    let mut command = json!({
        "type": "textMarkAssign",
        "slot": 0,
        "target": {"type": "external", "token": text},
        "scalars": runs,
        "key": "bold",
        "value": {"type": "boolean", "value": value},
        "affinity": {"start": "fixed", "end": "fixed"},
    });
    if let Some(basis) = basis {
        command["basis"] = json!(basis);
    }
    json!([command])
}

fn basis(store: &EmbeddedStore, text: &Value, insert: &Value, offset: u16) -> String {
    let result = store
        .merge()
        .materialized()
        .read(
            &AT,
            MergeMaterializedReadRequest::from_json(
                &json!({
                    "address": {"kind": "text", "ref": {"id": text, "kind": "text"}},
                    "method": "operation.list",
                    "args": {
                        "scalarId": {"operationId": insert, "scalarOffset": offset},
                        "key": "bold",
                        "maximal": true,
                        "paginationOpts": {"numItems": 64, "cursor": null},
                    },
                })
                .to_string(),
            )
            .expect("request"),
        )
        .expect("read")
        .expect("field");
    let page: Value = serde_json::from_str(&result.into_json()).expect("json");
    page["basis"].as_str().expect("basis").to_owned()
}

#[test]
fn a_mark_resolution_holds_only_on_scalars_whose_maximal_set_its_basis_still_names() {
    let store = store("mark-resolution.db");
    let (text, insert) = text(&store);
    author(
        &store,
        mark(&text, vec![run(&insert, 0, 4)], true, None),
        Value::Null,
    )
    .expect("wide mark");
    author(
        &store,
        mark(&text, vec![run(&insert, 1, 2)], false, None),
        Value::Null,
    )
    .expect("narrow mark");
    let read = basis(&store, &text, &insert, 1);
    assert_eq!(read, basis(&store, &text, &insert, 2));
    assert_ne!(read, basis(&store, &text, &insert, 0));

    let refused = author(
        &store,
        mark(&text, vec![run(&insert, 0, 2)], true, Some(&read)),
        Value::Null,
    )
    .expect_err("a scalar with another conflict refuses the basis");
    assert!(refused.contains("basis"), "{refused}");

    author(
        &store,
        mark(&text, vec![run(&insert, 1, 2)], true, Some(&read)),
        Value::Null,
    )
    .expect("the resolution holds on every scalar it names");
    assert_ne!(basis(&store, &text, &insert, 1), read);

    let stale = author(
        &store,
        mark(&text, vec![run(&insert, 1, 1)], false, Some(&read)),
        Value::Null,
    )
    .expect_err("a basis the resolution moved on from is stale");
    assert!(stale.contains("basis"), "{stale}");
}

#[test]
fn a_mark_basis_observes_existing_scalars_only() {
    let store = store("mark-basis-scalars.db");
    let (text, insert) = text(&store);
    author(
        &store,
        mark(&text, vec![run(&insert, 0, 4)], true, None),
        Value::Null,
    )
    .expect("mark");
    let read = basis(&store, &text, &insert, 0);
    let inserted = author(
        &store,
        json!([
            {"type": "textInsert", "slot": 0, "target": {"type": "external", "token": text},
             "anchor": {"type": "end"}, "text": "e"},
            {"type": "textMarkAssign", "slot": 1, "target": {"type": "external", "token": text},
             "scalars": [{"ref": {"type": "slot", "slot": 0, "output": "scalar", "scalarOffset": 0}, "count": 1}],
             "key": "bold", "value": {"type": "boolean", "value": false},
             "affinity": {"start": "fixed", "end": "fixed"}, "basis": read},
        ]),
        Value::Null,
    )
    .expect_err("a basis never observes a scalar its own plan inserts");
    assert!(inserted.contains("existing scalars"), "{inserted}");
    for (offset, count) in [(0, 0), (u16::MAX, 2)] {
        let leaves = author(
            &store,
            mark(&text, vec![run(&insert, offset, count)], true, Some(&read)),
            Value::Null,
        )
        .expect_err("a run with no scalar, or past an insertion's reach, names nothing");
        assert!(leaves.contains("leaves its insert"), "{leaves}");
    }
    author(
        &store,
        mark(&text, vec![run(&insert, 0, 4)], false, Some(&read)),
        Value::Null,
    )
    .expect("a basis over every marked scalar holds");
}
