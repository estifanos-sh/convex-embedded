//! A device's pending local edits wait for their push; a pull page or a dropped subscription
//! beside them costs what it names: the hosted rows the page carries, whatever rows the device
//! has edited locally and not yet pushed.

use crate::support::{self, commit, doc_writes, issue};
use storage::testkit::schema;
use storage::{AuthoritativeRow, EmbeddedStore, RemoteMember, RemotePageWrite};
use testkit::{Dimension, Scaling, Shape, Work};

fn server_id(row: usize) -> String {
    format!("j{row:07}hzf95ze91djp5v26b188xreb")
}

fn page(subscription: &str, rows: usize, clock: f64) -> RemotePageWrite {
    RemotePageWrite {
        subscription: subscription.to_owned(),
        members: (0..rows)
            .map(|row| RemoteMember {
                table: "issues".into(),
                server_document_id: server_id(row),
            })
            .collect(),
        projections: (0..rows)
            .map(|row| {
                let id = server_id(row);
                AuthoritativeRow {
                    table: "issues".into(),
                    local_document_id: None,
                    server_document_id: id.clone(),
                    plain_hash: format!("plain:{clock}"),
                    projection_hash: format!("projection:{clock}"),
                    current_root_id: None,
                    current_node_id: None,
                    row: Some(storage::json::parse(&format!(
                        r#"{{"_id":"{id}","_creationTime":1,"status":"open","title":"at {clock}"}}"#
                    )).unwrap()),
                    logical_clock: Some(clock),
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

fn pending(shape: &Shape) -> Work {
    let (edits, hosted) = (shape.count("edits"), shape.count("rows"));
    let path = storage::testkit::Scratch::path("dirty_pending.db");
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    let rows = (0..edits)
        .map(|at| issue(&store, &format!("local{at:06}"), "edited", "open"))
        .collect();
    commit(&store, doc_writes(rows));
    assert_eq!(
        store.probe().dirty_heads().expect("dirty heads").len(),
        edits
    );
    store
        .remote()
        .page()
        .write(page("first", hosted, 1.0))
        .expect("page");
    let before = store.work();
    store
        .remote()
        .page()
        .write(page("first", hosted, 2.0))
        .expect("page");
    let written = store.work() - before;
    let before = store.work();
    store
        .remote()
        .subscription()
        .delete("first", 20)
        .expect("delete");
    Work::new()
        .with("page", written)
        .with("delete", store.work() - before)
}

#[test]
fn a_pull_beside_pending_edits_costs_its_rows_as_it_scales() {
    Scaling::new(&[
        Dimension::constant("edits", 1, 200),
        Dimension::linear("rows", 1, 8),
    ])
    .slack("page", 8)
    .slack("delete", 8)
    .run(support::settings(6), pending);
}
