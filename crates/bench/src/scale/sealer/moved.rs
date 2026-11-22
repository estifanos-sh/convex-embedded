//! The `sealer` row's queued memberships, owed again at open from the pushes the deployment has
//! not answered: a patch of a membership row naming another user is the row's `Remove` and its
//! `Add`, one naming the same user owes nothing, and an insert is its `Add`, counted by the
//! entries the device appended once the deployment ordered each (docs/spec/sync/keys.yaml, Added).

use std::path::Path;

use seal::Entropy;
use seal::layout::Op;
use storage::KeyringsHeld;
use value::{Digest, Value};

use super::{
    Account, Deployment, MEMBERS, TABLE, Wrote, audience, copied, decoded, fail, queue,
    queued_write,
};
use kernel::Sealing;

#[derive(Default)]
struct Moved {
    removes: u64,
    keys: u64,
    adds: u64,
}

/// The entries a device appended at open for a queued push that wrote `member0`'s membership row
/// as `wrote` says, each append answered as the deployment orders it until it appends no more.
fn opened(seed: Digest, dir: &Path, wrote: Wrote<'_>) -> Result<Moved, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let gone = Account::new(&mut entropy, "member0").map_err(fail)?;
    let other = Account::new(&mut entropy, "member1").map_err(fail)?;
    let joined = Account::new(&mut entropy, "member2").map_err(fail)?;
    let vault = super::super::store::numbered_id(210, 0);
    let row = super::super::store::numbered_id(211, 0);
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for account in [&gone, &other, &joined] {
        account.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    let (log, _) =
        audience(&mut entropy, &vault, &owner, &[&gone, &other], &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let entries = held
        .logs
        .iter()
        .find(|(held, _)| *held == root)
        .map(|(_, entries)| entries.clone())
        .ok_or("the audience's log")?;
    let store =
        queued_write(dir, &vault, &row, "member0", wrote).map_err(|error| error.to_string())?;
    let mut deployment = Deployment { root, entries };
    let mut device = Sealing::load(&owner.seed, "owner", copied(&held))?;
    device.queued(&store, MEMBERS, "user", ("vault", TABLE));
    let mut counted = Moved::default();
    loop {
        device.advance(&store)?;
        let appends = device.appends();
        if appends.is_empty() {
            return Ok(counted);
        }
        let mut answers = Vec::with_capacity(appends.len());
        for append in &appends {
            if let Some(Value::Array(entries)) = append.args.get("entries") {
                for bytes in entries {
                    let Value::Bytes(bytes) = bytes else {
                        continue;
                    };
                    match decoded(bytes)?.body.op {
                        Op::Remove { .. } => counted.removes += 1,
                        Op::Key { .. } => counted.keys += 1,
                        Op::Add { .. } => counted.adds += 1,
                        _ => {}
                    }
                }
            }
            answers.push(remote::KeyringAnswer::Appended {
                id: append.id,
                result: deployment.append(&append.args),
            });
        }
        device.answer(answers);
    }
}

/// What two queued moves of one membership row left across a crash between them: whether the
/// owner's next value is sealed under a generation the row's second user, removed by the second
/// move, holds, and the `Add`s of its third user the device appended.
#[derive(Default)]
struct Twice {
    exposed: u64,
    added: u64,
}

/// Each append `device` owes at `store`, answered as `deployment` orders it until it owes none;
/// the `Add`s of `member` they carried.
fn drained(
    device: &mut Sealing,
    store: &storage::EmbeddedStore,
    deployment: &mut Deployment,
    member: &Digest,
) -> Result<u64, String> {
    let mut added = 0;
    loop {
        deployment.served(device);
        device.advance(store)?;
        let appends = device.appends();
        if appends.is_empty() {
            return Ok(added);
        }
        let mut answers = Vec::with_capacity(appends.len());
        for append in &appends {
            if let Some(Value::Array(entries)) = append.args.get("entries") {
                for bytes in entries {
                    if let Value::Bytes(bytes) = bytes
                        && matches!(decoded(bytes)?.body.op, Op::Add { member: each, .. } if each.key == *member)
                    {
                        added += 1;
                    }
                }
            }
            answers.push(remote::KeyringAnswer::Appended {
                id: append.id,
                result: deployment.append(&append.args),
            });
        }
        device.answer(answers);
    }
}

/// The generations of `deployment`'s log the account `member` was wrapped, by ordinal: the newest
/// at each `Add` of it, and each `Key` whose recipients name it.
fn holds(deployment: &Deployment, member: &Digest) -> Result<Vec<u32>, String> {
    let mut held = Vec::new();
    let mut keys: u32 = 0;
    for entry in &deployment.entries {
        match decoded(&entry.bytes)?.body.op {
            Op::Add {
                member: added,
                recipient: Some(_),
            } if added.key == *member => held.push(keys.saturating_sub(1)),
            Op::Key { .. } => {
                if entry.recipients.iter().any(|each| each.member == *member) {
                    held.push(keys);
                }
                keys += 1;
            }
            _ => {}
        }
    }
    Ok(held)
}

/// docs/spec/sync/keys.yaml, Added, Ordered: a queued push moves `member0`'s membership row to
/// `member2`, and the device appends and the deployment orders both; a second push moves the row on
/// to `member3`, and the process ends before its keys kept what it owes; the next open owes it
/// from the queue.
fn twice(seed: Digest, dir: &Path) -> Result<Twice, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let gone = Account::new(&mut entropy, "member0").map_err(fail)?;
    let other = Account::new(&mut entropy, "member1").map_err(fail)?;
    let moved = Account::new(&mut entropy, "member2").map_err(fail)?;
    let last = Account::new(&mut entropy, "member3").map_err(fail)?;
    let vault = super::super::store::numbered_id(213, 0);
    let row = super::super::store::numbered_id(214, 0);
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for account in [&gone, &other, &moved, &last] {
        account.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    let (log, _) =
        audience(&mut entropy, &vault, &owner, &[&gone, &other], &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let entries = held
        .logs
        .iter()
        .find(|(held, _)| *held == root)
        .map(|(_, entries)| entries.clone())
        .ok_or("the audience's log")?;
    let store = queued_write(dir, &vault, &row, "member0", Wrote::Patched("member2"))
        .map_err(|error| error.to_string())?;
    store
        .keyrings()
        .keep("bench", &copied(&held))
        .map_err(|error| error.to_string())?;
    let mut deployment = Deployment { root, entries };
    let last_root = last.root().map_err(fail)?;

    let mut device = Sealing::reopen(&owner.seed, "owner", &store, owner.seed)?;
    device.queued(&store, MEMBERS, "user", ("vault", TABLE));
    drained(&mut device, &store, &mut deployment, &last_root)?;
    device.keep(&store)?;
    drop(device);
    queue(&store, "moved", (&vault, &row), Wrote::Patched("member3"))
        .map_err(|error| error.to_string())?;

    let mut device = Sealing::reopen(&owner.seed, "owner", &store, [1; 32])?;
    device.queued(&store, MEMBERS, "user", ("vault", TABLE));
    let added = drained(&mut device, &store, &mut deployment, &last_root)?;
    let sealed = super::attacks::sealed(&mut device, &vault).ok_or("the owner's value unsealed")?;
    let exposed = holds(&deployment, &moved.root().map_err(fail)?)?.contains(&sealed);
    Ok(Twice {
        exposed: u64::from(exposed),
        added,
    })
}

/// The queued memberships' gates and counted lines, and whether they hold.
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let moved = opened([17; 32], &dir, Wrote::Patched("member2"))?;
    let same = opened([18; 32], &dir, Wrote::Patched("member0"))?;
    let inserted = super::super::store::numbered_id(212, 0);
    let added = opened([19; 32], &dir, Wrote::Inserted(&inserted, "member2"))?;
    let twice = twice([20; 32], &dir)?;
    let kept = same.removes + same.keys + same.adds;
    let entries = moved.removes + moved.keys + moved.adds;
    let patched = moved.removes == 1 && moved.keys == 1 && moved.adds == 1 && kept == 0;
    let insert = added.adds == 1 && added.removes + added.keys == 0;
    lines.push(super::super::gate(
        "sealer: a queued patch of a membership row to name another user",
        "entries",
        "entries",
        (1, 1),
        (entries, kept),
        "= 3 (remove, key, add), and 0 for a patch naming the same user",
        patched,
    ));
    lines.push(super::super::gate(
        "sealer: a queued membership insert owed at open",
        "added",
        "entries",
        (1, 1),
        (added.adds, added.removes + added.keys),
        "= 1 add, nothing removed",
        insert,
    ));
    let crossed = twice.exposed == 0 && twice.added == 1;
    lines.push(super::super::gate(
        "sealer: two queued moves of one membership row across a crash",
        "sealed",
        "values",
        (1, 1),
        (twice.exposed, twice.added),
        "= 0 sealed to the row's removed user, and 1 add of its last",
        crossed,
    ));
    lines.push(format!(
        "sealer: queued memberships at open: a patch from one user to another removes {}, keys {}, adds {}; a patch to the same user {kept} entries; an insert adds {}, removes {}, keys {}; two moves across a crash sealed to the removed user {}, added the last {}",
        moved.removes,
        moved.keys,
        moved.adds,
        added.adds,
        added.removes,
        added.keys,
        twice.exposed,
        twice.added
    ));
    Ok(patched && insert && crossed)
}
