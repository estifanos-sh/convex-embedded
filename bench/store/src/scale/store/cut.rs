//! Cut schemas, migrations and resumes.

use crate::fixture::fresh;
use std::path::Path;
use storage::{
    Bound, Budget, ColValue, EmbeddedStore, Order, Plan, RemoteIdMap, RemoteSettlementOutcome,
    RunEffects, RunFinish, RunPush, RunStart, RunWrite, StorageError, StoreSchema, TableDef,
    TablePlacement, Value,
};
use storage::{MergeFieldDef, MergeFieldKind};
use value::Object;

use super::{
    NOTES, ROOM, applied, image, io, local, newer, note, notes, reopen, requeued, unanswered,
};

/// `notes` with a text field `body`, which the held store holds.
pub fn bodied() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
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
        })],
    }
}

/// The target a migration cuts `bodied`'s calls by: its rows placed on the device, or a
/// validator that requires a `rank` none of them wrote.
pub fn cutting(placed: bool) -> StoreSchema {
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
    schema.tables = vec![std::sync::Arc::new(notes)];
    schema
}

/// docs/spec/storage/migration.md, Policy: the held records the calls a migration cut wrote (each
/// typing into the row the call before it inserted), before the cut and still in their fields once
/// the cut calls settled, each call kept as a `rejected` revision; `placed`, cut by moving their
/// table to the device, else by a validator.
pub fn cut_held(dir: &Path, held: usize, placed: bool) -> Result<(u64, u64), StorageError> {
    let (_, store) = typed(dir, &format!("scale-cut-held-{held}-{placed}"), held)?;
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
    store.outbox().carry()?;
    let left = shown(&store)?;
    store.close()?;
    Ok((written, left))
}

/// docs/spec/storage/migration.md, Policy: the held records left once the calls a migration cut
/// had sent them and the target no longer holds their field as replicated text, after a reopen;
/// `placed`, the table moved to the device, else the field dropped from it and the calls cut by a
/// validator. Each sent record resumes as answered, so one left waits on a field nobody holds.
pub fn cut_sent(dir: &Path, held: usize, placed: bool) -> Result<u64, StorageError> {
    let (path, store) = typed(dir, &format!("scale-cut-sent-{held}-{placed}"), held)?;
    let (names, _) = store.fields().held(&[], |holds| {
        Ok(holds.fields.keys().cloned().collect::<Vec<_>>())
    })?;
    store.fields().held(&names, |holds| {
        for field in holds.fields.values_mut() {
            let minted = field.mint(
                usize::MAX,
                sequence::Writer([0; sequence::WRITER]),
                storage::held::Pair::default(),
            )?;
            for counter in minted {
                field.sent(counter);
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
        schema.tables = vec![std::sync::Arc::new(notes)];
        schema
    };
    cut_over(&store, &schema)?;
    store.outbox().carry()?;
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
pub fn cut_over(store: &EmbeddedStore, schema: &StoreSchema) -> Result<(), StorageError> {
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

/// A migration of `store` to `schema` in the setup's stage order, ended once `stop` of its
/// materialization's units ran (never, with `None`): the units it ran, and what its check wrote.
pub fn migrated(
    store: &EmbeddedStore,
    schema: &StoreSchema,
    stop: Option<u64>,
) -> Result<(u64, Checked), StorageError> {
    let target = storage::Target::new(schema.clone())?;
    let migration = store.migration();
    let generation = migration.prepare(schema)?.candidate_generation;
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
pub fn rows(store: &EmbeddedStore, held: usize) -> Result<Vec<String>, StorageError> {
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
        .carry()?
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
    let mut target = notes();
    target.hash = "2".repeat(64);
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

/// A `bodied` store whose `held` calls each type into the row the call before it inserted.
pub fn typed(dir: &Path, name: &str, held: usize) -> Result<(String, EmbeddedStore), StorageError> {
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
    store.migration().prepare(&bodied())?;
    store.outbox().carried()?;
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
                    time: None,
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
                    handed: None,
                    declared: Vec::new(),
                }),
            })?;
            let mut row = Object::new();
            row.insert("body", Value::String(body));
            store
                .run()
                .write(&write, ROOM, &Value::Object(row).encode())?;
            store.run().finish(RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            })?;
        }
    }
    Ok((path, store))
}

/// docs/spec/storage/outbox.md, Incompatible: whether a later version's outbox refused the open,
/// and the writes a carry queues once it is put back, each one the refusal emptied from the store.
pub fn foreign(dir: &Path, held: usize) -> Result<(bool, u64), StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-foreign-{held}"), held)?;
    store.close()?;
    drop(store);
    let (name, bytes) = newer(&path)?;
    let mut later = bytes.clone();
    later[8] = bytes[8].saturating_add(1);
    let sum = lsm::checksum(&later[..32]).to_be_bytes();
    later[32..36].copy_from_slice(&sum);
    std::fs::write(&name, &later).map_err(|error| io(&error))?;
    let refused = reopen(&path, false)
        .err()
        .is_some_and(|error| error.code() == "EMBEDDED_STORE_INCOMPATIBLE");
    std::fs::write(&name, &bytes).map_err(|error| io(&error))?;
    Ok((refused, requeued(&reopen(&path, false)?)?))
}

/// One push inserting the row `inserted` and making each of `rows` name it as `parent`: its
/// commit sequence.
fn naming(
    store: &EmbeddedStore,
    mutation: &str,
    inserted: &str,
    rows: std::ops::Range<usize>,
) -> Result<i64, StorageError> {
    let refs = crate::scale::refs::REFS;
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation.to_owned(),
            function: "refs:put".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
        }),
    })?;
    let mut row = Object::new();
    row.insert("n", Value::Float64(0.0));
    store.run().write(
        &RunWrite::Insert {
            table: refs.to_owned(),
            id: inserted.to_owned(),
            root: true,
        },
        ROOM,
        &Value::Object(row).encode(),
    )?;
    for at in rows {
        let mut row = Object::new();
        row.insert("parent", Value::String(inserted.to_owned()));
        store.run().write(
            &RunWrite::Patch {
                table: refs.to_owned(),
                id: super::convex_id(at + 1),
                unset: Vec::new(),
                time: None,
                root: true,
            },
            ROOM,
            &Value::Object(row).encode(),
        )?;
    }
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

/// The rows `by_parent` finds naming `parent`, read at the id the store files that row under, as
/// a handler handed either of its ids reaches it (docs/spec/storage/ids.md, First, Reached).
fn parented(store: &EmbeddedStore, parent: &str, most: usize) -> Result<u64, StorageError> {
    let row = value::RowId::decode(parent)
        .ok_or_else(|| StorageError::Invariant(format!("{parent} is no row id")))?;
    let parent = store.id().resolve(crate::scale::refs::REFS, row)?;
    let answer = store.doc().plan().read(&Plan {
        table: crate::scale::refs::REFS.to_owned(),
        index: Some("by_parent".to_owned()),
        bounds: Some(vec![Bound::Eq {
            value: ColValue::Text(parent.id().to_owned()),
        }]),
        order: Order::Asc,
        after: None,
        filters: Vec::new(),
        declared: Vec::new(),
        run: None,
        take: most + 1,
        page: None,
        end: None,
        budget: Budget::default(),
        hosted: 0,
    })?;
    Ok(answer.rows.len() as u64)
}

/// docs/spec/storage/ids.md, Settled, Reached, Unnamed: `3 * n` rows a page landed, the first
/// `n` then naming a row one push inserted, the next `n` a row a second push inserted and the
/// rest left as they landed, the first push settled before its page answered and the second
/// still queued, migrated through its cutover: the rows a read by the first row's hosted id does
/// not find, those a read by the second's does not find once its push settles on the cut-over
/// store, and the rows left as they landed that a read by the row each names does not find alone.
pub fn named(dir: &Path, n: usize) -> Result<(u64, u64, u64), StorageError> {
    let refs = crate::scale::refs::REFS;
    let schema = crate::scale::refs::schema();
    let store = super::notes::open_with(dir, &format!("scale-cut-named-{n}"), &schema)?;
    let rows = (0..3 * n).map(crate::scale::refs::pulled).collect();
    store
        .remote()
        .page()
        .write(crate::scale::refs::page(rows))?;
    let minted = [0, 1].map(|at| crate::fixture::minted(refs, at));
    let hosted = [1, 2].map(|at| super::convex_id(3 * n + at));
    let applied = |at: usize, clock: i64| RemoteSettlementOutcome::Applied {
        ids: vec![RemoteIdMap {
            table: refs.to_owned(),
            server_document_id: hosted[at].clone(),
            local_document_id: minted[at].clone(),
        }],
        dropped: Vec::new(),
        schedules: Vec::new(),
        projections: Vec::new(),
        revisions: std::sync::Arc::from(Vec::new()),
        committed_at: Some(clock),
    };
    let first = naming(&store, "first", &minted[0], 0..n)?;
    let second = naming(&store, "second", &minted[1], n..2 * n)?;
    super::settle(&store, "first", first, applied(0, 2))?;
    let before = parented(&store, &hosted[0], n)?;
    if before != n as u64 {
        return Err(StorageError::Invariant(format!(
            "before the migration {before} of {n} rows read by the hosted id"
        )));
    }
    let mut target = schema;
    target.hash = "1".repeat(64);
    cut_over(&store, &target)?;
    let settled = (n as u64).saturating_sub(parented(&store, &hosted[0], n)?);
    super::settle(&store, "second", second, applied(1, 3))?;
    let queued = (n as u64).saturating_sub(parented(&store, &hosted[1], n)?);
    let mut carried = 0;
    for at in 2 * n..3 * n {
        carried += u64::from(parented(&store, &super::convex_id(at), n)? != 1);
    }
    store.close()?;
    Ok((settled, queued, carried))
}
