//! Localizing a pulled row's references (AGENTS.md, "References") costs the references it holds:
//! the same row lands for the same counted work beside a table ten times larger, and a row holding
//! ten times the references costs no more than ten times the work.

use serde_json::{json, Value};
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
        local_fields: Vec::new(),
        document: Some(document),
        indexes: Vec::new(),
    };
    StoreSchema {
        hash: "f".repeat(64),
        setup_hash: String::new(),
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
        row: Some(json!({ "_id": id, "_creationTime": 1.0, "refs": refs }).to_string()),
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
        .write(&RemotePageWrite {
            subscription: subscription.into(),
            members,
            projections,
            merge: Vec::new(),
            blobs: Vec::new(),
            received_time: 1,
            result: None,
        })
        .expect("page write");
}

/// The work one row naming `references` documents, half of them held and half not, costs to land
/// beside `scale` times `HELD` held documents and items.
fn landing(scale: usize, references: usize) -> u64 {
    let name = format!("references-{scale}-{references}.db");
    let path = storage::testkit::Scratch::path(&name);
    let store = EmbeddedStore::open(path.to_str().expect("path"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    let held = HELD * scale;
    for chunk in 0..scale {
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
    store.work() - before
}

#[test]
fn localizing_a_row_costs_its_references_not_its_tables() {
    let small = landing(1, 8);
    let large = landing(10, 8);
    assert!(
        large <= small + small / 8,
        "a row's references cost {small} beside {HELD} rows but {large} beside ten times as many"
    );
    let many = landing(1, 80);
    assert!(
        many <= 10 * small,
        "ten times the references cost {many}, more than ten times {small}"
    );
}
