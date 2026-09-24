use std::sync::atomic::{AtomicUsize, Ordering};
#[path = "../tests/support/mod.rs"]
mod support;
use storage::FieldAt;
use support::terminal_options;

use criterion::{black_box, criterion_group, criterion_main, BatchSize, Criterion};
use storage::{
    EmbeddedStore, IdMapping, IdMappingContent, MergeAuthorPlan, MergeFieldAuthorRequest,
    MergeFieldDef, MergeFieldKind, MergeMaterializedReadRequest, MergeOp, MergeOperation,
    MutationCall, RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
};

static NEXT_STORE: AtomicUsize = AtomicUsize::new(0);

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
                paged: false,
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
            &terminal_options(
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

#[allow(
    clippy::too_many_lines,
    reason = "the seed performs the complete public author, commit, and cursor lifecycle outside timed reads"
)]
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

#[allow(
    clippy::too_many_lines,
    reason = "one benchmark matrix keeps comparable public text operations beside their shared fixtures"
)]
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
    nested_doc_author_and_materialize
);
criterion_main!(benches);
