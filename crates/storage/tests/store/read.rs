//! read — what the order, bounds and paging laws of `key.rs` do not draw: Convex field paths
//! planned through aliased columns, paging a compound index over missing values, the refusals of
//! an unknown index, an oversized page and a cursor presented to another scan, and the page read's allocation gate. Run with
//! `--features testkit`.

use crate::support;
use storage::*;
use support::*;

use crate::HEAP;

/// Bytes allocated on the current thread while running `f`.
fn measure<R>(f: impl FnOnce() -> R) -> (usize, R) {
    let (usage, result) = HEAP.measure(f);
    (usize::try_from(usage.allocated).expect("bytes"), result)
}

#[test]
fn plans_convex_fields_through_storage_columns() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_aliases.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&alias_schema()).unwrap();
    let first = user(&store, "users|a", "a@example.com");
    let first_creation_time = first.creation_time;
    commit(
        &store,
        doc_writes(vec![first, user(&store, "users|b", "b@example.com")]),
    );

    let by_email = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "users".into(),
            index: Some("by_email".into()),
            bounds: Some(vec![Bound::Eq {
                value: ColValue::Text("b@example.com".into()),
            }]),
            order: Order::Asc,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(doc_ids(&by_email), vec!["users|b"]);

    let by_creation_time = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "users".into(),
            index: Some("by_creation_time".into()),
            bounds: Some(vec![Bound::Range {
                lower: Some(ColValue::Real(first_creation_time)),
                lower_inclusive: true,
                upper: None,
                upper_inclusive: false,
            }]),
            order: Order::Asc,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(doc_ids(&by_creation_time), vec!["users|a", "users|b"]);

    let by_id = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "users".into(),
            index: Some("by_id".into()),
            bounds: Some(vec![Bound::Eq {
                value: ColValue::Text("users|a".into()),
            }]),
            order: Order::Asc,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(doc_ids(&by_id), vec!["users|a"]);
}

#[test]
fn reads_refuse_an_unknown_index_and_an_oversized_page() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_total.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let unknown = store.doc().page().read(&ReadSpec {
        table: "issues".into(),
        index: Some("nope".into()),
        order: Order::Asc,
        ..Default::default()
    });
    assert!(matches!(unknown, Err(StorageError::Unsatisfiable(_))));
    let err = store.doc().page().read(&ReadSpec {
        table: "issues".into(),
        order: Order::Asc,
        page_size: Some(40_000),
        ..Default::default()
    });
    assert!(matches!(err, Err(StorageError::Unsatisfiable(_))));
}

#[test]
fn paged_scans_handle_null_key_columns() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_paging_nulls.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&alias_schema()).unwrap();
    let mut rows = Vec::new();
    for i in 0..4 {
        rows.push(user_without_email(&store, &format!("users|n{i}")));
    }
    for i in 0..4 {
        rows.push(user(&store, &format!("users|e{i}"), &format!("u{i}@x.com")));
    }
    commit(&store, doc_writes(rows));

    for order in [Order::Asc, Order::Desc] {
        let spec = ReadSpec {
            table: "users".into(),
            index: Some("by_email".into()),
            order,
            ..Default::default()
        };
        let full = doc_ids(&store.doc().page().read(&spec).unwrap());
        assert_eq!(full.len(), 8);
        for page_size in [1, 3, 5] {
            assert_eq!(paged_ids(&store, &spec, page_size), full, "{order:?}");
        }
    }
}

#[test]
fn cursors_reject_a_different_scan_shape_and_resume_after_key_works() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_cursor_shape.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    commit(
        &store,
        doc_writes(vec![
            issue(&store, "a", "A", "open"),
            issue(&store, "b", "B", "open"),
            issue(&store, "c", "C", "open"),
        ]),
    );

    let spec = ReadSpec {
        table: "issues".into(),
        order: Order::Asc,
        page_size: Some(2),
        ..Default::default()
    };
    let first = store.doc().page().read(&spec).unwrap();
    let cursor = first.cursor.clone().expect("has next page");

    let mismatched = store.doc().page().read(&ReadSpec {
        order: Order::Desc,
        cursor: Some(cursor.clone()),
        ..spec.clone()
    });
    assert!(matches!(mismatched, Err(StorageError::InvalidCursor(_))));

    let docs = parse_docs(&first);
    let last = docs.last().unwrap();
    let resumed = store
        .doc()
        .page()
        .read(&ReadSpec {
            cursor: None,
            resume_after_key: Some(vec![
                ColValue::Real(last["_creationTime"].as_f64().unwrap()),
                ColValue::Text(last["_id"].as_str().unwrap().to_owned()),
            ]),
            ..spec.clone()
        })
        .unwrap();
    assert_eq!(doc_ids(&resumed), vec!["c"]);
    assert!(resumed.cursor.is_none());

    let both = store.doc().page().read(&ReadSpec {
        cursor: Some(cursor),
        resume_after_key: Some(vec![ColValue::Null, ColValue::Null]),
        ..spec
    });
    assert!(matches!(both, Err(StorageError::InvalidCursor(_))));
}

#[test]
fn cursor_rejects_a_different_bound_value() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("rs_cursor_value.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let rows: Vec<DocWrite> = (0..6)
        .map(|i| {
            issue(
                &store,
                &format!("i{i}"),
                "t",
                if i < 3 { "open" } else { "closed" },
            )
        })
        .collect();
    commit(&store, doc_writes(rows));

    let open = ReadSpec {
        table: "issues".into(),
        index: Some("by_status".into()),
        bounds: Some(vec![Bound::Eq {
            value: ColValue::Text("open".into()),
        }]),
        order: Order::Asc,
        page_size: Some(2),
        ..Default::default()
    };
    let page = store.doc().page().read(&open).unwrap();
    let cursor = page.cursor.expect("has next page");

    let closed = store.doc().page().read(&ReadSpec {
        bounds: Some(vec![Bound::Eq {
            value: ColValue::Text("closed".into()),
        }]),
        cursor: Some(cursor.clone()),
        ..open.clone()
    });
    assert!(matches!(closed, Err(StorageError::InvalidCursor(_))));

    let resumed = store
        .doc()
        .page()
        .read(&ReadSpec {
            cursor: Some(cursor),
            ..open
        })
        .unwrap();
    assert_eq!(doc_ids(&resumed), vec!["i2"]);
}

fn seeded_vals(rows: usize) -> EmbeddedStore {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path(&format!("rs_alloc_{rows}.db"))
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&vals_schema()).unwrap();
    let doc_writes: Vec<DocWrite> = (0..rows)
        .map(|i| DocWrite {
            table: "vals".into(),
            id: format!("r{i:06}"),
            data: storage::testkit::data(r#"{"v":0}"#),
            cols: vec![("v".into(), ColValue::Integer(i64::try_from(i).unwrap()))],
            creation_time: store.clock().read().unwrap(),
        })
        .collect();
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: Vec::new(),
                merge_restores: vec![],
                local_field_writes: vec![],
                local_field_deletes: vec![],
                doc_writes,
                deletes: vec![],
                fresh_ids: vec![],
                data_only_ids: vec![],
                commit_ts_doc_writes: vec![],
                commit_ts_local_field_writes: vec![],
                id_mappings: vec![],
                schedules: vec![],
            },
            &remote_options(),
        )
        .unwrap();
    store
}

fn page_spec(page_size: usize) -> ReadSpec {
    ReadSpec {
        table: "vals".into(),
        index: Some("by_v".into()),
        bounds: None,
        order: Order::Asc,
        page_size: Some(page_size),
        cursor: None,
        resume_after_key: None,
        merge: None,
    }
}

#[test]
fn page_read_allocates_for_the_page_not_the_table() {
    let small = seeded_vals(64);
    let large = seeded_vals(4000);
    let spec = page_spec(64);

    small.doc().page().read(&spec).unwrap();
    large.doc().page().read(&spec).unwrap();

    let (small_bytes, _) = measure(|| small.doc().page().read(&spec).unwrap());
    let (large_bytes, _) = measure(|| large.doc().page().read(&spec).unwrap());

    assert!(
        large_bytes <= small_bytes.saturating_mul(3) + 4096,
        "page read allocation scales with table size: {large_bytes} B from 4000 rows vs \
         {small_bytes} B from 64 rows"
    );
}
