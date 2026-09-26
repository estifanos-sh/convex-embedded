//! doc — migrated from the former inline `src/tests.rs`, reaching private internals only
//! through `storage::testkit`. Run with `--features testkit`.

use crate::support;
use storage::FieldAt;
use storage::*;
use support::*;

fn legacy_document_schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "documents".into(),
            placement: TablePlacement::Device,
            local_fields: vec![],
            columns: vec![
                ColumnDef {
                    name: "idx_slug".into(),
                    field: Some("slug".into()),
                },
                ColumnDef {
                    name: "idx_updatedat".into(),
                    field: Some("updatedAt".into()),
                },
            ],
            merge_fields: vec![],
            document: None,
            indexes: vec![
                IndexDef {
                    name: "by_slug".into(),
                    fields: vec!["slug".into()],
                    columns: Some(vec!["idx_slug".into()]),
                },
                IndexDef {
                    name: "by_updatedAt".into(),
                    fields: vec!["updatedAt".into()],
                    columns: Some(vec!["idx_updatedat".into()]),
                },
            ],
        }],
    }
}

fn current_document_schema() -> StoreSchema {
    let mut schema = legacy_document_schema();
    schema.hash = "1".repeat(64);
    let documents = &mut schema.tables[0];
    documents.columns.push(ColumnDef {
        name: "idx_title".into(),
        field: Some("title".into()),
    });
    documents.indexes.push(IndexDef {
        name: "by_title".into(),
        fields: vec!["title".into()],
        columns: Some(vec!["idx_title".into()]),
    });
    schema
}

#[test]
fn round_trips_and_persists() {
    let path = storage::testkit::Scratch::path("rs_roundtrip.db");
    let p = path.to_str().unwrap();

    let first_ct;
    {
        let store = EmbeddedStore::open(p, "", "").unwrap();
        store.setup(&schema()).unwrap();
        let up = issue(&store, "i1", "hello", "open");
        first_ct = up.creation_time;
        commit(&store, doc_writes(vec![up]));

        let got = read_doc(&store, "issues", "i1").expect("row");
        assert_eq!(got["_id"], "i1");
        assert!(got["_creationTime"].as_f64().expect("real").is_finite());
        assert_eq!(got["title"], "hello");
        assert!(store.doc().read("issues", "missing").unwrap().is_none());
    }

    let store = EmbeddedStore::open(p, "", "").unwrap();
    store.setup(&schema()).unwrap();
    assert_eq!(
        read_doc(&store, "issues", "i1").expect("persists across reopen")["_id"],
        "i1"
    );

    let up2 = issue(&store, "i2", "world", "open");
    let second_ct = up2.creation_time;
    commit(&store, doc_writes(vec![up2]));
    assert!(second_ct > first_ct);

    let all = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "issues".into(),
            order: Order::Asc,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(doc_ids(&all).len(), 2);
    assert!(all.cursor.is_none());
}

#[test]
fn commit_reports_row_changes_for_observability() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_commit_changes.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();

    let result = commit(
        &store,
        doc_writes(vec![issue(&store, "i1", "First", "open")]),
    );
    assert_eq!(result.changed_tables, vec!["issues"]);
    assert_eq!(result.changes.len(), 1);
    let doc_write = &result.changes[0];
    assert_eq!(doc_write.op, RowChangeOp::Write);
    assert_eq!(doc_write.table, "issues");
    assert_eq!(doc_write.id, "i1");
    let row: serde_json::Value = serde_json::from_str(
        doc_write
            .row
            .as_deref()
            .expect("doc_write carries row body"),
    )
    .unwrap();
    assert_eq!(row["_id"], "i1");
    assert_eq!(row["title"], "First");

    let result = commit(
        &store,
        WriteBatch {
            merge_ops: Vec::new(),
            merge_restores: vec![],
            local_field_writes: vec![],
            local_field_deletes: vec![],
            doc_writes: vec![],
            deletes: vec![DeleteIn {
                table: "issues".into(),
                id: "i1".into(),
            }],
            fresh_ids: vec![],
            data_only_ids: vec![],
            commit_ts_doc_writes: vec![],
            commit_ts_local_field_writes: vec![],
            id_mappings: vec![],
            schedules: vec![],
        },
    );
    assert_eq!(result.changes.len(), 1);
    let deleted = &result.changes[0];
    assert_eq!(deleted.op, RowChangeOp::Delete);
    assert_eq!(deleted.table, "issues");
    assert_eq!(deleted.id, "i1");
    assert!(deleted.row.is_none());
}

#[test]
fn data_only_update_changes_body_without_rewriting_index_columns() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_data_only_update.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let first = issue(&store, "i1", "before", "open");
    let creation_time = first.creation_time;
    commit(&store, doc_writes(vec![first]));

    commit(
        &store,
        WriteBatch {
            merge_ops: Vec::new(),
            merge_restores: vec![],
            local_field_writes: vec![],
            local_field_deletes: vec![],
            doc_writes: vec![DocWrite {
                table: "issues".into(),
                id: "i1".into(),
                data: storage::testkit::data(r#"{"title":"after"}"#),
                cols: vec![("status".into(), ColValue::Text("open".into()))],
                creation_time,
            }],
            data_only_ids: vec![RowKey {
                table: "issues".into(),
                document_id: "i1".into(),
            }],
            commit_ts_doc_writes: vec![],
            commit_ts_local_field_writes: vec![],
            deletes: vec![],
            fresh_ids: vec![],
            id_mappings: vec![],
            schedules: vec![],
        },
    );

    let got = read_doc(&store, "issues", "i1").expect("row");
    assert_eq!(got["title"], "after");
    let indexed = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "issues".into(),
            index: Some("by_status".into()),
            bounds: Some(vec![Bound::Eq {
                value: ColValue::Text("open".into()),
            }]),
            order: Order::Asc,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(doc_ids(&indexed), vec!["i1"]);
}

#[test]
fn supports_camel_case_indexed_fields() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_camel_case_index.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    let schema = StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "documents".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![ColumnDef {
                name: "idx_updatedat".into(),
                field: Some("updatedAt".into()),
            }],
            merge_fields: vec![],
            document: None,
            indexes: vec![IndexDef {
                name: "by_updatedAt".into(),
                fields: vec!["updatedAt".into()],
                columns: Some(vec!["idx_updatedat".into()]),
            }],
        }],
    };
    store.setup(&schema).unwrap();
    commit(
        &store,
        doc_writes(vec![
            DocWrite {
                table: "documents".into(),
                id: "documents|old".into(),
                data: storage::testkit::data(r#"{"title":"Old","updatedAt":10}"#),
                cols: vec![("idx_updatedat".into(), ColValue::Integer(10))],
                creation_time: store.clock().read().unwrap(),
            },
            DocWrite {
                table: "documents".into(),
                id: "documents|new".into(),
                data: storage::testkit::data(r#"{"title":"New","updatedAt":20}"#),
                cols: vec![("idx_updatedat".into(), ColValue::Integer(20))],
                creation_time: store.clock().read().unwrap(),
            },
        ]),
    );
    store.setup(&schema).unwrap();

    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "documents".into(),
            index: Some("by_updatedAt".into()),
            bounds: Some(vec![Bound::Range {
                lower: Some(ColValue::Integer(15)),
                lower_inclusive: true,
                upper: None,
                upper_inclusive: false,
            }]),
            order: Order::Asc,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(doc_ids(&page), vec!["documents|new"]);
}

#[test]
fn setup_preserves_data_when_exact_layout_identity_matches() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_layout_match.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    commit(
        &store,
        doc_writes(vec![issue(&store, "i1", "First", "open")]),
    );

    store.setup(&schema()).unwrap();
    assert!(read_doc(&store, "issues", "i1").is_some());
}

#[test]
fn direct_setup_rejects_contract_changes_and_migration_rebuilds_derived_rows() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_schema_signature.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    commit(
        &store,
        doc_writes(vec![issue(&store, "i1", "First", "open")]),
    );

    let mut changed = schema();
    changed.tables.push(TableDef {
        name: "notes".into(),
        placement: TablePlacement::Replicated,
        local_fields: vec![],
        columns: vec![],
        merge_fields: vec![],
        document: None,
        indexes: vec![],
    });
    changed.hash = "1".repeat(64);
    assert!(matches!(
        store.setup(&changed),
        Err(StorageError::IncompatibleStore(_))
    ));
    assert!(read_doc(&store, "issues", "i1").is_some());

    let candidate = support::prepare_migration(&store, &changed).unwrap();
    complete_empty_queue_policy(&store, candidate.candidate_generation);
    support::cutover_migration(&store, &changed, candidate.candidate_generation).unwrap();
    assert!(read_doc(&store, "issues", "i1").is_none());
    commit(
        &store,
        doc_writes(vec![DocWrite {
            table: "notes".into(),
            id: "n1".into(),
            data: storage::testkit::data(r#"{"text":"kept"}"#),
            cols: vec![],
            creation_time: store.clock().read().unwrap(),
        }]),
    );
    assert_eq!(read_doc(&store, "notes", "n1").unwrap()["text"], "kept");
}

#[test]
fn migration_rebuilds_new_index_columns_from_originated_documents() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_schema_index_backfill.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&legacy_document_schema()).unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![DocWrite {
                table: "documents".into(),
                id: "documents|indexed".into(),
                data: storage::testkit::data(
                    r#"{"slug":"indexed","title":"Indexed","updatedAt":36}"#,
                ),
                cols: vec![
                    ("idx_slug".into(), ColValue::Text("indexed".into())),
                    ("idx_updatedat".into(), ColValue::Integer(36)),
                ],
                creation_time: store.clock().read().unwrap(),
            }]),
            &device_options(),
        )
        .unwrap();

    let current = current_document_schema();
    let candidate = support::prepare_migration(&store, &current).unwrap();
    complete_empty_queue_policy(&store, candidate.candidate_generation);
    support::cutover_migration(&store, &current, candidate.candidate_generation).unwrap();
    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "documents".into(),
            index: Some("by_title".into()),
            bounds: Some(vec![Bound::Eq {
                value: ColValue::Text("Indexed".into()),
            }]),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(doc_ids(&page), vec!["documents|indexed"]);
}

#[test]
fn identity_keys_are_isolated() {
    let path = storage::testkit::Scratch::path("rs_identity.db");
    let p = path.to_str().unwrap();
    let store = EmbeddedStore::open(p, "", "a").unwrap();
    store.setup(&schema()).unwrap();
    commit(&store, doc_writes(vec![issue(&store, "same", "A", "open")]));
    store.identity().write("b", None).unwrap();
    commit(
        &store,
        doc_writes(vec![issue(&store, "same", "B", "closed")]),
    );
    assert_eq!(
        read_doc(&store, "issues", "same").expect("b row")["title"],
        "B"
    );
    store.identity().write("a", None).unwrap();
    assert_eq!(
        read_doc(&store, "issues", "same").expect("a row")["title"],
        "A"
    );
}

#[test]
fn concurrent_openers_observe_the_lifetime_owner() {
    let path = storage::testkit::Scratch::path("rs_concurrent_same_identity.db");
    let p = path.to_string_lossy().into_owned();
    let store = EmbeddedStore::open(&p, "", "same").unwrap();
    store.setup(&schema()).unwrap();

    let handles: Vec<_> = (0..6)
        .map(|i| {
            let p = p.clone();
            std::thread::spawn(move || {
                let error = EmbeddedStore::open(&p, "", "same")
                    .err()
                    .unwrap_or_else(|| panic!("opener {i} unexpectedly acquired the store"));
                assert!(error.is_transient());
            })
        })
        .collect();

    for handle in handles {
        handle.join().unwrap();
    }
    drop(store);
    EmbeddedStore::open(&p, "", "same").unwrap();
}

#[test]
fn setup_rejects_invalid_and_reserved_schema_names() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_idents.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    for name in ["issues; DROP TABLE x", "", "1abc"] {
        let bad = StoreSchema {
            hash: "0".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                name: name.into(),
                placement: TablePlacement::Replicated,
                local_fields: vec![],
                columns: vec![],
                merge_fields: vec![],
                document: None,
                indexes: vec![],
            }],
        };
        assert!(matches!(
            store.setup(&bad),
            Err(StorageError::InvalidIdent(_))
        ));
    }
    let reserved = StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![ColumnDef {
                name: "data".into(),
                field: None,
            }],
            merge_fields: vec![],
            document: None,
            indexes: vec![],
        }],
    };
    assert!(matches!(
        store.setup(&reserved),
        Err(StorageError::ReservedColumn(name)) if name == "data"
    ));
}

#[test]
fn commit_applies_mixed_batch_and_rolls_back_failed_writes() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_commit.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&bool_schema()).unwrap();
    commit(
        &store,
        doc_writes(vec![
            flag(&store, "keep", ColValue::Bool(true)),
            flag(&store, "remove", ColValue::Bool(false)),
        ]),
    );
    commit(
        &store,
        WriteBatch {
            merge_ops: Vec::new(),
            merge_restores: vec![],
            local_field_writes: vec![],
            local_field_deletes: vec![],
            doc_writes: vec![flag(&store, "new", ColValue::Bool(true))],
            deletes: vec![DeleteIn {
                table: "flags".into(),
                id: "remove".into(),
            }],
            fresh_ids: vec![],
            data_only_ids: vec![],
            commit_ts_doc_writes: vec![],
            commit_ts_local_field_writes: vec![],
            id_mappings: vec![],
            schedules: vec![],
        },
    );
    assert!(store.doc().read("flags", "new").unwrap().is_some());
    assert!(store.doc().read("flags", "remove").unwrap().is_none());

    commit(
        &store,
        doc_writes(vec![flag(
            &store,
            "mixed",
            ColValue::Text("not-an-integer".into()),
        )]),
    );
    assert!(store.doc().read("flags", "mixed").unwrap().is_some());
}

#[test]
fn splices_empty_documents_without_a_trailing_comma() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_splice_empty.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    commit(
        &store,
        doc_writes(vec![DocWrite {
            table: "t".into(),
            id: "empty".into(),
            data: storage::testkit::data("{}"),
            cols: vec![],
            creation_time: store.clock().read().unwrap(),
        }]),
    );

    let doc = read_doc(&store, "t", "empty").expect("row");
    assert_eq!(doc["_id"], "empty");
    assert_eq!(doc.as_object().unwrap().len(), 2);

    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "t".into(),
            order: Order::Asc,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(doc_ids(&page), vec!["empty"]);
}

#[test]
fn splices_ids_that_need_json_escaping() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_splice_escape.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let id = "t|quote\"back\\slash\u{1}end";
    commit(
        &store,
        doc_writes(vec![DocWrite {
            table: "t".into(),
            id: id.into(),
            data: storage::testkit::data(r#"{"v":1}"#),
            cols: vec![],
            creation_time: store.clock().read().unwrap(),
        }]),
    );

    let doc = read_doc(&store, "t", id).expect("row");
    assert_eq!(doc["_id"], id);
    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "t".into(),
            order: Order::Asc,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(doc_ids(&page), vec![id]);
}

#[test]
fn creation_times_round_trip_exactly_through_page_text() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_splice_f64.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let times = [
        1_749_740_000_000.0 + 1.0 / 128.0,
        0.1 + 0.2,
        1_234_567_890_123.456_7,
    ];
    for (i, ct) in times.iter().enumerate() {
        commit(
            &store,
            doc_writes(vec![DocWrite {
                table: "t".into(),
                id: format!("f{i}"),
                data: storage::testkit::data("{}"),
                cols: vec![],
                creation_time: *ct,
            }]),
        );
    }

    for (i, ct) in times.iter().enumerate() {
        let doc = read_doc(&store, "t", &format!("f{i}")).expect("row");
        let parsed = doc["_creationTime"].as_f64().expect("real");
        assert_eq!(parsed.to_bits(), ct.to_bits(), "f{i}");
    }
}

#[test]
fn rejects_corrupt_non_object_data_when_splicing() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_splice_corrupt.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let result = store.doc().commit(
        doc_writes(vec![DocWrite {
            table: "t".into(),
            id: "bad".into(),
            data: storage::testkit::data("[1]"),
            cols: vec![],
            creation_time: store.clock().read().unwrap(),
        }]),
        &CommitOptions::default(),
    );

    assert!(matches!(result, Err(StorageError::Decode { .. })));
    assert!(store.doc().read("t", "bad").unwrap().is_none());
}

/// The WAL folds into the main file and truncates on checkpoint, and the data survives a reopen.
#[test]
fn wal_write_truncates_and_preserves_data() {
    let path = storage::testkit::Scratch::path("wal_write_truncates.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    for index in 0..50 {
        store
            .doc()
            .commit(
                WriteBatch {
                    doc_writes: vec![DocWrite {
                        cols: Vec::new(),
                        creation_time: f64::from(index),
                        data: storage::testkit::data(&format!(r#"{{"title":"row {index}"}}"#)),
                        id: format!("issues|{index:03}"),
                        table: "issues".into(),
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .unwrap();
    }
    let before = support::log_bytes(&path);
    assert!(before > 0, "commits should have grown the WAL");

    store.wal().write().unwrap();

    let after = support::log_bytes(&path);
    assert!(
        after < before,
        "checkpoint must shrink the WAL ({before} -> {after})"
    );
    drop(store);
    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&schema()).unwrap();
    let page = reopened
        .doc()
        .page()
        .read(&ReadSpec {
            table: "issues".into(),
            ..ReadSpec::default()
        })
        .unwrap();
    assert!(storage::testkit::parse_docs(&page)
        .iter()
        .any(|doc| doc["title"] == "row 49"));
}

/// Commits only ever append to the WAL; folding it back into the database is the store's job.
///
/// The engine's automatic checkpoint runs inside whichever commit crosses its frame threshold, and
/// backfills every page of the WAL in that commit — one synchronous file write per page on the
/// browser's OPFS. A sustained commit run must therefore keep growing the WAL and leave the
/// database file untouched until `wal_write` moves the frames across.
#[test]
fn commits_only_append_to_the_wal() {
    let path = storage::testkit::Scratch::path("wal_append_only.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let database_bytes = support::data_bytes(&path);
    let mut previous_wal = support::log_bytes(&path);
    for index in 0..200 {
        commit(
            &store,
            doc_writes(vec![issue(&store, &format!("i{index:03}"), "row", "open")]),
        );
        let wal_bytes = support::log_bytes(&path);
        assert!(
            wal_bytes >= previous_wal,
            "commit {index} rewound the WAL ({previous_wal} -> {wal_bytes})"
        );
        previous_wal = wal_bytes;
        assert_eq!(
            support::data_bytes(&path),
            database_bytes,
            "commit {index} wrote the database file instead of only appending"
        );
    }
    drop(store);
    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    reopened.setup(&schema()).unwrap();
    assert!(
        read_doc(&reopened, "issues", "i199").is_some(),
        "a store that closed without checkpointing must recover every row from the WAL alone"
    );
    reopened.wal().write().unwrap();
    assert!(
        support::log_bytes(&path) < previous_wal && support::data_bytes(&path) > database_bytes,
        "the store's checkpoint must move the appended frames into the database"
    );
}

fn merge_note_schema(hash: char, optional: bool, kind: MergeFieldKind) -> StoreSchema {
    StoreSchema {
        hash: hash.to_string().repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "notes".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![],
            merge_fields: vec![MergeFieldDef {
                paged: false,
                field: "body".into(),
                kind,
                optional,
                projection: None,
                member: None,
            }],
            document: None,
            indexes: vec![],
        }],
    }
}

#[test]
fn a_paged_merge_field_materializes_as_a_capability() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_merge_paged.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    let mut schema = merge_note_schema('e', false, MergeFieldKind::Doc);
    schema.tables[0].merge_fields[0].paged = true;
    store.setup(&schema).unwrap();
    commit(&store, note_write(&store, r#"{"title":"draft"}"#));

    let row = read_doc(&store, "notes", "n1").expect("row");
    assert_eq!(
        row["body"],
        serde_json::json!({
            "field": "body",
            "kind": "docField",
            "rowId": "n1",
            "table": "notes",
        })
    );
}

#[test]
fn a_push_insert_preserves_lineage_for_first_local_author() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_merge_push_insert_lineage.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    let mut schema = merge_note_schema('e', false, MergeFieldKind::Doc);
    schema.tables[0].merge_fields[0].paged = true;
    store.setup(&schema).unwrap();
    let mut batch = note_write(&store, r#"{"title":"draft"}"#);
    batch.fresh_ids.push(RowKey {
        table: "notes".into(),
        document_id: "n1".into(),
    });
    let options = CommitOptions::decode(
        Some("local"),
        Some("mutation-1".into()),
        None,
        None,
        None,
        Some(r#"{"mutationId":"mutation-1","commitSeq":0,"merge":[]}"#.into()),
        Some(1),
        false,
        false,
    )
    .expect("push options");
    store.doc().commit(batch, &options).expect("insert");

    let authored = store
        .merge()
        .author()
        .execute(
            MergeFieldAuthorRequest {
                table: "notes".into(),
                row_id: "n1".into(),
                field: "body".into(),
                kind: MergeFieldKind::Doc,
            },
            MergeAuthorPlan::from_json(
                r#"{"commands":[{"type":"containerCreate","slot":0,"kind":"text"},{"type":"mapAssign","slot":1,"target":{"type":"root"},"key":"body","value":{"type":"container","kind":"text","ref":{"type":"slot","slot":0,"output":"container"}}}],"result":{"type":"null"}}"#,
            )
            .expect("plan"),
        )
        .expect("first local author");
    let applied = store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".into(),
                        document_id: "n1".into(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation: MergeOperation::FieldMerge {
                        update: authored.update,
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::decode(
                Some("local"),
                Some("mutation-2".into()),
                None,
                None,
                None,
                Some(r#"{"mutationId":"mutation-2","commitSeq":0,"merge":[]}"#.into()),
                Some(2),
                false,
                false,
            )
            .expect("push options"),
        )
        .expect("apply authored update");
    assert!(applied.merge_ops[0].paged);
}

#[test]
fn a_paged_merge_field_must_be_a_required_document() {
    for (optional, kind) in [(true, MergeFieldKind::Doc), (false, MergeFieldKind::Text)] {
        let store = EmbeddedStore::open(
            storage::testkit::Scratch::path("rs_merge_invalid_paged.db")
                .to_str()
                .unwrap(),
            "",
            "",
        )
        .unwrap();
        let mut schema = merge_note_schema('f', optional, kind);
        schema.tables[0].merge_fields[0].paged = true;
        assert!(store
            .setup(&schema)
            .unwrap_err()
            .to_string()
            .contains("must be a required document"));
    }
}

fn note_write(store: &EmbeddedStore, data: &str) -> WriteBatch {
    doc_writes(vec![DocWrite {
        table: "notes".into(),
        id: "n1".into(),
        data: storage::testkit::data(data),
        cols: vec![],
        creation_time: store.clock().read().unwrap(),
    }])
}

#[test]
fn a_required_merge_field_without_causal_state_materializes_its_empty_value() {
    for (kind, empty) in [
        (MergeFieldKind::Text, serde_json::json!("")),
        (MergeFieldKind::Count, serde_json::json!(0)),
        (MergeFieldKind::Set, serde_json::json!([])),
        (MergeFieldKind::Doc, serde_json::json!({})),
    ] {
        let store = EmbeddedStore::open(
            storage::testkit::Scratch::path("rs_merge_empty.db")
                .to_str()
                .unwrap(),
            "",
            "",
        )
        .unwrap();
        store.setup(&merge_note_schema('1', false, kind)).unwrap();
        commit(&store, note_write(&store, r#"{"title":"draft"}"#));

        let row = read_doc(&store, "notes", "n1").expect("row");
        assert_eq!(row["body"], empty, "{kind:?} empty value");
    }
}

#[test]
fn reading_a_required_empty_merge_field_establishes_its_final_lineage() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_merge_empty_lineage.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store
        .setup(&merge_note_schema('1', false, MergeFieldKind::Doc))
        .unwrap();
    commit(&store, note_write(&store, r#"{"title":"draft"}"#));
    store
        .id()
        .write(&IdMapping {
            table: "notes".into(),
            local_id: "n1".into(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-n1".into(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .unwrap();
    assert!(store
        .merge()
        .manifest()
        .read(&FieldAt::new("notes", "n1", "body"))
        .unwrap()
        .is_none());

    let request = MergeMaterializedReadRequest::from_json(
        r#"{"address":{"kind":"map","ref":null},"method":"get","args":{"key":"title"}}"#,
    )
    .unwrap();
    assert!(store
        .merge()
        .materialized()
        .read(&FieldAt::new("notes", "n1", "body"), request)
        .unwrap()
        .is_some());
    let manifest = store
        .merge()
        .manifest()
        .read(&FieldAt::new("notes", "n1", "body"))
        .unwrap()
        .expect("required empty field lineage");
    assert_eq!(manifest.kind, MergeFieldKind::Doc);
    assert_eq!(manifest.epoch, 0);
}

#[test]
fn an_optional_merge_field_without_causal_state_stays_absent() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_merge_optional.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store
        .setup(&merge_note_schema('1', true, MergeFieldKind::Text))
        .unwrap();
    commit(&store, note_write(&store, r#"{"title":"draft"}"#));

    let row = read_doc(&store, "notes", "n1").expect("row");
    assert!(row.get("body").is_none(), "optional field materialized");
    assert!(store
        .merge()
        .manifest()
        .read(&FieldAt::new("notes", "n1", "body"))
        .unwrap()
        .is_none());
}

#[test]
fn a_merge_field_keeps_its_validators_across_the_stored_schema() {
    let path = storage::testkit::Scratch::path("merge_field_validators.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let mut schema = merge_note_schema('1', false, MergeFieldKind::Doc);
    schema.tables[0].merge_fields[0].projection =
        Some(serde_json::json!({ "type": "object", "value": {} }));
    schema.tables[0].merge_fields.push(MergeFieldDef {
        field: "tags".into(),
        kind: MergeFieldKind::Set,
        optional: true,
        paged: false,
        projection: None,
        member: Some(serde_json::json!({ "type": "string" })),
    });
    store.setup(&schema).unwrap();
    let candidate = store.migration().prepare(&schema).unwrap();
    assert_eq!(
        candidate.source_schema.tables[0].merge_fields,
        schema.tables[0].merge_fields
    );
}

// The `float_roundtrip` feature is what keeps a 17-digit stamp exact; without it serde_json
// rounds `1758400000000.5159` to `.516` and every artifact only escaped because the vendored
// convex crate enabled the feature for them.
#[test]
fn a_seventeen_digit_float_survives_the_storage_crate_alone() {
    let value: serde_json::Value = serde_json::from_str("1758400000000.5159").unwrap();
    assert_eq!(value.as_f64(), Some(1_758_400_000_000.515_9_f64));
    assert_eq!(serde_json::to_string(&value).unwrap(), "1758400000000.5159");
}

fn body_title(store: &EmbeddedStore) -> Result<Option<serde_json::Value>, StorageError> {
    let request = MergeMaterializedReadRequest::from_json(
        r#"{"address":{"kind":"map","ref":null},"method":"get","args":{"key":"title"}}"#,
    )?;
    store
        .merge()
        .materialized()
        .read(&FieldAt::new("notes", "n1", "body"), request)
        .map(|read| read.map(|result| serde_json::from_str(&result.into_json()).unwrap()))
}

fn note_insert(store: &EmbeddedStore, mutation_id: &str) {
    let row = RowKey {
        table: "notes".into(),
        document_id: "n1".into(),
    };
    store
        .doc()
        .commit(
            WriteBatch {
                fresh_ids: vec![row],
                ..note_write(store, r#"{"body":{},"title":"draft"}"#)
            },
            &terminal_options(
                MutationCall {
                    args: "{}".into(),
                    mutation_id: mutation_id.into(),
                    name: "notes:create".into(),
                },
                "null",
                true,
                None,
            ),
        )
        .unwrap();
}

fn hosted_note(store: &EmbeddedStore) {
    store
        .setup(&merge_note_schema('1', false, MergeFieldKind::Doc))
        .unwrap();
    commit(store, note_write(store, r#"{"body":{},"title":"draft"}"#));
    store
        .id()
        .write(&IdMapping {
            table: "notes".into(),
            local_id: "n1".into(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-n1".into(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .unwrap();
}

fn body_title_plan(title: &str) -> MergeAuthorPlan {
    MergeAuthorPlan::from_json(
        &serde_json::json!({"commands": [
            {"type": "mapAssign", "slot": 0, "target": {"type": "root"}, "key": "title",
             "value": {"type": "string", "value": title}},
        ], "result": {"type": "null"}})
        .to_string(),
    )
    .unwrap()
}

fn body_request() -> MergeFieldAuthorRequest {
    MergeFieldAuthorRequest {
        table: "notes".into(),
        row_id: "n1".into(),
        field: "body".into(),
        kind: MergeFieldKind::Doc,
    }
}

fn body_merge(store: &EmbeddedStore, update: Vec<u8>) {
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".into(),
                        document_id: "n1".into(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation: MergeOperation::FieldMerge { update },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
}

#[test]
fn a_fresh_local_row_reads_its_empty_field_before_any_group() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_merge_fresh_local.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store
        .setup(&merge_note_schema('1', false, MergeFieldKind::Doc))
        .unwrap();
    note_insert(&store, "create-n1");

    assert_eq!(body_title(&store).unwrap(), Some(serde_json::Value::Null));
    assert!(store
        .merge()
        .change()
        .list_tokenized(&FieldAt::new("notes", "n1", "body"), 8, None)
        .is_ok());
}

#[test]
fn a_field_whose_history_arrives_only_by_a_foreign_merge_reads_the_merged_value() {
    let author = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_merge_foreign_author.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    hosted_note(&author);
    let update = author
        .merge()
        .author()
        .execute(body_request(), body_title_plan("shipped"))
        .unwrap()
        .update;

    let reader = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_merge_foreign_reader.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    hosted_note(&reader);
    body_merge(&reader, update);

    assert_eq!(
        body_title(&reader).unwrap().expect("held")["value"]["value"],
        "shipped"
    );
}

#[test]
fn a_fresh_mapped_row_reads_its_empty_field_before_any_group() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_merge_fresh_mapped.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store
        .setup(&merge_note_schema('1', false, MergeFieldKind::Doc))
        .unwrap();
    store
        .doc()
        .commit(
            WriteBatch {
                fresh_ids: vec![RowKey {
                    table: "notes".into(),
                    document_id: "n1".into(),
                }],
                ..note_write(&store, r#"{"body":{},"title":"draft"}"#)
            },
            &inserting("m-n1"),
        )
        .unwrap();
    store
        .id()
        .write(&IdMapping {
            table: "notes".into(),
            local_id: "n1".into(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-n1".into(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .unwrap();

    assert_eq!(body_title(&store).unwrap(), Some(serde_json::Value::Null));
    assert!(store
        .merge()
        .change()
        .list_tokenized(&FieldAt::new("notes", "n1", "body"), 8, None)
        .is_ok());
}

fn tag_store(name: &str, member: Option<serde_json::Value>) -> EmbeddedStore {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path(name).to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    let mut schema = merge_note_schema('1', false, MergeFieldKind::Set);
    schema.tables[0].merge_fields[0].member = member;
    store.setup(&schema).unwrap();
    commit(&store, note_write(&store, r#"{"title":"draft"}"#));
    store
        .id()
        .write(&IdMapping {
            table: "notes".into(),
            local_id: "n1".into(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-n1".into(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .unwrap();
    store
}

fn tag_add(store: &EmbeddedStore, value: &serde_json::Value) -> Result<Vec<u8>, StorageError> {
    store
        .merge()
        .author()
        .execute(
            MergeFieldAuthorRequest {
                kind: MergeFieldKind::Set,
                ..body_request()
            },
            MergeAuthorPlan::from_json(
                &serde_json::json!({"commands": [
                    {"type": "setAdd", "slot": 0, "target": {"type": "root"}, "value": value},
                ], "result": {"type": "null"}})
                .to_string(),
            )?,
        )
        .map(|execution| execution.update)
}

fn tag_merge(store: &EmbeddedStore, update: Vec<u8>) -> Result<(), StorageError> {
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".into(),
                        document_id: "n1".into(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation: MergeOperation::FieldMerge { update },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .map(|_| ())
}

fn tags(store: &EmbeddedStore) -> serde_json::Value {
    read_doc(store, "notes", "n1").expect("row")["body"].clone()
}

fn refused<T: std::fmt::Debug>(result: &Result<T, StorageError>) {
    assert!(
        matches!(
            result,
            Err(StorageError::Inadmissible(Refusal::MemberSchemaMismatch))
        ),
        "{result:?}"
    );
}

#[test]
fn a_set_member_outside_the_declared_member_schema_is_refused_on_every_device_path() {
    let object = serde_json::json!({"type": "object", "entries": [
        {"key": "a", "value": {"type": "string", "value": "x"}},
    ]});
    let string = serde_json::json!({"type": "string", "value": "ok"});

    let typed = tag_store(
        "rs_member_typed.db",
        Some(serde_json::json!({"type": "string"})),
    );
    refused(&tag_add(&typed, &object));
    assert_eq!(tags(&typed), serde_json::json!([]));
    let accepted = tag_add(&typed, &string).unwrap();
    tag_merge(&typed, accepted).unwrap();
    assert_eq!(tags(&typed), serde_json::json!(["ok"]));

    let untyped = tag_store("rs_member_untyped.db", None);
    let foreign = tag_add(&untyped, &object).unwrap();
    let reader = tag_store(
        "rs_member_reader.db",
        Some(serde_json::json!({"type": "string"})),
    );
    refused(&tag_merge(&reader, foreign));
    assert_eq!(tags(&reader), serde_json::json!([]));
    assert!(reader
        .merge()
        .manifest()
        .read(&FieldAt::new("notes", "n1", "body"))
        .unwrap()
        .is_none_or(|manifest| manifest.frontier.is_empty()));
}

#[test]
fn a_store_written_under_another_layout_contract_is_refused_and_preserved() {
    let path = storage::testkit::Scratch::path("rs_rotated_contract.db");
    {
        let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
        store.setup(&schema()).unwrap();
        commit(
            &store,
            doc_writes(vec![issue(&store, "i1", "First", "open")]),
        );
        storage::testkit::active_contract_rotate(&store).unwrap();
    }
    let reopened = EmbeddedStore::open(path.to_str().unwrap(), "", "")
        .and_then(|store| store.setup(&schema()).map(|()| store));
    assert!(
        matches!(reopened, Err(StorageError::IncompatibleStore(ref message)) if message.contains("preserved")),
        "{:?}",
        reopened.err()
    );
    assert!(support::stored_bytes(&path) > 0);
}

#[test]
fn a_document_batch_answers_each_read_in_order_and_fails_each_alone() {
    let path = storage::testkit::Scratch::path("rs_doc_batch.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    let a = issue(&store, "a", "A", "open");
    let b = issue(&store, "b", "B", "closed");
    commit(&store, doc_writes(vec![a, b]));
    let spec = ReadSpec {
        table: "issues".into(),
        ..ReadSpec::default()
    };
    let reads = [
        DocRead::Doc {
            table: "issues".into(),
            id: "b".into(),
            fields: None,
        },
        DocRead::Page(spec.clone()),
        DocRead::Doc {
            table: "missing".into(),
            id: "a".into(),
            fields: None,
        },
        DocRead::Version {
            table: "issues".into(),
            id: "a".into(),
        },
    ];
    let answers = store.doc().read_batch(&reads).unwrap();
    assert_eq!(answers.len(), reads.len());
    assert_eq!(
        answers[0].as_ref().unwrap(),
        &DocAnswer::Doc(store.doc().read("issues", "b").unwrap())
    );
    assert_eq!(
        answers[1].as_ref().unwrap(),
        &DocAnswer::Page(store.doc().page().read(&spec).unwrap())
    );
    assert!(answers[2].is_err());
    assert_eq!(
        answers[3].as_ref().unwrap(),
        &DocAnswer::Version(store.doc().version().read("issues", "a").unwrap())
    );
    assert!(store.doc().read_batch(&[]).unwrap().is_empty());
}

/// Law: a row reads back as the value it was written, whether its fields are ones its table's
/// validator names, ones it lacks, or absent, and whatever their types.
#[test]
fn a_row_reads_back_as_written_under_its_shape() {
    let store = EmbeddedStore::open(":memory:", "", "").unwrap();
    store
        .setup(&StoreSchema {
            hash: "7".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                name: "shaped".into(),
                placement: TablePlacement::Device,
                local_fields: vec![],
                columns: vec![],
                merge_fields: vec![],
                document: Some(serde_json::json!({"type": "object", "value": {
                    "count": {"fieldType": {"type": "int64"}, "optional": false},
                    "missing": {"fieldType": {"type": "string"}, "optional": true},
                    "nested": {"fieldType": {"type": "any"}, "optional": false},
                }})),
                indexes: vec![],
            }],
        })
        .unwrap();
    let fields = std::collections::BTreeMap::from([
        ("count".to_owned(), Value::Int64(-7)),
        (
            "nested".to_owned(),
            Value::Object(std::collections::BTreeMap::from([
                ("bytes".to_owned(), Value::Bytes(vec![0, 255])),
                (
                    "list".to_owned(),
                    Value::Array(vec![Value::Null, Value::Float64(-0.0)]),
                ),
            ])),
        ),
        ("undeclared".to_owned(), Value::Boolean(true)),
    ]);
    let creation_time = store.clock().read().unwrap();
    store
        .doc()
        .commit(
            doc_writes(vec![DocWrite {
                table: "shaped".into(),
                id: "shaped|1".into(),
                data: Value::Object(fields.clone()).encode(),
                cols: vec![],
                creation_time,
            }]),
            &device_options(),
        )
        .unwrap();
    let mut expected = fields;
    expected.insert("_id".to_owned(), Value::String("shaped|1".to_owned()));
    expected.insert("_creationTime".to_owned(), Value::Float64(creation_time));
    assert_eq!(
        store
            .doc()
            .read("shaped", "shaped|1")
            .unwrap()
            .map(|row| row.document().unwrap()),
        Some(Value::Object(expected))
    );
}

/// Law: a rolled-back write keeps no name it assigned. A table's first write whose commit fails
/// and rolls back leaves its ordinal unassigned, so the next table to take one cannot share it,
/// before or after a reopen.
#[test]
fn a_rolled_back_first_write_assigns_no_ordinal() {
    let table = |name: &str| TableDef {
        name: name.into(),
        placement: TablePlacement::Replicated,
        local_fields: vec![],
        columns: vec![],
        merge_fields: vec![],
        document: None,
        indexes: vec![],
    };
    let schema = StoreSchema {
        hash: "7".repeat(64),
        setup_hash: String::new(),
        tables: vec![table("a"), table("b")],
    };
    let row = |store: &EmbeddedStore, table: &str, id: &str| DocWrite {
        table: table.into(),
        id: id.into(),
        data: storage::testkit::data("{}"),
        cols: vec![],
        creation_time: store.clock().read().unwrap(),
    };
    let path = storage::testkit::Scratch::path("rs_ordinal_rollback.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema).unwrap();
    let failed = store.doc().commit(
        WriteBatch {
            data_only_ids: vec![RowKey {
                table: "a".into(),
                document_id: "absent".into(),
            }],
            ..doc_writes(vec![row(&store, "a", "first"), row(&store, "a", "absent")])
        },
        &CommitOptions::default(),
    );
    assert!(
        failed.is_err(),
        "a data-only update of an absent row fails after the row before it"
    );
    for (table, id) in [("b", "b1"), ("a", "a1")] {
        store
            .doc()
            .commit(
                doc_writes(vec![row(&store, table, id)]),
                &CommitOptions::default(),
            )
            .unwrap();
    }
    let ids = |store: &EmbeddedStore, table: &str| {
        doc_ids(
            &store
                .doc()
                .page()
                .read(&ReadSpec {
                    table: table.into(),
                    ..Default::default()
                })
                .unwrap(),
        )
    };
    assert_eq!(ids(&store, "a"), vec!["a1"]);
    assert_eq!(ids(&store, "b"), vec!["b1"]);
    drop(store);
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store.setup(&schema).unwrap();
    assert_eq!(ids(&store, "a"), vec!["a1"]);
    assert_eq!(ids(&store, "b"), vec!["b1"]);
}
