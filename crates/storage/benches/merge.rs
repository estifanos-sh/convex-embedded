use std::sync::atomic::{AtomicUsize, Ordering};
use storage::FieldAt;

use criterion::{black_box, criterion_group, criterion_main, BatchSize, BenchmarkId, Criterion};
use storage::{
    CommitOptions, CommitPush, EmbeddedStore, IdMapping, IdMappingContent, MergeAuthorPlan,
    MergeFieldAuthorRequest, MergeFieldDef, MergeFieldKind, MergeMaterializedReadRequest, MergeOp,
    MergeOperation, MergePositionAffinity, MergeTextMarkAffinity, MergeValue, MutationCall, RowKey,
    StoreSchema, TableDef, TablePlacement, WriteBatch,
};

static NEXT_STORE: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy)]
enum MarkShape {
    Plain,
    Single,
    Overlapping,
}

impl MarkShape {
    fn label(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Single => "single",
            Self::Overlapping => "overlapping",
        }
    }
}

struct SeededText {
    store: EmbeddedStore,
    selectors: [serde_json::Value; 3],
    later_cursor: String,
}

fn schema() -> StoreSchema {
    schema_for(MergeFieldKind::Text)
}

fn schema_for(kind: MergeFieldKind) -> StoreSchema {
    StoreSchema {
        hash: "c".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "notes".into(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: vec![MergeFieldDef {
                field: "body".into(),
                kind,
                optional: false,
                projection: None,
                member: None,
            }],
            local_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
        }],
    }
}

fn plan_store(label: &str, kind: MergeFieldKind) -> EmbeddedStore {
    let serial = NEXT_STORE.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "bench_storage_merge_{}_{}_{}.db",
        std::process::id(),
        label,
        serial
    ));
    for suffix in ["", "-wal", "-shm"] {
        let candidate = if suffix.is_empty() {
            path.clone()
        } else {
            path.with_file_name(format!(
                "{}{}",
                path.file_name().unwrap().to_string_lossy(),
                suffix
            ))
        };
        std::fs::remove_file(candidate).ok();
    }
    let store = EmbeddedStore::open(path.to_str().expect("benchmark path is UTF-8"), "", "")
        .expect("open benchmark store");
    store
        .setup(&schema_for(kind))
        .expect("set up benchmark store");
    store
        .id()
        .write(&IdMapping {
            table: "notes".into(),
            local_id: "note-1".into(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-note-1".into(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("install benchmark row provenance");
    store
}

fn author_request(kind: MergeFieldKind) -> MergeFieldAuthorRequest {
    MergeFieldAuthorRequest {
        table: "notes".into(),
        row_id: "note-1".into(),
        field: "body".into(),
        kind,
    }
}

fn author_plan(value: &serde_json::Value) -> MergeAuthorPlan {
    MergeAuthorPlan::from_json(&value.to_string()).expect("benchmark author plan is valid")
}

fn commit_authored(store: &EmbeddedStore, update: Vec<u8>, mutation_id: String) {
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".into(),
                        document_id: "note-1".into(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation: MergeOperation::FieldMerge { update },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::terminal(
                MutationCall {
                    args: "{}".into(),
                    mutation_id,
                    name: "notes:applyNativeGroup".into(),
                },
                "null",
                true,
                None,
            ),
        )
        .expect("commit benchmark authored update");
}

fn fresh_path(scalars: usize, shape: MarkShape) -> String {
    let serial = NEXT_STORE.fetch_add(1, Ordering::Relaxed);
    let name = format!(
        "bench_merge_text_{}_{scalars}_{}_{serial}.db",
        std::process::id(),
        shape.label()
    );
    let path = std::env::temp_dir().join(name);
    for suffix in ["", "-wal", "-shm"] {
        let candidate = if suffix.is_empty() {
            path.clone()
        } else {
            path.with_file_name(format!(
                "{}{}",
                path.file_name().unwrap().to_string_lossy(),
                suffix
            ))
        };
        std::fs::remove_file(candidate).ok();
    }
    path.to_string_lossy().into_owned()
}

#[allow(
    clippy::too_many_lines,
    reason = "the seed performs the complete public author, commit, and cursor lifecycle outside timed reads"
)]
fn seeded(scalars: usize, shape: MarkShape) -> SeededText {
    let store =
        EmbeddedStore::open(&fresh_path(scalars, shape), "", "").expect("open benchmark store");
    store.setup(&schema()).expect("set up benchmark store");
    store
        .id()
        .write(&IdMapping {
            table: "notes".into(),
            local_id: "note-1".into(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-note-1".into(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("install benchmark row provenance");
    let mut draft = store
        .merge()
        .author()
        .open(MergeFieldAuthorRequest {
            table: "notes".into(),
            row_id: "note-1".into(),
            field: "body".into(),
            kind: MergeFieldKind::Text,
        })
        .expect("open benchmark author");
    let start = draft
        .position_capture(None, None, 0, MergePositionAffinity::Left)
        .expect("capture text start");
    let insertion = draft
        .text_insert_at(None, &start, "a".repeat(scalars))
        .expect("insert benchmark text");
    let selectors = [0, scalars / 2, scalars - 1].map(|index| {
        serde_json::to_value(&insertion.scalars[index]).expect("scalar selector serializes")
    });
    match shape {
        MarkShape::Plain => {}
        MarkShape::Single => {
            draft
                .text_mark_assign(
                    None,
                    &insertion.scalars,
                    "bold",
                    MergeValue::Boolean { value: true },
                    fixed_affinity(),
                )
                .expect("mark benchmark text");
        }
        MarkShape::Overlapping => add_overlapping_marks(&mut draft, &insertion.scalars),
    }
    let encoded = store
        .merge()
        .author()
        .encode(draft)
        .expect("encode benchmark text");
    store
        .doc().commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".into(),
                        document_id: "note-1".into(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation: MergeOperation::FieldMerge {
                        update: encoded.update,
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::terminal(
                MutationCall {
                    args: "{}".into(),
                    mutation_id: "benchmark-text".into(),
                    name: "notes:applyNativeGroup".into(),
                },
                "null",
                true,
                Some(CommitPush {
                    mutation_id: "benchmark-text".into(),
                    json: r#"{"mutationId":"benchmark-text","commitSeq":0,"merge":[],"revisionCheckpoints":[]}"#.into(),
                    now_ms: 1,
                    after_images_commit_ts: false,
                }),
            ),
        )
        .expect("persist benchmark text");
    let first_page: serde_json::Value = serde_json::from_str(&materialized_json(
        &store,
        &request(
            "list",
            &serde_json::json!({
                "position": null,
                "paginationOpts": {"numItems": 16, "cursor": null},
            }),
        ),
    ))
    .expect("benchmark list is JSON");
    let later_cursor = first_page
        .get("continueCursor")
        .and_then(serde_json::Value::as_str)
        .filter(|cursor| !cursor.is_empty())
        .map_or_else(
            || panic!("benchmark text has no later cursor: {first_page}"),
            str::to_owned,
        );
    SeededText {
        store,
        selectors,
        later_cursor,
    }
}

fn fixed_affinity() -> MergeTextMarkAffinity {
    MergeTextMarkAffinity {
        start: storage::MergeMarkBoundaryAffinity::Fixed,
        end: storage::MergeMarkBoundaryAffinity::Fixed,
    }
}

fn expand_affinity() -> MergeTextMarkAffinity {
    MergeTextMarkAffinity {
        start: storage::MergeMarkBoundaryAffinity::Expand,
        end: storage::MergeMarkBoundaryAffinity::Expand,
    }
}

fn add_overlapping_marks(
    draft: &mut storage::MergeFieldDraft,
    scalars: &[storage::MergeScalarSelector],
) {
    let quarter = scalars.len() / 4;
    let middle = scalars.len() / 2;
    let three_quarters = quarter * 3;
    for (range, key, value, affinity) in [
        (
            scalars,
            "style",
            MergeValue::String {
                value: "base".to_owned(),
            },
            fixed_affinity(),
        ),
        (
            &scalars[quarter..],
            "style",
            MergeValue::String {
                value: "trailing".to_owned(),
            },
            expand_affinity(),
        ),
        (
            &scalars[quarter..three_quarters],
            "style",
            MergeValue::String {
                value: "middle".to_owned(),
            },
            fixed_affinity(),
        ),
        (
            &scalars[..middle],
            "color",
            MergeValue::String {
                value: "red".to_owned(),
            },
            expand_affinity(),
        ),
        (
            &scalars[quarter..],
            "color",
            MergeValue::String {
                value: "blue".to_owned(),
            },
            fixed_affinity(),
        ),
        (
            &scalars[middle..],
            "link",
            MergeValue::String {
                value: "https://example.invalid".to_owned(),
            },
            fixed_affinity(),
        ),
        (
            &scalars[quarter..three_quarters],
            "comment",
            MergeValue::Boolean { value: true },
            expand_affinity(),
        ),
    ] {
        draft
            .text_mark_assign(None, range, key, value, affinity)
            .expect("overlapping benchmark mark");
    }
    draft
        .text_mark_retract(
            None,
            &scalars[quarter..three_quarters],
            "comment",
            expand_affinity(),
        )
        .expect("retract benchmark mark");
}

fn request(method: &str, args: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "address": {"kind": "text", "ref": null},
        "method": method,
        "args": args,
    })
}

fn materialized_json(store: &EmbeddedStore, request: &serde_json::Value) -> String {
    let request = MergeMaterializedReadRequest::from_json(&request.to_string())
        .expect("benchmark request is valid");
    store
        .merge()
        .materialized()
        .read(&FieldAt::new("notes", "note-1", "body"), request)
        .expect("benchmark read succeeds")
        .expect("benchmark text exists")
        .into_json()
}

fn read(store: &EmbeddedStore, request: &serde_json::Value) {
    black_box(materialized_json(store, request));
}

fn transport_overhead(c: &mut Criterion) {
    let fixture = seeded(4_096, MarkShape::Overlapping);
    let request = request(
        "list",
        &serde_json::json!({
            "position": null,
            "paginationOpts": {"numItems": 64, "cursor": null},
        }),
    );
    let request_json = request.to_string();
    let response: serde_json::Value =
        serde_json::from_str(&materialized_json(&fixture.store, &request))
            .expect("public response is JSON");
    c.bench_function("storage/materialized_text/request_decode", |b| {
        b.iter(|| {
            black_box(
                MergeMaterializedReadRequest::from_json(black_box(&request_json))
                    .expect("request remains valid"),
            )
        });
    });
    c.bench_function("storage/materialized_text/response_json_serialize", |b| {
        b.iter(|| {
            black_box(serde_json::to_string(black_box(&response)).expect("response serializes"))
        });
    });
}

#[cfg(feature = "testkit")]
fn hydration_breakdown(c: &mut Criterion) {
    let fixture = seeded(4_096, MarkShape::Overlapping);
    let request = MergeMaterializedReadRequest::from_json(
        &request(
            "list",
            &serde_json::json!({
                "position": null,
                "paginationOpts": {"numItems": 64, "cursor": null},
            }),
        )
        .to_string(),
    )
    .expect("benchmark request is valid");
    let reader = storage::testkit::merge_materialized_reader_fixture(
        &fixture.store,
        "notes",
        "note-1",
        "body",
    )
    .expect("reader fixture is available")
    .expect("text exists");
    let hydrate = || {
        fixture
            .store
            .merge()
            .field(FieldAt::new("notes", "note-1", "body"))
            .forked()
            .expect("hydration succeeds")
            .expect("hydrated text exists")
    };
    let _ = hydrate();
    c.bench_function(
        "storage/materialized_text/hydration_warm_cached_field_fork",
        |b| {
            b.iter(|| black_box(hydrate()));
        },
    );
    c.bench_function("storage/materialized_text/hydration_cold_repository", |b| {
        b.iter(|| {
            storage::testkit::merge_hydrated_cache_clear(&fixture.store);
            black_box(hydrate())
        });
    });
    c.bench_function("storage/materialized_text/reader_execute_warm", |b| {
        b.iter(|| black_box(reader.execute(request.clone()).expect("reader succeeds")));
    });
    c.bench_function("storage/materialized_text/metadata_and_cached_field", |b| {
        b.iter(|| {
            black_box(
                storage::testkit::merge_materialized_reader_fixture(
                    &fixture.store,
                    "notes",
                    "note-1",
                    "body",
                )
                .expect("reader fixture is available")
                .expect("text exists"),
            )
        });
    });
    c.bench_function("storage/materialized_text/read_transaction", |b| {
        b.iter(|| {
            storage::testkit::merge_read_transaction(&fixture.store)
                .expect("read transaction succeeds");
        });
    });
    c.bench_function("storage/materialized_text/read_metadata", |b| {
        b.iter(|| storage::testkit::merge_read_metadata(&fixture.store).expect("metadata reads"));
    });
    c.bench_function("storage/materialized_text/fork_cached_field", |b| {
        b.iter(|| {
            black_box(
                fixture
                    .store
                    .merge()
                    .field(FieldAt::new("notes", "note-1", "body"))
                    .forked()
                    .expect("field fork succeeds")
                    .expect("text exists"),
            )
        });
    });
}

#[allow(
    clippy::too_many_lines,
    reason = "one benchmark matrix keeps comparable public text operations beside their shared fixtures"
)]
fn text_reads(c: &mut Criterion) {
    for scalars in [64, 256, 1_024, 4_096] {
        let plain = seeded(scalars, MarkShape::Plain);
        let single = seeded(scalars, MarkShape::Single);
        let overlapping = seeded(scalars, MarkShape::Overlapping);
        let mut group = c.benchmark_group("storage/public_hydrated_text");
        for page_size in [1, 16, 64] {
            let list = request(
                "list",
                &serde_json::json!({
                    "position": null,
                    "paginationOpts": {"numItems": page_size, "cursor": null},
                }),
            );
            group.bench_with_input(
                BenchmarkId::new("list_plain", format!("{scalars}_page_{page_size}")),
                &list,
                |b, request| b.iter(|| read(&plain.store, request)),
            );
            group.bench_with_input(
                BenchmarkId::new(
                    "list_overlapping_marks",
                    format!("{scalars}_page_{page_size}"),
                ),
                &list,
                |b, request| b.iter(|| read(&overlapping.store, request)),
            );
        }

        let later_page = request(
            "list",
            &serde_json::json!({
                "position": null,
                "paginationOpts": {"numItems": 16, "cursor": plain.later_cursor},
            }),
        );
        group.bench_with_input(
            BenchmarkId::new("list_plain_later_page", scalars),
            &later_page,
            |b, request| b.iter(|| read(&plain.store, request)),
        );
        let later_overlapping_page = request(
            "list",
            &serde_json::json!({
                "position": null,
                "paginationOpts": {"numItems": 16, "cursor": overlapping.later_cursor},
            }),
        );
        group.bench_with_input(
            BenchmarkId::new("list_overlapping_marks_later_page", scalars),
            &later_overlapping_page,
            |b, request| b.iter(|| read(&overlapping.store, request)),
        );

        for (name, selected) in ["first", "middle", "last"]
            .into_iter()
            .zip(&plain.selectors)
        {
            let get = request("get", &serde_json::json!({"id": selected}));
            group.bench_with_input(
                BenchmarkId::new(format!("get_plain_{name}"), scalars),
                &get,
                |b, request| b.iter(|| read(&plain.store, request)),
            );
            group.bench_with_input(
                BenchmarkId::new(format!("get_overlapping_marks_{name}"), scalars),
                &get,
                |b, request| b.iter(|| read(&overlapping.store, request)),
            );
        }

        for (name, index) in [("first", 0), ("middle", scalars / 2), ("last", scalars)] {
            let capture = request(
                "position.capture",
                &serde_json::json!({
                    "index": index.to_string(),
                    "affinity": "left",
                }),
            );
            group.bench_with_input(
                BenchmarkId::new(format!("capture_plain_{name}"), scalars),
                &capture,
                |b, request| b.iter(|| read(&plain.store, request)),
            );
            group.bench_with_input(
                BenchmarkId::new(format!("capture_overlapping_marks_{name}"), scalars),
                &capture,
                |b, request| b.iter(|| read(&overlapping.store, request)),
            );
        }

        for (name, selected) in ["first", "middle", "last"]
            .into_iter()
            .zip(&overlapping.selectors)
        {
            let mark_get = request(
                "mark.get",
                &serde_json::json!({ "scalarId": selected, "key": "style" }),
            );
            group.bench_with_input(
                BenchmarkId::new(format!("mark_get_{name}"), scalars),
                &mark_get,
                |b, request| b.iter(|| read(&overlapping.store, request)),
            );
            let mark_list = request(
                "mark.list",
                &serde_json::json!({
                    "scalarId": selected,
                    "paginationOpts": {"numItems": 16, "cursor": null},
                }),
            );
            group.bench_with_input(
                BenchmarkId::new(format!("mark_list_{name}"), scalars),
                &mark_list,
                |b, request| b.iter(|| read(&overlapping.store, request)),
            );
        }
        let single_mark_get = request(
            "mark.get",
            &serde_json::json!({ "scalarId": single.selectors[0], "key": "bold" }),
        );
        group.bench_with_input(
            BenchmarkId::new("mark_get_single_first", scalars),
            &single_mark_get,
            |b, request| b.iter(|| read(&single.store, request)),
        );
        group.finish();
    }
}

fn ordered_text_author_and_materialize(c: &mut Criterion) {
    const INSERTED: &str = "The quick brown fox jumps over the lazy dog. ";
    let plan = serde_json::json!({
        "commands": [{
            "type": "textInsert",
            "slot": 0,
            "target": {"type": "root"},
            "anchor": {"type": "end"},
            "text": INSERTED,
        }],
        "result": {"type": "null"},
    });
    c.bench_function(
        "storage/merge/ordered_text_author_commit_materialize",
        |b| {
            b.iter_batched(
                || plan_store("ordered_text", MergeFieldKind::Text),
                |store| {
                    for index in 0..32 {
                        let execution = store
                            .merge()
                            .author()
                            .execute(
                                author_request(MergeFieldKind::Text),
                                author_plan(black_box(&plan)),
                            )
                            .expect("author ordered text edit");
                        commit_authored(&store, execution.update, format!("ordered-text-{index}"));
                    }
                    let mut actual = String::new();
                    let mut cursor = serde_json::Value::Null;
                    loop {
                        let materialized: serde_json::Value =
                            serde_json::from_str(&materialized_json(
                                &store,
                                &request(
                                    "list",
                                    &serde_json::json!({
                                        "position": null,
                                        "paginationOpts": {"numItems": 64, "cursor": cursor},
                                    }),
                                ),
                            ))
                            .expect("materialized text response is JSON");
                        for entry in materialized["page"]
                            .as_array()
                            .expect("materialized text page")
                        {
                            actual.push_str(entry["text"].as_str().expect("materialized text run"));
                        }
                        if materialized["isDone"] == true {
                            break;
                        }
                        cursor = materialized["continueCursor"].clone();
                    }
                    assert_eq!(actual, INSERTED.repeat(32));
                    black_box(actual);
                },
                BatchSize::SmallInput,
            );
        },
    );
}

fn text_authoring(c: &mut Criterion) {
    let plan = serde_json::json!({
        "commands": [{
            "type": "textInsert",
            "slot": 0,
            "target": {"type": "root"},
            "anchor": {"type": "end"},
            "text": "x",
        }],
        "result": {"type": "slot", "slot": 0, "output": "operation"},
    });
    let mut group = c.benchmark_group("storage/merge/text_author_warm");
    for scalars in [64, 256, 1_024, 4_096] {
        let fixture = seeded(scalars, MarkShape::Plain);
        group.bench_with_input(
            BenchmarkId::new("execute_end_insert", scalars),
            &fixture,
            |b, fixture| {
                b.iter_batched(
                    || author_plan(&plan),
                    |plan| {
                        black_box(
                            fixture
                                .store
                                .merge()
                                .author()
                                .execute(author_request(MergeFieldKind::Text), plan)
                                .expect("author text edit"),
                        );
                    },
                    BatchSize::SmallInput,
                );
            },
        );
        group.bench_with_input(
            BenchmarkId::new("capsule_end_insert", scalars),
            &fixture,
            |b, fixture| {
                b.iter(|| {
                    let mut draft = fixture
                        .store
                        .merge()
                        .author()
                        .open(author_request(MergeFieldKind::Text))
                        .expect("open transferable text author");
                    let end = draft
                        .position_capture(
                            None,
                            None,
                            u64::try_from(scalars).expect("benchmark scalar count"),
                            MergePositionAffinity::Left,
                        )
                        .expect("capture text end");
                    draft
                        .text_insert_at(None, &end, "x")
                        .expect("stage text edit");
                    black_box(
                        fixture
                            .store
                            .merge()
                            .author()
                            .encode(draft)
                            .expect("encode transferable text author"),
                    );
                });
            },
        );
    }
    group.finish();
}

fn nested_doc_plan(blocks: usize) -> serde_json::Value {
    let mut commands = vec![
        serde_json::json!({"type": "containerCreate", "slot": 0, "kind": "tree"}),
        serde_json::json!({
            "type": "mapAssign",
            "slot": 1,
            "target": {"type": "root"},
            "key": "blocks",
            "value": {
                "type": "container",
                "kind": "tree",
                "ref": {"type": "slot", "slot": 0, "output": "container"},
            },
        }),
    ];
    let mut result = vec![serde_json::json!({
        "key": "tree",
        "value": {"type": "slot", "slot": 0, "output": "container"},
    })];
    let mut parent_slot = None;
    for index in 0..blocks {
        let base = 2 + index * 6;
        commands.extend([
            serde_json::json!({"type": "containerCreate", "slot": base, "kind": "map"}),
            serde_json::json!({
                "type": "mapAssign",
                "slot": base + 1,
                "target": {"type": "slot", "slot": base},
                "key": "type",
                "value": {"type": "string", "value": "paragraph"},
            }),
            serde_json::json!({"type": "containerCreate", "slot": base + 2, "kind": "text"}),
            serde_json::json!({
                "type": "mapAssign",
                "slot": base + 3,
                "target": {"type": "slot", "slot": base},
                "key": "content",
                "value": {
                    "type": "container",
                    "kind": "text",
                    "ref": {"type": "slot", "slot": base + 2, "output": "container"},
                },
            }),
            serde_json::json!({
                "type": "textInsert",
                "slot": base + 4,
                "target": {"type": "slot", "slot": base + 2},
                "anchor": {"type": "start"},
                "text": format!("Nested editor block {index}"),
            }),
            serde_json::json!({
                "type": "treeInsert",
                "slot": base + 5,
                "target": {"type": "slot", "slot": 0},
                "parent": parent_slot.map(|slot| serde_json::json!({
                    "type": "slot",
                    "slot": slot,
                    "output": "node",
                })),
                "anchor": {"type": "start"},
                "value": {
                    "type": "container",
                    "kind": "map",
                    "ref": {"type": "slot", "slot": base, "output": "container"},
                },
            }),
        ]);
        parent_slot = Some(base + 5);
        result.push(serde_json::json!({
            "key": format!("node{index}"),
            "value": {"type": "slot", "slot": base + 5, "output": "node"},
        }));
    }
    serde_json::json!({
        "commands": commands,
        "result": {"type": "object", "entries": result},
    })
}

fn nested_doc_author_and_materialize(c: &mut Criterion) {
    let blocks = 8;
    let plan = nested_doc_plan(blocks);
    c.bench_function("storage/merge/nested_doc_author_commit_materialize", |b| {
        b.iter_batched(
            || plan_store("nested_doc", MergeFieldKind::Doc),
            |store| {
                let execution = store
                    .merge()
                    .author()
                    .execute(
                        author_request(MergeFieldKind::Doc),
                        author_plan(black_box(&plan)),
                    )
                    .expect("author nested document");
                let result = execution.result;
                commit_authored(&store, execution.update, "nested-doc".into());
                let tree = result["tree"].clone();
                let root: serde_json::Value = serde_json::from_str(&materialized_json(
                    &store,
                    &serde_json::json!({
                        "address": {"kind": "map", "ref": null},
                        "method": "get",
                        "args": {"key": "blocks"},
                    }),
                ))
                .expect("materialized root response is JSON");
                assert_eq!(root["value"]["id"], tree);
                assert_eq!(root["value"]["kind"], "tree");
                for index in 0..blocks {
                    let parent = if index == 0 {
                        serde_json::Value::Null
                    } else {
                        result[format!("node{}", index - 1)].clone()
                    };
                    let materialized: serde_json::Value = serde_json::from_str(&materialized_json(
                        &store,
                        &serde_json::json!({
                            "address": {"kind": "tree", "ref": {"id": tree, "kind": "tree"}},
                            "method": "list",
                            "args": {
                                "parentNodeId": parent,
                                "paginationOpts": {"numItems": 16, "cursor": null},
                            },
                        }),
                    ))
                    .expect("materialized tree response is JSON");
                    let page = materialized["page"]
                        .as_array()
                        .expect("materialized tree page");
                    assert_eq!(page.len(), 1);
                    assert_eq!(page[0]["id"], result[format!("node{index}")]);
                    assert_eq!(page[0]["value"]["kind"], "map");
                    black_box(materialized);
                }
            },
            BatchSize::SmallInput,
        );
    });
}

criterion_group!(
    benches,
    ordered_text_author_and_materialize,
    text_authoring,
    nested_doc_author_and_materialize,
    text_reads,
    transport_overhead
);
#[cfg(feature = "testkit")]
criterion_group!(hydration_benches, hydration_breakdown);
#[cfg(feature = "testkit")]
criterion_main!(benches, hydration_benches);
#[cfg(not(feature = "testkit"))]
criterion_main!(benches);
