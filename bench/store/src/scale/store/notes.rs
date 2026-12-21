//! The notes schema: settles, unions, rewrites, holdings, queues and uploads.

use storage::{
    EmbeddedStore, FileStoreInput, RemoteSettlementOutcome, RemoteSettlementWrite, RunEffects,
    RunFinish, RunPush, RunStart, RunWrite, StorageError, StoreSchema, TableDef, TablePlacement,
    Value,
};
use value::Object;

use super::stage;
use crate::fixture::fresh;
pub use bench_trace::fixture::convex_id;
use std::path::Path;

pub(crate) const NOTES: &str = "notes";

/// A replicated table of rows, whose pushes the store queues.
pub fn notes() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: NOTES.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
            vector_indexes: Vec::new(),
            staged_vectors: Vec::new(),
            scope: None,
        })],
    }
}

pub(crate) fn note(at: usize) -> String {
    crate::fixture::minted(NOTES, at)
}

/// The commit sequence of a replicated mutation `mutation` that wrote `rows` rows, inserting them
/// or patching those a push before it inserted.
pub(crate) fn mutate(
    store: &EmbeddedStore,
    mutation: &str,
    rows: usize,
    insert: bool,
) -> Result<i64, StorageError> {
    pushed(store, mutation, rows, insert, false)
}

/// [`mutate`], `parked` where the mutation runs a call laid waiting under its id
/// (docs/spec/storage/outbox.md, Parked).
pub(crate) fn pushed(
    store: &EmbeddedStore,
    mutation: &str,
    rows: usize,
    insert: bool,
    parked: bool,
) -> Result<i64, StorageError> {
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
            parked,
        }),
    })?;
    for at in 0..rows {
        let (table, id, root) = (NOTES.to_owned(), note(at), true);
        let write = if insert {
            RunWrite::Insert { table, id, root }
        } else {
            RunWrite::Patch {
                table,
                id,
                unset: Vec::new(),
                time: None,
                root,
            }
        };
        stage(store, &write, "text", at)?;
    }
    let finished = store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(finished.commit_seq)
}

pub(super) fn settle(
    store: &EmbeddedStore,
    mutation: &str,
    commit_seq: i64,
    outcome: RemoteSettlementOutcome,
) -> Result<(), StorageError> {
    store.remote().settlement().write(&RemoteSettlementWrite {
        rows: None,
        mutation_id: mutation,
        expected_commit_seq: commit_seq,
        now_ms: 1,
        outcome,
        observed: None,
    })?;
    Ok(())
}

pub fn held(store: &EmbeddedStore) -> Result<u64, StorageError> {
    Ok(store
        .maintenance()
        .tally()?
        .iter()
        .map(|(_, _, keys, values)| keys + values)
        .sum())
}

pub(super) fn upload(store: &EmbeddedStore, at: usize) -> Result<(), StorageError> {
    let stage = store.stage().open()?;
    store
        .stage()
        .append(stage.stage, format!("file {at}").as_bytes())?;
    let time = i64::try_from(at).unwrap_or(i64::MAX);
    store.file().write(
        stage.stage,
        FileStoreInput {
            storage_id: crate::fixture::minted("_storage", at),
            content_type: None,
            source: None,
            sha256: None,
            created_time: time,
            updated_time: time,
        },
    )?;
    Ok(())
}

/// The bytes the files of the store at `path` hold: its log, its segments and its outbox.
pub fn files(path: &str) -> u64 {
    std::path::Path::new(path)
        .parent()
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.metadata().ok())
        .filter(std::fs::Metadata::is_file)
        .map(|meta| meta.len())
        .sum()
}

pub(crate) fn open_with(
    dir: &Path,
    label: &str,
    schema: &StoreSchema,
) -> Result<EmbeddedStore, StorageError> {
    let path = fresh(dir, label);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(schema)?;
    Ok(store)
}
