//! Cut schemas, migrations and resumes.

use crate::fixture::fresh;
use std::path::Path;
use storage::{
    AuthoritativeRow, ColumnDef, EmbeddedStore, IndexDef, Rejection, RemoteIdMap, RemoteRowTarget,
    RemoteSettlementOutcome, RunEffects, RunFinish, RunPush, RunStart, RunWrite, StorageError,
    StoreSchema, TableDef, TablePlacement, Value,
};
use storage::{MergeFieldDef, MergeFieldKind};
use value::Object;

use super::{
    NOTES, ROOM, applied, image, io, local, newer, note, notes, put, reopen, requeued, settle,
    unanswered,
};

/// `notes` with a text field `body`, which the held store holds.
pub(super) fn bodied() -> StoreSchema {
    let notes = TableDef {
        name: NOTES.to_owned(),
        placement: TablePlacement::Replicated,
        columns: Vec::new(),
        merge_fields: vec![MergeFieldDef {
            field: "body".to_owned(),
            kind: MergeFieldKind::Text,
            optional: false,
            validator: None,
            shape: None,
            member: None,
        }],
        document: None,
        indexes: Vec::new(),
        search_indexes: Vec::new(),
        vector_indexes: Vec::new(),
        staged_vectors: Vec::new(),
        scope: None,
    };
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![
            std::sync::Arc::new(notes),
            crate::fixture::device::revisions(),
        ],
    }
}

/// The target a migration cuts `bodied`'s calls by: its rows placed on the device, or a
/// validator that requires a `rank` none of them wrote.
pub(super) fn cutting(placed: bool) -> StoreSchema {
    if placed {
        return local();
    }
    let mut schema = bodied();
    schema.hash = "1".repeat(64);
    let rank = Value::Object(Object::from([
        (
            "fieldType".to_owned(),
            Value::Object(Object::from([(
                "type".to_owned(),
                Value::String("string".to_owned()),
            )])),
        ),
        ("optional".to_owned(), Value::Boolean(false)),
    ]));
    let document = Value::Object(Object::from([
        ("type".to_owned(), Value::String("object".to_owned())),
        (
            "value".to_owned(),
            Value::Object(Object::from([("rank".to_owned(), rank)])),
        ),
    ]));
    let mut notes = (*schema.tables[0]).clone();
    notes.document = Some(storage::json::text(&document));
    schema.tables[0] = std::sync::Arc::new(notes);
    schema
}

/// docs/spec/storage/migration.md, Policy: the held records the calls a migration cut wrote (each
/// typing into the row the call before it inserted), before the cut and still in their fields once
/// the cut calls settled, each call kept as a `rejected` revision; `placed`, cut by moving their
/// table to the device, else by a validator.
pub fn cut_held(dir: &Path, held: usize, placed: bool) -> Result<(u64, u64), StorageError> {
    let name = format!("scale-cut-held-{held}-{placed}");
    let (_, store, _) = typed(dir, &name, held, &bodied())?;
    let shown = |store: &EmbeddedStore| -> Result<u64, StorageError> {
        let (shown, _) = store.fields().held(&[], |holds| {
            Ok(holds
                .fields
                .values()
                .flat_map(storage::held::Field::recorded)
                .filter(|record| record.mutation.id.starts_with("held"))
                .count() as u64)
        })?;
        Ok(shown)
    };
    let written = shown(&store)?;
    let schema = cutting(placed);
    cut_over(&store, &schema)?;
    store.outbox().carry(&[], &[])?;
    let left = shown(&store)?;
    store.close()?;
    Ok((written, left))
}

/// docs/spec/storage/migration.md, Policy: the held records left once the calls a migration cut
/// had sent them and the target no longer holds their field as replicated text, after a reopen;
/// `placed`, the table moved to the device, else the field dropped from it and the calls cut by a
/// validator. Each sent record resumes as answered, so one left waits on a field nobody holds.
pub fn cut_sent(dir: &Path, held: usize, placed: bool) -> Result<u64, StorageError> {
    let name = format!("scale-cut-sent-{held}-{placed}");
    let (path, store, _) = typed(dir, &name, held, &bodied())?;
    let (names, _) = store.fields().held(&[], |holds| {
        Ok(holds.fields.keys().cloned().collect::<Vec<_>>())
    })?;
    store.fields().held(&names, |holds| {
        for field in holds.fields.values_mut() {
            let minted = field.mint(
                i64::MIN,
                usize::MAX,
                sequence::Writer([0; sequence::WRITER]),
                storage::held::Pair::default(),
            )?;
            for counter in minted {
                field.sent(counter, counter);
            }
        }
        Ok(())
    })?;
    let schema = if placed {
        local()
    } else {
        let mut schema = cutting(false);
        let mut notes = (*schema.tables[0]).clone();
        notes.merge_fields.clear();
        schema.tables[0] = std::sync::Arc::new(notes);
        schema
    };
    cut_over(&store, &schema)?;
    store.outbox().carry(&[], &[])?;
    store.close()?;
    let store = reopen(&path, false)?;
    let (left, _) = store.fields().held(&[], |holds| {
        Ok(holds
            .fields
            .values()
            .map(|field| field.recorded().count() as u64)
            .sum::<u64>())
    })?;
    store.close()?;
    Ok(left)
}

/// A migration of `store` to `schema`, through its cutover.
pub(super) fn cut_over(store: &EmbeddedStore, schema: &StoreSchema) -> Result<(), StorageError> {
    let target = storage::Target::new(schema.clone())?;
    let migration = store.migration();
    let generation = migration.prepare(schema)?.candidate_generation;
    while !migration.copy().step(generation)?.done {}
    while !migration.policy().step(&target, generation)?.done {}
    migration.finalize(schema, generation)?;
    migration.bind(schema, generation)?;
    while !migration.materialize().step(generation)?.done {}
    while !migration.check(&target, generation)?.done {}
    migration.unbind()?;
    migration.cutover(schema, generation)
}

/// What a migration's check pages wrote, besides reading: the store's log bytes and writes, and
/// the pages.
#[derive(Default)]
pub struct Checked {
    pub pages: u64,
    pub bytes: u64,
    pub writes: u64,
}

/// The generation a preparation of `store` for `schema` answers, each stale candidate it names
/// deleted first, as the setup deletes it.
fn prepared(store: &EmbeddedStore, schema: &StoreSchema) -> Result<i64, StorageError> {
    let migration = store.migration();
    loop {
        let candidate = migration.prepare(schema)?;
        let Some(stale) = candidate.cleanup_generation else {
            return Ok(candidate.candidate_generation);
        };
        while !migration.delete().step(stale)?.done {}
    }
}

/// [`notes`] with an index more, which no upgrade installs without a copy
/// (docs/spec/storage/migration.md, Widened).
fn indexed() -> StoreSchema {
    let mut schema = notes();
    schema.hash = "2".repeat(64);
    for table in &mut schema.tables {
        if table.name == NOTES {
            let table = std::sync::Arc::make_mut(table);
            table.columns.push(ColumnDef {
                name: "text".to_owned(),
                field: Some("text".to_owned()),
            });
            table.indexes.push(IndexDef {
                name: "by_text".to_owned(),
                fields: vec!["text".to_owned()],
                columns: None,
            });
        }
    }
    schema
}

/// Where an upgrade ends before its cutover.
#[derive(Clone, Copy)]
pub enum Upgrade {
    Copied,
    Bound,
    Materialized,
}

/// docs/spec/storage/migration.md, Units: a store of `held` queued inserts whose upgrade ends at
/// `end`, reopened on its own schema, where `held` more calls each insert a row, and upgraded
/// again: the rows it lacks of both, and how far its queued calls are from one each.
pub fn downgraded(dir: &Path, held: usize, end: Upgrade) -> Result<(u64, u64), StorageError> {
    let label = match end {
        Upgrade::Copied => "copied",
        Upgrade::Bound => "bound",
        Upgrade::Materialized => "materialized",
    };
    let (path, store, _) = unanswered(dir, &format!("scale-downgraded-{held}-{label}"), held)?;
    let target = indexed();
    match end {
        Upgrade::Copied => {
            let generation = prepared(&store, &target)?;
            while !store.migration().copy().step(generation)?.done {}
        }
        Upgrade::Bound => {
            migrated(&store, &target, Some(0))?;
        }
        Upgrade::Materialized => {
            migrated(&store, &target, Some(1))?;
        }
    }
    store.close()?;
    drop(store);
    let store = reopen(&path, false)?;
    prepared(&store, &notes())?;
    for at in held..2 * held {
        put(&store, &format!("late{at}"), at)?;
    }
    store.close()?;
    drop(store);
    let store = reopen(&path, false)?;
    migrated(&store, &target, None)?;
    let mut lost = 0;
    for at in 0..2 * held {
        lost += u64::from(store.doc().image(NOTES, &note(at))?.is_none());
    }
    let queued = u64::try_from(store.remote().pending().queued()?.count).unwrap_or_default();
    store.close()?;
    Ok((lost, (2 * held as u64).abs_diff(queued)))
}

/// How a row's first unsent write settled, its second still unsent.
#[derive(Clone, Copy)]
pub enum First {
    /// Applied, its answer naming the row's hosted id alone.
    Named,
    /// Applied, its answer carrying the row.
    Landed,
    Refused,
}

/// The row `at` of [`typed`] as its insert landed.
fn landed(at: usize) -> AuthoritativeRow {
    let mut row = Object::new();
    row.insert("_creationTime", Value::Float64(1.0));
    row.insert("body", Value::String(String::new()));
    AuthoritativeRow {
        pairs: storage::Packed::default(),
        table: NOTES.to_owned(),
        local_document_id: Some(note(at)),
        server_document_id: super::convex_id(at),
        plain_hash: "h1".to_owned(),
        row: Some(value::Shared::from(&Value::Object(row))),
        logical_clock: Some(1),
        received_time: 1,
    }
}

/// docs/spec/storage/outbox.md, Hidden: `held` rows each inserted by one unsent call and written by
/// the next, the first settled as `first`, then upgraded: the rows the upgrade changed. `Landed` is
/// a control: its row outlives a head the settle cleared, by the base that landed.
pub fn partly(dir: &Path, held: usize, first: First) -> Result<u64, StorageError> {
    let label = match first {
        First::Named => "named",
        First::Landed => "landed",
        First::Refused => "refused",
    };
    let name = format!("scale-partly-{held}-{label}");
    let (_, store, seqs) = typed(dir, &name, held, &notes())?;
    for (at, seq) in seqs.into_iter().enumerate() {
        let ids = vec![RemoteIdMap {
            table: NOTES.to_owned(),
            server_document_id: super::convex_id(at),
            local_document_id: note(at),
        }];
        let outcome = match first {
            First::Named | First::Landed => RemoteSettlementOutcome::Applied {
                ids,
                dropped: Vec::new(),
                schedules: Vec::new(),
                projections: if matches!(first, First::Landed) {
                    vec![landed(at)]
                } else {
                    Vec::new()
                },
                revisions: std::sync::Arc::from(Vec::new()),
                committed_at: Some(1),
            },
            First::Refused => RemoteSettlementOutcome::Rejected {
                rejection: Rejection::Rejected,
                schedules: Vec::new(),
                targets: vec![RemoteRowTarget {
                    table: NOTES,
                    local_document_id: note(at).into(),
                    retain: false,
                }],
                projections: Vec::new(),
            },
        };
        settle(&store, &format!("seed{at}"), seq, outcome)?;
    }
    let images = |store: &EmbeddedStore| {
        (0..held)
            .map(|at| store.doc().image(NOTES, &note(at)))
            .collect::<Result<Vec<_>, _>>()
    };
    let before = images(&store)?;
    let typed = (before.iter().enumerate()).all(|(at, row)| {
        matches!(row, Some(Value::Object(row))
            if row.get("body") == Some(&Value::String(format!("typed {at}"))))
    });
    if !typed {
        return Err(StorageError::Invariant(
            "a row's second write went with its first".to_owned(),
        ));
    }
    let target = indexed();
    migrated(&store, &target, None)?;
    let after = images(&store)?;
    store.close()?;
    Ok((before.iter().zip(&after))
        .filter(|(before, after)| before != after)
        .count() as u64)
}

/// What became of the upgrade a store opened into after a crash while it sent.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Crashed {
    /// It copied the crashed store, and finished.
    Upgraded,
    /// As `Upgraded`, given up, and the store opened on its own schema.
    Refused,
    /// The instance that crashed had copied the store, and the next one, its writer taken, resumed
    /// that candidate and finished.
    Resumed,
}

/// docs/spec/storage/durability.md, Marker, Edges; docs/spec/sync/reclaim.yaml, Fresh: a store of
/// `held` queued inserts that crashed while it sent, then opened into an upgrade, its host's edge
/// or its close and reopen falling after the copy, the binding and a materialization unit in turn:
/// the stores that went on under the crashed instance's writer.
pub fn edged(dir: &Path, held: usize, crashed: Crashed) -> Result<u64, StorageError> {
    let target = indexed();
    let copied = |store: &EmbeddedStore| -> Result<(), StorageError> {
        let generation = prepared(store, &target)?;
        while !store.migration().copy().step(generation)?.done {}
        Ok(())
    };
    let mut kept = 0;
    for (at, (stop, closes)) in [None, Some(0), Some(1)]
        .into_iter()
        .flat_map(|stop| [(stop, false), (stop, true)])
        .enumerate()
    {
        let name = format!("scale-edged-{held}-{}-{at}", crashed as u8);
        let (path, store, _) = unanswered(dir, &name, held)?;
        store.replica().arm()?;
        if crashed == Crashed::Resumed {
            copied(&store)?;
        }
        store.replica().fence()?;
        let writer = store.replica().id()?;
        let copy = fresh(dir, &format!("{name}-crashed"));
        image(&path, &copy)?;
        store.close()?;
        let mut store = reopen(&copy, false)?;
        if crashed == Crashed::Resumed {
            store.identity().write("identity", None, None)?;
        }
        if stop.is_some() {
            migrated(&store, &target, stop)?;
        } else {
            copied(&store)?;
        }
        if closes {
            store.close()?;
            drop(store);
            store = reopen(&copy, false)?;
        } else {
            store.replica().edge()?;
        }
        if crashed == Crashed::Refused {
            if !closes {
                store.migration().abandon()?;
            }
            prepared(&store, &notes())?;
        } else {
            if stop.is_some() && !closes {
                store.migration().unbind()?;
            }
            migrated(&store, &target, None)?;
        }
        store.replica().own()?;
        let retired = store.replica().retired()?;
        kept += u64::from(retired.iter().all(|(replica, _)| replica.id != writer));
        store.close()?;
    }
    Ok(kept)
}

/// A migration of `store` to `schema` in the setup's stage order, ended once `stop` of its
/// materialization's units ran (never, with `None`): the units it ran, and what its check wrote.
pub(super) fn migrated(
    store: &EmbeddedStore,
    schema: &StoreSchema,
    stop: Option<u64>,
) -> Result<(u64, Checked), StorageError> {
    let target = storage::Target::new(schema.clone())?;
    let migration = store.migration();
    let generation = prepared(store, schema)?;
    while !migration.copy().step(generation)?.done {}
    while !migration.policy().step(&target, generation)?.done {}
    migration.finalize(schema, generation)?;
    migration.bind(schema, generation)?;
    let mut units = 0;
    loop {
        if stop == Some(units) {
            return Ok((units, Checked::default()));
        }
        units += 1;
        if migration.materialize().step(generation)?.done {
            break;
        }
    }
    let log = lsm::counted::Class::Log as usize;
    let before = storage::FILES.read()[log];
    let mut checked = Checked::default();
    loop {
        checked.pages += 1;
        if migration.check(&target, generation)?.done {
            break;
        }
    }
    let written = storage::FILES.read()[log].since(before);
    checked.bytes = written.bytes;
    checked.writes = written.writes;
    migration.unbind()?;
    migration.cutover(schema, generation)?;
    Ok((units, checked))
}

/// Every row of the `held` notes as the store holds it: its document, its head, whether the
/// device changed it, and what is queued and carried.
pub(super) fn rows(store: &EmbeddedStore, held: usize) -> Result<Vec<String>, StorageError> {
    let mut rows = Vec::with_capacity(held + 2);
    for at in 0..held {
        let id = note(at);
        rows.push(format!(
            "{at} {:?} {:?} {}",
            store.doc().image(NOTES, &id)?,
            store.remote().doc().read(NOTES, &id)?,
            store.remote().doc().changed(NOTES, &id)?
        ));
    }
    rows.push(format!(
        "{:?} {} {}",
        store.remote().pending().read()?,
        store.remote().pending().queued()?.count,
        store.doc().count().read(NOTES)?
    ));
    let mut carried: Vec<String> = store
        .outbox()
        .carry(&[], &[])?
        .replays
        .into_iter()
        .map(|call| call.id)
        .collect();
    carried.sort_unstable();
    rows.push(carried.join(","));
    Ok(rows)
}

/// docs/spec/storage/migration.md, Units: a store of `held` queued pushes, half of them
/// answered, migrated whole, and migrated again ended after each of its materialization's units,
/// closed and reopened, then resumed from the candidate as a reopened setup resumes it: the
/// resumed stores whose rows differ from the whole one's in any row, the materialization's units,
/// and what the whole migration's check wrote.
pub fn resumed(dir: &Path, held: usize) -> Result<(u64, u64, Checked), StorageError> {
    let (path, store, seqs) = unanswered(dir, &format!("scale-resumed-{held}"), held)?;
    for (at, seq) in seqs.into_iter().enumerate().take(held / 2) {
        applied(&store, &format!("held{at}"), seq)?;
    }
    store.close()?;
    drop(store);
    let target = indexed();
    let whole = fresh(dir, &format!("scale-resumed-{held}-whole"));
    image(&path, &whole)?;
    let store = reopen(&whole, false)?;
    let (units, checked) = migrated(&store, &target, None)?;
    let expected = rows(&store, held)?;
    store.close()?;
    drop(store);
    let mut differ = 0;
    for end in 0..units {
        let copy = fresh(dir, &format!("scale-resumed-{held}-{end}"));
        image(&path, &copy)?;
        let store = reopen(&copy, false)?;
        migrated(&store, &target, Some(end))?;
        store.close()?;
        drop(store);
        let store = reopen(&copy, false)?;
        migrated(&store, &target, None)?;
        differ += u64::from(rows(&store, held)? != expected);
        store.close()?;
    }
    Ok((differ, units, checked))
}

/// A store of `schema` whose `held` calls each type into the row the call before it inserted, and
/// the commit of each insert.
pub(super) fn typed(
    dir: &Path,
    name: &str,
    held: usize,
    schema: &StoreSchema,
) -> Result<(String, EmbeddedStore, Vec<i64>), StorageError> {
    let path = fresh(dir, name);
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
    store.outbox().carried()?;
    let mut seqs = Vec::with_capacity(held);
    for at in 0..held {
        for (mutation, write, body) in [
            (
                format!("seed{at}"),
                RunWrite::Insert {
                    table: NOTES.to_owned(),
                    id: note(at),
                    root: true,
                },
                String::new(),
            ),
            (
                format!("held{at}"),
                RunWrite::Patch {
                    table: NOTES.to_owned(),
                    id: note(at),
                    unset: Vec::new(),
                    root: true,
                },
                format!("typed {at}"),
            ),
        ] {
            store.run().start(RunStart {
                device: false,
                args: Some(Value::Object(Object::new())),
                call: None,
                push: Some(RunPush {
                    mutation_id: mutation,
                    function: "notes:put".to_owned(),
                    id_paths: Vec::new(),
                    schema_hash: "0".repeat(64),
                    module_graph_hash: "0".repeat(64),
                    handed: storage::Handed::Unnamed,
                    declared: Vec::new(),
                    parked: false,
                }),
            })?;
            let mut row = Object::new();
            row.insert("body", Value::String(body));
            store
                .run()
                .write(&write, ROOM, &Value::Object(row).encode())?;
            let finished = store.run().finish(RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            })?;
            if matches!(write, RunWrite::Insert { .. }) {
                seqs.push(finished.commit_seq);
            }
        }
    }
    Ok((path, store, seqs))
}

/// docs/spec/storage/outbox.md, Frozen: whether the open of a store whose outbox's header copies
/// both name a later format serves, emptied, and the writes the emptied store's carry queues:
/// none, the outbox emptied with the store.
pub fn foreign(dir: &Path, held: usize) -> Result<(bool, u64), StorageError> {
    const COPY: usize = 16 * 1024;
    let (path, store, _) = unanswered(dir, &format!("scale-foreign-{held}"), held)?;
    store.close()?;
    drop(store);
    let (name, mut bytes) = newer(&path)?;
    for at in [0, COPY] {
        let header = bytes.get_mut(at..at + 36).ok_or_else(|| {
            StorageError::Invariant("the file of calls lacks a header copy".to_owned())
        })?;
        header[8] = header[8].saturating_add(1);
        let sum = lsm::checksum(&header[..32]).to_be_bytes();
        header[32..].copy_from_slice(&sum);
    }
    std::fs::write(&name, &bytes).map_err(|error| io(&error))?;
    let store = reopen(&path, false)?;
    Ok((store.emptied(), requeued(&store)?))
}
