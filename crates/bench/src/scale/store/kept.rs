//! Kept files, emptied and doubled stores, rot and revival.

use crate::HEAP;
use crate::fixture::fresh;
use std::path::Path;
use storage::{
    ColumnDef, EmbeddedStore, FileStoreInput, IndexDef, Rejection, RemoteRowTarget,
    RemoteSettlementOutcome, RunEffects, RunFinish, RunPush, RunStart, RunWrite, StorageError,
    StoreSchema, TableDef, TablePlacement, Value,
};
use value::Object;

use super::{NOTES, ROOM, io, mutate, note, notes, number, reopen, settle, stage, start};

pub(super) const DRAFTS: &str = "drafts";
pub(super) const REVISIONS: &str = "__e_revisions";

pub(super) fn plain(name: &str, placement: TablePlacement) -> std::sync::Arc<TableDef> {
    std::sync::Arc::new(TableDef {
        name: name.to_owned(),
        placement,
        columns: Vec::new(),
        merge_fields: Vec::new(),
        document: None,
        indexes: Vec::new(),
        search_indexes: Vec::new(),
    })
}

pub(super) fn keeping() -> StoreSchema {
    let mut schema = notes();
    schema.tables.push(plain(DRAFTS, TablePlacement::Device));
    schema.tables.push(std::sync::Arc::new(TableDef {
        name: REVISIONS.to_owned(),
        placement: TablePlacement::Replicated,
        columns: vec![ColumnDef {
            name: "revId".to_owned(),
            field: Some("revId".to_owned()),
        }],
        merge_fields: Vec::new(),
        document: None,
        indexes: vec![IndexDef {
            name: "by_revid".to_owned(),
            fields: vec!["revId".to_owned()],
            columns: None,
        }],
        search_indexes: Vec::new(),
    }));
    schema
}

pub(super) fn retyped() -> StoreSchema {
    let mut schema = keeping();
    schema.hash = "2".repeat(64);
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
    let mut drafts = (*plain(DRAFTS, TablePlacement::Device)).clone();
    drafts.document = Some(storage::json::text(&document));
    schema.tables[1] = std::sync::Arc::new(drafts);
    schema
}

pub(in super::super) const KEPT_FILE: u64 = (1 << 20) + 4096;

pub(super) fn kept_bytes(at: usize) -> Vec<u8> {
    let size = if at == 0 {
        usize::try_from(KEPT_FILE).unwrap_or(0)
    } else {
        512
    };
    format!("file {at} ").bytes().cycle().take(size).collect()
}

pub(in super::super) struct Emptied {
    pub(in super::super) rows: u64,
    pub(in super::super) revisions: u64,
    pub(in super::super) files: u64,
    pub(in super::super) bytes: u64,
    pub(in super::super) kept: u64,
    pub(in super::super) keep: Carry,
    pub(in super::super) restored: u64,
    pub(in super::super) restore: Carry,
    pub(in super::super) again: u64,
    pub(in super::super) ahead: u64,
    pub(in super::super) opened: u64,
}

pub(in super::super) struct Carry {
    pub(in super::super) written: [lsm::counted::Tally; 5],
    pub(in super::super) blocks: u64,
    pub(in super::super) peak: u64,
}

pub(super) fn restoring(store: &EmbeddedStore) -> Result<usize, StorageError> {
    store.outbox().restore().map(|restored| restored.written)
}

pub(super) fn counted_carry(
    work: impl FnOnce() -> Result<usize, StorageError>,
) -> Result<(u64, Carry), StorageError> {
    let before = storage::FILES.read();
    let (usage, done) = HEAP.measure(work);
    let after = storage::FILES.read();
    let written = std::array::from_fn(|class| after[class].since(before[class]));
    Ok((
        done? as u64,
        Carry {
            written,
            blocks: usage.blocks,
            peak: usage.peak,
        },
    ))
}

pub(super) fn keeper(
    dir: &Path,
    name: &str,
    held: usize,
) -> Result<(String, EmbeddedStore, Vec<String>), StorageError> {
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
    store.migration().prepare(&keeping())?;
    start(&store)?;
    for at in 0..held {
        let write = RunWrite::Insert {
            table: DRAFTS.to_owned(),
            id: crate::fixture::minted(DRAFTS, at),
            root: true,
        };
        stage(&store, &write, "rank", at)?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    let seq = mutate(&store, "refused", held, true)?;
    let targets = (0..held)
        .map(|at| RemoteRowTarget {
            table: NOTES.to_owned(),
            local_document_id: note(at),
            retain: true,
        })
        .collect();
    settle(
        &store,
        "refused",
        seq,
        RemoteSettlementOutcome::Rejected {
            rejection: Rejection::Rejected,
            schedules: Vec::new(),
            targets,
            projections: Vec::new(),
        },
    )?;
    let mut digests = Vec::with_capacity(held);
    for at in 0..held {
        let stage = store.stage().open()?;
        store.stage().append(stage.stage, &kept_bytes(at))?;
        let time = i64::try_from(at).unwrap_or(i64::MAX);
        let metadata = store.file().write(
            stage.stage,
            FileStoreInput {
                storage_id: crate::fixture::minted("_storage", at),
                content_type: Some("text/plain".to_owned()),
                source: None,
                sha256: None,
                created_time: time,
                updated_time: time,
            },
        )?;
        digests.push(metadata.sha256);
    }
    Ok((path, store, digests))
}

pub(super) fn outbox_fetched() -> u64 {
    storage::FILES.read()[lsm::counted::Class::Outbox as usize].fetched
}

/// docs/spec/storage/outbox.md, Kept, Restored
pub(in super::super) fn emptied(dir: &Path, held: usize) -> Result<Emptied, StorageError> {
    let (path, store, digests) = keeper(dir, &format!("scale-kept-{held}"), held)?;
    let (kept, keep) = counted_carry(|| store.outbox().keep())?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    let ahead = storage::AHEAD.load(std::sync::atomic::Ordering::Relaxed);
    let (restored, restore) = counted_carry(|| restoring(&store))?;
    let ahead = storage::AHEAD.load(std::sync::atomic::Ordering::Relaxed) - ahead;
    let again = restoring(&store)? as u64;
    let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or_default();
    let revisions = u64::try_from(store.doc().count().read(REVISIONS)?).unwrap_or_default();
    let mut files = 0;
    let mut bytes = 0;
    for (at, digest) in digests.iter().enumerate() {
        let id = crate::fixture::minted("_storage", at);
        let held = store.upload().read(&id)?.is_some();
        let same = store
            .file()
            .read(&id)?
            .is_some_and(|metadata| metadata.sha256 == *digest);
        files += u64::from(held);
        bytes += u64::from(held && same);
    }
    store.close()?;
    drop(store);
    let before = outbox_fetched();
    let store = reopen(&path, false)?;
    let opened = outbox_fetched() - before;
    store.close()?;
    Ok(Emptied {
        rows,
        revisions,
        files,
        bytes,
        kept,
        keep,
        restored,
        restore,
        again,
        ahead,
        opened,
    })
}

/// docs/spec/storage/outbox.md, Kept
pub(in super::super) fn unkept(dir: &Path, held: usize) -> Result<(bool, u64), StorageError> {
    let (path, store, _) = keeper(dir, &format!("scale-unkept-{held}"), held)?;
    storage::FILES.fill(64 * 1024);
    let failed = store.outbox().keep().is_err();
    storage::FILES.fill(0);
    start(&store)?;
    for at in 0..held {
        let write = RunWrite::Delete {
            table: DRAFTS.to_owned(),
            id: crate::fixture::minted(DRAFTS, at),
            root: true,
        };
        store.run().write(&write, ROOM, &[])?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    store.close()?;
    drop(store);
    let store = reopen(&path, false)?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore()?;
    let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or_default();
    store.close()?;
    Ok((failed, rows))
}

/// docs/spec/storage/outbox.md, Kept, Restored: one file of `size` bytes awaiting upload, kept
/// and then restored, each counted; and whether it came back whole.
pub(in super::super) fn filed(
    dir: &Path,
    size: usize,
) -> Result<(Carry, Carry, bool), StorageError> {
    let path = fresh(dir, &format!("scale-filed-{size}"));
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
    let stage = store.stage().open()?;
    let piece: Vec<u8> = b"a filed file "
        .iter()
        .copied()
        .cycle()
        .take(64 * 1024)
        .collect();
    let mut left = size;
    while left > 0 {
        let take = left.min(piece.len());
        store.stage().append(stage.stage, &piece[..take])?;
        left -= take;
    }
    let id = crate::fixture::minted("_storage", 0);
    let metadata = store.file().write(
        stage.stage,
        FileStoreInput {
            storage_id: id.clone(),
            content_type: Some("text/plain".to_owned()),
            source: None,
            sha256: None,
            created_time: 0,
            updated_time: 0,
        },
    )?;
    let (_, keep) = counted_carry(|| store.outbox().keep())?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    let (_, restore) = counted_carry(|| restoring(&store))?;
    let whole = store
        .file()
        .read(&id)?
        .is_some_and(|held| held.sha256 == metadata.sha256);
    store.close()?;
    Ok((keep, restore, whole))
}

/// docs/spec/storage/outbox.md, Kept: the outbox bytes an open and its restore read in a
/// partition other than the one whose `held` rows, revisions and files are kept.
pub(in super::super) fn elsewhere(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, _) = keeper(dir, &format!("scale-elsewhere-{held}"), held)?;
    store.outbox().keep()?;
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
    store.migration().prepare(&keeping())?;
    store.outbox().restore()?;
    store.close()?;
    drop(store);
    let before = outbox_fetched();
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "other",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore()?;
    let read = outbox_fetched() - before;
    store.close()?;
    Ok(read)
}

pub(super) fn body(size: usize) -> Value {
    Value::String("x".repeat(size))
}

pub(super) fn drafted(
    store: &EmbeddedStore,
    held: usize,
    insert: bool,
    rank: usize,
    fill: usize,
) -> Result<(), StorageError> {
    start(store)?;
    for at in 0..held {
        let id = crate::fixture::minted(DRAFTS, at);
        let write = if insert {
            RunWrite::Insert {
                table: DRAFTS.to_owned(),
                id,
                root: true,
            }
        } else {
            RunWrite::Patch {
                table: DRAFTS.to_owned(),
                id,
                unset: Vec::new(),
                time: None,
                root: true,
            }
        };
        let mut row = Object::new();
        row.insert("rank", number(rank));
        row.insert("body", body(fill));
        store
            .run()
            .write(&write, ROOM, &Value::Object(row).encode())?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

pub(super) fn older(store: &EmbeddedStore, held: usize) -> Result<u64, StorageError> {
    let mut older = 0;
    for at in 0..held {
        let Some(image) = store
            .doc()
            .image(DRAFTS, &crate::fixture::minted(DRAFTS, at))?
        else {
            continue;
        };
        if let Value::Object(fields) = &image {
            older += u64::from(fields.get("rank") == Some(&number(1)));
        }
    }
    Ok(older)
}

pub(in super::super) fn doubled(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-doubled-{held}"));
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
    drafted(&store, held, true, 1, storage::STEP)?;
    store.outbox().keep()?;
    drafted(&store, held, false, 2, storage::STEP)?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore()?;
    let older = older(&store, held)?;
    store.close()?;
    Ok(older)
}

/// docs/spec/storage/outbox.md, Restored. The disk fills between the copies: every write past
/// [`FULL`] fails, which the older copy's small rows never make and the newer copy's rows, whose
/// frames the log writes a window at a time, each do.
pub(in super::super) fn doubled_full(dir: &Path, held: usize) -> Result<u64, StorageError> {
    const FULL: usize = storage::STEP / 16;
    let path = fresh(dir, &format!("scale-doubled-full-{held}"));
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
    drafted(&store, held, true, 1, FULL / 16)?;
    store.outbox().keep()?;
    drafted(&store, held, false, 2, 2 * storage::STEP)?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    storage::FILES.fill(FULL as u64);
    let failed = store.outbox().restore().is_err();
    storage::FILES.fill(0);
    store.outbox().restore()?;
    let left = older(&store, held)?;
    store.close()?;
    if !failed {
        return Err(StorageError::Invariant(
            "the probe's restore did not fail between its copies".to_owned(),
        ));
    }
    Ok(left)
}

pub(super) fn rot(path: &str, frame: usize, length: bool) -> Result<(), StorageError> {
    for name in [
        format!("{path}-outbox-kept-0"),
        format!("{path}-outbox-kept-1"),
    ] {
        let Ok(mut bytes) = std::fs::read(&name) else {
            continue;
        };
        if bytes.is_empty() {
            continue;
        }
        let mut at = 0;
        for _ in 0..frame {
            let head: [u8; 4] = bytes[at..at + 4]
                .try_into()
                .map_err(|_| StorageError::Invariant("the probe's frame is short".to_owned()))?;
            at += 4 + lsm::NONCE + lsm::TAG + u32::from_be_bytes(head) as usize;
        }
        bytes[if length { at } else { at + 4 + lsm::NONCE }] ^= 0x40;
        std::fs::write(&name, bytes).map_err(|error| io(&error))?;
        return Ok(());
    }
    Err(StorageError::Invariant(
        "the probe's store kept nothing".to_owned(),
    ))
}

pub(in super::super) struct Rotted {
    pub(in super::super) refused: u64,
    pub(in super::super) written: u64,
    pub(in super::super) damaged: u64,
    pub(in super::super) later: u64,
    pub(in super::super) refused_later: u64,
}

/// docs/spec/storage/outbox.md, Damaged
pub(in super::super) fn rotted(
    dir: &Path,
    held: usize,
    length: bool,
) -> Result<Rotted, StorageError> {
    let (path, store, _) = keeper(dir, &format!("scale-rotted-{held}-{length}"), held)?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    rot(&path, held / 2, length)?;
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    let restored = store.outbox().restore();
    let refused = u64::from(restored.is_err());
    let (written, damaged) = restored.map_or((0, 0), |restored| {
        (restored.written as u64, restored.damaged as u64)
    });
    let later = u64::from(mutate(&store, "later", 1, true).is_ok());
    store.close()?;
    drop(store);
    let store = reopen(&path, false)?;
    store.migration().prepare(&keeping())?;
    let refused_later = u64::from(store.outbox().restore().is_err());
    store.close()?;
    Ok(Rotted {
        refused,
        written,
        damaged,
        later,
        refused_later,
    })
}

/// docs/spec/storage/outbox.md, Damaged
pub(in super::super) fn revived(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-revived-{held}"));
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
    drafted(&store, held, true, 1, storage::STEP)?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    rot(&path, held - 1, false)?;
    let store = reopen(&path, false)?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore().ok();
    start(&store)?;
    for at in 0..held {
        let write = RunWrite::Delete {
            table: DRAFTS.to_owned(),
            id: crate::fixture::minted(DRAFTS, at),
            root: true,
        };
        store.run().write(&write, ROOM, &[])?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    store.outbox().restore().ok();
    let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or_default();
    store.close()?;
    Ok(rows)
}

pub(in super::super) struct Argued {
    pub(in super::super) commit: u64,
    pub(in super::super) open: u64,
    pub(in super::super) resident: i64,
}

pub(in super::super) fn argued(
    dir: &Path,
    size: usize,
    calls: usize,
    row: bool,
    receipt: bool,
) -> Result<Argued, StorageError> {
    let path = fresh(dir, &format!("scale-argued-{size}-{calls}-{row}-{receipt}"));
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
    let mut commit = 0;
    for at in 0..calls {
        let args = Value::Object(Object::from([("body".to_owned(), body(size))]));
        let mut fields = Object::new();
        fields.insert("body", body(if row { size } else { 8 }));
        let encoded = Value::Object(fields).encode();
        let (usage, done) = HEAP.measure(|| -> Result<(), StorageError> {
            store.run().start(RunStart {
                device: false,
                args: Some(args),
                call: receipt.then(|| storage::RunCall {
                    mutation_id: format!("argued{at}"),
                    owner: "worker".to_owned(),
                    carried: false,
                }),
                push: Some(RunPush {
                    mutation_id: format!("argued{at}"),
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
            store.run().write(&write, ROOM, &encoded)?;
            store.run().finish(RunFinish::Returned {
                result: receipt.then_some(Value::Null),
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            })?;
            Ok(())
        });
        done?;
        commit = usage.peak;
    }
    store.close()?;
    drop(store);
    let (usage, opened) = HEAP.measure(|| reopen(&path, false));
    let store = opened?;
    store.migration().prepare(&notes())?;
    store.close()?;
    Ok(Argued {
        commit,
        open: usage.peak,
        resident: usage.live,
    })
}

/// docs/spec/storage/outbox.md, Restored
pub(in super::super) fn retyping(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, _) = keeper(dir, &format!("scale-retyped-{held}"), held)?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&retyped())?;
    store.outbox().restore()?;
    let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or_default();
    store.close()?;
    Ok(rows)
}
