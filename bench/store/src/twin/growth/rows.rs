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
    Archived, EmbeddedStore, Failure, Holds, IndexDef, MergeFieldDef, MergeFieldKind, Receipt,
    Rejected, Rejection, RemoteVerdicts, RunEffects, RunFinish, RunPush, RunStart, RunWrite,
    StorageError, StoreSchema, TableDef, TablePlacement, Value, WriteOutcome,
};
use value::{Object, Time, Version};

use super::{Meter, Probe, Sample, spend};
use crate::twin::open_with;

/// The share of the axis's rows the archived answer's push edits: one push's record holds at most
/// 256 commands (docs/spec/fields/kinds.yaml, Commands), so its held lists' edits stay within it at
/// `10n` while still growing tenfold.
const EDITED: usize = 10;

/// The subject the rows axis names where the other axes name a kind.
pub(super) const STORE: &str = "store";

const ROOM: storage::RunRoom = storage::RunRoom {
    read: usize::MAX,
    written: usize::MAX,
    audience: None,
};

const NOTES: &str = "notes";

fn note(at: usize) -> String {
    crate::fixture::minted(NOTES, at)
}

/// One pushed mutation inserting `n` rows.
fn mutate(store: &EmbeddedStore, mutation: &str, n: usize) -> Result<(), StorageError> {
    push(store, mutation)?;
    for at in 0..n {
        let mut row = Object::new();
        row.insert(
            "text",
            Value::Float64(f64::from(u32::try_from(at).unwrap_or(u32::MAX))),
        );
        store.writes().run().write(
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
            merge_fields: Vec::new(),
            document: None,
            indexes: vec![IndexDef {
                name: "by_text".to_owned(),
                fields: vec!["text".to_owned()],
            }],
            search_indexes: Vec::new(),
            vector_indexes: Vec::new(),
            staged_vectors: Vec::new(),
            scope: None,
        })],
    }
}

fn push(store: &EmbeddedStore, mutation: &str) -> Result<(), StorageError> {
    store.writes().run().start(RunStart {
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
            parked: false,
        }),
    })?;
    Ok(())
}

fn finish(store: &EmbeddedStore) -> Result<(), StorageError> {
    store.writes().run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

/// Verdicts applying every held field the born push wrote (docs/spec/fields/log.yaml, Prepared).
struct Applied(Vec<String>);

impl RemoteVerdicts for Applied {
    fn names(&mut self) -> Vec<String> {
        self.0.clone()
    }

    fn answer(
        &mut self,
        holds: &mut Holds,
        gone: &[(String, String)],
    ) -> Result<(BTreeSet<String>, Vec<Rejected>), StorageError> {
        let mut rejected = Vec::new();
        for name in &self.0 {
            // docs/spec/mutations/revisions.yaml, Unwritten
            let at_gone = holds.places.get(name).is_some_and(|place| {
                (gone.iter()).any(|(table, row)| *table == place.table && *row == place.row)
            });
            let Some(field) = holds.fields.get_mut(name).filter(|_| at_gone) else {
                continue;
            };
            let records: Vec<_> = (field.recorded())
                .map(|record| (record.counter, record.mutation.clone()))
                .collect();
            for (counter, mutation) in records {
                rejected.push(Rejected {
                    field: name.clone(),
                    shown: field.image(counter)?,
                    mutation_id: mutation.id,
                    time: mutation.time,
                    archived: Archived::Refused(Rejection::Rejected, None),
                });
                field.refuse(&[counter])?;
            }
        }
        Ok((self.0.iter().cloned().collect(), rejected))
    }
}

/// Each of the `n` born rows' held list prepared.
fn prepared(store: &EmbeddedStore, n: usize) -> Result<Vec<String>, StorageError> {
    let rows: Vec<_> = (0..n).map(|at| (NOTES.to_owned(), note(at))).collect();
    store.held().prepare(&rows)
}

/// The answer `outcome` of the push `mutation`, its verdicts naming each held list `names`.
fn answered(
    store: &EmbeddedStore,
    mutation: &str,
    names: Vec<String>,
    outcome: WriteOutcome,
) -> Result<(), StorageError> {
    let seq = store
        .writes()
        .seq(mutation)?
        .ok_or_else(|| StorageError::Invariant(format!("no write of {mutation} is queued")))?;
    store
        .writes()
        .answer(seq, outcome, &mut Applied(names), None, Time::ZERO)?;
    Ok(())
}

fn applied() -> WriteOutcome {
    WriteOutcome::Applied {
        at: Version::new(1),
        receipt: Receipt::default(),
    }
}

/// A refusal, which archives each row its push wrote (docs/spec/mutations/revisions.yaml, When).
const fn refused() -> WriteOutcome {
    WriteOutcome::Refused(Failure {
        rejection: Rejection::Rejected,
        reason: None,
        data: None,
    })
}

/// One pushed mutation inserting `n` rows, each with a one-item list naming no `_id`.
fn inserting(store: &EmbeddedStore, n: usize) -> Result<(), StorageError> {
    push(store, "born")?;
    for at in 0..n {
        let mut item = Object::new();
        item.insert("title", Value::String(format!("item {at}")));
        let mut row = Object::new();
        row.insert("items", Value::Array(vec![Value::Object(item)]));
        store.writes().run().write(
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
fn editing(store: &EmbeddedStore, n: usize) -> Result<(), StorageError> {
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
        store.writes().run().write(
            &RunWrite::Patch {
                table: NOTES.to_owned(),
                id: note(at),
                unset: Vec::new(),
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
        .writes()
        .run()
        .write(write, ROOM, &Value::Object(row).encode())?;
    finish(store)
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
    sampled(&mut meter, 0, &store, n as u64, &mut || {
        inserting(&store, n)
    })?;
    let names = prepared(&store, n).map_err(held)?;
    if names.len() != n {
        return Err(format!("{} of {n} held lists held", names.len()));
    }
    let mut names = Some(names);
    sampled(&mut meter, 3, &store, n as u64, &mut || {
        answered(&store, "born", names.take().unwrap_or_default(), applied())
    })?;
    let mut schema = listed();
    schema.tables.push(crate::fixture::device::revisions());
    let edited = open_with(&dir, &format!("archived-{n}"), &schema).map_err(held)?;
    let edits = n / EDITED;
    inserting(&edited, edits).map_err(held)?;
    let names = prepared(&edited, edits).map_err(held)?;
    editing(&edited, edits).map_err(held)?;
    answered(&edited, "born", names.clone(), applied()).map_err(held)?;
    let mut names = Some(names);
    sampled(&mut meter, 4, &edited, edits as u64, &mut || {
        answered(
            &edited,
            "edited",
            names.take().unwrap_or_default(),
            refused(),
        )
    })?;
    for (at, insert) in [(1, true), (2, false)] {
        let store = open_with(&dir, &format!("commit-{n}-{insert}"), &indexed()).map_err(held)?;
        mutate(&store, "rows", n).map_err(held)?;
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
