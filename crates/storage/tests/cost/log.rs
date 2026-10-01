//! Reopening a store over an unfolded log replays it in work and allocation linear in the log,
//! never its square, from 1x to 10x drawn pulled rows.

use hegel::{generators as gs, Hegel, TestCase};
use storage::{
    AuthoritativeRow, ColumnDef, EmbeddedStore, IndexDef, RemoteMember, RemotePageWrite,
    StoreSchema, TableDef, TablePlacement,
};

use crate::HEAP;

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "9".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".to_owned(),
            placement: TablePlacement::Replicated,
            columns: vec![ColumnDef {
                name: "status".to_owned(),
                field: None,
            }],
            merge_fields: Vec::new(),
            local_fields: Vec::new(),
            document: None,
            indexes: vec![IndexDef {
                name: "by_status".to_owned(),
                fields: vec!["status".to_owned()],
                columns: None,
            }],
        }],
    }
}

/// The drawn shape of each pulled page: its rows, and each row's title length.
#[derive(Debug, Clone)]
struct Shape {
    page: usize,
    titles: Vec<usize>,
}

fn page(shape: &Shape, first: usize, count: usize) -> RemotePageWrite {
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
                let title = "t".repeat(shape.titles[row % shape.titles.len()]);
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
fn seeded(path: &str, shape: &Shape, rows: usize) -> EmbeddedStore {
    let store = open(path);
    for first in (0..rows).step_by(shape.page) {
        store
            .remote()
            .page()
            .write(&page(shape, first, shape.page.min(rows - first)))
            .expect("seed");
    }
    store
}

#[derive(Debug, Clone, Copy)]
struct Spent {
    work: u64,
    bytes: u64,
    blocks: u64,
}

impl Spent {
    /// Ten times the rows spend at most a twelfth more than ten times as much.
    fn linear(self, small: Self) -> bool {
        let bound = |one: u64, slack: u64| 10 * one + one * 2 + slack;
        self.work <= bound(small.work, 64)
            && self.bytes <= bound(small.bytes, 65_536)
            && self.blocks <= bound(small.blocks, 256)
    }
}

fn path(name: &str) -> String {
    storage::testkit::Scratch::path(name)
        .to_str()
        .expect("utf-8 path")
        .to_owned()
}

/// What a reopen over the unfolded log of `rows` rows spends, beside what the engine alone does.
fn replayed(case: usize, shape: &Shape, rows: usize) -> Spent {
    let path = path(&format!("log_replay_{case}_{rows}.db"));
    drop(seeded(&path, shape, rows));
    let (usage, store) = HEAP.measure(|| open(&path));
    Spent {
        work: store.work(),
        bytes: usage.allocated,
        blocks: usage.blocks,
    }
}

fn shape(tc: &TestCase) -> Shape {
    Shape {
        page: tc.draw(gs::integers::<usize>().min_value(50).max_value(500)),
        titles: tc.draw(
            gs::vecs(gs::integers::<usize>().min_value(1).max_value(200))
                .min_size(1)
                .max_size(8),
        ),
    }
}

#[test]
fn a_reopen_replays_its_unfolded_log_linearly_at_1x_and_10x_rows() {
    let mut case = 0;
    Hegel::new(|tc: TestCase| {
        let shape = shape(&tc);
        case += 1;
        let small = replayed(case, &shape, 1_000);
        let large = replayed(case, &shape, 10_000);
        eprintln!("LOG replay {shape:?} 1k={small:?} 10k={large:?}");
        assert!(
            large.linear(small),
            "a reopen's replay grew faster than its log: 1k={small:?} 10k={large:?}"
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(3)
            .derandomize(true)
            .database(None),
    )
    .run();
}
