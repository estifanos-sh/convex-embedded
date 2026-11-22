//! The `sealer` row's rotated accounts: a member account that removed a device, and what the
//! other members' devices seal, admit and re-key after it, at `k` and `10k` audiences
//! (docs/spec/sync/keys.yaml, Generation, Recipient; arch/review-seal-3.md, M1 to M3).

use std::path::Path;

use seal::layout::{Op, Wrap};
use seal::{Entropy, Key};
use storage::{KeyringWrap, KeyringsHeld};
use value::Digest;

use super::{
    Account, Deployment, FIELD, Rotated, Rotation, TABLE, audience, copied, decoded, encoded, fail,
    keyed, opened, reopened, row,
};
use kernel::Sealing;

/// The deployment holding every log of `held` as it is.
fn deployed(held: &KeyringsHeld) -> Rotated {
    Rotated {
        logs: held
            .logs
            .iter()
            .map(|(root, entries)| {
                (
                    *root,
                    Deployment {
                        root: *root,
                        entries: entries.clone(),
                    },
                )
            })
            .collect(),
        wraps: Vec::new(),
        senders: Vec::new(),
    }
}

/// The audience `root`'s generation `key` wrapped to `account`'s generation `public`.
fn wrapped(
    entropy: &mut Entropy,
    root: Digest,
    key: &Key,
    (account, public): (Digest, [u8; 32]),
) -> Result<KeyringWrap, String> {
    let wrap = seal::wrap(entropy, &root, &public, key).map_err(fail)?;
    Ok(KeyringWrap {
        root,
        key: *key.id(),
        member: account,
        recipient: public,
        bytes: encoded(&wrap, Wrap::encode),
    })
}

/// The public half of the newest generation `entries` key the account `root` to.
fn newest_public(held: &KeyringsHeld, root: &Digest) -> Result<[u8; 32], String> {
    let mut newest = None;
    for (each, entries) in &held.logs {
        if each != root {
            continue;
        }
        for held in entries {
            if let Op::Key { recipient, .. } = decoded(&held.bytes)?.body.op {
                newest = Some(recipient);
            }
        }
    }
    newest.ok_or_else(|| "an account generation".to_owned())
}

/// arch/review-seal-3.md, M1: device A of an account of three removes device D, then device B,
/// which re-keys the account's `k` audiences, is answered each audience's wrap naming the
/// account's newest generation as its recipient, `lied`, or the one the audience's `Key` names:
/// the audiences B re-keyed.
fn lied(seed: Digest, k: usize, lied: bool) -> Result<u64, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::with(&mut entropy, "owner", 2).map_err(fail)?;
    let member = Account::new(&mut entropy, "member0").map_err(fail)?;
    let [(b_seed, b), (_, d)] = owner.others.as_slice() else {
        return Err("an account of three devices".to_owned());
    };
    let own = owner.root().map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    member.held(&mut entropy, false, &mut held).map_err(fail)?;
    for at in 0..k {
        audience(&mut entropy, &row(at), &owner, &[&member], &mut held).map_err(fail)?;
    }
    let mut rotated = deployed(&held);
    let mut a = Sealing::load(&owner.seed, "owner", copied(&held))?;
    a.revoke(&d.key())?;
    rotated.ordered(&mut a, None)?;
    let kept = a.kept();
    let fresh = newest_public(&reopened(&held, &kept, &rotated, &[]), &own)?;

    let mut b_held = reopened(&held, &kept, &rotated, &[own, b.key()]);
    b_held
        .wraps
        .retain(|wrap| wrap.root != own || wrap.member == b.key());
    if lied {
        for wrap in b_held.wraps.iter_mut().filter(|wrap| wrap.member == own) {
            wrap.recipient = fresh;
        }
    }
    let mut device_b = Sealing::load(b_seed, "owner", b_held)?;
    let mut counted = Rotation::default();
    device_b.rotate()?;
    rotated.ordered(&mut device_b, Some(&mut counted))?;
    Ok(counted.appends)
}

/// What a member's device removal left in the audiences another member seals to: the seals that
/// waited on the re-key, the re-keys appended, the audiences looked at, and the values the
/// remaining and the removed device of the member opened.
#[derive(Clone, Copy, Default)]
struct Moved {
    waited: u64,
    unsealed: u64,
    rekeyed: u64,
    looked: u64,
    remaining: u64,
    removed: u64,
}

/// arch/review-seal-3.md, M3: member B's device B1 removes B's device D while B shares `k`
/// audiences with the owner A, who shares `k` more with member C; A, its log of B's account read
/// once, seals one value to each of the `2k` audiences, re-keying past B's removed device first,
/// and B1 and D try to open them.
#[expect(
    clippy::too_many_lines,
    reason = "one member's device removal, the other member's seals and both devices' opens"
)]
fn moved(seed: Digest, k: usize, dir: &Path) -> Result<Moved, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let shared = Account::with(&mut entropy, "member0", 1).map_err(fail)?;
    let other = Account::new(&mut entropy, "member1").map_err(fail)?;
    let [(gone_seed, gone)] = shared.others.as_slice() else {
        return Err("an account of two devices".to_owned());
    };
    let shared_root = shared.root().map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    shared.held(&mut entropy, false, &mut held).map_err(fail)?;
    other.held(&mut entropy, false, &mut held).map_err(fail)?;
    let mut first = Vec::with_capacity(k);
    let mut roots = Vec::with_capacity(k);
    for at in 0..2 * k {
        let with = if at < k { &shared } else { &other };
        let (log, key) =
            audience(&mut entropy, &row(at), &owner, &[with], &mut held).map_err(fail)?;
        if at < k {
            let root = log
                .first()
                .ok_or("an audience with no root")?
                .digest()
                .map_err(fail)?;
            first.push(wrapped(
                &mut entropy,
                root,
                &key,
                (shared_root, shared.public),
            )?);
            roots.push(root);
        }
    }
    let mut rotated = deployed(&held);

    let mut shared_own = KeyringsHeld::default();
    shared
        .held(&mut entropy, true, &mut shared_own)
        .map_err(fail)?;
    let mut remaining = Sealing::load(&shared.seed, "member0", shared_own)?;
    remaining.revoke(&gone.key())?;
    rotated.ordered(&mut remaining, None)?;
    let shared_kept = remaining.kept();

    let store = keyed(dir, "scale-sealer-moved", &copied(&held))?;
    let mut a = Sealing::reopen(&owner.seed, "owner", &store, owner.seed)?;
    if let Some(log) = rotated.logs.get(&shared_root) {
        log.served(&mut a);
    }
    let mut counted = Moved::default();
    let rows: Vec<String> = (0..2 * k).map(row).collect();
    for row in &rows {
        counted.waited += u64::from(a.seal((TABLE, row), FIELD, b"after").is_err());
    }
    a.turn(&store)?;
    let mut rotation = Rotation::default();
    rotated.ordered(&mut a, Some(&mut rotation))?;
    counted.rekeyed = rotation.appends;
    counted.looked = a.visited()[2];
    let mut sealed = Vec::with_capacity(2 * k);
    for row in &rows {
        match a.seal((TABLE, row), FIELD, b"after") {
            Ok(envelope) => sealed.push((row.clone(), envelope)),
            Err(_) => counted.unsealed += 1,
        }
    }
    rotated.ordered(&mut a, None)?;
    let sealed_shared: Vec<(String, Vec<u8>)> = sealed
        .iter()
        .filter(|(row, _)| rows.iter().take(k).any(|each| each == row))
        .cloned()
        .collect();

    let mut remaining_held = reopened(
        &held,
        &shared_kept,
        &rotated,
        &[shared_root, shared.device.key()],
    );
    remaining_held
        .wraps
        .retain(|wrap| wrap.root != shared_root || wrap.member == shared.device.key());
    remaining_held.wraps.extend(first.iter().cloned());
    for (root, entries) in &mut remaining_held.logs {
        if let Some(log) = rotated.logs.get(root) {
            entries.clone_from(&log.entries);
        }
    }
    let mut device_b1 = Sealing::load(&shared.seed, "member0", remaining_held)?;
    counted.remaining = opened(&mut device_b1, &sealed_shared);

    let mut gone_held = KeyringsHeld::default();
    owner
        .held(&mut entropy, false, &mut gone_held)
        .map_err(fail)?;
    shared
        .held(&mut entropy, false, &mut gone_held)
        .map_err(fail)?;
    other
        .held(&mut entropy, false, &mut gone_held)
        .map_err(fail)?;
    gone_held.wraps.push(wrapped(
        &mut entropy,
        shared_root,
        &shared.key,
        (gone.key(), *gone.holder().public()),
    )?);
    gone_held.logs.extend(
        roots
            .iter()
            .filter_map(|root| Some((*root, rotated.logs.get(root)?.entries.clone()))),
    );
    gone_held.wraps.extend(first);
    gone_held.wraps.extend(
        rotated
            .wraps
            .iter()
            .filter(|wrap| wrap.member == shared_root)
            .cloned(),
    );
    gone_held.senders.extend(held.senders.iter().cloned());
    gone_held.senders.extend(rotated.senders.iter().cloned());
    let mut device_d = Sealing::load(gone_seed, "member0", gone_held)?;
    counted.removed = opened(&mut device_d, &sealed);
    Ok(counted)
}

/// What a removed device's `Add` in the window before its account's audiences re-key left: whether
/// the deployment ordered it, and whether a member's device that holds its removal admitted it.
#[derive(Clone, Copy, Default)]
struct Window {
    ordered: u64,
    admitted: u64,
}

/// arch/review-seal-3.md, M2: member B's device B1 removes B's device D; before any device
/// re-keys the audience B shares with the owner, D appends an `Add` of an attacker's account, and
/// the owner's device, its log of B's account read past the removal, reads the audience's.
fn window(seed: Digest) -> Result<Window, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let b = Account::with(&mut entropy, "member0", 1).map_err(fail)?;
    let attacker = Account::new(&mut entropy, "attacker").map_err(fail)?;
    let [(d_seed, d)] = b.others.as_slice() else {
        return Err("an account of two devices".to_owned());
    };
    let b_root = b.root().map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    b.held(&mut entropy, false, &mut held).map_err(fail)?;
    attacker
        .held(&mut entropy, false, &mut held)
        .map_err(fail)?;
    let (log, key) = audience(&mut entropy, &row(0), &owner, &[&b], &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let mut rotated = deployed(&held);
    let mut a = Sealing::load(&owner.seed, "owner", copied(&held))?;

    let mut b_own = KeyringsHeld::default();
    b.held(&mut entropy, true, &mut b_own).map_err(fail)?;
    let mut b1 = Sealing::load(&b.seed, "member0", b_own)?;
    b1.revoke(&d.key())?;
    rotated.ordered(&mut b1, None)?;

    let mut d_held = KeyringsHeld::default();
    owner.held(&mut entropy, false, &mut d_held).map_err(fail)?;
    b.held(&mut entropy, false, &mut d_held).map_err(fail)?;
    attacker
        .held(&mut entropy, false, &mut d_held)
        .map_err(fail)?;
    d_held.wraps.push(wrapped(
        &mut entropy,
        b_root,
        &b.key,
        (d.key(), *d.holder().public()),
    )?);
    d_held
        .logs
        .extend(held.logs.iter().filter(|(each, _)| *each == root).cloned());
    d_held
        .wraps
        .push(wrapped(&mut entropy, root, &key, (b_root, b.public))?);
    let mut device_d = Sealing::load(d_seed, "member0", d_held)?;
    let before = rotated.logs.get(&root).map_or_default(|log| log.entries.len());
    device_d.add(
        (TABLE, &row(0)),
        "attacker",
        attacker.root().map_err(fail)?,
        false,
    )?;
    rotated.ordered(&mut device_d, None)?;
    let after = rotated.logs.get(&root).map_or_default(|log| log.entries.len());
    let mut counted = Window {
        ordered: u64::from(after > before),
        ..Window::default()
    };

    if let Some(log) = rotated.logs.get(&b_root) {
        log.served(&mut a);
    }
    if let Some(log) = rotated.logs.get(&root) {
        log.served(&mut a);
        counted.admitted = u64::from(a.log((TABLE, &row(0))).len() == log.entries.len());
    }
    Ok(counted)
}

/// The rotated accounts' gates and counted lines, and whether they hold.
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let (n, m) = (3, 30);
    let expected = |k: usize| u64::try_from(k).unwrap_or(u64::MAX);
    let honest = (lied([50; 32], n, false)?, lied([51; 32], m, false)?);
    let lying = (lied([50; 32], n, true)?, lied([51; 32], m, true)?);
    let (small, large) = (moved([52; 32], n, &dir)?, moved([53; 32], m, &dir)?);
    let refused = window([54; 32])?;
    let holds = |at: &Moved, k: usize| {
        at.waited == expected(k)
            && at.rekeyed == expected(k)
            && at.looked == expected(k)
            && at.remaining == expected(k)
            && at.removed == 0
            && at.unsealed == 0
    };
    let mut pass = true;
    for (item, unit, scale, at, bound, held) in [
        (
            "sealer: a deployment's wrap naming the account's newest generation for one its audience's Key does not",
            "suppressed",
            (expected(n), expected(m)),
            (
                expected(n).saturating_sub(lying.0),
                expected(m).saturating_sub(lying.1),
            ),
            "= 0: every audience re-keyed as with the honest wrap",
            lying == (expected(n), expected(m)) && honest == lying,
        ),
        (
            "sealer: a member's removed device, the other member's next seal to k audiences of 2k",
            "opened",
            (expected(n), expected(m)),
            (small.removed, large.removed),
            "= 0: each audience with the member re-keyed before the seal, k looked at, k re-keyed",
            holds(&small, n) && holds(&large, m),
        ),
        (
            "sealer: a removed device's Add in the window before its account's audiences re-key",
            "admitted",
            (1, 1),
            (refused.admitted, refused.admitted),
            "= 0: refused by a device that holds the removal",
            refused.ordered == 1 && refused.admitted == 0,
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
        "sealer: a wrap whose recipient the deployment lied about, audiences re-keyed k {n}: honest {} lied {}; k {m}: honest {} lied {}",
        honest.0, lying.0, honest.1, lying.1,
    ));
    for (k, at) in [(n, small), (m, large)] {
        lines.push(format!(
            "sealer: a member's device removed, {k} audiences with it of {}: seals that waited {}, re-keys {}, audiences looked at {}, seals refused once re-keyed {}, values its remaining device opened {}, its removed device {}",
            2 * k,
            at.waited,
            at.rekeyed,
            at.looked,
            at.unsealed,
            at.remaining,
            at.removed,
        ));
    }
    lines.push(format!(
        "sealer: a removed device's Add in the window: ordered by the deployment {}, admitted by a device holding the removal {}",
        refused.ordered, refused.admitted,
    ));
    Ok(pass)
}
