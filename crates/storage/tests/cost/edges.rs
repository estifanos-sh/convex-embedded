//! A row leaving a live result is kept while a retained result still discloses it. Deciding that
//! costs the rows that left, not every retained result: one exit beside 10x the results a device
//! holds does the same work.

use storage::testkit::schema;
use storage::{AuthoritativeRow, EmbeddedStore, RemoteMember, RemotePageWrite, ResultEntry};

const SUBSCRIPTION: &str = "issues:list";
const MEMBERS: usize = 10;

fn server_id(row: usize) -> String {
    format!("j{row:07}hzf95ze91djp5v26b188xreb")
}

fn page(rows: usize, projections: Vec<AuthoritativeRow>, clock: f64) -> RemotePageWrite {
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
        cursor: Some(format!("cursor:{clock}")),
        received_time: 10,
        result: None,
    }
}

fn projection(row: usize) -> AuthoritativeRow {
    let server_id = server_id(row);
    AuthoritativeRow {
        table: "issues".into(),
        local_document_id: None,
        server_document_id: server_id.clone(),
        plain_hash: format!("plain:{server_id}"),
        projection_hash: format!("projection:{server_id}"),
        current_root_id: None,
        current_node_id: None,
        row: Some(format!(
            r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"row {row}"}}"#
        )),
        logical_clock: Some(1.0),
        received_time: 10,
    }
}

/// A retained result disclosing one row outside the subscription, and the first member when
/// `holds` is set.
fn result(at: usize, holds: bool) -> ResultEntry {
    let mut members = vec![format!(
        r#"{{"table":"issues","rowId":"{}"}}"#,
        server_id(1_000_000 + at)
    )];
    if holds {
        members.push(format!(
            r#"{{"table":"issues","rowId":"{}"}}"#,
            server_id(0)
        ));
    }
    ResultEntry {
        key: format!("issues:get:{at:06}"),
        function: "issues:get".to_owned(),
        args: format!(r#"{{"at":{at}}}"#),
        schema_hash: "0".repeat(64),
        module_hash: "module".to_owned(),
        skeleton: b"{}".to_vec(),
        paths: format!(r#"{{"rows":[],"members":[{}]}}"#, members.join(",")).into_bytes(),
        skeleton_hash: "skeleton".to_owned(),
        clock: 1.0,
    }
}

/// Engine work of the page in which the last member leaves, and of the page in which the first
/// member, which one retained result still discloses, leaves, beside `results` retained results.
fn exits(results: usize) -> (u64, u64) {
    let path = storage::testkit::Scratch::path(&format!("edges_{results}.db"));
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    store
        .remote()
        .page()
        .write(&page(MEMBERS, (0..MEMBERS).map(projection).collect(), 1.0))
        .expect("first page");
    for at in 0..results {
        store
            .result()
            .write(&result(at, at == results / 2))
            .expect("result");
    }
    let before = store.work();
    let left = store
        .remote()
        .page()
        .write(&page(MEMBERS - 1, Vec::new(), 2.0))
        .expect("an exit");
    let released = store.work() - before;
    assert_eq!(left.projection_deleted, 1);
    let mut kept = page(MEMBERS - 1, Vec::new(), 3.0);
    kept.members.remove(0);
    let before = store.work();
    let left = store
        .remote()
        .page()
        .write(&kept)
        .expect("a disclosed exit");
    let disclosed = store.work() - before;
    assert_eq!(left.projection_deleted, 0);
    (released, disclosed)
}

#[test]
fn a_member_exit_costs_the_same_beside_10x_the_retained_results() {
    let small = exits(100);
    let large = exits(1_000);
    println!(
        "cost matrix: member exit beside retained results, released 100={} 1000={}, still \
         disclosed 100={} 1000={}",
        small.0, large.0, small.1, large.1
    );
    assert!(
        large.0 <= small.0 + 8,
        "a member exit reads every retained result: 100={} 1000={}",
        small.0,
        large.0
    );
    assert!(
        large.1 <= small.1 + 8,
        "a disclosed member exit reads every retained result: 100={} 1000={}",
        small.1,
        large.1
    );
}
