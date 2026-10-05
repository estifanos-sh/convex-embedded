//! A live pull result names every row it holds, so a page write carries the result's whole
//! membership. What it changes costs what changed: in a result of N rows, one row moving or one
//! row entering costs the same whatever N, and a list that grows one row per result costs linear
//! total work to reach N.

use storage::testkit::schema;
use storage::{AuthoritativeRow, EmbeddedStore, RemoteMember, RemotePageWrite};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support;

const SUBSCRIPTION: &str = "issues:list";

fn server_id(row: usize) -> String {
    format!("j{row:07}hzf95ze91djp5v26b188xreb")
}

fn projection(row: usize, clock: f64) -> AuthoritativeRow {
    let server_id = server_id(row);
    AuthoritativeRow {
        table: "issues".into(),
        local_document_id: None,
        server_document_id: server_id.clone(),
        plain_hash: format!("plain:{server_id}:{clock}"),
        projection_hash: format!("projection:{server_id}:{clock}"),
        current_root_id: None,
        current_node_id: None,
        row: Some(format!(
            r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"row {row} at {clock}"}}"#
        )),
        logical_clock: Some(clock),
        received_time: 10,
    }
}

fn page(rows: usize, projections: Vec<AuthoritativeRow>) -> RemotePageWrite {
    RemotePageWrite {
        subscription: SUBSCRIPTION.to_owned(),
        members: (0..rows)
            .map(|row| RemoteMember {
                table: "issues".into(),
                server_document_id: server_id(row),
            })
            .collect(),
        projections,
        merge: Vec::new(),
        blobs: Vec::new(),
        received_time: 10,
        result: None,
    }
}

fn open(name: &str) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(name);
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    store
}

fn write(store: &EmbeddedStore, page: &RemotePageWrite) -> u64 {
    let before = store.work();
    store.remote().page().write(page).expect("page write");
    store.work() - before
}

/// Engine work of the next result after a subscription holds `rows`: one row's value moved, and
/// then one new row entered.
fn one_change(shape: &Shape) -> Work {
    let rows = shape.count("rows");
    let store = open("membership_change");
    write(
        &store,
        &page(rows, (0..rows).map(|row| projection(row, 1.0)).collect()),
    );
    let moved = write(&store, &page(rows, vec![projection(rows / 2, 2.0)]));
    let entered = write(&store, &page(rows + 1, vec![projection(rows, 3.0)]));
    Work::new().with("moved", moved).with("entered", entered)
}

/// Engine work to grow a live list to `rows`, one entering row per result.
fn grown(shape: &Shape) -> Work {
    let store = open("membership_grow");
    let work = (1..=shape.count("rows"))
        .map(|size| {
            let clock = f64::from(u32::try_from(size).expect("size"));
            write(&store, &page(size, vec![projection(size - 1, clock)]))
        })
        .sum();
    Work::new().with("work", work)
}

#[test]
fn a_result_with_one_changed_row_costs_the_change_not_the_membership_as_it_scales() {
    Scaling::new(&[Dimension::flat("rows", 20, 200)])
        .slack("moved", 8)
        .slack("entered", 8)
        .run(support::settings(4), one_change);
}

#[test]
fn a_list_grown_one_row_per_result_costs_linear_total_work_as_it_scales() {
    Scaling::new(&[Dimension::linear("rows", 5, 50)])
        .slack("work", 64)
        .run(support::settings(4), grown);
}
