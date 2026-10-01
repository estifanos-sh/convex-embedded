use crate::support;
use storage::{
    ColumnDef, DocWrite, EmbeddedStore, IdMapping, IdMappingContent, RemoteMember, RemotePageWrite,
    StoreSchema, TableDef, TablePlacement, WriteBatch,
};
use support::device_options;
use support::remote_options;
use support::{doc_writes, issue};

fn schema() -> StoreSchema {
    let issues = support::schema().tables.remove(0);
    StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![
            issues,
            TableDef {
                search_indexes: Vec::new(),
                name: "preferences".into(),
                placement: TablePlacement::Device,
                columns: vec![],
                merge_fields: vec![],
                document: None,
                indexes: vec![],
            },
        ],
    }
}

#[test]
fn device_table_crud_requires_device_source_and_creates_no_dirty_head() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("device_table.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let row = DocWrite {
        table: "preferences".into(),
        id: "p1".into(),
        data: storage::testkit::data(&serde_json::json!({ "compact": true }).to_string()),
        cols: vec![],
        creation_time: store.clock().read().unwrap(),
    };
    assert!(store
        .doc()
        .commit(doc_writes(vec![row.clone()]), &remote_options())
        .is_err());
    store
        .doc()
        .commit(doc_writes(vec![row]), &device_options())
        .unwrap();
    assert!(store.doc().read("preferences", "p1").unwrap().is_some());
    assert_eq!(store.probe().dirty_heads().unwrap(), []);
}

#[test]
fn placement_is_enforced_at_the_transaction_boundary() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("device_placement.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();

    let replicated_row = issue(&store, "i1", "first", "open");
    assert!(store
        .doc()
        .commit(doc_writes(vec![replicated_row]), &device_options())
        .is_err());
    assert!(store
        .remote()
        .page()
        .write(&RemotePageWrite {
            subscription: "preferences:list".into(),
            members: vec![RemoteMember {
                table: "preferences".into(),
                server_document_id: "server-preference".into(),
            }],
            projections: vec![],
            merge: vec![],
            blobs: vec![],
            received_time: 1,
            result: None,
        })
        .is_err());
}

#[test]
fn setup_rejects_table_placement_changes_in_place() {
    let path = storage::testkit::Scratch::path("device_table_flip.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let current = schema();
    store.setup(&current).unwrap();

    let mut flipped = current;
    flipped.tables[1].placement = TablePlacement::Replicated;
    flipped.hash = "1".repeat(64);
    assert!(store.setup(&flipped).is_err());

    let path = storage::testkit::Scratch::path("device_table_flip_reverse.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let mut replicated = schema();
    replicated.tables[1].placement = TablePlacement::Replicated;
    store.setup(&replicated).unwrap();
    replicated.tables[1].placement = TablePlacement::Device;
    replicated.hash = "1".repeat(64);
    replicated.tables[1].columns = vec![ColumnDef {
        name: "new_column".into(),
        field: None,
    }];
    assert!(store.setup(&replicated).is_err());
}

#[test]
fn device_tables_reject_id_mapping_replication_metadata() {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path("device_id_mapping.db")
            .to_str()
            .unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    let mapping = IdMapping {
        table: "preferences".into(),
        local_id: "preferences|local".into(),
        mapping: IdMappingContent::Local,
        created_time: 1,
        updated_time: 1,
    };

    assert!(store.id().write(&mapping).is_err());
    assert!(store.id().read("preferences", "preferences|local").is_err());
    assert!(store
        .id()
        .local()
        .read("preferences", "preferences|server")
        .is_err());
    assert!(store.id().list("preferences").is_err());
    assert!(store
        .id()
        .delete("preferences", "preferences|local")
        .is_err());
    assert!(store
        .doc()
        .commit(
            WriteBatch {
                id_mappings: vec![mapping],
                ..WriteBatch::default()
            },
            &remote_options(),
        )
        .is_err());

    let storage_mapping = IdMapping {
        table: "_storage".into(),
        local_id: "_storage|local".into(),
        mapping: IdMappingContent::Local,
        created_time: 1,
        updated_time: 1,
    };
    store.id().write(&storage_mapping).unwrap();
    assert!(store
        .id()
        .read("_storage", "_storage|local")
        .unwrap()
        .is_some());

    let schedule_mapping = IdMapping {
        table: "_scheduled_functions".into(),
        local_id: "job:local".into(),
        mapping: IdMappingContent::Local,
        created_time: 1,
        updated_time: 1,
    };
    store.id().write(&schedule_mapping).unwrap();
    assert!(store
        .id()
        .read("_scheduled_functions", "job:local")
        .unwrap()
        .is_some());
}
