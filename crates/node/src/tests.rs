use napi::bindgen_prelude::Uint8Array;
use storage::{
    AuthoritativeRow, ColValue, ColumnDef, CommitOptions, DocWrite, EmbeddedStore, IndexDef, Order,
    ReadSpec, RevLifecycle, RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
};

use crate::batch::{
    decode_encoded_col_keys, JsBound, JsColValue, JsCommitResult, JsCountSpec, JsDelete,
    JsDocWrite, JsLocalFieldDelete, JsLocalFieldWrite, JsMergeOp, JsMergeRestore, JsReadSpec,
    JsScalar, JsWriteBatch,
};
use crate::id::JsIdMapping;
use crate::lane::Job;
use crate::merge::{JsMergeEffect, JsMergeManifest, JsMergeMaterialization};
use crate::remote::{JsRemoteTick, NativeRemoteStore};
use crate::schedule::JsScheduledJob;
use crate::schema::{JsColumn, JsIndex, JsLocalField, JsMergeField, JsSchema, JsTable};

fn deep_tree(depth: usize) -> serde_json::Value {
    let mut node = None;
    for level in (0..depth).rev() {
        let mut fields = serde_json::Map::new();
        fields.insert(
            "children".to_owned(),
            serde_json::Value::Array(node.into_iter().collect()),
        );
        fields.insert(
            "id".to_owned(),
            serde_json::Value::String(format!("generated:{level}")),
        );
        fields.insert(
            "value".to_owned(),
            serde_json::Value::String(level.to_string()),
        );
        node = Some(serde_json::Value::Object(fields));
    }
    serde_json::Value::Array(node.into_iter().collect())
}

#[test]
fn node_serializes_a_deep_projected_tree_without_recursive_serde() {
    let encoded = storage::MergeProjectedValue::decode(deep_tree(2048)).into_json();
    assert_eq!(encoded.matches("\"id\":").count(), 2048);
    assert!(encoded.contains("generated:0"));
    assert!(encoded.contains("generated:2047"));

    let mut table = serde_json::Map::new();
    table.insert("generated".to_owned(), deep_tree(2048));
    let observation = storage::MergeObservation {
        kind: storage::MergeFieldKind::Doc,
        epoch: 7,
        version: 11,
        observation: serde_json::Value::Object(table),
    }
    .into_json();
    assert_eq!(observation.matches("\"id\":").count(), 2048);
    assert!(observation.contains("\"epoch\":7"));
    assert!(observation.contains("\"version\":11"));
}

/// A `JsWriteBatch` carries `Uint8Array`, whose drop glue references the N-API C ABI, so
/// merely calling `JsWriteBatch::decode` from a unit test fails to link against a test binary that
/// embeds no Node runtime. These satisfy the linker and nothing else. Every one of them is
/// unreachable — `Uint8Array::new` keeps its bytes in an owned `Vec` and holds no JS reference,
/// so the drop path that would call one is never taken — and each panics rather than returning
/// a status a caller could mistake for a real N-API call.
macro_rules! unlinked_napi {
    ($($symbol:ident),* $(,)?) => {
        $(
            #[no_mangle]
            extern "C" fn $symbol() -> i32 {
                unreachable!("the test binary embeds no Node runtime");
            }
        )*
    };
}

unlinked_napi!(
    napi_call_threadsafe_function,
    napi_create_error,
    napi_create_string_utf8,
    napi_delete_reference,
    napi_get_and_clear_last_exception,
    napi_get_reference_value,
    napi_is_error,
    napi_is_exception_pending,
    napi_reference_unref,
    napi_throw,
);

#[tokio::test]
async fn native_remote_store_counts_only_successful_write_jobs() {
    use remote::{RemoteStore as _, StoreJob};

    let path = storage::testkit::tmp_path("node_remote_store_write_count.db");
    let thread_path = path.clone();
    let (jobs, work) = std::sync::mpsc::channel::<Job>();
    let thread = std::thread::spawn(move || {
        let store = EmbeddedStore::open(thread_path.to_str().expect("temporary path is UTF-8"))
            .expect("test store should open");
        while let Ok(job) = work.recv() {
            job(&store);
        }
    });
    let remote = NativeRemoteStore {
        jobs,
        job_count: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        write_count: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        wait_ms: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
    };

    let job = |write: bool, ok: bool| StoreJob {
        write,
        run: Box::new(move |_| ok),
    };
    remote.run(job(false, true)).unwrap();
    assert_eq!(remote.jobs().writes, 0);
    remote.run(job(true, true)).unwrap();
    assert_eq!(remote.jobs().writes, 1);
    remote.run(job(true, false)).unwrap();
    assert_eq!(remote.jobs().writes, 1);
    remote.queue(job(true, true)).await.unwrap();
    assert_eq!(remote.jobs().writes, 2);
    remote.queue(job(true, false)).await.unwrap();
    assert_eq!(remote.jobs().writes, 2);
    assert_eq!(remote.jobs().count, 5);

    drop(remote);
    thread.join().expect("storage thread should stop");
    std::fs::remove_file(path).ok();
}

#[test]
fn native_remote_store_reads_a_merge_manifest_from_storage() {
    use remote::{RemoteStore as _, StoreJob};

    let path = storage::testkit::tmp_path("node_remote_merge_manifest.db");
    let thread_path = path.clone();
    let (jobs, work) = std::sync::mpsc::channel::<Job>();
    let thread = std::thread::spawn(move || {
        let store = EmbeddedStore::open(thread_path.to_str().expect("temporary path is UTF-8"))
            .expect("test store should open");
        while let Ok(job) = work.recv() {
            job(&store);
        }
    });
    let remote = NativeRemoteStore {
        jobs,
        job_count: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        write_count: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        wait_ms: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
    };
    remote
        .run(StoreJob {
            write: true,
            run: Box::new(|store| {
                store
                    .setup(&storage::testkit::schema())
                    .expect("test schema should install");
                store
                    .merge()
                    .intent()
                    .apply(&storage::MergeRepositoryIntent {
                        effect_id: "seed".to_owned(),
                        actor_id: storage::field::SEED_ACTOR_ID.to_owned(),
                        table: "issues".to_owned(),
                        row_id: "row-1".to_owned(),
                        field: "body".to_owned(),
                        kind: storage::MergeFieldKind::Text,
                        intent: storage::MergeRepositoryIntentKind::Initializer {
                            value: serde_json::json!("hello"),
                        },
                        created_time: 1,
                    })
                    .is_ok()
            }),
        })
        .expect("test field repository should initialize");

    let manifest = remote
        .merge()
        .manifest()
        .read(&storage::FieldAt::new("issues", "row-1", "body"))
        .expect("native remote store should read merge manifests")
        .expect("the seeded field has a manifest");

    assert_eq!(manifest.kind, storage::MergeFieldKind::Text);

    drop(remote);
    thread.join().expect("storage thread should stop");
    std::fs::remove_file(path).ok();
}

fn reroot_schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![ColumnDef {
                name: "status".into(),
                field: None,
            }],
            merge_fields: Vec::new(),
            document: None,
            indexes: vec![IndexDef {
                name: "by_status".into(),
                fields: vec!["status".into()],
                columns: None,
            }],
        }],
    }
}

fn parse_docs(text: &str) -> Vec<serde_json::Value> {
    serde_json::from_str(text).unwrap()
}

fn pull(projections: Vec<AuthoritativeRow>, received_time: i64) -> storage::RemotePageWrite {
    let members = projections
        .iter()
        .filter(|projection| projection.row.is_some())
        .map(|projection| storage::RemoteMember {
            table: projection.table.clone(),
            server_document_id: projection.server_document_id.clone(),
        })
        .collect();
    storage::RemotePageWrite {
        subscription: "issues:list:{}".into(),
        members,
        projections,
        merge: Vec::new(),
        blobs: Vec::new(),
        cursor: None,
        received_time,
        result: None,
    }
}

/// Drives one authoritative rejection settlement through storage. The hosted winner, local
/// archive, and hosted rev receipt commit together before the resulting conflict crosses the
/// `JsRemoteTick::encode` -> `JsReroot` boundary.
#[test]
#[allow(clippy::too_many_lines)]
fn js_remote_tick_maps_a_revision_produced_by_real_rejection_settlement() {
    let dir = std::env::temp_dir();
    let path = dir.join(format!(
        "node_real_pull_reroot_{}.db",
        u64::from(std::process::id()) * 1_000
            + u64::try_from(storage::clock::wall_ns().unwrap() % 1_000).unwrap()
    ));
    let store = EmbeddedStore::open(path.to_str().unwrap()).unwrap();
    store.setup(&reroot_schema()).unwrap();
    let server_id = "j575pnjjhzf95ze91djp5v26b188xreb";

    store
        .remote().page().write(&pull(
            vec![AuthoritativeRow {
                current_node_id: Some("node:server-current".into()),
                current_root_id: Some("root:server-current".into()),
                local_document_id: None,
                plain_hash: "plain:server-current".into(),
                projection_hash: "sha256:server-current".into(),
                logical_clock: Some(0.0),
                received_time: 5,
                row: Some(format!(
                    r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"server current"}}"#
                )),
                server_document_id: server_id.into(),
                table: "issues".into(),
            }],
            5,
        ))
        .unwrap();
    let docs = parse_docs(
        &store
            .doc()
            .page()
            .read(&ReadSpec {
                table: "issues".into(),
                order: Order::Asc,
                ..Default::default()
            })
            .unwrap()
            .text,
    );
    let local_id = docs[0]["_id"].as_str().unwrap().to_owned();

    let local_commit = store
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    cols: vec![("status".into(), ColValue::Text("local".into()))],
                    creation_time: store.clock().read().unwrap(),
                    data: r#"{"title":"local dirty"}"#.into(),
                    id: local_id.clone(),
                    table: "issues".into(),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();

    store
        .remote()
        .envelope()
        .write("rejected-dirty", local_commit.commit_seq, "{}", 10)
        .unwrap();
    let produced = store
        .remote().settlement().write(&storage::RemoteSettlementWrite {
            mutation_id: "rejected-dirty".to_owned(),
            expected_commit_seq: local_commit.commit_seq,
            now_ms: 10,
            outcome: storage::RemoteSettlementOutcome::Rejected {
                schedules: Vec::new(),
                targets: vec![storage::RemoteRowTarget {
                    table: "issues".to_owned(),
                    local_document_id: local_id.clone(),
                    server_rev_id: Some("rev:server-retained".to_owned()),
                    retain: true,
                }],
                projections: vec![AuthoritativeRow {
                    current_node_id: Some("node:server-current".into()),
                    current_root_id: Some("root:server-current".into()),
                    local_document_id: Some(local_id.clone()),
                    plain_hash: "plain:server-current".into(),
                    projection_hash: "sha256:server-current".into(),
                    logical_clock: storage::testkit::dominating_clock(),
                    received_time: 10,
                    row: Some(format!(
                        r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"server current"}}"#
                    )),
                    server_document_id: server_id.into(),
                    table: "issues".into(),
                }],
            },
        })
        .unwrap()
        .projection
        .reroots
        .into_iter()
        .next()
        .expect("a rejected dirty edit must retain one revision");
    let revs = store
        .rev()
        .read(&RowKey {
            table: "issues".into(),
            document_id: local_id.clone(),
        })
        .unwrap();
    let archived = revs
        .iter()
        .find(|entry| entry.key.rev_id == produced.archived_rev_id)
        .expect("dirty rev should be archived");
    assert!(matches!(
        &archived.lifecycle,
        RevLifecycle::Archived(metadata)
            if metadata.server_rev_id.as_deref() == Some("rev:server-retained")
    ));

    let tick = remote::RemoteTick {
        retained_revisions: vec![produced.clone()],
        ..remote::RemoteTick::default()
    };
    let js = JsRemoteTick::encode(tick);

    assert_eq!(js.retained_revisions.len(), 1);
    let mapped = &js.retained_revisions[0];
    assert_eq!(mapped.table, produced.table);
    assert_eq!(mapped.id, produced.local_document_id);
    assert_eq!(mapped.rev_id, "rev:server-retained");
    assert_eq!(mapped.id, local_id);

    drop(store);
    std::fs::remove_file(&path).ok();
}

#[test]
fn js_remote_tick_maps_rev_reroots() {
    let tick = remote::RemoteTick {
        retained_revisions: vec![storage::RetainedRevision {
            table: "todos".to_owned(),
            local_document_id: "todos|local".to_owned(),
            archived_rev_id: "archive:lost".to_owned(),
            server_rev_id: Some("rev:server".to_owned()),
        }],
        ..remote::RemoteTick::default()
    };

    let js = JsRemoteTick::encode(tick);

    assert_eq!(js.retained_revisions.len(), 1);
    let reroot = &js.retained_revisions[0];
    assert_eq!(reroot.table, "todos");
    assert_eq!(reroot.id, "todos|local");
    assert_eq!(reroot.rev_id, "rev:server");
}

#[test]
fn js_remote_tick_keeps_store_write_count_internal() {
    let js = JsRemoteTick::encode(remote::RemoteTick {
        store_writes: 3,
        ..remote::RemoteTick::default()
    });

    assert_eq!(js.store_writes, 3);
}

#[test]
fn js_remote_tick_keeps_the_required_settlement_vector() {
    let js = JsRemoteTick::encode(remote::RemoteTick::default());

    assert!(js.settlements.is_empty());
}

/// The same files `crates/mobile` deserializes, decoded here into the objects napi hands the
/// `to_*` converters. Building them from that JSON rather than from a second set of literals is
/// what makes the two sides comparable at all: one file, two converter families, and every
/// `Option` resolved as napi resolves an absent or null JS property.
const SCHEMA_FIXTURE: &str = include_str!("../../fixtures/schema.json");
const SCALAR_FIXTURE: &str = include_str!("../../fixtures/scalar.json");
const READ_FIXTURE: &str = include_str!("../../fixtures/read.json");
const WRITE_FIXTURE: &str = include_str!("../../fixtures/write.json");

#[test]
fn resolves_every_shared_schema_fixture_case_to_its_recorded_golden() {
    compare(SCHEMA_FIXTURE, |case| {
        outcome(js_schema(&case["schema"]).and_then(JsSchema::decode))
    });
}

#[test]
fn resolves_every_shared_scalar_fixture_case_to_its_recorded_golden() {
    compare(SCALAR_FIXTURE, |case| {
        outcome(JsScalar::decode(js_scalar(&case["scalar"])))
    });
}

#[test]
fn resolves_every_shared_read_fixture_case_to_its_recorded_golden() {
    compare(READ_FIXTURE, |case| {
        let spec = &case["spec"];
        match case["kind"].as_str().expect("case declares a shape") {
            "read" => outcome(js_read_spec(spec).and_then(JsReadSpec::decode)),
            _ => outcome(js_count_spec(spec).and_then(JsCountSpec::decode)),
        }
    });
}

#[test]
fn resolves_every_shared_write_fixture_case_to_its_recorded_golden() {
    compare(WRITE_FIXTURE, |case| {
        outcome(js_write_batch(&case["batch"]).and_then(JsWriteBatch::decode))
    });
}

fn compare(fixture: &str, resolve: impl Fn(&serde_json::Value) -> (&'static str, String)) {
    let fixture: serde_json::Value = serde_json::from_str(fixture).expect("fixture parses");
    let cases = fixture["cases"].as_array().expect("fixture declares cases");
    assert!(!cases.is_empty());
    // Every case is compared before anything is asserted: a differential fixture that stops at
    // its first divergence reports one drift and hides the rest.
    let mut drift = Vec::new();
    for case in cases {
        let name = case["name"].as_str().expect("case declares a name");
        let expected = &case["node"];
        let (key, actual) = resolve(case);
        if expected[key].as_str() != Some(actual.as_str()) {
            drift.push(format!(
                "{name}\n  recorded {expected}\n  actual   {{\"{key}\": {actual:?}}}"
            ));
        }
    }
    assert!(drift.is_empty(), "\n{}", drift.join("\n"));
}

fn outcome<T: std::fmt::Debug>(result: napi::Result<T>) -> (&'static str, String) {
    match result {
        Ok(value) => ("value", format!("{value:?}")),
        Err(error) => ("error", error.reason),
    }
}

fn js_scalar(value: &serde_json::Value) -> JsScalar {
    JsScalar {
        text: optional_text(value, "text"),
        real: optional_real(value, "real"),
        int: optional_text(value, "int"),
        r#bool: optional_bool(value, "bool"),
        undef: optional_bool(value, "undef"),
        commit_ts: optional_bool(value, "commitTs"),
    }
}

fn js_bound(value: &serde_json::Value) -> JsBound {
    JsBound {
        kind: value
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .expect("bound declares a kind")
            .to_owned(),
        value: value.get("value").map(js_scalar),
        lower: value.get("lower").map(js_scalar),
        lower_inclusive: optional_bool(value, "lowerInclusive"),
        upper: value.get("upper").map(js_scalar),
        upper_inclusive: optional_bool(value, "upperInclusive"),
    }
}

fn js_bounds(value: &serde_json::Value) -> Option<Vec<JsBound>> {
    optional_list(value, "bounds").map(|bounds| bounds.iter().map(js_bound).collect::<Vec<_>>())
}

fn js_read_spec(value: &serde_json::Value) -> napi::Result<JsReadSpec> {
    Ok(JsReadSpec {
        table: text(value, "table")?,
        index: optional_text(value, "index"),
        bounds: js_bounds(value),
        order: text(value, "order")?,
        page_size: value
            .get("pageSize")
            .and_then(serde_json::Value::as_u64)
            .map(|size| u32::try_from(size).unwrap()),
        cursor: optional_text(value, "cursor"),
        resume_after_key: optional_list(value, "resumeAfterKey")
            .map(|values| values.iter().map(js_scalar).collect()),
        merge: optional_list(value, "merge").map(|values| {
            values
                .iter()
                .filter_map(|entry| entry.as_str().map(str::to_owned))
                .collect()
        }),
    })
}

fn js_count_spec(value: &serde_json::Value) -> napi::Result<JsCountSpec> {
    Ok(JsCountSpec {
        table: text(value, "table")?,
        index: optional_text(value, "index"),
        bounds: js_bounds(value),
    })
}

fn js_write_batch(value: &serde_json::Value) -> napi::Result<JsWriteBatch> {
    Ok(JsWriteBatch {
        doc_writes: map(list(value, "docWrites")?, js_doc_write)?,
        deletes: map(list(value, "deletes")?, js_delete)?,
        local_field_writes: optional_map(value, "localFieldWrites", js_local_field_write)?,
        local_field_deletes: optional_map(value, "localFieldDeletes", js_local_field_delete)?,
        merge_ops: optional_map(value, "mergeOps", js_merge_op)?,
        merge_restores: optional_map(value, "mergeRestores", js_merge_restore)?,
        fresh_ids: optional_map(value, "freshIds", js_delete)?,
        data_only_ids: optional_map(value, "dataOnlyIds", js_delete)?,
        id_mappings: optional_map(value, "idMappings", js_id_mapping)?,
        schedules: optional_map(value, "schedules", js_scheduled_job)?,
    })
}

fn js_doc_write(value: &serde_json::Value) -> napi::Result<JsDocWrite> {
    Ok(JsDocWrite {
        table: text(value, "table")?,
        id: text(value, "id")?,
        data: text(value, "data")?,
        cols: map(list(value, "cols")?, js_col_value)?,
        creation_time: real(value, "creationTime")?,
        pending_commit_ts: optional_bool(value, "pendingCommitTs"),
    })
}

fn js_col_value(value: &serde_json::Value) -> napi::Result<JsColValue> {
    Ok(JsColValue {
        name: text(value, "name")?,
        text: optional_text(value, "text"),
        real: optional_real(value, "real"),
        int: optional_text(value, "int"),
        r#bool: optional_bool(value, "bool"),
        undef: optional_bool(value, "undef"),
        commit_ts: optional_bool(value, "commitTs"),
    })
}

fn js_delete(value: &serde_json::Value) -> napi::Result<JsDelete> {
    Ok(JsDelete {
        table: text(value, "table")?,
        id: text(value, "id")?,
    })
}

fn js_local_field_write(value: &serde_json::Value) -> napi::Result<JsLocalFieldWrite> {
    Ok(JsLocalFieldWrite {
        table: text(value, "table")?,
        id: text(value, "id")?,
        field: text(value, "field")?,
        value_json: text(value, "valueJson")?,
        pending_commit_ts: optional_bool(value, "pendingCommitTs"),
    })
}

fn js_local_field_delete(value: &serde_json::Value) -> napi::Result<JsLocalFieldDelete> {
    Ok(JsLocalFieldDelete {
        table: text(value, "table")?,
        id: text(value, "id")?,
        field: text(value, "field")?,
    })
}

fn js_merge_op(value: &serde_json::Value) -> napi::Result<JsMergeOp> {
    Ok(JsMergeOp {
        table: text(value, "table")?,
        id: text(value, "id")?,
        field: text(value, "field")?,
        seed_json: optional_text(value, "seedJson"),
        kind: text(value, "kind")?,
        delta: optional_real(value, "delta"),
        update: optional_bytes(value, "update"),
        value_json: optional_text(value, "valueJson"),
        index: optional_integer(value, "index"),
        delete: optional_integer(value, "delete"),
        insert: optional_text(value, "insert"),
    })
}

fn js_merge_restore(value: &serde_json::Value) -> napi::Result<JsMergeRestore> {
    Ok(JsMergeRestore {
        table: text(value, "table")?,
        id: text(value, "id")?,
        field: text(value, "field")?,
        kind: text(value, "kind")?,
        clear: optional_bool(value, "clear"),
        bytes: optional_bytes(value, "bytes"),
        hash: optional_text(value, "hash"),
    })
}

fn js_id_mapping(value: &serde_json::Value) -> napi::Result<JsIdMapping> {
    Ok(JsIdMapping {
        table: text(value, "table")?,
        local_id: text(value, "localId")?,
        convex_id: optional_text(value, "convexId"),
        state: text(value, "state")?,
        created_time: integer(value, "createdTime")?,
        updated_time: integer(value, "updatedTime")?,
    })
}

fn js_scheduled_job(value: &serde_json::Value) -> napi::Result<JsScheduledJob> {
    Ok(JsScheduledJob {
        job_id: text(value, "jobId")?,
        kind: text(value, "kind")?,
        name: text(value, "name")?,
        args: text(value, "args")?,
        due_time: integer(value, "dueTime")?,
        state: text(value, "state")?,
        lease_until: optional_integer(value, "leaseUntil"),
        created_time: integer(value, "createdTime")?,
        updated_time: integer(value, "updatedTime")?,
    })
}

fn js_schema(value: &serde_json::Value) -> napi::Result<JsSchema> {
    Ok(JsSchema {
        hash: text(value, "hash")?,
        setup_hash: optional_text(value, "setupHash"),
        tables: map(list(value, "tables")?, js_table)?,
    })
}

fn js_table(value: &serde_json::Value) -> napi::Result<JsTable> {
    Ok(JsTable {
        name: text(value, "name")?,
        placement: text(value, "placement")?,
        columns: map(list(value, "columns")?, js_column)?,
        merge_fields: optional_list(value, "mergeFields")
            .map(|values| map(values, js_merge_field))
            .transpose()?,
        local_fields: optional_list(value, "localFields")
            .map(|values| map(values, js_local_field))
            .transpose()?,
        document: optional_json(value, "document"),
        indexes: map(list(value, "indexes")?, js_index)?,
    })
}

fn js_column(value: &serde_json::Value) -> napi::Result<JsColumn> {
    Ok(JsColumn {
        name: text(value, "name")?,
        field: optional_text(value, "field"),
    })
}

fn js_local_field(value: &serde_json::Value) -> napi::Result<JsLocalField> {
    Ok(JsLocalField {
        field: text(value, "field")?,
        validator: optional_json(value, "validator"),
    })
}

fn js_merge_field(value: &serde_json::Value) -> napi::Result<JsMergeField> {
    Ok(JsMergeField {
        field: text(value, "field")?,
        kind: text(value, "kind")?,
        optional: value.get("optional").and_then(serde_json::Value::as_bool),
        projection: value.get("projection").cloned(),
        member: value.get("member").cloned(),
    })
}

fn js_index(value: &serde_json::Value) -> napi::Result<JsIndex> {
    Ok(JsIndex {
        name: text(value, "name")?,
        fields: list(value, "fields")?.iter().map(as_text).collect(),
        columns: optional_list(value, "columns").map(|values| values.iter().map(as_text).collect()),
    })
}

fn map<T>(
    values: &[serde_json::Value],
    build: fn(&serde_json::Value) -> napi::Result<T>,
) -> napi::Result<Vec<T>> {
    values.iter().map(build).collect()
}

fn as_text(value: &serde_json::Value) -> String {
    value.as_str().expect("string element").to_owned()
}

/// A required napi property. An absent one is the refusal `#[napi(object)]` generates rather
/// than a fixture-authoring mistake, so it is returned instead of panicking: it is the only
/// way the node side can record what it does with a payload that omits a required field.
fn text(value: &serde_json::Value, key: &str) -> napi::Result<String> {
    match value.get(key) {
        Some(found) => Ok(found.as_str().expect("string field").to_owned()),
        None => Err(napi::Error::from_reason(format!("Missing field `{key}`"))),
    }
}

fn optional_text(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

/// napi resolves an absent property and an explicit `null` alike to `None`.
fn optional_json(value: &serde_json::Value, key: &str) -> Option<serde_json::Value> {
    value.get(key).filter(|value| !value.is_null()).cloned()
}

fn list<'a>(value: &'a serde_json::Value, key: &str) -> napi::Result<&'a [serde_json::Value]> {
    match value.get(key) {
        Some(found) => Ok(found.as_array().expect("array field").as_slice()),
        None => Err(napi::Error::from_reason(format!("Missing field `{key}`"))),
    }
}

fn optional_list<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a [serde_json::Value]> {
    value
        .get(key)
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
}

fn optional_map<T>(
    value: &serde_json::Value,
    key: &str,
    build: fn(&serde_json::Value) -> napi::Result<T>,
) -> napi::Result<Option<Vec<T>>> {
    optional_list(value, key)
        .map(|values| map(values, build))
        .transpose()
}

fn optional_bool(value: &serde_json::Value, key: &str) -> Option<bool> {
    value.get(key).and_then(serde_json::Value::as_bool)
}

fn optional_integer(value: &serde_json::Value, key: &str) -> Option<i64> {
    value.get(key).and_then(serde_json::Value::as_i64)
}

fn integer(value: &serde_json::Value, key: &str) -> napi::Result<i64> {
    optional_integer(value, key)
        .ok_or_else(|| napi::Error::from_reason(format!("Missing field `{key}`")))
}

fn real(value: &serde_json::Value, key: &str) -> napi::Result<f64> {
    optional_real(value, key)
        .ok_or_else(|| napi::Error::from_reason(format!("Missing field `{key}`")))
}

/// JSON text cannot spell NaN, ±Infinity, or −0, so the fixture escapes such a double as
/// `{"$float":"<16 hex>"}` — the same escape the mobile transport carries, because both sides
/// read the file as JSON. The difference the fixture exists to hold is which side unescapes:
/// `crates/mobile` deserializes the marker in product code, while napi hands this binding a
/// real `f64`, so the harness resolves it here. Both must land on the same `ColValue::Real`.
fn optional_real(value: &serde_json::Value, key: &str) -> Option<f64> {
    match value.get(key)? {
        serde_json::Value::Number(number) => number.as_f64(),
        serde_json::Value::Object(marker) => {
            let bits = marker
                .get("$float")
                .and_then(serde_json::Value::as_str)
                .expect("float marker");
            Some(f64::from_bits(
                u64::from_str_radix(bits, 16).expect("16 hexadecimal digits"),
            ))
        }
        _ => None,
    }
}

fn optional_bytes(value: &serde_json::Value, key: &str) -> Option<Uint8Array> {
    match value.get(key)? {
        serde_json::Value::Array(bytes) => Some(Uint8Array::new(
            bytes
                .iter()
                .map(|byte| u8::try_from(byte.as_u64().expect("byte")).unwrap())
                .collect(),
        )),
        serde_json::Value::Object(marker) => marker
            .get("$bytes")
            .and_then(serde_json::Value::as_str)
            .map(base64::decode)
            .transpose()
            .expect("base64 bytes marker")
            .map(Uint8Array::new),
        _ => None,
    }
}

#[test]
fn storage_binding_parity_corpus_reaches_the_shared_napi_converters() {
    let corpus: serde_json::Value =
        serde_json::from_str(include_str!("../../../protocol/storage/binding.json"))
            .expect("storage binding corpus parses");
    assert_eq!(
        corpus["bindingContractId"],
        storage::CURRENT_STORAGE_BINDING_CONTRACT_ID
    );
    assert_eq!(corpus["wireContractId"], storage::CURRENT_WIRE_CONTRACT_ID);
    assert_storage_input_converters(&corpus);
    assert_commit_result_converter(&corpus);
    assert_manifest_converter(&corpus);
    assert_effect_converter(&corpus);
    assert_materialization_converter(&corpus);
}

fn assert_storage_input_converters(corpus: &serde_json::Value) {
    JsSchema::decode(js_schema(&corpus["schema"]).expect("schema shape"))
        .expect("schema reaches binding converter");
    for scalar in corpus["scalars"].as_array().expect("scalar cases") {
        JsScalar::decode(js_scalar(&scalar["value"]))
            .unwrap_or_else(|error| panic!("{}: {error}", scalar["name"]));
    }
    JsWriteBatch::decode(js_write_batch(&corpus["commit"]["batch"]).expect("write batch shape"))
        .expect("write batch reaches binding converter");

    let decode = |name: &str| {
        let hex = corpus["encodedColumns"][name]
            .as_str()
            .expect("encoded column vector");
        let bytes = (0..hex.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).expect("hex"))
            .collect();
        decode_encoded_col_keys(&Uint8Array::new(bytes))
    };
    assert!(decode("valid").is_ok());
    assert_eq!(
        decode("trailing")
            .expect_err("trailing payload rejects")
            .reason,
        "encoded column key payload has 1 trailing bytes"
    );
    assert_eq!(
        decode("truncated")
            .expect_err("truncated payload rejects")
            .reason,
        "encoded column key 0 truncated"
    );

    let mut missing = corpus["commit"]["batch"].clone();
    missing["docWrites"][0]
        .as_object_mut()
        .expect("doc write")
        .remove("id");
    assert_eq!(
        js_write_batch(&missing)
            .and_then(JsWriteBatch::decode)
            .expect_err("missing document id rejects")
            .reason,
        "Missing field `id`"
    );
}

fn assert_commit_result_converter(corpus: &serde_json::Value) {
    let intent = corpus["commit"]["result"]["mergeOps"][0]["intentJson"]
        .as_str()
        .expect("intent JSON");
    let commit = JsCommitResult::encode(
        storage::CommitResult {
            commit_seq: 2,
            commit_ts: Some(2),
            changed_tables: vec!["documents".to_owned()],
            changes: Vec::new(),
            wal_checkpoint_due: false,
            merge_ops: vec![storage::MergeWireOp {
                effect_id: "effect:1".to_owned(),
                actor_id: "00000000000000000000000000000001".to_owned(),
                table: "documents".to_owned(),
                row_id: "documents:1".to_owned(),
                field: "body".to_owned(),
                kind: storage::MergeFieldKind::Text,
                payload: vec![1, 2, 3],
                hash: "hash:1".to_owned(),
                intent: serde_json::from_str(intent).expect("intent is JSON"),
            }],
        },
        true,
    );
    assert_eq!(
        commit.changed_tables,
        corpus["commit"]["result"]["changedTables"]
            .as_array()
            .expect("changed tables")
            .iter()
            .map(|table| table.as_str().expect("table name").to_owned())
            .collect::<Vec<_>>()
    );
    assert_eq!(commit.commit_seq, 2);
    assert_eq!(commit.commit_ts.as_deref(), Some("2"));
    assert_eq!(commit.merge_ops[0].kind, "text");
    assert_eq!(commit.merge_ops[0].payload, "AQID");
    assert_eq!(commit.merge_ops[0].hash, "hash:1");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&commit.merge_ops[0].intent_json)
            .expect("native intent JSON"),
        serde_json::from_str::<serde_json::Value>(intent).expect("fixture intent is JSON")
    );
}

fn assert_manifest_converter(corpus: &serde_json::Value) {
    let manifest = JsMergeManifest::encode(storage::MergeFieldManifest {
        table: "documents".to_owned(),
        row_id: "documents:1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        epoch: 2,
        version: 2,
        frontier: vec![1, 2],
        accepted_frontier: vec![3],
        accepted_cursor: None,
        checkpoint: Some(storage::MergeCheckpointRef {
            hash: "checkpoint:1".to_owned(),
            through_cursor: None,
        }),
        held: true,
    });
    assert_eq!(manifest.table, "documents");
    assert_eq!(manifest.row_id, "documents:1");
    assert_eq!(manifest.field, "body");
    assert_eq!(
        manifest.kind,
        corpus["merge"]["manifest"]["kind"]
            .as_str()
            .expect("manifest kind")
    );
    assert_eq!(manifest.epoch, 2);
    assert_eq!(manifest.version, 2);
    assert_eq!(manifest.frontier.to_vec(), [1, 2]);
    assert_eq!(manifest.accepted_frontier.to_vec(), [3]);
    assert_eq!(
        manifest
            .checkpoint
            .map(|checkpoint| checkpoint.hash)
            .as_deref(),
        corpus["merge"]["manifest"]["checkpoint"]["hash"].as_str()
    );
}

fn assert_effect_converter(corpus: &serde_json::Value) {
    let intent = corpus["merge"]["effect"]["intentJson"]
        .as_str()
        .expect("effect intent JSON");
    let effect = JsMergeEffect::encode(storage::MergeEffectRecord {
        effect_id: "effect:1".to_owned(),
        actor_id: None,
        table: "documents".to_owned(),
        row_id: "documents:1".to_owned(),
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        epoch: 2,
        payload: vec![1, 2, 3],
        hash: "hash:1".to_owned(),
        intent: Some(serde_json::from_str(intent).expect("effect intent is JSON")),
        status: storage::MergeEffectStatus::Applied,
        append_cursor: None,
        created_time: 3,
    });
    assert_eq!(effect.table, "documents");
    assert_eq!(effect.row_id, "documents:1");
    assert_eq!(effect.field, "body");
    assert_eq!(effect.actor_id, None);
    assert_eq!(
        effect.status,
        corpus["merge"]["effect"]["status"]
            .as_str()
            .expect("effect status")
    );
    assert_eq!(effect.bytes.to_vec(), [1, 2, 3]);
    assert_eq!(effect.created_time, 3);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(
            effect
                .intent_json
                .as_deref()
                .expect("native effect intent JSON"),
        )
        .expect("native effect intent is JSON"),
        serde_json::from_str::<serde_json::Value>(intent).expect("fixture effect intent is JSON")
    );
}

fn assert_materialization_converter(corpus: &serde_json::Value) {
    let materialized = JsMergeMaterialization::encode(storage::MergeMaterialization {
        field: "body".to_owned(),
        kind: storage::MergeFieldKind::Text,
        bytes: vec![1, 2],
        hash: "materialized:1".to_owned(),
    });
    assert_eq!(materialized.field, "body");
    assert_eq!(
        materialized.kind,
        corpus["merge"]["materialization"][0]["kind"]
            .as_str()
            .expect("materialized kind")
    );
    assert_eq!(materialized.bytes.to_vec(), [1, 2]);
    assert_eq!(
        materialized.hash,
        corpus["merge"]["materialization"][0]["hash"]
            .as_str()
            .expect("materialized hash")
    );
}
