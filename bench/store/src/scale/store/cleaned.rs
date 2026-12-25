//! The arenas' cleaning, one of its reads or file operations failed once.

use std::path::Path;

use storage::{CHUNK_BYTES, EmbeddedStore, FileStoreInput, StorageError};

use super::kept::{Fault, operations};
use crate::fixture::{fresh, minted};

const SLOT: usize = 4096;

fn slot(path: &str, name: &str) -> Result<(String, Vec<u8>), StorageError> {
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

/// docs/spec/storage/arenas.md, Bounded: what a cleaning came to once its idle loops owed nothing.
pub struct Cleaned {
    pub taken: bool,
    pub ended: bool,
    /// The files, and the stage left open across a cleaning that ended no store, less those that
    /// read back whole: an ended store's from its next open, whose stages went with the instance.
    pub lost: u64,
    /// The bytes the two arenas hold after it.
    pub held: u64,
}

fn bytes(at: usize, size: usize) -> Vec<u8> {
    let mut seed = u64::try_from(at).unwrap_or_default() + 1;
    std::iter::repeat_with(|| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        seed.to_be_bytes()[0]
    })
    .take(size)
    .collect()
}

fn publish(store: &EmbeddedStore, stage: u64, at: usize) -> Result<(), StorageError> {
    store
        .file()
        .write(
            stage,
            FileStoreInput {
                storage_id: minted("_storage", at),
                content_type: None,
                sha256: None,
                created_time: 0,
                updated_time: 0,
            },
        )
        .map(drop)
}

fn whole(store: &EmbeddedStore, at: usize, size: usize) -> Result<bool, StorageError> {
    let Some(meta) = store.file().read(&minted("_storage", at))? else {
        return Ok(false);
    };
    let Some(body) = store.file().body(&meta.sha256)? else {
        return Ok(false);
    };
    let (mut read, mut index) = (Vec::new(), 0);
    while store
        .file()
        .read_chunk(body.content, index, &mut read, &mut |_, _| {})?
    {
        index += 1;
    }
    Ok(read == bytes(at, size))
}

/// docs/spec/storage/arenas.md, Seal, Clean, Stages, Truncate: `n` files and an open stage beside
/// a discarded stage of more bytes than they hold, idled until nothing is owed with `fault` failed
/// once: the transactions and file operations the idling begins, and what it comes to.
pub fn cleaned(dir: &Path, n: usize, fault: Fault) -> Result<((u64, u64), Cleaned), StorageError> {
    let path = fresh(dir, &format!("scale-cleaned-{n}"));
    let store = super::reopen(&path, false)?;
    store.migration().prepare(&super::notes())?;
    let size = CHUNK_BYTES + 1;
    for at in 0..n {
        let stage = store.stage().open()?.stage;
        store.stage().append(stage, &bytes(at, size))?;
        publish(&store, stage, at)?;
    }
    let open = store.stage().open()?.stage;
    let kept = bytes(n, size);
    let (first, rest) = kept.split_at(CHUNK_BYTES);
    store.stage().append(open, first)?;
    while store.maintenance().idle()? {}
    let dead = store.stage().open()?.stage;
    store
        .stage()
        .append(dead, &bytes(n + 1, (n + 2) * CHUNK_BYTES))?;
    store.stage().discard(dead);
    let before = (
        storage::TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed),
        operations(),
    );
    fault.arm();
    let mut failed = 0;
    loop {
        match store.maintenance().idle() {
            Ok(true) => {}
            Ok(false) => break,
            Err(_) if store.ended() => break,
            Err(error) => {
                storage::FILES.fail_after(None);
                failed += 1;
                if failed > 1 {
                    return Err(error);
                }
            }
        }
    }
    let taken = fault.disarm();
    let began = (
        storage::TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed) - before.0,
        operations() - before.1,
    );
    let mut cleaned = Cleaned {
        taken,
        ended: store.ended(),
        lost: 0,
        held: 0,
    };
    if cleaned.ended {
        drop(store);
        let store = super::reopen(&path, false)?;
        for at in 0..n {
            cleaned.lost += u64::from(!whole(&store, at, size)?);
        }
        store.close()?;
    } else {
        for name in ["store.blob.0", "store.blob.1"] {
            cleaned.held += slot(&path, name)?.1.len().saturating_sub(SLOT) as u64;
        }
        store.stage().append(open, rest)?;
        publish(&store, open, n)?;
        for at in 0..=n {
            cleaned.lost += u64::from(!whole(&store, at, size)?);
        }
        store.close()?;
    }
    Ok((began, cleaned))
}
