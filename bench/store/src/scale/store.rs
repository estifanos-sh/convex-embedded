//! `scale`: the device store's paths the quadratics audit found growing with what the replica
//! held, each run at `n` and `10n` and counted on the allocator (allocations an operation), which
//! no other work on the thread touches. A path is flat when an operation at `10n` takes at most
//! twice the allocations it takes at `n`; one that walked what the replica holds takes ten times.
//! Bytes are not counted: a block the engine decodes on a cache miss is a whole block, and a
//! larger store misses more often, which costs a constant an operation. Each gate prints one
//! `gate` line, which `bench/run.ts --race scale` reads.
//!
//! - `staged` (8, 9): a mutation's write and then its read of one table, once it staged `n` rows
//!   there and read them in that order before: rows it inserted read by position
//!   (`order("desc").first()`), stored rows it patched read by one key (`withIndex` `eq`, `first`).
//! - `staged window` (S11): the first 32 of `n` rows a mutation staged, read inside an end key,
//!   counted in allocations: a row costs what it is compared with, not its keys re-encoded.
//! - `nested undo` (S12): `n` nested mutations each patching one row, counted in the bytes the run
//!   holds once they are released: a released call leaves no undo behind.
//! - `count` (S1, S2): a table's rows counted with `n` committed, and in a mutation that staged
//!   as many inserts as it deleted stored rows, counted in the entries stepped onto and the
//!   allocations.
//! - `settle-k` (S8): one push of `n` inserted rows, each then patched by a later push, refused,
//!   counted in allocations: a settlement decodes the queued push and finds each row's image once,
//!   so it costs `n` times what a row costs (held linear, not flat).
//! - `settle refiled` (S18): one push of `n` inserted rows, none naming another, settled with the
//!   hosted id of each, counted in allocations, with the bytes they asked and the engine's
//!   operations printed beside them: each row is refiled once, so it costs `n` times what a row
//!   costs (held linear).
//! - `pull-known` (S4, S10): a settlement answering 16 rows the replica already holds as they are
//!   pulled, each of `n` fields, counted in allocations: a known row is probed, not rendered, so
//!   it is flat in the row.
//! - `pull written` (S10): a settlement answering `n` rows the replica already holds as they are
//!   pulled, counted in the bytes the store's files grow: a known row rewrites no head and leaves
//!   no tombstone of a record it never held, so the settlement writes what its own row costs.
//! - `held row` (B4, B8): one page holding `n` rows, its retained result splicing each in, counted
//!   in the bytes the store holds a row once it lands: a row's document, its id mapping and head,
//!   its page membership and its place in the result, so a row costs the same at any `n`.
//! - `pending row` (B7): `n` rows one offline mutation inserted, counted in the bytes the store
//!   holds a row once its push is queued: the row, its pending head and revision and its share of
//!   the push, each state a flag and each digest raw, so a row costs the same at any `n`.
//! - `queue` (7): one scheduled job leased and completed after `n` were, counted in the entries the
//!   engine's scans step onto.
//! - `churn` (B3): `n` scheduled jobs run to the end and past Convex's retention of a finished job,
//!   counted in the bytes the store holds.
//! - `commit` (D2, S3): a replicated insert, and a patch of a queued row, counted in the point
//!   reads and writes the commit made by keyspace, its allocations and the bytes its files took.
//! - `born rows` (S16): one push inserting `n` rows, each holding a held list whose item names no
//!   `_id`, counted in the comparisons its lookups of the batch's rows took, a row's share, and its
//!   allocations: the commit finds each row among the batch's by one probe.
//! - `landed files` (S17): a page landing the files its row already holds, unchanged, each of `n`,
//!   counted in the comparisons its diff of the row's held file ids took, a file's share: each id
//!   is looked up by key, so a row costs `n` times what a file costs.
//! - `uploads`: the next upload claimed past a walk's place once the walk holds the `n` before it,
//!   as a drain holds those the deployment refused, counted in the entries stepped onto.

use std::path::Path;

use storage::{
    Bound, Budget, ColValue, ColumnDef, EmbeddedStore, IndexDef, Order, Plan, RunEffects,
    RunFinish, RunRoom, RunStart, RunWrite, StorageError, StoreSchema, TableDef, TablePlacement,
    Value,
};
use value::Object;

use crate::HEAP;
use crate::fixture::fresh;

pub mod born;
pub mod commit;
pub mod corrupt;
pub mod cut;
pub mod damage;
pub mod ingest;
pub mod kept;
pub mod landed;
pub mod notes;
pub use commit::commit;
pub use corrupt::{Flaw, Recovery, corrupt};
pub use cut::{cut_held, cut_sent, foreign, named, resumed};
pub use damage::{
    Unpaid, carry_failing, cleared, cut, image, put, stranded, uncarried, unpaid, wiped,
};
use damage::{applied, io, local, newer, reopen, requeued, unanswered};
pub use kept::{
    Carry, Fault, Faulted, KEPT_FILE, Relocated, doubled, doubled_full, elsewhere, emptied,
    faulted, filed, relocated, retyping, revived, rotted, unkept,
};
use kept::{DRAFTS, keeper, keeping};
#[cfg(feature = "device")]
pub use notes::numbered_id;
use notes::{Group, NOTES, counts, mutate, note, plans, queues, settle, upload};
pub use notes::{bytes, convex_id, settles};
pub use notes::{files, held, held_row, notes};

const ITEMS: &str = "items";

const ROOM: RunRoom = RunRoom {
    read: usize::MAX,
    written: usize::MAX,
};

/// What a mutation staged before its write and read.
#[derive(Clone, Copy)]
enum Staged {
    Inserts,
    Patches,
    Window,
}

/// A device table of rows each holding a `rank`, which `by_rank` orders.
fn items() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: ITEMS.to_owned(),
            placement: TablePlacement::Device,
            columns: vec![ColumnDef {
                name: "rank".to_owned(),
                field: Some("rank".to_owned()),
            }],
            merge_fields: Vec::new(),
            document: None,
            indexes: vec![IndexDef {
                name: "by_rank".to_owned(),
                fields: vec!["rank".to_owned()],
                columns: None,
            }],
            search_indexes: Vec::new(),
        })],
    }
}

fn item(at: usize) -> String {
    crate::fixture::minted(ITEMS, at)
}

fn number(at: usize) -> Value {
    Value::Float64(f64::from(u32::try_from(at).unwrap_or(u32::MAX)))
}

fn stage(
    store: &EmbeddedStore,
    write: &RunWrite,
    field: &str,
    at: usize,
) -> Result<(), StorageError> {
    let mut row = Object::new();
    row.insert(field, number(at));
    store
        .run()
        .write(write, ROOM, &Value::Object(row).encode())?;
    Ok(())
}

fn insert(store: &EmbeddedStore, at: usize) -> Result<(), StorageError> {
    let write = RunWrite::Insert {
        table: ITEMS.to_owned(),
        id: item(at),
        root: true,
    };
    stage(store, &write, "rank", at)
}

fn patch(store: &EmbeddedStore, at: usize) -> Result<(), StorageError> {
    let write = RunWrite::Patch {
        table: ITEMS.to_owned(),
        id: item(at),
        unset: Vec::new(),
        time: None,
        root: true,
    };
    stage(store, &write, "value", at)
}

fn start(store: &EmbeddedStore) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: true,
        args: None,
        call: None,
        push: None,
    })?;
    Ok(())
}

/// The mutation's read of one row: the last by position, or the row of one key.
fn read(store: &EmbeddedStore, staged: Staged, n: usize) -> Result<(), StorageError> {
    let (index, bounds, order, fields) = match staged {
        Staged::Inserts => (None, None, Order::Desc, vec!["_creationTime", "_id"]),
        Staged::Window => (None, None, Order::Asc, vec!["_creationTime", "_id"]),
        Staged::Patches => (
            Some("by_rank".to_owned()),
            Some(vec![Bound::Eq {
                value: ColValue::Real(f64::from(u32::try_from(n / 2).unwrap_or(u32::MAX))),
            }]),
            Order::Asc,
            vec!["rank", "_creationTime", "_id"],
        ),
    };
    store.doc().plan().read(&Plan {
        table: ITEMS.to_owned(),
        index,
        bounds,
        order,
        after: None,
        filters: Vec::new(),
        declared: Vec::new(),
        run: Some(fields.into_iter().map(str::to_owned).collect()),
        take: if let Staged::Window = staged { 32 } else { 1 },
        page: None,
        end: matches!(staged, Staged::Window)
            .then(|| vec![ColValue::Real(f64::MAX), ColValue::Text("~".to_owned())]),
        budget: Budget::default(),
        hosted: 0,
    })?;
    Ok(())
}

fn staged(dir: &Path, staged: Staged, n: usize) -> Result<u64, StorageError> {
    let label = match staged {
        Staged::Inserts => "inserts",
        Staged::Patches => "patches",
        Staged::Window => "window",
    };
    let path = fresh(dir, &format!("scale-staged-{label}-{n}"));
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
    if let Staged::Patches = staged {
        start(&store)?;
        for at in 0..n {
            insert(&store, at)?;
        }
        store.run().finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })?;
    }
    start(&store)?;
    let write = |at: usize| match staged {
        Staged::Inserts | Staged::Window => insert(&store, at),
        Staged::Patches => patch(&store, at),
    };
    for at in 0..n {
        write(at)?;
    }
    read(&store, staged, n)?;
    let (usage, ran) = HEAP.measure(|| {
        write(match staged {
            Staged::Inserts | Staged::Window => n,
            Staged::Patches => n / 2,
        })?;
        read(&store, staged, n)
    });
    ran?;
    store.run().finish(RunFinish::Threw)?;
    Ok(usage.blocks)
}

/// The bytes a run holds while one open nested call has patched one row `n` times: its undo log
/// keeps the row's prior state once, not once a write.
fn nested_rewrite(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-nested-rewrite-{n}"));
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
    start(&store)?;
    insert(&store, 0)?;
    let mark = store.run().mark()?;
    let (usage, ran) = HEAP.measure(|| -> Result<(), StorageError> {
        for _ in 0..n {
            patch(&store, 0)?;
        }
        Ok(())
    });
    ran?;
    store.run().release(mark)?;
    store.run().finish(RunFinish::Threw)?;
    Ok(u64::try_from(usage.live).unwrap_or_default())
}

/// The bytes a run holds after `n` nested mutations each patched one row and were released.
fn nested(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let path = fresh(dir, &format!("scale-nested-{n}"));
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
    start(&store)?;
    insert(&store, 0)?;
    let (usage, ran) = HEAP.measure(|| -> Result<(), StorageError> {
        for _ in 0..n {
            let mark = store.run().mark()?;
            patch(&store, 0)?;
            store.run().release(mark)?;
        }
        Ok(())
    });
    ran?;
    store.run().finish(RunFinish::Threw)?;
    Ok(u64::try_from(usage.live).unwrap_or_default())
}

/// Every gate group `store` runs, in its order.
pub fn run(dir: &Path) -> Result<(), StorageError> {
    let groups: [&Group<'_>; 8] = [
        &plans,
        &counts,
        &settles,
        &queues,
        &bytes,
        &commit,
        &born::borns,
        &landed::landings,
    ];
    let mut flat = true;
    for group in groups {
        flat &= group(dir)?;
    }
    if flat {
        Ok(())
    } else {
        Err(StorageError::Invariant(
            "a scale gate is not flat".to_owned(),
        ))
    }
}
