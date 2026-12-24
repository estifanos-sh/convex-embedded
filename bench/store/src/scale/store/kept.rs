//! Kept files, emptied and doubled stores, rot and revival.

use crate::HEAP;
use crate::fixture::fresh;
use std::path::Path;
use storage::{
    EmbeddedStore, FileStoreInput, Rejection, RemoteIdMap, RemoteRowTarget,
    RemoteSettlementOutcome, RunEffects, RunFinish, RunPush, RunStart, RunWrite, StorageError,
    StoreSchema, TableDef, TablePlacement, Value,
};
use value::Object;

use super::{NOTES, ROOM, io, mutate, note, notes, number, reopen, settle, stage, start};

pub(super) const DRAFTS: &str = "drafts";
pub(super) use crate::fixture::device::REVISIONS;

pub(super) fn plain(name: &str, placement: TablePlacement) -> std::sync::Arc<TableDef> {
    std::sync::Arc::new(TableDef {
        name: name.to_owned(),
        placement,
        columns: Vec::new(),
        merge_fields: Vec::new(),
        document: None,
        indexes: Vec::new(),
        search_indexes: Vec::new(),
        vector_indexes: Vec::new(),
        staged_vectors: Vec::new(),
        scope: None,
    })
}

pub(super) fn keeping() -> StoreSchema {
    let mut schema = notes();
    schema.tables.push(plain(DRAFTS, TablePlacement::Device));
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
    if let Some(held) = schema.tables.iter_mut().find(|held| held.name == DRAFTS) {
        *held = std::sync::Arc::new(drafts);
    }
    schema
}

pub const KEPT_FILE: u64 = (1 << 20) + 4096;

pub(super) fn kept_bytes(at: usize) -> Vec<u8> {
    let size = if at == 0 {
        usize::try_from(KEPT_FILE).unwrap_or(0)
    } else {
        512
    };
    format!("file {at} ").bytes().cycle().take(size).collect()
}

pub struct Emptied {
    pub rows: u64,
    pub refusals: Refusals,
    pub files: u64,
    pub bytes: u64,
    pub kept: u64,
    pub keep: Carry,
    pub restored: u64,
    pub restore: Carry,
    pub again: u64,
    pub ahead: u64,
    pub opened: u64,
}

/// The refusals a store keeps and the notices that show them (docs/spec/mutations/revisions.yaml,
/// Refused).
pub struct Refusals {
    /// The `rejected` revisions held.
    pub held: u64,
    /// The places of a `rejected` revision without exactly one notice, which names a newest one
    /// there, and the notices of a place holding none.
    pub misshown: u64,
}

impl Refusals {
    fn read(store: &EmbeddedStore) -> Result<Self, StorageError> {
        /// What each place holds: its revisions, and the revision each notice names, by the time
        /// written on each.
        #[derive(Default)]
        struct Place {
            refused: Vec<(f64, String)>,
            noticed: Vec<(f64, String)>,
        }
        let (rows, _) = store.doc().page().read(&storage::ReadSpec {
            table: REVISIONS.to_owned(),
            index: None,
            bounds: None,
            order: storage::Order::Asc,
            page_size: None,
            resume_after_key: None,
        })?;
        let mut places = std::collections::BTreeMap::<String, Place>::new();
        for row in rows.iter() {
            let row = Value::decode(row.bytes)
                .map_err(|refusal| StorageError::Invariant(refusal.to_string()))?;
            let text = |name: &str| {
                let field = row.get(name).and_then(Value::as_str);
                field.unwrap_or_default().to_owned()
            };
            let Some(Value::Float64(at)) = row.get("createdAt") else {
                return Err(StorageError::Invariant("a revision has no time".to_owned()));
            };
            let place = places.entry(text("place")).or_default();
            match text("origin").as_str() {
                "rejected" => place.refused.push((*at, text("revId"))),
                "unseen" => place.noticed.push((*at, text("refused"))),
                _ => {}
            }
        }
        let shown = |place: &Place| {
            let newest = place.refused.iter().map(|(at, _)| *at).reduce(f64::max);
            match (newest, place.noticed.as_slice()) {
                (None, []) => true,
                (Some(newest), [notice]) => {
                    notice.0.total_cmp(&newest).is_eq() && place.refused.contains(notice)
                }
                _ => false,
            }
        };
        Ok(Self {
            held: places
                .values()
                .map(|place| place.refused.len() as u64)
                .sum(),
            misshown: places.values().filter(|place| !shown(place)).count() as u64,
        })
    }
}

pub struct Carry {
    pub written: [lsm::counted::Tally; lsm::counted::Class::ALL.len()],
    pub blocks: u64,
    pub peak: u64,
}

pub(super) fn restoring(store: &EmbeddedStore) -> Result<usize, StorageError> {
    store
        .outbox()
        .restore_all()
        .map(|restored| restored.written)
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
            table: NOTES,
            local_document_id: note(at).into(),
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
                sha256: None,
                created_time: time,
                updated_time: time,
            },
        )?;
        digests.push(metadata.sha256);
    }
    Ok((path, store, digests))
}

/// The bytes the outbox's files have read, its files of calls and its kept files alike.
pub(super) fn outbox_fetched() -> u64 {
    let files = storage::FILES.read();
    files[lsm::counted::Class::Outbox as usize].fetched + kept_fetched()
}

/// The bytes the outbox's kept files have read (docs/spec/storage/outbox.md, Shelved).
pub(super) fn kept_fetched() -> u64 {
    storage::FILES.read()[lsm::counted::Class::Kept as usize].fetched
}

/// docs/spec/storage/outbox.md, Kept, Restored
pub fn emptied(dir: &Path, held: usize) -> Result<Emptied, StorageError> {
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
    let refusals = Refusals::read(&store)?;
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
        refusals,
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

/// What a store emptied by a keep that began amid a due compaction lacks once restored ([`amid`]).
pub struct Amid {
    /// Files waiting to upload.
    pub files: u64,
    /// Hosted ids that no longer name the device id they were paired with.
    pub pairs: u64,
}

/// docs/spec/storage/outbox.md, Kept, Compact: the waiting files and id pairs that an emptying loses,
/// its keep beginning with a compaction due, local rows for it to move, no kept run named and the
/// outbox's rows held, as an account's carry leaves them.
pub fn amid(dir: &Path, held: usize) -> Result<Amid, StorageError> {
    const DRAFTED: usize = 40;
    let (path, store, digests) = keeper(dir, &format!("scale-amid-{held}"), held)?;
    let named: Vec<RemoteIdMap> = (held..2 * held)
        .map(|at| RemoteIdMap {
            table: NOTES.to_owned(),
            server_document_id: super::convex_id(at),
            local_document_id: note(at),
        })
        .collect();
    store.id().name(&named)?;
    for rank in 0..DRAFTED {
        drafted(&store, 1, false, rank, &noise(storage::STEP))?;
    }
    for _ in 0..DRAFTED {
        store.maintenance().step(64)?;
    }
    store.outbox().carry(&[], &[])?;
    store.replica().fence()?;
    let laid = store.maintenance().outbox_anatomy()?;
    if laid.dead < laid.live {
        return Err(StorageError::Invariant(format!(
            "the probe's compaction is not due: {} bytes dead, {} live",
            laid.dead, laid.live
        )));
    }
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore_all()?;
    let mut lost = Amid { files: 0, pairs: 0 };
    for (at, digest) in digests.iter().enumerate() {
        let id = crate::fixture::minted("_storage", at);
        let whole = store
            .file()
            .read(&id)?
            .is_some_and(|metadata| metadata.sha256 == *digest);
        lost.files += u64::from(!whole || store.upload().read(&id)?.is_none());
    }
    for pair in &named {
        let hosted = value::RowId::decode(&pair.server_document_id)
            .ok_or_else(|| StorageError::Invariant("the probe's hosted id is none".to_owned()))?;
        lost.pairs += u64::from(store.id().lineage(NOTES, hosted)? != pair.local_document_id);
    }
    store.close()?;
    Ok(lost)
}

/// docs/spec/storage/outbox.md, Kept
pub fn unkept(dir: &Path, held: usize) -> Result<(bool, u64), StorageError> {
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
    store.outbox().restore_all()?;
    let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or_default();
    store.close()?;
    Ok((failed, rows))
}

/// docs/spec/storage/outbox.md, Withdrawn: what a replicated mutation of `held` rows answered at
/// its call once a full disk refused its write, and what it left.
pub struct Unwritten {
    pub code: Option<&'static str>,
    pub refusal: Option<&'static str>,
    pub ended: bool,
    pub rows: u64,
    pub queued: u64,
    pub later: bool,
}

fn pushed(store: &EmbeddedStore, id: &str, held: usize, body: &Value) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: id.to_owned(),
            function: "notes:put".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    for at in 0..held {
        let write = RunWrite::Insert {
            table: NOTES.to_owned(),
            id: note(at),
            root: true,
        };
        let mut row = Object::new();
        row.insert("text", body.clone());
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

/// docs/spec/storage/outbox.md, Withdrawn: a full disk with less room than one piece of the
/// outbox's frame refuses the write that would grow the file past it; the cut of what the write
/// laid overwrites bytes the file already holds, which such a disk takes.
pub fn unwritten(dir: &Path, held: usize) -> Result<Unwritten, StorageError> {
    const FULL: usize = storage::STEP / 16;
    let path = fresh(dir, &format!("scale-unwritten-{held}"));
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
    storage::FILES.fill(FULL as u64);
    let refused = pushed(&store, "refused", held, &noise(2 * storage::STEP)).err();
    storage::FILES.fill(0);
    let ended = store.ended();
    let later = !ended && pushed(&store, "later", 0, &body(16)).is_ok();
    drop(store);
    let store = reopen(&path, false)?;
    store.migration().prepare(&keeping())?;
    let rows = u64::try_from(store.doc().count().read(NOTES)?).unwrap_or_default();
    let queued = store
        .outbox()
        .carry(&[], &[])?
        .replays
        .iter()
        .filter(|call| call.id == "refused")
        .count() as u64;
    store.close()?;
    Ok(Unwritten {
        code: refused.as_ref().map(StorageError::code),
        refusal: refused.as_ref().and_then(StorageError::refusal),
        ended,
        rows,
        queued,
        later,
    })
}

/// docs/spec/storage/outbox.md, Kept, Restored: one file of `size` bytes awaiting upload, kept
/// and then restored, each counted; and whether it came back whole.
pub fn filed(dir: &Path, size: usize) -> Result<(Carry, Carry, bool), StorageError> {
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

/// docs/spec/storage/outbox.md, Kept, Shelved: the bytes of the kept files an open and its restore
/// read in a partition other than the one whose `held` rows, revisions and files are kept.
pub fn elsewhere(dir: &Path, held: usize) -> Result<u64, StorageError> {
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
    store.outbox().restore_all()?;
    store.close()?;
    drop(store);
    let before = kept_fetched();
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "other",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore_all()?;
    let read = kept_fetched() - before;
    store.close()?;
    Ok(read)
}

pub(super) fn body(size: usize) -> Value {
    Value::String("x".repeat(size))
}

/// `size` chars the outbox's packer cannot shrink, so the bytes a write carries are about the
/// row's own: a full disk then meets them (docs/spec/storage/outbox.md, Batch).
pub(super) fn noise(size: usize) -> Value {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let text = (0..size)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            char::from(ALPHABET[(state >> 58) as usize])
        })
        .collect();
    Value::String(text)
}

pub(super) fn drafted(
    store: &EmbeddedStore,
    held: usize,
    insert: bool,
    rank: usize,
    body: &Value,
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
                root: true,
            }
        };
        let mut row = Object::new();
        row.insert("rank", number(rank));
        row.insert("body", body.clone());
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

pub fn doubled(dir: &Path, held: usize) -> Result<u64, StorageError> {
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
    drafted(&store, held, true, 1, &body(storage::STEP))?;
    store.outbox().keep()?;
    drafted(&store, held, false, 2, &body(storage::STEP))?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore_all()?;
    let older = older(&store, held)?;
    store.close()?;
    Ok(older)
}

/// docs/spec/storage/outbox.md, Restored. The disk fills between the copies: every write that
/// would grow a file by more than [`FULL`] fails, which the older copy's small rows never make and
/// the newer copy's rows, whose frames the log writes a window at a time, each do: [`noise`], for
/// a batch the packer shrinks to less than [`FULL`] would write past the full disk unmet.
pub fn doubled_full(dir: &Path, held: usize) -> Result<u64, StorageError> {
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
    drafted(&store, held, true, 1, &body(FULL / 16))?;
    store.outbox().keep()?;
    drafted(&store, held, false, 2, &noise(2 * storage::STEP))?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    storage::FILES.fill(FULL as u64);
    let failed = store.outbox().restore_all().is_err();
    storage::FILES.fill(0);
    // The next open's restore reads the kept copy again (docs/spec/storage/end.md, Reopen).
    drop(store);
    let store = reopen(&path, false)?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore_all()?;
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

pub struct Rotted {
    pub refused: u64,
    pub written: u64,
    pub damaged: u64,
    pub later: u64,
    pub refused_later: u64,
}

/// docs/spec/storage/outbox.md, Damaged
pub fn rotted(dir: &Path, held: usize, length: bool) -> Result<Rotted, StorageError> {
    let (path, store, _) = keeper(dir, &format!("scale-rotted-{held}-{length}"), held)?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    rot(&path, held / 2, length)?;
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    let restored = store.outbox().restore_all();
    let refused = u64::from(restored.is_err());
    let (written, damaged) = restored.map_or((0, 0), |restored| {
        (restored.written as u64, restored.damaged as u64)
    });
    let later = u64::from(mutate(&store, "later", 1, true).is_ok());
    store.close()?;
    drop(store);
    let store = reopen(&path, false)?;
    store.migration().prepare(&keeping())?;
    let refused_later = u64::from(store.outbox().restore_all().is_err());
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
pub fn revived(dir: &Path, held: usize) -> Result<u64, StorageError> {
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
    drafted(&store, held, true, 1, &noise(storage::STEP))?;
    drafted(&store, held, false, 2, &noise(storage::STEP))?;
    store.close()?;
    drop(store);
    // docs/spec/storage/outbox.md, Kept, Compact
    let store = reopen(&path, false)?;
    store.migration().prepare(&keeping())?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    rot(&path, held - 1, false)?;
    let store = reopen(&path, false)?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore_all().ok();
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
    store.outbox().restore_all().ok();
    let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or_default();
    store.close()?;
    Ok(rows)
}

/// docs/spec/storage/outbox.md, Restored
pub fn retyping(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (path, store, _) = keeper(dir, &format!("scale-retyped-{held}"), held)?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&retyped())?;
    store.outbox().restore_all()?;
    let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or_default();
    store.close()?;
    Ok(rows)
}

/// Where the kept items of a partition lie as it is cleared (docs/spec/storage/outbox.md, Kept).
#[derive(Clone, Copy)]
pub enum Laid {
    /// All as records in the file of calls.
    Records,
    /// All in the kept file, a compaction having moved them.
    Runs,
    /// All in the kept file, and each written again since, as a record.
    Both,
}

/// What a restore wrote back after a clear (docs/spec/sync/auth/partitions.yaml, Clear).
#[derive(Default)]
pub struct Returned {
    /// Local rows and `rejected` revisions of the cleared partition that stand once a schema change
    /// owes a restore.
    pub upgraded: u64,
    /// Those that stand once the store is emptied.
    pub emptied: u64,
    /// Local rows of another partition the emptied store lacks.
    pub others: u64,
    /// Local rows the store holds, its clear's commit torn by a power cut, that an emptying after
    /// it loses.
    pub torn: u64,
}

const OTHER: &str = "other";

/// `keeping` with one more table, a local one's change owing a restore in every partition
/// (docs/spec/storage/outbox.md, Restored).
fn widened(placement: TablePlacement) -> StoreSchema {
    let mut schema = keeping();
    schema.hash = "3".repeat(64);
    schema.tables.push(plain("added", placement));
    schema
}

/// docs/spec/storage/migration.md, Candidate: the `rejected` revisions of `held` a store lacks once
/// a schema change that owes no restore is served.
pub fn changed(dir: &Path, held: usize) -> Result<u64, StorageError> {
    let (_, store, _) = keeper(dir, &format!("scale-changed-{held}"), held)?;
    super::cut::migrated(&store, &widened(TablePlacement::Replicated), None)?;
    let left = Refusals::read(&store)?.held;
    store.close()?;
    Ok((held as u64).saturating_sub(left))
}

/// A store whose partition holds `held` local rows and `rejected` revisions, `laid` as named; where
/// a compaction moved them, an emptying's, beside another partition's rows moved with them.
fn stocked(dir: &Path, name: &str, held: usize, laid: Laid) -> Result<String, StorageError> {
    let (path, store, _) = keeper(dir, name, held)?;
    if matches!(laid, Laid::Records) {
        store.close()?;
        return Ok(path);
    }
    store.identity().write(OTHER, None, None)?;
    drafted(&store, held, true, 1, &body(16))?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    store.outbox().restore_all()?;
    if matches!(laid, Laid::Both) {
        drafted(&store, held, false, 2, &body(16))?;
    }
    store.close()?;
    Ok(path)
}

fn standing(store: &EmbeddedStore) -> Result<u64, StorageError> {
    let rows = u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or_default();
    Ok(rows + Refusals::read(store)?.held)
}

/// docs/spec/storage/outbox.md, Kept, Restored: a clear of a partition whose kept items lie as
/// `laid` names, then each restore that could write them back.
pub fn forgotten(dir: &Path, held: usize, laid: Laid) -> Result<Returned, StorageError> {
    let name = format!("scale-forgotten-{}-{held}", laid as u8);
    let path = stocked(dir, &name, held, laid)?;
    let served = |path: &str| -> Result<EmbeddedStore, StorageError> {
        let store = reopen(path, false)?;
        store.migration().prepare(&keeping())?;
        Ok(store)
    };
    let store = served(&path)?;
    let before = super::damage::outboxes(&path)?;
    let stood = standing(&store)?;
    store.identity().clear(&[])?;
    let left = standing(&store)?;
    if stood != 2 * held as u64 || left != 0 {
        return Err(StorageError::Invariant(format!(
            "the probe's partition held {stood} rows of {}, and its clear left {left}",
            2 * held
        )));
    }
    let after = super::damage::outboxes(&path)?;
    let copy = fresh(dir, &format!("{name}-torn"));
    super::damage::image(&path, &copy)?;
    store.close()?;
    drop(store);
    for (at, (was, now)) in before.iter().zip(&after).enumerate() {
        if was == now {
            continue;
        }
        let mut torn = now.clone();
        let end = torn.iter().rposition(|byte| *byte != 0).unwrap_or(0);
        torn[end.saturating_sub(8)..].fill(0);
        std::fs::write(format!("{copy}-outbox-{at}"), torn).map_err(|error| io(&error))?;
    }
    let restore = |path: &str, emptied: bool| -> Result<EmbeddedStore, StorageError> {
        let store = reopen(path, emptied)?;
        if emptied {
            store
                .migration()
                .prepare(&widened(TablePlacement::Device))?;
        } else {
            super::cut::migrated(&store, &widened(TablePlacement::Device), None)?;
        }
        store.outbox().restore_all()?;
        Ok(store)
    };
    let store = restore(&path, false)?;
    let upgraded = standing(&store)?;
    store.close()?;
    drop(store);
    let store = restore(&path, true)?;
    let emptied = standing(&store)?;
    let others = if matches!(laid, Laid::Records) {
        0
    } else {
        store.identity().write(OTHER, None, None)?;
        store.outbox().restore_all()?;
        (held as u64).saturating_sub(standing(&store)?)
    };
    store.close()?;
    drop(store);
    let store = served(&copy)?;
    let whole = standing(&store)?;
    store.close()?;
    drop(store);
    let store = restore(&copy, true)?;
    let left = standing(&store)?;
    store.close()?;
    Ok(Returned {
        upgraded,
        emptied,
        others,
        torn: whole.saturating_sub(left) + u64::from(whole != stood),
    })
}

/// docs/spec/storage/outbox.md, Restored, Renames, Compact: what a restore reached while its own
/// commits made a compaction due over its partition, whose kept rows that compaction owes a rewrite
/// for the renames replayed calls bound there.
pub struct Relocated {
    /// Kept rows the restore wrote.
    pub restored: u64,
    /// Kept rows neither the restore nor a second one wrote.
    pub lost: u64,
    /// Rows the restore wrote that a second wrote again once they were deleted: items its
    /// shelving left named.
    pub twice: u64,
}

/// The device `kept_again` leaves, emptied once more. Its open replays nothing, and the first commits
/// after it find every batch before them dead and begin the rewrite the renames owe, which moves
/// the partition's kept runs while the restore reads them.
pub fn relocated(dir: &Path, held: usize) -> Result<Relocated, StorageError> {
    let path = fresh(dir, &format!("scale-relocated-{held}"));
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    kept_again(&path, &inputs, held)?;
    // A second emptying mints a store other than the first's, as the core's reopen draws each
    // open's seed: the outbox's batches before it are then of another store, dead.
    let mut seed = inputs.emptied();
    seed[0] ^= 1;
    let store =
        EmbeddedStore::open_emptied(&path, "selector", "identity", seed, crate::KEY, inputs.now)?;
    store.migration().prepare(&keeping())?;
    if !store.outbox().carry(&[], &[])?.replays.is_empty() {
        return Err(StorageError::Invariant(
            "the probe's settled calls replayed again".to_owned(),
        ));
    }
    store.outbox().carried()?;
    store.outbox().restore_all().ok();
    let held_now = |store: &EmbeddedStore| -> Result<Vec<bool>, StorageError> {
        (0..held)
            .map(|at| {
                Ok(store
                    .doc()
                    .image(DRAFTS, &crate::fixture::minted(DRAFTS, at))?
                    .is_some())
            })
            .collect()
    };
    let restored = held_now(&store)?;
    start(&store)?;
    for (at, _) in restored.iter().enumerate().filter(|(_, held)| **held) {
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
    store.outbox().restore_all().ok();
    let again = held_now(&store)?;
    store.close()?;
    let count = |held: &mut dyn Iterator<Item = bool>| held.filter(|held| *held).count() as u64;
    let pairs = || restored.iter().zip(&again);
    Ok(Relocated {
        restored: count(&mut restored.iter().copied()),
        lost: count(&mut pairs().map(|(one, two)| !one && !two)),
        twice: count(&mut pairs().map(|(one, two)| *one && *two)),
    })
}

/// A device that kept `held` rows of its partition and a row of a table its next schema drops,
/// restored the rows after replaying `held` calls into the partition, each binding a rename, settled
/// those calls, and kept the rows again: the kept file holds the dropped row and the first copy's
/// dead bytes ahead of the second copy, and the renames wait for a compaction to rewrite it.
fn kept_again(
    path: &str,
    inputs: &crate::fixture::inputs::Inputs,
    held: usize,
) -> Result<(), StorageError> {
    const DROPPED: &str = "dropped";
    let store = EmbeddedStore::open(
        path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    let mut first = keeping();
    first.tables.push(plain(DROPPED, TablePlacement::Device));
    store.migration().prepare(&first)?;
    let row = noise(storage::STEP);
    drafted(&store, held, true, 1, &row)?;
    start(&store)?;
    let write = RunWrite::Insert {
        table: DROPPED.to_owned(),
        id: crate::fixture::minted(DROPPED, 0),
        root: true,
    };
    store
        .run()
        .write(&write, ROOM, &Value::Object(Object::new()).encode())?;
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    for at in 0..held {
        super::put(&store, &format!("put{at}"), at)?;
    }
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let store = reopen(path, true)?;
    store.migration().prepare(&keeping())?;
    let mut replayed = Vec::new();
    for call in store.outbox().carry(&[], &[])?.replays {
        replayed.push(call.id.clone());
        store.outbox().replay(storage::Replayed {
            id: call.id,
            id_paths: Vec::new(),
            schema_hash: "1".repeat(64),
            module_graph_hash: "0".repeat(64),
            quotes: storage::Quotes::Whole,
        })?;
    }
    store.outbox().carried()?;
    store.outbox().restore_all()?;
    for id in &replayed {
        let seq =
            store.remote().envelope().seq(id)?.ok_or_else(|| {
                StorageError::Invariant("a replayed call queued no push".to_owned())
            })?;
        super::applied(&store, id, seq)?;
    }
    store.outbox().keep()?;
    store.close()
}

/// What a restore over `held` kept rows in several batches, `held` revisions and `held` kept
/// files came to, one of
/// its transactions failed once and each failed step read again once, as the core's carry runs it.
pub struct Faulted {
    /// Whether the armed failure was taken.
    pub taken: bool,
    /// Whether the restore came to its end.
    pub stood: bool,
    /// The rows and files the store holds after it.
    pub restored: u64,
    /// [`Refusals::misshown`] after it.
    pub misshown: u64,
    /// The rows and files the restore reported written, which the carry owes replication for.
    pub reported: u64,
    /// The error the restore answered, if it did not stand.
    pub error: Option<String>,
}

/// Which of a restore's I/Os fails once.
#[derive(Clone, Copy)]
pub enum Fault {
    None,
    /// A keys transaction's read, as `restore_row`'s.
    Read(u64),
    /// A file write, sync or truncate, as `stage_append`'s arena append.
    Write(u64),
    /// That file operation, and none after it.
    Once(u64),
}

impl Fault {
    fn unread() -> std::sync::MutexGuard<'static, Option<(u64, u64)>> {
        storage::UNREAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn arm(self) {
        match self {
            Self::None => {}
            Self::Read(skip) => *Self::unread() = Some((skip, 1)),
            Self::Write(skip) => storage::FILES.fail_after(Some(skip)),
            Self::Once(skip) => storage::FILES.fail_once(skip),
        }
    }

    /// Whether the armed failure was taken.
    pub(super) fn disarm(self) -> bool {
        storage::FILES.fail_after(None);
        match self {
            Self::Read(_) => Self::unread().take().is_none(),
            // A write's failure is not counted apart; the sweep stays within the clean run's.
            Self::None | Self::Write(_) | Self::Once(_) => true,
        }
    }
}

/// The file operations `fail_after` counts.
pub(super) fn operations() -> u64 {
    storage::FILES
        .read()
        .iter()
        .map(|tally| tally.writes + tally.syncs + tally.orders + tally.truncates)
        .sum()
}

/// docs/spec/storage/outbox.md, Reconcile, Restored: the transactions and file operations a
/// restore begins, and what it comes to with `fault` failed once.
pub fn faulted(
    dir: &Path,
    held: usize,
    fault: Fault,
) -> Result<((u64, u64), Faulted), StorageError> {
    let name = format!("scale-faulted-{held}");
    let (path, store, _) = keeper(dir, &name, held)?;
    drafted(&store, held, false, 2, &noise(storage::STEP / 2))?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let store = reopen(&path, true)?;
    store.migration().prepare(&keeping())?;
    let (before, ops) = (
        storage::TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed),
        operations(),
    );
    fault.arm();
    let reported = stepped(&store);
    let taken = fault.disarm();
    let began = (
        storage::TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed) - before,
        operations() - ops,
    );
    let error = reported.as_ref().err().map(ToString::to_string);
    if store.ended() {
        return Ok((
            began,
            Faulted {
                taken,
                stood: false,
                restored: 0,
                misshown: 0,
                reported: 0,
                error,
            },
        ));
    }
    let refusals = Refusals::read(&store)?;
    let mut restored =
        u64::try_from(store.doc().count().read(DRAFTS)?).unwrap_or_default() + refusals.held;
    for at in 0..held {
        restored += u64::from(
            store
                .upload()
                .read(&crate::fixture::minted("_storage", at))?
                .is_some(),
        );
    }
    store.close()?;
    Ok((
        began,
        Faulted {
            taken,
            stood: reported.is_ok(),
            restored,
            misshown: refusals.misshown,
            reported: reported.unwrap_or_default(),
            error,
        },
    ))
}

/// A failed step read again once, as an owed step is. `fail_after` fails every operation after
/// its count, so the disk mends before the step runs again: the failure is one, not a dead disk.
fn again<T>(work: &mut dyn FnMut() -> Result<T, StorageError>) -> Result<T, StorageError> {
    work().or_else(|error| {
        storage::FILES.fail_after(None);
        if error.rereads() { work() } else { Err(error) }
    })
}

/// The carry's restore steps in turn, each landing's count summed.
fn stepped(store: &EmbeddedStore) -> Result<u64, StorageError> {
    again(&mut || store.outbox().land())?;
    let Some(mut restoring) = again(&mut || store.outbox().open())? else {
        return Ok(0);
    };
    let mut written = 0;
    loop {
        let batch = again(&mut || store.outbox().restore(&restoring))?;
        written += batch.written() as u64;
        if restoring.land(batch) {
            break;
        }
    }
    again(&mut || store.outbox().shelve(&restoring))?;
    Ok(written)
}
