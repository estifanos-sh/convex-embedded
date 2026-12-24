//! The `sealer` row's queued owes: an open's rebuild of what a device owes its audiences reads each
//! membership row a queued push inserted from that push's after-images, and what it reads for one
//! insert stays flat as the push's inserts grow tenfold (docs/spec/sync/sealer.yaml, Owes;
//! Principle 7).

use std::path::Path;

use storage::{
    KeyringsHeld, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite, StorageError,
};
use value::Value;

use super::attacks::vault;
use super::{MEMBERS, TABLE, blank};
use crate::scale::scratch;
use kernel::Sealing;

/// The membership rows one queued push inserts, at `n` and `10n`.
const INSERTS: (u64, u64) = (100, 1_000);

/// A store under `dir` holding one queued push of this device that inserts `inserts` membership
/// rows of one vault, each its own user's.
fn inserted(dir: &Path, inserts: u64) -> Result<storage::EmbeddedStore, StorageError> {
    let store = blank(dir, "scale-sealer-queued")?;
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(value::Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: "joined".to_owned(),
            function: "vaults:join".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    for at in 0..inserts {
        let at = usize::try_from(at).unwrap_or(usize::MAX);
        let mut row = value::Object::new();
        row.insert("vault", Value::String("vault".to_owned()));
        row.insert("user", Value::String(format!("user{at}")));
        store.run().write(
            &RunWrite::Insert {
                table: MEMBERS.to_owned(),
                id: crate::fixture::minted(MEMBERS, at),
                root: true,
            },
            RunRoom {
                read: usize::MAX,
                written: usize::MAX,
                audience: None,
            },
            &Value::Object(row).encode(),
        )?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(store)
}

/// The after-images an open's rebuild read for each insert of a push of `inserts` membership rows.
fn imaged(dir: &Path, inserts: u64) -> Result<u64, String> {
    let store = inserted(dir, inserts).map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&[94; 32], "owner", KeyringsHeld::default())?;
    device.queued(&store, MEMBERS, "user", ("vault", TABLE));
    Ok(device.imaged() / inserts)
}

/// Whether a load asks the deployment for an audience whose log it keeps and only a kept frame
/// names, its newest `Key`'s wrap kept or not (`wrapped`): unwrapped, the wrap is read, since
/// nothing else would ask it; wrapped, it is seated from the kept log and asks nothing
/// (docs/spec/sync/sealer.yaml, Needed, Asked).
fn seated_read(wrapped: bool) -> Result<u64, String> {
    let mut held = vault([93; 32], "vault", 1)?;
    let root = held.deployment.root;
    if !wrapped {
        held.held.wraps.retain(|wrap| wrap.root != root);
    }
    let hex = value::Hex::encode(&root);
    let mut device = Sealing::load(&held.owner.seed, "owner", held.held)?;
    device.seat((TABLE, "vault"));
    Ok(u64::from(
        device.reads().keys().any(|key| key.contains(hex.as_str())),
    ))
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = scratch(None, "queued");
    let (unwrapped, wrapped) = (seated_read(false)?, seated_read(true)?);
    let read = unwrapped == 1 && wrapped == 0;
    lines.push(super::super::gate(
        "sealer: a load seating a kept audience only its kept frames name",
        "read",
        "audiences asked",
        (1, 1),
        (unwrapped, wrapped),
        "= 1 unwrapped, 0 wrapped",
        read,
    ));
    let counts = (imaged(&dir, INSERTS.0)?, imaged(&dir, INSERTS.1)?);
    let held = counts.1 <= 2 * counts.0.max(1);
    lines.push(super::super::gate(
        "sealer: an open's owes of one queued push of n inserts",
        "read",
        "after-images an insert",
        INSERTS,
        counts,
        "<= 2x",
        held,
    ));
    Ok(held && read)
}
