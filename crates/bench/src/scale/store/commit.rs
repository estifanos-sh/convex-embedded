//! `commit` (D2, S3): a replicated mutation's commit over `n` rows an earlier push inserted,
//! inserting one row or patching one of them, counted in the point reads and writes it made by
//! keyspace, the bytes and blocks it allocated and the bytes the store's files took.

use std::collections::BTreeMap;
use std::path::Path;

use storage::{
    ColumnDef, EmbeddedStore, IndexDef, RunEffects, RunFinish, RunPush, RunStart, RunWrite,
    StorageError, StoreSchema, TableDef, TablePlacement, Value,
};
use value::Object;

use super::notes::{Cost, NOTES, mutate, note, open_with};
use super::{ROOM, number};

/// The notes table with one index, as the floor's insert writes.
fn indexed() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: NOTES.to_owned(),
            placement: TablePlacement::Replicated,
            columns: vec![ColumnDef {
                name: "text".to_owned(),
                field: Some("text".to_owned()),
            }],
            merge_fields: Vec::new(),
            document: None,
            indexes: vec![IndexDef {
                name: "by_text".to_owned(),
                fields: vec!["text".to_owned()],
                columns: None,
            }],
            search_indexes: Vec::new(),
        })],
    }
}

/// One replicated mutation `mutation` writing `write`.
fn one(store: &EmbeddedStore, mutation: &str, write: &RunWrite) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation.to_owned(),
            function: "notes:put".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
        }),
    })?;
    let mut row = Object::new();
    row.insert("text", number(7));
    store
        .run()
        .write(write, ROOM, &Value::Object(row).encode())?;
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

type Touched = BTreeMap<String, [u64; 2]>;

fn committed(dir: &Path, n: usize, insert: bool) -> Result<(Touched, Cost), StorageError> {
    let store = open_with(dir, &format!("scale-commit-{n}-{insert}"), &indexed())?;
    mutate(&store, "rows", n, true)?;
    let write = if insert {
        RunWrite::Insert {
            table: NOTES.to_owned(),
            id: note(n),
            root: true,
        }
    } else {
        RunWrite::Patch {
            table: NOTES.to_owned(),
            id: note(0),
            unset: Vec::new(),
            time: None,
            root: true,
        }
    };
    one(
        &store,
        "warm",
        &RunWrite::Insert {
            table: NOTES.to_owned(),
            id: note(n + 1),
            root: true,
        },
    )?;
    let mut cost = Cost::default();
    let touched = storage::touched(&mut || {
        cost = Cost::of(&store, &mut |store| one(store, "commit", &write))?;
        Ok(())
    })?;
    Ok((touched, cost))
}

fn total(touched: &Touched, slot: usize) -> u64 {
    touched.values().map(|counts| counts[slot]).sum()
}

pub(crate) fn commit(dir: &Path) -> Result<bool, StorageError> {
    let (n, m) = (100, 1_000);
    let mut flat = true;
    for (insert, name) in [(true, "insert"), (false, "patch of a queued row")] {
        let (small, small_cost) = committed(dir, n, insert)?;
        let (large, large_cost) = committed(dir, m, insert)?;
        for (unit, a, b) in [
            ("point reads a commit", total(&small, 0), total(&large, 0)),
            ("writes a commit", total(&small, 1), total(&large, 1)),
            ("allocations a commit", small_cost.blocks, large_cost.blocks),
            (
                "file bytes a commit",
                small_cost.written,
                large_cost.written,
            ),
        ] {
            flat &= super::super::flat("D2", name, unit, n as u64, a, b);
        }
        println!(
            "{}",
            serde_json::json!({
                "table": "D2 commit",
                "case": name,
                "n": [n, m],
                "reads": [total(&small, 0), total(&large, 0)],
                "writes": [total(&small, 1), total(&large, 1)],
                "allocated": [small_cost.allocated, large_cost.allocated],
                "blocks": [small_cost.blocks, large_cost.blocks],
                "fileBytes": [small_cost.written, large_cost.written],
                "by": small,
            })
        );
    }
    Ok(flat)
}
