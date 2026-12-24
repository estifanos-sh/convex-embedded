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
use std::sync::atomic::Ordering;

pub(crate) const NOTES: &str = "notes";

/// A replicated table of rows, whose pushes the store queues, and the revisions their refusals
/// are kept in.
pub fn notes() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![
            std::sync::Arc::new(TableDef {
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
            }),
            crate::fixture::device::revisions(),
        ],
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
    begin(store, mutation, parked)?;
    for at in 0..rows {
        let (table, id, root) = (NOTES.to_owned(), note(at), true);
        let write = if insert {
            RunWrite::Insert { table, id, root }
        } else {
            RunWrite::Patch {
                table,
                id,
                unset: Vec::new(),
                root,
            }
        };
        stage(store, &write, "text", at)?;
    }
    finish(store)
}

fn begin(store: &EmbeddedStore, mutation: &str, parked: bool) -> Result<(), StorageError> {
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
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked,
        }),
    })?;
    Ok(())
}

fn finish(store: &EmbeddedStore) -> Result<i64, StorageError> {
    let finished = store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(finished.commit_seq)
}

pub(crate) fn settle(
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

/// What the open of a store another build's layout holds brought back ([`relaid`]).
pub struct Relaid {
    pub emptied: bool,
    pub calls: u64,
    pub writes: u64,
}

/// docs/spec/storage/layout.md, Emptied; docs/spec/sync/upgrade.yaml, Carried: `n` rows inserted,
/// then one field of each patched, then every other one deleted, each by its own push none of which
/// was sent, in a store of another layout. Whether its open emptied it, the calls its carry lacks,
/// adds or holds out of order, and the calls it queues again under another counter, or with other
/// arguments, inserts or images.
pub fn relaid(dir: &Path, n: usize) -> Result<Relaid, StorageError> {
    let (path, store, _) = super::damage::unanswered(dir, &format!("scale-relaid-{n}"), 0)?;
    let text = |text: String| {
        let mut row = Object::new();
        row.insert("text", Value::String(text));
        row
    };
    let mut calls = Vec::new();
    let mut push = |write: RunWrite, row: Option<Object>| {
        let call = format!("held{}", calls.len());
        begin(&store, &call, false)?;
        calls.push(call);
        let row = row.map_or(Value::Null, Value::Object);
        store.run().write(&write, super::ROOM, &row.encode())?;
        finish(&store).map(drop)
    };
    let (table, root) = (|| NOTES.to_owned(), true);
    for at in 0..n {
        let mut row = text(format!("inserted {at}"));
        row.insert("tag", Value::String(format!("tag {at}")));
        push(
            RunWrite::Insert {
                table: table(),
                id: note(at),
                root,
            },
            Some(row),
        )?;
    }
    for at in 0..n {
        let write = RunWrite::Patch {
            table: table(),
            id: note(at),
            unset: Vec::new(),
            root,
        };
        push(write, Some(text(format!("patched {at}"))))?;
    }
    for at in (0..n).step_by(2) {
        push(
            RunWrite::Delete {
                table: table(),
                id: note(at),
                root,
            },
            None,
        )?;
    }
    let queued = |store: &EmbeddedStore| {
        calls
            .iter()
            .map(|call| {
                let push = store.remote().envelope().push(call)?;
                Ok(push.map(|push| {
                    (
                        (push.function_name, push.args, push.counter),
                        (push.inserts, push.after_images),
                    )
                }))
            })
            .collect::<Result<Vec<_>, StorageError>>()
    };
    let before = queued(&store)?;
    store.relaid()?;
    store.close()?;
    drop(store);
    let store = super::damage::reopen(&path, false)?;
    let emptied = store.emptied();
    store.migration().prepare(&notes())?;
    let carried: Vec<String> = store
        .outbox()
        .carry(&[], &[])?
        .replays
        .into_iter()
        .map(|call| call.id)
        .collect();
    super::damage::carrying(&store)?;
    let after = queued(&store)?;
    store.close()?;
    let moved = (0..calls.len().max(carried.len()))
        .filter(|&at| calls.get(at) != carried.get(at))
        .count() as u64;
    let writes = before
        .iter()
        .zip(&after)
        .filter(|(was, is)| was.is_none() || was != is)
        .count() as u64;
    Ok(Relaid {
        emptied,
        calls: moved,
        writes,
    })
}

/// docs/spec/principles.yaml, Cost: the bytes the store files for the commit of a
/// push that inserts or patches a row with a `text` of `chars` characters.
pub fn filed_once(dir: &Path, chars: usize, wrote: Wrote) -> Result<u64, StorageError> {
    let store = open_with(
        dir,
        &format!("scale-filed-{chars}-{}", wrote.name()),
        &notes(),
    )?;
    store.outbox().carried()?;
    mutate(&store, "before", 1, true)?;
    let (at, run) = match wrote {
        Wrote::Inserted => (
            1,
            RunWrite::Insert {
                table: NOTES.to_owned(),
                id: note(1),
                root: true,
            },
        ),
        Wrote::Patched => (
            0,
            RunWrite::Patch {
                table: NOTES.to_owned(),
                id: note(0),
                unset: Vec::new(),
                root: true,
            },
        ),
    };
    begin(&store, "once", false)?;
    let mut row = Object::new();
    row.insert("text", Value::String("x".repeat(chars)));
    store
        .run()
        .write(&run, super::ROOM, &Value::Object(row).encode())?;
    let before = storage::STAGED.load(Ordering::Relaxed);
    finish(&store)?;
    let filed = storage::STAGED.load(Ordering::Relaxed) - before;
    let shown = matches!(
        store.doc().image(NOTES, &note(at))?,
        Some(Value::Object(row)) if row.get("text") == Some(&Value::String("x".repeat(chars)))
    );
    shown.then_some(filed).ok_or_else(|| {
        StorageError::Invariant("the row shows another text than its write".to_owned())
    })
}

/// The write [`filed_once`] counts.
#[derive(Clone, Copy)]
pub enum Wrote {
    Inserted,
    Patched,
}

impl Wrote {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Inserted => "insert",
            Self::Patched => "patch",
        }
    }
}
