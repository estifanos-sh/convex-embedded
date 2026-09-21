#![cfg(feature = "testkit")]

use std::time::Instant;
use storage::FieldAt;

use serde_json::{json, Value};
use storage::{
    CommitOptions, EmbeddedStore, IdMapping, IdMappingContent, MergeAuthorPlan,
    MergeFieldAuthorRequest, MergeFieldDef, MergeFieldKind, MergeFieldManifest, MergeOp,
    MergeOperation, MutationCall, RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
};

fn store(name: &str) -> EmbeddedStore {
    store_at(&storage::testkit::tmp_path(name))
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
        .merge()
        .manifest()
        .write(&MergeFieldManifest {
            table: "notes".to_owned(),
            row_id: "note-1".to_owned(),
            field: "body".to_owned(),
            kind: MergeFieldKind::Doc,
            epoch: 7,
            version: 1,
            frontier: Vec::new(),
            accepted_frontier: Vec::new(),
            accepted_cursor: None,
            checkpoint: None,
            held: true,
        })
        .expect("manifest");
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
            &CommitOptions::terminal(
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

/// Authoring and committing one more group must not grow with the field's history. The cached
/// field carries its engine, so the 400th keystroke costs what the first did; a replay of the
/// groups on every author showed up here as a hundredfold ratio.
#[test]
fn authoring_the_four_hundredth_group_costs_what_the_first_did() {
    storage::testkit::set_merge_actor_draws(vec![[0x75; 16]]);
    let store = store("merge-author-bench.db");
    let created = store
        .merge().author().execute(
            request(),
            plan(json!({"commands": [
                {"type": "containerCreate", "slot": 0, "kind": "text"},
                {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "text",
                 "value": {"type": "container", "kind": "text", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
            ], "result": {"type": "slot", "slot": 0, "output": "container"}})),
        )
        .expect("create text");
    let text = created.result.clone();
    commit(&store, created.update, "create");
    store
        .merge()
        .change()
        .list_tokenized(&FieldAt::new("notes", "note-1", "body"), 64, None)
        .expect("open a change baseline, as an editor binding does");

    let mut author_us = Vec::new();
    let mut commit_us = Vec::new();
    for index in 0..400 {
        let started = Instant::now();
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
                    "text": "x",
                }]})),
            )
            .expect("insert");
        author_us.push(started.elapsed().as_micros());
        let started = Instant::now();
        commit(&store, executed.update, &format!("m{index}"));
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

#[test]
fn a_container_created_by_the_previous_group_is_addressable_from_the_cached_field() {
    storage::testkit::set_merge_actor_draws(vec![[0x76; 16]]);
    let store = store("merge-author-cache-container.db");
    let first = store
        .merge().author().execute(
            request(),
            plan(json!({"commands": [
                {"type": "containerCreate", "slot": 0, "kind": "text"},
                {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "a",
                 "value": {"type": "container", "kind": "text", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
                {"type": "textInsert", "slot": 2, "target": {"type": "slot", "slot": 0}, "anchor": {"type": "end"}, "text": "x"},
            ], "result": {"type": "slot", "slot": 0, "output": "container"}})),
        )
        .expect("create first text");
    commit(&store, first.update, "first");
    let second = store
        .merge().author().execute(
            request(),
            plan(json!({"commands": [
                {"type": "containerCreate", "slot": 0, "kind": "text"},
                {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "b",
                 "value": {"type": "container", "kind": "text", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
            ], "result": {"type": "slot", "slot": 0, "output": "container"}})),
        )
        .expect("create second text");
    let second_text = second.result.clone();
    commit(&store, second.update, "second");
    let third = store
        .merge()
        .author()
        .execute(
            request(),
            plan(json!({"commands": [{
                "type": "textInsert",
                "slot": 0,
                "target": {"type": "external", "token": second_text},
                "anchor": {"type": "end"},
                "text": "y",
            }]})),
        )
        .expect("insert into the second text");
    commit(&store, third.update, "third");
    let value = store
        .merge()
        .field(FieldAt::new("notes", "note-1", "body"))
        .value(MergeFieldKind::Doc)
        .expect("value")
        .expect("present");
    let rendered = value.as_json().to_string();
    assert!(rendered.contains("\"x\""), "{rendered}");
    assert!(rendered.contains("\"y\""), "{rendered}");
}

/// Opening a field cold — its frames hydrated from the store and its engine rebuilt — must cost
/// each group once, not a context root derivation per group: the roots were verified when the
/// frames were first held. Measured on a fresh thread, which holds none of the trie chains this
/// thread derived while authoring.
#[test]
fn a_cold_open_replays_the_history_without_deriving_its_roots_again() {
    storage::testkit::set_merge_actor_draws(vec![[0x77; 16]]);
    let store = store("crdt-cold-open-bench.db");
    let created = store
        .merge().author().execute(
            request(),
            plan(json!({"commands": [
                {"type": "containerCreate", "slot": 0, "kind": "text"},
                {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "text",
                 "value": {"type": "container", "kind": "text", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
            ], "result": {"type": "slot", "slot": 0, "output": "container"}})),
        )
        .expect("create text");
    let text = created.result.clone();
    commit(&store, created.update, "create");
    for index in 0..1500 {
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
                    "text": "x",
                }]})),
            )
            .expect("insert");
        commit(&store, executed.update, &format!("m{index}"));
    }
    let elapsed = std::thread::spawn(move || {
        storage::testkit::merge_hydrated_cache_clear(&store);
        let started = Instant::now();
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
                    "text": "x",
                }]})),
            )
            .expect("author after a cold open");
        started.elapsed()
    })
    .join()
    .expect("cold open thread");
    println!("cold open of 1501 groups: {elapsed:?}");
    assert!(
        elapsed.as_millis() < 60,
        "a cold open derived the history's roots again: {elapsed:?}"
    );
}

/// Authoring reserves the field's actor counter in memory and writes nothing; the commit that
/// appends the group's effect makes the counter durable, and a reopen continues from it.
#[test]
fn the_writer_counter_becomes_durable_with_the_effect_that_carries_it() {
    storage::testkit::set_merge_actor_draws(vec![[0x76; 16]]);
    let path = storage::testkit::tmp_path("crdt-author-deferred-writer.db");
    let store = store_at(&path);
    let record = |store: &EmbeddedStore| {
        storage::testkit::merge_writer_record_read(store, "notes", "note-1", "body", 7)
            .expect("read writer record")
    };
    let created = store
        .merge()
        .author()
        .execute(
            request(),
            plan(json!({"commands": [
                {"type": "mapAssign", "slot": 0, "target": {"type": "root"}, "key": "title",
                 "value": {"type": "string", "value": "one"}},
            ]})),
        )
        .expect("author");
    assert_eq!(
        merge::decode_group(&created.update).expect("group").counter,
        "0"
    );
    assert!(
        record(&store).is_none(),
        "authoring alone writes no writer record"
    );

    commit(&store, created.update, "first");
    assert!(
        record(&store).is_some(),
        "the effect's commit makes the counter durable"
    );

    let uncommitted = store
        .merge()
        .author()
        .execute(
            request(),
            plan(json!({"commands": [
                {"type": "mapAssign", "slot": 0, "target": {"type": "root"}, "key": "title",
                 "value": {"type": "string", "value": "two"}},
            ]})),
        )
        .expect("author without committing");
    assert_eq!(
        merge::decode_group(&uncommitted.update)
            .expect("group")
            .counter,
        "1"
    );
    drop(store);

    let reopened = open_schema(&path);
    let next = reopened
        .merge()
        .author()
        .execute(
            request(),
            plan(json!({"commands": [
                {"type": "mapAssign", "slot": 0, "target": {"type": "root"}, "key": "title",
                 "value": {"type": "string", "value": "three"}},
            ]})),
        )
        .expect("author after reopen");
    assert_eq!(
        merge::decode_group(&next.update).expect("group").counter,
        "1",
        "a counter reserved for a group that never committed is taken again"
    );
}
