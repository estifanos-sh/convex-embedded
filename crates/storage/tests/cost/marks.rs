//! A rich text renders at the cost of what it shows (AGENTS.md, "Read cost laws"): its row read
//! at 1x and 10x the history — earlier rounds of marked text, retracted whole — allocates the same
//! bytes and blocks within a constant, since every round leaves the same visible text and marks.

use crate::support;

use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{json, Value};
use storage::{
    ColValue, DocWrite, EmbeddedStore, IdMapping, IdMappingContent, MergeAuthorPlan,
    MergeFieldAuthorRequest, MergeFieldDef, MergeFieldKind, MergeOp, MergeOperation, MutationCall,
    RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
};
use support::terminal_options;

use crate::HEAP;

const SCALARS: u32 = 256;
const MARKS: u32 = 8;

fn store(name: &str) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(name);
    let store =
        EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "").expect("open");
    store
        .setup(&StoreSchema {
            hash: "d".repeat(64),
            setup_hash: String::new(),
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
                    shape: Some(json!({"kind": "text", "marks": true})),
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
                    args: "{}".to_owned(),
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
            MergeAuthorPlan::from_json(
                &json!({"commands": commands, "result": result}).to_string(),
            )
            .expect("plan"),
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
                    operation: MergeOperation::FieldMerge {
                        update: executed.update,
                    },
                }],
                ..WriteBatch::default()
            },
            &terminal_options(
                MutationCall {
                    args: "{}".to_owned(),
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

/// One round: `SCALARS` scalars at the end, `MARKS` marks over runs of them, and, unless it is
/// the last, the whole round retracted again.
fn round(store: &EmbeddedStore, last: bool) {
    let insert = author(
        store,
        &json!([{"type": "textInsert", "slot": 0, "target": {"type": "root"},
                "anchor": {"type": "end"}, "text": "x".repeat(SCALARS as usize)}]),
        &json!({"type": "slot", "slot": 0, "output": "operation"}),
    );
    let span = SCALARS / MARKS;
    let marks: Vec<Value> = (0..MARKS)
        .map(|index| {
            json!({"type": "textMarkAssign", "slot": index, "target": {"type": "root"},
                   "scalars": [run(&insert, index * span, span / 2)],
                   "key": if index % 2 == 0 { "bold" } else { "italic" },
                   "value": {"type": "boolean", "value": true},
                   "affinity": {"start": "fixed", "end": "fixed"}})
        })
        .collect();
    author(store, &Value::Array(marks), &json!({"type": "null"}));
    if !last {
        author(
            store,
            &json!([{"type": "textRetract", "slot": 0, "target": {"type": "root"},
                    "scalars": [run(&insert, 0, SCALARS)]}]),
            &json!({"type": "null"}),
        );
    }
}

/// The row as a query reads it, and the bytes and blocks rendering it allocated, warm.
fn render(rounds: usize) -> (Value, u64, u64) {
    let store = store(&format!("marks-render-{rounds}.db"));
    for index in 0..rounds {
        round(&store, index + 1 == rounds);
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
    (row["content"].clone(), usage.allocated, usage.blocks)
}

#[test]
fn a_rich_text_renders_its_marks_at_the_cost_of_what_it_shows_at_1x_and_10x_history() {
    let (one, bytes, blocks) = render(1);
    let (ten, grown_bytes, grown_blocks) = render(10);
    assert_eq!(
        one, ten,
        "every round leaves the same visible text and marks"
    );
    assert_eq!(one["marks"].as_array().map(Vec::len), Some(MARKS as usize));
    eprintln!("MARK_RENDER x1={bytes}B/{blocks} x10={grown_bytes}B/{grown_blocks}");
    assert!(
        grown_bytes <= bytes + bytes / 4 + 16 * 1024 && grown_blocks <= blocks + blocks / 4 + 64,
        "rendering grew with the history: {bytes} B in {blocks} blocks, then {grown_bytes} B in \
         {grown_blocks}"
    );
}
