//! Corrupt slots and their recovery.

use crate::fixture::fresh;
use std::path::Path;
use storage::{EmbeddedStore, StorageError};

use super::{NOTES, applied, io, note, notes, put, upload};

#[derive(Clone, Copy)]
pub enum Flaw {
    Block,
    /// A frame of the outbox's current file of calls with frames after it.
    Frame,
    /// The outbox's last frame.
    Tail,
    Arena,
    /// A document's stored value its codec refuses, under a tag that holds.
    Record,
}

pub struct Recovery {
    pub answered: Option<&'static str>,
    pub opens: u64,
    pub held: u64,
    pub applied: u64,
    pub refused: bool,
    /// Whether the instance that served again opened emptied.
    pub emptied: bool,
    pub work: lsm::counted::Tally,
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

/// The current file of calls beside the store at `path`, the one whose header names the later
/// epoch, and where each of its frames starts (docs/spec/storage/outbox.md, Version and Frame).
fn calls(path: &str) -> Result<(String, Vec<u8>, Vec<usize>), StorageError> {
    let epoch = |bytes: &[u8]| {
        bytes
            .get(12..20)
            .and_then(|word| <[u8; 8]>::try_from(word).ok())
            .map(u64::from_be_bytes)
    };
    let (file, bytes) = (0..2)
        .map(|at| format!("{path}-outbox-{at}"))
        .filter_map(|file| std::fs::read(&file).ok().map(|bytes| (file, bytes)))
        .filter(|(_, bytes)| epoch(bytes).is_some())
        .max_by_key(|(_, bytes)| epoch(bytes))
        .ok_or_else(|| StorageError::Invariant("the image holds no file of calls".to_owned()))?;
    let mut frames = Vec::new();
    let mut at = storage::outbox::FRAMES;
    while let Some(length) = bytes
        .get(at..at + 4)
        .and_then(|length| <[u8; 4]>::try_from(length).ok())
        .map(u32::from_be_bytes)
        .filter(|&length| length > 0)
    {
        frames.push(at);
        at += 4 + lsm::NONCE + length as usize + lsm::TAG;
    }
    Ok((file, bytes, frames))
}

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
    let path = if matches!(flaw, Flaw::Frame | Flaw::Tail) {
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
        Flaw::Frame | Flaw::Tail => {
            let (file, mut bytes, frames) = calls(&path)?;
            let target = match flaw {
                Flaw::Tail => frames.last(),
                _ => frames.get(frames.len() / 2),
            }
            .ok_or_else(|| StorageError::Invariant("the outbox holds no frame".to_owned()))?;
            flip(&file, &mut bytes, target + 4 + lsm::NONCE)?;
        }
        Flaw::Arena => arena(&path)?,
        Flaw::Block | Flaw::Record => {}
    }
    Ok(path)
}

/// Opens the store at `path` with the next seed of `entropy`, as the core's reopen draws each
/// open's: one drawn again mints the emptied store the id of the store it replaced, whose batches
/// the outbox still holds.
fn keyed(
    path: &str,
    entropy: &mut value::Entropy,
    now: value::Time,
) -> Result<EmbeddedStore, StorageError> {
    EmbeddedStore::open(
        path,
        "selector",
        "identity",
        entropy.read(),
        crate::KEY,
        now,
    )
}

/// Meets `flaw` with the instance open over the damaged image: the error the call that met it
/// answered, if one did.
fn meet(
    store: &EmbeddedStore,
    path: &str,
    flaw: Flaw,
    content: u64,
) -> Result<Option<StorageError>, StorageError> {
    Ok(match flaw {
        Flaw::Block => {
            for segment in slots(path, "store.segment.") {
                let mut bytes = std::fs::read(&segment).map_err(|error| io(&error))?;
                for at in (SLOT..bytes.len()).step_by(512) {
                    bytes[at] ^= 0xff;
                }
                std::fs::write(&segment, &bytes).map_err(|error| io(&error))?;
            }
            store.outbox().carry(&[]).err()
        }
        Flaw::Arena => chunk(store, content).err(),
        Flaw::Record => {
            store.migration().prepare(&notes())?;
            store.malformed(NOTES, &note(0))?;
            store.doc().image(NOTES, &note(0)).err()
        }
        Flaw::Frame | Flaw::Tail => None,
    })
}

/// The core's close and reopen of an ended instance, played with the instance still held.
pub fn corrupt(dir: &Path, n: usize, flaw: Flaw) -> Result<Recovery, StorageError> {
    let label = match flaw {
        Flaw::Block => "block",
        Flaw::Frame => "frame",
        Flaw::Tail => "tail",
        Flaw::Arena => "arena",
        Flaw::Record => "record",
    };
    let written = fresh(dir, &format!("scale-corrupt-{label}-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&written)?;
    let mut entropy = value::Entropy::new(inputs.entropy);
    let mut open = |path: &str| keyed(path, &mut entropy, inputs.now);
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
    let (mut opens, mut answered) = (1, None);
    let mut store = open(&path)?;
    let met = meet(&store, &path, flaw, content)?;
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
    let calls = store.outbox().carry(&[])?.replays;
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
