//! Resetting a store costs the files it deletes, and the reopen after it costs nothing the store
//! held: deleting the store allocates in proportion to the engine files there were (its segments,
//! logs and manifest), never to the rows in them or their size, and reopening the deleted path and
//! its first page costs exactly what opening a path never written does.

use hegel::{generators as gs, Hegel, TestCase};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support;
use storage::{
    AuthoritativeRow, EmbeddedStore, Order, ReadSpec, RemoteMember, RemotePageWrite, StoreSchema,
    TableDef, TablePlacement,
};

use crate::HEAP;

const PAGE_ROWS: usize = 500;

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "6".repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
        }],
    }
}

fn page(first: usize, width: usize) -> RemotePageWrite {
    let server_id = |row: usize| format!("j{row:07}hzf95ze91djp5v26b188xreb");
    let rows = first..first + PAGE_ROWS;
    RemotePageWrite {
        subscription: format!("issues:page:{first}"),
        members: rows
            .clone()
            .map(|row| RemoteMember {
                table: "issues".into(),
                server_document_id: server_id(row),
            })
            .collect(),
        projections: rows
            .map(|row| AuthoritativeRow {
                table: "issues".into(),
                local_document_id: None,
                server_document_id: server_id(row),
                plain_hash: format!("plain:{row}"),
                projection_hash: format!("projection:{row}"),
                current_root_id: None,
                current_node_id: None,
                row: Some(
                    storage::json::parse(&format!(
                        r#"{{"_id":"{}","_creationTime":{row},"title":"{}"}}"#,
                        server_id(row),
                        "t".repeat(width)
                    ))
                    .unwrap(),
                ),
                logical_clock: Some(1.0),
                received_time: 10,
            })
            .collect(),
        merge: Vec::new(),
        blobs: Vec::new(),
        received_time: 10,
        result: None,
    }
}

/// What a reopen and its first page cost: the bytes and blocks it allocated, and the engine work.
#[derive(Debug)]
struct Opened {
    blocks: u64,
    bytes: u64,
    work: u64,
    rows: usize,
}

fn opened(path: &str) -> Opened {
    let (usage, store) = HEAP.measure(|| {
        let store = EmbeddedStore::open(path, "", "").expect("open");
        store.setup(&schema()).expect("setup");
        store
    });
    let first = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "issues".to_owned(),
            order: Order::Asc,
            page_size: Some(20),
            ..ReadSpec::default()
        })
        .expect("first page");
    Opened {
        blocks: usage.blocks,
        bytes: usage.allocated,
        work: store.work(),
        rows: first.rows().count(),
    }
}

struct Reset {
    /// The engine files the store held when it was deleted.
    files: u64,
    /// The blocks its deletion allocated.
    blocks: u64,
    reopened: Opened,
}

fn reset(rows: usize, width: usize, checkpointed: bool) -> Reset {
    let scratch = storage::testkit::Scratch::new();
    let path = scratch
        .join("reset.db")
        .to_str()
        .expect("utf-8 path")
        .to_owned();
    {
        let store = EmbeddedStore::open(&path, "", "").expect("open");
        store.setup(&schema()).expect("setup");
        for first in (0..rows).step_by(PAGE_ROWS) {
            store
                .remote()
                .page()
                .write(page(first, width))
                .expect("seed");
        }
        if checkpointed {
            store.maintenance().drain().expect("drain");
        }
    }
    // The owner lease is the path's lock, held across the delete, not the store's content.
    let held = || -> Vec<String> {
        std::fs::read_dir(scratch.dir())
            .expect("scratch")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| std::path::Path::new(name).extension() != Some("owner".as_ref()))
            .collect()
    };
    let files = held().len() as u64;
    let (usage, ()) = HEAP.measure(|| EmbeddedStore::delete(&path).expect("delete"));
    assert_eq!(
        held(),
        Vec::<String>::new(),
        "a deleted store leaves no file"
    );
    let reopened = opened(&path);
    Reset {
        files,
        blocks: usage.blocks,
        reopened,
    }
}

fn deleted(shape: &Shape, checkpointed: bool) -> Work {
    let fresh = || {
        let scratch = storage::testkit::Scratch::new();
        opened(scratch.join("fresh.db").to_str().expect("utf-8 path"))
    };
    // A lazily built process cache lands in whichever open comes first, so a fresh open warms it
    // before the two compared; a few blocks may still move.
    fresh();
    let deleted = reset(
        shape.count("pages") * PAGE_ROWS,
        shape.count("width"),
        checkpointed,
    );
    let fresh = fresh();
    let reopened = &deleted.reopened;
    assert!(
        reopened.rows == 0
            && reopened.work == fresh.work
            && reopened.blocks.abs_diff(fresh.blocks) <= 4
            && reopened.bytes.abs_diff(fresh.bytes) <= 1024,
        "a reset store reopens as a new one: {reopened:?}, new {fresh:?}"
    );
    assert!(
        deleted.blocks <= 8 * deleted.files + 32,
        "deleting {} files allocated {} blocks",
        deleted.files,
        deleted.blocks
    );
    Work::new().with("delete", deleted.blocks)
}

#[test]
fn a_reset_costs_the_files_it_deletes_and_reopens_as_a_new_store_as_it_scales() {
    let scaling = Scaling::new(&[
        Dimension::flat("pages", 1, 2),
        Dimension::flat("width", 1, 256),
    ])
    .slack("delete", 32);
    Hegel::new(|tc: TestCase| {
        let checkpointed = tc.draw(gs::booleans());
        scaling.check(&tc, &mut |shape| deleted(shape, checkpointed));
    })
    .settings(support::settings(4))
    .run();
}
