//! A row leaving a live result is kept while a retained result still discloses it. Deciding that
//! costs the rows that left, not every retained result a device holds.

use storage::testkit::schema;
use storage::{AuthoritativeRow, EmbeddedStore, RemoteMember, RemotePageWrite, ResultEntry};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support;

const SUBSCRIPTION: &str = "issues:list";
const MEMBERS: usize = 10;

fn server_id(row: usize) -> String {
    format!("j{row:07}hzf95ze91djp5v26b188xreb")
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
        row: Some(
            storage::json::parse(&format!(
                r#"{{"_id":"{server_id}","_creationTime":1,"status":"open","title":"row {row}"}}"#
            ))
            .unwrap(),
        ),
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

/// Engine work of the page in which the last `left` members leave, and of the page in which the
/// first member, which one retained result still discloses, leaves, beside `results` retained
/// results.
fn exits(shape: &Shape) -> Work {
    let (results, left) = (shape.count("results"), shape.count("left"));
    let members = MEMBERS + left;
    let path = storage::testkit::Scratch::path("edges.db");
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    store
        .remote()
        .page()
        .write(page(members, (0..members).map(projection).collect()))
        .expect("first page");
    for at in 0..results {
        store
            .result()
            .write(&result(at, at == results / 2))
            .expect("result");
    }
    let before = store.work();
    let exited = store
        .remote()
        .page()
        .write(page(MEMBERS, Vec::new()))
        .expect("an exit");
    let released = store.work() - before;
    assert_eq!(exited.projection_deleted, left);
    let mut kept = page(MEMBERS, Vec::new());
    kept.members.remove(0);
    let before = store.work();
    let exited = store.remote().page().write(kept).expect("a disclosed exit");
    let disclosed = store.work() - before;
    assert_eq!(exited.projection_deleted, 0);
    Work::new()
        .with("released", released)
        .with("disclosed", disclosed)
}

#[test]
fn a_member_exit_costs_the_rows_that_left_as_it_scales() {
    Scaling::new(&[
        Dimension::constant("results", 1, 100),
        Dimension::linear("left", 1, 4),
    ])
    .slack("released", 8)
    .slack("disclosed", 8)
    .run(support::settings(6), exits);
}
