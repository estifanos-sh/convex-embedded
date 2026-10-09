//! A migration advances in bounded steps, and each step costs its slice, not the store: copying,
//! applying the queue policy, materializing and deleting the old generation (its payload sweep
//! among them) spend the same most work in one step however many rows and orphaned payloads the
//! store holds.

use crate::support;
use storage::{
    ColumnDef, DocWrite, EmbeddedStore, FileMetadata, FileStore, StoreSchema, TableDef,
    TablePlacement,
};
use support::{device_options, doc_writes};
use testkit::{Dimension, Scaling, Shape, Work};

fn schema(indexed: bool) -> StoreSchema {
    StoreSchema {
        hash: if indexed { "e" } else { "d" }.repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "documents".to_owned(),
            placement: TablePlacement::Device,
            columns: if indexed {
                vec![ColumnDef {
                    name: "value".to_owned(),
                    field: None,
                }]
            } else {
                Vec::new()
            },
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
        }],
    }
}

/// The most work one step of each phase spent: copy, policy, materialize, delete.
#[derive(Debug, Default, Clone, Copy)]
struct Steps {
    copy: u64,
    policy: u64,
    materialize: u64,
    delete: u64,
}

fn step(store: &EmbeddedStore, most: &mut u64, run: &mut dyn FnMut() -> bool) {
    loop {
        let before = store.work();
        let done = run();
        *most = (*most).max(store.work() - before);
        if done {
            return;
        }
    }
}

/// A store of `size` device rows and `files` files written and deleted, leaving their payloads
/// orphaned.
fn seeded(size: usize, files: usize) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path("migration_steps.db");
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&schema(false)).expect("setup");
    for start in (0..size).step_by(1_000) {
        let writes = (start..size.min(start + 1_000))
            .map(|index| DocWrite {
                table: "documents".to_owned(),
                id: format!("documents|{index:032x}"),
                data: storage::testkit::data(&format!(r#"{{"value":{index}}}"#)),
                cols: Vec::new(),
                creation_time: f64::from(u32::try_from(index).expect("index")) + 1.0,
            })
            .collect();
        store
            .doc()
            .commit(doc_writes(writes), &device_options())
            .expect("rows");
    }
    for index in 0..files {
        let storage_id = format!("file-{index:08}");
        let time = i64::try_from(index).expect("time") + 1;
        store
            .file()
            .write(FileStore {
                bytes: format!("bytes of file {index}").into_bytes(),
                metadata: FileMetadata {
                    storage_id: storage_id.clone(),
                    sha256: "0".repeat(64),
                    size: 16,
                    content_type: None,
                    source: None,
                    created_time: time,
                    updated_time: time,
                },
            })
            .expect("file");
        support::file_uploaded(&store, &storage_id, &format!("kg{index:08}"));
        store.file().delete(&storage_id).expect("delete file");
    }
    store
}

/// A seeded store migrated to an indexed schema and its old generation deleted.
fn migrate(shape: &Shape) -> Work {
    let files = shape.count("files");
    let store = seeded(shape.count("rows"), files);
    let target = schema(true);
    let mut steps = Steps::default();
    let candidate = store.migration().prepare(&target).expect("prepare");
    assert!(candidate.required);
    let generation = candidate.candidate_generation;
    step(&store, &mut steps.copy, &mut || {
        store
            .migration()
            .copy()
            .step(generation)
            .expect("copy")
            .done
    });
    let policy = storage::QueuePolicy {
        collect_complete: true,
        cursor: None,
        thresholds: vec![("unauthenticated".to_owned(), 1)],
    };
    let complete = storage::QueuePolicy {
        collect_complete: true,
        cursor: None,
        thresholds: Vec::new(),
    };
    let mut first = true;
    step(&store, &mut steps.policy, &mut || {
        let written = if first { &policy } else { &complete };
        first = false;
        store
            .migration()
            .policy()
            .write(generation, written)
            .expect("policy")
    });
    store
        .migration()
        .finalize(&target, generation)
        .expect("finalize");
    store.migration().bind(&target, generation).expect("bind");
    step(&store, &mut steps.materialize, &mut || {
        store
            .migration()
            .materialize()
            .step(generation)
            .expect("materialize")
            .done
    });
    store.migration().unbind().expect("unbind");
    store
        .migration()
        .cutover(&target, generation)
        .expect("cutover");
    let old = *store
        .migration()
        .prepare(&target)
        .expect("prepare again")
        .deleted_generations
        .first()
        .expect("the old generation to delete");
    let payloads = |store: &EmbeddedStore| {
        store
            .entries()
            .expect("entries")
            .iter()
            .filter(|(label, _, _)| label == "OriginPayload")
            .count()
    };
    assert_eq!(payloads(&store), files);
    step(&store, &mut steps.delete, &mut || {
        store.migration().delete().step(old).expect("delete").done
    });
    assert_eq!(
        payloads(&store),
        0,
        "the orphaned payloads outlived the sweep"
    );
    Work::new()
        .with("copy", steps.copy)
        .with("policy", steps.policy)
        .with("materialize", steps.materialize)
        .with("delete", steps.delete)
}

#[test]
fn each_migration_step_costs_its_slice_not_the_store_as_it_scales() {
    Scaling::new(&[
        Dimension::flat("rows", 600, 700),
        Dimension::flat("files", 600, 700),
    ])
    .slack("copy", 16)
    .slack("policy", 16)
    .slack("materialize", 16)
    .slack("delete", 16)
    .run(support::settings(2), migrate);
}
