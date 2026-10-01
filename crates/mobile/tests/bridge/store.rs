use binding::{FileMetadata, FileStore, Order, ReadSpec, StoreCall, Value};

use crate::support::{issue, issues, schema, Store};

#[test]
fn a_store_round_trips_a_blob_then_closes() {
    let store = Store::open(&storage::testkit::Scratch::path("mobile-blob.db"));
    store
        .done(&StoreCall::Setup {
            schema: schema('0', vec![issues()]),
        })
        .expect("setup");
    store
        .done(&StoreCall::FileWrite {
            input: FileStore {
                bytes: vec![1, 2, 3],
                metadata: FileMetadata {
                    storage_id: "_storage|key".to_owned(),
                    sha256: "0".repeat(64),
                    size: 3,
                    content_type: None,
                    source: None,
                    created_time: 1,
                    updated_time: 1,
                },
            },
        })
        .expect("file.write");
    let blob = store
        .call(
            &StoreCall::BlobRead {
                key: "_storage|key".to_owned(),
            },
            &mut |input| input.option(&mut |input| input.bytes()),
        )
        .expect("blob.read");
    assert_eq!(blob, Some(vec![1, 2, 3]));

    store.close();
}

#[test]
fn a_store_round_trips_a_row_then_closes() {
    let store = Store::open(&storage::testkit::Scratch::path("mobile-round-trip.db"));
    store
        .done(&StoreCall::Setup {
            schema: schema('0', vec![issues()]),
        })
        .expect("setup");

    store
        .call(&issue("issues|local", "open", 1.0), &mut |input| {
            binding::CommitResult::decode(input)
        })
        .expect("commit");
    let read = store
        .call(
            &StoreCall::DocRead {
                table: "issues".to_owned(),
                id: "issues|local".to_owned(),
                merge: None,
            },
            &mut |input| input.option(&mut binding::Row::decode),
        )
        .expect("doc.read")
        .map(|row| {
            storage::Row {
                shape: row.shape,
                row: row.row,
            }
            .document()
            .expect("a stored row")
        });
    let Some(Value::Object(fields)) = read else {
        panic!("the committed row reads back as an object, not {read:?}");
    };
    assert_eq!(
        fields.get("status"),
        Some(&Value::String("open".to_owned()))
    );

    let page = store
        .call(
            &StoreCall::DocPageRead {
                spec: ReadSpec {
                    table: "issues".to_owned(),
                    index: None,
                    bounds: None,
                    order: Order::Asc,
                    page_size: Some(10),
                    cursor: None,
                    resume_after_key: None,
                    merge: None,
                },
            },
            &mut |input| binding::Page::decode(input),
        )
        .expect("doc.pageRead");
    let mut rows = binding::Reader::new(&page.rows);
    assert_eq!(rows.text().expect("row id"), "issues|local");
    rows.f64().expect("creation time");
    rows.slice().expect("row");
    rows.finish().expect("one row");
    store.close();
}

/// A store the bridge deletes reopens empty and takes writes again; an open one refuses.
#[test]
fn a_store_deleted_through_the_bridge_reopens_empty() {
    let path = storage::testkit::Scratch::path("mobile-delete.db");
    let store = Store::open(&path);
    store
        .done(&StoreCall::Setup {
            schema: schema('0', vec![issues()]),
        })
        .expect("setup");
    store
        .call(&issue("issues|gone", "open", 1.0), &mut |input| {
            binding::CommitResult::decode(input)
        })
        .expect("commit");
    assert!(
        Store::delete(&path).is_err(),
        "an open store refuses deletion"
    );
    store.close();

    Store::delete(&path).expect("delete");
    let store = Store::open(&path);
    store
        .done(&StoreCall::Setup {
            schema: schema('0', vec![issues()]),
        })
        .expect("setup");
    let gone = store
        .call(
            &StoreCall::DocRead {
                table: "issues".to_owned(),
                id: "issues|gone".to_owned(),
                merge: None,
            },
            &mut |input| input.option(&mut binding::Row::decode),
        )
        .expect("doc.read");
    assert!(gone.is_none(), "the deleted store reopens without its rows");
    store
        .call(&issue("issues|fresh", "open", 2.0), &mut |input| {
            binding::CommitResult::decode(input)
        })
        .expect("a write after the delete");
    store.close();
}
