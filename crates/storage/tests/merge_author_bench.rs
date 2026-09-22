mod support;

use std::time::Instant;

use serde_json::{json, Value};
use storage::{
    EmbeddedStore, FieldAt, IdMapping, IdMappingContent, MergeAuthorPlan, MergeFieldAuthorRequest,
    MergeFieldDef, MergeFieldKind, MergeMaterializedReadRequest, MergeOp, MergeOperation,
    MergeTokenizedChangePage, MutationCall, RowKey, StoreSchema, TableDef, TablePlacement,
    WriteBatch,
};
use support::{terminal_options, tmp_path};

const AT: FieldAt<'static> = FieldAt::new("notes", "note-1", "body");

fn store(name: &str) -> EmbeddedStore {
    store_at(&tmp_path(name))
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

/// The sample at `percent` of the sorted run, `percent` in hundredths.
fn percentile(samples: &mut [u128], percent: usize) -> u128 {
    samples.sort_unstable();
    samples[(samples.len() - 1) * percent / 100]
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

    let mut author_us = Vec::new();
    let mut commit_us = Vec::new();
    for index in 0..400 {
        let started = Instant::now();
        let update = keystroke(&store, &text);
        author_us.push(started.elapsed().as_micros());
        let started = Instant::now();
        commit(&store, update, &format!("m{index}"));
        commit_us.push(started.elapsed().as_micros());
    }
    let report = |name: &str, samples: &mut Vec<u128>| {
        let first = samples[0];
        let last = samples[samples.len() - 1];
        println!(
            "{name}: first={first}us last={last}us p50={}us p90={}us max={}us",
            percentile(samples, 50),
            percentile(samples, 90),
            percentile(samples, 100)
        );
    };
    report("author", &mut author_us);
    report("commit", &mut commit_us);
    let first = author_us.iter().take(8).copied().max().expect("samples");
    let median = percentile(&mut author_us, 50);
    assert!(
        median < first * 10,
        "authoring grew with history: first {first}us, median {median}us"
    );
}

/// Opening a field cold — its frames hydrated from the store and its engine rebuilt — must cost
/// each group once, not a context root derivation per group: the roots were verified when the
/// frames were first held. A reopened store holds no hydrated field and no derived trie chains.
#[test]
fn a_cold_open_replays_the_history_without_deriving_its_roots_again() {
    let path = tmp_path("merge-cold-open-bench.db");
    let store = store_at(&path);
    let text = text_field(&store);
    for index in 0..1500 {
        let update = keystroke(&store, &text);
        commit(&store, update, &format!("m{index}"));
    }
    drop(store);
    let reopened = open_schema(&path);
    let started = Instant::now();
    keystroke(&reopened, &text);
    let elapsed = started.elapsed();
    println!("cold open of 1501 groups: {elapsed:?}");
    // Deriving the roots again costs seconds; the bound leaves room for a debug build on a
    // loaded machine.
    assert!(
        elapsed.as_millis() < 400,
        "a cold open derived the history's roots again: {elapsed:?}"
    );
}

/// Authoring reserves the field's actor counter in memory and writes nothing; the commit that
/// appends the group's effect makes the counter durable, and a reopen continues from it, taking
/// again the counter of a group that never committed.
#[test]
fn the_writer_counter_becomes_durable_with_the_effect_that_carries_it() {
    let path = tmp_path("merge-author-deferred-writer.db");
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
#[ignore = "commit grows with the text until the engine derives a text delivery's change from its operations (merge: Changes::since over the delivered groups) and renders a text once per state"]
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
            let started = Instant::now();
            let update = keystroke(&store, &text);
            authoring.push(started.elapsed().as_micros());
            let started = Instant::now();
            commit(&store, update, &format!("key{step}"));
            committing.push(started.elapsed().as_micros());
            // The first page after a change derives the text once, which costs its length; the
            // next page is the same text and must cost the page alone.
            let read = text_page(&store, &text, None);
            assert!(!read["page"].as_array().expect("runs").is_empty());
            let started = Instant::now();
            text_page(&store, &text, None);
            page.push(started.elapsed().as_micros());
            let started = Instant::now();
            let changes = journal_page(&store, cursor.as_deref());
            journal.push(started.elapsed().as_micros());
            cursor = Some(changes.continue_cursor);
        }
        (
            percentile(&mut authoring, 50),
            percentile(&mut page, 50),
            percentile(&mut journal, 50),
            percentile(&mut committing, 50),
        )
    };
    let small = measure(1_000);
    let large = measure(16_000);
    println!(
        "text scale: 1k author={}us commit={}us page={}us journal={}us | 16k author={}us commit={}us page={}us journal={}us",
        small.0, small.3, small.1, small.2, large.0, large.3, large.1, large.2
    );
    assert!(
        large.0 < small.0 * 3,
        "authoring a keystroke grew with the text: {}us at 1k, {}us at 16k",
        small.0,
        large.0
    );
    assert!(
        large.3 < small.3 * 3,
        "committing a keystroke grew with the text: {}us at 1k, {}us at 16k",
        small.3,
        large.3
    );
    // The page lists the whole text, so it costs its scalars; what must hold is the cost per
    // scalar listed.
    assert!(
        large.1 < small.1 * 16 * 3,
        "a page read grew faster than the text it lists: {}us at 1k, {}us at 16k",
        small.1,
        large.1
    );
    assert!(
        large.2 < small.2 * 3,
        "a journal page grew with the text: {}us at 1k, {}us at 16k",
        small.2,
        large.2
    );
}

/// Authoring, committing, and reading a keystroke must not grow with the number of groups the
/// field holds: a document typed one scalar at a time is thousands of groups long.
#[test]
#[ignore = "commit grows with the text until the engine derives a text delivery's change from its operations (merge: Changes::since over the delivered groups)"]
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
            let started = Instant::now();
            let update = keystroke(&store, &text);
            authoring.push(started.elapsed().as_micros());
            let started = Instant::now();
            commit(&store, update, &format!("key{step}"));
            committing.push(started.elapsed().as_micros());
            text_page(&store, &text, None);
            let started = Instant::now();
            text_page(&store, &text, None);
            page.push(started.elapsed().as_micros());
        }
        (
            percentile(&mut authoring, 50),
            percentile(&mut committing, 50),
            percentile(&mut page, 50),
        )
    };
    let small = measure(100);
    let large = measure(3_000);
    println!(
        "group scale: 100 groups author={}us commit={}us page={}us | 3000 groups author={}us commit={}us page={}us",
        small.0, small.1, small.2, large.0, large.1, large.2
    );
    assert!(
        large.0 < small.0 * 3,
        "authoring grew with the groups: {}us at 100, {}us at 3000",
        small.0,
        large.0
    );
    assert!(
        large.1 < small.1 * 3,
        "committing grew with the groups: {}us at 100, {}us at 3000",
        small.1,
        large.1
    );
}

/// Deleting a pasted document names its scalars as the runs they were written in: one run for
/// one paste, so the group is a few dozen bytes and authoring it costs the paste's length once,
/// not once per scalar.
#[test]
#[ignore = "the group spells one scalar per 27 bytes until the wire encodes sorted scalars as runs (merge: encode::scalar_ids, wire::read_scalar_ids)"]
fn deleting_a_pasted_document_costs_one_run() {
    let store = store("merge-delete-paste.db");
    let text = text_field(&store);
    let pasted = insert_result(&store, &text, &"p".repeat(20_000), "paste");
    let started = Instant::now();
    let update = retract_runs(&store, &text, &[(&pasted, 0, 20_000)]);
    let authored = started.elapsed();
    println!(
        "delete paste: {} bytes in {}us",
        update.len(),
        authored.as_micros()
    );
    assert!(
        update.len() <= 200,
        "delete group is {} bytes",
        update.len()
    );
    assert!(authored.as_millis() < 200, "authoring took {authored:?}");
    commit(&store, update, "delete");
    let page = text_page(&store, &text, None);
    assert!(page["page"].as_array().expect("runs").is_empty());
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
