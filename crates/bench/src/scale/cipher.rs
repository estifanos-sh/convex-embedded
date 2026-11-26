//! `cipher`: the store sealed at rest (docs/spec/storage/cipher.md), each counted at `n` and `10n`
//! rows: a closed store's files copied beside it and opened under another key, and under its own
//! (Foreign); the nonces drawn across rounds of writes, merges and reopens, and across a log
//! recycled over and over and its manifest's slots rewritten in place, none twice (Nonce);
//! the AEAD calls a write and a cold scan make; and the tamper rows, `corrupt` (Tamper).
use std::path::Path;
use std::sync::Arc;

use lsm::counted::{AEAD, Class, Counted, Counts};
use lsm::{Engine, Io, MemoryIo, Next, Options, Wake};
use storage::{EmbeddedStore, StorageError};

use super::store::{held, image, notes, put};
use crate::fixture::fresh;
use crate::fixture::inputs::Inputs;

/// A key no store the bench writes is sealed under.
const OTHER: [u8; 32] = [9; 32];

fn open(path: &str, inputs: &Inputs, key: [u8; 32]) -> Result<EmbeddedStore, StorageError> {
    EmbeddedStore::open(
        path,
        "selector",
        "identity",
        inputs.entropy,
        key,
        inputs.now,
    )
}

/// An open under the fixture's entropy turned by `round`, as each host's open draws its own
/// (docs/spec/storage/cipher.md, Nonce): the fixture's alone is the same at every open of a path.
fn drawing(path: &str, inputs: &Inputs, round: usize) -> Result<EmbeddedStore, StorageError> {
    let mut entropy = inputs.entropy;
    for (byte, turn) in entropy.iter_mut().zip((round as u64).to_le_bytes()) {
        *byte ^= turn;
    }
    EmbeddedStore::open(
        path,
        "selector",
        "identity",
        entropy,
        crate::KEY,
        inputs.now,
    )
}

struct Copied {
    /// What the copy answers an open under another key, and under the store's own.
    foreign: Option<&'static str>,
    own: Option<&'static str>,
    /// Bytes each keyspace held: the original, the copy under another key, and under its own.
    written: u64,
    read: u64,
    kept: u64,
    /// Whether the open under another key emptied the copy.
    emptied: bool,
    /// The original's queued calls the copy under another key carried: none, its outbox sealed.
    carried: u64,
}

fn copied(dir: &Path, n: usize) -> Result<Copied, StorageError> {
    let path = fresh(dir, &format!("scale-cipher-copied-{n}"));
    let inputs = Inputs::open(&path)?;
    let store = open(&path, &inputs, crate::KEY)?;
    store.migration().prepare(&notes())?;
    for at in 0..n {
        put(&store, &format!("copied{at}"), at)?;
        store.wal().fence_write()?;
    }
    let written = held(&store)?;
    store.close()?;
    drop(store);
    let foreign = fresh(dir, &format!("scale-cipher-copied-{n}-foreign"));
    image(&path, &foreign)?;
    let own = fresh(dir, &format!("scale-cipher-copied-{n}-own"));
    image(&path, &own)?;
    let refusal = |path: &str, key| {
        EmbeddedStore::refusal(path, key, inputs.entropy).map(|error| error.code())
    };
    let (foreign_code, own_code) = (refusal(&foreign, OTHER), refusal(&own, crate::KEY));
    let copy = open(&foreign, &inputs, OTHER)?;
    let read = held(&copy)?;
    let emptied = copy.emptied();
    let carried = copy.outbox().carry()?.len() as u64;
    copy.close()?;
    drop(copy);
    let kept_store = open(&own, &inputs, crate::KEY)?;
    let kept = held(&kept_store)?;
    kept_store.close()?;
    Ok(Copied {
        foreign: foreign_code,
        own: own_code,
        written,
        read,
        kept,
        emptied,
        carried,
    })
}

struct Nonces {
    drawn: u64,
    repeated: u64,
    segments: u64,
    /// Messages sealed by the first round's writes, and opened by a cold reopen's scan.
    sealed: u64,
    opened: u64,
}

const ROUNDS: usize = 3;

fn drawn(dir: &Path, n: usize) -> Result<Nonces, StorageError> {
    let path = fresh(dir, &format!("scale-cipher-nonces-{n}"));
    let inputs = Inputs::open(&path)?;
    let segment = Class::ALL
        .iter()
        .position(|class| *class == Class::Segment)
        .unwrap_or_default();
    let before = storage::FILES.read()[segment];
    AEAD.record();
    let mut store = drawing(&path, &inputs, 0)?;
    store.migration().prepare(&notes())?;
    let (mut sealed, mut opened) = (0, 0);
    for round in 0..ROUNDS {
        let (start, _) = AEAD.read();
        for at in 0..n {
            put(&store, &format!("drawn{round}-{at}"), round * n + at)?;
            store.wal().fence_write()?;
        }
        if round == 0 {
            sealed = AEAD.read().0 - start;
        }
        for _ in 0..10_000 {
            if store.maintenance().step(1024)?.remaining == 0 {
                break;
            }
        }
        store.close()?;
        drop(store);
        store = drawing(&path, &inputs, round + 1)?;
        store.migration().prepare(&notes())?;
        if round == 0 {
            let (_, start) = AEAD.read();
            held(&store)?;
            opened = AEAD.read().1 - start;
        }
    }
    store.close()?;
    let (drawn, repeated) = AEAD.recorded();
    let after = storage::FILES.read()[segment];
    Ok(Nonces {
        drawn,
        repeated,
        segments: after.since(before).bytes,
        sealed,
        opened,
    })
}

struct Recycled {
    freezes: u64,
    manifests: u64,
    drawn: u64,
    repeated: u64,
}

/// The log backlog of the `recycled` row: a few commits' worth, so each freeze comes soon.
const BACKLOG: u64 = 16 * 1024;

/// One open that commits until its log has frozen `freezes` times, every freeze after the first
/// writing over the log the fold before it emptied (docs/spec/storage/maintenance.md, Recycle),
/// and every freeze and fold publishing a manifest over the slot the one before last wrote.
fn recycled(freezes: u64) -> Result<Recycled, lsm::Error> {
    let counts: &'static Counts = Box::leak(Box::default());
    let io: Arc<dyn Io> = Arc::new(Counted::new(Arc::new(MemoryIo::new()), counts));
    let options = Options {
        backlog: BACKLOG,
        ..Options::default()
    };
    AEAD.record();
    let engine = Arc::new(Engine::open_with(
        io,
        "recycled",
        options,
        &lsm::bench_key(),
        None,
    )?);
    let (mut seen, mut frozen, mut at) = (0, false, 0u32);
    let mut look = |engine: &Engine| -> Result<u64, lsm::Error> {
        let now = engine.logs()?[1] > 0;
        seen += u64::from(now && !frozen);
        frozen = now;
        Ok(seen)
    };
    while look(&engine)? < freezes {
        let mut txn = engine.transaction();
        txn.write(at.to_be_bytes().to_vec(), vec![(at % 251) as u8; 512]);
        txn.commit(false)?;
        at += 1;
        look(&engine)?;
        let maintenance = engine.maintenance();
        while let Next::Step { budget } = maintenance.wake(Wake::Commit)? {
            maintenance.step(budget)?;
            look(&engine)?;
        }
    }
    let seen = look(&engine)?;
    engine.close()?;
    let (drawn, repeated) = AEAD.recorded();
    let manifest = Class::ALL
        .iter()
        .position(|class| *class == Class::Manifest)
        .unwrap_or_default();
    Ok(Recycled {
        freezes: seen,
        manifests: counts.read()[manifest].writes,
        drawn,
        repeated,
    })
}

/// The `recycled` rows at 3 and 39 recycles.
fn recycling() -> Result<bool, StorageError> {
    let engine = |error: lsm::Error| StorageError::Invariant(error.to_string());
    let (small, large) = (recycled(4).map_err(engine)?, recycled(40).map_err(engine)?);
    let pass = held_to(
        "nonces: drawn twice across a log recycled 3 and 39 times and its manifest's rewrites",
        "nonces",
        3,
        (small.repeated, large.repeated),
        (0, 0),
    );
    printed(
        "nonces: freezes, each after the first over a recycled log",
        "freezes",
        3,
        small.freezes,
        large.freezes,
    );
    printed(
        "nonces: manifest slot writes, each over the slot two before it",
        "writes",
        3,
        small.manifests,
        large.manifests,
    );
    printed(
        "nonces: drawn by the recycled log's open",
        "nonces",
        3,
        small.drawn,
        large.drawn,
    );
    Ok(pass)
}

fn printed(name: &str, unit: &str, n: u64, small: u64, large: u64) {
    println!(
        "{}",
        super::gate(
            "C1",
            name,
            unit,
            (n, 10 * n),
            (small, large),
            "printed",
            true
        )
    );
}

fn held_to(name: &str, unit: &str, n: u64, at: (u64, u64), want: (u64, u64)) -> bool {
    let pass = at == want;
    println!(
        "{}",
        super::gate(
            "C1",
            name,
            unit,
            (n, 10 * n),
            at,
            &format!("= {} and {}", want.0, want.1),
            pass
        )
    );
    pass
}

pub(super) fn run(dir: &Path) -> Result<(), StorageError> {
    let n = 64;
    let size = n as u64;
    let (small, large) = (copied(dir, n)?, copied(dir, 10 * n)?);
    let refused = |copied: &Copied| {
        u64::from(copied.foreign == Some("EMBEDDED_STORE_ENDED") && copied.own.is_none())
    };
    let mut pass = held_to(
        "copied: another key's open refused EMBEDDED_STORE_ENDED, its own key's opens",
        "refusals",
        size,
        (refused(&small), refused(&large)),
        (1, 1),
    );
    pass &= held_to(
        "copied: another key's open emptied it",
        "opens",
        size,
        (u64::from(small.emptied), u64::from(large.emptied)),
        (1, 1),
    );
    let empty = fresh(dir, "scale-cipher-empty");
    let fresh = held(&open(&empty, &Inputs::open(&empty)?, crate::KEY)?)?;
    pass &= held_to(
        "copied: bytes another key's open read beyond an empty store's",
        "bytes",
        size,
        (
            small.read.saturating_sub(fresh),
            large.read.saturating_sub(fresh),
        ),
        (0, 0),
    );
    pass &= held_to(
        "copied: its own key's open holds every byte written",
        "copies",
        size,
        (
            u64::from(small.kept >= small.written),
            u64::from(large.kept >= large.written),
        ),
        (1, 1),
    );
    printed(
        "copied: bytes written, and held by its own key's open",
        "bytes",
        small.written,
        small.kept,
        large.kept,
    );
    pass &= held_to(
        "copied: the original's queued calls another key's open carried: none, the outbox \
         sealed under the key it lost (storage/outbox.md, Key)",
        "calls",
        size,
        (small.carried, large.carried),
        (0, 0),
    );
    let (small, large) = (drawn(dir, n)?, drawn(dir, 10 * n)?);
    pass &= held_to(
        "nonces: drawn twice across writes, merges and reopens",
        "nonces",
        size,
        (small.repeated, large.repeated),
        (0, 0),
    );
    printed("nonces: drawn", "nonces", size, small.drawn, large.drawn);
    printed(
        "nonces: segment bytes the rounds' folds and merges wrote",
        "bytes",
        size,
        small.segments,
        large.segments,
    );
    printed(
        "aead: messages sealed by n fenced writes",
        "seals",
        size,
        small.sealed,
        large.sealed,
    );
    printed(
        "aead: messages opened by a cold reopen and a scan of every keyspace",
        "opens",
        size,
        small.opened,
        large.opened,
    );
    pass &= recycling()?;
    pass &= super::corrupt::run(dir).map_err(StorageError::Invariant)?;
    if pass {
        Ok(())
    } else {
        Err(StorageError::Invariant(
            "a cipher gate is not held".to_owned(),
        ))
    }
}
