use std::sync::atomic::{AtomicU64, Ordering};
mod support;
use storage::FieldAt;

use storage::{
    ColValue, ColumnDef, CommitOptions, DocWrite, MergeFieldDef, MergeOp, RowKey, TableDef,
    TablePlacement, WriteBatch,
};
use storage::{EmbeddedStore, MergeFieldKind, MergeOperation, StoreSchema};

static NEXT_PATH: AtomicU64 = AtomicU64::new(0);

/// A store path for one test. It is named by the process id, and ids are reused, so a store an
/// earlier process left there is cleared first: every test starts from an empty store.
fn fresh(label: &str) -> std::path::PathBuf {
    let sequence = NEXT_PATH.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "convex_embedded_{label}_{}_{sequence}.db",
        std::process::id()
    ));
    clear(&path);
    path
}

/// Removes the store at `path` and every file beside it that names it.
fn clear(path: &std::path::Path) {
    let (Some(directory), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let name = name.to_string_lossy();
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(name.as_ref())
        {
            std::fs::remove_file(entry.path()).ok();
        }
    }
}

/// Whatever an earlier process left at a reused path is gone before the next test opens it; a
/// store seeded there twice would read its seed doubled.
#[test]
fn a_store_left_at_a_reused_path_does_not_carry_into_the_next_test() {
    let path = fresh("reused_path");
    seed_text_document(&document_store(&path, MergeFieldKind::Text));
    clear(&path);
    let store = document_store(&path, MergeFieldKind::Text);
    seed_text_document(&store);
    assert_eq!(document_body(&store, "the reopened body"), "history");
}

fn document_store(path: &std::path::Path, kind: MergeFieldKind) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "")
        .expect("open document store");
    store
        .setup(&StoreSchema {
            hash: "1".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                name: "issues".to_owned(),
                placement: TablePlacement::Replicated,
                columns: vec![ColumnDef {
                    name: "title".to_owned(),
                    field: None,
                }],
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind,
                    optional: false,
                    projection: None,
                    member: None,
                }],
                local_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
            }],
        })
        .expect("setup document schema");
    store
}

fn document_input(kind: MergeFieldKind) -> &'static str {
    match kind {
        MergeFieldKind::Text => r#"{"body":"","title":"draft"}"#,
        MergeFieldKind::Count => r#"{"body":0,"title":"draft"}"#,
        MergeFieldKind::Set => r#"{"body":[],"title":"draft"}"#,
        MergeFieldKind::Doc => r#"{"body":{},"title":"draft"}"#,
    }
}

fn document_body(store: &EmbeddedStore, context: &str) -> serde_json::Value {
    serde_json::from_str::<serde_json::Value>(
        &store
            .doc()
            .read("issues", "row-1")
            .expect(context)
            .expect(context),
    )
    .expect(context)["body"]
        .clone()
}

/// A row inserted and spliced by one mutation must seed its merge field with the value the insert
/// supplied — the pre-op value the server's `consume()` compares a carried seed against — and then
/// apply the splice exactly once.
///
#[test]
fn same_batch_insert_and_splice_seeds_the_inserted_value_and_applies_the_op_once() {
    let path = fresh("merge_insert_splice");
    let store = document_store(&path, MergeFieldKind::Text);
    let row = RowKey {
        table: "issues".to_owned(),
        document_id: "row-1".to_owned(),
    };
    let committed = store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "issues".to_owned(),
                    id: "row-1".to_owned(),
                    // The runtime stages the post-splice value, exactly as `text.splice` does.
                    data: r#"{"body":"hello world","title":"draft"}"#.to_owned(),
                    cols: vec![("title".to_owned(), ColValue::Text("draft".to_owned()))],
                    creation_time: 1.0,
                }],
                merge_ops: vec![MergeOp {
                    row: row.clone(),
                    field: "body".to_owned(),
                    seed: Some(serde_json::json!("hello")),
                    operation: MergeOperation::TextSplice {
                        index: 5,
                        delete: 0,
                        insert: " world".to_owned(),
                    },
                }],
                fresh_ids: vec![row],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("commit an insert and a splice in one batch");

    assert_eq!(
        committed
            .merge_ops
            .first()
            .expect("one merge effect")
            .intent["seed"],
        serde_json::json!("hello")
    );
    assert_eq!(
        document_body(&store, "read the spliced row"),
        serde_json::json!("hello world")
    );
}

#[test]
fn same_batch_operations_seed_once_then_apply_in_order() {
    let path = fresh("merge_two_splices");
    let store = document_store(&path, MergeFieldKind::Text);
    let row = RowKey {
        table: "issues".to_owned(),
        document_id: "row-1".to_owned(),
    };
    let committed = store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "issues".to_owned(),
                    id: "row-1".to_owned(),
                    data: r#"{"body":"hello first second","title":"draft"}"#.to_owned(),
                    cols: vec![("title".to_owned(), ColValue::Text("draft".to_owned()))],
                    creation_time: 1.0,
                }],
                merge_ops: vec![
                    MergeOp {
                        row: row.clone(),
                        field: "body".to_owned(),
                        seed: Some(serde_json::json!("hello")),
                        operation: MergeOperation::TextSplice {
                            index: 5,
                            delete: 0,
                            insert: " first".to_owned(),
                        },
                    },
                    MergeOp {
                        row: row.clone(),
                        field: "body".to_owned(),
                        seed: Some(serde_json::json!("hello first")),
                        operation: MergeOperation::TextSplice {
                            index: 11,
                            delete: 0,
                            insert: " second".to_owned(),
                        },
                    },
                ],
                fresh_ids: vec![row],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("commit two splices on the first collaborative write");

    assert_eq!(committed.merge_ops.len(), 2);
    assert_eq!(
        committed.merge_ops[0].intent["seed"],
        serde_json::json!("hello")
    );
    assert!(committed.merge_ops[1].intent.get("seed").is_none());
    assert_eq!(
        document_body(&store, "read the twice-spliced row"),
        serde_json::json!("hello first second")
    );
}

fn document_target(hash: char, kind: MergeFieldKind) -> StoreSchema {
    StoreSchema {
        hash: hash.to_string().repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "issues".to_owned(),
            placement: TablePlacement::Replicated,
            columns: vec![ColumnDef {
                name: "title".to_owned(),
                field: None,
            }],
            merge_fields: vec![MergeFieldDef {
                field: "body".to_owned(),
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

fn seed_text_document(store: &EmbeddedStore) {
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "issues".to_owned(),
                    id: "row-1".to_owned(),
                    data: document_input(MergeFieldKind::Text).to_owned(),
                    cols: vec![("title".to_owned(), ColValue::Text("draft".to_owned()))],
                    creation_time: 1.0,
                }],
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "issues".to_owned(),
                        document_id: "row-1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::TextSplice {
                        index: 0,
                        delete: 0,
                        insert: "history".to_owned(),
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("commit seed document");
}

/// The finalize reset deliberately leaves the merge repository standing, so the copy it rewinds
/// replays over rows that already exist. Every copy write must therefore be an idempotent upsert.
#[test]
fn a_rewound_candidate_copy_replays_over_the_repository_the_reset_left_standing() {
    let path = fresh("merge_replayed_copy");
    let store = document_store(&path, MergeFieldKind::Text);
    seed_text_document(&store);
    let source_effects = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("issues", "row-1", "body"), 0, None, 8)
        .map(|page| page.entries)
        .expect("read source effects");
    assert_eq!(source_effects.len(), 1);
    let target = document_target('2', MergeFieldKind::Text);
    let candidate = store
        .migration()
        .prepare(&target)
        .expect("prepare candidate");
    let generation = candidate.candidate_generation;
    while !store
        .migration()
        .copy()
        .step(generation)
        .expect("copy")
        .done
    {}
    store
        .migration()
        .policy()
        .write(
            generation,
            r#"{"collectComplete":true,"thresholds":[],"cursor":null}"#,
        )
        .expect("queue policy");
    store
        .migration()
        .finalize(&target, generation)
        .expect("finalize prepare");

    // A process that dies between finalization and cutover reopens here: the resume path resets the
    // candidate projection again and the driver replays every copy phase from the start.
    let resumed = store
        .migration()
        .prepare(&target)
        .expect("resume candidate");
    assert!(resumed.resumed);
    assert_eq!(resumed.candidate_generation, generation);
    while !store
        .migration()
        .copy()
        .step(generation)
        .expect("replayed copy")
        .done
    {}

    store
        .migration()
        .bind(&target, generation)
        .expect("bind candidate");
    while !store
        .migration()
        .materialize()
        .step(generation)
        .expect("materialize")
        .done
    {}
    let copied = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("issues", "row-1", "body"), 0, None, 8)
        .map(|page| page.entries)
        .expect("read replayed effects");
    store.migration().unbind().expect("unbind candidate");
    assert_eq!(copied, source_effects);
}

/// A merge field's kind is part of its durable identity. The copy refuses the change before anything
/// is published, naming the row and both kinds, instead of carrying state a later read cannot
/// interpret.
#[test]
fn a_merge_kind_change_refuses_the_candidate_copy_and_preserves_the_active_store() {
    let path = fresh("merge_kind_change");
    let store = document_store(&path, MergeFieldKind::Text);
    seed_text_document(&store);
    let target = document_target('3', MergeFieldKind::Doc);
    let candidate = store
        .migration()
        .prepare(&target)
        .expect("prepare candidate");
    let generation = candidate.candidate_generation;
    let error = loop {
        match store.migration().copy().step(generation) {
            Ok(step) => assert!(!step.done, "the copy accepted a merge field kind change"),
            Err(error) => break error.to_string(),
        }
    };

    for expected in [
        "issues.body",
        "row-1",
        "text",
        "doc",
        &format!("generation {generation}"),
        "new field name",
    ] {
        assert!(error.contains(expected), "{error} omits {expected}");
    }
    assert_eq!(document_body(&store, "preserved active body"), "history");
}

/// A field that gains merge status has no causal state to reinterpret, so the copy must carry the
/// migration through rather than treat it as the kind change it superficially resembles.
#[test]
fn a_plain_field_that_becomes_a_merge_field_migrates_without_refusing_the_copy() {
    let path = fresh("merge_seeded_kind");
    let store = document_store(&path, MergeFieldKind::Text);
    seed_text_document(&store);
    let source_effects = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("issues", "row-1", "body"), 0, None, 8)
        .map(|page| page.entries)
        .expect("read source effects");
    assert_eq!(source_effects.len(), 1);
    let mut target = document_target('4', MergeFieldKind::Text);
    target.tables[0].merge_fields.push(MergeFieldDef {
        field: "title".to_owned(),
        kind: MergeFieldKind::Text,
        optional: false,
        projection: None,
        member: None,
    });
    let candidate = support::prepare_migration(&store, &target).expect("copy candidate");
    let generation = candidate.candidate_generation;
    store
        .migration()
        .policy()
        .write(
            generation,
            r#"{"collectComplete":true,"thresholds":[],"cursor":null}"#,
        )
        .expect("queue policy");
    store
        .migration()
        .finalize(&target, generation)
        .expect("finalize prepare");
    store
        .migration()
        .bind(&target, generation)
        .expect("bind candidate");
    while !store
        .migration()
        .materialize()
        .step(generation)
        .expect("materialize")
        .done
    {}
    store.migration().unbind().expect("unbind candidate");
    store
        .migration()
        .cutover(&target, generation)
        .expect("cut over");

    // The field that kept its kind kept its history; the field that gained merge status starts with
    // none, which is what lets its first edit seed from the row's stored plain value.
    assert_eq!(
        store
            .merge()
            .effect()
            .list_after(&FieldAt::new("issues", "row-1", "body"), 0, None, 8)
            .map(|page| page.entries)
            .expect("read migrated effects"),
        source_effects
    );
    assert!(store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", "row-1", "title"))
        .expect("read title manifest")
        .is_none());
}

/// Refusing a kind change is only tolerable because declaring the field under a different name is a
/// migration that goes through. The abandoned field's state is retained, not discarded: it stays
/// dormant in the new generation, so a later release can declare it again and reclaim it.
#[test]
fn a_merge_field_the_target_stops_declaring_migrates_and_keeps_its_state_dormant() {
    let path = fresh("merge_dormant");
    let store = document_store(&path, MergeFieldKind::Text);
    seed_text_document(&store);
    let source_effects = store
        .merge()
        .effect()
        .list_after(&FieldAt::new("issues", "row-1", "body"), 0, None, 8)
        .map(|page| page.entries)
        .expect("read source effects");
    assert_eq!(source_effects.len(), 1);
    let source_manifest = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", "row-1", "body"))
        .expect("read source manifest")
        .expect("source manifest is present");

    // `body: e.text()` is replaced by `note: e.doc()` under a new name, exactly the remedy the
    // kind-change refusal names.
    let mut target = document_target('5', MergeFieldKind::Text);
    target.tables[0].merge_fields = vec![MergeFieldDef {
        field: "note".to_owned(),
        kind: MergeFieldKind::Doc,
        optional: false,
        projection: None,
        member: None,
    }];
    let candidate = support::prepare_migration(&store, &target).expect("copy candidate");
    let generation = candidate.candidate_generation;
    store
        .migration()
        .policy()
        .write(
            generation,
            r#"{"collectComplete":true,"thresholds":[],"cursor":null}"#,
        )
        .expect("queue policy");
    store
        .migration()
        .finalize(&target, generation)
        .expect("finalize prepare");
    store
        .migration()
        .bind(&target, generation)
        .expect("bind candidate");
    while !store
        .migration()
        .materialize()
        .step(generation)
        .expect("materialize")
        .done
    {}
    store.migration().unbind().expect("unbind candidate");
    store
        .migration()
        .cutover(&target, generation)
        .expect("cut over");

    assert_eq!(
        store
            .merge()
            .manifest()
            .read(&FieldAt::new("issues", "row-1", "body"))
            .expect("read dormant manifest"),
        Some(source_manifest)
    );
    assert_eq!(
        store
            .merge()
            .effect()
            .list_after(&FieldAt::new("issues", "row-1", "body"), 0, None, 8)
            .map(|page| page.entries)
            .expect("read dormant effects"),
        source_effects
    );
}

/// A cold first pull writes its rows through a batched seed path. That path must strip declared
/// merge fields exactly like every other durable write: a server row's plain value for a merge field
/// is not that field's causal state, and surfacing it makes the app edit content the merge does not
/// have.
#[test]
fn a_cold_pull_seed_does_not_leave_plain_values_in_a_merge_field() {
    use storage::{AuthoritativeRow, RemoteMember, RemotePageWrite};

    let path = fresh("cold_seed");
    let store = document_store(&path, MergeFieldKind::Text);

    // The seed path engages only on a cold store and only above its batch floor.
    let count = 64;
    let members = (0..count)
        .map(|ordinal| RemoteMember {
            table: "issues".to_owned(),
            server_document_id: format!("srv-{ordinal}"),
        })
        .collect::<Vec<_>>();
    let projections = (0..count)
        .map(|ordinal| AuthoritativeRow {
            table: "issues".to_owned(),
            local_document_id: None,
            server_document_id: format!("srv-{ordinal}"),
            plain_hash: format!("plain:{ordinal}"),
            projection_hash: format!("projection:{ordinal}"),
            current_root_id: None,
            current_node_id: None,
            row: Some(format!(
                r#"{{"_id":"srv-{ordinal}","_creationTime":1,"title":"draft","body":"stale plain"}}"#
            )),
            logical_clock: Some(1.0),
            received_time: 1,
        })
        .collect::<Vec<_>>();

    store
        .remote()
        .page()
        .write(&RemotePageWrite {
            subscription: "issues:list".to_owned(),
            members,
            projections,
            merge: vec![],
            blobs: vec![],
            cursor: Some("cursor:cold".to_owned()),
            received_time: 1,
            result: None,
        })
        .expect("cold pull seed");

    let mappings = store.id().list("issues").expect("read id mappings");
    let local_id = mappings
        .iter()
        .find(|mapping| mapping.convex_id() == Some("srv-0"))
        .map(|mapping| mapping.local_id.clone())
        .expect("seeded row has a local id");
    let row = store
        .doc()
        .read("issues", &local_id)
        .expect("read seeded row")
        .expect("seeded row is present");
    let value = serde_json::from_str::<serde_json::Value>(&row).expect("decode seeded row");
    assert_eq!(
        value["title"], "draft",
        "a plain column must survive the seed"
    );
    assert_eq!(
        value["body"], "",
        "the merge field kept a plain value from the cold pull seed: {row}"
    );
}
