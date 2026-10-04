#![expect(
    dead_code,
    reason = "shared by several test crates, each using a subset"
)]

pub(crate) mod codec;
pub(crate) mod history;
pub(crate) mod linear;
pub(crate) mod rows;

use serde_json::{json, Value};
use storage::{
    ColValue, ColumnDef, CommitOptions, CommitResult, DocWrite, EmbeddedStore, IndexDef,
    MergeAuthorPlan, MergeFieldAuthorRequest, MergeFieldDef, MergeFieldKind, MigrationCandidate,
    MutationCall, Page, ReadSpec, StorageError, StoreSchema, TableDef, TablePlacement, WriteBatch,
};

fn setting(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

/// Hegel settings for a law: derandomized in the lane; `HEGEL_SOAK` (set by `tool laws --long`)
/// draws from `HEGEL_SEED` with `HEGEL_CASES` cases and keeps failures in `HEGEL_DB`.
pub(crate) fn settings(cases: u64) -> hegel::Settings {
    let settings = hegel::Settings::new().suppress_health_check([
        hegel::HealthCheck::FilterTooMuch,
        hegel::HealthCheck::TooSlow,
        hegel::HealthCheck::TestCasesTooLarge,
        hegel::HealthCheck::LargeInitialTestCase,
    ]);
    if std::env::var_os("HEGEL_SOAK").is_some() {
        settings
            .test_cases(setting("HEGEL_CASES", 10_000))
            .seed(
                std::env::var("HEGEL_SEED")
                    .ok()
                    .and_then(|seed| seed.parse().ok()),
            )
            .derandomize(false)
            .database(std::env::var("HEGEL_DB").ok())
    } else {
        let settings = settings
            .test_cases(setting("HEGEL_CASES", cases))
            .derandomize(true)
            .database(None);
        // A mutant needs a witness, not a minimal one: shrinking a failing drawn store history can
        // outlast the mutant's timeout and report a caught mutant as timed out.
        if std::env::var("NEXTEST_PROFILE").is_ok_and(|profile| profile.starts_with("mutants")) {
            settings.phases([
                hegel::Phase::Explicit,
                hegel::Phase::Reuse,
                hegel::Phase::Generate,
                hegel::Phase::Target,
            ])
        } else {
            settings
        }
    }
}

/// A logical clock far above any wall-minted HLC value, for records that must win LWW in tests.
pub(crate) const DOMINATING_CLOCK: f64 = 4.0e15;

/// `issues` with a `by_status` index, plus a column-less `t`.
pub(crate) fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![
            TableDef {
                search_indexes: Vec::new(),
                name: "issues".into(),
                placement: TablePlacement::Replicated,
                columns: vec![ColumnDef {
                    name: "status".into(),
                    field: None,
                }],
                merge_fields: vec![],
                document: None,
                indexes: vec![IndexDef {
                    name: "by_status".into(),
                    fields: vec!["status".into()],
                    columns: None,
                }],
            },
            TableDef {
                search_indexes: Vec::new(),
                name: "t".into(),
                placement: TablePlacement::Replicated,
                columns: vec![],
                merge_fields: vec![],
                document: None,
                indexes: vec![],
            },
        ],
    }
}

/// A single `flags` table with a boolean `active` column/index.
pub(crate) fn bool_schema() -> StoreSchema {
    StoreSchema {
        hash: "1".repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "flags".into(),
            placement: TablePlacement::Replicated,
            columns: vec![ColumnDef {
                name: "active".into(),
                field: None,
            }],
            merge_fields: vec![],
            document: None,
            indexes: vec![IndexDef {
                name: "by_active".into(),
                fields: vec!["active".into()],
                columns: None,
            }],
        }],
    }
}

/// A `users` table whose index columns are aliased to Convex field paths.
pub(crate) fn alias_schema() -> StoreSchema {
    StoreSchema {
        hash: "2".repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "users".into(),
            placement: TablePlacement::Replicated,
            columns: vec![ColumnDef {
                name: "idx_profile_email".into(),
                field: Some("profile.email".into()),
            }],
            merge_fields: vec![],
            document: None,
            indexes: vec![
                IndexDef {
                    name: "by_email".into(),
                    fields: vec!["profile.email".into(), "_creationTime".into()],
                    columns: Some(vec!["idx_profile_email".into(), "creation_time_ms".into()]),
                },
                IndexDef {
                    name: "by_creation_time".into(),
                    fields: vec!["_creationTime".into()],
                    columns: Some(vec!["creation_time_ms".into()]),
                },
                IndexDef {
                    name: "by_id".into(),
                    fields: vec!["_id".into()],
                    columns: Some(vec!["id".into()]),
                },
            ],
        }],
    }
}

/// A two-column `issues` table used by the SQL-shape tests.
pub(crate) fn sql_table() -> TableDef {
    TableDef {
        search_indexes: Vec::new(),
        name: "issues".to_owned(),
        placement: TablePlacement::Replicated,
        columns: vec![
            ColumnDef {
                field: None,
                name: "status".to_owned(),
            },
            ColumnDef {
                field: None,
                name: "rank".to_owned(),
            },
        ],
        merge_fields: vec![],
        document: None,
        indexes: vec![IndexDef {
            columns: None,
            fields: vec!["status".to_owned(), "rank".to_owned()],
            name: "by_status_rank".to_owned(),
        }],
    }
}

/// A single `vals` table with one indexed `v` column — for total-order/key tests.
pub(crate) fn vals_schema() -> StoreSchema {
    StoreSchema {
        hash: "3".repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "vals".into(),
            placement: TablePlacement::Replicated,
            columns: vec![ColumnDef {
                name: "v".into(),
                field: None,
            }],
            merge_fields: vec![],
            document: None,
            indexes: vec![IndexDef {
                name: "by_v".into(),
                fields: vec!["v".into()],
                columns: None,
            }],
        }],
    }
}

/// Parse a page's JSON text into documents.
pub(crate) fn parse_docs(page: &Page) -> Vec<serde_json::Value> {
    storage::testkit::parse_docs(page)
}

/// The `_id`s of a page, in page order.
pub(crate) fn doc_ids(page: &Page) -> Vec<String> {
    parse_docs(page)
        .into_iter()
        .map(|doc| doc["_id"].as_str().expect("doc has _id").to_owned())
        .collect()
}

/// Read a single document as JSON.
pub(crate) fn read_doc(store: &EmbeddedStore, table: &str, id: &str) -> Option<serde_json::Value> {
    store
        .doc()
        .read(table, id)
        .unwrap()
        .map(|doc| storage::json::encode(&doc.document().unwrap()))
}

/// Commit a batch with default (local) options.
pub(crate) fn commit(store: &EmbeddedStore, batch: WriteBatch) -> CommitResult {
    store
        .doc()
        .commit(batch, &CommitOptions::default())
        .unwrap()
}

/// A `users` `doc_write` carrying a profile email.
pub(crate) fn user(store: &EmbeddedStore, id: &str, email: &str) -> DocWrite {
    DocWrite {
        table: "users".into(),
        id: id.into(),
        data: storage::testkit::data(&format!(r#"{{"profile":{{"email":"{email}"}}}}"#)),
        cols: vec![("idx_profile_email".into(), ColValue::Text(email.into()))],
        creation_time: store.clock().read().unwrap(),
    }
}

/// A `users` `doc_write` with no email column.
pub(crate) fn user_without_email(store: &EmbeddedStore, id: &str) -> DocWrite {
    DocWrite {
        table: "users".into(),
        id: id.into(),
        data: storage::testkit::data(r#"{"profile":{}}"#),
        cols: vec![],
        creation_time: store.clock().read().unwrap(),
    }
}

/// An `issues` `doc_write` with a fresh monotonic creation time.
pub(crate) fn issue(store: &EmbeddedStore, id: &str, title: &str, status: &str) -> DocWrite {
    DocWrite {
        table: "issues".into(),
        id: id.into(),
        data: storage::testkit::data(&format!(r#"{{"title":"{title}"}}"#)),
        cols: vec![("status".into(), ColValue::Text(status.into()))],
        creation_time: store.clock().read().unwrap(),
    }
}

/// A `flags` `doc_write` with the given boolean column value.
pub(crate) fn flag(store: &EmbeddedStore, id: &str, active: ColValue) -> DocWrite {
    DocWrite {
        table: "flags".into(),
        id: id.into(),
        data: storage::testkit::data(r#"{"active":true}"#),
        cols: vec![("active".into(), active)],
        creation_time: store.clock().read().unwrap(),
    }
}

/// A write batch of `doc_writes` only.
pub(crate) fn doc_writes(rows: Vec<DocWrite>) -> WriteBatch {
    WriteBatch {
        doc_writes: rows,
        merge_ops: vec![],
        merge_seeds: vec![],
        deletes: vec![],
        fresh_ids: vec![],
        data_only_ids: vec![],
        commit_ts_doc_writes: vec![],
        id_mappings: vec![],
        schedules: vec![],
    }
}

/// Walk an entire scan through its cursor chain at the given page size, returning every id in page
/// order and asserting page-size invariants along the way.
pub(crate) fn paged_ids(store: &EmbeddedStore, spec: &ReadSpec, page_size: usize) -> Vec<String> {
    let mut ids = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = store
            .doc()
            .page()
            .read(&ReadSpec {
                page_size: Some(page_size),
                cursor: cursor.clone(),
                ..spec.clone()
            })
            .unwrap();
        let page_ids = doc_ids(&page);
        assert!(page_ids.len() <= page_size);
        if page.cursor.is_some() {
            assert_eq!(page_ids.len(), page_size);
        }
        ids.extend(page_ids);
        match page.cursor {
            Some(next) => {
                assert_ne!(cursor.as_ref(), Some(&next), "a page repeated its cursor");
                cursor = Some(next);
            }
            None => return ids,
        }
    }
}
pub(crate) fn prepare_migration(
    store: &EmbeddedStore,
    schema: &StoreSchema,
) -> Result<MigrationCandidate, StorageError> {
    let mut candidate = store.migration().prepare(schema)?;
    while let Some(generation) = candidate.cleanup_generation {
        while !store.migration().delete().step(generation)?.done {}
        candidate = store.migration().prepare(schema)?;
    }
    if candidate.required {
        while !store
            .migration()
            .copy()
            .step(candidate.candidate_generation)?
            .done
        {}
    }
    Ok(candidate)
}

pub(crate) fn cutover_migration(
    store: &EmbeddedStore,
    schema: &StoreSchema,
    generation: i64,
) -> Result<(), StorageError> {
    store.migration().finalize(schema, generation)?;
    store.migration().bind(schema, generation)?;
    let materialization: Result<(), StorageError> = (|| {
        while !store.migration().materialize().step(generation)?.done {}
        Ok(())
    })();
    let unbind = store.migration().unbind();
    materialization?;
    unbind?;
    store.migration().cutover(schema, generation)
}

pub(crate) fn remote_options() -> CommitOptions {
    CommitOptions::decode(
        Some("remote"),
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        false,
    )
    .expect("remote commit options decode")
}

pub(crate) fn existing_options(
    mutation_id: impl Into<String>,
    result: Option<String>,
) -> CommitOptions {
    CommitOptions::decode(
        None,
        Some(mutation_id.into()),
        None,
        None,
        result,
        None,
        None,
        false,
        false,
    )
    .expect("existing commit options decode")
}

/// A local commit under `mutation_id`: the rows it inserts carry that insert's provenance, and so
/// their collaborative fields their canonical lineage.
pub(crate) fn inserting(mutation_id: impl Into<String>) -> CommitOptions {
    CommitOptions::decode(
        None,
        Some(mutation_id.into()),
        Some("issues:create".to_owned()),
        Some("{}".to_owned()),
        Some("null".to_owned()),
        None,
        None,
        true,
        true,
    )
    .expect("inserting commit options decode")
}

pub(crate) fn terminal_options(
    call: MutationCall,
    result: impl Into<String>,
    fresh: bool,
    push: Option<(String, i64)>,
) -> CommitOptions {
    let (json, now_ms) = push.map_or((None, None), |(json, now_ms)| (Some(json), Some(now_ms)));
    CommitOptions::decode(
        None,
        Some(call.mutation_id),
        Some(call.name),
        Some(call.args),
        Some(result.into()),
        json,
        now_ms,
        fresh,
        false,
    )
    .expect("terminal commit options decode")
}

pub(crate) fn device_options() -> CommitOptions {
    CommitOptions::decode(
        Some("device"),
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        true,
    )
    .expect("device commit options decode")
}

pub(crate) fn merge_schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            columns: vec![ColumnDef {
                name: "status".into(),
                field: None,
            }],
            merge_fields: vec![MergeFieldDef {
                field: "body".into(),
                kind: MergeFieldKind::Text,
                optional: false,
                projection: None,
                member: None,
                shape: None,
            }],
            document: None,
            indexes: vec![IndexDef {
                name: "by_status".into(),
                fields: vec!["status".into()],
                columns: None,
            }],
        }],
    }
}

pub(crate) fn request() -> MergeFieldAuthorRequest {
    MergeFieldAuthorRequest {
        table: "notes".to_owned(),
        row_id: "note-1".to_owned(),
        field: "body".to_owned(),
        kind: MergeFieldKind::Doc,
    }
}

pub(crate) fn plan(mut value: Value) -> MergeAuthorPlan {
    if value.get("result").is_none() {
        value["result"] = json!({"type": "null"});
    }
    MergeAuthorPlan::from_json(&value.to_string()).expect("plan")
}

pub(crate) fn complete_empty_queue_policy(store: &EmbeddedStore, generation: i64) {
    assert!(store
        .migration()
        .policy()
        .write(generation, r#"{"collectComplete":true,"thresholds":[]}"#,)
        .unwrap());
}

/// The bytes of the files beside `path` whose names `matches` admits, given the store's name.
fn files_bytes(path: &std::path::Path, matches: impl Fn(&str, &str) -> bool) -> u64 {
    let (Some(dir), Some(name)) = (
        path.parent(),
        path.file_name().and_then(|name| name.to_str()),
    ) else {
        return 0;
    };
    std::fs::read_dir(dir).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|file| matches(name, file))
            })
            .filter_map(|entry| entry.metadata().ok())
            .map(|meta| meta.len())
            .sum()
    })
}

/// Bytes the store's commit log holds.
pub(crate) fn log_bytes(path: &std::path::Path) -> u64 {
    files_bytes(path, |name, file| file.starts_with(&format!("{name}.log.")))
}

/// Bytes the store keeps outside its log: its segments.
pub(crate) fn data_bytes(path: &std::path::Path) -> u64 {
    files_bytes(path, |name, file| {
        file.starts_with(&format!("{name}.segment."))
    })
}

/// Bytes every file of the store holds.
pub(crate) fn stored_bytes(path: &std::path::Path) -> u64 {
    files_bytes(path, |name, file| file.starts_with(name))
}

/// Stores a file of `bytes` under `storage_id`, whose payload the store keeps by hash.
pub(crate) fn file_write(store: &EmbeddedStore, storage_id: &str, bytes: &[u8]) {
    store
        .file()
        .write(storage::FileStore {
            bytes: bytes.to_vec(),
            metadata: storage::FileMetadata {
                storage_id: storage_id.to_owned(),
                sha256: "0".repeat(64),
                size: i64::try_from(bytes.len()).expect("size"),
                content_type: None,
                source: None,
                created_time: 1,
                updated_time: 1,
            },
        })
        .expect("file");
}

/// Completes the upload of `storage_id` as the deployment's `hosted`: a file deleted only after
/// its upload maps it drops its bytes with the delete.
pub(crate) fn file_uploaded(store: &EmbeddedStore, storage_id: &str, hosted: &str) {
    let claimed = store
        .upload()
        .lease()
        .write(storage::UploadLeaseWrite::Claimed {
            local_storage_id: None,
            owner: "uploader".to_owned(),
            now_ms: 1,
            lease_until: i64::MAX,
        })
        .expect("claim")
        .expect("a pending upload");
    assert_eq!(
        claimed.local_storage_id, storage_id,
        "uploads claim oldest first"
    );
    assert!(store
        .upload()
        .complete(storage_id, "uploader", hosted, 1)
        .expect("complete"));
}

/// How many record payloads the store holds, referenced or not.
pub(crate) fn payloads(store: &EmbeddedStore) -> usize {
    store
        .entries()
        .expect("entries")
        .iter()
        .filter(|(label, _, _)| label == "OriginPayload")
        .count()
}

/// A text splice as a mutation edits the text: the scalars it removes and the one it inserts after
/// located by index in the field as it stands, then retracted and anchored by identity.
pub(crate) fn splice(
    store: &EmbeddedStore,
    at: &storage::FieldAt<'_>,
    index: impl TryInto<usize>,
    delete: impl TryInto<usize>,
    insert: &str,
) -> storage::MergeOperation {
    let index = index.try_into().ok().expect("a splice index");
    let delete = delete.try_into().ok().expect("a splice length");
    let locate = |index: usize| -> Value {
        let read = store
            .merge()
            .materialized()
            .read(
                at,
                storage::MergeMaterializedReadRequest::from_json(
                    &json!({
                        "address": {"kind": "text", "ref": null},
                        "method": "locate",
                        "args": {"index": index.to_string()},
                    })
                    .to_string(),
                )
                .expect("a locate request"),
            )
            .expect("locate a scalar");
        let scalar: Value = serde_json::from_str(&read.into_json()).expect("json");
        let id = &scalar["id"];
        json!({"operationId": id["operationId"], "scalarOffset": id["scalarOffset"]})
    };
    let mut commands = Vec::new();
    if delete > 0 {
        let scalars: Vec<Value> = (index..index + delete)
            .map(
                |at| json!({"ref": {"type": "externalScalar", "selector": locate(at)}, "count": 1}),
            )
            .collect();
        commands.push(json!({
            "type": "textRetract", "slot": commands.len(), "target": {"type": "root"},
            "scalars": scalars,
        }));
    }
    if !insert.is_empty() {
        let anchor = if index == 0 {
            json!({"type": "start"})
        } else {
            json!({"type": "after", "ref": {"type": "externalScalar", "selector": locate(index - 1)}})
        };
        commands.push(json!({
            "type": "textInsert", "slot": commands.len(), "target": {"type": "root"},
            "anchor": anchor, "text": insert,
        }));
    }
    storage::MergeOperation::Plan {
        plan: json!({"commands": commands, "result": {"type": "null"}}).to_string(),
        group: None,
    }
}

/// Text inserted at one end of a text root: `start` or `end`.
pub(crate) fn insert_text(at: &str, text: &str) -> storage::MergeOperation {
    storage::MergeOperation::Plan {
        plan: json!({
            "commands": [{
                "type": "textInsert", "slot": 0, "target": {"type": "root"},
                "anchor": {"type": at}, "text": text,
            }],
            "result": {"type": "null"},
        })
        .to_string(),
        group: None,
    }
}

/// A field's stored frames as a deployment's log pages them to a replica pulling it: each frame
/// one effect, carried to `lineage`, under ascending cursors below every other test cursor.
pub(crate) fn logged(bytes: &[u8], lineage: [u8; 32]) -> Vec<storage::RemoteMergeEffect> {
    use sha2::Digest as _;
    let carried = storage::testkit::relineage(bytes, lineage);
    let update = merge::Update::decode(&carried).expect("a field's stored frames");
    update
        .frames()
        .iter()
        .enumerate()
        .map(|(at, frame)| {
            let hash = merge::bytes::hex(&sha2::Sha256::digest(frame));
            // An effect id names one effect across every field the store holds.
            storage::RemoteMergeEffect {
                learned: None,
                effect_id: format!("logged:{hash}"),
                cursor: format!("0:{at:08}"),
                payload: frame.to_vec(),
                hash,
            }
        })
        .collect()
}
