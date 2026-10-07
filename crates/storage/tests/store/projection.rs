use crate::support;
use base64::Engine as _;
use std::cell::Cell;

use hegel::generators as gs;
use hegel::TestCase;
use testkit::{Dimension, Scaling, Work};

use serde_json::{json, Value as Json};

use storage::testkit::{HYDRATIONS, PAGED_OFF, PAGE_BYTES, PAGE_READS, PAGE_WRITES};
use storage::{
    CommitOptions, DocWrite, EmbeddedStore, FieldAt, IdMapping, IdMappingContent, MergeFieldDef,
    MergeFieldKind, MergeMaterializedReadRequest, MergeOp, RowKey, StoreSchema, TableDef,
    TablePlacement, WriteBatch,
};

const AT: FieldAt<'static> = FieldAt::new("notes", "note-1", "body");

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
        page(store, None);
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

fn page(store: &EmbeddedStore, cursor: Option<&str>) -> Json {
    try_page(store, cursor).expect("read")
}

fn try_page(store: &EmbeddedStore, cursor: Option<&str>) -> Result<Json, storage::StorageError> {
    let result = store.merge().materialized().read(
        &AT,
        MergeMaterializedReadRequest::from_json(
            &json!({
                "address": {"kind": "text"},
                "method": "list",
                "args": {"paginationOpts": {"numItems": 64, "cursor": cursor}},
            })
            .to_string(),
        )
        .expect("request"),
    )?;
    Ok(serde_json::from_str(&result.into_json()).expect("json"))
}

/// Every page of the text, following continuation cursors.
fn pages(store: &EmbeddedStore) -> Vec<Json> {
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = page(store, cursor.as_deref());
        let done = page["isDone"].as_bool().expect("isDone");
        cursor = page["continueCursor"].as_str().map(str::to_owned);
        out.push(page);
        if done {
            return out;
        }
    }
}

fn hydrated(store: &EmbeddedStore) -> Vec<Json> {
    PAGED_OFF.with(|off| off.set(true));
    let read = pages(store);
    PAGED_OFF.with(|off| off.set(false));
    read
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

/// A fresh store open and the first page of a text read its projection's pages alone: no field
/// is hydrated at 4k or 100k scalars, and the pages read are the leaves the page lists plus its
/// interior — a page holds runs up to its byte bound, so an unmarked text under that bound lists
/// whole.
#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn a_fresh_open_pages_a_long_text_without_hydrating_it() {
    let mut rows = Vec::new();
    for size in [4_096, 102_400] {
        let path = storage::testkit::Scratch::path(&format!("projection_open_{size}.db"));
        drop(written(&path, size));
        let store = open(&path);
        HYDRATIONS.with(|count| count.set(0));
        PAGE_READS.with(|count| count.set(0));
        let first = page(&store, None);
        let hydrations = HYDRATIONS.with(Cell::get);
        let reads = PAGE_READS.with(Cell::get);
        let listed: usize = first["page"]
            .as_array()
            .expect("runs")
            .iter()
            .map(|run| run["text"].as_str().map_or(0, |text| text.chars().count()))
            .sum();
        eprintln!(
            "PROJECTION_OPEN N={size} hydrations={hydrations} page_reads={reads} listed={listed}"
        );
        assert_eq!(hydrations, 0, "N={size}: the open hydrated the field");
        assert!(
            reads * 64 <= listed + 1_024,
            "N={size}: {reads} pages read for {listed} scalars listed"
        );
        rows.push(reads);
        PAGED_OFF.with(|off| off.set(true));
        assert_eq!(
            page(&store, None),
            first,
            "N={size}: paged and hydrated reads differ"
        );
        PAGED_OFF.with(|off| off.set(false));
    }
    assert_eq!(rows.len(), 2);
}

/// After every edit — appends, inserts at the start and the middle, deletions — every page read
/// through the projection is the page hydration reads.
#[test]
fn every_edit_leaves_the_projection_equal_to_the_hydrated_read() {
    let path = storage::testkit::Scratch::path("projection_edits.db");
    let store = open(&path);
    splice(&store, 0, 0, &"x".repeat(700), true);
    let edits: [(i64, i64, &str); 8] = [
        (700, 0, "appended"),
        (0, 0, "front"),
        (350, 0, "middle"),
        (10, 40, ""),
        (300, 0, &"y".repeat(300)),
        (0, 5, "z"),
        (600, 200, "tail"),
        (129, 1, "boundary"),
    ];
    for (index, delete, insert) in edits {
        splice(&store, index, delete, insert, false);
        HYDRATIONS.with(|count| count.set(0));
        let paged = pages(&store);
        assert_eq!(HYDRATIONS.with(Cell::get), 0, "edit at {index} hydrated");
        assert_eq!(paged, hydrated(&store), "edit at {index}");
    }
    drop(store);
    let reopened = open(&path);
    assert_eq!(pages(&reopened), hydrated(&reopened));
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

/// A drawn text of 1 to 1,500 scalars, at least one of them a `q`.
fn drawn_text(tc: &TestCase) -> String {
    const LETTERS: [char; 6] = ['q', 'a', 'z', ' ', 'é', '字'];
    let letters: Vec<usize> = tc.draw(
        gs::vecs(gs::integers::<usize>().max_value(LETTERS.len() - 1))
            .min_size(1)
            .max_size(1_500),
    );
    std::iter::once('q')
        .chain(letters.into_iter().map(|at| LETTERS[at]))
        .collect()
}

static CASE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A store at a fresh path holding `text`, reopened so nothing of it is cached.
fn reopened(text: &str) -> (std::path::PathBuf, Vec<Json>) {
    let case = CASE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = storage::testkit::Scratch::path(&format!("projection_hostile_{case}.db"));
    let store = open(&path);
    splice(&store, 0, 0, text, true);
    let expected = hydrated(&store);
    drop(store);
    (path, expected)
}

/// A root naming another manifest version, or another layout, is never served: the read that
/// finds one answers from a projection it builds in its place, so the text keeps one read path
/// and every later read pages it.
#[test]
fn a_root_that_no_longer_describes_its_text_is_rebuilt_by_the_read_that_finds_it() {
    type Tamper = fn(&EmbeddedStore) -> Result<(), storage::StorageError>;
    let tampers: [Tamper; 2] = [
        |store| store.projection_roots_rewrite(&|version, layout| (version - 1, layout.to_owned())),
        |store| store.projection_roots_rewrite(&|version, _| (version, "retired".to_owned())),
    ];
    hegel::Hegel::new(|tc: TestCase| {
        let text = drawn_text(&tc);
        let tamper = tampers[tc.draw(gs::integers::<usize>().max_value(1))];
        let (path, expected) = reopened(&text);
        let store = open(&path);
        tamper(&store).expect("tamper");
        assert_eq!(store.projection_canonical(&AT).expect("canonical"), None);
        assert_eq!(pages(&store), expected);
        let (stored, canonical) = store
            .projection_canonical(&AT)
            .expect("canonical")
            .expect("the read rebuilt the projection");
        assert_eq!(stored, canonical);
        PAGE_READS.with(|count| count.set(0));
        PAGE_BYTES.with(|count| count.set(0));
        assert_eq!(pages(&store), expected);
        assert!(PAGE_READS.with(Cell::get) > 0, "a later read did not page");
        assert!(
            PAGE_BYTES.with(Cell::get) > 0,
            "a later read counted no page bytes"
        );
    })
    .settings(support::settings(12))
    .run();
}

/// A page that does not hash to the digest its parent names refuses the read as
/// `EMBEDDED_INVARIANT`: corruption is reported, never read around by hydrating the field.
#[test]
fn a_corrupt_page_refuses_the_read_as_an_invariant() {
    hegel::Hegel::new(|tc: TestCase| {
        let text = drawn_text(&tc);
        let (path, _) = reopened(&text);
        let store = open(&path);
        corrupt_pages(&store).expect("tamper");
        HYDRATIONS.with(|count| count.set(0));
        let refused = try_page(&store, None).expect_err("a corrupt page was served");
        assert_eq!(refused.code(), "EMBEDDED_INVARIANT", "{refused}");
        assert_eq!(HYDRATIONS.with(Cell::get), 0, "the read hydrated around it");
    })
    .settings(support::settings(12))
    .run();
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
/// 10x the text, never the text whole.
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
            assert_eq!(pages(&store), hydrated(&store));
            Work::new().with("pages", u64::try_from(written).expect("pages"))
        });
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
                        plan: json!({"commands": commands, "result": {"type": "null"}}).to_string(),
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
            let listed = ids(&pages(&store));
            let from = size / 2;
            mark(&store, &listed, &[(from, 5, true)]);
            PAGE_WRITES.with(|count| count.set(0));
            mark(&store, &listed, &[(from + 2, 5, true), (from, 3, false)]);
            let written = PAGE_WRITES.with(Cell::get);
            assert_eq!(pages(&store), hydrated(&store));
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
        let listed = ids(&pages(&store));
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
            assert_eq!(pages(&store), hydrated(&store), "after {marks:?}");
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
        assert_eq!(pages(&store), hydrated(&store));
    }
    for (small, large) in rows[0].iter().zip(&rows[1]) {
        assert!(*large <= 8, "an edit at 100k wrote {large} pages");
        assert!(
            *large <= small + 2,
            "an edit wrote {large} pages at 100k vs {small} at 4k"
        );
    }
}

/// Past the page byte bound a text list page is the same page whatever the text's length, so a
/// fresh open and its first page read the same pages and bytes at 1M scalars as at 4M, and no
/// more than the bound allows.
#[test]
#[ignore = "release past-cap gate: builds 1M and 4M scalar texts"]
fn past_the_page_cap_a_first_page_reads_a_constant() {
    let mut rows = Vec::new();
    for size in [1_048_576_usize, 4_194_304] {
        let path = storage::testkit::Scratch::path(&format!("projection_cap_{size}.db"));
        let store = open(&path);
        for at in (0..size).step_by(4_096) {
            let chunk: String = (0..4_096)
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
        drop(store);
        let store = open(&path);
        HYDRATIONS.with(|count| count.set(0));
        PAGE_READS.with(|count| count.set(0));
        PAGE_BYTES.with(|count| count.set(0));
        let first = page(&store, None);
        let reads = PAGE_READS.with(Cell::get);
        let bytes = PAGE_BYTES.with(Cell::get);
        eprintln!("PROJECTION_CAP N={size} page_reads={reads} page_bytes={bytes}");
        assert_eq!(HYDRATIONS.with(Cell::get), 0, "N={size} hydrated");
        assert_eq!(first["isDone"], false);
        rows.push((reads, bytes));
    }
    // The page lists the same scalars at both lengths; where the order happened to split the
    // chunks holding them may differ by a few leaves, never with the text's length.
    let within = |small: usize, large: usize| large.abs_diff(small) * 20 <= small;
    assert!(
        within(rows[0].0, rows[1].0) && within(rows[0].1, rows[1].1),
        "the first page read differs between 1M and 4M: {rows:?}"
    );
    // A page lists at most MAX_PAGE_BYTES of text; each leaf holds at least one scalar and each
    // chunk page and interior at least one leaf, so three pages per listed scalar is the ceiling,
    // and the bytes read are the pages' encodings of those scalars.
    let (reads, bytes) = rows[0];
    assert!(reads <= 3 * storage::testkit::field::MAX_PAGE_BYTES / 64 + 8);
    assert!(bytes <= 256 * storage::testkit::field::MAX_PAGE_BYTES);
}

/// Every scalar the text lists, as the identity a point read names it by.
fn ids(listed: &[Json]) -> Vec<Json> {
    let mut out = Vec::new();
    for page in listed {
        for run in page["page"].as_array().expect("runs") {
            for span in run["scalars"].as_array().expect("spans") {
                let token: storage::MergeToken =
                    serde_json::from_value(span["operationId"].clone()).expect("token");
                let first = span["scalarOffset"].as_u64().expect("offset");
                for at in 0..span["count"].as_u64().expect("count") {
                    let offset = u16::try_from(first + at).expect("offset");
                    out.push(json!({
                        "bytes": base64::engine::general_purpose::STANDARD.encode(
                            merge::token::IdentityTokenValue::scalar(&token.bytes, offset).expect("scalar")
                        ),
                        "key": merge::token::IdentityTokenValue::scalar_key(&token.bytes, offset).expect("key"),
                        "operationId": span["operationId"],
                        "scalarOffset": offset,
                    }));
                }
            }
        }
    }
    out
}

fn get(store: &EmbeddedStore, id: &Json) -> Json {
    let result = store
        .merge()
        .materialized()
        .read(
            &AT,
            MergeMaterializedReadRequest::from_json(
                &json!({"address": {"kind": "text"}, "method": "get", "args": {"id": id}})
                    .to_string(),
            )
            .expect("request"),
        )
        .expect("read");
    serde_json::from_str(&result.into_json()).expect("json")
}

/// A point read by identity answers from the projection exactly what hydration answers, for
/// every listed scalar, and for one an edit retracted; every scalar the text still lists reads.
#[test]
fn point_reads_by_identity_equal_the_hydrated_read() {
    let path = storage::testkit::Scratch::path("projection_get.db");
    let store = open(&path);
    splice(&store, 0, 0, &"g".repeat(300), true);
    splice(&store, 0, 0, "front", false);
    splice(&store, 150, 0, "middle", false);
    let before = ids(&pages(&store));
    splice(&store, 100, 20, "", false);
    for id in before.iter().step_by(3) {
        HYDRATIONS.with(|count| count.set(0));
        let paged = get(&store, id);
        assert_eq!(HYDRATIONS.with(Cell::get), 0, "a point read hydrated");
        PAGED_OFF.with(|off| off.set(true));
        let hydrated = get(&store, id);
        PAGED_OFF.with(|off| off.set(false));
        assert_eq!(paged, hydrated, "{id}");
    }
    assert!(
        before.iter().any(|id| get(&store, id).is_null()),
        "a retracted scalar reads as absent"
    );
    for id in ids(&pages(&store)).iter().step_by(7) {
        assert!(
            !get(&store, id).is_null(),
            "the listed scalar {id} reads as absent"
        );
    }
}

/// A point read by identity reads the root, one interior, one chunk page and the leaves of one
/// chunk, never hydrating: the same at 100k scalars as at 4k, where hydration reads the history.
#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn a_point_read_costs_one_chunk_not_the_text() {
    let mut rows = Vec::new();
    for size in [4_096_usize, 102_400] {
        let path = storage::testkit::Scratch::path(&format!("projection_point_{size}.db"));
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
        let listed = ids(&pages(&store));
        let id = &listed[listed.len() / 2];
        drop(store);
        let store = open(&path);
        HYDRATIONS.with(|count| count.set(0));
        PAGE_READS.with(|count| count.set(0));
        let paged = get(&store, id);
        let (reads, hydrations) = (PAGE_READS.with(Cell::get), HYDRATIONS.with(Cell::get));
        PAGED_OFF.with(|off| off.set(true));
        assert_eq!(get(&store, id), paged);
        PAGED_OFF.with(|off| off.set(false));
        eprintln!("PROJECTION_GET N={size} page_reads={reads} hydrations={hydrations}");
        assert_eq!(hydrations, 0);
        rows.push(reads);
    }
    assert!(
        rows[1] <= rows[0] + 2,
        "a point read grew with the text: {rows:?}"
    );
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
            let (stored, built) = store
                .projection_canonical(&AT)
                .expect("canonical")
                .expect("a projection");
            assert_eq!(stored, built, "after an edit at {index} of {length}");
        }
    })
    .settings(support::settings(30))
    .run();
}
