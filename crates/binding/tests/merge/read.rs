use binding::{ContainerKind, Failure, FieldRef, Handler, MergePagination, MergeRead, ReadAnswer};
use storage::{
    CommitOptions, DocWrite, EmbeddedStore, MergeFieldDef, MergeFieldKind, RowKey, StoreSchema,
    TableDef, TablePlacement, WriteBatch,
};

fn store(name: &str) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(name);
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    store
        .setup(&StoreSchema {
            hash: "b".repeat(64),
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "notes".into(),
                placement: TablePlacement::Replicated,
                columns: vec![],
                merge_fields: vec![MergeFieldDef {
                    field: "body".into(),
                    kind: MergeFieldKind::Doc,
                    optional: false,
                    projection: None,
                    member: None,
                    shape: None,
                }],
                document: None,
                indexes: vec![],
            }],
        })
        .unwrap();
    store
}

fn body() -> FieldRef {
    FieldRef {
        table: "notes".into(),
        row_id: "n1".into(),
        field: "body".into(),
    }
}

fn read(store: &EmbeddedStore) -> Result<Vec<ReadAnswer>, Failure> {
    store.merge_field_read_batch(
        body(),
        vec![MergeRead::List {
            kind: ContainerKind::Map,
            r#ref: None,
            pagination: MergePagination {
                num_items: 64,
                cursor: None,
            },
        }],
    )
}

#[test]
fn a_held_rows_field_answers_each_read_and_an_unheld_one_is_target_not_live() {
    let store = store("binding_merge_read.db");
    assert_eq!(
        read(&store),
        Err(Failure(
            "[convex-embedded:EMBEDDED_INADMISSIBLE] merge admission refused targetNotLive"
                .to_owned()
        ))
    );

    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "notes".into(),
                    id: "n1".into(),
                    data: storage::testkit::data(r#"{"body":{}}"#),
                    cols: vec![],
                    creation_time: 1.0,
                }],
                fresh_ids: vec![RowKey {
                    table: "notes".into(),
                    document_id: "n1".into(),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
    assert_eq!(
        read(&store),
        Ok(vec![ReadAnswer::Map {
            page: Vec::new(),
            is_done: true,
            continue_cursor: String::new(),
        }])
    );
}

#[test]
fn a_manifest_read_answers_the_field_a_row_holds_and_none_before_it() {
    let store = store("binding_merge_manifest.db");
    assert_eq!(store.merge_manifest_read(body()), Ok(None));
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "notes".into(),
                    id: "n1".into(),
                    data: storage::testkit::data(r#"{"body":{"title":"a"}}"#),
                    cols: vec![],
                    creation_time: 1.0,
                }],
                fresh_ids: vec![RowKey {
                    table: "notes".into(),
                    document_id: "n1".into(),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
    let manifest = store
        .merge_manifest_read(body())
        .unwrap()
        .expect("the row's field");
    assert_eq!(
        (
            manifest.table.as_str(),
            manifest.row_id.as_str(),
            manifest.field.as_str()
        ),
        ("notes", "n1", "body")
    );
    assert!(manifest.held);
    assert!(manifest.version >= 1);
    assert_eq!(manifest.accepted_cursor, None);
}
