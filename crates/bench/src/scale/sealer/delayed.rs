//! The `sealer` row's delayed adds: a membership row deleted before the device that inserted it
//! appended the `Add` it owes, and a delete delivered to a device whose log has not yet read the
//! deleted user's `Add`, each at an audience of `n` and `10n` members and counted by the values
//! the deleted user's own device opens (docs/spec/sync/keys.yaml, Added; arch/review-seal-3.md,
//! H1 and H2).

use std::collections::BTreeMap;
use std::path::Path;

use seal::layout::Op;
use storage::{
    EmbeddedStore, KeyringsHeld, Membership, RemoteMember, RemotePageWrite, StorageError,
};
use value::Digest;

use super::attacks::vault;
use super::{
    Account, Deployment, FIELD, MEMBERS, Rotated, TABLE, blank, copied, decoded, delivered, fail,
    member, opened,
};
use kernel::Sealing;

/// A store the deployment delivered the vault `vault` and `user`'s membership row `row` of it,
/// keeping `held` as a device's store keeps its keyrings.
fn stocked(
    dir: &Path,
    name: &str,
    (vault, row, user): (&str, &str, &str),
    held: &KeyringsHeld,
) -> Result<EmbeddedStore, String> {
    let written = || -> Result<EmbeddedStore, StorageError> {
        let store = blank(dir, name)?;
        let rows = vec![
            delivered(TABLE, vault, &[]),
            delivered(MEMBERS, row, &[("vault", vault), ("user", user)]),
        ];
        store.remote().page().write(RemotePageWrite {
            withheld: Vec::new(),
            subscription: "members".to_owned(),
            members: Membership::Whole(
                rows.iter()
                    .map(|row| RemoteMember {
                        table: row.table.clone(),
                        server_document_id: row.server_document_id.clone(),
                    })
                    .collect(),
            ),
            projections: rows,
            holdings: Vec::new(),
            files: Vec::new(),
            received_time: 1,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
        })?;
        store.keyrings().keep("bench", held)?;
        Ok(store)
    };
    written().map_err(|error| error.to_string())
}

/// The `Remove` entries the deployment's log of `root` holds.
fn removes(rotated: &Rotated, root: &Digest) -> Result<u64, String> {
    let log = rotated.logs.get(root).ok_or("the audience's log")?;
    let mut count = 0;
    for held in &log.entries {
        if matches!(decoded(&held.bytes)?.body.op, Op::Remove { .. }) {
            count += 1;
        }
    }
    Ok(count)
}

/// The values of `sealed` the deleted user's own device opens, holding the audience's log as the
/// deployment ordered it up to its `Remove`, its wrap of the generation newest there, and every
/// sender record filed.
fn exposed(
    entropy: &mut seal::Entropy,
    (accounts, invited): (&[&Account], &Account),
    (root, rotated, senders): (Digest, &Rotated, &KeyringsHeld),
    sealed: &[(String, Vec<u8>)],
) -> Result<u64, String> {
    let own = invited.root().map_err(fail)?;
    let mut held = KeyringsHeld::default();
    for account in accounts {
        let each = account.root().map_err(fail)?;
        account
            .held(entropy, each == own, &mut held)
            .map_err(fail)?;
    }
    let log = rotated.logs.get(&root).ok_or("the audience's log")?;
    let mut entries = Vec::new();
    let mut newest = None;
    for held in &log.entries {
        let entry = decoded(&held.bytes)?;
        match entry.body.op {
            Op::Remove { member } if member.key == own => break,
            Op::Key { id, .. } => newest = Some(id),
            _ => {}
        }
        entries.push(held.clone());
    }
    held.logs.push((root, entries));
    held.wraps.extend(
        rotated
            .wraps
            .iter()
            .filter(|wrap| wrap.root == root && wrap.member == own && Some(wrap.key) == newest)
            .cloned(),
    );
    held.senders.extend(senders.senders.iter().cloned());
    held.senders.extend(rotated.senders.iter().cloned());
    let mut device = Sealing::load(&invited.seed, "invited", held)?;
    Ok(opened(&mut device, sealed))
}

/// What a membership row deleted before its `Add` was appended left: the values the deleted user
/// opens, whether the deleter's `Remove` stayed owed while the log held no `Add` of the user, and
/// the `Remove`s the deleter appended once the log showed one.
#[derive(Clone, Copy, Default)]
struct Delayed {
    exposed: u64,
    kept: u64,
    removed: u64,
}

/// The owner's device inserted `invited`'s membership row, and its push committed, but the `Add`
/// it owes is not yet appended when member0's device deletes the row and goes offline: the delete
/// reaches the owner's device and member1's before their next turn, and each seals a value.
fn delayed(seed: Digest, n: usize, dir: &Path) -> Result<Delayed, String> {
    let vault_row = super::super::store::numbered_id(230, 0);
    let member_row = super::super::store::numbered_id(231, 0);
    let mut v = vault(seed, &vault_row, n)?;
    let invited = Account::new(&mut v.entropy, "invited").map_err(fail)?;
    invited
        .held(&mut v.entropy, false, &mut v.held)
        .map_err(fail)?;
    let invited_root = invited.root().map_err(fail)?;
    let root = v.deployment.root;
    let mut rotated = Rotated {
        logs: BTreeMap::from([(
            root,
            Deployment {
                root,
                entries: v.deployment.entries.clone(),
            },
        )]),
        wraps: Vec::new(),
        senders: Vec::new(),
    };
    let names = (vault_row.as_str(), member_row.as_str(), "invited");
    let audience = (TABLE, vault_row.as_str());

    let store = stocked(dir, "scale-sealer-delayed-owner", names, &copied(&v.held))?;
    let mut owner = Sealing::reopen(&v.owner.seed, "owner", &store, v.owner.seed)?;
    owner.owe(audience, "invited", (MEMBERS, &member_row), false);
    owner.deleted(audience, "invited", &member_row);
    owner.advance(&store)?;
    rotated.ordered(&mut owner, None)?;

    let accounts: Vec<&Account> = std::iter::once(&v.owner)
        .chain(v.others.iter())
        .chain(std::iter::once(&invited))
        .collect();
    let other = v.others.get(1).ok_or("an audience of one member")?;
    let held = member(
        &mut v.entropy,
        other,
        Some(&v.owner),
        &accounts,
        &v.held,
        (root, &v.key),
    )?;
    let mut observer = Sealing::load(&other.seed, "member1", held)?;
    observer.deleted(audience, "invited", &member_row);
    if let Some(log) = rotated.logs.get(&root) {
        log.served(&mut observer);
    }

    let mut sealed = Vec::new();
    for device in [&mut owner, &mut observer] {
        if let Ok(envelope) = device.seal(audience, FIELD, b"after") {
            sealed.push((vault_row.clone(), envelope));
        }
        rotated.ordered(device, None)?;
    }
    let mut counted = Delayed {
        exposed: exposed(
            &mut v.entropy,
            (&accounts, &invited),
            (root, &rotated, &v.held),
            &sealed,
        )?,
        ..Delayed::default()
    };

    let deleter = v.others.first().ok_or("an audience of no members")?;
    let held = member(
        &mut v.entropy,
        deleter,
        Some(&v.owner),
        &accounts,
        &v.held,
        (root, &v.key),
    )?;
    let store = stocked(dir, "scale-sealer-delayed-deleter", names, &held)?;
    let mut removing = Sealing::reopen(&deleter.seed, "member0", &store, deleter.seed)?;
    removing.owe(audience, "invited", (MEMBERS, &member_row), true);
    removing.advance(&store)?;
    rotated.ordered(&mut removing, None)?;
    counted.kept = u64::try_from(removing.owed()).unwrap_or(u64::MAX);
    let mut late = Sealing::load(&v.owner.seed, "owner", copied(&v.held))?;
    late.add(audience, "invited", invited_root, false)?;
    rotated.ordered(&mut late, None)?;
    if let Some(log) = rotated.logs.get(&root) {
        log.served(&mut removing);
    }
    let before = removes(&rotated, &root)?;
    removing.advance(&store)?;
    rotated.ordered(&mut removing, None)?;
    counted.removed = removes(&rotated, &root)? - before;
    Ok(counted)
}

/// What a delete delivered before the log read the deleted user's `Add` left: the values the
/// deleted user opens, and the `Remove`s the device that held the delete appended.
#[derive(Clone, Copy, Default)]
struct Lagging {
    exposed: u64,
    removed: u64,
}

/// arch/review-seal-3.md, H1: the owner's device added `invited`, then deleted its membership row
/// and went offline before its `Remove`; member1's device, its log read before that `Add`, is
/// delivered the delete, then reads the `Add`, seals, takes a turn and seals again.
fn lagging(seed: Digest, n: usize, dir: &Path) -> Result<Lagging, String> {
    let vault_row = super::super::store::numbered_id(232, 0);
    let member_row = super::super::store::numbered_id(233, 0);
    let mut v = vault(seed, &vault_row, n)?;
    let invited = Account::new(&mut v.entropy, "invited").map_err(fail)?;
    invited
        .held(&mut v.entropy, false, &mut v.held)
        .map_err(fail)?;
    let root = v.deployment.root;
    let mut rotated = Rotated {
        logs: BTreeMap::from([(
            root,
            Deployment {
                root,
                entries: v.deployment.entries.clone(),
            },
        )]),
        wraps: Vec::new(),
        senders: Vec::new(),
    };
    let names = (vault_row.as_str(), member_row.as_str(), "invited");
    let audience = (TABLE, vault_row.as_str());
    let mut owner = Sealing::load(&v.owner.seed, "owner", copied(&v.held))?;
    owner.add(audience, "invited", invited.root().map_err(fail)?, false)?;
    rotated.ordered(&mut owner, None)?;

    let accounts: Vec<&Account> = std::iter::once(&v.owner)
        .chain(v.others.iter())
        .chain(std::iter::once(&invited))
        .collect();
    let other = v.others.get(1).ok_or("an audience of one member")?;
    let held = member(
        &mut v.entropy,
        other,
        Some(&v.owner),
        &accounts,
        &v.held,
        (root, &v.key),
    )?;
    let store = stocked(dir, "scale-sealer-lagging", names, &held)?;
    let mut observer = Sealing::reopen(&other.seed, "member1", &store, other.seed)?;
    observer.deleted(audience, "invited", &member_row);
    if let Some(log) = rotated.logs.get(&root) {
        log.served(&mut observer);
    }
    let mut sealed = Vec::new();
    if let Ok(envelope) = observer.seal(audience, FIELD, b"after") {
        sealed.push((vault_row.clone(), envelope));
    }
    rotated.ordered(&mut observer, None)?;
    let before = removes(&rotated, &root)?;
    observer.turn(&store)?;
    rotated.ordered(&mut observer, None)?;
    if let Some(log) = rotated.logs.get(&root) {
        log.served(&mut observer);
    }
    let removed = removes(&rotated, &root)? - before;
    if let Ok(envelope) = observer.seal(audience, FIELD, b"after") {
        sealed.push((vault_row.clone(), envelope));
    }
    rotated.ordered(&mut observer, None)?;
    Ok(Lagging {
        exposed: exposed(
            &mut v.entropy,
            (&accounts, &invited),
            (root, &rotated, &v.held),
            &sealed,
        )?,
        removed,
    })
}

/// What `k` removals member0's device owes of users whose `Add` never came, their membership rows
/// gone from the deployment, left: the owed memberships and pending deletes its first turn and its
/// next looked at, the removals still owed and the deletes kept pending after them, and the
/// `Remove`s it appended once the log ordered an `Add` of one of those users.
#[derive(Clone, Copy, Default)]
struct Dead {
    first: u64,
    next: u64,
    owed: u64,
    pending: u64,
    removed: u64,
}

/// docs/spec/sync/keys.yaml, Added: member0's device deleted `k` membership rows of the vault whose
/// inserting devices never appended their `Add`, and the deployment answered the membership table
/// with none of them; it takes two turns, then the owner's device adds one of those users.
fn dead(seed: Digest, k: usize, dir: &Path) -> Result<Dead, String> {
    let vault_row = super::super::store::numbered_id(234, k);
    let mut v = vault(seed, &vault_row, 10)?;
    let ghost = Account::new(&mut v.entropy, "ghost0").map_err(fail)?;
    ghost
        .held(&mut v.entropy, false, &mut v.held)
        .map_err(fail)?;
    let root = v.deployment.root;
    let mut rotated = Rotated {
        logs: BTreeMap::from([(
            root,
            Deployment {
                root,
                entries: v.deployment.entries.clone(),
            },
        )]),
        wraps: Vec::new(),
        senders: Vec::new(),
    };
    let audience = (TABLE, vault_row.as_str());
    let accounts: Vec<&Account> = std::iter::once(&v.owner)
        .chain(v.others.iter())
        .chain(std::iter::once(&ghost))
        .collect();
    let deleter = v.others.first().ok_or("an audience of no members")?;
    let held = member(
        &mut v.entropy,
        deleter,
        Some(&v.owner),
        &accounts,
        &v.held,
        (root, &v.key),
    )?;
    let store = (|| -> Result<EmbeddedStore, StorageError> {
        let store = blank(dir, &format!("scale-sealer-dead-{k}"))?;
        let rows = vec![delivered(TABLE, &vault_row, &[])];
        store.remote().page().write(RemotePageWrite {
            withheld: Vec::new(),
            subscription: "vaults".to_owned(),
            members: Membership::Whole(
                rows.iter()
                    .map(|row| RemoteMember {
                        table: row.table.clone(),
                        server_document_id: row.server_document_id.clone(),
                    })
                    .collect(),
            ),
            projections: rows,
            holdings: Vec::new(),
            files: Vec::new(),
            received_time: 1,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
        })?;
        store.keyrings().keep("bench", &held)?;
        Ok(store)
    })()
    .map_err(|error| error.to_string())?;
    let mut removing = Sealing::reopen(&deleter.seed, "member0", &store, deleter.seed)?;
    for at in 0..k {
        let row = super::super::store::numbered_id(235, at);
        removing.owe(audience, &format!("ghost{at}"), (MEMBERS, &row), true);
    }
    let walked = |device: &Sealing| device.owing() + device.pruned();
    let mut counted = Dead::default();
    let before = walked(&removing);
    removing.turn(&store)?;
    counted.first = walked(&removing) - before;
    let before = walked(&removing);
    removing.turn(&store)?;
    counted.next = walked(&removing) - before;
    counted.owed = u64::try_from(removing.owed()).unwrap_or(u64::MAX);
    counted.pending = u64::try_from(removing.pending()).unwrap_or(u64::MAX);
    rotated.ordered(&mut removing, None)?;

    let mut late = Sealing::load(&v.owner.seed, "owner", copied(&v.held))?;
    late.add(audience, "ghost0", ghost.root().map_err(fail)?, false)?;
    rotated.ordered(&mut late, None)?;
    if let Some(log) = rotated.logs.get(&root) {
        log.served(&mut removing);
    }
    let before = removes(&rotated, &root)?;
    removing.turn(&store)?;
    rotated.ordered(&mut removing, None)?;
    counted.removed = removes(&rotated, &root)? - before;
    Ok(counted)
}

/// The delayed adds' gates and counted lines, and whether they hold.
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let (small, large) = (delayed([40; 32], 10, &dir)?, delayed([41; 32], 100, &dir)?);
    let (behind, far) = (lagging([42; 32], 10, &dir)?, lagging([43; 32], 100, &dir)?);
    let (few, many) = (dead([44; 32], 10, &dir)?, dead([45; 32], 100, &dir)?);
    let mut pass = true;
    for (item, unit, at, bound, held) in [
        (
            "sealer: a membership row deleted before its inserting device appended the Add",
            "opened",
            (small.exposed, large.exposed),
            "= 0: the deleted user opens nothing sealed after its delete",
            small.exposed == 0 && large.exposed == 0,
        ),
        (
            "sealer: the deleter's Remove while the log holds no Add of the user",
            "appended",
            (small.removed, large.removed),
            "= 1: owed until the log shows the Add, then appended",
            small.kept == 1 && large.kept == 1 && small.removed == 1 && large.removed == 1,
        ),
        (
            "sealer: a delete delivered before the log read the deleted user's Add",
            "opened",
            (behind.exposed, far.exposed),
            "= 0: nothing sealed under a generation the deleted user holds, and the Remove appended",
            behind.exposed == 0 && far.exposed == 0 && behind.removed == 1 && far.removed == 1,
        ),
        (
            "sealer: n removals owed of users whose Add never came, their rows gone from the deployment, the turn after",
            "looked at",
            (few.next, many.next),
            "= 0: each kept a pending delete its log's moves look at, and the Remove appended once an Add is ordered",
            few.next == 0
                && many.next == 0
                && few.owed == 0
                && many.owed == 0
                && few.removed == 1
                && many.removed == 1,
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
        "sealer: delayed adds: a row deleted before its Add, values the deleted user opened n {} 10n {}, the deleter's Remove kept owed n {} 10n {} and appended once the Add showed n {} 10n {}; a delete delivered before the log read the Add, values opened n {} 10n {}, Removes appended n {} 10n {}",
        small.exposed,
        large.exposed,
        small.kept,
        large.kept,
        small.removed,
        large.removed,
        behind.exposed,
        far.exposed,
        behind.removed,
        far.removed,
    ));
    for (k, at) in [(10, few), (100, many)] {
        lines.push(format!(
            "sealer: {k} removals owed of users whose Add never came: owes and deletes looked at, the first turn {}, the next {}; still owed {}, kept pending {}; Removes appended once one user's Add was ordered {}",
            at.first, at.next, at.owed, at.pending, at.removed,
        ));
    }
    Ok(pass)
}
