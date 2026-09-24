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
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
}

/// Counts what this thread allocates, so the gate reads the work a read did, not the time a
/// loaded machine gave it.
struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS
            .try_with(|count| count.set(count.get() + 1))
            .unwrap_or_default();
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS
            .try_with(|count| count.set(count.get() + 1))
            .unwrap_or_default();
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const AT: FieldAt<'static> = FieldAt::new("lists", "list-1", "body");

fn store(name: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path(name)
            .to_str()
            .expect("temporary path is UTF-8"),
        "",
        "",
    )
    .expect("open");
    store
        .setup(&StoreSchema {
            hash: "8".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                name: "lists".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Doc,
                    optional: false,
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
            table: "lists".to_owned(),
            local_id: "list-1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-list-1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("row mapping");
    store
}

fn author(store: &EmbeddedStore, commands: Value, result: Value, mutation: &str) -> Value {
    let executed = store
        .merge()
        .author()
        .execute(
            MergeFieldAuthorRequest {
                table: "lists".to_owned(),
                row_id: "list-1".to_owned(),
                field: "body".to_owned(),
                kind: MergeFieldKind::Doc,
            },
            MergeAuthorPlan::from_json(
                &json!({ "commands": commands, "result": result }).to_string(),
            )
            .expect("plan"),
        )
        .expect("author");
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
                    name: "lists:apply".to_owned(),
                },
                "null",
                true,
                None,
            ),
        )
        .expect("commit");
    executed.result
}

/// A doc whose `list` is a sequence of `size` elements, each appended at the end.
fn list_of(name: &str, size: usize) -> (EmbeddedStore, Value) {
    let store = store(name);
    let list = author(
        &store,
        json!([
            {"type": "containerCreate", "slot": 0, "kind": "sequence"},
            {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "list",
             "value": {"type": "container", "kind": "sequence",
                       "ref": {"type": "slot", "slot": 0, "output": "container"}}},
        ]),
        json!({"type": "slot", "slot": 0, "output": "container"}),
        "create",
    );
    let mut written = 0;
    while written < size {
        let batch = (size - written).min(250);
        let commands = (0..batch)
            .map(|at| {
                json!({
                    "type": "sequenceInsert",
                    "slot": at,
                    "target": {"type": "external", "token": list},
                    "anchor": {"type": "end"},
                    "value": {"type": "string", "value": format!("e{}", written + at)},
                })
            })
            .collect::<Vec<_>>();
        author(
            &store,
            Value::Array(commands),
            json!({"type": "null"}),
            &format!("fill{written}"),
        );
        written += batch;
    }
    (store, list)
}

fn read(store: &EmbeddedStore, list: &Value, method: &str, args: Value) -> Value {
    let result = store
        .merge()
        .materialized()
        .read(
            &AT,
            MergeMaterializedReadRequest::from_json(
                &json!({
                    "address": {"kind": "sequence", "ref": {"id": list, "kind": "sequence"}},
                    "method": method,
                    "args": args,
                })
                .to_string(),
            )
            .expect("request"),
        )
        .expect("read")
        .expect("field");
    serde_json::from_str(&result.into_json()).expect("json")
}

/// After each one-element edit, a list view captures the position halfway down and reads the one
/// item there: the median microseconds of that first read.
fn first_read_after_an_edit(size: usize) -> u64 {
    let (store, list) = list_of(&format!("sequence-read-{size}.db"), size);
    let mut samples = Vec::new();
    for step in 0..9 {
        author(
            &store,
            json!([{
                "type": "sequenceInsert",
                "slot": 0,
                "target": {"type": "external", "token": list},
                "anchor": {"type": "start"},
                "value": {"type": "string", "value": format!("edit{step}")},
            }]),
            json!({"type": "null"}),
            &format!("edit{step}"),
        );
        let started = ALLOCATIONS.with(Cell::get);
        let position = read(
            &store,
            &list,
            "position.capture",
            json!({"index": (size / 2).to_string(), "affinity": "right"}),
        );
        let page = read(
            &store,
            &list,
            "list",
            json!({"position": position, "paginationOpts": {"numItems": 1, "cursor": null}}),
        );
        samples.push(ALLOCATIONS.with(Cell::get) - started);
        let item = &page["page"][0]["value"];
        assert_eq!(
            item,
            &json!({"type": "string", "value": format!("e{}", size / 2 - step - 1)}),
            "the captured position reads the element it was taken before"
        );
    }
    samples.sort_unstable();
    samples[samples.len() / 2]
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release-only: filling a 32k list authors against the whole sequence each batch"
)]
fn the_first_read_after_an_edit_costs_the_same_in_a_sixteen_times_longer_list() {
    let small = first_read_after_an_edit(2_000);
    let large = first_read_after_an_edit(32_000);
    println!(
        "cost matrix: first capture + one-item page after an edit sequence n=2000 allocations={small} | n=32000 allocations={large}"
    );
    assert!(
        large < small * 4,
        "reading a list after an edit grew with the list: {small} allocations at 2k, {large} at 32k"
    );
}
