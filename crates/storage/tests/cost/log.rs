//! Reopening a store over an unfolded log replays it in work and allocation linear in the log,
//! never its square: in the pulled rows it holds and in each row's size.

use hegel::{generators as gs, Hegel, TestCase};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support;
use storage::{
    AuthoritativeRow, ColumnDef, EmbeddedStore, IndexDef, RemoteMember, RemotePageWrite,
    StoreSchema, TableDef, TablePlacement,
};

use crate::HEAP;

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "9".repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".to_owned(),
            placement: TablePlacement::Replicated,
            columns: vec![ColumnDef {
                name: "status".to_owned(),
                field: None,
            }],
            merge_fields: Vec::new(),
            document: None,
            indexes: vec![IndexDef {
                name: "by_status".to_owned(),
                fields: vec!["status".to_owned()],
                columns: None,
            }],
        }],
    }
}

/// The drawn layout of the pulled pages: rows per page, and each row's title length in units.
#[derive(Debug, Clone)]
struct Pages {
    page: usize,
    titles: Vec<usize>,
    unit: usize,
}

fn page(pages: &Pages, first: usize, count: usize) -> RemotePageWrite {
    let rows = first..first + count;
    let server_id = |row: usize| format!("j{row:07}hzf95ze91djp5v26b188xreb");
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
            .map(|row| {
                let id = server_id(row);
                let title = "t".repeat(pages.unit * pages.titles[row % pages.titles.len()]);
                AuthoritativeRow {
                    table: "issues".into(),
                    local_document_id: None,
                    server_document_id: id.clone(),
                    plain_hash: format!("plain:{id}"),
                    projection_hash: format!("projection:{id}"),
                    current_root_id: None,
                    current_node_id: None,
                    row: Some(format!(
                        r#"{{"_id":"{id}","_creationTime":{row},"status":"open","title":"{title}"}}"#
                    )),
                    logical_clock: Some(1.0),
                    received_time: 10,
                }
            })
            .collect(),
        merge: Vec::new(),
        blobs: Vec::new(),
        received_time: 10,
        result: None,
    }
}

fn open(path: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(path, "", "").expect("open");
    store.setup(&schema()).expect("setup");
    store
}

/// A store at `path` holding `rows` pulled rows in its log, unfolded.
fn seeded(path: &str, pages: &Pages, rows: usize) -> EmbeddedStore {
    let store = open(path);
    for first in (0..rows).step_by(pages.page) {
        store
            .remote()
            .page()
            .write(&page(pages, first, pages.page.min(rows - first)))
            .expect("seed");
    }
    store
}

fn path(name: &str) -> String {
    storage::testkit::Scratch::path(name)
        .to_str()
        .expect("utf-8 path")
        .to_owned()
}

/// What a reopen over the unfolded log of the shape's rows spends.
fn replayed(shape: &Shape, layout: &(usize, Vec<usize>)) -> Work {
    let pages = Pages {
        page: layout.0,
        titles: layout.1.clone(),
        unit: shape.count("title"),
    };
    let path = path("log_replay.db");
    drop(seeded(&path, &pages, shape.count("rows")));
    let (usage, store) = HEAP.measure(|| open(&path));
    Work::new()
        .with("work", store.work())
        .with("bytes", usage.allocated)
        .with("blocks", usage.blocks)
}

#[test]
fn a_reopen_replays_its_unfolded_log_linearly_as_it_scales() {
    let scaling = Scaling::new(&[
        Dimension::linear("rows", 100, 1_000),
        Dimension::linear("title", 1, 8),
    ])
    .slack("work", 64)
    .slack("bytes", 65_536)
    .slack("blocks", 256);
    Hegel::new(|tc: TestCase| {
        let page = tc.draw(gs::integers::<usize>().min_value(50).max_value(500));
        let titles = tc.draw(
            gs::vecs(gs::integers::<usize>().min_value(1).max_value(25))
                .min_size(1)
                .max_size(8),
        );
        scaling.check(&tc, &mut |shape| replayed(shape, &(page, titles.clone())));
    })
    .settings(support::settings(3))
    .run();
}
