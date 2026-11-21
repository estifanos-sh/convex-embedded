//! The `sealer` row's pending deletes: a member whose membership row was delivered deleted and
//! whose `Remove` was ordered, then added again, is sealed to again; and a delete delivered before a
//! restart still holds sealing back after it, until the log removes the user
//! (docs/spec/sync/keys.yaml, Added).

use storage::KeyringsHeld;
use value::{Digest, Hex, Value};

use super::attacks::{Vault, sealed, vault};
use super::{Account, TABLE, copied, fail, member};
use kernel::Sealing;

/// What a re-added member's audience answers: a seal refused across a restart that held the
/// delete, one sealed after the `Remove`, and one after the user was added again.
#[derive(Default)]
struct Readded {
    restarted: u64,
    removed: u64,
    added: u64,
}

/// Each append `device` owes, ordered by the deployment, and the wraps they made.
fn ordered(vault: &mut Vault, device: &mut Sealing) -> Vec<Value> {
    let mut wraps = Vec::new();
    let mut answers = Vec::new();
    for append in device.appends() {
        if let Some(Value::Array(rows)) = append.args.get("wraps") {
            wraps.extend(rows.iter().cloned());
        }
        answers.push(remote::KeyringAnswer::Appended {
            id: append.id,
            result: vault.deployment.append(&append.args),
        });
    }
    device.answer(answers);
    wraps
}

/// The deployment's log served to `observer`, with its wrap among `wraps`.
fn served(
    vault: &Vault,
    observer: &mut Sealing,
    other: &Account,
    wraps: Vec<Value>,
) -> Result<(), String> {
    vault.deployment.served(observer);
    let named = Hex::encode(&other.root().map_err(fail)?);
    if let Some(wrap) = wraps
        .into_iter()
        .find(|wrap| wrap.get("member").and_then(Value::as_str) == Some(named.as_str()))
    {
        observer.answer(vec![remote::KeyringAnswer::Read {
            key: format!("wrap:{}", Hex::encode(&vault.deployment.root)),
            result: Ok(wrap),
        }]);
    }
    Ok(())
}

fn readded(seed: Digest, n: usize) -> Result<Readded, String> {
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
    let reheld = |deleted| KeyringsHeld {
        pins: held.pins.clone(),
        deleted,
        ..copied(&held)
    };
    let mut observer = Sealing::load(&other_seed, "member1", reheld(Vec::new()))?;
    observer.deleted((TABLE, "readded"), "member0");
    let kept = observer.kept();
    let mut restarted = Sealing::load(&other_seed, "member1", reheld(kept.deleted))?;
    let mut counted = Readded {
        restarted: u64::from(sealed(&mut restarted, "readded").is_none()),
        ..Readded::default()
    };

    device.remove((TABLE, "readded"), "member0")?;
    let wraps = ordered(&mut vault, &mut device);
    let other = vault.others.get(1).ok_or("an audience of one member")?;
    served(&vault, &mut observer, other, wraps)?;
    counted.removed = u64::from(sealed(&mut observer, "readded").is_some());

    device.add((TABLE, "readded"), "member0", gone_root, false)?;
    let wraps = ordered(&mut vault, &mut device);
    let other = vault.others.get(1).ok_or("an audience of one member")?;
    served(&vault, &mut observer, other, wraps)?;
    counted.added = u64::from(sealed(&mut observer, "readded").is_some());
    Ok(counted)
}

/// The pending deletes' gates and counted lines, and whether they hold.
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let n = readded([21; 32], 10)?;
    let m = readded([22; 32], 100)?;
    let mut pass = true;
    for (item, unit, at, bound, held) in [
        (
            "sealer: a member added again after its removal",
            "sealed",
            (n.added, m.added),
            "= 1: sealed to again once the log removed and added it",
            n.added == 1 && m.added == 1 && n.removed == 1 && m.removed == 1,
        ),
        (
            "sealer: a delete delivered before a restart",
            "refused",
            (n.restarted, m.restarted),
            "= 1: still refused after the restart, until the log removes the user",
            n.restarted == 1 && m.restarted == 1,
        ),
    ] {
        pass &= held;
        lines.push(super::super::gate(
            item.to_owned(),
            unit,
            unit,
            (10, 100),
            at,
            bound,
            held,
        ));
    }
    lines.push(format!(
        "sealer: pending deletes: across a restart refused n {} 10n {}; after the Remove sealed n {} 10n {}; after the user was added again sealed n {} 10n {}",
        n.restarted, m.restarted, n.removed, m.removed, n.added, m.added
    ));
    Ok(pass)
}
