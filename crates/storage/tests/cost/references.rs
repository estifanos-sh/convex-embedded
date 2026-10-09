//! Localizing a pulled row's references (AGENTS.md, "References") costs the references it holds:
//! a row lands for the same counted work whatever rows its tables hold, and for work linear in the
//! references it names.

use serde_json::{json, Value};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support;
use storage::{
    AuthoritativeRow, EmbeddedStore, RemoteMember, RemotePageWrite, StoreSchema, TableDef,
    TablePlacement,
};

const HELD: usize = 64;

fn schema() -> StoreSchema {
    let id = json!({ "type": "id", "tableName": "documents" });
    let table = |name: &str, document: Value| TableDef {
        search_indexes: Vec::new(),
        name: name.into(),
        placement: TablePlacement::Replicated,
        columns: Vec::new(),
        merge_fields: Vec::new(),
        document: Some(storage::testkit::validator(document)),
        indexes: Vec::new(),
    };
    StoreSchema {
        hash: "f".repeat(64),
        tables: vec![
            table("documents", json!({ "type": "object", "value": {} })),
            table(
                "items",
                json!({ "type": "object", "value": {
                    "refs": { "fieldType": { "type": "array", "value": id }, "optional": false },
                } }),
            ),
        ],
    }
}

fn hosted(table: &str, at: usize) -> String {
    let prefix = if table == "documents" { 'd' } else { 'i' };
    format!("{prefix}{at:031}")
}

fn row(table: &str, at: usize, refs: &[String]) -> AuthoritativeRow {
    let id = hosted(table, at);
    AuthoritativeRow {
        table: table.into(),
        local_document_id: None,
        server_document_id: id.clone(),
        plain_hash: format!("plain:{id}"),
        projection_hash: format!("projection:{id}"),
        current_root_id: None,
        current_node_id: None,
        row: Some(
            storage::json::decode(json!({ "_id": id, "_creationTime": 1.0, "refs": refs }))
                .unwrap(),
        ),
        logical_clock: Some(1.0),
        received_time: 1,
    }
}

fn write(store: &EmbeddedStore, subscription: &str, projections: Vec<AuthoritativeRow>) {
    let members = projections
        .iter()
        .map(|projection| RemoteMember {
            table: projection.table.clone(),
            server_document_id: projection.server_document_id.clone(),
        })
        .collect();
    store
        .remote()
        .page()
        .write(RemotePageWrite {
            subscription: subscription.into(),
            members,
            projections,
            merge: Vec::new(),
            files: Vec::new(),
            received_time: 1,
            result: None,
        })
        .expect("page write");
}

/// The work one row naming `references` documents, half of them held and half not, costs to land
/// beside `chunks` times `HELD` held documents and items.
fn landing(shape: &Shape) -> Work {
    let (chunks, references) = (shape.count("chunks"), shape.count("references"));
    let path = storage::testkit::Scratch::path("references.db");
    let store = EmbeddedStore::open(path.to_str().expect("path"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    let held = HELD * chunks;
    for chunk in 0..chunks {
        let documents = (chunk * HELD..(chunk + 1) * HELD)
            .map(|at| row("documents", at, &[]))
            .collect();
        write(&store, &format!("documents{chunk}"), documents);
        let items = (chunk * HELD..(chunk + 1) * HELD)
            .map(|at| row("items", at, &[hosted("documents", at)]))
            .collect();
        write(&store, &format!("items{chunk}"), items);
    }
    let refs = (0..references)
        .map(|at| hosted("documents", if at % 2 == 0 { at % held } else { held + at }))
        .collect::<Vec<_>>();
    let before = store.work();
    write(&store, "landing", vec![row("items", held, &refs)]);
    Work::new().with("work", store.work() - before)
}

#[test]
fn localizing_a_row_costs_its_references_not_its_tables_as_it_scales() {
    Scaling::new(&[
        Dimension::flat("chunks", 1, 2),
        Dimension::linear("references", 2, 16),
    ])
    .slack("work", 16)
    .run(support::settings(6), landing);
}
