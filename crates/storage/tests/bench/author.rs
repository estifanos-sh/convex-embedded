use crate::support;
use base64::Engine as _;

use serde_json::{json, Value};
use storage::{
    EmbeddedStore, FieldAt, IdMapping, IdMappingContent, MergeFieldDef, MergeFieldKind, MergeOp,
    MergeOperation, MutationCall, RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
};
use support::{plan, request, terminal_options};

use crate::HEAP;

/// Allocations and allocated bytes on this thread while `run` runs.
#[derive(Clone, Copy, Debug)]
struct Cost {
    allocations: u64,
    bytes: u64,
}

fn counted<R>(run: impl FnOnce() -> R) -> (Cost, R) {
    let (usage, result) = HEAP.measure(run);
    (
        Cost {
            allocations: usage.blocks,
            bytes: usage.allocated,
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
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "notes".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Doc,
                    optional: false,
                    projection: None,
                    member: None,
                    shape: None,
                }],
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

/// Commits `plan` as one mutation authoring one group; the group's bytes.
fn commit(store: &EmbeddedStore, plan: &Value, mutation_id: &str) -> Vec<u8> {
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
                    operation: MergeOperation::Plan {
                        plan: storage::testkit::plan(&plan.to_string()).expect("plan"),
                        group: None,
                    },
                }],
                ..WriteBatch::default()
            },
            &terminal_options(
                MutationCall {
                    args: storage::json::parse("{}").unwrap(),
                    mutation_id: mutation_id.to_owned(),
                    name: "notes:applyNativeGroup".to_owned(),
                },
                "null",
                true,
                None,
            ),
        )
        .expect("commit")
        .merge_ops
        .into_iter()
        .next()
        .expect("one group")
        .payload
}

fn median(samples: &mut [u64]) -> u64 {
    samples.sort_unstable();
    samples[samples.len() / 2]
}

/// Commits `group` and answers the result it names: authored once for its identities, and
/// committed under the same writer, so the commit names the same ones.
fn committed(store: &EmbeddedStore, group: &Value, mutation: &str) -> Value {
    let result = store
        .merge()
        .author()
        .execute(request(), plan(group.clone()))
        .expect("author")
        .result;
    commit(store, group, mutation);
    result
}

fn text_field(store: &EmbeddedStore) -> Value {
    committed(
        store,
        &json!({"commands": [
            {"type": "containerCreate", "slot": 0, "kind": "text"},
            {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "text",
             "value": {"type": "container", "kind": "text", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
        ], "result": {"type": "slot", "slot": 0, "output": "container"}}),
        "create",
    )
}

fn insert_result(store: &EmbeddedStore, text: &Value, chars: &str, mutation: &str) -> Value {
    committed(
        store,
        &json!({"commands": [{
            "type": "textInsert",
            "slot": 0,
            "target": {"type": "external", "token": text},
            "anchor": {"type": "end"},
            "text": chars,
        }], "result": {"type": "slot", "slot": 0, "output": "operation"}}),
        mutation,
    )
}

fn insert_at_end(store: &EmbeddedStore, text: &Value, chars: &str, mutation: &str) {
    insert_result(store, text, chars, mutation);
}

fn keystroke(text: &Value) -> Value {
    json!({"commands": [{
        "type": "textInsert",
        "slot": 0,
        "target": {"type": "external", "token": text},
        "anchor": {"type": "end"},
        "text": "z",
    }], "result": {"type": "null"}})
}

/// The text's scalar at `index`, or null past its end.
fn located(store: &EmbeddedStore, text: &Value, index: usize) -> Value {
    let result = store
        .merge()
        .materialized()
        .read(
            &AT,
            storage::testkit::read_request(
                &json!({
                    "address": {"kind": "text", "ref": {"id": text, "kind": "text"}},
                    "method": "locate",
                    "args": {"index": index.to_string()},
                })
                .to_string(),
            )
            .expect("request"),
        )
        .expect("read");
    serde_json::from_str(&storage::testkit::read_json(&result)).expect("json")
}

/// A short text, a scalar at a time.
fn text_of(store: &EmbeddedStore, text: &Value) -> String {
    (0..)
        .map(|index| located(store, text, index))
        .take_while(|scalar| !scalar.is_null())
        .map(|scalar| scalar["value"].as_str().expect("scalar").to_owned())
        .collect()
}

fn retract_runs(text: &Value, runs: &[(&Value, u16, u32)]) -> Value {
    let scalars: Vec<Value> = runs
        .iter()
        .map(|(operation, offset, count)| {
            json!({"ref": {"type": "externalScalar", "selector": {"operationId": operation, "scalarOffset": offset}}, "count": count})
        })
        .collect();
    json!({"commands": [{
        "type": "textRetract",
        "slot": 0,
        "target": {"type": "external", "token": text},
        "scalars": scalars,
    }], "result": {"type": "null"}})
}

/// Committing one more group must not grow with the field's history. The cached field carries
/// its engine, so the 400th keystroke costs what the first did; a replay of the groups on every
/// commit showed up here as a hundredfold ratio.
#[test]
fn committing_the_four_hundredth_group_costs_what_the_first_did() {
    let store = store("merge-author-bench.db");
    let text = text_field(&store);
    let keystroke = keystroke(&text);
    let mut committing = Vec::new();
    for index in 0..400 {
        let (cost, _) = counted(|| commit(&store, &keystroke, &format!("m{index}")));
        committing.push(cost.allocations);
    }
    let first = committing.iter().take(8).copied().max().expect("samples");
    let last = committing
        .iter()
        .rev()
        .take(8)
        .copied()
        .max()
        .expect("samples");
    println!("cost matrix: keystroke text groups=8 commit={first} | groups=400 commit={last} (allocations)");
    assert!(
        last < first * 2,
        "committing grew with history: {first} allocations first, {last} at 400 groups"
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
        let keystroke = keystroke(&text);
        for index in 0..groups {
            commit(&store, &keystroke, &format!("m{index}"));
        }
        drop(store);
        let reopened = open_schema(&path);
        counted(|| commit(&reopened, &keystroke, "cold")).0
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
        json!({"commands": [
            {"type": "mapAssign", "slot": 0, "target": {"type": "root"}, "key": "title",
             "value": {"type": "string", "value": value}},
        ], "result": {"type": "null"}})
    };
    let counter = |update: &[u8]| merge::decode_group(update).expect("group").id.counter();
    assert_eq!(counter(&commit(&store, &title("one"), "first")), 0);

    let uncommitted = store
        .merge()
        .author()
        .execute(request(), plan(title("two")))
        .expect("author without committing");
    assert_eq!(counter(&uncommitted.update), 1);
    drop(store);

    let reopened = open_schema(&path);
    let next = reopened
        .merge()
        .author()
        .execute(request(), plan(title("three")))
        .expect("author after reopen");
    assert_eq!(
        counter(&next.update),
        1,
        "a counter reserved for a group that never committed is taken again"
    );
}

/// One keystroke into a text and one page of it must cost the same whether the text holds a
/// thousand scalars or sixteen thousand: what grows with the text is read once per
/// state, not once per operation.
#[test]
fn a_keystroke_costs_the_same_in_a_sixteen_times_longer_text() {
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
        let keystroke = keystroke(&text);
        let mut committing = Vec::new();
        for step in 0..12 {
            let (cost, _) = counted(|| commit(&store, &keystroke, &format!("key{step}")));
            committing.push(cost.allocations);
        }
        median(&mut committing)
    };
    let small = measure(1_000);
    let large = measure(16_000);
    println!(
        "cost matrix: keystroke text scalars=1000 commit={small} | scalars=16000 commit={large} (allocations)"
    );
    assert!(
        large < small * 2,
        "committing a keystroke grew with the text: {small} allocations at 1k, {large} at 16k"
    );
}

/// Authoring and committing a keystroke must not grow with the number of groups the
/// field holds: a document typed one scalar at a time is thousands of groups long.
#[test]
fn a_keystroke_costs_the_same_after_thirty_times_the_groups() {
    let measure = |groups: usize| {
        let store = store(&format!("merge-group-scale-{groups}.db"));
        let text = text_field(&store);
        for index in 0..groups {
            insert_at_end(&store, &text, "y", &format!("fill{index}"));
        }
        let keystroke = keystroke(&text);
        let mut committing = Vec::new();
        for step in 0..12 {
            let (cost, _) = counted(|| commit(&store, &keystroke, &format!("key{step}")));
            committing.push(cost.allocations);
        }
        median(&mut committing)
    };
    let small = measure(100);
    let large = measure(3_000);
    println!(
        "cost matrix: keystroke text groups=100 commit={small} | groups=3000 commit={large} (allocations)"
    );
    assert!(
        large < small * 2,
        "committing grew with the groups: {small} allocations at 100, {large} at 3000"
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
        let delete = retract_runs(&text, &[(&pasted, 0, count)]);
        let (cost, update) = counted(|| commit(&store, &delete, "delete"));
        assert!(
            update.len() <= 200,
            "delete group is {} bytes",
            update.len()
        );
        assert!(located(&store, &text, 0).is_null(), "the paste is deleted");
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
/// names only the scalars it still sees.
#[test]
fn a_delete_may_span_scalars_already_retracted() {
    let store = store("merge-delete-across-gap.db");
    let text = text_field(&store);
    let written = insert_result(&store, &text, "abcde", "write");
    commit(
        &store,
        &retract_runs(&text, &[(&written, 2, 1)]),
        "delete-c",
    );
    assert_eq!(text_of(&store, &text), "abde");
    commit(
        &store,
        &retract_runs(&text, &[(&written, 1, 1), (&written, 3, 1)]),
        "delete-bd",
    );
    assert_eq!(text_of(&store, &text), "ae");
}

/// Identities in a result travel as base64 text, and a request may name them either way.
#[test]
fn a_result_spells_identities_as_base64_text_and_a_request_may_spell_them_as_bytes() {
    let store = store("merge-token-spelling.db");
    let text = text_field(&store);
    let bytes = text["bytes"].as_str().expect("token bytes are base64 text");
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(bytes)
        .expect("token bytes decode");
    assert_eq!(decoded.len(), 59);
    let mut as_bytes = text.clone();
    as_bytes["bytes"] = Value::Array(decoded.into_iter().map(Value::from).collect());
    insert_at_end(&store, &as_bytes, "x", "insert");
    assert_eq!(text_of(&store, &text), "x");
}
