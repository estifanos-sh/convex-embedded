use binding::{
    FileMetadata, FileStore, LocalFieldWrite, Order, ReadSpec, RowRef, Source, StoreCall, Value,
};

use crate::support::{batch, issue, issues, options, schema, Store};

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
fn a_store_round_trips_a_row_and_its_device_field_then_closes() {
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
    let row = RowRef {
        table: "issues".to_owned(),
        id: "issues|local".to_owned(),
    };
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

    store
        .call(
            &StoreCall::Commit {
                batch: binding::WriteBatch {
                    local_field_writes: vec![LocalFieldWrite {
                        table: row.table.clone(),
                        id: row.id.clone(),
                        field: "draft".to_owned(),
                        value: Value::Boolean(true),
                        pending_commit_ts: false,
                    }],
                    ..batch()
                },
                options: options(Source::Device),
            },
            &mut |input| binding::CommitResult::decode(input),
        )
        .expect("device commit");
    let local = store
        .call(
            &StoreCall::DocLocalFieldsRead {
                table: row.table.clone(),
                id: row.id,
            },
            &mut Value::read,
        )
        .expect("doc.localFieldsRead");
    let Value::Object(local) = local else {
        panic!("device fields read as an object, not {local:?}");
    };
    assert_eq!(local.get("draft"), Some(&Value::Boolean(true)));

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
