//! Equivalence between the batched page-read sidecars and the per-row reads they replaced.
//!
//! `doc_page_read` collapses a page's projection, device-field, and merge-manifest lookups into a
//! few `IN` statements. These tests read the same rows one by one through the single-row APIs and
//! assert the batched page returns exactly that: same order, same versions, same overlays, same
//! materialized documents — including rows that have no projection, no overlay, or no manifest.

use crate::support;
use serde_json::Value;
use storage::{
    AuthoritativeRow, DocWrite, EmbeddedStore, LocalFieldDef, LocalFieldWrite, MergeFieldDef,
    MergeFieldKind, ReadSpec, RemoteMember, RemotePageWrite, StoreSchema, TableDef, TablePlacement,
    WriteBatch,
};
use support::device_options;
use support::remote_options;
use support::{doc_writes, parse_docs};

fn projection(server_id: &str, rank: i64, clock: Option<f64>) -> AuthoritativeRow {
    AuthoritativeRow {
        current_node_id: None,
        current_root_id: None,
        local_document_id: None,
        plain_hash: format!("plain:{server_id}:{rank}"),
        projection_hash: format!("sha256:{server_id}:{rank}"),
        logical_clock: clock,
        received_time: 1,
        row: Some(format!(
            r#"{{"_id":"{server_id}","_creationTime":1,"rank":{rank}}}"#
        )),
        server_document_id: server_id.into(),
        table: "notes".into(),
    }
}

fn sidecar_schema() -> StoreSchema {
    StoreSchema {
        hash: "a".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "notes".into(),
            placement: TablePlacement::Replicated,
            columns: vec![],
            merge_fields: vec![],
            local_fields: vec![LocalFieldDef {
                field: "expanded".into(),
                validator: None,
            }],
            document: None,
            indexes: vec![],
        }],
    }
}

fn manifest_schema() -> StoreSchema {
    StoreSchema {
        hash: "b".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "notes".into(),
            placement: TablePlacement::Replicated,
            columns: vec![],
            merge_fields: vec![
                MergeFieldDef {
                    field: "body".into(),
                    kind: MergeFieldKind::Text,
                    optional: false,
                    paged: false,
                    projection: None,
                    member: None,
                },
                MergeFieldDef {
                    field: "label".into(),
                    kind: MergeFieldKind::Text,
                    optional: true,
                    paged: false,
                    projection: None,
                    member: None,
                },
            ],
            local_fields: vec![],
            document: None,
            indexes: vec![],
        }],
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "the builder mirrors the JSON literal call sites that read most clearly inline"
)]
fn doc(id: &str, data: Value, creation_time: f64) -> DocWrite {
    DocWrite {
        table: "notes".into(),
        id: id.into(),
        data: storage::testkit::data(&data.to_string()),
        cols: vec![],
        creation_time,
    }
}

fn page(store: &EmbeddedStore) -> (Vec<String>, Vec<Value>) {
    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "notes".into(),
            page_size: Some(64),
            ..ReadSpec::default()
        })
        .unwrap();
    let ids = parse_docs(&page)
        .iter()
        .map(|doc| doc["_id"].as_str().unwrap().to_owned())
        .collect();
    (ids, parse_docs(&page))
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one fixture seeds the pulled, local, and overlaid rows the equivalence check covers"
)]
fn batched_page_sidecars_match_every_per_row_read() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("read_batch_sidecars.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&sidecar_schema()).unwrap();

    // Two pulled rows adopt distinct clocks; the third is a local document with no projection.
    store
        .remote()
        .page()
        .write(&RemotePageWrite {
            subscription: "notes:list".into(),
            members: vec![
                RemoteMember {
                    table: "notes".into(),
                    server_document_id: "s-a".into(),
                },
                RemoteMember {
                    table: "notes".into(),
                    server_document_id: "s-c".into(),
                },
            ],
            projections: vec![
                projection("s-a", 1, Some(11.0)),
                projection("s-c", 3, Some(33.0)),
            ],
            merge: Vec::new(),
            blobs: Vec::new(),
            received_time: 1,
            result: None,
        })
        .unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![doc("local-b", serde_json::json!({ "rank": 2 }), 2.0)]),
            &remote_options(),
        )
        .unwrap();

    let (discovered, _) = page(&store);
    assert_eq!(discovered.len(), 3, "two pulled rows and one local row");
    let with_overlay = discovered
        .iter()
        .find(|id| id.as_str() != "local-b")
        .unwrap()
        .clone();

    // A device overlay on exactly one row leaves the others absent.
    store
        .doc()
        .commit(
            WriteBatch {
                local_field_writes: vec![LocalFieldWrite {
                    table: "notes".into(),
                    id: with_overlay.clone(),
                    field: "expanded".into(),
                    value: serde_json::json!(true),
                }],
                ..WriteBatch::default()
            },
            &device_options(),
        )
        .unwrap();

    let (ids, docs) = page(&store);
    assert_eq!(ids, discovered, "the batched page preserves scan order");
    let keys = store
        .doc()
        .keys()
        .read(&ReadSpec {
            table: "notes".into(),
            page_size: Some(64),
            ..ReadSpec::default()
        })
        .unwrap();
    let key_ids: Vec<String> = storage::testkit::parse_docs(&keys)
        .iter()
        .map(|value| value["_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        ids, key_ids,
        "document order matches the un-materialized scan order"
    );

    let batched = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "notes".into(),
            page_size: Some(64),
            ..ReadSpec::default()
        })
        .unwrap();
    for (id, doc) in ids.iter().zip(&docs) {
        let per_row: Value = storage::json::encode(
            &store
                .doc()
                .read("notes", id)
                .unwrap()
                .unwrap()
                .document()
                .unwrap(),
        );
        assert_eq!(doc, &per_row, "materialized document for {id}");

        assert_eq!(
            batched.versions.get(id).copied(),
            store.doc().version().read("notes", id).unwrap(),
            "adoption version for {id}"
        );

        let overlay = store.doc().local_fields().read("notes", id).unwrap();
        assert_eq!(
            batched.local_fields.get(id),
            (!overlay.is_empty()).then_some(&overlay),
            "device overlay for {id}"
        );
    }
    assert_eq!(
        batched.versions.len(),
        2,
        "only the two projected rows carry a version"
    );
    assert_eq!(batched.local_fields.len(), 1);
    assert_eq!(batched.local_fields[&with_overlay]["expanded"], true);
}

#[test]
fn batched_page_stays_exact_across_chunk_boundaries() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("read_batch_chunks.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&manifest_schema()).unwrap();

    // More rows than one batch chunk, so the projection, overlay, and manifest statements all
    // split and the page reassembles them in scan order.
    let rows: Vec<DocWrite> = (0..300)
        .map(|index| {
            doc(
                &format!("row-{index:03}"),
                serde_json::json!({ "body": "" }),
                1.0,
            )
        })
        .collect();
    store
        .doc()
        .commit(doc_writes(rows), &remote_options())
        .unwrap();

    let batched = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "notes".into(),
            page_size: Some(300),
            ..ReadSpec::default()
        })
        .unwrap();
    let docs = parse_docs(&batched);
    assert_eq!(docs.len(), 300);
    let ids: Vec<&str> = docs
        .iter()
        .map(|doc| doc["_id"].as_str().unwrap())
        .collect();
    assert!(
        ids.windows(2).all(|pair| pair[0] < pair[1]),
        "ids arrive in stable ascending order"
    );
    for (id, doc) in ids.iter().zip(&docs) {
        let per_row: Value = storage::json::encode(
            &store
                .doc()
                .read("notes", id)
                .unwrap()
                .unwrap()
                .document()
                .unwrap(),
        );
        assert_eq!(doc, &per_row, "materialized document for {id}");
    }
}
