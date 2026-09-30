use binding::{
    Failure, FieldRef, Manifest, MergeFieldDef, Placement, ReadAnswer, StoreCall, TableDef, Writer,
};

use crate::support::{schema, Store};

fn documents() -> storage::StoreSchema {
    storage::StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![storage::TableDef {
            search_indexes: Vec::new(),
            name: "documents".to_owned(),
            placement: storage::TablePlacement::Replicated,
            columns: vec![],
            merge_fields: vec![storage::MergeFieldDef {
                field: "body".to_owned(),
                kind: storage::MergeFieldKind::Doc,
                optional: false,
                paged: false,
                projection: None,
                member: None,
            }],
            local_fields: vec![],
            document: None,
            indexes: vec![],
        }],
    }
}

fn body() -> FieldRef {
    FieldRef {
        table: "documents".to_owned(),
        row_id: "document-1".to_owned(),
        field: "body".to_owned(),
    }
}

#[test]
fn a_manifest_read_returns_its_frontiers_as_bytes_and_refuses_trailing_arguments() {
    let path = storage::testkit::Scratch::path("mobile-merge-manifest.db");
    let seeded = storage::EmbeddedStore::open(&path.to_string_lossy(), "", "").expect("open");
    seeded.setup(&documents()).expect("setup");
    seeded
        .id()
        .write(&storage::IdMapping {
            table: "documents".to_owned(),
            local_id: "document-1".to_owned(),
            mapping: storage::IdMappingContent::Mapped {
                convex_id: "hosted-document-1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("id.write");
    storage::testkit::manifest_write(
        &seeded,
        &storage::MergeFieldManifest {
            table: "documents".to_owned(),
            row_id: "document-1".to_owned(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Doc,
            epoch: 1,
            version: 1,
            frontier: vec![1, 2],
            accepted_frontier: vec![3, 4],
            accepted_cursor: None,
            checkpoint: None,
            held: true,
        },
    )
    .expect("manifest write");
    seeded.close().expect("close");

    let store = Store::open(&path);
    let manifest = store
        .call(
            &StoreCall::MergeManifestRead { field: body() },
            &mut |input| input.option(&mut Manifest::decode),
        )
        .expect("merge.manifestRead")
        .expect("the manifest exists");
    assert_eq!(manifest.frontier, [1, 2]);
    assert_eq!(manifest.accepted_frontier, [3, 4]);

    let mut out = Writer::new();
    StoreCall::MergeManifestRead { field: body() }.encode(&mut out);
    out.bool(true);
    let trailing = store.invoke(&out.finish());
    assert!(
        binding::Reply::decode(&trailing, &mut |_| Ok(())).is_err(),
        "a call with bytes past its arguments is refused"
    );
    store.close();
}

#[test]
fn a_materialized_read_of_an_unheld_row_is_target_not_live_and_a_malformed_request_refuses() {
    let store = Store::open(&storage::testkit::Scratch::path(
        "mobile-merge-materialized-read.db",
    ));
    store
        .done(&StoreCall::Setup {
            schema: schema(
                '0',
                vec![TableDef {
                    search_indexes: None,
                    name: "documents".to_owned(),
                    placement: Placement::Replicated,
                    columns: vec![],
                    merge_fields: Some(vec![MergeFieldDef::Doc {
                        field: "body".to_owned(),
                        optional: false,
                        projection: "null".to_owned(),
                        paged: false,
                    }]),
                    local_fields: None,
                    document: None,
                    indexes: vec![],
                }],
            ),
        })
        .expect("setup");
    let unheld = store.call(
        &StoreCall::MergeFieldReadBatch {
            field: body(),
            requests: vec![serde_json::json!({
                "address": { "kind": "map", "ref": null },
                "method": "get",
                "args": { "key": "missing" },
            })
            .to_string()],
        },
        &mut |input| input.list(&mut ReadAnswer::decode),
    );
    assert_eq!(
        unheld,
        Err(Failure(
            "[convex-embedded:EMBEDDED_INADMISSIBLE] merge admission refused targetNotLive"
                .to_owned()
        ))
    );

    let malformed = store.call(
        &StoreCall::MergeFieldReadBatch {
            field: body(),
            requests: vec!["not-json".to_owned()],
        },
        &mut |input| input.list(&mut ReadAnswer::decode),
    );
    assert!(malformed.is_err(), "a request that is not JSON is refused");
    store.close();
}
