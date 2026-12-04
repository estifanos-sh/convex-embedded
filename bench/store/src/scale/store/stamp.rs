//! docs/spec/sync/peers.yaml, Stamp: what the own frames that waited on their gate cost as a send
//! stamps them, what a send that finds the gate shut costs, and what a link's open reads of the
//! own frames it holds, which no forwarded frame's barrier reads again. The refiled case settles
//! the push that inserted the frames' rows first, under hosted ids, and refuses the chunk reads the
//! driver names under them: the gate names each field where the store files it
//! (docs/spec/storage/ids.md, Settled), so the refusal opens it and a send stamps every frame.

use std::path::Path;
use storage::{
    EmbeddedStore, MergeFieldDef, MergeFieldKind, RemoteIdMapping, RemoteSettlementOutcome,
    RunEffects, RunFinish, RunPush, RunStart, RunWrite, StorageError, StoreSchema, TableDef,
    TablePlacement, Value,
};
use value::Object;

use super::notes::{Cost, NOTES, hosted, note, open_with, settle};
use super::{ROOM, number};

const COUNT: &str = "count";

/// `notes` with a counted field `count`, a held field of a kind other than a text, which gates its
/// frames.
fn counted() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: NOTES.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: vec![MergeFieldDef {
                field: COUNT.to_owned(),
                kind: MergeFieldKind::Count,
                optional: false,
                validator: None,
                shape: None,
                member: None,
            }],
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
        })],
    }
}

/// One pushed mutation `mutation` writing `count` as `value` in each of `writes`, and its commit
/// sequence.
fn mutate(
    store: &EmbeddedStore,
    mutation: &str,
    writes: &[RunWrite],
    value: usize,
) -> Result<i64, StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation.to_owned(),
            function: "notes:count".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
        }),
    })?;
    for write in writes {
        let mut row = Object::new();
        row.insert(COUNT, number(value));
        store
            .run()
            .write(write, ROOM, &Value::Object(row).encode())?;
    }
    let finished = store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(finished.commit_seq)
}

/// A store with a session open whose `n` own frames each patched the count of a row of its own,
/// unregistered, so every one waits on its gate.
fn waiting(dir: &Path, label: &str, n: usize) -> Result<(EmbeddedStore, i64), StorageError> {
    let store = open_with(dir, &format!("scale-{label}-{n}"), &counted())?;
    let inserts: Vec<RunWrite> = (0..n)
        .map(|at| RunWrite::Insert {
            table: NOTES.to_owned(),
            id: note(at),
            root: true,
        })
        .collect();
    let rows = mutate(&store, "rows", &inserts, 0)?;
    store.session().open(1)?;
    for at in 0..n {
        let patch = RunWrite::Patch {
            table: NOTES.to_owned(),
            id: note(at),
            unset: Vec::new(),
            time: None,
            root: true,
        };
        mutate(&store, &format!("count{at}"), &[patch], 1)?;
    }
    Ok((store, rows))
}

/// What stamping `n` waiting frames cost, and what one send that found the gate shut cost, each as
/// `(cost, [point reads, writes, scans])`.
type Counted = (Cost, [u64; 3]);

fn stamped(dir: &Path, n: usize) -> Result<(Counted, Counted, Counted), StorageError> {
    let (store, _) = waiting(dir, "stamp", n)?;
    let held = counted_work(&store, &mut |store| {
        if store.session().sent()?.is_some() {
            return Err(StorageError::Invariant(
                "a waiting frame read as one that holds its stamp".to_owned(),
            ));
        }
        Ok(())
    })?;
    let shut = counted_work(&store, &mut |store| {
        if store.session().stamped(storage::Turn::MAX, false)? {
            return Err(StorageError::Invariant(
                "an unregistered store's waiting frame went to a link".to_owned(),
            ));
        }
        Ok(())
    })?;
    let stamping = counted_work(&store, &mut |store| {
        if !store.session().stamped(storage::Turn::MAX, true)? {
            return Err(StorageError::Invariant(
                "the registering push left a frame waiting".to_owned(),
            ));
        }
        Ok(())
    })?;
    if !store.session().gate()?.is_empty() {
        return Err(StorageError::Invariant(
            "a frame still waits after the registering push".to_owned(),
        ));
    }
    Ok((stamping, shut, held))
}

/// docs/spec/storage/ids.md, Settled: the frames of `waiting`, their rows' insert then settled
/// under hosted ids, the store registered at that answer and the chunk read of each frame's field
/// refused under the name its hosted id gives it, as the driver names it: what the send that opens
/// the gate costs, a frame's share, as `(cost, [point reads, writes, scans])`.
fn refiled(dir: &Path, n: usize) -> Result<Counted, StorageError> {
    let (store, rows) = waiting(dir, "stamp-refiled", n)?;
    let ids = (0..n)
        .map(|at| RemoteIdMapping {
            table: NOTES.to_owned(),
            server_document_id: hosted(at),
            local_document_id: note(at),
        })
        .collect();
    settle(
        &store,
        "rows",
        rows,
        RemoteSettlementOutcome::Applied {
            ids,
            dropped: Vec::new(),
            schedules: Vec::new(),
            projections: Vec::new(),
            revisions: std::sync::Arc::from(Vec::new()),
            committed_at: None,
        },
    )?;
    store.session().registered(1)?;
    let names: Vec<String> = (0..n)
        .map(|at| storage::reference(NOTES, &hosted(at), COUNT))
        .collect();
    store
        .session()
        .refused(1, &mut names.iter().map(String::as_str))?;
    let shut = store.session().gate()?;
    if !shut.is_empty() {
        return Err(StorageError::Invariant(format!(
            "a refiled frame's gate waits on {} fields the driver names nowhere",
            shut.len()
        )));
    }
    counted_work(&store, &mut |store| {
        if !store.session().stamped(storage::Turn::MAX, false)? {
            return Err(StorageError::Invariant(
                "a refiled frame waits on a gate its refused read opened".to_owned(),
            ));
        }
        Ok(())
    })
}

fn counted_work(
    store: &EmbeddedStore,
    work: &mut dyn FnMut(&EmbeddedStore) -> Result<(), StorageError>,
) -> Result<Counted, StorageError> {
    let mut cost = Cost::default();
    let touched = storage::operated(&mut || {
        cost = Cost::of(store, &mut *work)?;
        Ok(())
    })?;
    let mut counts = [0; 3];
    for each in touched.values() {
        for (total, count) in counts.iter_mut().zip(each) {
            *total += count;
        }
    }
    Ok((cost, counts))
}

/// docs/spec/sync/peers.yaml, Stamp: the registering push stamping `n` and `10n` waiting frames,
/// a frame's share, and a link's send that finds the first waiting frame's gate shut.
pub fn stamps(dir: &Path) -> Result<bool, StorageError> {
    let (n, m) = (100, 1_000);
    let ((small, small_shut, small_held), (large, large_shut, large_held)) =
        (stamped(dir, n)?, stamped(dir, m)?);
    let (frames, frames_m) = (n as u64, m as u64);
    let per = |(cost, counts): Counted, frames: u64| {
        (cost.per(frames), counts.map(|count| count / frames))
    };
    let ((at, ops), (at_m, ops_m)) = (per(small, frames), per(large, frames_m));
    let mut flat = true;
    for (unit, a, b) in [
        ("point reads a frame stamped", ops[0], ops_m[0]),
        ("writes a frame stamped", ops[1], ops_m[1]),
        ("scans a frame stamped", ops[2], ops_m[2]),
        ("allocations a frame stamped", at.blocks, at_m.blocks),
        (
            "bytes allocated a frame stamped",
            at.allocated,
            at_m.allocated,
        ),
        ("file bytes a frame stamped", at.written, at_m.written),
    ] {
        flat &= super::super::flat("E3", "restamp", unit, n as u64, a, b);
    }
    let (refiled_n, refiled_m) = (refiled(dir, n)?, refiled(dir, m)?);
    let ((opened, opened_ops), (opened_m, opened_ops_m)) =
        (per(refiled_n, frames), per(refiled_m, frames_m));
    for (unit, a, b) in [
        (
            "point reads a frame stamped",
            opened_ops[0],
            opened_ops_m[0],
        ),
        ("writes a frame stamped", opened_ops[1], opened_ops_m[1]),
        ("scans a frame stamped", opened_ops[2], opened_ops_m[2]),
        (
            "allocations a frame stamped",
            opened.blocks,
            opened_m.blocks,
        ),
    ] {
        flat &= super::super::flat("E3", "refiled restamp", unit, n as u64, a, b);
    }
    let ((shut, shut_ops), (shut_m, shut_ops_m)) = (small_shut, large_shut);
    for (unit, a, b) in [
        ("point reads a send", shut_ops[0], shut_ops_m[0]),
        ("writes a send", shut_ops[1], shut_ops_m[1]),
        ("scans a send", shut_ops[2], shut_ops_m[2]),
        ("allocations a send", shut.blocks, shut_m.blocks),
    ] {
        flat &= super::super::flat("E3", "send at a shut gate", unit, n as u64, a, b);
    }
    let ((held, held_ops), (held_m, held_ops_m)) = (small_held, large_held);
    for (unit, a, b) in [
        ("point reads a link open", held_ops[0], held_ops_m[0]),
        ("scans a link open", held_ops[2], held_ops_m[2]),
        ("allocations a link open", held.blocks, held_m.blocks),
    ] {
        flat &= super::super::flat("E3", "own frames a link holds", unit, n as u64, a, b);
    }
    println!(
        "{}",
        serde_json::json!({
            "table": "E3 restamp",
            "n": [n, m],
            "stampedReads": [small.1[0], large.1[0]],
            "stampedWrites": [small.1[1], large.1[1]],
            "stampedScans": [small.1[2], large.1[2]],
            "stampedAllocated": [small.0.allocated, large.0.allocated],
            "stampedBlocks": [small.0.blocks, large.0.blocks],
            "stampedFileBytes": [small.0.written, large.0.written],
            "shutReads": [shut_ops[0], shut_ops_m[0]],
            "shutWrites": [shut_ops[1], shut_ops_m[1]],
            "shutScans": [shut_ops[2], shut_ops_m[2]],
            "shutBlocks": [shut.blocks, shut_m.blocks],
            "heldReads": [held_ops[0], held_ops_m[0]],
            "heldScans": [held_ops[2], held_ops_m[2]],
            "heldBlocks": [held.blocks, held_m.blocks],
            "refiledReads": [refiled_n.1[0], refiled_m.1[0]],
            "refiledWrites": [refiled_n.1[1], refiled_m.1[1]],
            "refiledBlocks": [refiled_n.0.blocks, refiled_m.0.blocks],
        })
    );
    Ok(flat)
}

/// `bench-store scale stamp`: the restamp gates alone.
pub fn run(dir: &Path) -> Result<(), StorageError> {
    if stamps(dir)? {
        Ok(())
    } else {
        Err(StorageError::Invariant(
            "a restamp gate is not flat".to_owned(),
        ))
    }
}
