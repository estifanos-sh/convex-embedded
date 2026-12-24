//! The `sealer` row's withheld floor: a device that seals but signs no root holds back each queued
//! push from the first one inserting an audience no root is signed for yet, and what one turn's
//! floor reads stays flat as the pushes before it grow tenfold; the floor is that push's counter as
//! the queue holds it now, so a writer rotation that renumbers the queue moves it (Principle 7;
//! docs/spec/sync/keys.yaml, Borne; docs/spec/sync/reclaim.yaml, Rotate).

use std::ops::Bound;
use std::path::Path;

use storage::{RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite, StorageError};
use value::Value;

use super::{MEMBERS, TABLE, blank};
use crate::scale::scratch;
use kernel::{Carriers, Withholder};

/// The pushes queued, at `n` and `10n`.
const PUSHES: (u64, u64) = (100, 1_000);

/// The counter the store's writer stands at before the first push, so a rotation's renumbering
/// from zero moves every queued push's counter (docs/spec/sync/reclaim.yaml, Rotate).
const SEEDED: u64 = 50;

/// A store under `dir` as `name` holding `pushes` queued pushes of this device: each of the last
/// `vaults` inserts a vault of its own, whose root no one has signed yet, and each before them one
/// membership row of a vault the deployment holds.
pub(super) fn queued(
    dir: &Path,
    name: &str,
    (pushes, vaults): (u64, u64),
) -> Result<storage::EmbeddedStore, StorageError> {
    let store = blank(dir, name)?;
    store.fields().seed(SEEDED, SEEDED)?;
    for at in 0..pushes {
        store.run().start(RunStart {
            device: false,
            args: Some(Value::Object(value::Object::new())),
            call: None,
            push: Some(RunPush {
                mutation_id: format!("joined{at}"),
                function: "vaults:join".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed: storage::Handed::Unnamed,
                declared: Vec::new(),
                parked: false,
            }),
        })?;
        let vault = at + vaults >= pushes;
        let at = usize::try_from(at).unwrap_or(usize::MAX);
        let mut row = value::Object::new();
        if !vault {
            row.insert("vault", Value::String("vault".to_owned()));
            row.insert("user", Value::String(format!("user{at}")));
        }
        let table = if vault { TABLE } else { MEMBERS };
        store.run().write(
            &RunWrite::Insert {
                table: table.to_owned(),
                id: crate::fixture::minted(table, at),
                root: true,
            },
            RunRoom {
                read: usize::MAX,
                written: usize::MAX,
                audience: None,
            },
            &Value::Object(row).encode(),
        )?;
        store.run().finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })?;
    }
    Ok(store)
}

/// A schema whose membership table names the readers of each vault.
fn schema() -> binding::Schema {
    let table = |name: &str, readers: Option<binding::ReadersDef>| binding::TableDef {
        name: name.to_owned(),
        placement: binding::Placement::Replicated,
        columns: Vec::new(),
        merge_fields: None,
        sealed_fields: None,
        readers,
        keyed: None,
        audience: None,
        scope: None,
        document: None,
        indexes: Vec::new(),
        search_indexes: None,
        vector_indexes: None,
    };
    binding::Schema {
        hash: "0".repeat(64),
        tables: vec![
            table(TABLE, None),
            table(
                MEMBERS,
                Some(binding::ReadersDef {
                    field: "user".to_owned(),
                    audience: "vault".to_owned(),
                    table: TABLE.to_owned(),
                    verified: false,
                    sealer: false,
                }),
            ),
        ],
    }
}

/// The counter of the last queued push, as the store holds it.
fn last(store: &storage::EmbeddedStore) -> Result<Option<u64>, StorageError> {
    let envelope = store.remote().envelope();
    let Some((seq, _)) = envelope.last()? else {
        return Ok(None);
    };
    Ok(envelope
        .whole(Bound::Included(seq))?
        .map(|queued| queued.push.counter))
}

/// The store operations one turn's floor reads once the queue of `pushes` was read a turn before.
fn turned(dir: &Path, pushes: u64) -> Result<u64, String> {
    let store =
        queued(dir, "scale-sealer-withheld", (pushes, 1)).map_err(|error| error.to_string())?;
    let mut device = Withholder::new(&schema());
    device.withheld(&store).map_err(|error| error.to_string())?;
    let before = store.maintenance().counters().operations;
    device.withheld(&store).map_err(|error| error.to_string())?;
    Ok(store.maintenance().counters().operations - before)
}

/// The floor a turn after a writer rotation renumbered the queue, beside the vault's push's counter
/// the store then holds.
fn rotated(dir: &Path) -> Result<(Option<u64>, Option<u64>), String> {
    let store = queued(dir, "scale-sealer-rotated", (3, 1)).map_err(|error| error.to_string())?;
    let mut device = Withholder::new(&schema());
    device.withheld(&store).map_err(|error| error.to_string())?;
    store
        .replica()
        .rotate(None)
        .map_err(|error| error.to_string())?;
    let floor = device.withheld(&store).map_err(|error| error.to_string())?;
    Ok((floor, last(&store).map_err(|error| error.to_string())?))
}

/// The store operations one turn's unrooted floor reads once a queue of `pushes` vaults, each but
/// the last prepared under a root its device holds unsent, was read a turn before
/// (docs/spec/sync/keys.yaml, Borne).
fn prepared(dir: &Path, pushes: u64) -> Result<u64, String> {
    let store = queued(dir, "scale-sealer-prepared", (pushes + 1, pushes + 1))
        .map_err(|error| error.to_string())?;
    let prepared: Vec<(String, String)> = (0..pushes)
        .map(|at| {
            let at = usize::try_from(at).unwrap_or(usize::MAX);
            (TABLE.to_owned(), crate::fixture::minted(TABLE, at))
        })
        .collect();
    let mut queue = Carriers::default();
    queue
        .unrooted(&store, TABLE, &prepared)
        .map_err(|error| error.to_string())?;
    let before = store.maintenance().counters().operations;
    queue
        .unrooted(&store, TABLE, &prepared)
        .map_err(|error| error.to_string())?;
    Ok(store.maintenance().counters().operations - before)
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = scratch(None, "withheld");
    let counts = (turned(&dir, PUSHES.0)?, turned(&dir, PUSHES.1)?);
    let flat = counts.1 <= 2 * counts.0.max(1);
    lines.push(super::super::gate(
        "sealer: a turn's withheld floor over a queue of n pushes",
        "read",
        "store operations a turn",
        PUSHES,
        counts,
        "<= 2x",
        flat,
    ));
    let counts = (prepared(&dir, PUSHES.0)?, prepared(&dir, PUSHES.1)?);
    let unscanned = counts.1 <= 2 * counts.0.max(1);
    lines.push(super::super::gate(
        "sealer: a turn's unrooted floor over n queued vaults its device prepared roots for",
        "read",
        "store operations a turn",
        PUSHES,
        counts,
        "<= 2x",
        unscanned,
    ));
    let (floor, vault) = rotated(&dir)?;
    let stale = u64::from(floor.is_none() || floor != vault);
    lines.push(super::super::gate(
        "sealer: the withheld floor after a writer rotation renumbered the queue",
        "stale",
        "floors",
        (1, 1),
        (stale, stale),
        "= 0",
        stale == 0,
    ));
    Ok(flat && unscanned && stale == 0)
}
