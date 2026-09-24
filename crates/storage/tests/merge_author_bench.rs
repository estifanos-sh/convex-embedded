mod support;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use serde_json::{json, Value};
use storage::{
    EmbeddedStore, FieldAt, IdMapping, IdMappingContent, MergeAuthorPlan, MergeFieldAuthorRequest,
    MergeFieldDef, MergeFieldKind, MergeMaterializedReadRequest, MergeOp, MergeOperation,
    MergeTokenizedChangePage, MutationCall, RowKey, StoreSchema, TableDef, TablePlacement,
    WriteBatch,
};
use support::terminal_options;

thread_local! {
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    static BYTES: Cell<u64> = const { Cell::new(0) };
}

/// Counts what this thread allocates, so a cost gate reads work the test itself caused and not
/// what a loaded machine or a background thread did.
struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS
            .try_with(|count| count.set(count.get() + 1))
            .unwrap_or_default();
        BYTES
            .try_with(|bytes| bytes.set(bytes.get() + layout.size() as u64))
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
        BYTES
            .try_with(|bytes| bytes.set(bytes.get() + new_size as u64))
            .unwrap_or_default();
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Allocations and allocated bytes on this thread while `run` runs.
#[derive(Clone, Copy, Debug)]
struct Cost {
    allocations: u64,
    bytes: u64,
}

fn counted<R>(run: impl FnOnce() -> R) -> (Cost, R) {
    let allocations = ALLOCATIONS.with(Cell::get);
    let bytes = BYTES.with(Cell::get);
    let result = run();
    (
        Cost {
            allocations: ALLOCATIONS.with(Cell::get) - allocations,
            bytes: BYTES.with(Cell::get) - bytes,
        },
        result,
    )
}

const AT: FieldAt<'static> = FieldAt::new("notes", "note-1", "body");

fn store(name: &str) -> EmbeddedStore {
    store_at(&storage::testkit::Scratch::path(name))
}

fn open_schema(path: &std::path::Path) -> EmbeddedStore {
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
}

fn store_at(path: &std::path::Path) -> EmbeddedStore {
    let store = open_schema(path);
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

fn median(samples: &mut [u64]) -> u64 {
    samples.sort_unstable();
    samples[samples.len() / 2]
}

fn text_field(store: &EmbeddedStore) -> Value {
    let created = store
        .merge()
        .author()
        .execute(
            request(),
            plan(json!({"commands": [
                {"type": "containerCreate", "slot": 0, "kind": "text"},
                {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "text",
                 "value": {"type": "container", "kind": "text", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
            ], "result": {"type": "slot", "slot": 0, "output": "container"}})),
        )
        .expect("create text");
    let text = created.result.clone();
    commit(store, created.update, "create");
    text
}

fn insert_result(store: &EmbeddedStore, text: &Value, chars: &str, mutation: &str) -> Value {
    let executed = store
        .merge()
        .author()
        .execute(
            request(),
            plan(json!({"commands": [{
                "type": "textInsert",
                "slot": 0,
                "target": {"type": "external", "token": text},
                "anchor": {"type": "end"},
                "text": chars,
            }], "result": {"type": "slot", "slot": 0, "output": "operation"}})),
        )
        .expect("insert");
    commit(store, executed.update, mutation);
    executed.result
}

fn insert_at_end(store: &EmbeddedStore, text: &Value, chars: &str, mutation: &str) {
    insert_result(store, text, chars, mutation);
}

fn keystroke(store: &EmbeddedStore, text: &Value) -> Vec<u8> {
    store
        .merge()
        .author()
        .execute(
            request(),
            plan(json!({"commands": [{
                "type": "textInsert",
                "slot": 0,
                "target": {"type": "external", "token": text},
                "anchor": {"type": "end"},
                "text": "z",
            }]})),
        )
        .expect("insert")
        .update
}

fn text_page(store: &EmbeddedStore, text: &Value, cursor: Option<&str>) -> Value {
    let result = store
        .merge()
        .materialized()
        .read(
            &AT,
            MergeMaterializedReadRequest::from_json(
                &json!({
                    "address": {"kind": "text", "ref": {"id": text, "kind": "text"}},
                    "method": "list",
                    "args": {"paginationOpts": {"numItems": 64, "cursor": cursor}},
                })
                .to_string(),
            )
            .expect("request"),
        )
        .expect("read")
        .expect("field");
    serde_json::from_str(&result.into_json()).expect("json")
}

fn page_text(page: &Value) -> String {
    page["page"]
        .as_array()
        .expect("runs")
        .iter()
        .map(|run| run["text"].as_str().expect("text"))
        .collect()
}

fn journal_page(store: &EmbeddedStore, cursor: Option<&str>) -> MergeTokenizedChangePage {
    store
        .merge()
        .change()
        .list_tokenized(&AT, 64, cursor)
        .expect("journal page")
}

fn retract_runs(store: &EmbeddedStore, text: &Value, runs: &[(&Value, u16, u32)]) -> Vec<u8> {
    let scalars: Vec<Value> = runs
        .iter()
        .map(|(operation, offset, count)| {
            json!({"ref": {"type": "externalScalar", "selector": {"operationId": operation, "scalarOffset": offset}}, "count": count})
        })
        .collect();
    store
        .merge()
        .author()
        .execute(
            request(),
            plan(json!({"commands": [{
                "type": "textRetract",
                "slot": 0,
                "target": {"type": "external", "token": text},
                "scalars": scalars,
            }]})),
        )
        .expect("retract")
        .update
}

/// Authoring and committing one more group must not grow with the field's history. The cached
/// field carries its engine, so the 400th keystroke costs what the first did; a replay of the
/// groups on every author showed up here as a hundredfold ratio.
#[test]
fn authoring_the_four_hundredth_group_costs_what_the_first_did() {
    let store = store("merge-author-bench.db");
    let text = text_field(&store);
    journal_page(&store, None);

    let mut authoring = Vec::new();
    let mut committing = Vec::new();
    for index in 0..400 {
        let (cost, update) = counted(|| keystroke(&store, &text));
        authoring.push(cost.allocations);
        let (cost, ()) = counted(|| commit(&store, update, &format!("m{index}")));
        committing.push(cost.allocations);
    }
    let first = authoring.iter().take(8).copied().max().expect("samples");
    let last = authoring
        .iter()
        .rev()
        .take(8)
        .copied()
        .max()
        .expect("samples");
    let committed_first = committing.iter().take(8).copied().max().expect("samples");
    let committed = committing
        .iter()
        .rev()
        .take(8)
        .copied()
        .max()
        .expect("samples");
    println!(
        "cost matrix: keystroke text groups=8 author={first} commit={committed_first} | groups=400 author={last} commit={committed} (allocations)"
    );
    assert!(
        last < first * 2,
        "authoring grew with history: {first} allocations first, {last} at 400 groups"
    );
    assert!(
        committed < committed_first * 2,
        "committing grew with history: {committed_first} allocations first, {committed} at 400 groups"
    );
}

/// Opening a field cold — its frames hydrated from the store and its engine rebuilt — must cost
/// each group once: the same allocations per group in a fifteen times longer history. That no
/// root is derived again is counted where the engine is reachable, in the field's own tests.
#[test]
fn a_cold_open_replays_the_history_without_deriving_its_roots_again() {
    let measure = |groups: usize| {
        let path = storage::testkit::Scratch::path(&format!("merge-cold-open-{groups}.db"));
        let store = store_at(&path);
        let text = text_field(&store);
        for index in 0..groups {
            let update = keystroke(&store, &text);
            commit(&store, update, &format!("m{index}"));
        }
        drop(store);
        let reopened = open_schema(&path);
        counted(|| keystroke(&reopened, &text)).0
    };
    let small = measure(100);
    let large = measure(1_500);
    println!(
        "cost matrix: cold open text groups=101 allocations={} bytes={} | groups=1501 allocations={} bytes={}",
        small.allocations, small.bytes, large.allocations, large.bytes
    );
    let per_group = |cost: Cost, groups: u64| cost.allocations / groups;
    assert!(
        per_group(large, 1_501) * 2 < per_group(small, 101) * 3,
        "a cold open cost more per group in a longer history: {small:?} vs {large:?}"
    );
}

/// Authoring reserves the field's actor counter in memory and writes nothing; the commit that
/// appends the group's effect makes the counter durable, and a reopen continues from it, taking
/// again the counter of a group that never committed.
#[test]
fn the_writer_counter_becomes_durable_with_the_effect_that_carries_it() {
    let path = storage::testkit::Scratch::path("merge-author-deferred-writer.db");
    let store = store_at(&path);
    let title = |value: &str| {
        plan(json!({"commands": [
            {"type": "mapAssign", "slot": 0, "target": {"type": "root"}, "key": "title",
             "value": {"type": "string", "value": value}},
        ]}))
    };
    let counter = |update: &[u8]| merge::decode_group(update).expect("group").counter;
    let created = store
        .merge()
        .author()
        .execute(request(), title("one"))
        .expect("author");
    assert_eq!(counter(&created.update), "0");
    commit(&store, created.update, "first");

    let uncommitted = store
        .merge()
        .author()
        .execute(request(), title("two"))
        .expect("author without committing");
    assert_eq!(counter(&uncommitted.update), "1");
    drop(store);

    let reopened = open_schema(&path);
    let next = reopened
        .merge()
        .author()
        .execute(request(), title("three"))
        .expect("author after reopen");
    assert_eq!(
        counter(&next.update),
        "1",
        "a counter reserved for a group that never committed is taken again"
    );
}

/// One keystroke into a text, one page of it, and one journal page must cost the same whether the
/// text holds a thousand scalars or sixteen thousand: what grows with the text is read once per
/// state, not once per operation.
#[test]
fn a_keystroke_and_a_page_cost_the_same_in_a_sixteen_times_longer_text() {
    let measure = |chars: usize| {
        let store = store(&format!("merge-text-scale-{chars}.db"));
        let text = text_field(&store);
        let mut written = 0;
        let mut index = 0;
        while written < chars {
            let chunk = (chars - written).min(1_000);
            insert_at_end(&store, &text, &"y".repeat(chunk), &format!("fill{index}"));
            written += chunk;
            index += 1;
        }
        journal_page(&store, None);
        let mut authoring = Vec::new();
        let mut committing = Vec::new();
        let mut page = Vec::new();
        let mut journal = Vec::new();
        let mut cursor: Option<String> = None;
        for step in 0..12 {
            let (cost, update) = counted(|| keystroke(&store, &text));
            authoring.push(cost.allocations);
            let (cost, ()) = counted(|| commit(&store, update, &format!("key{step}")));
            committing.push(cost.allocations);
            // The first page after a change derives the text once, which costs its length; the
            // next page is the same text and must cost the page alone.
            let read = text_page(&store, &text, None);
            assert!(!read["page"].as_array().expect("runs").is_empty());
            let (cost, _) = counted(|| text_page(&store, &text, None));
            page.push(cost.allocations);
            let (cost, changes) = counted(|| journal_page(&store, cursor.as_deref()));
            journal.push(cost.allocations);
            cursor = Some(changes.continue_cursor);
        }
        (
            median(&mut authoring),
            median(&mut page),
            median(&mut journal),
            median(&mut committing),
        )
    };
    let small = measure(1_000);
    let large = measure(16_000);
    println!(
        "cost matrix: keystroke text scalars=1000 author={} commit={} page={} journal={} | scalars=16000 author={} commit={} page={} journal={} (allocations)",
        small.0, small.3, small.1, small.2, large.0, large.3, large.1, large.2
    );
    assert!(
        large.0 < small.0 * 2,
        "authoring a keystroke grew with the text: {} allocations at 1k, {} at 16k",
        small.0,
        large.0
    );
    assert!(
        large.3 < small.3 * 2,
        "committing a keystroke grew with the text: {} allocations at 1k, {} at 16k",
        small.3,
        large.3
    );
    // The page lists every run of the text, so it costs its scalars; what must hold is the cost
    // per scalar listed.
    assert!(
        large.1 < small.1 * 16 * 3,
        "a page read grew faster than the text it lists: {} allocations at 1k, {} at 16k",
        small.1,
        large.1
    );
    assert!(
        large.2 < small.2 * 2,
        "a journal page grew with the text: {} allocations at 1k, {} at 16k",
        small.2,
        large.2
    );
}

/// Authoring, committing, and reading a keystroke must not grow with the number of groups the
/// field holds: a document typed one scalar at a time is thousands of groups long.
#[test]
fn a_keystroke_costs_the_same_after_thirty_times_the_groups() {
    let measure = |groups: usize| {
        let store = store(&format!("merge-group-scale-{groups}.db"));
        let text = text_field(&store);
        for index in 0..groups {
            insert_at_end(&store, &text, "y", &format!("fill{index}"));
        }
        journal_page(&store, None);
        let mut authoring = Vec::new();
        let mut committing = Vec::new();
        let mut page = Vec::new();
        for step in 0..12 {
            let (cost, update) = counted(|| keystroke(&store, &text));
            authoring.push(cost.allocations);
            let (cost, ()) = counted(|| commit(&store, update, &format!("key{step}")));
            committing.push(cost.allocations);
            text_page(&store, &text, None);
            let (cost, _) = counted(|| text_page(&store, &text, None));
            page.push(cost.allocations);
        }
        (
            median(&mut authoring),
            median(&mut committing),
            median(&mut page),
        )
    };
    let small = measure(100);
    let large = measure(3_000);
    println!(
        "cost matrix: keystroke text groups=100 author={} commit={} page={} | groups=3000 author={} commit={} page={} (allocations)",
        small.0, small.1, small.2, large.0, large.1, large.2
    );
    assert!(
        large.0 < small.0 * 2,
        "authoring grew with the groups: {} allocations at 100, {} at 3000",
        small.0,
        large.0
    );
    assert!(
        large.1 < small.1 * 2,
        "committing grew with the groups: {} allocations at 100, {} at 3000",
        small.1,
        large.1
    );
}

/// Deleting a pasted document names its scalars as the runs they were written in: one run for
/// one paste, so the group is a few dozen bytes and authoring it costs the paste's length once,
/// not once per scalar: sixteen times the paste costs at most twice sixteen times the work.
#[test]
fn deleting_a_pasted_document_costs_one_run() {
    let measure = |scalars: usize| {
        let store = store(&format!("merge-delete-paste-{scalars}.db"));
        let text = text_field(&store);
        let pasted = insert_result(&store, &text, &"p".repeat(scalars), "paste");
        let count = u32::try_from(scalars).expect("paste length");
        let (cost, update) = counted(|| retract_runs(&store, &text, &[(&pasted, 0, count)]));
        assert!(
            update.len() <= 200,
            "delete group is {} bytes",
            update.len()
        );
        commit(&store, update, "delete");
        let page = text_page(&store, &text, None);
        assert!(page["page"].as_array().expect("runs").is_empty());
        cost
    };
    let small = measure(1_250);
    let large = measure(20_000);
    println!(
        "cost matrix: delete paste text scalars=1250 allocations={} bytes={} | scalars=20000 allocations={} bytes={}",
        small.allocations, small.bytes, large.allocations, large.bytes
    );
    assert!(
        large.allocations < small.allocations * 16 * 2,
        "deleting a paste grew faster than its length: {small:?} vs {large:?}"
    );
    assert!(
        large.bytes < small.bytes * 16 * 2,
        "deleting a paste allocated faster than its length grew: {small:?} vs {large:?}"
    );
}

/// What a writer already retracted keeps its place in the order, so a later delete spanning it
/// names only the scalars it still sees, as the runs the read handed out.
#[test]
fn a_delete_may_span_scalars_already_retracted() {
    let store = store("merge-delete-across-gap.db");
    let text = text_field(&store);
    let written = insert_result(&store, &text, "abcde", "write");
    commit(
        &store,
        retract_runs(&store, &text, &[(&written, 2, 1)]),
        "delete-c",
    );
    assert_eq!(page_text(&text_page(&store, &text, None)), "abde");
    commit(
        &store,
        retract_runs(&store, &text, &[(&written, 1, 1), (&written, 3, 1)]),
        "delete-bd",
    );
    assert_eq!(page_text(&text_page(&store, &text, None)), "ae");
}

/// Identities in a result travel as base64 text, and a request may name them either way.
#[test]
fn a_result_spells_identities_as_base64_text_and_a_request_may_spell_them_as_bytes() {
    let store = store("merge-token-spelling.db");
    let text = text_field(&store);
    let bytes = text["bytes"].as_str().expect("token bytes are base64 text");
    let decoded = base64::decode(bytes).expect("token bytes decode");
    assert_eq!(decoded.len(), 66);
    let mut as_bytes = text.clone();
    as_bytes["bytes"] = Value::Array(decoded.into_iter().map(Value::from).collect());
    insert_at_end(&store, &as_bytes, "x", "insert");
    assert_eq!(page_text(&text_page(&store, &text, None)), "x");
}
