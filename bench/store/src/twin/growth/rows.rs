//! The rows axis of the growth sweep: the store's own commit paths over `n` rows, which no held
//! field's history reaches. One pushed mutation inserting `n` rows, each holding a held list whose
//! one item names no `_id`, which the commit names under the one its first state gives it
//! (docs/spec/fields/merge.yaml, Assigned), judged by a row's share, its comparisons among them
//! (`rows compared`); and a replicated commit inserting one row or patching one over `n` rows an
//! earlier push inserted, judged by what it touched whatever `n` is (`engine ops`, file bytes,
//! allocations); and the born push's answer, whose verdicts name its `n` held fields, judged by its
//! comparisons a field (docs/spec/fields/log.yaml, Prepared).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;

use storage::{
    ColumnDef, EmbeddedStore, Holds, IndexDef, MergeFieldDef, MergeFieldKind, Rejected,
    RemoteSettlementOutcome, RemoteSettlementWrite, RemoteVerdicts, RunEffects, RunFinish, RunPush,
    RunStart, RunWrite, SettledRows, StorageError, StoreSchema, TableDef, TablePlacement, Value,
};
use value::Object;

use super::{Meter, Probe, Sample, spend};
use crate::scale::store::{NOTES, mutate, note, open_with};

/// The share of the axis's rows the archived answer's push edits: one push's record holds at most
/// 256 commands (docs/spec/fields/kinds.yaml, Commands), so its held lists' edits stay within it at
/// `10n` while still growing tenfold.
const EDITED: usize = 10;

/// The subject the rows axis names where the other axes name a kind.
pub(super) const STORE: &str = "store";

const ROOM: storage::RunRoom = storage::RunRoom {
    read: usize::MAX,
    written: usize::MAX,
};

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
                field: "items".to_owned(),
                kind: MergeFieldKind::List,
                optional: false,
                validator: None,
                shape: Some(value::Encoded::from(&Value::Object(shape))),
                member: None,
            }],
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
            vector_indexes: Vec::new(),
            staged_vectors: Vec::new(),
            scope: None,
        })],
    }
}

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
            vector_indexes: Vec::new(),
            staged_vectors: Vec::new(),
            scope: None,
        })],
    }
}

fn push(store: &EmbeddedStore, mutation: &str) -> Result<(), StorageError> {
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
            parked: false,
        }),
    })?;
    Ok(())
}

fn finish(store: &EmbeddedStore) -> Result<i64, StorageError> {
    Ok(store
        .run()
        .finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })?
        .commit_seq)
}

/// Verdicts applying every held field the born push wrote (docs/spec/fields/log.yaml, Prepared).
struct Applied(Vec<String>);

impl RemoteVerdicts for Applied {
    fn names(&mut self) -> Vec<String> {
        self.0.clone()
    }

    fn answer(&mut self, _: &mut Holds) -> Result<(BTreeSet<String>, Vec<Rejected>), StorageError> {
        Ok((self.0.iter().cloned().collect(), Vec::new()))
    }
}

/// Each of the `n` born rows' held list granted and held, as a held page's answer leaves it.
fn granted(store: &EmbeddedStore, n: usize) -> Result<Vec<String>, StorageError> {
    let grants: Vec<_> = (0..n)
        .map(|at| {
            (
                NOTES.to_owned(),
                note(at),
                "items".to_owned(),
                "cap".to_owned(),
                1,
            )
        })
        .collect();
    store.fields().grant_all(&grants)?;
    let rows: Vec<_> = (0..n).map(|at| (NOTES.to_owned(), note(at))).collect();
    store.fields().prepare(&rows)
}

/// The answer of the push `mutation`, its verdicts naming each held list `names`, archiving each
/// row it wrote when `rows` says so (docs/spec/mutations/revisions.yaml, When).
fn answered(
    store: &EmbeddedStore,
    mutation: &str,
    names: Vec<String>,
    commit_seq: i64,
    rows: Option<SettledRows>,
) -> Result<(), StorageError> {
    store.remote().settlement().answer(
        &RemoteSettlementWrite {
            rows,
            mutation_id: mutation,
            expected_commit_seq: commit_seq,
            now_ms: 1,
            outcome: RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                dropped: Vec::new(),
                schedules: Vec::new(),
                projections: Vec::new(),
                revisions: std::sync::Arc::from(Vec::new()),
                committed_at: None,
            },
            observed: None,
        },
        &mut Applied(names),
    )?;
    Ok(())
}

/// One pushed mutation inserting `n` rows, each with a one-item list naming no `_id`.
fn inserting(store: &EmbeddedStore, n: usize) -> Result<i64, StorageError> {
    push(store, "born")?;
    for at in 0..n {
        let mut item = Object::new();
        item.insert("title", Value::String(format!("item {at}")));
        let mut row = Object::new();
        row.insert("items", Value::Array(vec![Value::Object(item)]));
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
    finish(store)
}

/// One pushed mutation appending an item to each of the `n` born rows' held lists.
fn editing(store: &EmbeddedStore, n: usize) -> Result<i64, StorageError> {
    push(store, "edited")?;
    for at in 0..n {
        let item = |title: String| {
            let mut item = Object::new();
            item.insert("title", Value::String(title));
            Value::Object(item)
        };
        let mut row = Object::new();
        row.insert(
            "items",
            Value::Array(vec![item(format!("item {at}")), item(format!("edit {at}"))]),
        );
        store.run().write(
            &RunWrite::Patch {
                table: NOTES.to_owned(),
                id: note(at),
                unset: Vec::new(),
                time: None,
                root: true,
            },
            ROOM,
            &Value::Object(row).encode(),
        )?;
    }
    finish(store)
}

/// One replicated mutation writing `write`.
fn one(store: &EmbeddedStore, mutation: &str, write: &RunWrite) -> Result<(), StorageError> {
    push(store, mutation)?;
    let mut row = Object::new();
    row.insert("text", Value::Float64(7.0));
    store
        .run()
        .write(write, ROOM, &Value::Object(row).encode())?;
    finish(store).map(drop)
}

/// The sample of `work` on `store`, taken as the operation `op` over `records` units.
fn sampled(
    meter: &mut Meter,
    at: usize,
    store: &EmbeddedStore,
    records: u64,
    work: &mut dyn FnMut() -> Result<(), StorageError>,
) -> Result<(), String> {
    let (before, compared) = (Meter::begin(), storage::COMPARED.load(Ordering::Relaxed));
    let probe = Probe::now(Some(store));
    work().map_err(|error| error.to_string())?;
    probe.add(Some(store));
    spend(&[(
        13,
        storage::COMPARED
            .load(Ordering::Relaxed)
            .saturating_sub(compared),
    )]);
    meter.end(at, before, 0, records);
    Ok(())
}

/// The born rows' push and each commit's samples at `n` rows.
pub(super) fn probe(n: usize) -> Result<BTreeMap<&'static str, Vec<Sample>>, String> {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("rows-{}", std::process::id()));
    let held = |error: StorageError| error.to_string();
    let mut meter = Meter {
        labels: vec![
            Some("born push"),
            Some("insert commit"),
            Some("patch commit"),
            Some("held answer"),
            Some("archived answer"),
        ],
        samples: BTreeMap::new(),
    };
    let store = open_with(&dir, &format!("born-{n}"), &listed()).map_err(held)?;
    let mut commit_seq = 0;
    sampled(&mut meter, 0, &store, n as u64, &mut || {
        commit_seq = inserting(&store, n)?;
        Ok(())
    })?;
    let names = granted(&store, n).map_err(held)?;
    if names.len() != n {
        return Err(format!("{} of {n} held lists held", names.len()));
    }
    let mut names = Some(names);
    sampled(&mut meter, 3, &store, n as u64, &mut || {
        answered(
            &store,
            "born",
            names.take().unwrap_or_default(),
            commit_seq,
            None,
        )
    })?;
    let mut schema = listed();
    schema.tables.push(crate::fixture::device::revisions());
    let edited = open_with(&dir, &format!("archived-{n}"), &schema).map_err(held)?;
    let edits = n / EDITED;
    let born = inserting(&edited, edits).map_err(held)?;
    let names = granted(&edited, edits).map_err(held)?;
    let commit_seq = editing(&edited, edits).map_err(held)?;
    answered(&edited, "born", names.clone(), born, None).map_err(held)?;
    let mut names = Some(names);
    let mut verdict = Some(SettledRows::Stamped {
        stamp: 0,
        refused: Vec::new(),
        archives: true,
    });
    sampled(&mut meter, 4, &edited, edits as u64, &mut || {
        answered(
            &edited,
            "edited",
            names.take().unwrap_or_default(),
            commit_seq,
            verdict.take(),
        )
    })?;
    for (at, insert) in [(1, true), (2, false)] {
        let store = open_with(&dir, &format!("commit-{n}-{insert}"), &indexed()).map_err(held)?;
        mutate(&store, "rows", n, true).map_err(held)?;
        let warm = RunWrite::Insert {
            table: NOTES.to_owned(),
            id: note(n + 1),
            root: true,
        };
        one(&store, "warm", &warm).map_err(held)?;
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
        sampled(&mut meter, at, &store, 1, &mut || {
            one(&store, "commit", &write)
        })?;
    }
    std::fs::remove_dir_all(&dir).ok();
    Ok(meter.samples)
}
