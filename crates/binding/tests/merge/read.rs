use binding::{Failure, FieldRef, Handler, ReadAnswer};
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
            setup_hash: String::new(),
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "notes".into(),
                placement: TablePlacement::Replicated,
                local_fields: vec![],
                columns: vec![],
                merge_fields: vec![MergeFieldDef {
                    paged: false,
                    field: "body".into(),
                    kind: MergeFieldKind::Doc,
                    optional: false,
                    projection: None,
                    member: None,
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
        vec![
            r#"{"address":{"kind":"map","ref":null},"method":"get","args":{"key":"title"}}"#
                .to_owned(),
        ],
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
        Ok(vec![ReadAnswer::Value {
            value: "null".to_owned()
        }])
    );
}
