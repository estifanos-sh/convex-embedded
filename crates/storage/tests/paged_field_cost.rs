//! A paged text field grown to 1 MiB in 16 KiB groups, authored and committed the way the browser
//! worker does it. Each group's transient peak and retained growth are allocation-counted on this
//! thread, so the gate fails when a group's cost scales with the history before it.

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
    static LIVE: Cell<usize> = const { Cell::new(0) };
    static PEAK: Cell<usize> = const { Cell::new(0) };
    static COUNT: Cell<usize> = const { Cell::new(0) };
}

struct Tracking;

unsafe impl GlobalAlloc for Tracking {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        COUNT.with(|count| count.set(count.get() + 1));
        LIVE.with(|live| {
            let now = live.get().wrapping_add(layout.size());
            live.set(now);
            PEAK.with(|peak| peak.set(peak.get().max(now)));
        });
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.with(|live| live.set(live.get().wrapping_sub(layout.size())));
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: Tracking = Tracking;

const CHUNK: usize = 16 * 1024;
const GROUPS: usize = 64;

/// Bytes live after `f`, and its peak, both above the live bytes before it.
fn measure<R>(f: impl FnOnce() -> R) -> (isize, usize, R) {
    let start = LIVE.with(Cell::get);
    PEAK.with(|peak| peak.set(start));
    let result = f();
    let end = LIVE.with(Cell::get);
    let peak = PEAK.with(Cell::get);
    (
        end.cast_signed() - start.cast_signed(),
        peak - start,
        result,
    )
}

fn store() -> EmbeddedStore {
    let path = storage::testkit::Scratch::path("paged-field-cost");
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
                    name: "notes:bodyApply".to_owned(),
                },
                "null",
                true,
                None,
            ),
        )
        .expect("commit");
}

#[test]
fn a_paged_group_costs_its_own_size_not_the_history_before_it() {
    let store = store();
    let created = store
        .merge()
        .author()
        .execute(
            request(),
            plan(json!({"commands": [
                {"type": "containerCreate", "slot": 0, "kind": "text"},
                {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "body",
                 "value": {"type": "container", "kind": "text", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
            ], "result": {"type": "slot", "slot": 0, "output": "container"}})),
        )
        .expect("create text");
    let text = created.result.clone();
    commit(&store, created.update, "create");
    let chunk = "x".repeat(CHUNK);
    let mut samples = Vec::with_capacity(GROUPS);
    for group in 0..GROUPS {
        let (author_net, author_peak, executed) = measure(|| {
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
                        "text": chunk,
                    }]})),
                )
                .expect("insert")
        });
        let update = executed.update;
        let (commit_net, commit_peak, ()) =
            measure(|| commit(&store, update, &format!("group-{group}")));
        eprintln!(
            "PAGED group={} authorNetKiB={} authorPeakKiB={} commitNetKiB={} commitPeakKiB={}",
            group + 1,
            author_net / 1024,
            author_peak / 1024,
            commit_net / 1024,
            commit_peak / 1024
        );
        samples.push((author_net, author_peak, commit_net, commit_peak));
    }
    let early = &samples[4..12];
    let late = &samples[GROUPS - 8..];
    let worst = |rows: &[(isize, usize, isize, usize)],
                 pick: fn(&(isize, usize, isize, usize)) -> usize| {
        rows.iter().map(pick).max().unwrap_or(0)
    };
    for (name, pick) in [
        (
            "author peak",
            (|row: &(isize, usize, isize, usize)| row.1) as fn(&_) -> usize,
        ),
        ("commit peak", |row| row.3),
        ("author retained", |row| row.0.max(0).cast_unsigned()),
        ("commit retained", |row| row.2.max(0).cast_unsigned()),
    ] {
        let (before, after) = (worst(early, pick), worst(late, pick));
        assert!(
            after <= before * 2 + 64 * 1024,
            "{name} grew with history: {} KiB early, {} KiB at 1 MiB",
            before / 1024,
            after / 1024
        );
    }
}

/// Every text run of the field's text container, page by page.
fn text_bytes(store: &EmbeddedStore, text: &Value) -> usize {
    let mut cursor: Option<String> = None;
    let mut bytes = 0;
    loop {
        let result = store
            .merge()
            .materialized()
            .read(
                &FieldAt::new("notes", "note-1", "body"),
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
        let page: Value = serde_json::from_str(&result.into_json()).expect("json");
        for run in page["page"].as_array().expect("runs") {
            let run = run["text"].as_str().expect("text");
            assert!(
                run.bytes().all(|byte| byte == b'x'),
                "the follower's text changed"
            );
            bytes += run.len();
        }
        if page["isDone"].as_bool().expect("isDone") {
            return bytes;
        }
        cursor = Some(page["continueCursor"].as_str().expect("cursor").to_owned());
    }
}

/// A follower that has never held the field receives the leader's groups as forwarded updates and
/// reads the same text: the first update creates its manifest, and its first read derives lineage.
#[test]
fn a_follower_reads_the_forwarded_field_exactly() {
    let leader = store();
    let created = leader
        .merge()
        .author()
        .execute(
            request(),
            plan(json!({"commands": [
                {"type": "containerCreate", "slot": 0, "kind": "text"},
                {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "body",
                 "value": {"type": "container", "kind": "text", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
            ], "result": {"type": "slot", "slot": 0, "output": "container"}})),
        )
        .expect("create text");
    let text = created.result.clone();
    let mut updates = vec![created.update.clone()];
    commit(&leader, created.update, "create");
    for group in 0..16 {
        let executed = leader
            .merge()
            .author()
            .execute(
                request(),
                plan(json!({"commands": [{
                    "type": "textInsert",
                    "slot": 0,
                    "target": {"type": "external", "token": text},
                    "anchor": {"type": "end"},
                    "text": "x".repeat(CHUNK),
                }]})),
            )
            .expect("insert");
        updates.push(executed.update.clone());
        commit(&leader, executed.update, &format!("group-{group}"));
    }
    let follower = store();
    for (index, update) in updates.into_iter().enumerate() {
        commit(&follower, update, &format!("forwarded-{index}"));
    }
    assert_eq!(text_bytes(&leader, &text), 16 * CHUNK);
    assert_eq!(text_bytes(&follower, &text), 16 * CHUNK);
}

/// What a paged field keeps per character once its groups are committed: the field's history,
/// its engine, and the order an author reads. Measured on the committing thread across 1 MiB of
/// 16 KiB groups. The author order held one 27-byte identity per character, in chunks that kept
/// their splice slack, which came to about 72 bytes; it now holds one stretch per insert. The
/// engine held every inserted character decoded as a 4-byte `char`; an ASCII insertion now reads
/// them from the operation it keeps. What is left is the text itself, once in the field's groups,
/// once in the engine's, and once in the frames.
#[test]
fn a_paged_field_retains_its_text_not_a_copy_per_character() {
    const RETAINED_TENTHS_PER_CHARACTER: usize = 40;
    let store = store();
    let created = store
        .merge()
        .author()
        .execute(
            request(),
            plan(json!({"commands": [
                {"type": "containerCreate", "slot": 0, "kind": "text"},
                {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "body",
                 "value": {"type": "container", "kind": "text", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
            ], "result": {"type": "slot", "slot": 0, "output": "container"}})),
        )
        .expect("create text");
    let text = created.result.clone();
    commit(&store, created.update, "create");
    let chunk = "x".repeat(CHUNK);
    let (retained, _, ()) = measure(|| {
        for group in 0..GROUPS {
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
                        "text": chunk,
                    }]})),
                )
                .expect("insert");
            commit(&store, executed.update, &format!("group-{group}"));
        }
    });
    let tenths = retained.max(0).cast_unsigned() * 10 / (GROUPS * CHUNK);
    let per_character = format!("{}.{}", tenths / 10, tenths % 10);
    eprintln!(
        "PAGED retained {} KiB, {per_character} bytes per character",
        retained / 1024
    );
    assert!(
        tenths <= RETAINED_TENTHS_PER_CHARACTER,
        "a paged field retains {per_character} bytes per character"
    );
}

/// Allocations one keystroke's author and commit make, after `groups` single-character groups.
fn keystroke_allocations(groups: usize) -> (usize, usize) {
    let store = store();
    let created = store
        .merge()
        .author()
        .execute(
            request(),
            plan(json!({"commands": [
                {"type": "containerCreate", "slot": 0, "kind": "text"},
                {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "body",
                 "value": {"type": "container", "kind": "text", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
            ], "result": {"type": "slot", "slot": 0, "output": "container"}})),
        )
        .expect("create text");
    let text = created.result.clone();
    commit(&store, created.update, "create");
    let keystroke = |store: &EmbeddedStore| {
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
                    "text": "y",
                }]})),
            )
            .expect("keystroke")
            .update
    };
    for group in 0..groups {
        commit(&store, keystroke(&store), &format!("fill-{group}"));
    }
    let mut authored = Vec::new();
    let mut committed = Vec::new();
    for step in 0..8 {
        let before = COUNT.with(Cell::get);
        let update = keystroke(&store);
        let between = COUNT.with(Cell::get);
        commit(&store, update, &format!("key-{step}"));
        authored.push(between - before);
        committed.push(COUNT.with(Cell::get) - between);
    }
    // The least of eight: a commit that lands on the WAL's periodic checkpoint allocates for it,
    // and that is the log's cadence, not the field's history.
    (
        authored.into_iter().min().unwrap_or(0),
        committed.into_iter().min().unwrap_or(0),
    )
}

/// A keystroke is a run of one scalar. Its author and commit allocate for the keystroke, not for
/// the single-scalar runs before it: each writes one path through the persistent trees and SQLite
/// b-trees it touches, whose depth is all that may grow, and across sixty-four times the history
/// that stays within a tenth.
#[test]
fn a_keystroke_allocates_the_same_after_thirty_times_the_groups() {
    let [small, middle, large] = [50, 400, 3_200].map(keystroke_allocations);
    eprintln!("PAGED keystroke allocations at 50 {small:?}, 400 {middle:?}, 3200 {large:?}");
    assert!(
        large.0 <= small.0 + small.0 / 10 && large.1 <= small.1 + small.1 / 10,
        "a keystroke's allocations grew with the groups: {small:?}, {middle:?}, {large:?}"
    );
}
