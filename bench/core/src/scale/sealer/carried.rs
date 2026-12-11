//! The `sealer: rooms` rows slice 2 left owed, each a seed held to its rule through
//! `kernel::Sealing`, the core's keys, with the deployment's answers given by hand:
//!
//! - **locked invite**: a locked device's invite starts its user over, rooting a fresh account
//!   rather than refusing (docs/spec/sync/keys.yaml, Unlock);
//! - **join kept**: a join filed before a restart completes after it, and the link pin it took
//!   still trusts its room (Invited, Trusted);
//! - **anchors kept**: the `Anchor{}`s a removal owes outlive a restart (Anchored);
//! - **owed Remove ahead**: a holder's owed `Remove` withholds every record it queued after taking
//!   the delete (Added);
//! - **direct pin heals**: a direct pin of a user replaces the root this account's own add used:
//!   that root's `Remove`, then, after a restart, the pinned root's `Add` (Added, Trusted);
//! - **via pin carried**: a via pin taken from a succeeded log fits its successor (Trusted);
//! - **restore**: a restored store's new device removes its predecessor once, and withholds the
//!   records queued past the open the store kept until it has (Slot);
//! - **confirmed recovery**: the shown code typed back keeps its slot, a mark in the store
//!   (Recovery).

use std::path::Path;

use kernel::Sealing;
use seal::layout::{Entry, Kind, Member, Name, Op};
use seal::{Entropy, Invitation};
use storage::{KeyringEntry, KeyringsHeld};
use value::{Digest, Hex, Object, Value};

use super::invites::{Recorded, URL, decoded, entries_of, kept, member_wrap};
use super::{Account, Deployment, TABLE, audience, encoded, fail};

/// An invite's entry bytes, its escrow and its link's text.
type Minted = (Vec<Vec<u8>>, Option<Object>, String);

/// docs/spec/sync/peers.yaml, Room; sync/keys.yaml, Added: the room an audience of `owner` and
/// `other` seats the owner's device in after the owner's own run deleted `other`'s membership row:
/// whether the room order is fed the audience log at every length from 0 through the log's, and
/// the deletes of its own that the room signs.
fn seated() -> Result<(usize, usize), String> {
    let mut entropy = seal::Entropy::new([69; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let other = Account::new(&mut entropy, "other").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    other.held(&mut entropy, false, &mut held).map_err(fail)?;
    audience(&mut entropy, "seated", &owner, &[&other], &mut held).map_err(fail)?;
    let mut keys = Sealing::load(&owner.seed, "owner", super::copied(&held))?;
    keys.directory("other", &[other.root().map_err(fail)?]);
    keys.owe((TABLE, "seated"), "other", ("members", "m1"), true);
    let rooms = keys.rooms(&owner.device.key());
    let room = rooms.first().ok_or("no room seats the owner's device")?;
    let entries = keys.log((TABLE, "seated")).len();
    Ok((usize::from(room.0 == entries + 1 && entries > 0), room.1))
}

/// docs/spec/sync/peers.yaml, Scope; sync/keys.yaml, Approved: the account scope an account of
/// two devices seats its first device in, with both as members, and the wait of a device its log
/// does not name, which holds the log's root.
fn approved() -> Result<(bool, bool), String> {
    let mut entropy = seal::Entropy::new([70; 32]);
    let owner = Account::with(&mut entropy, "owner", 1).map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let keys = Sealing::load(&owner.seed, "owner", super::copied(&held))?;
    let root = owner.root().map_err(fail)?;
    let seated = keys.approval(&owner.device.key()) == Some(Ok(2));
    let awaited = matches!(keys.approval(&[9; 32]), Some(Err((held, _))) if held == root);
    Ok((seated, awaited))
}

/// An invite of `owner`'s audience row `row`, minted and ordered.
fn minted(owner: &mut Sealing, row: &str) -> Result<Minted, String> {
    owner.invite((TABLE, row), URL)?;
    let appends = owner.appends();
    let minting = appends.first().ok_or("an invite that appended nothing")?;
    let escrow = match minting.args.get("invite") {
        Some(Value::Object(registered)) => match registered.get("escrow") {
            Some(Value::Object(escrow)) => Some(escrow.clone()),
            _ => None,
        },
        _ => None,
    };
    let bytes = entries_of(minting);
    owner.extend((TABLE, row), kept(bytes.clone()));
    owner.invite((TABLE, row), URL)?;
    let mut host = Recorded::default();
    owner.present(&mut host);
    let text = host
        .0
        .first()
        .and_then(|link| link.split_once('#'))
        .map(|(_, text)| text.to_owned())
        .ok_or("an invite with no link")?;
    Ok((bytes, escrow, text))
}

/// The escrow read's answer of the audience `root` whose `Invite` is `invite`.
fn escrowed(root: &Digest, invite: &Digest, row: &str, escrow: Option<Object>) -> Value {
    let mut answer = Object::with_capacity(6);
    answer.insert("root", Value::String(Hex::encode(root)));
    answer.insert("invite", Value::String(Hex::encode(invite)));
    answer.insert("table", Value::String(TABLE.to_owned()));
    answer.insert("row", Value::String(row.to_owned()));
    if let Some(escrow) = escrow {
        answer.insert("admitted", Value::Boolean(true));
        answer.insert("escrow", Value::Object(escrow));
    }
    Value::Object(answer)
}

/// The ops `appends` carry, decoded.
fn ops(appends: &[remote::KeyringAppend]) -> Vec<Op> {
    appends
        .iter()
        .flat_map(entries_of)
        .filter_map(|bytes| decoded(&bytes))
        .map(|entry| entry.body.op)
        .collect()
}

/// Whether the join kept across a restart completed with its own `Invited`, and its link pin
/// still trusts the room.
fn rejoined(seed: Digest, dir: &Path) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let joiner = Account::new(&mut entropy, "joiner").map_err(fail)?;
    let mut held_owner = KeyringsHeld::default();
    owner
        .held(&mut entropy, true, &mut held_owner)
        .map_err(fail)?;
    joiner
        .held(&mut entropy, false, &mut held_owner)
        .map_err(fail)?;
    let (log, _) =
        audience(&mut entropy, "rejoined", &owner, &[], &mut held_owner).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let mut held_joiner = KeyringsHeld::default();
    joiner
        .held(&mut entropy, true, &mut held_joiner)
        .map_err(fail)?;
    owner
        .held(&mut entropy, false, &mut held_joiner)
        .map_err(fail)?;
    if let Some((_, entries)) = held_owner.logs.iter().find(|(each, _)| *each == root) {
        held_joiner.logs.push((root, entries.clone()));
    }
    let mut owning = Sealing::load(&owner.seed, "owner", held_owner)?;
    let (bytes, escrow, text) = minted(&mut owning, "rejoined")?;
    let invite = bytes
        .first()
        .and_then(|bytes| decoded(bytes))
        .ok_or("an invite with no entry")?
        .digest()
        .map_err(fail)?;
    let (_, invitation) = Invitation::decode(&text).ok_or("a link with no invite")?;
    let token = invitation.token().map_err(fail)?;

    let store = super::keyed(dir, "scale-sealer-rejoined", &held_joiner)?;
    let mut joining = Sealing::reopen(&joiner.seed, "joiner", &store, joiner.seed)?;
    joining.extend((TABLE, "rejoined"), kept(bytes));
    joining.unlock(&text)?;
    joining.answer(vec![remote::KeyringAnswer::Read {
        key: format!("escrow:{token}"),
        result: Ok(escrowed(&root, &invite, "rejoined", None)),
    }]);
    joining.unlock(&text)?;
    let appends = joining.appends();
    let join = appends
        .iter()
        .find(|append| append.path == "_embedded/keyrings:join")
        .ok_or("a join that filed nothing")?;
    joining.answer(vec![remote::KeyringAnswer::Appended {
        id: join.id,
        result: Ok(Value::Object(Object::new())),
    }]);
    joining.unlock(&text)?;

    let mut joining = super::restart(joining, &joiner.seed, "joiner", &store, [9; 32])?;
    joining.answer(vec![remote::KeyringAnswer::Read {
        key: format!("escrow:{token}"),
        result: Ok(escrowed(&root, &invite, "rejoined", escrow)),
    }]);
    joining.settle_owed();
    let completing = joining.appends();
    let completed = ops(&completing)
        .iter()
        .any(|op| matches!(op, Op::Invited { .. }));
    let invited = completing.iter().flat_map(entries_of).collect::<Vec<_>>();
    joining.extend((TABLE, "rejoined"), kept(invited));
    let joining = super::restart(joining, &joiner.seed, "joiner", &store, [10; 32])?;
    Ok((
        u64::from(completed),
        u64::from(joining.trusts((TABLE, "rejoined"))),
    ))
}

/// Whether the `Anchor{}` a device's removal owes a keyless audience outlives a restart.
fn reanchored(seed: Digest, dir: &Path) -> Result<u64, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::with(&mut entropy, "owner", 1).map_err(fail)?;
    let bob = Account::new(&mut entropy, "bob").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    bob.held(&mut entropy, false, &mut held).map_err(fail)?;
    let anchor = owner.anchor().map_err(fail)?;
    let rooted = Entry::signed(
        &owner.device,
        [0; 32],
        Some(anchor.clone()),
        Op::Root {
            name: Name::Audience {
                table: TABLE.to_owned(),
                row: "keyless".to_owned(),
            },
            member: Member {
                kind: Kind::Account,
                key: owner.root().map_err(fail)?,
            },
            public: None,
        },
    )
    .map_err(fail)?;
    let root = rooted.digest().map_err(fail)?;
    let added = Entry::signed(
        &owner.device,
        root,
        Some(anchor),
        Op::Add {
            member: Member {
                kind: Kind::Account,
                key: bob.root().map_err(fail)?,
            },
            recipient: Some(bob.public),
            via: Vec::new(),
            public: None,
        },
    )
    .map_err(fail)?;
    held.logs.push((
        root,
        [rooted, added]
            .iter()
            .map(|entry| KeyringEntry {
                bytes: encoded(entry, Entry::encode),
                recipients: Vec::new(),
            })
            .collect(),
    ));
    let (_, other) = owner.others.first().ok_or("an account with one device")?;
    let store = super::keyed(dir, "scale-sealer-reanchored", &held)?;
    let mut device = Sealing::reopen(&owner.seed, "owner", &store, owner.seed)?;
    device.revoke(&other.key())?;
    let owed = device.anchors();
    let device = super::restart(device, &owner.seed, "owner", &store, [11; 32])?;
    Ok(u64::from(owed == 1 && device.anchors() == 1))
}

/// Whether a holder's owed `Remove` withholds records queued past its delete, and a device
/// owing none withholds nothing.
fn ahead(seed: Digest) -> Result<u64, String> {
    let mut entropy = Entropy::new(seed);
    let remover = Account::new(&mut entropy, "remover").map_err(fail)?;
    let holder = Account::new(&mut entropy, "holder").map_err(fail)?;
    let gone = Account::new(&mut entropy, "member0").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    holder.held(&mut entropy, true, &mut held).map_err(fail)?;
    remover.held(&mut entropy, false, &mut held).map_err(fail)?;
    gone.held(&mut entropy, false, &mut held).map_err(fail)?;
    let mut scratch = KeyringsHeld::default();
    let (log, key) = audience(
        &mut entropy,
        "ahead",
        &remover,
        &[&holder, &gone],
        &mut scratch,
    )
    .map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    if let Some((_, entries)) = scratch.logs.iter().find(|(each, _)| *each == root) {
        held.logs.push((root, entries.clone()));
    }
    held.wraps
        .push(member_wrap(&mut entropy, root, &holder, &key).map_err(fail)?);
    let mut control = Sealing::load(
        &holder.seed,
        "holder",
        KeyringsHeld {
            logs: held.logs.clone(),
            wraps: held.wraps.clone(),
            ..KeyringsHeld::default()
        },
    )?;
    let mut device = Sealing::load(&holder.seed, "holder", held)?;
    let gone_root = gone.root().map_err(fail)?;
    for each in [&mut device, &mut control] {
        each.directory("member0", &[gone_root]);
    }
    device.deleted_at((TABLE, "ahead"), "member0", "membership0", 5);
    device.settle_owed();
    control.settle_owed();
    let appended = ops(&device.appends())
        .iter()
        .any(|op| matches!(op, Op::Remove { member } if member.key == gone_root));
    Ok(u64::from(
        appended && device.withheld() == Some(5) && control.withheld().is_none(),
    ))
}

/// Whether a direct pin of a user who started over replaces the root this account's own add
/// used: the old root's `Remove` in one append, the pinned root's `Add` in the next.
fn healed(seed: Digest, dir: &Path) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let mut owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let first = Account::new(&mut entropy, "friend").map_err(fail)?;
    let over = Account::new(&mut entropy, "friend").map_err(fail)?;
    let (first_root, over_root) = (first.root().map_err(fail)?, over.root().map_err(fail)?);
    owner.pin(&[over_root]).map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    first.held(&mut entropy, false, &mut held).map_err(fail)?;
    over.held(&mut entropy, false, &mut held).map_err(fail)?;
    let (log, _) = audience(&mut entropy, "healed", &owner, &[&first], &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let entries = held
        .logs
        .iter()
        .find(|(each, _)| *each == root)
        .map(|(_, entries)| entries.clone())
        .ok_or("the audience's log")?;
    let mut deployment = Deployment::new(root, entries);
    let store = super::keyed(dir, "scale-sealer-healed", &held)?;
    let mut device = Sealing::reopen(&owner.seed, "owner", &store, owner.seed)?;
    device.heal();
    let removal = device.appends();
    let removed = ops(&removal)
        .iter()
        .any(|op| matches!(op, Op::Remove { member } if member.key == first_root));
    order(&mut deployment, &mut device, removal);
    let mut device = super::restart(device, &owner.seed, "owner", &store, [12; 32])?;
    device.heal();
    let adding = device.appends();
    let added = ops(&adding)
        .iter()
        .any(|op| matches!(op, Op::Add { member, .. } if member.key == over_root));
    Ok((
        u64::from(removed && device.account_of("friend") == Some(over_root)),
        u64::from(added),
    ))
}

/// Each of `appends` ordered by `deployment`, and its log served back.
fn order(deployment: &mut Deployment, device: &mut Sealing, appends: Vec<remote::KeyringAppend>) {
    let answers = appends
        .into_iter()
        .map(|append| remote::KeyringAnswer::Appended {
            id: append.id,
            result: deployment
                .append(&append.args)
                .map_err(remote::KeyringRefusal::plain),
        })
        .collect();
    device.answer(answers);
    deployment.served(device);
}

/// Whether a locked device's invite waits instead of refusing, and its next turn roots a fresh
/// account for its user beside the one its directory answers.
fn restarted(seed: Digest, dir: &Path) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let earlier = Account::new(&mut entropy, "joiner").map_err(fail)?;
    let earlier_root = earlier.root().map_err(fail)?;
    let mut held_owner = KeyringsHeld::default();
    owner
        .held(&mut entropy, true, &mut held_owner)
        .map_err(fail)?;
    let (log, _) =
        audience(&mut entropy, "restarted", &owner, &[], &mut held_owner).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let mut held = KeyringsHeld::default();
    earlier.held(&mut entropy, false, &mut held).map_err(fail)?;
    owner.held(&mut entropy, false, &mut held).map_err(fail)?;
    if let Some((_, entries)) = held_owner.logs.iter().find(|(each, _)| *each == root) {
        held.logs.push((root, entries.clone()));
    }
    let mut owning = Sealing::load(&owner.seed, "owner", held_owner)?;
    let (_, _, text) = minted(&mut owning, "restarted")?;
    let seed = entropy.draw();
    let store = super::keyed(dir, "scale-sealer-restarted-invite", &held)?;
    let mut device = Sealing::reopen(&seed, "joiner", &store, seed)?;
    device.found(&[earlier_root]);
    let waited = matches!(device.unlock(&text), Ok(false));
    device.turn(&store)?;
    let rooted = device.appends().iter().any(|append| {
        entries_of(append).first().and_then(|bytes| decoded(bytes)).is_some_and(|entry| {
            matches!(&entry.body.op, Op::Root { name: Name::Account { user }, .. } if user == "joiner")
                && entry.digest().is_ok_and(|digest| digest != earlier_root)
        })
    });
    Ok((u64::from(waited), u64::from(rooted)))
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let (waited, rooted) = restarted([61; 32], &dir)?;
    let (completed, linked) = rejoined([62; 32], &dir)?;
    let anchored = reanchored([63; 32], &dir)?;
    let ahead = ahead([64; 32])?;
    let (removed, added) = healed([65; 32], &dir)?;
    let carried = super::succession::carried([66; 32])?;
    let restored = super::unlocked::restored(&mut Entropy::new([67; 32]), &dir)?;
    let confirmed = super::unlocked::confirmed(&mut Entropy::new([68; 32]), &dir)?;
    let (sealed, answered, reopened) = super::resent::ordered()?;
    let (holding, resent, released) = super::resent::unloaded(&dir)?;
    let rooms = seated()?;
    let account = approved()?;
    let seeds = [
        ("locked invite starts the user over", waited * rooted),
        ("join kept across a restart", completed * linked),
        ("owed anchors kept across a restart", anchored),
        ("holder's owed Remove ahead of later records", ahead),
        (
            "direct pin heals an add under another root",
            removed * added,
        ),
        ("via pin carried to the successor", carried),
        (
            "restore removes its predecessor once",
            restored.found * restored.withheld * u64::from(restored.removes == 1) * restored.lifted,
        ),
        ("confirmed recovery code keeps its slot", confirmed),
        (
            "second restore before the Remove lands removes every predecessor",
            u64::from(restored.twice == 2),
        ),
        (
            "sender record appended ahead of every push sealing under it",
            u64::from(sealed == Some(4) && answered.is_none() && reopened == Some(0)),
        ),
        (
            "reopen with keys unloaded released by its stored sender append's answer",
            u64::from(holding && resent == 1 && released),
        ),
        (
            "room order fed the audience log's growth",
            u64::from(rooms.0 == 1),
        ),
        (
            "own membership delete signed into its room",
            u64::from(rooms.1 == 1),
        ),
        (
            "account scope seats the log's devices, awaits an unnamed one",
            u64::from(account.0 && account.1),
        ),
    ];
    let mut pass = true;
    for (name, held) in seeds {
        pass &= held == 1;
        lines.push(super::super::gate(
            format!("sealer: rooms: {name}"),
            "held",
            "cases",
            (1, 1),
            (held, held),
            "= 1",
            held == 1,
        ));
    }
    lines.push(format!(
        "sealer: rooms carried: locked invite waited {waited} rooted {rooted}; join completed {completed} linked {linked}; anchors kept {anchored}; owed Remove ahead {ahead}; heal removed {removed} added {added}; via carried {carried}; restore found {} withheld {} removes {} lifted {} twice {}; sender withheld past {sealed:?} filed, {answered:?} answered, {reopened:?} reopened; unloaded held {holding} resent {resent} released {released}; room log lengths {} own deletes {}",
        restored.found, restored.withheld, restored.removes, restored.lifted, restored.twice, rooms.0, rooms.1,
    ));
    Ok(pass)
}
