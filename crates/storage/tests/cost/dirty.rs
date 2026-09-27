//! A device's pending local edits wait for their push; a pull page or a dropped subscription
//! beside them costs what it names: with 1x and 10x rows edited locally and not yet pushed, a
//! page of one hosted row and a subscription's delete spend the same engine work.

use crate::support::{commit, doc_writes, issue};
use storage::testkit::schema;
use storage::{AuthoritativeRow, EmbeddedStore, RemoteMember, RemotePageWrite};

const SERVER_ID: &str = "j0000001hzf95ze91djp5v26b188xreb";

fn page(subscription: &str, clock: f64) -> RemotePageWrite {
    RemotePageWrite {
        subscription: subscription.to_owned(),
        members: vec![RemoteMember {
            table: "issues".into(),
            server_document_id: SERVER_ID.to_owned(),
        }],
        projections: vec![AuthoritativeRow {
            table: "issues".into(),
            local_document_id: None,
            server_document_id: SERVER_ID.to_owned(),
            plain_hash: format!("plain:{clock}"),
            projection_hash: format!("projection:{clock}"),
            current_root_id: None,
            current_node_id: None,
            row: Some(format!(
                r#"{{"_id":"{SERVER_ID}","_creationTime":1,"status":"open","title":"at {clock}"}}"#
            )),
            logical_clock: Some(clock),
            received_time: 10,
        }],
        merge: Vec::new(),
        blobs: Vec::new(),
        cursor: Some(format!("cursor:{clock}")),
        received_time: 10,
        result: None,
    }
}

fn pending(edits: usize) -> (u64, u64) {
    let path = storage::testkit::Scratch::path(&format!("dirty_pending_{edits}.db"));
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
        .write(&page("first", 1.0))
        .expect("page");
    let before = store.work();
    store
        .remote()
        .page()
        .write(&page("first", 2.0))
        .expect("page");
    let written = store.work() - before;
    let before = store.work();
    store
        .remote()
        .subscription()
        .delete("first", 20)
        .expect("delete");
    (written, store.work() - before)
}

#[test]
fn a_pull_beside_pending_edits_costs_the_same_at_1x_and_10x() {
    let small = pending(200);
    let large = pending(2_000);
    println!(
        "dirty: page write 1x={} 10x={}; subscription delete 1x={} 10x={}",
        small.0, large.0, small.1, large.1
    );
    assert!(
        large.0 <= small.0 + 8,
        "a page write grows with the pending edits: 1x={} 10x={}",
        small.0,
        large.0
    );
    assert!(
        large.1 <= small.1 + 8,
        "a subscription delete grows with the pending edits: 1x={} 10x={}",
        small.1,
        large.1
    );
}
