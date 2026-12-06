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
    /// Whether `keys.state.unverified` listed the added user when the device appended no more.
    unverified: bool,
}

/// The entries a device appended at open for a queued push that wrote `member0`'s membership row
/// as `wrote` says, each append answered as the deployment orders it until it appends no more;
/// with `pinned`, the owner's account log `Pin`s `member2` first, a direct pin of it, and without
/// it `member2` is a pending add (docs/spec/sync/keys.yaml, Trusted, Added).
fn opened(seed: Digest, dir: &Path, wrote: Wrote<'_>, pinned: bool) -> Result<Moved, String> {
    let mut entropy = Entropy::new(seed);
    let mut owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let gone = Account::new(&mut entropy, "member0").map_err(fail)?;
    let other = Account::new(&mut entropy, "member1").map_err(fail)?;
    let joined = Account::new(&mut entropy, "member2").map_err(fail)?;
    if pinned {
        owner.pin(&[joined.root().map_err(fail)?]).map_err(fail)?;
    }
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
    let mut deployment = Deployment::new(root, entries);
    let mut device = Sealing::load(&owner.seed, "owner", copied(&held))?;
    device.queued(&store, MEMBERS, "user", ("vault", TABLE));
    let mut counted = Moved::default();
    loop {
        device.advance(&store)?;
        let appends = device.appends();
        if appends.is_empty() {
            counted.unverified = device.unverified().iter().any(|user| user == "member2");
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
                result: deployment
                    .append(&append.args)
                    .map_err(remote::KeyringRefusal::plain),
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
                result: deployment
                    .append(&append.args)
                    .map_err(remote::KeyringRefusal::plain),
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
                ..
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
    let mut owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let gone = Account::new(&mut entropy, "member0").map_err(fail)?;
    let other = Account::new(&mut entropy, "member1").map_err(fail)?;
    let moved = Account::new(&mut entropy, "member2").map_err(fail)?;
    let last = Account::new(&mut entropy, "member3").map_err(fail)?;
    // docs/spec/sync/keys.yaml, Trusted: the users the moves add are pinned direct, as a scan pins.
    owner
        .pin(&[moved.root().map_err(fail)?, last.root().map_err(fail)?])
        .map_err(fail)?;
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
    let mut deployment = Deployment::new(root, entries);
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

/// What `k` queued moves of one membership row back and forth between two users left, the device
/// restarted after each was ordered and the process ending before its keys kept the last: whether
/// the owner's next value is sealed under a generation the user the last move removed holds, the
/// `Add`s of the last user the last open appended, the entries every move appended, and the
/// memberships each open owed again from its queue at most.
#[derive(Default)]
struct Returned {
    exposed: u64,
    added: u64,
    entries: u64,
    owed: u64,
}

/// docs/spec/sync/keys.yaml, Added, Ordered: `member0`'s membership row moved to `member2`, back,
/// and so on, `k` queued pushes in all; each open owes the queue's newest push, the deployment
/// orders what it appends, and the device keeps it, but for the last, which the process ends
/// before keeping.
fn returns(seed: Digest, dir: &Path, k: usize) -> Result<Returned, String> {
    let mut entropy = Entropy::new(seed);
    let mut owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let first = Account::new(&mut entropy, "member0").map_err(fail)?;
    let other = Account::new(&mut entropy, "member1").map_err(fail)?;
    let second = Account::new(&mut entropy, "member2").map_err(fail)?;
    owner.pin(&[second.root().map_err(fail)?]).map_err(fail)?;
    let vault = super::super::store::numbered_id(215, 0);
    let row = super::super::store::numbered_id(216, 0);
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for account in [&first, &other, &second] {
        account.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    let (log, _) =
        audience(&mut entropy, &vault, &owner, &[&first, &other], &mut held).map_err(fail)?;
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
    let named = |at: usize| if at % 2 == 0 { "member2" } else { "member0" };
    let store = queued_write(dir, &vault, &row, "member0", Wrote::Patched(named(0)))
        .map_err(|error| error.to_string())?;
    store
        .keyrings()
        .keep("bench", &copied(&held))
        .map_err(|error| error.to_string())?;
    let mut deployment = Deployment::new(root, entries);
    let (last, removed) = if k % 2 == 1 {
        (&second, &first)
    } else {
        (&first, &second)
    };
    let last_root = last.root().map_err(fail)?;
    let before = deployment.entries.len();
    let mut counted = Returned::default();
    for at in 1..=k {
        if at > 1 {
            queue(
                &store,
                &format!("moved{at}"),
                (&vault, &row),
                Wrote::Patched(named(at - 1)),
            )
            .map_err(|error| error.to_string())?;
        }
        let drawn = [u8::try_from(at % 251).unwrap_or(0).wrapping_add(1); 32];
        let mut device = Sealing::reopen(&owner.seed, "owner", &store, drawn)?;
        device.queued(&store, MEMBERS, "user", ("vault", TABLE));
        counted.owed = counted
            .owed
            .max(u64::try_from(device.owed()).unwrap_or(u64::MAX));
        let added = drained(&mut device, &store, &mut deployment, &last_root)?;
        if at < k {
            device.keep(&store)?;
            continue;
        }
        counted.added = added;
        let sealed =
            super::attacks::sealed(&mut device, &vault).ok_or("the owner's value unsealed")?;
        counted.exposed =
            u64::from(holds(&deployment, &removed.root().map_err(fail)?)?.contains(&sealed));
    }
    counted.entries = u64::try_from(deployment.entries.len() - before).unwrap_or(u64::MAX);
    Ok(counted)
}

/// The queued memberships' gates and counted lines, and whether they hold.
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let moved = opened([17; 32], &dir, Wrote::Patched("member2"), true)?;
    let same = opened([18; 32], &dir, Wrote::Patched("member0"), true)?;
    let inserted = super::super::store::numbered_id(212, 0);
    let added = opened([19; 32], &dir, Wrote::Inserted(&inserted, "member2"), true)?;
    let unpinned = super::super::store::numbered_id(217, 0);
    let pending = opened([27; 32], &dir, Wrote::Inserted(&unpinned, "member2"), false)?;
    let twice = twice([20; 32], &dir)?;
    let returned = [3, 4, 10, 100].map(|k| (k, returns([26; 32], &dir, k)));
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
    let unverified = pending.adds == 0 && pending.unverified;
    lines.push(super::super::gate(
        "sealer: a queued membership insert of a user no pin names",
        "added",
        "entries",
        (1, 1),
        (pending.adds, u64::from(pending.unverified)),
        "= 0 adds, the user listed in keys.state.unverified",
        unverified,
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
    let mut back = true;
    for (k, counted) in returned {
        let counted = counted?;
        let count = u64::try_from(k).unwrap_or(u64::MAX);
        let held = counted.exposed == 0
            && counted.added == 1
            && counted.entries == 3 * count
            && counted.owed == 2;
        back &= held;
        lines.push(super::super::gate(
            format!("sealer: {k} queued moves of one membership row back and forth across a crash"),
            "sealed",
            "values",
            (1, 1),
            (counted.exposed, counted.added),
            "= 0 sealed to the user the last move removed, and 1 add of its last",
            held,
        ));
        lines.push(format!(
            "sealer: {k} moves back and forth across a crash: sealed to the removed user {}, added the last {}, entries {} ({} a move), owed again at an open at most {}",
            counted.exposed,
            counted.added,
            counted.entries,
            counted.entries / count,
            counted.owed
        ));
    }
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
    Ok(patched && insert && unverified && crossed && back)
}
