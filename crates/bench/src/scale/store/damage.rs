//! Torn, stale and failed stores, carries, clears and wipes.

use crate::fixture::fresh;
use std::path::Path;
use storage::{
    EmbeddedStore, RemoteSettlementOutcome, RunEffects, RunFinish, RunPush, RunStart, RunWrite,
    StorageError, StoreSchema, TableDef, TablePlacement, Value,
};
use value::Object;

use super::{DRAFTS, NOTES, keeper, keeping, note, notes, settle, stage};

#[derive(Clone, Copy)]
pub(in super::super) enum Damage {
    Header,
    Frame,
}

pub(in super::super) fn put(
    store: &EmbeddedStore,
    mutation: &str,
    at: usize,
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

pub(super) fn epoch(path: &str) -> Result<u64, StorageError> {
    let (_, bytes) = newer(path)?;
    Ok(bytes
        .get(12..20)
        .and_then(|epoch| <[u8; 8]>::try_from(epoch).ok())
        .map_or_default(u64::from_be_bytes))
}

/// docs/spec/storage/outbox.md, Stale and Key: `held` calls answered, then the outbox written again
/// as format 7 with every `settled` frame torn, as a build before this one leaves it when a power
/// cut keeps the store's log and loses the outbox's settlements. Answers the calls that file holds
/// live and those an open queues again.
pub(in super::super) fn settled_torn(dir: &Path, held: usize) -> Result<(u64, u64), StorageError> {
    let path = fresh(dir, &format!("scale-settled-torn-{held}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let open = || {
        EmbeddedStore::open(
            &path,
            "selector",
            "identity",
            inputs.entropy,
            crate::KEY,
            inputs.now,
        )
    };
    let store = open()?;
    store.migration().prepare(&notes())?;
    store.outbox().carried()?;
    for at in 0..held {
        let mutation = format!("held{at}");
        let seq = put(&store, &mutation, at)?;
        applied(&store, &mutation, seq)?;
    }
    store.wal().fence_write()?;
    store.close()?;
    drop(store);
    let torn = storage::unsettled(&path, crate::KEY)?;
    let store = open()?;
    let carried = store.outbox().carry()?;
    store.close()?;
    let again = carried
        .iter()
        .filter(|call| call.id.starts_with("held"))
        .count() as u64;
    Ok((torn, again))
}

/// docs/spec/storage/outbox.md, Stale: the held calls an open, and an open emptied first, queue
/// again after `damage` to the newer file, each settled after a compaction left it in the older.
pub(in super::super) fn stale(
    dir: &Path,
    held: usize,
    damage: Damage,
) -> Result<(u64, u64), StorageError> {
    let label = match damage {
        Damage::Header => "header",
        Damage::Frame => "frame",
    };
    let path = fresh(dir, &format!("scale-stale-{label}-{held}"));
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
    let mut seqs = Vec::with_capacity(held);
    for at in 0..held {
        seqs.push(put(&store, &format!("held{at}"), at)?);
    }
    let first = epoch(&path)?;
    let mut at = held;
    while epoch(&path)? == first {
        let mutation = format!("trip{at}");
        let seq = put(&store, &mutation, at)?;
        applied(&store, &mutation, seq)?;
        at += 1;
    }
    for _ in 0..8 {
        let mutation = format!("trip{at}");
        let seq = put(&store, &mutation, at)?;
        applied(&store, &mutation, seq)?;
        at += 1;
    }
    for (at, seq) in seqs.into_iter().enumerate() {
        applied(&store, &format!("held{at}"), seq)?;
    }
    store.wal().fence_write()?;
    store.close()?;
    drop(store);
    let (name, mut bytes) = newer(&path)?;
    let at = match damage {
        Damage::Header => vec![0, storage::COPY],
        Damage::Frame => {
            let region = bytes
                .get(20..28)
                .and_then(|region| <[u8; 8]>::try_from(region).ok())
                .map_or_default(u64::from_be_bytes);
            vec![usize::try_from(storage::FRAMES as u64 + region + 8).unwrap_or(usize::MAX)]
        }
    };
    for at in at {
        let byte = bytes.get_mut(at).ok_or_else(|| {
            StorageError::Invariant("the probe's damage lies past the file".to_owned())
        })?;
        *byte ^= 0xff;
    }
    std::fs::write(&name, &bytes).map_err(|error| io(&error))?;
    let copy = fresh(dir, &format!("scale-stale-{label}-{held}-emptied"));
    for entry in
        std::fs::read_dir(Path::new(&path).parent().unwrap_or(dir)).map_err(|error| io(&error))?
    {
        let entry = entry.map_err(|error| io(&error))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(rest) = name.strip_prefix("store") {
            std::fs::copy(entry.path(), format!("{copy}{rest}")).map_err(|error| io(&error))?;
        }
    }
    let replayed = |store: EmbeddedStore| -> Result<u64, StorageError> {
        let carried = store.outbox().carry()?;
        store.close()?;
        Ok(carried
            .iter()
            .filter(|call| call.id.starts_with("held"))
            .count() as u64)
    };
    let intact = replayed(EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?)?;
    let emptied = replayed(EmbeddedStore::open_emptied(
        &copy,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?)?;
    Ok((intact, emptied))
}

pub(in super::super) fn image(path: &str, copy: &str) -> Result<(), StorageError> {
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
    let carried = store.outbox().carry()?;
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
            inputs.entropy,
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
    schema.tables = vec![std::sync::Arc::new(TableDef {
        name: NOTES.to_owned(),
        placement: TablePlacement::Device,
        columns: Vec::new(),
        merge_fields: Vec::new(),
        document: None,
        indexes: Vec::new(),
        search_indexes: Vec::new(),
    })];
    schema
}

/// docs/spec/storage/outbox.md, Stale: the applied calls a reopen queues again after a power cut
/// kept their NORMAL settlements and the outbox only as the fence before them left it.
pub(in super::super) fn unsettled(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, seqs) = unanswered(dir, &format!("scale-unsettled-{held}"), held)?;
    store.wal().fence_write()?;
    let fenced = (0..2)
        .map(|at| std::fs::read(format!("{path}-outbox-{at}")).map_err(|error| io(&error)))
        .collect::<Result<Vec<_>, _>>()?;
    for (at, seq) in seqs.into_iter().enumerate() {
        applied(&store, &format!("held{at}"), seq)?;
    }
    let copy = fresh(dir, &format!("scale-unsettled-{held}-cut"));
    image(&path, &copy)?;
    for (at, bytes) in fenced.iter().enumerate() {
        std::fs::write(format!("{copy}-outbox-{at}"), bytes).map_err(|error| io(&error))?;
    }
    store.close()?;
    requeued(&reopen(&copy, false)?)
}

pub(in super::super) fn stranded(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-stranded-{held}"), held)?;
    store.close()?;
    drop(store);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open_emptied(
        &path,
        "selector",
        "other",
        inputs.entropy,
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

/// docs/spec/storage/outbox.md, Stale
pub(in super::super) fn uncarried(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-uncarried-{held}"), held)?;
    store.close()?;
    drop(store);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open_emptied(
        &path,
        "selector",
        "other",
        inputs.entropy,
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

pub(in super::super) struct Failing {
    pub(in super::super) runs: u64,
    pub(in super::super) failed: u64,
    pub(in super::super) codes: u64,
    pub(in super::super) calls: u64,
    pub(in super::super) rows: u64,
    pub(in super::super) twice: u64,
}

pub(super) fn carrying(store: &EmbeddedStore, held: usize) -> Result<usize, StorageError> {
    for (at, call) in store.outbox().carry()?.into_iter().enumerate() {
        let inserts = call
            .inserts
            .iter()
            .map(|(table, _)| crate::fixture::minted(table, held + at))
            .collect();
        store.outbox().replay(storage::Replayed {
            id: call.id,
            id_paths: Vec::new(),
            inserts,
            schema_hash: "1".repeat(64),
            module_graph_hash: "0".repeat(64),
        })?;
    }
    store.outbox().carried()?;
    store.outbox().restore().map(|restored| restored.written)
}

pub(in super::super) fn carry_failing(dir: &Path, held: usize) -> Result<Failing, StorageError> {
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
    let mut tally = Failing {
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
        let carried = carrying(&store, held);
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
        carrying(&store, held)?;
        let queued = store.remote().pending().queued()?.count as u64;
        let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or(u64::MAX);
        tally.calls += store.outbox().carry()?.len() as u64 + (held as u64).saturating_sub(queued);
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
pub(in super::super) struct Cleared {
    /// Calls a carry queued again while their pushes stayed queued, each a second send.
    pub(in super::super) requeued: u64,
    /// Pushes the clear kept queued, which go under the kept replica.
    pub(in super::super) queued: u64,
    /// Calls queued or live in the outbox once their pushes were answered, the store reopened.
    pub(in super::super) left: u64,
    /// Calls a carry queued again after a clear of a partition whose queue an emptying took.
    pub(in super::super) unpushed: u64,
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
pub(in super::super) fn cleared(dir: &Path, held: usize) -> Result<Cleared, StorageError> {
    let (path, store, seqs) = unanswered(dir, &format!("scale-cleared-{held}"), held)?;
    store.identity().clear()?;
    let again = store
        .outbox()
        .carry()?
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
    store.identity().clear()?;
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
    let outbox = storage::FILES.read()[lsm::counted::Class::Outbox as usize];
    outbox.syncs + outbox.orders
}

/// docs/spec/storage/outbox.md, Stale: the unsent writes of a power cut that kept the log through a
/// clear before its carry, and the outbox only as its last order left it: the calls a carry queued
/// again, the pushes the clear kept queued (docs/spec/sync/auth/partitions.yaml, Clear), and
/// what is owed of them once answered.
pub(in super::super) fn wiped(dir: &Path, held: usize) -> Result<(u64, u64, u64), StorageError> {
    let (path, store, seqs) = unanswered(dir, &format!("scale-wiped-{held}"), held)?;
    let seq = put(&store, "done", held)?;
    store.wal().fence_write()?;
    let mut kept = outboxes(&path)?;
    applied(&store, "done", seq)?;
    let ordered = outbox_ordered();
    store.identity().clear()?;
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
        .carry()?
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

/// docs/spec/storage/outbox.md, Validator: the replays refused once notes are no longer replicated.
pub(in super::super) fn unplaced(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, _) = unanswered(dir, &format!("scale-unplaced-{held}"), held)?;
    store.close()?;
    let store = reopen(&path, true)?;
    store.migration().prepare(&local())?;
    let mut refused = 0;
    for (at, call) in store.outbox().carry()?.into_iter().enumerate() {
        let inserts = call
            .inserts
            .iter()
            .map(|(table, _)| crate::fixture::minted(table, held + at))
            .collect();
        let replayed = store.outbox().replay(storage::Replayed {
            id: call.id,
            id_paths: Vec::new(),
            inserts,
            schema_hash: "1".repeat(64),
            module_graph_hash: "0".repeat(64),
        });
        refused += u64::from(replayed.is_err());
    }
    store.close()?;
    Ok(refused)
}

/// docs/spec/storage/migration.md, Policy: the cut calls queued again by an emptied store after
/// the migration failed past its policy, after it cut over, and by a copy then emptied.
pub(in super::super) fn cut(dir: &Path, held: usize) -> Result<(u64, u64, u64), StorageError> {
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
    let replayed = requeued(&store)?;
    let copy = fresh(dir, &format!("scale-cutover-{held}-emptied"));
    image(&path, &copy)?;
    let emptied = requeued(&reopen(&copy, true)?)?;
    Ok((failed, replayed, emptied))
}
