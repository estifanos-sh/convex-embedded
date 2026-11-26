//! Corrupt slots and their recovery.

use crate::fixture::fresh;
use std::path::Path;
use storage::{EmbeddedStore, StorageError};

use super::{applied, io, notes, put, upload};

#[derive(Clone, Copy)]
pub(in super::super) enum Flaw {
    Block,
    Frame,
    /// The salt a run's first frame carries, a frame after it vouching for it.
    Salt,
    Tail,
    Arena,
}

pub(in super::super) struct Recovery {
    pub(in super::super) answered: Option<&'static str>,
    pub(in super::super) opens: u64,
    pub(in super::super) held: u64,
    pub(in super::super) applied: u64,
    pub(in super::super) refused: bool,
    /// Whether the instance that served again opened emptied.
    pub(in super::super) emptied: bool,
    pub(in super::super) work: lsm::counted::Tally,
}

pub(super) fn slot(path: &str, name: &str) -> Result<(String, Vec<u8>), StorageError> {
    for at in 0..48 {
        let file = if at == 0 {
            path.to_owned()
        } else {
            format!("{path}-{at}")
        };
        let Ok(bytes) = std::fs::read(&file) else {
            continue;
        };
        let named = bytes
            .get(4..8)
            .and_then(|len| <[u8; 4]>::try_from(len).ok())
            .and_then(|len| usize::try_from(u32::from_le_bytes(len)).ok())
            .and_then(|len| bytes.get(8..8 + len));
        if named == Some(name.as_bytes()) {
            return Ok((file, bytes));
        }
    }
    Err(StorageError::Invariant(format!("no slot names {name}")))
}

pub(super) fn slots(path: &str, prefix: &str) -> Vec<String> {
    (0..48)
        .filter_map(|at| {
            let file = if at == 0 {
                path.to_owned()
            } else {
                format!("{path}-{at}")
            };
            let bytes = std::fs::read(&file).ok()?;
            let len =
                usize::try_from(u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?)).ok()?;
            bytes
                .get(8..8 + len)
                .filter(|name| name.starts_with(prefix.as_bytes()))
                .map(|_| file)
        })
        .collect()
}

pub(super) fn flip(file: &str, bytes: &mut [u8], at: usize) -> Result<(), StorageError> {
    let byte = bytes.get_mut(at).ok_or_else(|| {
        StorageError::Invariant("the probe's damage lies past the file".to_owned())
    })?;
    *byte ^= 0xff;
    std::fs::write(file, bytes).map_err(|error| io(&error))
}

pub(super) const SLOT: usize = 4096;
/// A log frame's header: its length, sequence and the sync it records, then its log's salt when
/// the sync's top bit is set (docs/spec/storage/cipher.md, Nonce).
pub(super) const FRAMED: usize = 20;
pub(super) const CARRIES: u64 = 1 << 63;

pub(super) fn arena(path: &str) -> Result<(), StorageError> {
    for name in ["store.blob.0", "store.blob.1"] {
        let (file, mut bytes) = slot(path, name)?;
        if bytes.len() > SLOT + lsm::NONCE + 8 {
            return flip(&file, &mut bytes, SLOT + lsm::NONCE + 6);
        }
    }
    Err(StorageError::Invariant(
        "no arena holds a record".to_owned(),
    ))
}

pub(super) fn file(store: &EmbeddedStore, at: usize) -> Result<u64, StorageError> {
    upload(store, at)?;
    let id = crate::fixture::minted("_storage", at);
    let meta = store
        .file()
        .read(&id)?
        .ok_or_else(|| StorageError::Invariant("the stored file is gone".to_owned()))?;
    Ok(store
        .file()
        .body(&meta.sha256)?
        .ok_or_else(|| StorageError::Invariant("the stored file has no body".to_owned()))?
        .content)
}

pub(super) fn chunk(store: &EmbeddedStore, content: u64) -> Result<bool, StorageError> {
    let mut out = vec![0; storage::CHUNK_ROOM];
    store
        .file()
        .read_chunk(content, 0, &mut out, &mut |_, _| {})
}

pub(super) fn carried(carried: &[storage::Carried], prefix: &str) -> u64 {
    carried
        .iter()
        .filter(|call| call.id.starts_with(prefix))
        .count() as u64
}

pub(super) fn damage(
    dir: &Path,
    written: &str,
    store: EmbeddedStore,
    flaw: Flaw,
    image: &str,
) -> Result<String, StorageError> {
    let path = if matches!(flaw, Flaw::Frame | Flaw::Salt | Flaw::Tail) {
        let image = fresh(dir, image);
        for entry in std::fs::read_dir(Path::new(written).parent().unwrap_or(dir))
            .map_err(|error| io(&error))?
        {
            let entry = entry.map_err(|error| io(&error))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(rest) = name.strip_prefix("store") {
                std::fs::copy(entry.path(), format!("{image}{rest}"))
                    .map_err(|error| io(&error))?;
            }
        }
        store.close()?;
        image
    } else {
        store.close()?;
        written.to_owned()
    };
    drop(store);
    match flaw {
        Flaw::Frame | Flaw::Salt | Flaw::Tail => {
            let logs = slots(&path, "store.log.");
            let (file, mut bytes) = logs
                .iter()
                .map(|log| std::fs::read(log).map(|bytes| (log.clone(), bytes)))
                .filter_map(Result::ok)
                .max_by_key(|(_, bytes)| bytes.len())
                .ok_or_else(|| StorageError::Invariant("the image holds no log".to_owned()))?;
            let word = |at: usize| {
                bytes
                    .get(at..at + 8)
                    .and_then(|word| <[u8; 8]>::try_from(word).ok())
                    .map_or_default(u64::from_le_bytes)
            };
            let mut frames = Vec::new();
            let mut at = SLOT;
            while let Some(len) = bytes
                .get(at..at + 4)
                .and_then(|len| <[u8; 4]>::try_from(len).ok())
                .map(u32::from_le_bytes)
                .filter(|&len| len > 0)
            {
                let synced = word(at + 12);
                let head = FRAMED + if synced & CARRIES == 0 { 0 } else { lsm::NONCE };
                frames.push((at, word(at + 4), synced & !CARRIES, head));
                at += head + len as usize + lsm::TAG;
            }
            let vouched: Vec<&(usize, u64, u64, usize)> = frames
                .windows(2)
                .filter(|pair| pair[1].2 > pair[0].1)
                .map(|pair| &pair[0])
                .collect();
            let (target, into) = match flaw {
                Flaw::Tail => (frames.last(), None),
                Flaw::Salt => (
                    frames.iter().find(|frame| {
                        frame.3 > FRAMED
                            && frames
                                .iter()
                                .any(|later| later.1 > frame.1 && later.2 > frame.1)
                    }),
                    Some(FRAMED),
                ),
                _ => (vouched.get(vouched.len() / 2).copied(), None),
            };
            let target = target
                .ok_or_else(|| StorageError::Invariant("the log holds no frame".to_owned()))?;
            flip(&file, &mut bytes, target.0 + into.unwrap_or(target.3))?;
        }
        Flaw::Arena => arena(&path)?,
        Flaw::Block => {}
    }
    Ok(path)
}

pub(super) fn keyed(
    path: &str,
    inputs: &crate::fixture::inputs::Inputs,
) -> Result<EmbeddedStore, StorageError> {
    EmbeddedStore::open(
        path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )
}

/// The core's close and reopen of an ended instance, played with the instance still held.
#[expect(clippy::too_many_lines, reason = "one harness, its flaws in one table")]
pub(in super::super) fn corrupt(
    dir: &Path,
    n: usize,
    flaw: Flaw,
) -> Result<Recovery, StorageError> {
    let label = match flaw {
        Flaw::Block => "block",
        Flaw::Frame => "frame",
        Flaw::Salt => "salt",
        Flaw::Tail => "tail",
        Flaw::Arena => "arena",
    };
    let written = fresh(dir, &format!("scale-corrupt-{label}-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&written)?;
    let open = |path: &str| keyed(path, &inputs);
    let store = open(&written)?;
    store.migration().prepare(&notes())?;
    let content = file(&store, 0)?;
    for at in 0..n {
        put(&store, &format!("held{at}"), at)?;
        store.wal().fence_write()?;
    }
    for at in 0..n {
        let mutation = format!("done{at}");
        let seq = put(&store, &mutation, n + at)?;
        applied(&store, &mutation, seq)?;
        store.wal().fence_write()?;
    }
    put(&store, "last", 2 * n)?;
    store.wal().fence_write()?;
    let path = damage(
        dir,
        &written,
        store,
        flaw,
        &format!("scale-corrupt-{label}-{n}-image"),
    )?;
    let mut before = storage::FILES.read();
    let mut opens = 1;
    let mut answered = None;
    let mut store = open(&path)?;
    let met = match flaw {
        Flaw::Block => {
            for segment in slots(&path, "store.segment.") {
                let mut bytes = std::fs::read(&segment).map_err(|error| io(&error))?;
                for at in (SLOT..bytes.len()).step_by(512) {
                    bytes[at] ^= 0xff;
                }
                std::fs::write(&segment, &bytes).map_err(|error| io(&error))?;
            }
            store.outbox().carry().err()
        }
        Flaw::Arena => chunk(&store, content).err(),
        Flaw::Frame | Flaw::Salt | Flaw::Tail => None,
    };
    if let Some(error) = met {
        answered = Some(error.code());
        if !store.ended() {
            return Err(StorageError::Invariant(
                "the damage did not end the instance".to_owned(),
            ));
        }
        store.close_step().ok();
        let ended = store;
        before = storage::FILES.read();
        store = open(&path)?;
        drop(ended);
        opens += 1;
    }
    let emptied = store.emptied();
    let calls = store.outbox().carry()?;
    let after = storage::FILES.read();
    let work =
        before
            .iter()
            .zip(after)
            .fold(lsm::counted::Tally::default(), |sum, (before, after)| {
                let done = after.since(*before);
                lsm::counted::Tally {
                    writes: sum.writes + done.writes,
                    bytes: sum.bytes + done.bytes,
                    syncs: sum.syncs + done.syncs,
                    reads: sum.reads + done.reads,
                    fetched: sum.fetched + done.fetched,
                    ..sum
                }
            });
    store.migration().prepare(&notes())?;
    let content = file(&store, 1)?;
    arena(&path)?;
    let again = chunk(&store, content).is_err() && store.ended();
    store.close_step().ok();
    let refused = again
        && open(&path)
            .err()
            .is_some_and(|error| error.code() == "EMBEDDED_STORE_ENDED");
    drop(store);
    Ok(Recovery {
        answered,
        opens,
        held: carried(&calls, "held"),
        applied: carried(&calls, "done"),
        refused,
        emptied,
        work,
    })
}
