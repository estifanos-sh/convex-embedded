//! The `sealer` row's walks: the generations a sender record's ordinal lookup visits, the
//! audiences a sealed file's lookup of its own sender visits, each at `n` and `10n`, and a value
//! under an older generation opened by a device that opened a newer one since
//! (docs/spec/sync/keys.yaml, Sender; arch/review-seal-3.md, L1 and L2).

use seal::Entropy;
use storage::{KeyringWrap, KeyringsHeld};
use value::{Digest, Hex, Value};

use super::attacks::vault;
use super::{Account, FIELD, Rotated, TABLE, audience, copied, fail, member, reopened, row, unhex};
use kernel::Sealing;

/// The generations visited by the sender records' lookups of a reopen of an audience whose
/// owner sealed one value under each of `n` generations, each past a member's removal.
fn ordinals(seed: Digest, n: usize) -> Result<(u64, u64), String> {
    let row = row(0);
    let v = vault(seed, &row, n)?;
    let own = v.owner.root().map_err(fail)?;
    let root = v.deployment.root;
    let mut rotated = Rotated {
        logs: std::iter::once((
            root,
            super::Deployment::new(root, v.deployment.entries.clone()),
        ))
        .collect(),
        wraps: Vec::new(),
        senders: Vec::new(),
    };
    let mut owner = Sealing::load(&v.owner.seed, "owner", copied(&v.held))?;
    for at in 0..n {
        owner.seal((TABLE, &row), FIELD, b"after")?;
        rotated.ordered(&mut owner, None)?;
        owner.remove((TABLE, &row), &format!("member{at}"))?;
        rotated.ordered(&mut owner, None)?;
    }
    owner.seal((TABLE, &row), FIELD, b"after")?;
    rotated.ordered(&mut owner, None)?;
    let kept = owner.kept();
    let held = reopened(&v.held, &kept, &rotated, &[own, v.owner.device.key()]);
    let records = u64::try_from(held.senders.len()).unwrap_or(u64::MAX);
    let reopened = Sealing::load(&v.owner.seed, "owner", held)?;
    Ok((reopened.visited()[0], records))
}

/// The audiences visited by a sealed file's lookups of its own sender, one for each value the
/// owner sealed to each of `n` audiences, and the lookups that found the audience sealed to.
fn owns(seed: Digest, n: usize) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let other = Account::new(&mut entropy, "member0").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    other.held(&mut entropy, false, &mut held).map_err(fail)?;
    for at in 0..n {
        audience(&mut entropy, &row(at), &owner, &[&other], &mut held).map_err(fail)?;
    }
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    let mut sealed = Vec::with_capacity(n);
    for at in 0..n {
        let row = row(at);
        let envelope = device.seal((TABLE, &row), FIELD, b"after")?;
        sealed.push((row, envelope));
    }
    let before = device.visited()[1];
    let mut found = 0;
    for (row, envelope) in &sealed {
        found += u64::from(device.own(envelope) == Some((TABLE.to_owned(), row.clone())));
    }
    Ok((device.visited()[1] - before, found))
}

/// The wrap of the audience `root` an append carried to `member`, as a read of it answers.
fn wrap_to(appends: &[remote::KeyringAppend], member: &Digest) -> Option<Value> {
    let member = Hex::encode(member);
    appends
        .iter()
        .find_map(|append| match append.args.get("wraps") {
            Some(Value::Array(wraps)) => wraps
                .iter()
                .find(|wrap| wrap.get("member").and_then(Value::as_str) == Some(member.as_str()))
                .cloned(),
            _ => None,
        })
}

/// The owner removes a member, answering each append itself, and hands back the wrap of the fresh
/// generation to `to`.
fn removed(
    owner: &mut Sealing,
    deployment: &mut super::Deployment,
    (row, user): (&str, &str),
    to: &Digest,
) -> Result<Value, String> {
    owner.remove((TABLE, row), user)?;
    let appends = owner.appends();
    let wrap = wrap_to(&appends, to).ok_or("a wrap of the fresh generation")?;
    let answers = appends
        .iter()
        .map(|append| remote::KeyringAnswer::Appended {
            id: append.id,
            result: deployment
                .append(&append.args)
                .map_err(remote::KeyringRefusal::plain),
        })
        .collect();
    owner.answer(answers);
    Ok(wrap)
}

/// arch/review-seal-3.md, L1: a member's device opened the audience's second generation at its
/// open, then the third once a removal re-keyed it, and opens a value the owner sealed under the
/// first: whether it opened, with no restart between.
fn older(seed: Digest) -> Result<u64, String> {
    let row = row(0);
    let mut v = vault(seed, &row, 3)?;
    let root = v.deployment.root;
    let other = v.others.first().ok_or("an audience of no members")?;
    let other_root = other.root().map_err(fail)?;
    let mut owner = Sealing::load(&v.owner.seed, "owner", copied(&v.held))?;
    let early = owner.seal((TABLE, &row), FIELD, b"after")?;
    v.deployment.appended(&mut owner);
    let second = removed(
        &mut owner,
        &mut v.deployment,
        (&row, "member2"),
        &other_root,
    )?;

    let accounts: Vec<&Account> = std::iter::once(&v.owner).chain(v.others.iter()).collect();
    let mut entropy = Entropy::new(seed);
    let mut held = member(
        &mut entropy,
        other,
        Some(&v.owner),
        &accounts,
        &v.held,
        (root, &v.key),
    )?;
    for (each, entries) in &mut held.logs {
        if *each == root {
            entries.clone_from(&v.deployment.entries);
        }
    }
    held.wraps.retain(|wrap| wrap.root != root);
    held.senders.extend(v.held.senders.iter().cloned());
    let text =
        |value: &Value, field: &str| value.get(field).and_then(Value::as_str).map(str::to_owned);
    let bytes = |value: &Value, field: &str| match value.get(field) {
        Some(Value::Bytes(bytes)) => Some(bytes.clone()),
        _ => None,
    };
    held.wraps.push(KeyringWrap {
        root,
        key: text(&second, "key")
            .as_deref()
            .and_then(unhex)
            .ok_or("a wrap's key")?,
        member: other_root,
        recipient: bytes(&second, "recipient")
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or("a wrap's recipient")?,
        bytes: bytes(&second, "bytes").ok_or("a wrap's bytes")?,
    });
    let mut device = Sealing::load(&other.seed, "member0", held)?;
    let third = removed(
        &mut owner,
        &mut v.deployment,
        (&row, "member1"),
        &other_root,
    )?;
    v.deployment.served(&mut device);
    device.answer(vec![remote::KeyringAnswer::Read {
        key: format!("wrap:{}", Hex::encode(&root)),
        result: Ok(third),
    }]);
    Ok(u64::from(
        device
            .open((TABLE, &row), FIELD, &early)
            .is_ok_and(|plaintext| plaintext == b"after"),
    ))
}

/// The walks' gates and counted lines, and whether they hold.
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let (n, m) = (10, 100);
    let ((walked_n, records_n), (walked_m, records_m)) =
        (ordinals([60; 32], n)?, ordinals([61; 32], m)?);
    let ((scanned_n, found_n), (scanned_m, found_m)) = (owns([62; 32], n)?, owns([63; 32], m)?);
    let opened = older([64; 32])?;
    let expected = |k: usize| u64::try_from(k).unwrap_or(u64::MAX);
    let mut pass = true;
    for (item, unit, at, bound, held) in [
        (
            "sealer: a reopen's sender records of an audience of n generations",
            "visited",
            (walked_n, walked_m),
            "= records: one lookup a record, never a walk of the generations",
            walked_n == records_n && walked_m == records_m,
        ),
        (
            "sealer: a sealed file's lookups of its own sender, one a value of n audiences",
            "visited",
            (scanned_n, scanned_m),
            "= n: one audience a lookup, never a scan of every audience",
            scanned_n == expected(n)
                && scanned_m == expected(m)
                && found_n == expected(n)
                && found_m == expected(m),
        ),
        (
            "sealer: a value under an older generation, opened once a newer one opened",
            "opened",
            (opened, opened),
            "= 1, with no restart",
            opened == 1,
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
        "sealer: walks: a reopen's sender records n {records_n} 10n {records_m}, generations visited n {walked_n} 10n {walked_m}; own-sender lookups found n {found_n} 10n {found_m}, audiences visited n {scanned_n} 10n {scanned_m}; an older generation's value opened {opened}",
    ));
    Ok(pass)
}
