//! `scale search`: the search index's paths (docs/spec/search/cost.yaml), counted in the
//! lookups and scans the engine is asked and the entries its scans step onto.
//!
//! - `patch searched` (S5): a mutation patching a field no search index reads, on a row whose
//!   searched text holds `n` distinct words. The index holds the row as it was, so the write reads
//!   and writes none of it.
//! - `search prefix` (S6): a search of sixteen tokens whose spelled terms and first prefixed terms
//!   each name one row, beside sixteen more terms the last token prefixes, past what the search
//!   scores, that `n` rows hold between them. Choosing the terms reads a key a term, never their
//!   postings.
//! - `search filter` (S17): a search whose filter admits 16 of the rows holding its term, spread
//!   among `n` more the filter refuses. It reads the heads of the rows the filter admits, never the
//!   others' (docs/spec/search/cost.yaml, Search).
//! - `own rows` (C3): a mutation inserting `n` rows into a table that holds no committed row,
//!   then searching a term they hold: it ranks each of them
//!   (docs/spec/search/consistency.yaml, Staged).
//! - `input doors` (D5): a search staging a row whose text is no UTF-8, and one whose filter values
//!   are no value, each refused `EMBEDDED_INVALID_ARGUMENT` with the store open
//!   (docs/spec/principles.yaml, Typed).

use std::path::Path;

use storage::{
    EmbeddedStore, IndexDef, RunEffects, RunFinish, RunRoom, RunStart, RunWrite, SearchRow,
    SearchSpec, StorageError, StoreSchema, TableDef, TablePlacement, Value,
};
use value::Object;

use crate::fixture::fresh;

const NOTES: &str = "notes";
const INDEX: &str = "search_title";

const ROOM: RunRoom = RunRoom {
    read: usize::MAX,
    written: usize::MAX,
    audience: None,
};

fn notes() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: NOTES.to_owned(),
            placement: TablePlacement::Device,
            columns: Vec::new(),
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
            search_indexes: vec![IndexDef {
                name: INDEX.to_owned(),
                fields: vec!["title".to_owned(), "run".to_owned()],
                columns: None,
            }],
            vector_indexes: Vec::new(),
            staged_vectors: Vec::new(),
            scope: None,
        })],
    }
}

fn note(at: usize) -> String {
    crate::fixture::minted(NOTES, at)
}

fn open(dir: &Path, label: &str) -> Result<EmbeddedStore, StorageError> {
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
    store.migration().prepare(&notes())?;
    Ok(store)
}

fn start(store: &EmbeddedStore) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })?;
    Ok(())
}

fn finish(store: &EmbeddedStore) -> Result<(), StorageError> {
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

fn write(
    store: &EmbeddedStore,
    write: &RunWrite,
    field: &str,
    value: Value,
) -> Result<(), StorageError> {
    let mut row = Object::new();
    row.insert(field, value);
    store
        .run()
        .write(write, ROOM, &Value::Object(row).encode())?;
    Ok(())
}

fn insert(store: &EmbeddedStore, at: usize, title: String) -> Result<(), StorageError> {
    let insert = RunWrite::Insert {
        table: NOTES.to_owned(),
        id: note(at),
        root: true,
    };
    write(store, &insert, "title", Value::String(title))
}

/// A row titled `title` in run `run`.
fn filed(store: &EmbeddedStore, at: usize, title: &str, run: &str) -> Result<(), StorageError> {
    let insert = RunWrite::Insert {
        table: NOTES.to_owned(),
        id: note(at),
        root: true,
    };
    let mut row = Object::new();
    row.insert("title", Value::String(title.to_owned()));
    row.insert("run", Value::String(run.to_owned()));
    store
        .run()
        .write(&insert, ROOM, &Value::Object(row).encode())?;
    Ok(())
}

/// What the engine was asked so far: its lookups and scans, and the entries its scans stepped onto.
fn work(store: &EmbeddedStore) -> u64 {
    let counters = store.maintenance().counters();
    counters.operations + counters.steps
}

/// The engine's work to commit a patch of an unsearched field of a row whose title holds `words`
/// distinct words.
fn patched(dir: &Path, words: usize) -> Result<u64, StorageError> {
    let store = open(dir, &format!("scale-patch-searched-{words}"))?;
    let title = (0..words)
        .map(|at| format!("w{at}"))
        .collect::<Vec<_>>()
        .join(" ");
    start(&store)?;
    insert(&store, 0, title)?;
    finish(&store)?;
    let patch = RunWrite::Patch {
        table: NOTES.to_owned(),
        id: note(0),
        unset: Vec::new(),
        root: true,
    };
    let before = work(&store);
    start(&store)?;
    write(&store, &patch, "rank", Value::Float64(1.0))?;
    finish(&store)?;
    Ok(work(&store) - before)
}

/// The engine's work to rank a sixteen-token search whose scored terms each name one row, over a
/// table where `n` more rows hold the prefixed terms past the 64 it scores.
fn prefixed(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let store = open(dir, &format!("scale-search-prefix-{n}"))?;
    start(&store)?;
    let mut at = 0;
    let mut add = |title: String| {
        at += 1;
        insert(&store, at, title)
    };
    for spelled in 0..15 {
        add(format!("a{spelled:02}"))?;
    }
    add("pa".to_owned())?;
    for first in 0..48 {
        add(format!("paa{first:02}"))?;
    }
    for row in 0..n {
        add(format!("pab{:02}", row % 16))?;
    }
    finish(&store)?;
    let query = (0..15)
        .map(|spelled| format!("a{spelled:02}"))
        .chain(std::iter::once("pa".to_owned()))
        .collect::<Vec<_>>()
        .join(" ");
    let spec = SearchSpec {
        table: NOTES.to_owned(),
        index: INDEX.to_owned(),
        query,
        ..SearchSpec::default()
    };
    let before = work(&store);
    let ranked = store.doc().search().read(&spec, 0)?;
    let work = work(&store) - before;
    if ranked.hits.len() != 64 {
        return Err(StorageError::Invariant(format!(
            "a prefix search ranked {} rows, not 64",
            ranked.hits.len()
        )));
    }
    Ok(work)
}

/// The heads read, and the engine's work, to rank a search of one term whose filter admits 16 of
/// the rows holding it, beside `n` more that hold it in another run.
fn filtered(dir: &Path, n: usize) -> Result<(u64, u64), StorageError> {
    let store = open(dir, &format!("scale-search-filter-{n}"))?;
    start(&store)?;
    // The admitted rows spread evenly among the refused, so each costs the walk a seek.
    for at in 0..16 + n {
        let step = n / 16 + 1;
        let run = if at % step == 0 && at / step < 16 {
            "a"
        } else {
            "b"
        };
        filed(&store, at, "needle", run)?;
    }
    finish(&store)?;
    let mut values = Object::new();
    values.insert("f0", Value::String("a".to_owned()));
    let values = Value::Object(values).encode();
    let spec = SearchSpec {
        table: NOTES.to_owned(),
        index: INDEX.to_owned(),
        query: "needle".to_owned(),
        filters: vec!["run".to_owned()],
        filter_values: Some(&values),
        ..SearchSpec::default()
    };
    let heads = storage::SEARCHED[1].load(std::sync::atomic::Ordering::Relaxed);
    let before = work(&store);
    let ranked = store.doc().search().read(&spec, 0)?;
    let work = work(&store) - before;
    let heads = storage::SEARCHED[1].load(std::sync::atomic::Ordering::Relaxed) - heads;
    if ranked.hits.len() != 16 {
        return Err(StorageError::Invariant(format!(
            "a filtered search ranked {} rows, not 16",
            ranked.hits.len()
        )));
    }
    Ok((heads, work))
}

/// How many of the `n` rows a mutation inserted into a table with no committed row its search of
/// their term fails to rank.
fn unranked(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let store = open(dir, &format!("scale-search-own-{n}"))?;
    start(&store)?;
    for at in 0..n {
        insert(&store, at, "needle".to_owned())?;
    }
    let overlay = store.run().overlay(NOTES)?;
    let encoded: Vec<(String, f64, Vec<u8>)> = overlay
        .rows
        .into_iter()
        .map(|row| {
            (
                row.id,
                row.creation_time,
                Value::Object(row.fields).encode(),
            )
        })
        .collect();
    let spec = SearchSpec {
        table: NOTES.to_owned(),
        index: INDEX.to_owned(),
        query: "needle".to_owned(),
        staged: encoded
            .iter()
            .map(|(id, time, bytes)| SearchRow {
                id: id.clone(),
                creation_time: *time,
                fields: bytes,
            })
            .collect(),
        deleted: overlay.deleted,
        ..SearchSpec::default()
    };
    let ranked = store.doc().search().read(&spec, 0)?.hits.len();
    store.run().finish(RunFinish::Threw)?;
    Ok(n.saturating_sub(ranked) as u64)
}

/// The malformed inputs a search took instead of refusing them `EMBEDDED_INVALID_ARGUMENT` with the
/// store open.
fn doors(dir: &Path) -> Result<u64, StorageError> {
    let store = open(dir, "scale-search-doors")?;
    start(&store)?;
    let mut row = Object::new();
    row.insert("title", Value::String("needle".to_owned()));
    let mut fields = Value::Object(row).encode();
    let at = fields
        .windows(6)
        .position(|bytes| bytes == b"needle")
        .unwrap_or_default();
    fields[at + 5] = 0xff;
    let staged = SearchSpec {
        table: NOTES.to_owned(),
        index: INDEX.to_owned(),
        query: "needle".to_owned(),
        staged: vec![SearchRow {
            id: note(0),
            creation_time: 0.0,
            fields: &fields,
        }],
        ..SearchSpec::default()
    };
    let filtered = SearchSpec {
        table: NOTES.to_owned(),
        index: INDEX.to_owned(),
        query: "needle".to_owned(),
        filters: vec!["run".to_owned()],
        filter_values: Some(&[0xff]),
        ..SearchSpec::default()
    };
    let mut took = 0;
    for spec in [&staged, &filtered] {
        let refused = store.doc().search().read(spec, 0).err();
        if refused.is_none_or(|error| error.code() != "EMBEDDED_INVALID_ARGUMENT") || store.ended()
        {
            took += 1;
        }
    }
    store.run().finish(RunFinish::Threw)?;
    Ok(took)
}

pub fn run(dir: &Path) -> Result<(), StorageError> {
    let unit = "lookups, scans and entries stepped";
    let mut flat = super::flat(
        "S5",
        "patch searched",
        unit,
        100,
        patched(dir, 100)?,
        patched(dir, 1_000)?,
    );
    flat &= super::flat(
        "S6",
        "search prefix",
        unit,
        1_000,
        prefixed(dir, 1_000)?,
        prefixed(dir, 10_000)?,
    );
    let (small, large) = (filtered(dir, 1_000)?, filtered(dir, 10_000)?);
    flat &= super::flat(
        "S17",
        "search filter",
        "heads a filtered search reads",
        1_000,
        small.0,
        large.0,
    );
    flat &= super::flat("S17", "search filter work", unit, 1_000, small.1, large.1);
    let owned = super::none(
        "C3",
        "own rows",
        "staged rows a mutation's search leaves unranked",
        16,
        unranked(dir, 16)?,
        unranked(dir, 160)?,
    );
    let took = doors(dir)?;
    let doors = super::none(
        "D5",
        "input doors",
        "malformed inputs a search took",
        2,
        took,
        took,
    );
    if flat && owned && doors {
        Ok(())
    } else {
        Err(StorageError::Invariant(
            "a search scale gate is not flat".to_owned(),
        ))
    }
}
