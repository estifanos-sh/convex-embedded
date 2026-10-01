//! fields — a device field keeps the Convex value it was written, through the store's value codec
//! and a reopen, a pending commit timestamp included: the value codec's own laws
//! (`crates/value/tests/codec/laws.rs`) refuse truncated and garbled bytes.
//!
//! Run with `--features testkit`.

use crate::support;
use hegel::{Hegel, TestCase};
use storage::{EmbeddedStore, LocalFieldDef, StoreSchema, TableDef, TablePlacement, Value};

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "f".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "notes".to_owned(),
            placement: TablePlacement::Replicated,
            columns: vec![],
            merge_fields: vec![],
            local_fields: vec![LocalFieldDef {
                field: "draft".to_owned(),
                validator: None,
            }],
            document: None,
            indexes: vec![],
        }],
    }
}

/// Law: a device field reads back as the value written, across a reopen.
#[test]
fn a_device_field_reads_back_the_value_it_was_written() {
    Hegel::new(|tc: TestCase| {
        let value = Value::draw(&tc, 2);
        let path = storage::testkit::Scratch::path("fields.db");
        let path = path.to_str().expect("utf-8 path");
        let store = EmbeddedStore::open(path, "", "").expect("open");
        store.setup(&schema()).expect("setup");
        store
            .doc()
            .commit(
                storage::WriteBatch {
                    local_field_writes: vec![storage::LocalFieldWrite {
                        table: "notes".to_owned(),
                        id: "notes|1".to_owned(),
                        field: "draft".to_owned(),
                        value: storage::json::encode(&value),
                    }],
                    ..storage::WriteBatch::default()
                },
                &support::device_options(),
            )
            .expect("commit");
        store.close().expect("close");
        drop(store);
        let store = EmbeddedStore::open(path, "", "").expect("reopen");
        store.setup(&schema()).expect("setup");
        let fields = store
            .doc()
            .local_fields()
            .read("notes", "notes|1")
            .expect("read");
        let read = storage::json::decode_pending(fields["draft"].clone()).expect("Convex JSON");
        assert_eq!(read.encode(), value.encode());
    })
    .run();
}
