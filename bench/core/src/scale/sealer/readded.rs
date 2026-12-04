//! The `sealer` row's pending deletes: a member whose membership row was delivered deleted and
//! whose `Remove` was ordered, then added again, is sealed to again; a delete delivered before a
//! restart still holds sealing back after it, until the log removes the user; a delete of a user
//! the directory answers no account for holds nothing back, and a turn looks only at what moved;
//! and a member whose removal and addition one queue owes seals again, whether or not the log grew
//! between them or the device restarted before either was appended (docs/spec/sync/keys.yaml,
//! Added).

use std::path::Path;

use seal::layout::Op;
use storage::KeyringsHeld;
use value::{Digest, Hex, Value};

use super::attacks::{sealed, vault};
use super::{
    Account, Deployment, MEMBERS, TABLE, Wrote, audience, copied, decoded, fail, keyed, member,
    queued_write, restart,
};
use kernel::Sealing;

/// What a re-added member's audience answers: a seal refused across a restart that held the
/// delete, and one sealed there under the generation the removed member holds; one sealed after
/// the `Remove`, and one after the user was added again.
#[derive(Default)]
struct Readded {
    restarted: u64,
    exposed: u64,
    removed: u64,
    added: u64,
}

/// Each append `device` owes, ordered by `deployment`, and the wraps they made.
fn ordered(deployment: &mut Deployment, device: &mut Sealing) -> Vec<Value> {
    let mut wraps = Vec::new();
    let mut answers = Vec::new();
    for append in device.appends() {
        if let Some(Value::Array(rows)) = append.args.get("wraps") {
            wraps.extend(rows.iter().cloned());
        }
        answers.push(remote::KeyringAnswer::Appended {
            id: append.id,
            result: deployment
                .append(&append.args)
                .map_err(remote::KeyringRefusal::plain),
        });
    }
    device.answer(answers);
    wraps
}

/// `deployment`'s log served to `observer`, with the newest of its wraps among `wraps`.
fn served(
    deployment: &Deployment,
    observer: &mut Sealing,
    other: &Account,
    wraps: Vec<Value>,
) -> Result<(), String> {
    deployment.served(observer);
    let named = Hex::encode(&other.root().map_err(fail)?);
    if let Some(wrap) = wraps
        .into_iter()
        .rev()
        .find(|wrap| wrap.get("member").and_then(Value::as_str) == Some(named.as_str()))
    {
        observer.answer(vec![remote::KeyringAnswer::Read {
            key: format!("wrap:{}", Hex::encode(&deployment.root)),
            result: Ok(wrap),
        }]);
    }
    Ok(())
}

fn readded(seed: Digest, n: usize, dir: &Path) -> Result<Readded, String> {
    let mut vault = vault(seed, "readded", n)?;
    let mut device = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    let other = vault.others.get(1).ok_or("an audience of one member")?;
    let gone = vault.others.first().ok_or("an audience of no members")?;
    let gone_root = gone.root().map_err(fail)?;
    let other_seed = other.seed;
    let accounts: Vec<&Account> = std::iter::once(&vault.owner)
        .chain(vault.others.iter())
        .collect();
    let held = member(
        &mut vault.entropy,
        other,
        Some(&vault.owner),
        &accounts,
        &vault.held,
        (vault.deployment.root, &vault.key),
    )?;
    let store = keyed(
        dir,
        "scale-sealer-readded",
        &KeyringsHeld {
            pins: held.pins.clone(),
            ..copied(&held)
        },
    )?;
    let mut observer = Sealing::reopen(&other_seed, "member1", &store, other_seed)?;
    observer.keep(&store)?;
    observer.deleted((TABLE, "readded"), "member0", "");
    let mut observer = restart(observer, &other_seed, "member1", &store, [1; 32])?;
    let restarted = sealed(&mut observer, "readded");
    let mut counted = Readded {
        restarted: u64::from(restarted.is_none()),
        exposed: u64::from(restarted.is_some()),
        ..Readded::default()
    };

    device.remove((TABLE, "readded"), "member0")?;
    let wraps = ordered(&mut vault.deployment, &mut device);
    let other = vault.others.get(1).ok_or("an audience of one member")?;
    served(&vault.deployment, &mut observer, other, wraps)?;
    counted.removed = u64::from(sealed(&mut observer, "readded").is_some());

    device.add((TABLE, "readded"), "member0", gone_root, false)?;
    let wraps = ordered(&mut vault.deployment, &mut device);
    let other = vault.others.get(1).ok_or("an audience of one member")?;
    served(&vault.deployment, &mut observer, other, wraps)?;
    counted.added = u64::from(sealed(&mut observer, "readded").is_some());
    Ok(counted)
}

/// What deletes of users with no account left: the pending deletes and account logs a turn that
/// moved nothing looked at, a seal refused before the directory answered, and one sealed once it
/// answered the user has none.
#[derive(Default)]
struct Unknown {
    visited: u64,
    waited: u64,
    sealed: u64,
}

/// `n` deletes delivered of users no account roots, in `n` audiences this device holds no log of,
/// and one in the audience it seals to; a turn that moves nothing, then the directory's answer
/// that the user in that audience has no account.
fn unknown(seed: Digest, n: usize, dir: &Path) -> Result<Unknown, String> {
    let mut vault = vault(seed, "unknown", 2)?;
    let other = vault.others.get(1).ok_or("an audience of one member")?;
    let other_seed = other.seed;
    let accounts: Vec<&Account> = std::iter::once(&vault.owner)
        .chain(vault.others.iter())
        .collect();
    let held = member(
        &mut vault.entropy,
        other,
        Some(&vault.owner),
        &accounts,
        &vault.held,
        (vault.deployment.root, &vault.key),
    )?;
    let store = keyed(
        dir,
        "scale-sealer-unknown",
        &KeyringsHeld {
            pins: held.pins.clone(),
            ..copied(&held)
        },
    )?;
    let mut device = Sealing::reopen(&other_seed, "member1", &store, other_seed)?;
    for at in 0..n {
        device.deleted(
            (TABLE, &format!("elsewhere{at}")),
            &format!("invited{at}"),
            "",
        );
    }
    device.deleted((TABLE, "unknown"), "invited", "");
    device.turn(&store)?;
    let before = device.pruned();
    device.turn(&store)?;
    let mut counted = Unknown {
        visited: device.pruned() - before,
        waited: u64::from(sealed(&mut device, "unknown").is_none()),
        ..Unknown::default()
    };
    device.answer(vec![remote::KeyringAnswer::Read {
        key: "user:invited".to_owned(),
        result: Ok(Value::Array(Vec::new())),
    }]);
    device.turn(&store)?;
    counted.sealed = u64::from(sealed(&mut device, "unknown").is_some());
    Ok(counted)
}

/// One step of a device's own commits, in their order.
#[derive(Clone, Copy)]
enum Step<'a> {
    /// A membership owed by a push of its own: the membership row (`row`, the one the store holds,
    /// or another inserted), the user it names, and whether it is the row's removal.
    Owe(&'a str, &'a str, bool),
    /// The audience's log grown by one entry, `member2`'s `Add`, ordered before what is owed is
    /// appended.
    Grown,
    /// The device restarted: its turn kept, its keys dropped and opened from the store.
    Restarted,
}

/// What `member0`'s removal and addition left once the owner's device appended what `steps` owe,
/// each ordered as the deployment orders it: the `Remove` entries the log holds, and whether
/// `member0`'s device seals to the audience again.
fn rejoined(seed: Digest, dir: &Path, steps: &[Step<'_>]) -> Result<(u64, u64), String> {
    let mut entropy = seal::Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let rejoining = Account::new(&mut entropy, "member0").map_err(fail)?;
    let other = Account::new(&mut entropy, "member1").map_err(fail)?;
    let moved = Account::new(&mut entropy, "member2").map_err(fail)?;
    let vault = super::super::store::numbered_id(220, 0);
    let row = super::super::store::numbered_id(221, 0);
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for account in [&rejoining, &other, &moved] {
        account.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    let (log, key) = audience(
        &mut entropy,
        &vault,
        &owner,
        &[&rejoining, &other],
        &mut held,
    )
    .map_err(fail)?;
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
    let store = queued_write(dir, &vault, &row, "member0", Wrote::Patched("member0"))
        .map_err(|error| error.to_string())?;
    store
        .keyrings()
        .keep("bench", &copied(&held))
        .map_err(|error| error.to_string())?;
    let mut deployment = Deployment::new(root, entries);
    let mut device = Sealing::reopen(&owner.seed, "owner", &store, owner.seed)?;
    let mut wraps = Vec::new();
    for step in steps {
        match *step {
            Step::Owe(member, user, removed) => {
                let member = if member == "row" {
                    row.as_str()
                } else {
                    member
                };
                device.owe((TABLE, &vault), user, (MEMBERS, member), removed);
            }
            Step::Grown => {
                device.add(
                    (TABLE, &vault),
                    "member2",
                    moved.root().map_err(fail)?,
                    false,
                )?;
                wraps.extend(ordered(&mut deployment, &mut device));
            }
            Step::Restarted => {
                device = restart(device, &owner.seed, "owner", &store, [2; 32])?;
            }
        }
    }
    loop {
        device.advance(&store)?;
        let made = ordered(&mut deployment, &mut device);
        if made.is_empty() {
            break;
        }
        wraps.extend(made);
    }
    let removes = deployment
        .entries
        .iter()
        .filter_map(|entry| decoded(&entry.bytes).ok())
        .filter(|entry| matches!(entry.body.op, Op::Remove { .. }))
        .count();
    let accounts = [&owner, &rejoining, &other, &moved];
    let held = member(
        &mut entropy,
        &rejoining,
        Some(&owner),
        &accounts,
        &held,
        (root, &key),
    )?;
    let mut observer = Sealing::load(&rejoining.seed, "member0", held)?;
    served(&deployment, &mut observer, &rejoining, wraps)?;
    Ok((
        u64::try_from(removes).unwrap_or(u64::MAX),
        u64::from(sealed(&mut observer, &vault).is_some()),
    ))
}

/// The `Remove`s a queue's owes appended, and whether the user they removed sealed again.
type Rejoined = (u64, u64);

/// What each queue of a user's removal and addition removed and sealed.
struct Queues {
    reinserted: Rejoined,
    returned: Rejoined,
    grown: Rejoined,
    restarted: Rejoined,
}

/// A membership row deleted and another of its user inserted in one queue; one moved to another
/// user and back; a row deleted, the log grown, and another of its user inserted; and the move
/// away and back across a restart before any was appended: what each removes and seals.
fn queues(dir: &Path) -> Result<Queues, String> {
    let moved = [
        Step::Owe("row", "member0", true),
        Step::Owe("row", "member2", false),
        Step::Owe("row", "member2", true),
        Step::Owe("row", "member0", false),
    ];
    let mut restarted = moved.to_vec();
    restarted.push(Step::Restarted);
    Ok(Queues {
        reinserted: rejoined(
            [24; 32],
            dir,
            &[
                Step::Owe("row", "member0", true),
                Step::Owe("inserted", "member0", false),
            ],
        )?,
        returned: rejoined([25; 32], dir, &moved)?,
        grown: rejoined(
            [26; 32],
            dir,
            &[
                Step::Owe("row", "member0", true),
                Step::Grown,
                Step::Owe("inserted", "member0", false),
            ],
        )?,
        restarted: rejoined([27; 32], dir, &restarted)?,
    })
}

/// The gates and counted line of a user's removal and addition one queue owes, and whether they
/// hold.
fn queued(lines: &mut Vec<String>, dir: &Path) -> Result<bool, String> {
    let Queues {
        reinserted,
        returned,
        grown,
        restarted,
    } = queues(dir)?;
    let mut pass = true;
    for (item, unit, scale, at, bound, held) in [
        (
            "sealer: a membership row deleted and another of its user inserted, one queue",
            "sealed",
            (1, 1),
            (reinserted.1, reinserted.1),
            "= 1: the user, removed once, seals again",
            reinserted == (1, 1),
        ),
        (
            "sealer: a membership row moved to another user and back, one queue",
            "sealed",
            (1, 1),
            (returned.1, returned.1),
            "= 1: the user, removed once, seals again",
            returned == (1, 1),
        ),
        (
            "sealer: a membership row deleted, the log grown, another of its user inserted",
            "sealed",
            (1, 1),
            (grown.1, grown.1),
            "= 1: the user, removed once, seals again",
            grown == (1, 1),
        ),
        (
            "sealer: a membership row moved to another user and back across a restart",
            "sealed",
            (1, 1),
            (restarted.1, restarted.1),
            "= 1: the user, removed once, seals again",
            restarted == (1, 1),
        ),
    ] {
        pass &= held;
        lines.push(super::super::gate(
            item.to_owned(),
            unit,
            unit,
            scale,
            at,
            bound,
            held,
        ));
    }
    lines.push(format!(
        "sealer: a removal and an addition of one user: delete then reinsert removes {} seals {}; moved away and back removes {} seals {}; the log grown between removes {} seals {}; moved away and back across a restart removes {} seals {}",
        reinserted.0,
        reinserted.1,
        returned.0,
        returned.1,
        grown.0,
        grown.1,
        restarted.0,
        restarted.1
    ));
    Ok(pass)
}

/// The pending deletes' gates and counted lines, and whether they hold.
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let n = readded([21; 32], 10, &dir)?;
    let m = readded([22; 32], 100, &dir)?;
    let few = unknown([23; 32], 10, &dir)?;
    let many = unknown([23; 32], 100, &dir)?;
    let mut pass = queued(lines, &dir)?;
    for (item, unit, scale, at, bound, held) in [
        (
            "sealer: a member added again after its removal",
            "sealed",
            (10, 100),
            (n.added, m.added),
            "= 1: sealed to again once the log removed and added it",
            n.added == 1 && m.added == 1 && n.removed == 1 && m.removed == 1,
        ),
        (
            "sealer: a delete delivered before a restart",
            "refused",
            (10, 100),
            (n.restarted, m.restarted),
            "= 1: still refused after the restart, until the log removes the user",
            n.restarted == 1 && m.restarted == 1,
        ),
        (
            "sealer: a delete delivered before a restart, sealed to the removed member",
            "sealed",
            (10, 100),
            (n.exposed, m.exposed),
            "= 0: nothing sealed under the generation the removed member holds",
            n.exposed == 0 && m.exposed == 0,
        ),
        (
            "sealer: a turn over n pending deletes that moved none",
            "visited",
            (10, 100),
            (few.visited, many.visited),
            "= 0: a turn looks only at what moved",
            few.visited == 0 && many.visited == 0,
        ),
        (
            "sealer: a delete of a user the directory answers no account for",
            "sealed",
            (10, 100),
            (few.sealed, many.sealed),
            "= 1 once answered, refused before",
            few.sealed == 1 && many.sealed == 1 && few.waited == 1 && many.waited == 1,
        ),
    ] {
        pass &= held;
        lines.push(super::super::gate(
            item.to_owned(),
            unit,
            unit,
            scale,
            at,
            bound,
            held,
        ));
    }
    lines.push(format!(
        "sealer: pending deletes: across a restart refused n {} 10n {}, sealed to the removed member n {} 10n {}; after the Remove sealed n {} 10n {}; after the user was added again sealed n {} 10n {}",
        n.restarted, m.restarted, n.exposed, m.exposed, n.removed, m.removed, n.added, m.added
    ));
    lines.push(format!(
        "sealer: deletes of users with no account: an idle turn over 11 pending visited {}, over 101 visited {}; refused before the directory answered n {} 10n {}; sealed once it answered none n {} 10n {}",
        few.visited, many.visited, few.waited, many.waited, few.sealed, many.sealed
    ));
    Ok(pass)
}
