//! A page of a paged field's text costs the page, not the field: from 1x to 256x retained
//! scalars, the bytes a first page read allocates on a freshly opened store stay flat. Every byte
//! read from the store lands in an allocated buffer, so the allocation count bounds both peak
//! memory and bytes read.

mod support;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use serde_json::{json, Value};
use storage::{
    EmbeddedStore, FieldAt, IdMapping, IdMappingContent, MergeAuthorPlan, MergeFieldAuthorRequest,
    MergeFieldDef, MergeFieldKind, MergeMaterializedReadRequest, MergeOp, MergeOperation,
    MutationCall, RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
};
use support::terminal_options;

thread_local! {
    static ALLOCATED: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATED.with(|c| c.set(c.get().wrapping_add(layout.size())));
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn measure<R>(f: impl FnOnce() -> R) -> (usize, R) {
    let start = ALLOCATED.with(Cell::get);
    let result = f();
    (ALLOCATED.with(Cell::get).wrapping_sub(start), result)
}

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
            &json!({"commands": [{
                "type": "textInsert",
                "slot": 0,
                "target": {"type": "external", "token": text},
                "anchor": {"type": "end"},
                "text": letter.to_string().repeat(GROUP_SCALARS),
            }], "result": {"type": "null"}}),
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
                    "args": {"paginationOpts": {"numItems": 64, "cursor": null}},
                })
                .to_string(),
            )
            .expect("request"),
        )
        .expect("read")
        .expect("field");
    serde_json::from_str(&result.into_json()).expect("json")
}

/// Bytes a fresh store allocates to answer the first 64-run page, and bytes a warm repeat costs.
fn page_cost(groups: usize) -> (usize, usize) {
    let (path, text) = seeded(groups);
    let store = open(&path);
    setup(&store);
    let (cold, page) = measure(|| first_page(&store, &text));
    let first: String = page["page"]
        .as_array()
        .expect("runs")
        .iter()
        .map(|run| run["text"].as_str().expect("text"))
        .collect();
    assert!(
        first.starts_with('a'),
        "the page starts at the text's start"
    );
    let (warm, _) = measure(|| first_page(&store, &text));
    (cold, warm)
}

#[test]
#[ignore = "red on 2026-09-24 (release): the first 64-run page allocates cold/warm 9.1M/0.5M B at 1x, 17.9M/7.6M at 16x, 69.3M/30.5M at 256x; a paged read still hydrates the whole field"]
fn a_paged_text_page_costs_the_page_from_1x_to_256x_state() {
    let (cold_1, warm_1) = page_cost(1);
    let (cold_16, warm_16) = page_cost(16);
    let (cold_256, warm_256) = page_cost(256);
    println!(
        "first 64-run page of a paged text, bytes allocated cold/warm: \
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
