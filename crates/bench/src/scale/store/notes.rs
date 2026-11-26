//! The notes schema: settles, unions, rewrites, holdings, queues and uploads.

use crate::HEAP;
use crate::fixture::device::{TABLE, schema};
use crate::fixture::fresh;
use std::path::Path;
use storage::{
    AuthoritativeRow, EmbeddedStore, FileStoreInput, Membership, Rejection, RemoteMember,
    RemotePageWrite, RemoteRowTarget, RemoteSettlementOutcome, RemoteSettlementWrite, ResultEntry,
    ResultRow, RunEffects, RunFinish, RunPush, RunStart, RunWrite, StorageError, StoreSchema,
    TableDef, TablePlacement, Value,
};
use storage::{
    SCHEDULED_JOB_RETENTION_MS, ScheduledFunctionKind, ScheduledJob, ScheduledState,
    UploadLeaseWrite, UploadPlace,
};
use value::Object;

use super::{
    ITEMS, ROOM, Staged, insert, item, items, nested, nested_rewrite, number, stage, staged, start,
};

pub(super) const NOTES: &str = "notes";

/// A replicated table of rows, whose pushes the store queues.
pub(in super::super) fn notes() -> StoreSchema {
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
        })],
    }
}

pub(super) fn note(at: usize) -> String {
    crate::fixture::minted(NOTES, at)
}

pub(super) fn hosted(at: usize) -> String {
    format!("{at:032x}")
}

/// The commit sequence of a replicated mutation `mutation` that wrote `rows` rows, inserting them
/// or patching those a push before it inserted.
pub(super) fn mutate(
    store: &EmbeddedStore,
    mutation: &str,
    rows: usize,
    insert: bool,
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
        mutation_id: mutation.to_owned(),
        expected_commit_seq: commit_seq,
        now_ms: 1,
        outcome,
        observed: None,
    })?;
    Ok(())
}

pub(super) fn open_notes(dir: &Path, label: &str) -> Result<EmbeddedStore, StorageError> {
    open_with(dir, label, &notes())
}

pub(super) fn open_with(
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

/// The allocations to refuse a push of `n` inserted rows that a later push patched, so each row
/// archives from the refused push's queued after-image.
pub(super) fn settled(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let store = open_notes(dir, &format!("scale-settle-k-{n}"))?;
    let seq = mutate(&store, "first", n, true)?;
    mutate(&store, "second", n, false)?;
    let targets = (0..n)
        .map(|at| RemoteRowTarget {
            table: NOTES.to_owned(),
            local_document_id: note(at),
            retain: true,
        })
        .collect();
    let (usage, refused) = HEAP.measure(|| {
        settle(
            &store,
            "first",
            seq,
            RemoteSettlementOutcome::Rejected {
                rejection: Rejection::Rejected,
                schedules: Vec::new(),
                targets,
                projections: Vec::new(),
            },
        )
    });
    refused?;
    Ok(usage.blocks)
}

/// A keystroke-sized title: the same length whichever keystroke wrote it.
pub(super) fn title(at: usize) -> Value {
    Value::String(format!("title {at:026}"))
}

pub(in super::super) fn held(store: &EmbeddedStore) -> Result<u64, StorageError> {
    Ok(store
        .maintenance()
        .tally()?
        .iter()
        .map(|(_, _, keys, values)| keys + values)
        .sum())
}

pub(super) const KNOWN: usize = 16;

pub(super) fn pulled(at: usize, fields: usize) -> AuthoritativeRow {
    let mut row = Object::new();
    row.insert("_id", Value::String(hosted(at)));
    row.insert("_creationTime", Value::Float64(1.0));
    for field in 0..fields {
        row.insert(format!("f{field}"), number(field));
    }
    AuthoritativeRow {
        table: NOTES.to_owned(),
        local_document_id: None,
        server_document_id: hosted(at),
        plain_hash: "h".to_owned(),
        row: Some(Value::Object(row)),
        logical_clock: Some(1),
        received_time: 1,
    }
}

/// The allocations of a settlement that answers `KNOWN` rows of `fields` fields as the replica
/// already holds them from a pull.
pub(super) fn known(dir: &Path, fields: usize) -> Result<u64, StorageError> {
    let store = open_notes(dir, &format!("scale-pull-known-{fields}"))?;
    let rows = (1..=KNOWN).map(|at| pulled(at, fields)).collect::<Vec<_>>();
    store.remote().page().write(RemotePageWrite {
        withheld: Vec::new(),
        subscription: "s".to_owned(),
        members: Membership::Whole(
            rows.iter()
                .map(|row| RemoteMember {
                    table: NOTES.to_owned(),
                    server_document_id: row.server_document_id.clone(),
                })
                .collect(),
        ),
        projections: rows.clone(),
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
    })?;
    let seq = mutate(&store, "only", 1, true)?;
    let (usage, answered) = HEAP.measure(|| {
        settle(
            &store,
            "only",
            seq,
            RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                dropped: Vec::new(),
                schedules: Vec::new(),
                projections: rows,
                revisions: std::sync::Arc::from(Vec::new()),
                committed_at: None,
            },
        )
    });
    answered?;
    Ok(usage.blocks)
}

pub(super) fn union_field(name: &str) -> (String, Value) {
    let kind = |kind: &str| {
        let mut member = Object::new();
        member.insert("type", Value::String(kind.to_owned()));
        if kind == "id" {
            member.insert("tableName", Value::String(NOTES.to_owned()));
        }
        Value::Object(member)
    };
    let mut union = Object::new();
    union.insert("type", Value::String("union".to_owned()));
    union.insert("value", Value::Array(vec![kind("id"), kind("string")]));
    let mut field = Object::new();
    field.insert("fieldType", Value::Object(union));
    field.insert("optional", Value::Boolean(false));
    (name.to_owned(), Value::Object(field))
}

/// The values a pulled row's `v.union(v.id(notes), v.string())` fields get wrong across `n` rows:
/// any not landing as the deployment wrote it, an id of a row the device does not hold, a string
/// with a hosted id's shape that is no id (one letter no id holds), or a text of the id alphabet
/// whose checksum fails.
pub(super) fn unions(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let store = open_notes(dir, &format!("scale-pull-union-{n}"))?;
    let mut schema = notes();
    let fields = ["real", "shaped", "lookalike"].map(union_field);
    let mut document = Object::new();
    for (name, field) in fields {
        document.insert(name, field);
    }
    let mut definition = Object::new();
    definition.insert("type", Value::String("object".to_owned()));
    definition.insert("value", Value::Object(document));
    let mut table = (*schema.tables[0]).clone();
    table.document = Some(storage::json::text(&Value::Object(definition)));
    schema.tables = vec![std::sync::Arc::new(table)];
    store.migration().prepare(&schema)?;
    let shaped = "i".repeat(32);
    let lookalike = "0123456789abcdefghjkmnpqrstvwxyz".to_owned();
    let rows = (1..=n)
        .map(|at| {
            let mut row = Object::new();
            row.insert("_id", Value::String(convex_id(at)));
            row.insert("_creationTime", Value::Float64(1.0));
            row.insert("real", Value::String(convex_id(n + at)));
            row.insert("shaped", Value::String(shaped.clone()));
            row.insert("lookalike", Value::String(lookalike.clone()));
            AuthoritativeRow {
                table: NOTES.to_owned(),
                local_document_id: None,
                server_document_id: convex_id(at),
                plain_hash: "h".to_owned(),
                row: Some(Value::Object(row)),
                logical_clock: Some(1),
                received_time: 1,
            }
        })
        .collect::<Vec<_>>();
    store.remote().page().write(RemotePageWrite {
        withheld: Vec::new(),
        subscription: "s".to_owned(),
        members: Membership::Whole(
            rows.iter()
                .map(|row| RemoteMember {
                    table: NOTES.to_owned(),
                    server_document_id: row.server_document_id.clone(),
                })
                .collect(),
        ),
        projections: rows.clone(),
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
    })?;
    let mut wrong = 0;
    for (at, row) in (1..).zip(&rows) {
        let Some(local) = value::RowId::decode(&row.server_document_id)
            .map(|id| store.id().local().read(NOTES, id))
            .transpose()?
            .flatten()
        else {
            wrong += 3;
            continue;
        };
        let Some(image) = store.doc().image(NOTES, &local)? else {
            wrong += 3;
            continue;
        };
        let text = |name: &str| match image.get(name) {
            Some(Value::String(held)) => Some(held.as_str()),
            _ => None,
        };
        let real = convex_id(n + at);
        wrong += u64::from(text("real") != Some(real.as_str()));
        wrong += u64::from(text("shaped") != Some(shaped.as_str()));
        wrong += u64::from(text("lookalike") != Some(lookalike.as_str()));
    }
    Ok(wrong)
}

/// The bytes the files of the store at `path` hold: its log, its segments and its outbox.
pub(in super::super) fn files(path: &str) -> u64 {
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

/// The bytes the store writes for a settlement answering `n` rows the replica already holds as
/// a pull left them, beside the device's own one written row: a known row is probed, never
/// written again. The answer names no deployment time for them, so the rows a run wrote, which
/// wait for release at that time (docs/spec/sync/pages.yaml, Applied), are not what is counted.
pub(super) fn rewritten(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let label = format!("scale-pull-written-{n}");
    let store = open_notes(dir, &label)?;
    let path = dir
        .join(&label)
        .join("store")
        .to_string_lossy()
        .into_owned();
    let rows = (1..=n).map(|at| pulled(at, 4)).collect::<Vec<_>>();
    store.remote().page().write(RemotePageWrite {
        withheld: Vec::new(),
        subscription: "s".to_owned(),
        members: Membership::Whole(
            rows.iter()
                .map(|row| RemoteMember {
                    table: NOTES.to_owned(),
                    server_document_id: row.server_document_id.clone(),
                })
                .collect(),
        ),
        projections: rows.clone(),
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
    })?;
    let seq = mutate(&store, "only", 1, true)?;
    let answered = rows
        .into_iter()
        .map(|row| AuthoritativeRow {
            logical_clock: None,
            ..row
        })
        .collect();
    let before = files(&path);
    settle(
        &store,
        "only",
        seq,
        RemoteSettlementOutcome::Applied {
            ids: Vec::new(),
            dropped: Vec::new(),
            schedules: Vec::new(),
            projections: answered,
            revisions: std::sync::Arc::from(Vec::new()),
            committed_at: None,
        },
    )?;
    Ok(files(&path).saturating_sub(before))
}

/// A deployment's id for the `at`th row of table number 10001 (convex-backend
/// `crates/value/src/id_v6.rs`): base32 of the table number's varint, sixteen bytes and their
/// Fletcher-16 checksum, so the store packs it as it packs every id a deployment hands it.
pub(crate) fn convex_id(at: usize) -> String {
    numbered_id(10_001, at)
}

/// A Convex id of the row `at` of the table numbered `number`, from 128 to 16,383.
pub(in super::super) fn numbered_id(number: u16, at: usize) -> String {
    let digit = |value: u32| {
        let at = usize::try_from(value & 31).unwrap_or(0);
        char::from(
            b"0123456789abcdefghjkmnpqrstvwxyz"
                .get(at)
                .copied()
                .unwrap_or(b'0'),
        )
    };
    let [low_byte, high_byte] = number.to_le_bytes();
    let mut bytes = vec![0x80 | (low_byte & 0x7f), (high_byte << 1) | (low_byte >> 7)];
    bytes.extend_from_slice(&u128::try_from(at).unwrap_or(u128::MAX).to_be_bytes());
    let (mut low, mut high) = (0u8, 0u8);
    for byte in &bytes {
        low = low.wrapping_add(*byte);
        high = high.wrapping_add(low);
    }
    bytes.extend_from_slice(&[low, high]);
    let mut out = String::new();
    let (mut held, mut bits) = (0u32, 0u32);
    for byte in bytes {
        held = (held << 8 | u32::from(byte)) & 0xFFFF;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(digit(held >> bits));
        }
    }
    if bits > 0 {
        out.push(digit(held << (5 - bits)));
    }
    out
}

pub(in super::super) fn held_row(at: usize) -> storage::Holding {
    storage::Holding {
        member: storage::RemoteMember {
            table: TABLE.to_owned(),
            server_document_id: convex_id(at),
        },
        files: Vec::new(),
        grants: Vec::new(),
    }
}

/// The bytes the store holds for each of `n` rows one offline mutation inserted, its push queued:
/// the row, its pending head and revision, its place in the queued push.
pub(super) fn pending_row(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let store = open_notes(dir, &format!("scale-pending-row-{n}"))?;
    let before = held(&store)?;
    mutate(&store, "offline", n, true)?;
    let n = u64::try_from(n).unwrap_or(u64::MAX);
    Ok(held(&store)?.saturating_sub(before) / n)
}

/// The bytes the origin keyspace holds once `n` pushes, each inserting a row of its own, have
/// settled with the next already queued: one push stays pending, so what the store keeps of the
/// settled ones is what it fails to let go.
pub(super) fn settled_bases(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let store = open_notes(dir, &format!("scale-settled-bases-{n}"))?;
    let mut previous: Option<(String, i64)> = None;
    for at in 0..=n {
        let mutation = format!("m{at}");
        store.run().start(RunStart {
            device: false,
            args: Some(Value::Object(Object::new())),
            call: None,
            push: Some(RunPush {
                mutation_id: mutation.clone(),
                function: "notes:put".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed: None,
                declared: Vec::new(),
            }),
        })?;
        stage(
            &store,
            &RunWrite::Insert {
                table: NOTES.to_owned(),
                id: note(at),
                root: true,
            },
            "text",
            at,
        )?;
        let seq = store
            .run()
            .finish(RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            })?
            .commit_seq;
        if let Some((held, held_seq)) = previous.take() {
            settle(
                &store,
                &held,
                held_seq,
                RemoteSettlementOutcome::Applied {
                    ids: Vec::new(),
                    dropped: Vec::new(),
                    schedules: Vec::new(),
                    projections: Vec::new(),
                    revisions: std::sync::Arc::from(Vec::new()),
                    committed_at: None,
                },
            )?;
        }
        previous = Some((mutation, seq));
    }
    Ok(store
        .maintenance()
        .tally()?
        .into_iter()
        .filter(|(label, ..)| label.contains("rigin"))
        .map(|(_, _, keys, values)| keys + values)
        .sum())
}

/// The bytes the store holds for each of `n` rows one held page lands, its retained result
/// splicing each row in as a paginated query's page does, `disclosed` its collaborative field.
pub(super) fn holding(dir: &Path, n: usize, disclosed: bool) -> Result<u64, StorageError> {
    let store = open_notes(dir, &format!("scale-held-row-{n}-{disclosed}"))?;
    let rows = (0..n)
        .map(|at| {
            let mut row = Object::new();
            row.insert("_id", Value::String(convex_id(at)));
            row.insert("_creationTime", Value::Float64(1.0));
            row.insert("title", title(at));
            AuthoritativeRow {
                table: NOTES.to_owned(),
                local_document_id: None,
                server_document_id: convex_id(at),
                plain_hash: format!("{at:064x}"),
                row: Some(Value::Object(row)),
                logical_clock: Some(1),
                received_time: 1,
            }
        })
        .collect::<Vec<_>>();
    let members = rows
        .iter()
        .map(|row| RemoteMember {
            table: NOTES.to_owned(),
            server_document_id: row.server_document_id.clone(),
        })
        .collect::<Vec<_>>();
    let mut skeleton = Object::new();
    skeleton.insert("page", Value::Array(vec![Value::Null; n]));
    skeleton.insert("isDone", Value::Boolean(true));
    skeleton.insert("continueCursor", Value::String(String::new()));
    let subscription = format!("page:{}", "d".repeat(64));
    let result = ResultEntry {
        withheld: false,
        key: "e".repeat(64),
        position: String::new(),
        skeleton: Value::Object(skeleton),
        rows: rows
            .iter()
            .enumerate()
            .map(|(at, row)| ResultRow {
                path: format!("/page/{at}"),
                table: NOTES.to_owned(),
                row_id: row.server_document_id.clone(),
                keys: Vec::new(),
            })
            .collect(),
        page: Some(subscription.clone()),
        skeleton_hash: [0; 32],
    };
    let holdings = if disclosed {
        rows.iter()
            .enumerate()
            .map(|(at, _)| held_row(at))
            .collect()
    } else {
        Vec::new()
    };
    let before = held(&store)?;
    let (usage, written) = HEAP.measure(|| {
        store.remote().page().write(RemotePageWrite {
            withheld: Vec::new(),
            subscription,
            members: Membership::Whole(members),
            projections: rows,
            holdings,
            files: Vec::new(),
            received_time: 1,
            results: vec![result],
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
        })
    });
    written?;
    let n = u64::try_from(n).unwrap_or(u64::MAX);
    let bytes = held(&store)?.saturating_sub(before) / n;
    println!(
        "held row{}: {bytes} bytes held, {} bytes allocated, {} peak heap bytes a row",
        if disclosed { " disclosing a field" } else { "" },
        usage.allocated / n,
        usage.peak / n
    );
    Ok(bytes)
}

pub(super) fn commit(store: &EmbeddedStore, rows: usize) -> Result<(), StorageError> {
    start(store)?;
    for at in 0..rows {
        insert(store, at)?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

pub(super) fn wrong(expected: i64, found: i64) -> StorageError {
    StorageError::Invariant(format!("a count of {found}, not {expected}"))
}

/// The entries the engine steps onto and the allocations to count a table of `n` rows, and, with
/// `staged`, the table in a run that inserted `staged` rows and deleted as many stored ones.
pub(super) fn count(dir: &Path, n: usize, staged: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-count-{n}-{staged}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&items())?;
    commit(&store, n)?;
    if staged > 0 {
        start(&store)?;
        for at in 0..staged {
            insert(&store, n + at)?;
            let write = RunWrite::Delete {
                table: ITEMS.to_owned(),
                id: item(at),
                root: true,
            };
            store.run().write(&write, ROOM, &[])?;
        }
    }
    let before = store.maintenance().steps();
    let (usage, total) = HEAP.measure(|| -> Result<i64, StorageError> {
        let held = store.doc().count().read(ITEMS)?;
        if staged == 0 {
            return Ok(held);
        }
        Ok(held + store.run().delta(ITEMS)?)
    });
    let total = total?;
    let steps = store.maintenance().steps() - before;
    if staged > 0 {
        store.run().finish(RunFinish::Threw)?;
    }
    let expected = i64::try_from(n).unwrap_or(i64::MAX);
    if total != expected {
        return Err(wrong(expected, total));
    }
    Ok(steps + usage.blocks)
}

pub(super) fn job(at: usize) -> ScheduledJob {
    ScheduledJob {
        job_id: format!("job{at:08}"),
        kind: ScheduledFunctionKind::Mutation,
        name: "local/tick".to_owned(),
        args: Value::Null,
        due_time: 0,
        state: ScheduledState::Pending,
        created_time: i64::try_from(at).unwrap_or(i64::MAX),
        updated_time: 0,
        error: None,
    }
}

/// Leases the next due job and completes it.
pub(super) fn pop(store: &EmbeddedStore) -> Result<(), StorageError> {
    let schedule = store.schedule();
    if let (Some(job), _) = schedule.lease().write(1, true)? {
        schedule.complete(&job.job_id, 1)?;
    }
    Ok(())
}

/// The entries the engine's scans step onto to lease and complete one job after `n` were, each a
/// delete of its pending entry a scan of the queue from its prefix would step over until a merge
/// drops it; a queue is read from its kept front.
pub(super) fn queue(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-queue-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&schema())?;
    for at in 0..=n {
        store.schedule().write(&job(at))?;
    }
    for _ in 0..n {
        pop(&store)?;
    }
    let before = store.maintenance().steps();
    pop(&store)?;
    Ok(store.maintenance().steps() - before)
}

/// The bytes the store holds once `n` jobs finished together and their retention ended; the jobs
/// are all there a tick before it ends.
pub(super) fn churn(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-churn-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&schema())?;
    for at in 0..n {
        store.schedule().write(&job(at))?;
        pop(&store)?;
    }
    store.schedule().expire(SCHEDULED_JOB_RETENTION_MS)?;
    if store.schedule().expiry()?.is_none() {
        return Err(StorageError::Invariant(
            "a finished job expired before its retention ended".to_owned(),
        ));
    }
    store.schedule().expire(SCHEDULED_JOB_RETENTION_MS + 1)?;
    if store.schedule().expiry()?.is_some() {
        return Err(StorageError::Invariant(
            "a finished job outlived its retention".to_owned(),
        ));
    }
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

pub(super) fn claim(
    store: &EmbeddedStore,
    after: Option<UploadPlace>,
) -> Result<Option<UploadPlace>, StorageError> {
    Ok(store
        .upload()
        .lease()
        .write(UploadLeaseWrite::Claimed {
            now_ms: 1,
            after,
            posting: std::sync::Arc::from([]),
        })?
        .map(|upload| upload.place()))
}

/// The entries the engine's scans step onto to claim the next upload after a walk claimed and
/// holds the `n` before it.
pub(super) fn uploads(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-uploads-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&schema())?;
    for at in 0..=n {
        upload(&store, at)?;
    }
    let mut after = None;
    for _ in 0..n {
        after = claim(&store, after)?;
    }
    let before = store.maintenance().steps();
    claim(&store, after)?;
    Ok(store.maintenance().steps() - before)
}

/// The scheduled jobs' and uploads' rows.
pub(super) fn queues(dir: &Path) -> Result<bool, StorageError> {
    let mut flat = super::super::flat(
        7,
        "queue",
        "entries stepped",
        2_000,
        queue(dir, 2_000)?,
        queue(dir, 20_000)?,
    );
    flat &= super::super::flat(
        "B3",
        "job churn",
        "bytes held",
        1_000,
        churn(dir, 1_000)?,
        churn(dir, 10_000)?,
    );
    flat &= super::super::flat(
        7,
        "uploads",
        "entries stepped",
        2_000,
        uploads(dir, 2_000)?,
        uploads(dir, 20_000)?,
    );
    Ok(flat)
}

/// The gates of what the store holds: a keystroke queued offline, and a row a held page lands.
pub(crate) fn bytes(dir: &Path) -> Result<bool, StorageError> {
    let mut flat = super::super::flat(
        "B4",
        "held row",
        "bytes held a row",
        1_000,
        holding(dir, 1_000, false)?,
        holding(dir, 10_000, false)?,
    );
    flat &= super::super::flat(
        "B4",
        "held row disclosing a field",
        "bytes held a row",
        1_000,
        holding(dir, 1_000, true)?,
        holding(dir, 10_000, true)?,
    );
    flat &= super::super::flat(
        "B7",
        "pending row",
        "bytes held a row",
        1_000,
        pending_row(dir, 1_000)?,
        pending_row(dir, 10_000)?,
    );
    flat &= super::super::flat(
        "B7",
        "settled row's base",
        "origin bytes held, one push pending",
        100,
        settled_bases(dir, 100)?,
        settled_bases(dir, 1_000)?,
    );
    Ok(flat)
}

/// What a commit cost, counted: allocated bytes and blocks, and the bytes the store's files took.
#[derive(Clone, Copy, Default)]
pub(super) struct Cost {
    pub(in super::super) allocated: u64,
    pub(in super::super) blocks: u64,
    pub(in super::super) written: u64,
}

impl Cost {
    pub(super) fn of(
        store: &EmbeddedStore,
        work: &mut dyn FnMut(&EmbeddedStore) -> Result<(), StorageError>,
    ) -> Result<Self, StorageError> {
        let before = storage::FILES.read();
        let (usage, ran) = HEAP.measure(|| work(store));
        ran?;
        let after = storage::FILES.read();
        Ok(Self {
            allocated: usage.allocated,
            blocks: usage.blocks,
            written: (0..before.len())
                .map(|class| after[class].since(before[class]).bytes)
                .sum(),
        })
    }

    pub(super) const fn per(self, count: u64) -> Self {
        Self {
            allocated: self.allocated / count,
            blocks: self.blocks / count,
            written: self.written / count,
        }
    }
}

pub(super) const BATCH: usize = 100;

/// Author `1 + k % 3`'s frame `k`, patching one of `n` rows.
pub(super) fn frame(k: usize, n: usize) -> storage::push::Frame {
    let mut value = Object::new();
    value.insert("text", number(k));
    storage::push::Frame {
        author: 1 + u32::try_from(k % 3).unwrap_or_default(),
        counter: (k / 3 + 1) as u64,
        stamp: (k + 1) as u64,
        needs: Vec::new(),
        inserts: Vec::new(),
        fields: Vec::new(),
        held: Vec::new(),
        writer: None,
        images: vec![storage::push::Image::Value {
            table: NOTES.to_owned(),
            row_id: note((k * 7_919) % n),
            value: Value::Object(value),
            collaborative: Vec::new(),
            creation_time: 1.0,
        }],
        unset: Vec::new(),
    }
}

/// A store of `n` rows; with a session, `n` frames placed over them first.
pub(super) fn sessioned(
    dir: &Path,
    n: usize,
    session: bool,
) -> Result<EmbeddedStore, StorageError> {
    let store = open_notes(dir, &format!("scale-session-{n}-{session}"))?;
    mutate(&store, "rows", n, true)?;
    if session {
        store.session().open(0)?;
        for start in (0..n).step_by(BATCH) {
            let frames: Vec<_> = (start..(start + BATCH).min(n))
                .map(|k| frame(k, n))
                .collect();
            store.session().place(&frames, &[], &[])?;
        }
    }
    Ok(store)
}

/// A batch of other members' frames placed in one commit, a frame's share.
pub(super) fn placing(dir: &Path, n: usize) -> Result<Cost, StorageError> {
    let store = sessioned(dir, n, true)?;
    let frames: Vec<_> = (n..n + BATCH).map(|k| frame(k, n)).collect();
    let cost = Cost::of(&store, &mut |store| {
        store.session().place(&frames, &[], &[]).map(drop)
    })?;
    Ok(cost.per(BATCH as u64))
}

/// A queuing commit patching one row; with a session open, its frame and cells beside it. Also
/// the session entries the commit left: its frames and whether a session is open.
pub(super) fn queuing(dir: &Path, n: usize, session: bool) -> Result<(Cost, u64), StorageError> {
    let store = sessioned(dir, n, session)?;
    let cost = Cost::of(&store, &mut |store| {
        mutate(store, "queued", 1, false).map(drop)
    })?;
    let head = Cost::of(&store, &mut |store| store.session().member().map(drop))?;
    println!(
        "{}",
        serde_json::json!({
            "table": "E1 session head read",
            "n": n,
            "session": session,
            "allocated": head.allocated,
            "blocks": head.blocks,
        })
    );
    let entries = store
        .session()
        .vector()?
        .iter()
        .filter(|(author, _)| *author == 0)
        .count()
        + usize::from(store.session().member()?.is_some());
    Ok((cost, entries as u64))
}

/// One frame of `n` rows it inserts, each also patched, placed once: the comparisons its lookups
/// of its own inserts took.
pub(super) fn wide(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let store = sessioned(dir, 1, true)?;
    let images = (0..n)
        .map(|at| {
            let mut value = Object::new();
            value.insert("text", number(at));
            storage::push::Image::Value {
                table: NOTES.to_owned(),
                row_id: note(1_000_000 + at),
                value: Value::Object(value),
                collaborative: Vec::new(),
                creation_time: 1.0,
            }
        })
        .collect();
    let frame = storage::push::Frame {
        author: 2,
        counter: 1,
        stamp: 1,
        needs: Vec::new(),
        inserts: (0..n)
            .map(|at| storage::push::Insert {
                table: NOTES.to_owned(),
                local_id: note(1_000_000 + at),
            })
            .collect(),
        fields: Vec::new(),
        held: Vec::new(),
        writer: None,
        images,
        unset: Vec::new(),
    };
    let before = storage::COMPARED.load(std::sync::atomic::Ordering::Relaxed);
    store.session().place(&[frame], &[], &[])?;
    Ok(storage::COMPARED.load(std::sync::atomic::Ordering::Relaxed) - before)
}

/// docs/spec/sync/peers.yaml, Placed: a batch of frames placed in one commit over `n` rows the
/// session already placed `n` frames on, and the queuing commit with a session open and with
/// none; a store with no session writes no session entry.
pub(crate) fn sessions(dir: &Path) -> Result<bool, StorageError> {
    let (n, m) = (1_000, 10_000);
    let (at, at_m) = (placing(dir, n)?, placing(dir, m)?);
    let (wide_n, wide_m) = (wide(dir, 100)?, wide(dir, 1_000)?);
    let mut flat = super::super::linear(
        "E2",
        "frame width",
        "comparisons a frame placed",
        100,
        wide_n,
        wide_m,
    );
    for (unit, small, large) in [
        (
            "bytes allocated a frame placed",
            at.allocated,
            at_m.allocated,
        ),
        ("allocations a frame placed", at.blocks, at_m.blocks),
        ("file bytes a frame placed", at.written, at_m.written),
    ] {
        flat &= super::super::flat("E1", "placement", unit, n as u64, small, large);
    }
    let ((open, _), (open_m, _)) = (queuing(dir, n, true)?, queuing(dir, m, true)?);
    let ((none, entries), (none_m, entries_m)) = (queuing(dir, n, false)?, queuing(dir, m, false)?);
    for (unit, small, large) in [
        (
            "bytes allocated a queuing commit, a session open",
            open.allocated,
            open_m.allocated,
        ),
        (
            "file bytes a queuing commit, a session open",
            open.written,
            open_m.written,
        ),
        (
            "bytes allocated a queuing commit, no session",
            none.allocated,
            none_m.allocated,
        ),
        (
            "file bytes a queuing commit, no session",
            none.written,
            none_m.written,
        ),
    ] {
        flat &= super::super::flat("E1", "queuing commit", unit, n as u64, small, large);
    }
    flat &= super::super::none(
        "E1",
        "queuing commit, no session",
        "session entries written",
        n as u64,
        entries,
        entries_m,
    );
    println!(
        "{}",
        serde_json::json!({
            "table": "E1 queuing commit",
            "n": [n, m],
            "sessionAllocated": [open.allocated, open_m.allocated],
            "sessionBlocks": [open.blocks, open_m.blocks],
            "sessionFileBytes": [open.written, open_m.written],
            "peerlessAllocated": [none.allocated, none_m.allocated],
            "peerlessBlocks": [none.blocks, none_m.blocks],
            "peerlessFileBytes": [none.written, none_m.written],
        })
    );
    Ok(flat)
}

/// The settlement gates: a refused push, and an answer of rows the replica already holds.
pub(crate) fn settles(dir: &Path) -> Result<bool, StorageError> {
    let mut flat = true;
    flat &= super::super::linear(
        "S8",
        "settle-k",
        "allocations a refused push",
        200,
        settled(dir, 200)?,
        settled(dir, 2_000)?,
    );
    flat &= super::super::flat(
        "S4",
        "pull-known",
        "allocations a known answer",
        100,
        known(dir, 100)?,
        known(dir, 1_000)?,
    );
    flat &= super::super::none(
        "S13",
        "pull union id",
        "values wrong a pulled row",
        1,
        unions(dir, 1)?,
        unions(dir, 10)?,
    );
    flat &= super::super::flat(
        "S10",
        "pull written",
        "bytes written a settlement",
        100,
        rewritten(dir, 100)?,
        rewritten(dir, 1_000)?,
    );
    Ok(flat)
}

/// The gates of the plan walk and the run behind it: the staged reads, the `_id` page and the
/// undo log.
pub(super) fn plans(dir: &Path) -> Result<bool, StorageError> {
    let mut flat = true;
    for (item, shape, name) in [
        (9, Staged::Inserts, "staged inserts"),
        (8, Staged::Patches, "staged patches"),
    ] {
        flat &= super::super::flat(
            item,
            name,
            "allocations a write and read",
            1_000,
            staged(dir, shape, 1_000)?,
            staged(dir, shape, 10_000)?,
        );
    }
    flat &= super::super::flat(
        "S11",
        "staged window",
        "allocations a write and read",
        1_000,
        staged(dir, Staged::Window, 1_000)?,
        staged(dir, Staged::Window, 10_000)?,
    );
    flat &= super::super::flat(
        "S12",
        "nested undo",
        "bytes held",
        1_000,
        nested(dir, 1_000)?,
        nested(dir, 10_000)?,
    );
    flat &= super::super::flat(
        "S12",
        "nested rewrite",
        "bytes held",
        1_000,
        nested_rewrite(dir, 1_000)?,
        nested_rewrite(dir, 10_000)?,
    );
    Ok(flat)
}

pub(super) fn counts(dir: &Path) -> Result<bool, StorageError> {
    let mut flat = super::super::flat(
        "S1",
        "count",
        "entries stepped and allocations",
        1_000,
        count(dir, 1_000, 0)?,
        count(dir, 10_000, 0)?,
    );
    flat &= super::super::flat(
        "S2",
        "count staged",
        "entries stepped and allocations",
        1_000,
        count(dir, 1_000, 500)?,
        count(dir, 10_000, 5_000)?,
    );
    Ok(flat)
}

/// A gate group: it prints its gates' lines and answers whether every one held.
pub(super) type Group<'a> = dyn Fn(&Path) -> Result<bool, StorageError> + 'a;
