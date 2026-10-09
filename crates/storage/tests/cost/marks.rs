//! A rich text renders at the cost of what it shows (AGENTS.md, "Read cost laws"): its row read
//! allocates in proportion to the marked text it renders, and no more as its history grows —
//! earlier rounds of marked text, each retracted whole.

use crate::support;

use std::sync::atomic::{AtomicUsize, Ordering};

use testkit::{Dimension, Scaling, Shape, Work};

use serde_json::{json, Value};
use storage::{
    ColValue, DocWrite, EmbeddedStore, IdMapping, IdMappingContent, MergeAuthorPlan,
    MergeFieldAuthorRequest, MergeFieldDef, MergeFieldKind, MergeOp, MergeOperation, MutationCall,
    RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
};
use support::terminal_options;

use crate::HEAP;

fn store(name: &str) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(name);
    let store =
        EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "").expect("open");
    store
        .setup(&StoreSchema {
            hash: "d".repeat(64),
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "notes".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "content".to_owned(),
                    kind: MergeFieldKind::Text,
                    optional: false,
                    projection: None,
                    member: None,
                    shape: Some(storage::testkit::validator(
                        json!({"kind": "text", "marks": true}),
                    )),
                }],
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
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "notes".to_owned(),
                    id: "n1".to_owned(),
                    data: storage::testkit::data(r#"{"content":{"text":"","marks":[]}}"#),
                    cols: Vec::<(String, ColValue)>::new(),
                    creation_time: 1.0,
                }],
                ..WriteBatch::default()
            },
            &terminal_options(
                MutationCall {
                    args: storage::json::parse("{}").unwrap(),
                    mutation_id: "seed".to_owned(),
                    name: "notes:apply".to_owned(),
                },
                "null",
                true,
                None,
            ),
        )
        .expect("row");
    store
}

fn author(store: &EmbeddedStore, commands: &Value, result: &Value) -> Value {
    static MUTATIONS: AtomicUsize = AtomicUsize::new(0);
    let plan = json!({"commands": commands, "result": result}).to_string();
    let executed = store
        .merge()
        .author()
        .execute(
            MergeFieldAuthorRequest {
                table: "notes".to_owned(),
                row_id: "n1".to_owned(),
                field: "content".to_owned(),
                kind: MergeFieldKind::Text,
            },
            MergeAuthorPlan::from_json(&plan).expect("plan"),
        )
        .expect("author");
    let mutation = MUTATIONS.fetch_add(1, Ordering::Relaxed);
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: "n1".to_owned(),
                    },
                    field: "content".to_owned(),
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
                    mutation_id: format!("marks-{mutation}"),
                    name: "notes:apply".to_owned(),
                },
                "null",
                true,
                None,
            ),
        )
        .expect("commit");
    executed.result
}

fn run(insert: &Value, offset: u32, count: u32) -> Value {
    json!({"ref": {"type": "externalScalar",
                   "selector": {"operationId": insert, "scalarOffset": offset}},
           "count": count})
}

/// One round: `marks` marks over runs of `span` scalars each at the end, and, unless it is the
/// last, the whole round retracted again.
fn round(store: &EmbeddedStore, marks: u32, span: u32, last: bool) {
    let scalars = marks * span;
    let insert = author(
        store,
        &json!([{"type": "textInsert", "slot": 0, "target": {"type": "root"},
                "anchor": {"type": "end"}, "text": "x".repeat(scalars as usize)}]),
        &json!({"type": "slot", "slot": 0, "output": "operation"}),
    );
    let assigned: Vec<Value> = (0..marks)
        .map(|index| {
            json!({"type": "textMarkAssign", "slot": index, "target": {"type": "root"},
                   "scalars": [run(&insert, index * span, span / 2)],
                   "key": if index % 2 == 0 { "bold" } else { "italic" },
                   "value": {"type": "boolean", "value": true},
                   "affinity": {"start": "fixed", "end": "fixed"}})
        })
        .collect();
    author(store, &Value::Array(assigned), &json!({"type": "null"}));
    if !last {
        author(
            store,
            &json!([{"type": "textRetract", "slot": 0, "target": {"type": "root"},
                    "scalars": [run(&insert, 0, scalars)]}]),
            &json!({"type": "null"}),
        );
    }
}

/// The bytes and blocks rendering the row allocates, warm, after `rounds` rounds of `marks` marks.
fn render(shape: &Shape) -> Work {
    let (rounds, marks, span) = (shape.count("rounds"), shape.get("marks"), shape.get("span"));
    let marks = u32::try_from(marks).expect("marks");
    let span = u32::try_from(span).expect("span");
    let store = store("marks-render.db");
    for index in 0..rounds {
        round(&store, marks, span, index + 1 == rounds);
    }
    let read = || {
        store
            .doc()
            .read_fields("notes", "n1", Some(&["content".to_owned()]))
            .expect("read")
            .expect("row")
    };
    read();
    let (usage, row) = HEAP.measure(read);
    let row: Value = storage::json::encode(&row.document().expect("row"));
    assert_eq!(
        row["content"]["text"].as_str().map(str::len),
        Some((marks * span) as usize),
        "the last round's text renders"
    );
    assert_eq!(
        row["content"]["marks"].as_array().map(Vec::len),
        Some(marks as usize),
        "the last round's marks render"
    );
    Work::new()
        .with("bytes", usage.allocated)
        .with("blocks", usage.blocks)
}

#[test]
fn a_rich_text_renders_its_marks_at_the_cost_of_what_it_shows_as_it_scales() {
    Scaling::new(&[
        Dimension::flat("rounds", 1, 4),
        Dimension::linear("marks", 1, 8),
        Dimension::linear("span", 2, 32),
    ])
    .slack("bytes", 16 * 1024)
    .slack("blocks", 64)
    .run(support::settings(6), render);
}
