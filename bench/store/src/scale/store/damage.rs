//! Torn, stale and failed stores, carries, clears and wipes.

use crate::fixture::fresh;
use std::path::Path;
use storage::{
    EmbeddedStore, Rejection, RemoteIdMap, RemoteRowTarget, RemoteSettlementOutcome, RunEffects,
    RunFinish, RunPush, RunStart, RunWrite, ScheduledFunctionKind, ScheduledJob, ScheduledState,
    StorageError, StoreSchema, TableDef, TablePlacement, Value,
};
use value::Object;

use super::{DRAFTS, NOTES, keeper, keeping, note, notes, number, settle, stage};

/// What the store keeps beside a call first laid by its caller, which named no landing.
const UNCROSSED: storage::Waited = storage::Waited {
    witness: storage::Witness::Uncrossed,
    landed: None,
};

pub fn put(store: &EmbeddedStore, mutation: &str, at: usize) -> Result<i64, StorageError> {
    put_effects(store, mutation, at, (RunEffects::default(), "0"))
}

/// [`put`], its run's effects `effects`.
fn put_effects(
    store: &EmbeddedStore,
    mutation: &str,
    at: usize,
    (effects, schema): (RunEffects, &str),
) -> Result<i64, StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation.to_owned(),
            function: "notes:put".to_owned(),
            id_paths: Vec::new(),
            schema_hash: schema.repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    let write = RunWrite::Insert {
        table: NOTES.to_owned(),
        id: note(at),
        root: true,
    };
    stage(store, &write, "text", at)?;
    Ok(store
        .run()
        .finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects,
            changes: false,
        })?
        .commit_seq)
}

/// How a scheduled job ended on its device before an emptying (docs/spec/mutations/scheduler.yaml,
/// Cancel, Unreplicated).
#[derive(Clone, Copy)]
pub enum Ended {
    Canceled,
    Ran,
    /// Canceled by the run that scheduled it.
    Withdrawn,
}

/// docs/spec/mutations/scheduler.yaml, Cancel, Unreplicated; docs/spec/storage/outbox.md, Replay:
/// `n` queued mutations each scheduling one job, which its device then cancels or runs to its end;
/// the store emptied, its calls replayed. The jobs the replay writes back in another state than the
/// one they ended in.
pub fn scheduled(dir: &Path, n: usize, ended: Ended) -> Result<u64, StorageError> {
    let label = match ended {
        Ended::Canceled => "canceled",
        Ended::Ran => "ran",
        Ended::Withdrawn => "withdrawn",
    };
    let (path, store, _) = unanswered(dir, &format!("scale-scheduled-{label}-{n}"), 0)?;
    let now = crate::fixture::inputs::Inputs::open(&path)?.now.now_ms();
    let job = |at: usize| crate::fixture::minted("_scheduled_functions", at);
    for at in 0..n {
        let effects = RunEffects {
            schedules: vec![ScheduledJob::pending(
                job(at),
                (ScheduledFunctionKind::Mutation, "notes:put"),
                Value::Object(Object::new()),
                (0, 1),
            )],
            cancels: match ended {
                Ended::Withdrawn => vec![storage::JobCompletion {
                    job_id: job(at),
                    now_ms: now,
                }],
                Ended::Canceled | Ended::Ran => Vec::new(),
            },
            ..RunEffects::default()
        };
        put_effects(&store, &format!("scheduling{at}"), at, (effects, "0"))?;
    }
    for at in 0..n {
        match ended {
            Ended::Withdrawn => {}
            Ended::Canceled => {
                store.schedule().cancel(&job(at), now, false)?;
            }
            Ended::Ran => {
                let (leased, _) = store.schedule().lease().write(now, false)?;
                let leased = leased.ok_or_else(|| {
                    StorageError::Invariant("a scheduled job is not leasable".to_owned())
                })?;
                store.schedule().complete(&leased.job_id, now)?;
            }
        }
    }
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&notes())?;
    carrying(&store)?;
    let state = match ended {
        Ended::Canceled | Ended::Withdrawn => ScheduledState::Canceled,
        Ended::Ran => ScheduledState::Complete,
    };
    let mut other = 0;
    for at in 0..n {
        if store.schedule().read(&job(at))?.map(|job| job.state) != Some(state) {
            other += 1;
        }
    }
    store.close()?;
    Ok(other)
}

/// docs/spec/storage/outbox.md, Named, Parked: a call waits parked, `n` mutations commit after it,
/// then it runs; the store emptied. The places its replay differs from the queued calls, then the
/// parked one.
pub fn overtaken(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-overtaken-{n}"), 0)?;
    let args = Value::Object(Object::new());
    store.outbox().wait(
        "parked",
        ("notes:put", &args),
        (&storage::Outcome::Parked(None), UNCROSSED),
    )?;
    for at in 0..n {
        put(&store, &format!("held{at}"), at)?;
    }
    super::notes::pushed(&store, "parked", n, false, true)?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&notes())?;
    let replays = store.outbox().carry(&[], &[])?.replays;
    store.close()?;
    Ok(misplaced(&replays, n, "parked"))
}

/// docs/spec/storage/outbox.md, Parked: `n` calls laid waiting for an admission, then the first
/// laid again still waiting, as a regate lays it; the store reopened. The places its carry
/// differs from the calls in the order they were made.
pub fn regated(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-regated-{n}"), 0)?;
    let args = Value::Object(Object::new());
    let gated = storage::Outcome::Gated {
        receipt: None,
        account: None,
    };
    for at in 0..n {
        store.outbox().wait(
            &format!("held{at}"),
            ("notes:put", &args),
            (&gated, UNCROSSED),
        )?;
    }
    store
        .outbox()
        .regate("held0", ("notes:put", &args), &gated)?;
    store.close()?;
    drop(store);
    let store = reopen(&path, false)?;
    store.migration().prepare(&notes())?;
    let loading = store.outbox().carry(&[], &[])?.loading;
    store.close()?;
    Ok((0..n.max(loading.len()))
        .filter(|&at| {
            loading.get(at).map(|(call, _)| call.id.as_str()) != Some(format!("held{at}").as_str())
        })
        .count() as u64)
}

/// docs/spec/storage/outbox.md, Base: `n` queued mutations under one runtime, `n` more under a
/// second, all applied so the queue drains, then one under each, second first. The pushes whose
/// runtime or place in the runtimes record differs from the record the commits wrote, a push that
/// cannot be read counted.
pub fn runtimes(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let (_, store, mut seqs) = unanswered(dir, &format!("scale-runtimes-{n}"), n)?;
    let mut expected: Vec<(String, &str, u32)> =
        (0..n).map(|at| (format!("held{at}"), "0", 0)).collect();
    for at in n..2 * n {
        let mutation = format!("held{at}");
        seqs.push(put_effects(
            &store,
            &mutation,
            at,
            (RunEffects::default(), "1"),
        )?);
        expected.push((mutation, "1", 1));
    }
    let mut wrong = 0;
    for (at, seq) in seqs.iter().enumerate() {
        let (mutation, schema, runtime_at) = &expected[at];
        wrong += u64::from(!runs(&store, mutation, schema, *runtime_at));
        applied(&store, mutation, *seq)?;
    }
    for (at, (schema, runtime_at)) in [("1", 0), ("0", 1)].into_iter().enumerate() {
        let mutation = format!("drained{at}");
        put_effects(&store, &mutation, at, (RunEffects::default(), schema))?;
        wrong += u64::from(!runs(&store, &mutation, schema, runtime_at));
    }
    store.close()?;
    Ok(wrong)
}

/// Whether the queued push `mutation` reads back under runtime `schema`, at `runtime_at` in the
/// runtimes record (docs/spec/storage/outbox.md, Base).
fn runs(store: &EmbeddedStore, mutation: &str, schema: &str, runtime_at: u32) -> bool {
    store.remote().envelope().push(mutation).is_ok_and(|push| {
        push.is_some_and(|push| {
            push.runtime.schema_hash == schema.repeat(64) && push.runtime_at == runtime_at
        })
    })
}

/// docs/spec/sync/reclaim.yaml, Wait, Fresh; docs/spec/storage/lsm.yaml, Versioned: `n` rounds of
/// a read of the field replica's reclaimed counter, a job that reads and writes it, a read, a
/// second job that writes it again, and a read; then the replica marked, the store ended unclosed
/// and reopened, whose prepare takes the fresh writer in a job outside any transaction, clearing the counter,
/// and a read. The reads that answer other than the last write.
pub fn replicas(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-replicas-{n}"), 0)?;
    let fields = store.fields();
    let mut stale = u64::from(fields.reclaim()?.is_some());
    for round in 0..n as u64 {
        let own = 2 * round + 1;
        fields.reclaimed(own)?;
        stale += u64::from(fields.reclaim()? != Some(own));
        fields.reclaimed(own + 1)?;
        stale += u64::from(fields.reclaim()? != Some(own + 1));
    }
    let (writer, retired) = (fields.writer()?, store.replica().retired()?.len());
    store.replica().arm()?;
    store.replica().fence()?;
    drop(store);
    let store = reopen(&path, false)?;
    store.migration().prepare(&notes())?;
    if store.replica().retired()?.len() == retired {
        return Err(StorageError::Invariant(
            "the reopened marked replica took no fresh writer".to_owned(),
        ));
    }
    let fields = store.fields();
    stale += u64::from(fields.writer()? == writer) + u64::from(fields.reclaim()?.is_some());
    store.close()?;
    Ok(stale)
}

/// docs/spec/storage/outbox.md, Named: `n` queued mutations, then one the
/// deployment decides waiting at its barrier behind them, then a rotation to a fresh writer; the
/// store emptied. The places its replay differs from the queued calls, then the waiting one.
pub fn rotated(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-rotated-{n}"), n)?;
    let args = Value::Object(Object::new());
    let barrier = store.remote().envelope().span()?.1;
    store.outbox().forward(
        ("forwarded", None),
        ("notes:put", &args),
        &storage::Forward {
            replica: storage::Replica {
                id: [7; 16],
                key: None,
            },
            receipt: None,
        },
        (storage::Forwarded { barrier }, storage::Witness::Uncrossed),
    )?;
    store.replica().rotate(None)?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&notes())?;
    let replays = store.outbox().carry(&[], &[])?.replays;
    store.close()?;
    Ok(misplaced(&replays, n, "forwarded"))
}

/// docs/spec/storage/outbox.md, Named: the places at which `replays` differs from `held0` to
/// `held{n-1}` and then `last`, a lost or an extra call counted where it falls.
fn misplaced(replays: &[storage::Carried], n: usize, last: &str) -> u64 {
    let expected: Vec<String> = (0..n)
        .map(|at| format!("held{at}"))
        .chain(std::iter::once(last.to_owned()))
        .collect();
    (0..expected.len().max(replays.len()))
        .filter(|&at| {
            replays.get(at).map(|call| call.id.as_str()) != expected.get(at).map(String::as_str)
        })
        .count() as u64
}

/// docs/spec/mutations/scheduler.yaml, Retention, Ended: `n` queued mutations each scheduling one
/// job its device then cancels; a week passes and the jobs expire; each call settles, `applied`
/// or refused, or waits; the store emptied. The settlements that failed, and the jobs the emptying brought
/// back.
pub fn expired(dir: &Path, n: usize, applied: Option<bool>) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-expired-{n}-{applied:?}"), 0)?;
    let job = |at: usize| crate::fixture::minted("_scheduled_functions", at);
    let mut seqs = Vec::with_capacity(n);
    for at in 0..n {
        let effects = RunEffects {
            schedules: vec![ScheduledJob::pending(
                job(at),
                (ScheduledFunctionKind::Mutation, "notes:put"),
                Value::Object(Object::new()),
                (0, 1),
            )],
            ..RunEffects::default()
        };
        seqs.push(put_effects(
            &store,
            &format!("expiring{at}"),
            at,
            (effects, "0"),
        )?);
    }
    for at in 0..n {
        store.schedule().cancel(&job(at), 2, false)?;
    }
    store
        .schedule()
        .expire(3 + storage::SCHEDULED_JOB_RETENTION_MS)?;
    let mut failed = 0;
    for (at, seq) in seqs.into_iter().enumerate() {
        let Some(applied) = applied else {
            break;
        };
        let outcome = if applied {
            RemoteSettlementOutcome::Applied {
                ids: vec![RemoteIdMap {
                    table: NOTES.to_owned(),
                    server_document_id: super::convex_id(at),
                    local_document_id: note(at),
                }],
                dropped: Vec::new(),
                schedules: vec![storage::RemoteScheduleMap {
                    local_id: job(at),
                    server_id: crate::fixture::numbered_id(10_002, at),
                }],
                projections: Vec::new(),
                revisions: std::sync::Arc::from(Vec::new()),
                committed_at: Some(1),
            }
        } else {
            RemoteSettlementOutcome::Rejected {
                rejection: Rejection::Rejected,
                schedules: vec![job(at)],
                targets: Vec::new(),
                projections: Vec::new(),
            }
        };
        failed += u64::from(settle(&store, &format!("expiring{at}"), seq, outcome).is_err());
    }
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&notes())?;
    carrying(&store)?;
    let mut back = 0;
    for at in 0..n {
        back += u64::from(store.schedule().read(&job(at))?.is_some());
    }
    store.close()?;
    Ok(failed + back)
}

/// docs/spec/storage/outbox.md, Version, Frame: the current file of calls of the store at `path`,
/// and the offsets of the frames it holds.
fn framed(path: &str) -> Result<(String, Vec<usize>), StorageError> {
    let mut current: Option<(u64, String)> = None;
    for name in [format!("{path}-outbox-0"), format!("{path}-outbox-1")] {
        let Ok(bytes) = std::fs::read(&name) else {
            continue;
        };
        if bytes.len() < 20 || &bytes[..8] != b"CEOUTBOX" {
            continue;
        }
        let epoch = u64::from_be_bytes(bytes[12..20].try_into().unwrap_or_default());
        if current.as_ref().is_none_or(|(held, _)| epoch > *held) {
            current = Some((epoch, name));
        }
    }
    let (_, name) = current
        .ok_or_else(|| StorageError::Invariant("the probe's store has no outbox".to_owned()))?;
    let bytes = std::fs::read(&name).map_err(|error| io(&error))?;
    let (mut at, mut frames) = (16_472, Vec::new());
    while let Some(head) = bytes.get(at..at + 4) {
        let length = u32::from_be_bytes(head.try_into().unwrap_or_default()) as usize;
        let next = at + 4 + lsm::NONCE + length + lsm::TAG;
        if length == 0 || next > bytes.len() {
            break;
        }
        frames.push(at);
        at = next;
    }
    Ok((name, frames))
}

/// docs/spec/storage/outbox.md, Rot; docs/spec/mutations/scheduler.yaml, Retention, Ended: `n`
/// queued mutations each scheduling one job its device then cancels; a week passes and the jobs
/// expire; rot takes every frame laid since, the calls with them, of a store whole on its own;
/// the store emptied. The calls whose replay does not carry their job's ordinal.
pub fn expired_rot(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-expired-rot-{n}"), 0)?;
    store.close()?;
    drop(store);
    let (file, before) = framed(&path)?;
    let store = reopen(&path, false)?;
    store.migration().prepare(&notes())?;
    store.outbox().carried()?;
    let job = |at: usize| crate::fixture::minted("_scheduled_functions", at);
    for at in 0..n {
        let effects = RunEffects {
            schedules: vec![ScheduledJob::pending(
                job(at),
                (ScheduledFunctionKind::Mutation, "notes:put"),
                Value::Object(Object::new()),
                (0, 1),
            )],
            ..RunEffects::default()
        };
        put_effects(&store, &format!("expiring{at}"), at, (effects, "0"))?;
    }
    let now = crate::fixture::inputs::Inputs::open(&path)?.now.now_ms();
    for at in 0..n {
        store.schedule().cancel(&job(at), now, false)?;
    }
    store
        .schedule()
        .expire(now + 1 + storage::SCHEDULED_JOB_RETENTION_MS)?;
    store.wal().fence_write()?;
    let due = store.maintenance().due();
    if due > 0 {
        store.maintenance().step(due)?;
    }
    store.close()?;
    drop(store);
    let (after, frames) = framed(&path)?;
    if after != file {
        return Err(StorageError::Invariant(
            "the probe's reopen moved the current file of calls".to_owned(),
        ));
    }
    let mut bytes = std::fs::read(&file).map_err(|error| io(&error))?;
    let from = before.last().copied().unwrap_or(0);
    for &at in frames.iter().filter(|&&at| at > from).rev().skip(1) {
        bytes[at + 4 + lsm::NONCE] ^= 0x40;
    }
    std::fs::write(&file, bytes).map_err(|error| io(&error))?;
    let store = reopen(&path, false)?;
    store.migration().prepare(&notes())?;
    let carried = store.outbox().carry(&[], &[]).is_ok();
    store.close()?;
    drop(store);
    if !carried {
        return Ok(n as u64);
    }
    let store = reopen(&path, true)?;
    store.migration().prepare(&notes())?;
    let kept = store
        .outbox()
        .carry(&[], &[])?
        .replays
        .iter()
        .filter(|call| call.id.starts_with("expiring") && call.allocated.schedules.len() == 1)
        .count();
    store.close()?;
    Ok((n - kept.min(n)) as u64)
}

/// docs/spec/sync/pages.yaml, Rejected: `n` rows each inserted, then deleted, by two queued
/// mutations; the insert settles applied with no answer naming its row, and the delete is refused.
/// The rows whose refusal settles showing the plain field the insert wrote, the deployment's
/// answer advanced by it, before any page answers the row. The refused delete keeps a `rejected`
/// revision, so its store holds the revisions table every store schema does.
pub fn unheaded(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-unheaded-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&keeping())?;
    store.outbox().carried()?;
    let mut settled = 0;
    for at in 0..n {
        let (inserted, deleted) = (format!("inserted{at}"), format!("deleted{at}"));
        let insert = put(&store, &inserted, at)?;
        let delete = removed(&store, &deleted, at)?;
        settle(
            &store,
            &inserted,
            insert,
            RemoteSettlementOutcome::Applied {
                ids: vec![RemoteIdMap {
                    table: NOTES.to_owned(),
                    server_document_id: super::convex_id(at),
                    local_document_id: note(at),
                }],
                dropped: Vec::new(),
                schedules: Vec::new(),
                projections: Vec::new(),
                revisions: std::sync::Arc::from(Vec::new()),
                committed_at: Some(1),
            },
        )?;
        let refused = settle(
            &store,
            &deleted,
            delete,
            RemoteSettlementOutcome::Rejected {
                rejection: Rejection::Rejected,
                schedules: Vec::new(),
                targets: vec![RemoteRowTarget {
                    table: NOTES,
                    local_document_id: note(at).into(),
                    retain: true,
                }],
                projections: Vec::new(),
            },
        );
        match refused {
            Ok(()) => {}
            Err(StorageError::Desync { .. }) => break,
            Err(error) => return Err(error),
        }
        let shown = match store.doc().image(NOTES, &note(at))? {
            Some(Value::Object(row)) => row.get("text") == Some(&number(at)),
            _ => false,
        };
        if !shown {
            break;
        }
        settled += 1;
    }
    Ok(settled)
}

fn removed(store: &EmbeddedStore, mutation: &str, at: usize) -> Result<i64, StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation.to_owned(),
            function: "notes:remove".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    let write = RunWrite::Delete {
        table: NOTES.to_owned(),
        id: note(at),
        root: true,
    };
    store.run().write(&write, super::ROOM, &[])?;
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

pub(super) fn applied(store: &EmbeddedStore, mutation: &str, seq: i64) -> Result<(), StorageError> {
    settle(
        store,
        mutation,
        seq,
        RemoteSettlementOutcome::Applied {
            ids: Vec::new(),
            dropped: Vec::new(),
            schedules: Vec::new(),
            projections: Vec::new(),
            revisions: std::sync::Arc::from(Vec::new()),
            committed_at: None,
        },
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn io(error: &std::io::Error) -> StorageError {
    StorageError::Invariant(error.to_string())
}

pub(super) fn newer(path: &str) -> Result<(String, Vec<u8>), StorageError> {
    let epoch = |bytes: &[u8]| {
        bytes
            .get(12..20)
            .and_then(|epoch| <[u8; 8]>::try_from(epoch).ok())
            .map_or_default(u64::from_be_bytes)
    };
    let mut files = Vec::new();
    for at in 0..2 {
        let name = format!("{path}-outbox-{at}");
        let bytes = std::fs::read(&name).map_err(|error| io(&error))?;
        files.push((name, bytes));
    }
    files
        .into_iter()
        .max_by_key(|(_, bytes)| epoch(bytes))
        .ok_or_else(|| StorageError::Invariant("the outbox is two files".to_owned()))
}

pub fn image(path: &str, copy: &str) -> Result<(), StorageError> {
    let parent = Path::new(path)
        .parent()
        .ok_or_else(|| StorageError::Invariant("the probe's store has no folder".to_owned()))?;
    for entry in std::fs::read_dir(parent).map_err(|error| io(&error))? {
        let entry = entry.map_err(|error| io(&error))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(rest) = name.strip_prefix("store") {
            std::fs::copy(entry.path(), format!("{copy}{rest}")).map_err(|error| io(&error))?;
        }
    }
    Ok(())
}

pub(super) fn requeued(store: &EmbeddedStore) -> Result<u64, StorageError> {
    let carried = store.outbox().carry(&[], &[])?.replays;
    store.close()?;
    Ok(carried
        .iter()
        .filter(|call| call.id.starts_with("held"))
        .count() as u64)
}

pub(super) fn unanswered(
    dir: &Path,
    name: &str,
    held: usize,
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
    store.migration().prepare(&notes())?;
    store.outbox().carried()?;
    let seqs = (0..held)
        .map(|at| put(&store, &format!("held{at}"), at))
        .collect::<Result<_, _>>()?;
    Ok((path, store, seqs))
}

pub(super) fn reopen(path: &str, emptied: bool) -> Result<EmbeddedStore, StorageError> {
    let inputs = crate::fixture::inputs::Inputs::open(path)?;
    if emptied {
        EmbeddedStore::open_emptied(
            path,
            "selector",
            "identity",
            inputs.emptied(),
            crate::KEY,
            inputs.now,
        )
    } else {
        EmbeddedStore::open(
            path,
            "selector",
            "identity",
            inputs.entropy,
            crate::KEY,
            inputs.now,
        )
    }
}

pub(super) fn local() -> StoreSchema {
    let mut schema = notes();
    schema.hash = "1".repeat(64);
    let notes = TableDef {
        name: NOTES.to_owned(),
        placement: TablePlacement::Device,
        columns: Vec::new(),
        merge_fields: Vec::new(),
        document: None,
        indexes: Vec::new(),
        search_indexes: Vec::new(),
        vector_indexes: Vec::new(),
        staged_vectors: Vec::new(),
        scope: None,
    };
    schema.tables = vec![
        std::sync::Arc::new(notes),
        crate::fixture::device::revisions(),
    ];
    schema
}

pub fn stranded(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-stranded-{held}"), held)?;
    store.close()?;
    drop(store);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open_emptied(
        &path,
        "selector",
        "other",
        inputs.emptied(),
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&notes())?;
    let seq = put(&store, "mine", held)?;
    store.wal().fence_write()?;
    let fenced = outboxes(&path)?;
    applied(&store, "mine", seq)?;
    let copy = fresh(dir, &format!("scale-stranded-{held}-cut"));
    image(&path, &copy)?;
    for (at, bytes) in fenced.iter().enumerate() {
        std::fs::write(format!("{copy}-outbox-{at}"), bytes).map_err(|error| io(&error))?;
    }
    store.close()?;
    drop(store);
    requeued(&reopen(&copy, false)?)
}

/// docs/spec/storage/outbox.md, Parked: `held` rows applied, then a call laid waiting, its index
/// `resident` or released as a carry's landing releases it, and the call's run patching every
/// row; an emptied reopen carries the run (its images, and no waiting call) and never the call it
/// replaced.
pub fn parked(dir: &Path, held: usize, resident: bool) -> Result<(u64, u64), StorageError> {
    let name = format!("scale-parked-{held}-{resident}");
    let (path, store, seqs) = unanswered(dir, &name, held)?;
    for (at, seq) in seqs.into_iter().enumerate() {
        settle(
            &store,
            &format!("held{at}"),
            seq,
            RemoteSettlementOutcome::Applied {
                ids: vec![RemoteIdMap {
                    table: NOTES.to_owned(),
                    server_document_id: super::convex_id(at),
                    local_document_id: note(at),
                }],
                dropped: Vec::new(),
                schedules: Vec::new(),
                projections: Vec::new(),
                revisions: std::sync::Arc::from(Vec::new()),
                committed_at: Some(1),
            },
        )?;
    }
    let args = Value::Object(Object::new());
    store.outbox().wait(
        "parked",
        ("notes:put", &args),
        (&storage::Outcome::Parked(None), UNCROSSED),
    )?;
    if resident {
        store.outbox().carry(&[], &[])?;
    }
    super::notes::pushed(&store, "parked", held, false, true)?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&notes())?;
    let carried = store.outbox().carry(&[], &[])?;
    store.close()?;
    let images = carried
        .replays
        .iter()
        .filter(|call| call.id == "parked")
        .map(|call| call.images.len() as u64)
        .sum();
    let waiting = carried
        .loading
        .iter()
        .filter(|(call, _)| call.id == "parked")
        .count() as u64;
    Ok((images, waiting))
}

/// docs/spec/storage/outbox.md, Stale
pub fn uncarried(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-uncarried-{held}"), held)?;
    store.close()?;
    drop(store);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open_emptied(
        &path,
        "selector",
        "other",
        inputs.emptied(),
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&notes())?;
    store.outbox().carried()?;
    let fenced = outboxes(&path)?;
    let seq = put(&store, "mine", held)?;
    applied(&store, "mine", seq)?;
    store.identity().write("identity", None, None)?;
    store.wal().fence_write()?;
    let copy = fresh(dir, &format!("scale-uncarried-{held}-cut"));
    image(&path, &copy)?;
    for (at, bytes) in fenced.iter().enumerate() {
        std::fs::write(format!("{copy}-outbox-{at}"), bytes).map_err(|error| io(&error))?;
    }
    store.close()?;
    drop(store);
    requeued(&reopen(&copy, false)?)
}

pub struct Fault {
    pub runs: u64,
    pub failed: u64,
    pub codes: u64,
    pub calls: u64,
    pub rows: u64,
    pub twice: u64,
}

pub(super) fn carrying(store: &EmbeddedStore) -> Result<usize, StorageError> {
    for call in store.outbox().carry(&[], &[])?.replays {
        store.outbox().replay(storage::Replayed {
            id: call.id,
            id_paths: Vec::new(),
            schema_hash: "1".repeat(64),
            module_graph_hash: "0".repeat(64),
            quotes: storage::Quotes::Whole,
        })?;
    }
    store.outbox().carried()?;
    store
        .outbox()
        .restore_all()
        .map(|restored| restored.written)
}

/// docs/spec/storage/outbox.md, Named, Twice: a store forwards a call under its own writer and,
/// when `preceded`, then runs one; it is emptied before either was answered. Whether the carry
/// hands the forward on under the name it ran under, by which the deployment filed its receipt.
pub fn reforwarded(dir: &Path, preceded: bool) -> Result<bool, StorageError> {
    let name = if preceded {
        "scale-reforwarded-preceded"
    } else {
        "scale-reforwarded-lone"
    };
    let (path, store, _) = unanswered(dir, name, 0)?;
    let own = store.replica().own()?;
    let args = Value::Object(Object::new());
    store.outbox().forward(
        ("forward", None),
        ("notes:put", &args),
        &storage::Forward {
            replica: own,
            receipt: None,
        },
        (
            storage::Forwarded { barrier: 0 },
            storage::Witness::Uncrossed,
        ),
    )?;
    if preceded {
        put(&store, "held0", 0)?;
    }
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&notes())?;
    let carry = store.outbox().carry(&[], &[])?;
    store.close()?;
    Ok(carry
        .replays
        .iter()
        .chain(carry.waiting.iter().map(|(call, _, _)| call))
        .any(|call| {
            matches!(&call.outcome, storage::Outcome::Forwarded(forward) if forward.replica == own)
        }))
}

/// docs/spec/storage/maintenance.md, Backpressure; docs/spec/storage/end.md, Failed
pub struct Unpaid {
    /// The turn whose maintenance step first failed, and the commits answered before it.
    pub failed: Option<(usize, u64)>,
    /// The turn at which the unit's owner ends the store: the same owed step failing twice.
    pub ended: Option<usize>,
    /// Commits answered success with the disk full, up to the owner's end.
    pub accepted: u64,
    /// Memtable and log bytes when the owner ends the store, else at the last turn.
    pub memtable: u64,
    pub log: u64,
    /// The code the failed step answered, and whether the store ended itself.
    pub code: Option<&'static str>,
    pub store_ended: bool,
}

/// Commits of 8 KiB rows on a disk that refuses every segment write (`FILES.refuse`), `per` a turn, each
/// turn's maintenance stepped as `Instance::maintain` steps it and a failure owed as
/// `Broken::owe` owes it: the first unread, the same step failing again the store's end. A
/// `mended` disk takes segment writes again once the first step failed.
pub fn unpaid(dir: &Path, per: usize, turns: usize, mended: bool) -> Result<Unpaid, StorageError> {
    let path = fresh(dir, &format!("scale-unpaid-{per}-{mended}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&keeping())?;
    let body = super::kept::noise(8 * 1024);
    let mut out = Unpaid {
        failed: None,
        ended: None,
        accepted: 0,
        memtable: 0,
        log: 0,
        code: None,
        store_ended: false,
    };
    let mut unread = false;
    let mut at = 0;
    storage::FILES.refuse(Some(lsm::counted::Class::Segment));
    for turn in 0..turns {
        for _ in 0..per {
            super::start(&store)?;
            let mut row = Object::new();
            row.insert("body", body.clone());
            let committed = store
                .run()
                .write(
                    &RunWrite::Insert {
                        table: DRAFTS.to_owned(),
                        id: crate::fixture::minted(DRAFTS, at),
                        root: true,
                    },
                    super::ROOM,
                    &Value::Object(row).encode(),
                )
                .and_then(|_| {
                    store.run().finish(RunFinish::Returned {
                        result: None,
                        commit_ts: false,
                        effects: RunEffects::default(),
                        changes: false,
                    })
                });
            at += 1;
            match committed {
                Ok(_) => out.accepted += 1,
                Err(error) => {
                    storage::FILES.refuse(None);
                    return Err(error);
                }
            }
        }
        let stepped = store.step(&mut |step| {
            let maintenance = step.maintenance();
            let due = maintenance.due();
            if due > 0 {
                maintenance.step(due).map(|_| ())
            } else {
                maintenance.idle().map(|_| ())
            }
        });
        out.store_ended = store.ended();
        match stepped {
            Ok(()) => unread = false,
            Err(error) => {
                out.code.get_or_insert_with(|| error.code());
                out.failed.get_or_insert((turn, out.accepted));
                if mended {
                    storage::FILES.refuse(None);
                }
                if error.rereads() && !unread {
                    unread = true;
                } else {
                    out.ended = Some(turn);
                }
            }
        }
        let [_, memtable] = store.maintenance().resident()?;
        out.memtable = memtable;
        out.log = store.maintenance().census()?[2];
        if out.ended.is_some() || out.store_ended {
            break;
        }
    }
    storage::FILES.refuse(None);
    store.close().ok();
    Ok(out)
}

pub fn carry_failing(dir: &Path, held: usize) -> Result<Fault, StorageError> {
    let (path, store, _) = keeper(dir, &format!("scale-carrying-{held}"), held)?;
    for at in 0..held {
        put(&store, &format!("live{at}"), held + at)?;
    }
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let reset = fresh(dir, &format!("scale-carrying-{held}-reset"));
    image(&path, &reset)?;
    let store = reopen(&reset, true)?;
    store.close()?;
    drop(store);
    let mut tally = Fault {
        runs: 0,
        failed: 0,
        codes: 0,
        calls: 0,
        rows: 0,
        twice: 0,
    };
    for after in 0.. {
        let copy = fresh(dir, &format!("scale-carrying-{held}-cut"));
        image(&reset, &copy)?;
        let store = reopen(&copy, false)?;
        store.migration().prepare(&keeping())?;
        storage::FILES.fail_after(Some(after));
        let carried = carrying(&store);
        storage::FILES.fail_after(None);
        tally.runs += 1;
        let failed = match carried {
            Ok(_) => false,
            Err(error) => {
                tally.failed += 1;
                tally.codes += u64::from(!matches!(
                    error.code(),
                    "EMBEDDED_STORAGE" | "EMBEDDED_STORE_ENDED" | "EMBEDDED_COMMIT_INDETERMINATE"
                ));
                true
            }
        };
        store.close().ok();
        drop(store);
        let store = reopen(&copy, false)?;
        store.migration().prepare(&keeping())?;
        carrying(&store)?;
        let queued = store.remote().pending().queued()?.count as u64;
        let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or(u64::MAX);
        tally.calls += store.outbox().carry(&[], &[])?.replays.len() as u64
            + (held as u64).saturating_sub(queued);
        tally.rows += (held as u64).saturating_sub(rows);
        tally.twice += rows.saturating_sub(held as u64) + queued.saturating_sub(held as u64);
        store.close()?;
        if !failed {
            break;
        }
    }
    Ok(tally)
}

/// docs/spec/sync/auth/partitions.yaml, Clear: the unsent calls of a cleared partition, each
/// landing once.
pub struct Cleared {
    /// Calls a carry queued again while their pushes stayed queued, each a second send.
    pub requeued: u64,
    /// Pushes the clear kept queued, which go under the kept replica.
    pub queued: u64,
    /// Calls queued or live in the outbox once their pushes were answered, the store reopened.
    pub left: u64,
    /// Calls a carry queued again after a clear of a partition whose queue an emptying took.
    pub unpushed: u64,
}

/// What a store reopened at `path` still owes of the `held` calls: their queued pushes and the
/// calls its carry queues again.
pub(super) fn owed(path: &str) -> Result<u64, StorageError> {
    let store = reopen(path, false)?;
    let queued = store.remote().pending().queued()?.count as u64;
    Ok(queued + requeued(&store)?)
}

/// docs/spec/sync/auth/partitions.yaml, Clear and Unpushed: a clear with `held` pushes queued
/// keeps them queued and the carry queues none again, they land once answered; a clear of a
/// partition whose queue an emptying took leaves its calls to the carry.
pub fn cleared(dir: &Path, held: usize) -> Result<Cleared, StorageError> {
    let (path, store, seqs) = unanswered(dir, &format!("scale-cleared-{held}"), held)?;
    store.identity().clear(&[])?;
    let again = store
        .outbox()
        .carry(&[], &[])?
        .replays
        .iter()
        .filter(|call| call.id.starts_with("held"))
        .count() as u64;
    let queued = store.remote().pending().queued()?.count as u64;
    for (at, seq) in seqs.into_iter().enumerate() {
        applied(&store, &format!("held{at}"), seq)?;
    }
    store.close()?;
    drop(store);
    let left = owed(&path)?;
    let (path, store, _) = unanswered(dir, &format!("scale-unpushed-{held}"), held)?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&notes())?;
    store.identity().clear(&[])?;
    Ok(Cleared {
        requeued: again,
        queued,
        left,
        unpushed: requeued(&store)?,
    })
}

pub(super) fn outboxes(path: &str) -> Result<Vec<Vec<u8>>, StorageError> {
    (0..2)
        .map(|at| std::fs::read(format!("{path}-outbox-{at}")).map_err(|error| io(&error)))
        .collect()
}

pub(super) fn outbox_ordered() -> u64 {
    let files = storage::FILES.read();
    [lsm::counted::Class::Outbox, lsm::counted::Class::Kept]
        .iter()
        .map(|&class| files[class as usize].syncs + files[class as usize].orders)
        .sum()
}

/// docs/spec/storage/outbox.md, Stale: the unsent writes of a power cut that kept the log through a
/// clear before its carry, and the outbox only as its last order left it: the calls a carry queued
/// again, the pushes the clear kept queued (docs/spec/sync/auth/partitions.yaml, Clear), and
/// what is owed of them once answered.
pub fn wiped(dir: &Path, held: usize) -> Result<(u64, u64, u64), StorageError> {
    let (path, store, seqs) = unanswered(dir, &format!("scale-wiped-{held}"), held)?;
    let seq = put(&store, "done", held)?;
    store.wal().fence_write()?;
    let mut kept = outboxes(&path)?;
    applied(&store, "done", seq)?;
    let ordered = outbox_ordered();
    store.identity().clear(&[])?;
    if outbox_ordered() > ordered {
        kept = outboxes(&path)?;
    }
    let copy = fresh(dir, &format!("scale-wiped-{held}-cut"));
    image(&path, &copy)?;
    for (at, bytes) in kept.iter().enumerate() {
        std::fs::write(format!("{copy}-outbox-{at}"), bytes).map_err(|error| io(&error))?;
    }
    store.close()?;
    drop(store);
    let store = reopen(&copy, false)?;
    let again = store
        .outbox()
        .carry(&[], &[])?
        .replays
        .iter()
        .filter(|call| call.id.starts_with("held"))
        .count() as u64;
    let queued = store.remote().pending().queued()?.count as u64;
    for (at, seq) in seqs.into_iter().enumerate() {
        applied(&store, &format!("held{at}"), seq)?;
    }
    store.close()?;
    drop(store);
    Ok((again, queued, owed(&copy)?))
}

/// What a cut leaves of `held` calls.
pub struct Cut {
    /// Queued again by an emptied store after the migration failed past its policy.
    pub failed: u64,
    /// Queued again by the reconcile after the cutover.
    pub replayed: u64,
    /// Queued again by a copy emptied after that reconcile.
    pub emptied: u64,
    /// The status count between the cutover and its reconcile.
    pub counted: u64,
    /// Queued again by a copy emptied before that reconcile, and the refusals it kept.
    pub early: u64,
    pub refused: u64,
}

/// docs/spec/storage/migration.md, Policy.
pub fn cut(dir: &Path, held: usize) -> Result<Cut, StorageError> {
    let target = storage::Target::new(local())?;
    let policy = |store: &EmbeddedStore| -> Result<i64, StorageError> {
        let candidate = store.migration().prepare(&local())?;
        let generation = candidate.candidate_generation;
        while !store.migration().copy().step(generation)?.done {}
        while !store.migration().policy().step(&target, generation)?.done {}
        Ok(generation)
    };
    let (path, store, _) = unanswered(dir, &format!("scale-cut-{held}"), held)?;
    policy(&store)?;
    store.close()?;
    let failed = requeued(&reopen(&path, true)?)?;
    let (path, store, _) = unanswered(dir, &format!("scale-cutover-{held}"), held)?;
    let generation = policy(&store)?;
    let migration = store.migration();
    let schema = local();
    migration.finalize(&schema, generation)?;
    migration.bind(&schema, generation)?;
    while !migration.materialize().step(generation)?.done {}
    while !migration.check(&target, generation)?.done {}
    migration.unbind()?;
    migration.cutover(&schema, generation)?;
    let counted = u64::try_from(store.remote().pending().queued()?.count).unwrap_or_default();
    let before = fresh(dir, &format!("scale-cutover-{held}-before"));
    image(&path, &before)?;
    let replayed = requeued(&store)?;
    let copy = fresh(dir, &format!("scale-cutover-{held}-emptied"));
    image(&path, &copy)?;
    let emptied = requeued(&reopen(&copy, true)?)?;
    let store = reopen(&before, true)?;
    store.migration().prepare(&local())?;
    store.outbox().carried()?;
    let early = store.outbox().carry(&[], &[])?.replays.len() as u64;
    let (kept, _) = store.doc().page().read(&storage::ReadSpec {
        table: crate::fixture::device::REVISIONS.to_owned(),
        index: None,
        bounds: None,
        order: storage::Order::Asc,
        page_size: None,
        resume_after_key: None,
    })?;
    let mut refused = 0;
    for row in kept.iter() {
        let row = Value::decode(row.bytes)
            .map_err(|refusal| StorageError::Invariant(refusal.to_string()))?;
        refused += u64::from(row.get("origin").and_then(Value::as_str) == Some("rejected"));
    }
    store.close()?;
    Ok(Cut {
        failed,
        replayed,
        emptied,
        counted,
        early,
        refused,
    })
}

/// docs/spec/storage/outbox.md, Claim; docs/spec/mutations/admission.yaml, Clock: `n` calls made
/// with the device's clock ten seconds ahead, when `rotated` then rotated to a fresh writer, the
/// store emptied and reopened with its clock back: the replays whose time is not the one their
/// commit's run read; and (docs/spec/mutations/commit/timestamps.yaml, Creation) whether a row
/// inserted after them is created no later than a row they showed.
pub fn retimed(dir: &Path, n: usize, rotated: bool) -> Result<(u64, u64), StorageError> {
    const AHEAD: f64 = 1_700_000_010_000.0;
    let name = format!(
        "scale-retimed-{n}-{}",
        if rotated { "rotated" } else { "kept" }
    );
    let (path, store, _) = unanswered(dir, &name, 0)?;
    let behind = crate::fixture::inputs::Inputs::open(&path)?.now;
    store
        .clock()
        .write(value::Time::decode(0.0, AHEAD).ok_or(StorageError::Clock)?);
    let mut ran = Vec::with_capacity(n);
    for at in 0..n {
        let id = format!("held{at}");
        put(&store, &id, at)?;
        let time = store
            .remote()
            .envelope()
            .push(&id)?
            .map(|push| push.mutation_time);
        ran.push((id, time));
    }
    if rotated {
        store.replica().rotate(None)?;
    }
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&notes())?;
    store.clock().write(behind);
    carrying(&store)?;
    let mut wrong = 0;
    for (id, time) in &ran {
        let replayed = store
            .remote()
            .envelope()
            .push(id)?
            .map(|push| push.mutation_time);
        wrong += u64::from(replayed != *time);
    }
    let created = |id: &str| -> Result<Option<f64>, StorageError> {
        Ok(store.remote().envelope().push(id)?.and_then(|push| {
            push.after_images.into_iter().find_map(|image| match image {
                storage::push::Image::Value { creation_time, .. } => Some(creation_time),
                storage::push::Image::Deleted { .. } => None,
            })
        }))
    };
    let mut shown = f64::MIN;
    for (id, _) in &ran {
        shown = shown.max(created(id)?.unwrap_or(f64::MIN));
    }
    put(&store, "later", n)?;
    let below = u64::from(created("later")?.is_none_or(|later| later <= shown));
    store.close()?;
    Ok((wrong, below))
}

/// docs/spec/storage/outbox.md, Seals: `n` calls, each keeping the keyring entries its run signed
/// and the secrets of none, one or two generations it sealed under, of two keyed audiences when
/// two (docs/spec/fields/sealed.yaml, Call). The process ends right after their commits,
/// with no step between, then the store is emptied as a corrupt end empties it and its calls
/// replayed, then each is settled, applied or refused, and the store emptied again. Counts every
/// call whose queued push holds other than what its commit kept after the process end or the
/// replay, and every settled call whose item a later emptying brings back.
pub fn sealed(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let byte = |at: usize| u8::try_from(at % 251).unwrap_or_default();
    let kept = |at: usize| storage::Seals {
        entries: vec![storage::SealEntry {
            root: [byte(at); 32],
            bytes: {
                let mut entry = value::Object::new();
                entry.insert("key", value::Value::Bytes(vec![byte(at); 16]));
                let record = format!("entry {at}").into_bytes();
                entry.insert("record", value::Value::Bytes(record));
                entry.insert("sender", value::Value::String(format!("{at:032x}")));
                value::Value::Object(entry).encode()
            },
        }],
        secrets: (0..at % 3)
            .map(|audience| storage::Secret {
                root: [byte(at + audience); 32],
                key: [byte(at); 16],
                wrapped: vec![byte(at).wrapping_add(1); 48],
            })
            .collect(),
        owed: (0..at % 2)
            .map(|_| storage::KeyringOwed {
                table: "spaces".to_owned(),
                row: format!("spaces|{at}"),
                user: format!("user{at}"),
                verified: false,
                removed: true,
                members: "members".to_owned(),
                member: format!("members|{at}"),
                push: 0,
                at: 0,
                settled: false,
            })
            .collect(),
    };
    let id = |at: usize| format!("sealed{at}");
    let (path, store, _) = unanswered(dir, &format!("scale-sealed-{n}"), 0)?;
    for at in 0..n {
        let pushed = storage::RunPushed {
            seals: kept(at),
            ..storage::RunPushed::default()
        };
        let effects = RunEffects {
            pushed: Some(Box::new(pushed)),
            ..RunEffects::default()
        };
        put_effects(&store, &id(at), at, (effects, "0"))?;
    }
    drop(store);
    let mut wrong = 0;
    let store = reopen(&path, false)?;
    for at in 0..n {
        wrong += u64::from(store.remote().envelope().seals_kept(&id(at))? != kept(at));
    }
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&notes())?;
    carrying(&store)?;
    for at in 0..n {
        wrong += u64::from(store.remote().envelope().seals_kept(&id(at))? != kept(at));
        wrong += u64::from(store.remote().envelope().seals(&id(at))? != kept(at).entries);
        let Some(push) = store.remote().envelope().push(&id(at))? else {
            wrong += 1;
            continue;
        };
        let outcome = if at % 3 == 0 {
            RemoteSettlementOutcome::Rejected {
                rejection: Rejection::Rejected,
                schedules: Vec::new(),
                targets: Vec::new(),
                projections: Vec::new(),
            }
        } else {
            RemoteSettlementOutcome::Applied {
                ids: vec![RemoteIdMap {
                    table: NOTES.to_owned(),
                    server_document_id: super::convex_id(at),
                    local_document_id: note(at),
                }],
                dropped: Vec::new(),
                schedules: Vec::new(),
                projections: Vec::new(),
                revisions: std::sync::Arc::from(Vec::new()),
                committed_at: Some(1),
            }
        };
        settle(&store, &id(at), push.commit_seq, outcome)?;
    }
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&notes())?;
    carrying(&store)?;
    for at in 0..n {
        wrong += u64::from(!store.remote().envelope().seals_kept(&id(at))?.is_empty());
    }
    store.close()?;
    Ok(wrong)
}
