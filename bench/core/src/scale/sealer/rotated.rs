//! The `sealer` row's rotated accounts: a member account that removed a device, and what the
//! other members' devices seal, admit and re-key after it, at `k` and `10k` audiences
//! (docs/spec/sync/keys.yaml, Generation, Recipient; arch/review-seal-3.md, M1 to M3).

use std::path::Path;

use seal::layout::{Anchor, Entry, Kind, Link, Member, Op, Public, Wrap};
use seal::{Entropy, Key, Recipient};
use storage::{KeyringEntry, KeyringRecipient, KeyringWrap, KeyringsHeld};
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
            .map(|(root, entries)| (*root, Deployment::new(*root, entries.clone())))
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
    (account, public): (Digest, Public),
) -> Result<KeyringWrap, String> {
    let wrap = seal::wrap(entropy, &root, &public, key).map_err(fail)?;
    Ok(KeyringWrap {
        root,
        key: *key.id(),
        member: account,
        recipient: seal::named(&public),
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
                newest = Some(seal::named(&recipient));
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
                (shared_root, shared.published.clone()),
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
        (gone.key(), gone.holder().published().clone()),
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

/// What a removed device's entries left in an audience of `k` members: its `Add` signed before its
/// removal was ordered admitted by a device holding the removal, and that device's log not
/// stalled past it; its `Add` anchored past its `Remove`, one anchored before it once its
/// account's remaining device signed one anchored past it, and its `Key` anchored before it
/// wrapping its account at the generation past it, each admitted by a device verifying the log for
/// the first time; and the entries each verified.
#[derive(Clone, Copy, Default)]
struct Window {
    honest: u64,
    stalled: u64,
    late: u64,
    backdated: u64,
    rekeyed: u64,
    held_verified: u64,
    fresh_verified: u64,
    carried: u64,
}

/// The audience `root` of the deployment `rotated` past `signed`, each entry its device signs on
/// the one before from the head, anchored at its anchor, its recipients filed, verified afresh by
/// the owner's device holding every other log as the deployment does: the entries of `signed` it
/// admitted, and the entries it verified.
fn afresh(
    rotated: &Rotated,
    (held, owner): (&KeyringsHeld, &Account),
    root: Digest,
    signed: Vec<(&seal::Device, Anchor, Op, Vec<KeyringRecipient>)>,
) -> Result<(u64, u64), String> {
    let log = rotated.logs.get(&root).ok_or("the audience's log")?;
    let mut prev = log.head()?;
    let mut appended = Vec::with_capacity(signed.len());
    for (device, anchor, op, recipients) in signed {
        let entry = Entry::signed(device, prev, Some(anchor), op).map_err(fail)?;
        prev = entry.digest().map_err(fail)?;
        appended.push(KeyringEntry {
            bytes: encoded(&entry, Entry::encode),
            recipients,
        });
    }
    let mut fresh = copied(held);
    for (each, entries) in &mut fresh.logs {
        if let Some(log) = rotated.logs.get(each) {
            entries.clone_from(&log.entries);
        }
        if *each == root {
            entries.extend(appended.iter().cloned());
        }
    }
    let keys = Sealing::load(&owner.seed, "owner", fresh)?;
    let admitted = keys
        .log((TABLE, &row(0)))
        .len()
        .saturating_sub(log.entries.len());
    Ok((
        u64::try_from(admitted).unwrap_or(u64::MAX),
        keys.counted()[0],
    ))
}

/// arch/research-1125/sealed-review-4.md, H1: an audience `Key` wrapping each of `members` at the
/// generation given, linked to the one before, and its recipients as the deployment files them.
fn forged<'a>(
    entropy: &mut Entropy,
    members: impl Iterator<Item = (&'a Account, [u8; 32])>,
) -> Result<(Op, Vec<KeyringRecipient>), String> {
    let mut recipients = Vec::new();
    for (account, recipient) in members {
        recipients.push(Recipient {
            member: Member {
                kind: Kind::Account,
                key: account.root().map_err(fail)?,
            },
            recipient,
        });
    }
    recipients.sort_by_key(|each| each.member.key);
    let key = Key::fresh(entropy).map_err(fail)?;
    let op = Op::Key {
        id: *key.id(),
        recipient: key.holder().map_err(fail)?.published().clone(),
        members: seal::committed(&recipients).map_err(fail)?,
        prev: Some(Link {
            nonce: [0; 12],
            sealed: [0; 48],
        }),
    };
    let filed = recipients
        .iter()
        .map(|each| KeyringRecipient {
            kind: 3,
            member: each.member.key,
            recipient: each.recipient,
        })
        .collect();
    Ok((op, filed))
}

/// `entries`' place as an account's devices sign at its tip (docs/spec/sync/keys.yaml, Anchored).
fn anchored(entries: &[KeyringEntry]) -> Result<Anchor, String> {
    let last = entries.last().ok_or("an account log with no entries")?;
    Ok(Anchor {
        length: u32::try_from(entries.len()).map_err(|_| "an account log's length")?,
        tip: decoded(&last.bytes)?.digest().map_err(fail)?,
    })
}

/// arch/review-seal-3.md, M2 (docs/spec/sync/keys.yaml, Anchored): member B's device D appends an
/// `Add` to the audience B shares with the owner and `k - 1` more members, as B's device B1
/// removes it; the owner's device reads B's log past the removal, then the audience's, and seals,
/// re-keying past the removal. D's `Add` anchored past its `Remove`, and one anchored before it
/// signed after B1's `Add` anchored past it, are each read by a device verifying the log afresh.
#[expect(
    clippy::too_many_lines,
    reason = "one removed device's entries before, past and backdated across its removal"
)]
fn window(
    seed: Digest,
    k: usize,
    dir: &Path,
    held_row: bool,
    user: &str,
) -> Result<Window, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let b = Account::with(&mut entropy, "member0", 1).map_err(fail)?;
    let attacker = Account::new(&mut entropy, user).map_err(fail)?;
    let intruder = Account::new(&mut entropy, "intruder").map_err(fail)?;
    let guest = Account::new(&mut entropy, "guest").map_err(fail)?;
    let mut fillers = Vec::with_capacity(k.saturating_sub(1));
    for at in 1..k {
        fillers.push(Account::new(&mut entropy, &format!("member{at}")).map_err(fail)?);
    }
    let [(d_seed, d)] = b.others.as_slice() else {
        return Err("an account of two devices".to_owned());
    };
    let b_root = b.root().map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for account in [&b, &attacker, &intruder, &guest]
        .into_iter()
        .chain(&fillers)
    {
        account.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    let members: Vec<&Account> = std::iter::once(&b).chain(&fillers).collect();
    let (log, key) = audience(&mut entropy, &row(0), &owner, &members, &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let mut rotated = deployed(&held);
    let store = keyed(
        dir,
        &format!("scale-sealer-window-{k}-{held_row}-{user}"),
        &copied(&held),
    )?;
    let mut a = Sealing::reopen(&owner.seed, "owner", &store, owner.seed)?;

    let mut d_held = KeyringsHeld::default();
    for account in [&owner, &b, &attacker].into_iter().chain(&fillers) {
        account
            .held(&mut entropy, false, &mut d_held)
            .map_err(fail)?;
    }
    d_held.wraps.push(wrapped(
        &mut entropy,
        b_root,
        &b.key,
        (d.key(), d.holder().published().clone()),
    )?);
    d_held
        .logs
        .extend(held.logs.iter().filter(|(each, _)| *each == root).cloned());
    d_held.wraps.push(wrapped(
        &mut entropy,
        root,
        &key,
        (b_root, b.published.clone()),
    )?);
    let before = b.anchor().map_err(fail)?;
    if user == "attacker" {
        let mut device_d = Sealing::load(d_seed, "member0", d_held)?;
        device_d.add(
            (TABLE, &row(0)),
            user,
            attacker.root().map_err(fail)?,
            false,
        )?;
        rotated.ordered(&mut device_d, None)?;
    } else {
        let log = rotated.logs.get_mut(&root).ok_or("the audience's log")?;
        let entry = Entry::signed(
            d,
            log.head()?,
            Some(before.clone()),
            Op::Add {
                member: Member {
                    kind: Kind::Account,
                    key: attacker.root().map_err(fail)?,
                },
                recipient: Some(attacker.public),
                via: Vec::new(),
                public: None,
            },
        )
        .map_err(fail)?;
        log.entries.push(KeyringEntry {
            bytes: encoded(&entry, Entry::encode),
            recipients: Vec::new(),
        });
    }

    let mut b_own = KeyringsHeld::default();
    b.held(&mut entropy, true, &mut b_own).map_err(fail)?;
    let mut b1 = Sealing::load(&b.seed, "member0", b_own)?;
    b1.revoke(&d.key())?;
    rotated.ordered(&mut b1, None)?;
    let past = anchored(&rotated.logs.get(&b_root).ok_or("B's log")?.entries)?;

    let mut counted = Window::default();
    let verified = a.counted()[0];
    if let Some(log) = rotated.logs.get(&b_root) {
        log.served(&mut a);
    }
    let length = rotated
        .logs
        .get(&root)
        .map_or_default(|log| log.entries.len());
    if let Some(log) = rotated.logs.get(&root) {
        log.served(&mut a);
    }
    counted.honest = u64::from(a.log((TABLE, &row(0))).len() == length);
    counted.held_verified = a.counted()[0] - verified;
    let adding = |account: &Account| -> Result<Op, String> {
        Ok(Op::Add {
            member: seal::layout::Member {
                kind: seal::layout::Kind::Account,
                key: account.root().map_err(fail)?,
            },
            recipient: Some(account.public),
            via: Vec::new(),
            public: None,
        })
    };
    (counted.late, counted.fresh_verified) = afresh(
        &rotated,
        (&held, &owner),
        root,
        vec![(d, past.clone(), adding(&intruder)?, Vec::new())],
    )?;
    let (admitted, _) = afresh(
        &rotated,
        (&held, &owner),
        root,
        vec![
            (&b.device, past, adding(&guest)?, Vec::new()),
            (d, before.clone(), adding(&intruder)?, Vec::new()),
        ],
    )?;
    counted.backdated = u64::from(admitted != 1);
    let mut b_public = None;
    for entry in &rotated.logs.get(&b_root).ok_or("B's log")?.entries {
        if let Op::Key { recipient, .. } = decoded(&entry.bytes)?.body.op {
            b_public = Some(seal::named(&recipient));
        }
    }
    let rekey = forged(
        &mut entropy,
        [
            (&owner, owner.public),
            (&attacker, attacker.public),
            (&b, b_public.ok_or("B's generation past the removal")?),
        ]
        .into_iter()
        .chain(fillers.iter().map(|each| (each, each.public))),
    )?;
    (counted.rekeyed, _) = afresh(
        &rotated,
        (&held, &owner),
        root,
        vec![(d, before, rekey.0, rekey.1)],
    )?;

    if a.seal((TABLE, &row(0)), FIELD, b"after").is_ok() {
        return Err("a seal before the re-key past a member's removed device".to_owned());
    }
    let attacker_root = attacker.root().map_err(fail)?;
    let wraps = |rotated: &Rotated| {
        rotated
            .wraps
            .iter()
            .filter(|wrap| wrap.root == root && wrap.member == attacker_root)
            .count()
    };
    let before_rekey = wraps(&rotated);
    if held_row {
        a.deliver((TABLE, &row(0)), user, "membership");
    }
    a.turn(&store)?;
    rotated.ordered(&mut a, None)?;
    counted.carried =
        u64::try_from(wraps(&rotated).saturating_sub(before_rekey)).unwrap_or(u64::MAX);
    let length = rotated
        .logs
        .get(&root)
        .map_or_default(|log| log.entries.len());
    counted.stalled = u64::from(length == log.len() + 1 || a.log((TABLE, &row(0))).len() != length);
    Ok(counted)
}

/// docs/spec/sync/keys.yaml, Anchored, Trusted: a removed device's `Add` of a second root of
/// `user`, whose membership row the re-keying device holds: the wraps the re-key past the removal
/// made to that root, for a user whose own root stands a member and for the re-keying device's
/// own user.
pub(super) fn seconded(dir: &Path) -> Result<(u64, u64), String> {
    Ok((
        window([56; 32], 3, dir, true, "member1")?.carried,
        window([57; 32], 3, dir, true, "owner")?.carried,
    ))
}

/// The rotated accounts' gates and counted lines, and whether they hold.
#[expect(clippy::too_many_lines, reason = "one gate after another")]
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let (n, m) = (3, 30);
    let expected = |k: usize| u64::try_from(k).unwrap_or(u64::MAX);
    let honest = (lied([50; 32], n, false)?, lied([51; 32], m, false)?);
    let lying = (lied([50; 32], n, true)?, lied([51; 32], m, true)?);
    let (small, large) = (moved([52; 32], n, &dir)?, moved([53; 32], m, &dir)?);
    let (narrow, wide) = (
        window([54; 32], n, &dir, false, "attacker")?,
        window([55; 32], m, &dir, false, "attacker")?,
    );
    let (kept_narrow, kept_wide) = (
        window([54; 32], n, &dir, true, "attacker")?,
        window([55; 32], m, &dir, true, "attacker")?,
    );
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
            "sealer: a removed device's Add anchored past its Remove, verified afresh, audience of k",
            "admitted",
            (expected(n), expected(m)),
            (narrow.late, wide.late),
            "= 0: refused by every verifier, whatever it held before",
            narrow.late == 0 && wide.late == 0,
        ),
        (
            "sealer: a removed device's Add anchored before its Remove, after its account's Add anchored past it, verified afresh",
            "misjudged",
            (expected(n), expected(m)),
            (narrow.backdated, wide.backdated),
            "= 0: the account's Add admitted, the removed device's refused, behind its account's place in the log",
            narrow.backdated == 0 && wide.backdated == 0,
        ),
        (
            "sealer: a removed device's Key anchored before its Remove, wrapping its account at the generation past it, verified afresh",
            "admitted",
            (expected(n), expected(m)),
            (narrow.rekeyed, wide.rekeyed),
            "= 0: refused, so its account lags and the next seal re-keys past the removal",
            narrow.rekeyed == 0 && wide.rekeyed == 0,
        ),
        (
            "sealer: a removed device's Add signed before its Remove was ordered, read by a device holding the removal",
            "refused",
            (expected(n), expected(m)),
            (1 - narrow.honest.min(1), 1 - wide.honest.min(1)),
            "= 0: admitted, and the device's log not stalled past it",
            narrow.honest == 1 && wide.honest == 1 && narrow.stalled == 0 && wide.stalled == 0,
        ),
        (
            "sealer: a removed device's Add anchored before its Remove, then another member's re-key past the removal",
            "wrapped",
            (expected(n), expected(m)),
            (narrow.carried, wide.carried),
            "= 0: the re-key removes the member it added, signed before or backdated past its removal alike, a membership row held for none",
            narrow.carried == 0 && wide.carried == 0,
        ),
        (
            "sealer: a removed device's honest Add, its membership row held, then another member's re-key past the removal",
            "unwrapped",
            (expected(n), expected(m)),
            (1 - kept_narrow.carried.min(1), 1 - kept_wide.carried.min(1)),
            "= 0: the re-key adds the member again, vouched by its own device, and wraps the new generation to it once",
            kept_narrow.carried == 1 && kept_wide.carried == 1,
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
    for (k, at) in [(n, narrow), (m, wide)] {
        lines.push(format!(
            "sealer: a removed device's entries, audience of {k}: signed before its Remove admitted {}, the holder's log stalled {}, anchored past its Remove admitted afresh {}, backdated past its account's later anchor misjudged afresh {}; entries verified reading past the removal {}, verifying afresh {}; the member it added wrapped by the re-key past the removal {}",
            at.honest, at.stalled, at.late, at.backdated, at.held_verified, at.fresh_verified, at.carried,
        ));
    }
    Ok(pass)
}
