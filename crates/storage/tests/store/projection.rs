use crate::support;
use std::cell::Cell;

use ::testkit::{Dimension, Scaling, Work};
use hegel::generators as gs;
use hegel::TestCase;
use serde_json::{json, Value as Json};

use storage::testkit::PAGE_WRITES;
use storage::{
    CommitOptions, DocWrite, EmbeddedStore, FieldAt, IdMapping, IdMappingContent, MergeFieldDef,
    MergeFieldKind, MergeOp, RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
};

const AT: FieldAt<'static> = FieldAt::new("notes", "note-1", "body");

static CASE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn open(path: &std::path::Path) -> EmbeddedStore {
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
                    kind: MergeFieldKind::Text,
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

fn splice(store: &EmbeddedStore, index: i64, delete: i64, insert: &str, first: bool) {
    if first {
        store
            .doc()
            .commit(
                WriteBatch {
                    doc_writes: vec![DocWrite {
                        table: "notes".to_owned(),
                        id: "note-1".to_owned(),
                        data: storage::testkit::data("{}"),
                        cols: Vec::new(),
                        creation_time: 1.0,
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .expect("row commits");
        // The first read of a row's field establishes its lineage, as a device's first open does.
        locate(store);
    }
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
                    operation: support::splice(
                        store,
                        &FieldAt::new("notes", "note-1", "body"),
                        index,
                        delete,
                        insert,
                    ),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("splice commits");
}

/// The text's first scalar, read as an edit reads where it anchors.
fn locate(store: &EmbeddedStore) {
    store
        .merge()
        .materialized()
        .read(
            &AT,
            storage::testkit::read_request(
                &json!({"address": {"kind": "text"}, "method": "locate", "args": {"index": "0"}})
                    .to_string(),
            )
            .expect("request"),
        )
        .expect("read");
}

/// The scalar the text renders at `index`, as the edit that anchors there reads it.
fn located(store: &EmbeddedStore, index: usize) -> Json {
    let read = store
        .merge()
        .materialized()
        .read(
            &AT,
            storage::testkit::read_request(
                &json!({"address": {"kind": "text"}, "method": "locate",
                        "args": {"index": index.to_string()}})
                .to_string(),
            )
            .expect("request"),
        )
        .expect("read");
    serde_json::from_str(&storage::testkit::read_json(&read)).expect("json")
}

/// Every scalar of a text `written` wrote, as a mark names it: each of its splices is one
/// insertion of 1,024 scalars, so a scalar is its splice's operation at its offset there.
fn ids(store: &EmbeddedStore, size: usize) -> Vec<Json> {
    (0..size)
        .step_by(1_024)
        .flat_map(|start| {
            let operation = located(store, start)["id"]["operationId"].clone();
            (0..1_024.min(size - start))
                .map(move |offset| json!({"operationId": operation, "scalarOffset": offset}))
        })
        .collect()
}

/// The root the projection holds equals the root a projection built whole from the same chunks.
fn canonical(store: &EmbeddedStore, what: &str) {
    let (stored, built) = store
        .projection_canonical(&AT)
        .expect("canonical")
        .expect("a projection");
    assert_eq!(stored, built, "{what}");
}

/// Rewrites every stored projection page's `q`s as `r`s: pages that still parse, but not as
/// the digests that name them.
fn corrupt_pages(store: &EmbeddedStore) -> Result<(), storage::StorageError> {
    store.projection_pages_rewrite(&|bytes| {
        bytes
            .iter()
            .map(|&byte| if byte == b'q' { b'r' } else { byte })
            .collect()
    })
}

/// A root naming another manifest version or another layout, or a corrupt page, is never built
/// on: the next edit leaves the root a projection built whole from the same chunks gives.
#[test]
fn stale_roots_and_corrupt_pages_are_never_built_on() {
    type Tamper = fn(&EmbeddedStore) -> Result<(), storage::StorageError>;
    let tampers: [(Tamper, &str); 3] = [
        (
            |store| {
                store.projection_roots_rewrite(&|version, layout| (version - 1, layout.to_owned()))
            },
            "a root of an older version",
        ),
        (
            |store| store.projection_roots_rewrite(&|version, _| (version, "retired".to_owned())),
            "a root of another layout",
        ),
        (corrupt_pages, "a corrupt page"),
    ];
    for (tamper, what) in tampers {
        let path =
            storage::testkit::Scratch::path(&format!("projection_hostile_{}.db", what.len()));
        let store = open(&path);
        splice(&store, 0, 0, &"q".repeat(500), true);
        drop(store);
        let store = open(&path);
        tamper(&store).expect("tamper");
        splice(&store, 250, 3, "edit", false);
        canonical(&store, what);
    }
}

/// Commits one group of marks: each `(from, count, assign)` assigns or retracts `bold` over the
/// `count` scalars listed from `from`.
fn mark(store: &EmbeddedStore, listed: &[Json], marks: &[(usize, usize, bool)]) {
    let commands: Vec<Json> = marks
        .iter()
        .enumerate()
        .map(|(slot, (from, count, assign))| {
            // Consecutive scalars of one insertion are one run.
            let mut scalars: Vec<Json> = Vec::new();
            for id in &listed[*from..from + count] {
                let extends = scalars.last().is_some_and(|run| {
                    run["ref"]["selector"]["operationId"] == id["operationId"]
                        && run["ref"]["selector"]["scalarOffset"]
                            .as_u64()
                            .zip(run["count"].as_u64())
                            .map(|(offset, count)| offset + count)
                            == id["scalarOffset"].as_u64()
                });
                if extends {
                    let run = scalars.last_mut().expect("a run");
                    run["count"] = json!(run["count"].as_u64().expect("count") + 1);
                } else {
                    scalars.push(json!({"ref": {"type": "externalScalar", "selector": {
                        "operationId": id["operationId"], "scalarOffset": id["scalarOffset"],
                    }}, "count": 1}));
                }
            }
            let mut command = json!({
                "slot": slot, "target": {"type": "root"}, "scalars": scalars, "key": "bold",
                "affinity": {"start": "fixed", "end": "fixed"},
            });
            if *assign {
                command["type"] = json!("textMarkAssign");
                command["value"] = json!({"type": "boolean", "value": true});
            } else {
                command["type"] = json!("textMarkRetract");
            }
            command
        })
        .collect();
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
                    operation: storage::MergeOperation::Plan {
                        plan: storage::testkit::plan(
                            &json!({"commands": commands, "result": {"type": "null"}}).to_string(),
                        )
                        .expect("plan"),
                        group: None,
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("marks commit");
}

/// A mark assigned or retracted over a few scalars rewrites the pages of the chunks its window
/// spans, as any edit there does: the same at 10x the text, never the text whole, and the paged
/// read then answers what hydration does.
#[test]
fn a_mark_rewrites_the_pages_its_window_touched_as_it_scales() {
    Scaling::new(&[Dimension::constant("length", 1_024, 3_072)])
        .factor(10)
        .slack("pages", 2)
        .run(support::settings(3), |shape| {
            let size = shape.count("length");
            let case = CASE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = storage::testkit::Scratch::path(&format!("projection_mark_{case}.db"));
            let store = written(&path, size);
            let listed = ids(&store, size);
            let from = size / 2;
            mark(&store, &listed, &[(from, 5, true)]);
            PAGE_WRITES.with(|count| count.set(0));
            mark(&store, &listed, &[(from + 2, 5, true), (from, 3, false)]);
            let written = PAGE_WRITES.with(Cell::get);
            canonical(&store, "after the marks");
            Work::new().with("pages", u64::try_from(written).expect("pages"))
        });
}

/// After each drawn group of marks assigned and retracted over drawn windows, the projection the
/// updates leave is the one a build from the text as it stands gives, and its pages read what
/// hydration reads.
#[test]
fn every_mark_leaves_the_projection_a_whole_build_would_write() {
    hegel::Hegel::new(|tc: TestCase| {
        let case = CASE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = storage::testkit::Scratch::path(&format!("projection_marks_{case}.db"));
        // Long enough that the text spans several chunks and a mark can cross between them.
        let size = tc.draw(gs::integers::<usize>().min_value(5_000).max_value(12_000));
        let store = written(&path, size);
        let listed = ids(&store, size);
        for _ in 0..tc.draw(gs::integers::<usize>().min_value(1).max_value(6)) {
            // One mark always crosses where the first chunk ends: four insertions of 1,024.
            let before = tc.draw(gs::integers::<usize>().min_value(1).max_value(64));
            let after = tc.draw(gs::integers::<usize>().min_value(1).max_value(64));
            let crossing = (4_096 - before, before + after, tc.draw(gs::booleans()));
            let marks: Vec<(usize, usize, bool)> = (0..tc
                .draw(gs::integers::<usize>().max_value(2)))
                .map(|_| {
                    let from = tc.draw(gs::integers::<usize>().max_value(listed.len() - 1));
                    let count = tc.draw(
                        gs::integers::<usize>()
                            .min_value(1)
                            .max_value((listed.len() - from).min(6_000)),
                    );
                    (from, count, tc.draw(gs::booleans()))
                })
                .chain([crossing])
                .collect();
            mark(&store, &listed, &marks);
            let (stored, built) = store
                .projection_canonical(&AT)
                .expect("canonical")
                .expect("a projection");
            assert_eq!(stored, built, "after {marks:?}");
        }
    })
    .settings(support::settings(20))
    .run();
}

/// An edit rewrites the pages under the order chunks it wrote, plus an interior page and the
/// root: a front insert costs the same pages at 100k scalars as at 4k.
#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn a_front_insert_rewrites_the_pages_it_touched() {
    let mut rows = Vec::new();
    for size in [4_096_usize, 102_400] {
        let path = storage::testkit::Scratch::path(&format!("projection_front_{size}.db"));
        let store = open(&path);
        for at in (0..size).step_by(256) {
            let chunk: String = (0..256)
                .map(|offset| char::from(b'a' + u8::try_from((at + offset) % 26).expect("letter")))
                .collect();
            splice(
                &store,
                i64::try_from(at).expect("index"),
                0,
                &chunk,
                at == 0,
            );
        }
        let mut written = Vec::new();
        for (index, insert) in [
            (0, "front"),
            (i64::try_from(size / 2).expect("index"), "middle"),
        ] {
            PAGE_WRITES.with(|count| count.set(0));
            splice(&store, index, 0, insert, false);
            written.push(PAGE_WRITES.with(Cell::get));
        }
        let stored = store.projection_pages_count().expect("count");
        // The rank rebuild this replaces rewrote every page from the edit's rank onward: for a
        // front insert, all `stored` of them.
        eprintln!(
            "PROJECTION_EDIT N={size} front_pages={} middle_pages={} all_pages={stored}",
            written[0], written[1]
        );
        rows.push(written);
        canonical(&store, "after the edits");
    }
    for (small, large) in rows[0].iter().zip(&rows[1]) {
        assert!(*large <= 8, "an edit at 100k wrote {large} pages");
        assert!(
            *large <= small + 2,
            "an edit wrote {large} pages at 100k vs {small} at 4k"
        );
    }
}

/// The projection's root, and with it every page it names, is a function of the text's chunks
/// alone: after each drawn edit (an insert anywhere, a deletion, a long paste) the root the
/// incremental updates leave is the root a projection built whole from the same chunks gives, so
/// no edit history leaves a boundary where a fresh build would not draw one.
#[test]
fn the_projection_root_is_a_function_of_the_chunks_alone() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let path = storage::testkit::Scratch::path("projection_canonical.db");
        let store = open(&path);
        let opening = tc.draw(
            hegel::generators::integers::<usize>()
                .min_value(1)
                .max_value(600),
        );
        splice(&store, 0, 0, &"x".repeat(opening), true);
        let mut length = opening;
        for _ in 0..tc.draw(
            hegel::generators::integers::<usize>()
                .min_value(1)
                .max_value(24),
        ) {
            let index = tc.draw(hegel::generators::integers::<usize>().max_value(length));
            let delete = tc.draw(hegel::generators::integers::<usize>().max_value(length - index));
            let delete = if tc.draw(hegel::generators::booleans()) {
                0
            } else {
                delete.min(64)
            };
            let size = tc.draw(hegel::generators::sampled_from(vec![
                0, 1, 1, 1, 3, 40, 300,
            ]));
            let insert = "ab c".repeat(size).chars().take(size).collect::<String>();
            if delete == 0 && insert.is_empty() {
                continue;
            }
            splice(
                &store,
                i64::try_from(index).expect("index"),
                i64::try_from(delete).expect("delete"),
                &insert,
                false,
            );
            length = length - delete + insert.chars().count();
            canonical(&store, &format!("after an edit at {index} of {length}"));
        }
    })
    .settings(support::settings(30))
    .run();
}

/// A text of `size` scalars on a fresh store at `path`, written in splices of 1,024.
fn written(path: &std::path::Path, size: usize) -> EmbeddedStore {
    let store = open(path);
    for at in (0..size).step_by(1_024) {
        let chunk: String = (0..1_024)
            .map(|offset| char::from(b'a' + u8::try_from((at + offset) % 26).expect("letter")))
            .collect();
        splice(
            &store,
            i64::try_from(at).expect("index"),
            0,
            &chunk,
            at == 0,
        );
    }
    store
}

/// A text built whole replaces every page filed under it: whatever its superseded root named,
/// corrupt pages included, the store keeps exactly the pages the build wrote.
#[test]
fn a_text_built_whole_keeps_only_the_pages_it_wrote() {
    hegel::Hegel::new(|tc: TestCase| {
        let size = tc.draw(gs::integers::<usize>().min_value(1).max_value(6_144));
        let case = CASE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = storage::testkit::Scratch::path(&format!("projection_whole_{case}.db"));
        drop(written(&path, size));
        let store = open(&path);
        corrupt_pages(&store).expect("tamper");
        store
            .projection_roots_rewrite(&|version, layout| (version - 1, layout.to_owned()))
            .expect("stale");
        PAGE_WRITES.with(|count| count.set(0));
        splice(&store, 0, 0, "edit", false);
        assert_eq!(
            store.projection_pages_count().expect("count"),
            PAGE_WRITES.with(Cell::get)
        );
    })
    .settings(support::settings(6))
    .run();
}

/// An edit made after its field left the cache (here, a reopen) updates the projection from the
/// root it stored, as an edit to a cached field does: it writes the pages it touched, the same at
/// 10x the text, never the text whole, and leaves the root a build from the chunks would.
#[test]
fn an_edit_after_a_reopen_rewrites_the_pages_it_touched_as_it_scales() {
    Scaling::new(&[Dimension::constant("length", 1_024, 3_072)])
        .factor(10)
        .slack("pages", 2)
        .run(support::settings(3), |shape| {
            let size = shape.count("length");
            let case = CASE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = storage::testkit::Scratch::path(&format!("projection_reopen_{case}.db"));
            drop(written(&path, size));
            let store = open(&path);
            PAGE_WRITES.with(|count| count.set(0));
            splice(
                &store,
                i64::try_from(size / 2).expect("index"),
                0,
                "edit",
                false,
            );
            let written = PAGE_WRITES.with(Cell::get);
            canonical(&store, "after an edit past a reopen");
            Work::new().with("pages", u64::try_from(written).expect("pages"))
        });
}
