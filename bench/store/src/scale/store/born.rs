//! docs/spec/fields/merge.yaml, Assigned: one pushed mutation inserting `n` rows, each holding a
//! held list whose one item names no `_id`, which the commit names under the one its first state
//! gives it. Counted in the comparisons the commit's lookups of the batch's rows took (each held
//! write's row among those the batch inserts, each render's document among the batch's writes),
//! a row's share, and its allocations and file bytes a row.

use std::path::Path;
use std::sync::atomic::Ordering;

use storage::{
    EmbeddedStore, MergeFieldDef, MergeFieldKind, RunEffects, RunFinish, RunPush, RunStart,
    RunWrite, StorageError, StoreSchema, TableDef, TablePlacement, Value,
};
use value::Object;

use super::ROOM;
use super::notes::{Cost, NOTES, note, open_with};

const ITEMS: &str = "items";

/// `notes` with a held list `items` whose items are plain maps.
fn listed() -> StoreSchema {
    let kind = |kind: &str| Object::from([("kind".to_owned(), Value::String(kind.to_owned()))]);
    let mut item = kind("map");
    item.insert("keys", Value::Object(Object::new()));
    let mut shape = kind("list");
    shape.insert("item", Value::Object(item));
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: NOTES.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: vec![MergeFieldDef {
                field: ITEMS.to_owned(),
                kind: MergeFieldKind::List,
                optional: false,
                validator: None,
                shape: Some(value::Encoded::from(&Value::Object(shape))),
                member: None,
            }],
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
        })],
    }
}

/// One pushed mutation inserting `n` rows, each with a one-item list naming no `_id`.
fn inserting(store: &EmbeddedStore, n: usize) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: "born".to_owned(),
            function: "notes:born".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
        }),
    })?;
    for at in 0..n {
        let mut item = Object::new();
        item.insert("title", Value::String(format!("item {at}")));
        let mut row = Object::new();
        row.insert(ITEMS, Value::Array(vec![Value::Object(item)]));
        store.run().write(
            &RunWrite::Insert {
                table: NOTES.to_owned(),
                id: note(at),
                root: true,
            },
            ROOM,
            &Value::Object(row).encode(),
        )?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

/// The comparisons the commit of `n` inserted rows took, and its cost, each a row's share.
fn born(dir: &Path, n: usize) -> Result<(u64, Cost), StorageError> {
    let store = open_with(dir, &format!("scale-born-{n}"), &listed())?;
    let before = storage::COMPARED.load(Ordering::Relaxed);
    let cost = Cost::of(&store, &mut |store| inserting(store, n))?;
    let compared = storage::COMPARED.load(Ordering::Relaxed) - before;
    let rows = n as u64;
    Ok((compared / rows, cost.per(rows)))
}

pub fn borns(dir: &Path) -> Result<bool, StorageError> {
    let (n, m) = (100, 1_000);
    let ((compared, cost), (compared_m, cost_m)) = (born(dir, n)?, born(dir, m)?);
    let mut flat = super::super::flat(
        "S16",
        "born rows",
        "comparisons a row inserted",
        n as u64,
        compared,
        compared_m,
    );
    for (unit, small, large) in [
        ("allocations a row inserted", cost.blocks, cost_m.blocks),
        (
            "bytes allocated a row inserted",
            cost.allocated,
            cost_m.allocated,
        ),
        ("file bytes a row inserted", cost.written, cost_m.written),
    ] {
        flat &= super::super::flat("S16", "born rows", unit, n as u64, small, large);
    }
    Ok(flat)
}

pub fn run(dir: &Path) -> Result<(), StorageError> {
    if borns(dir)? {
        Ok(())
    } else {
        Err(StorageError::Invariant(
            "a born rows gate is not flat".to_owned(),
        ))
    }
}
