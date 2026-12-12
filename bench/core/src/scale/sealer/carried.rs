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
use seal::layout::{Anchor, Entry, Kind, Member, Name, Op, Public, Sender, Wrap};
use seal::{Entropy, Invitation, Log, SealError};
use storage::{KeyringEntry, KeyringStop, KeyringsHeld};
use value::{Digest, Hex, Object, Value};

use super::invites::{Recorded, URL, decoded, entries_of, kept, member_wrap};
use super::{Account, Deployment, TABLE, audience, encoded, fail};

/// docs/spec/sync/keys.yaml, Approved, Trusted: a device whose store holds an account the
/// deployment rooted for its user, naming it and wrapped to it: by that account's own device's
/// plain `Add`, which no verifier admits; by that account's link member's `Add`, which the device
/// never signed past; and beside the account it roots itself, which it keeps. Whether each left
/// it locked, locked, and unlocked under its own root.
fn adopted() -> Result<(bool, bool, bool), String> {
    let mut entropy = seal::Entropy::new([71; 32]);
    let own = Account::new(&mut entropy, "owner").map_err(fail)?;
    let victim = &own.device;
    let named = |signer: &seal::Device, log: &[Entry]| {
        Entry::signed(
            signer,
            log.last()
                .ok_or(seal::SealError::Malformed("an account with no root"))?
                .digest()?,
            None,
            Op::Add {
                member: Member {
                    kind: Kind::Device,
                    key: victim.key(),
                },
                recipient: None,
                via: Vec::new(),
                public: Some(victim.holder().published().clone()),
            },
        )
    };
    let mut wrapped = |forged: &Account, held: &mut KeyringsHeld| -> Result<(), String> {
        let root = forged.root().map_err(fail)?;
        forged.held(&mut entropy, false, held).map_err(fail)?;
        let wrap = seal::wrap(
            &mut entropy,
            &root,
            victim.holder().published(),
            &forged.key,
        )
        .map_err(fail)?;
        held.wraps.push(storage::KeyringWrap {
            root,
            key: *forged.key.id(),
            member: victim.key(),
            recipient: *victim.holder().public(),
            bytes: encoded(&wrap, seal::layout::Wrap::encode),
        });
        Ok(())
    };
    let unlocked = |held: &KeyringsHeld| -> Result<Option<String>, String> {
        let keys = Sealing::load(&own.seed, "owner", super::copied(held))?;
        Ok(keys.state().filter(|state| state.0).map(|state| state.3))
    };

    let mut forging = seal::Entropy::new([72; 32]);
    let mut plain = Account::new(&mut forging, "owner").map_err(fail)?;
    plain
        .log
        .push(named(&plain.device, &plain.log).map_err(fail)?);
    let mut held = KeyringsHeld::default();
    wrapped(&plain, &mut held)?;
    let by_device = unlocked(&held)?.is_none();

    let mut linked = Account::new(&mut forging, "owner").map_err(fail)?;
    let root = linked.root().map_err(fail)?;
    let Some(Op::Linked {
        key, nonce, sealed, ..
    }) = linked.log.last().map(|entry| &entry.body.op)
    else {
        return Err("an account with no link".to_owned());
    };
    let link = seal::Code::open(&root, &linked.key, key, nonce, sealed)
        .and_then(|code| code.member(&root, Kind::Link))
        .map_err(fail)?;
    linked.log.push(named(&link, &linked.log).map_err(fail)?);
    let mut held = KeyringsHeld::default();
    wrapped(&linked, &mut held)?;
    let by_link = unlocked(&held)?.is_none();

    own.held(&mut entropy, true, &mut held).map_err(fail)?;
    let fingerprint = seal::Fingerprint::new(&own.root().map_err(fail)?).text();
    let kept = unlocked(&held)? == Some(fingerprint);
    Ok((by_device, by_link, kept))
}

/// docs/spec/sync/keys.yaml, Held: what a device keeps of a wrap that opens under no key it
/// holds, of a sender record that verifies under no generation, and of the record that does once
/// its value opens: the wraps and records each left unkept.
fn unkept() -> Result<(usize, usize, usize), String> {
    let mut vault = super::attacks::vault([73; 32], "kept", 1)?;
    let root = vault.deployment.root;
    let other = vault.others.first().ok_or("an audience of no members")?;
    let accounts = [&vault.owner, other];
    let held = super::member(
        &mut vault.entropy,
        other,
        Some(&vault.owner),
        &accounts,
        &vault.held,
        (root, &vault.key),
    )?;
    let mut author = Sealing::load(&other.seed, "member0", held)?;
    let envelope = author.seal((TABLE, "kept"), super::FIELD, b"kept")?;
    let record = super::records(&mut author);
    let honest = record.first().ok_or("a seal that filed no sender record")?;
    let bytes = honest.get("bytes").ok_or("a sender record with no bytes")?;
    let handle = super::sender_id(honest)
        .get(..2 * seal::HANDLE)
        .ok_or("a sender record with no id")?;

    let mut reader = Sealing::load(&vault.owner.seed, "owner", super::copied(&vault.held))?;
    reader.kept();
    let stranger = Account::new(&mut vault.entropy, "stranger").map_err(fail)?;
    let wrap =
        seal::wrap(&mut vault.entropy, &root, &stranger.published, &vault.key).map_err(fail)?;
    let mut row = Object::with_capacity(4);
    row.insert("key", Value::String(Hex::encode(vault.key.id())));
    row.insert(
        "member",
        Value::String(Hex::encode(&vault.owner.root().map_err(fail)?)),
    );
    row.insert("recipient", Value::Bytes(vault.owner.public.to_vec()));
    row.insert(
        "bytes",
        Value::Bytes(encoded(&wrap, seal::layout::Wrap::encode)),
    );
    reader.answer(vec![super::answered(
        format!("wrap:{}", Hex::encode(&root)),
        Value::Object(row),
    )]);
    let wraps = reader.kept().wraps.len();

    let mut reader = Sealing::load(&vault.owner.seed, "owner", super::copied(&vault.held))?;
    reader.kept();
    let asked = reader.open_online((TABLE, "kept"), super::FIELD, &envelope);
    let read = reader
        .reads()
        .into_keys()
        .find(|key| key.starts_with("senders:"))
        .ok_or_else(|| format!("no sender read after {asked:?}"))?;
    reader.answer(vec![super::answered(
        read.clone(),
        Value::Array(super::collider(handle, bytes, "f")),
    )]);
    let refused = reader
        .open_online((TABLE, "kept"), super::FIELD, &envelope)
        .is_err();
    let forged = reader.kept().senders.len();
    reader.answer(vec![super::answered(read, Value::Array(record.clone()))]);
    let opened = reader
        .open_online((TABLE, "kept"), super::FIELD, &envelope)
        .is_ok_and(|plain| plain == b"kept");
    let verified = reader.kept().senders.len();
    Ok((
        wraps,
        if refused { forged } else { usize::MAX },
        if opened { verified } else { usize::MAX },
    ))
}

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

/// docs/spec/sync/keys.yaml, Approved, Trusted, Anchored, Held: the seeds of what a device
/// takes from a deployment's answers alone, each 1 when held.
/// docs/spec/fields/sealed.yaml, Suited: an envelope and an entry that name suite 3 and hold
/// nothing of suite 2's shape past the number, and an entry this version signed renumbered to the
/// retired suite 1. Whether each is refused as unsuited, where a reader that takes the shape
/// before the number calls the first two malformed.
fn suited() -> Result<(bool, bool, bool), String> {
    let mut later = value::Writer::new();
    later.u32(3);
    let later = later.finish();
    let envelope = matches!(
        seal::sealed_under(&later),
        Err(seal::SealError::Unsuited(3))
    );
    let entry = matches!(
        seal::read(&later, Entry::decode),
        Err(seal::SealError::Unsuited(3))
    );
    let device = seal::Device::new(&[71; 32]).map_err(fail)?;
    let mut signed =
        Entry::signed(&device, [0; 32], None, Op::Pin { root: [1; 32] }).map_err(fail)?;
    let checked = signed.check().is_ok();
    signed.body.suite = 1;
    let renumbered = matches!(signed.check(), Err(seal::SealError::Unsuited(1)));
    Ok((envelope, entry, checked && renumbered))
}

/// docs/spec/fields/sealed.yaml, Suited; docs/spec/sync/keys.yaml, Split: a member whose
/// audience's keyring is answered an entry of suite 3 past its tip. Whether the value it sealed
/// before still opens, and whether its next seal is refused unsuited, where a device that drops
/// the entry seals on under the generation it holds.
fn stopped() -> Result<(bool, bool), String> {
    let mut vault = super::attacks::vault([74; 32], "stopped", 1)?;
    let root = vault.deployment.root;
    let other = vault.others.first().ok_or("an audience of no members")?;
    let accounts = [&vault.owner, other];
    let held = super::member(
        &mut vault.entropy,
        other,
        Some(&vault.owner),
        &accounts,
        &vault.held,
        (root, &vault.key),
    )?;
    let mut author = Sealing::load(&other.seed, "member0", held)?;
    let envelope = author.seal((TABLE, "stopped"), super::FIELD, b"before")?;
    let mut later = value::Writer::new();
    later.u32(3);
    author.extend(
        (TABLE, "stopped"),
        vec![KeyringEntry {
            bytes: later.finish(),
            recipients: Vec::new(),
        }],
    );
    let opened = author
        .open((TABLE, "stopped"), super::FIELD, &envelope)
        .is_ok_and(|plain| plain == b"before");
    let refused = author
        .seal((TABLE, "stopped"), super::FIELD, b"after")
        .is_err_and(|refusal| refusal == "unsuited");
    Ok((opened, refused))
}

/// docs/spec/sync/keys.yaml, Invited: an invite's link read against an audience log whose
/// `Invite` names its key, once with the escrow public the link's seed derives and once with
/// another public its inviter's device signed in that place. Whether the first files a join, and
/// whether the second is refused and files none.
fn misdirected() -> Result<(bool, bool), String> {
    let mut entropy = Entropy::new([75; 32]);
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
        audience(&mut entropy, "misdirected", &owner, &[], &mut held_owner).map_err(fail)?;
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
    let (bytes, _, text) = minted(&mut owning, "misdirected")?;
    let genuine = bytes
        .first()
        .and_then(|bytes| decoded(bytes))
        .ok_or("an invite with no entry")?;
    let Op::Invite { key, .. } = &genuine.body.op else {
        return Err("a mint that signed no Invite".to_owned());
    };
    let elsewhere = seal::Device::new(&[76; 32]).map_err(fail)?;
    let swapped = Entry::signed(
        &owner.device,
        genuine.body.prev,
        genuine.body.anchor.clone(),
        Op::Invite {
            key: *key,
            recipient: elsewhere.holder().published().clone(),
        },
    )
    .map_err(fail)?;
    let (_, invitation) = Invitation::decode(&text).ok_or("a link with no invite")?;
    let token = invitation.token().map_err(fail)?;
    let mut outcomes = Vec::with_capacity(2);
    for entry in [genuine, swapped] {
        let invite = entry.digest().map_err(fail)?;
        let mut joining = Sealing::load(&joiner.seed, "joiner", super::copied(&held_joiner))?;
        joining.extend(
            (TABLE, "misdirected"),
            kept(vec![encoded(&entry, Entry::encode)]),
        );
        joining.unlock(&text)?;
        joining.answer(vec![remote::KeyringAnswer::Read {
            key: format!("escrow:{token}"),
            result: Ok(escrowed(&root, &invite, "misdirected", None)),
        }]);
        let refused = joining.unlock(&text).is_err();
        let filed = joining
            .appends()
            .iter()
            .any(|append| append.path == "_embedded/keyrings:join");
        outcomes.push((refused, filed));
    }
    match outcomes.as_slice() {
        [admitted, misled] => Ok((!admitted.0 && admitted.1, misled.0 && !misled.1)),
        _ => Err("an invite read other than twice".to_owned()),
    }
}

/// A public of suite 3, which no version declares.
fn later() -> Public {
    Public {
        suite: 3,
        key: vec![0; 8],
    }
}

/// docs/spec/fields/sealed.yaml, Suited; docs/spec/sync/keys.yaml, Split: a member's audience log
/// answered an `Invite` its owner's device signed in suite 2's shape, naming an escrow public of
/// suite 3. Whether the value the member sealed before still opens, and whether its next seal is
/// refused unsuited, where a verifier that takes the entry for a split answers that it holds no
/// keyring the deployment's log agrees with. Whether a value the member sealed to its own audience
/// moves to this one before the entry and is refused unsuited after it, where a move that takes
/// the stopped keyring for one it holds no generation of refuses an invalid argument.
fn outdated() -> Result<(bool, bool, bool), String> {
    let mut vault = super::attacks::vault([77; 32], "outdated", 1)?;
    let root = vault.deployment.root;
    let mut owning = Sealing::load(&vault.owner.seed, "owner", super::copied(&vault.held))?;
    owning.invite((TABLE, "outdated"), URL)?;
    let genuine = owning
        .appends()
        .first()
        .map(entries_of)
        .and_then(|entries| entries.first().and_then(|bytes| decoded(bytes)))
        .ok_or("an invite that appended no entry")?;
    let Op::Invite { key, .. } = &genuine.body.op else {
        return Err("a mint that signed no Invite".to_owned());
    };
    let named = Entry::signed(
        &vault.owner.device,
        genuine.body.prev,
        genuine.body.anchor.clone(),
        Op::Invite {
            key: *key,
            recipient: later(),
        },
    )
    .map_err(fail)?;
    let other = vault.others.first().ok_or("an audience of no members")?;
    let accounts = [&vault.owner, other];
    let held = super::member(
        &mut vault.entropy,
        other,
        Some(&vault.owner),
        &accounts,
        &vault.held,
        (root, &vault.key),
    )?;
    let mut author = Sealing::load(&other.seed, "member0", held)?;
    let envelope = author.seal((TABLE, "outdated"), super::FIELD, b"before")?;
    let own = author.seal((TABLE, "member0-own"), super::FIELD, b"moved")?;
    let between = [(TABLE, "member0-own"), (TABLE, "outdated")];
    let moved = author
        .reseal(between, super::FIELD, &own)
        .and_then(|sealed| author.open((TABLE, "outdated"), super::FIELD, &sealed))
        .is_ok_and(|plain| plain == b"moved");
    author.extend(
        (TABLE, "outdated"),
        kept(vec![encoded(&named, Entry::encode)]),
    );
    let unmoved = author
        .reseal(between, super::FIELD, &own)
        .is_err_and(|refusal| refusal == "unsuited");
    let opened = author
        .open((TABLE, "outdated"), super::FIELD, &envelope)
        .is_ok_and(|plain| plain == b"before");
    let refused = author
        .seal((TABLE, "outdated"), super::FIELD, b"after")
        .is_err_and(|refusal| refusal == "unsuited");
    Ok((opened, refused, moved && unmoved))
}

/// The digest of the last entry a store holds of a keyring, and the length it holds.
pub(super) fn tip(held: &KeyringsHeld, root: &Digest) -> Result<(Digest, usize), String> {
    held.logs
        .iter()
        .find(|(each, _)| each == root)
        .and_then(|(_, entries)| {
            let last = entries.last().and_then(|entry| decoded(&entry.bytes))?;
            Some((last.digest().ok()?, entries.len()))
        })
        .ok_or_else(|| "a store that holds no log of a keyring it names".to_owned())
}

/// docs/spec/fields/sealed.yaml, Suited: the first member's account log one entry past what
/// `held` has of it, an `Approved` that member's device signed naming `device` with a public of
/// suite 3. The entry, the length before it, and the deployment's answers to an owner's reads of
/// its own log and of that one.
fn outpaced(
    vault: &super::attacks::Vault,
    held: &KeyringsHeld,
    device: [u8; 32],
) -> Result<(Entry, usize, [remote::KeyringAnswer; 2]), String> {
    let other = vault.others.first().ok_or("an audience of no members")?;
    let account = other.root().map_err(fail)?;
    let (signed, length) = tip(held, &account)?;
    let own = vault.owner.root().map_err(fail)?;
    let (_, whole) = tip(held, &own)?;
    let approved = Entry::signed(
        &other.device,
        signed,
        None,
        Op::Approved {
            member: device,
            proof: [0; 32],
            public: later(),
        },
    )
    .map_err(fail)?;
    let answered = |root: &Digest, length: usize, entries: Vec<Value>| {
        let mut answer = Object::with_capacity(2);
        answer.insert("length", super::number(length));
        answer.insert("entries", Value::Array(entries));
        remote::KeyringAnswer::Read {
            key: format!("entries:{}", Hex::encode(root)),
            result: Ok(Value::Object(answer)),
        }
    };
    let stopped = super::entry_answer(
        length,
        &KeyringEntry {
            bytes: encoded(&approved, Entry::encode),
            recipients: Vec::new(),
        },
    );
    let answers = [
        answered(&own, whole, Vec::new()),
        answered(&account, length + 1, vec![stopped]),
    ];
    Ok((approved, length, answers))
}

/// docs/spec/fields/sealed.yaml, Suited; docs/spec/sync/keys.yaml, Split, Anchored: an owner whose
/// store holds a member's account log past an `Approved` that member's device signed, naming a
/// device public of suite 3, and that device's audience entry anchored at it, the entry read
/// before the account's log with `early` and after it without. Whether the owner's next seal is
/// refused unsuited, where a device that waits for the account log to reach the anchor never
/// answers, and one that takes the log for read holds the entry against its signer. With
/// `reopened`, the owner's store is kept there and opened again, no answer since, before that
/// seal (docs/spec/sync/keys.yaml, Held).
fn superseded(early: bool, reopened: Option<&Path>) -> Result<bool, String> {
    let vault = super::attacks::vault([78; 32], "superseded", 1)?;
    let other = vault.others.first().ok_or("an audience of no members")?;
    let held = super::copied(&vault.held);
    let (prev, _) = tip(&held, &vault.deployment.root)?;
    let fresh = seal::Device::new(&[79; 32]).map_err(fail)?;
    let (approved, length, answers) = outpaced(&vault, &held, fresh.key())?;
    let anchored = Entry::signed(
        &other.device,
        prev,
        Some(Anchor {
            length: u32::try_from(length + 1).map_err(|_| "an account log past its bound")?,
            tip: approved.digest().map_err(fail)?,
        }),
        Op::Invite {
            key: fresh.key(),
            recipient: fresh.holder().published().clone(),
        },
    )
    .map_err(fail)?;
    let store = reopened
        .map(|dir| super::keyed(dir, "scale-sealer-superseded", &held))
        .transpose()?;
    let mut owning = Sealing::load(&vault.owner.seed, "owner", held)?;
    owning
        .seal((TABLE, "superseded"), super::FIELD, b"before")
        .map_err(|refusal| format!("an owner that seals nothing to its own audience: {refusal}"))?;
    let entry = kept(vec![encoded(&anchored, Entry::encode)]);
    if early {
        owning.extend((TABLE, "superseded"), entry);
        owning.answer(answers.into());
    } else {
        owning.answer(answers.into());
        owning.extend((TABLE, "superseded"), entry);
    }
    if let Some(store) = &store {
        owning = super::restart(owning, &vault.owner.seed, "owner", store, [86; 32])?;
    }
    Ok(owning
        .seal((TABLE, "superseded"), super::FIELD, b"after")
        .is_err_and(|refusal| refusal == "unsuited"))
}

/// docs/spec/sync/keys.yaml, Generation: an owner removing one of two members: the second with no
/// account log stopped, the second with the first's read past an entry naming a public of suite 3,
/// and the first, whose log stopped so. Whether each removal is admitted and re-keys, is refused
/// unsuited, and is admitted and re-keys; and whether the second removal, owed all the same as one
/// committed before the log stopped is, wraps no generation, where a re-key that reads the stopped
/// log's key wraps the next generation to a key the unread entry may have replaced.
fn unwrapped() -> Result<[bool; 4], String> {
    let mut outcomes = Vec::with_capacity(3);
    for (stopped, user) in [(false, "member1"), (true, "member1"), (true, "member0")] {
        let vault = super::attacks::vault([80; 32], "unwrapped", 2)?;
        let held = super::copied(&vault.held);
        let fresh = seal::Device::new(&[81; 32]).map_err(fail)?;
        let (_, _, [own, account]) = outpaced(&vault, &held, fresh.key())?;
        let mut owning = Sealing::load(&vault.owner.seed, "owner", held)?;
        owning
            .seal((TABLE, "unwrapped"), super::FIELD, b"before")
            .map_err(|refusal| format!("an owner that seals nothing to its audience: {refusal}"))?;
        owning.answer(if stopped {
            vec![own, account]
        } else {
            vec![own]
        });
        let refusal = owning.removable((TABLE, "unwrapped"), user).err();
        let rekeyed = owning.remove((TABLE, "unwrapped"), user)?;
        outcomes.push((refusal, rekeyed));
    }
    match outcomes.as_slice() {
        [beside, refused, stopped] => Ok([
            *beside == (None, true),
            refused.0.as_deref() == Some("unsuited"),
            !refused.1,
            *stopped == (None, true),
        ]),
        _ => Err("a removal run other than three times".to_owned()),
    }
}

/// docs/spec/sync/keys.yaml, Split, Held, Generation: an owner of two members whose store is
/// kept and opened again, no answer since: as it stood, and after the first member's account log
/// was read past an entry naming a public of suite 3. Whether the second member's removal is
/// admitted and re-keys after the first reopen, and is refused unsuited and re-keys nothing after
/// the second, where a stop held only beside the answer that delivered it ends with the process;
/// and whether the store holds no stop after the first and, after the second, that log's alone,
/// at the tip it verified and naming suite 3.
fn reremoved(dir: &Path) -> Result<[bool; 3], String> {
    let mut outcomes = Vec::with_capacity(2);
    for (stopped, name) in [
        (false, "scale-sealer-unstopped"),
        (true, "scale-sealer-restopped"),
    ] {
        let vault = super::attacks::vault([82; 32], "reremoved", 2)?;
        let held = super::copied(&vault.held);
        let fresh = seal::Device::new(&[83; 32]).map_err(fail)?;
        let other = vault.others.first().ok_or("an audience of no members")?;
        let root = other.root().map_err(fail)?;
        let (verified, _) = tip(&held, &root)?;
        let (_, _, [own, account]) = outpaced(&vault, &held, fresh.key())?;
        let store = super::keyed(dir, name, &held)?;
        let mut owning = Sealing::load(&vault.owner.seed, "owner", held)?;
        owning
            .seal((TABLE, "reremoved"), super::FIELD, b"before")
            .map_err(|refusal| format!("an owner that seals nothing to its audience: {refusal}"))?;
        owning.answer(if stopped {
            vec![own, account]
        } else {
            vec![own]
        });
        let mut owning = super::restart(owning, &vault.owner.seed, "owner", &store, [84; 32])?;
        let refusal = owning.removable((TABLE, "reremoved"), "member1").err();
        let rekeyed = owning.remove((TABLE, "reremoved"), "member1")?;
        let stops = store
            .keyrings()
            .held("bench")
            .map_err(|error| error.to_string())?
            .stops;
        let kept = if stopped {
            stops
                == [KeyringStop {
                    root,
                    tip: Some(verified),
                    suite: 3,
                }]
        } else {
            stops.is_empty()
        };
        outcomes.push((refusal, rekeyed, kept));
    }
    match outcomes.as_slice() {
        [beside, refused] => Ok([
            (&beside.0, beside.1) == (&None, true),
            refused.0.as_deref() == Some("unsuited") && !refused.1,
            beside.2 && refused.2,
        ]),
        _ => Err("a removal run other than twice".to_owned()),
    }
}

/// docs/spec/sync/keys.yaml, Split; docs/spec/fields/sealed.yaml, Suited: an owner of two members
/// whose store holds a stop of the first member's account log that names suite 2, as a version
/// that did not declare it kept it. Whether the open drops the stop: the second member's removal
/// admitted and re-keyed, and the store holding no stop after the next keep, where a stop that
/// outlives the version it was read by refuses beside that account for good.
fn declared(dir: &Path) -> Result<bool, String> {
    let vault = super::attacks::vault([89; 32], "declared", 2)?;
    let other = vault.others.first().ok_or("an audience of no members")?;
    let root = other.root().map_err(fail)?;
    let mut held = super::copied(&vault.held);
    let (verified, _) = tip(&held, &root)?;
    held.stops.push(KeyringStop {
        root,
        tip: Some(verified),
        suite: seal::Suite::NEWEST.number(),
    });
    let store = super::keyed(dir, "scale-sealer-declared", &held)?;
    let mut owning = Sealing::reopen(&vault.owner.seed, "owner", &store, [90; 32])?;
    owning
        .seal((TABLE, "declared"), super::FIELD, b"before")
        .map_err(|refusal| format!("an owner that seals nothing to its audience: {refusal}"))?;
    let refusal = owning.removable((TABLE, "declared"), "member1").err();
    let rekeyed = owning.remove((TABLE, "declared"), "member1")?;
    owning.keep(&store)?;
    let dropped = store
        .keyrings()
        .held("bench")
        .map_err(|error| error.to_string())?
        .stops
        .is_empty();
    Ok(refusal.is_none() && rekeyed && dropped)
}

/// The deployment's answer to a read of the keyring `root` from its length `length`: one entry
/// past it, of suite 3.
pub(super) fn outrun(root: &Digest, length: usize) -> remote::KeyringAnswer {
    let mut later = value::Writer::new();
    later.u32(3);
    let mut answer = Object::with_capacity(2);
    answer.insert("length", super::number(length + 1));
    answer.insert(
        "entries",
        Value::Array(vec![super::entry_answer(
            length,
            &KeyringEntry {
                bytes: later.finish(),
                recipients: Vec::new(),
            },
        )]),
    );
    remote::KeyringAnswer::Read {
        key: format!("entries:{}", Hex::encode(root)),
        result: Ok(Value::Object(answer)),
    }
}

/// docs/spec/sync/keys.yaml, Split: an account's log extended by an entry it refuses, the public
/// the entry names being of suite 3: an `Approved` of a fresh device its device signed, and a
/// `Reset` its recovery key signed. Whether the log holds no device the refused `Approved` named,
/// and still holds its own device past the refused `Reset`, where a verifier that seats the member
/// or resets the log before it reads the public leaves the refused entry's change in the log.
fn unmoved() -> Result<[bool; 2], String> {
    let mut entropy = Entropy::new([91; 32]);
    let account = Account::new(&mut entropy, "owner").map_err(fail)?;
    let fresh = seal::Device::new(&[92; 32]).map_err(fail)?;
    let recovery = seal::Device::new(&[93; 32]).map_err(fail)?;
    let tip = |entries: &[Entry]| {
        entries
            .last()
            .ok_or("an account with no root")?
            .digest()
            .map_err(fail)
    };
    let mut entries = account.log.clone();
    let mut log = Log::verify(&entries, &super::attacks::Alone).map_err(fail)?;
    entries.push(
        Entry::signed(
            &account.device,
            tip(&entries)?,
            None,
            Op::Approved {
                member: fresh.key(),
                proof: [0; 32],
                public: later(),
            },
        )
        .map_err(fail)?,
    );
    let approved = matches!(
        log.extend(&entries, &super::attacks::Alone),
        Err(SealError::Unsuited(3))
    ) && !log.device(&fresh.key());

    let mut entries = account.log.clone();
    let mut log = Log::verify(&entries, &super::attacks::Alone).map_err(fail)?;
    entries.push(
        Entry::signed(
            &account.device,
            tip(&entries)?,
            None,
            Op::Add {
                member: Member {
                    kind: Kind::Recovery,
                    key: recovery.key(),
                },
                recipient: None,
                via: Vec::new(),
                public: Some(recovery.holder().published().clone()),
            },
        )
        .map_err(fail)?,
    );
    log.extend(&entries, &super::attacks::Alone).map_err(fail)?;
    entries.push(
        Entry::signed(
            &recovery,
            tip(&entries)?,
            None,
            Op::Reset {
                keep: fresh.key(),
                public: later(),
            },
        )
        .map_err(fail)?,
    );
    let reset = matches!(
        log.extend(&entries, &super::attacks::Alone),
        Err(SealError::Unsuited(3))
    ) && log.device(&account.device.key())
        && !log.device(&fresh.key());
    Ok([approved, reset])
}

/// docs/spec/sync/keys.yaml, Split, Generation: an owner of two members whose audience's keyring
/// is answered an entry of suite 3 past its tip. Whether that answer moves the keys, so a read or
/// a write that waits on the keyring is told; whether a member's removal is refused unsuited as
/// its write is made; and whether a removal owed all the same signs nothing onto the stopped log,
/// where a ring that counts itself settled re-keys at the tip it stopped at.
fn halted() -> Result<[bool; 3], String> {
    let vault = super::attacks::vault([94; 32], "halted", 2)?;
    let root = vault.deployment.root;
    let held = super::copied(&vault.held);
    let (_, length) = tip(&held, &root)?;
    let mut owning = Sealing::load(&vault.owner.seed, "owner", held)?;
    owning
        .seal((TABLE, "halted"), super::FIELD, b"before")
        .map_err(|refusal| format!("an owner that seals nothing to its audience: {refusal}"))?;
    let moved = owning.answer(vec![outrun(&root, length)]);
    let refusal = owning.removable((TABLE, "halted"), "member1").err();
    let rekeyed = owning.remove((TABLE, "halted"), "member1")?;
    let signed = !owning.appends().is_empty();
    Ok([
        moved,
        refusal.as_deref() == Some("unsuited"),
        !rekeyed && !signed,
    ])
}

/// docs/spec/sync/keys.yaml, Added, Generation: an owner that pins a friend's account and owes
/// the friend's add to its audience: with the friend's account log as the store keeps it, and
/// read past an entry naming a public of suite 3. Whether the first signs the friend's `Add` and
/// the second signs none, where an add that reads the stopped log's key wraps the audience's
/// generation to one the unread entry may have replaced.
fn unadded(dir: &Path) -> Result<[bool; 2], String> {
    let mut outcomes = Vec::with_capacity(2);
    for (stopped, name) in [
        (false, "scale-sealer-added"),
        (true, "scale-sealer-unadded"),
    ] {
        let mut entropy = Entropy::new([95; 32]);
        let mut owner = Account::new(&mut entropy, "owner").map_err(fail)?;
        let friend = Account::new(&mut entropy, "friend").map_err(fail)?;
        let root = friend.root().map_err(fail)?;
        owner.pin(&[root]).map_err(fail)?;
        let mut held = KeyringsHeld::default();
        owner.held(&mut entropy, true, &mut held).map_err(fail)?;
        friend.held(&mut entropy, false, &mut held).map_err(fail)?;
        let vault = super::super::store::numbered_id(240, 0);
        let row = super::super::store::numbered_id(241, 0);
        audience(&mut entropy, &vault, &owner, &[], &mut held).map_err(fail)?;
        let (signed, length) = tip(&held, &root)?;
        let store = super::delayed::stocked(dir, name, (&vault, &row, "friend"), &held)?;
        let mut device = Sealing::reopen(&owner.seed, "owner", &store, owner.seed)?;
        device.directory("friend", &[root]);
        if stopped {
            let fresh = seal::Device::new(&[96; 32]).map_err(fail)?;
            let approved = Entry::signed(
                &friend.device,
                signed,
                None,
                Op::Approved {
                    member: fresh.key(),
                    proof: [0; 32],
                    public: later(),
                },
            )
            .map_err(fail)?;
            let mut answer = Object::with_capacity(2);
            answer.insert("length", super::number(length + 1));
            answer.insert(
                "entries",
                Value::Array(vec![super::entry_answer(
                    length,
                    &KeyringEntry {
                        bytes: encoded(&approved, Entry::encode),
                        recipients: Vec::new(),
                    },
                )]),
            );
            device.answer(vec![remote::KeyringAnswer::Read {
                key: format!("entries:{}", Hex::encode(&root)),
                result: Ok(Value::Object(answer)),
            }]);
        }
        device.owe((TABLE, &vault), "friend", (super::MEMBERS, &row), false);
        device.advance(&store)?;
        outcomes.push(
            ops(&device.appends())
                .iter()
                .any(|op| matches!(op, Op::Add { member, .. } if member.key == root)),
        );
    }
    match outcomes.as_slice() {
        [added, unadded] => Ok([*added, !*unadded]),
        _ => Err("an add run other than twice".to_owned()),
    }
}

/// docs/spec/fields/sealed.yaml, Suited; docs/spec/sync/keys.yaml, Split, Held: a member whose
/// store is kept and opened again, no answer since: as it stood, and after its audience's keyring
/// was answered an entry of suite 3 past its tip. Whether its next seal is admitted after the
/// first reopen and refused unsuited after the second, where a device that kept the entries
/// before the stop and not the stop seals on under the generation it holds.
fn resealed(dir: &Path) -> Result<[bool; 2], String> {
    let mut outcomes = Vec::with_capacity(2);
    for (stopped, name) in [
        (false, "scale-sealer-unstopped-seal"),
        (true, "scale-sealer-restopped-seal"),
    ] {
        let mut vault = super::attacks::vault([87; 32], "resealed", 1)?;
        let root = vault.deployment.root;
        let other = vault.others.first().ok_or("an audience of no members")?;
        let accounts = [&vault.owner, other];
        let held = super::member(
            &mut vault.entropy,
            other,
            Some(&vault.owner),
            &accounts,
            &vault.held,
            (root, &vault.key),
        )?;
        let (_, length) = tip(&held, &root)?;
        let store = super::keyed(dir, name, &held)?;
        let mut author = Sealing::load(&other.seed, "member0", held)?;
        author.seal((TABLE, "resealed"), super::FIELD, b"before")?;
        if stopped {
            author.answer(vec![outrun(&root, length)]);
        }
        let mut author = super::restart(author, &other.seed, "member0", &store, [88; 32])?;
        outcomes.push(author.seal((TABLE, "resealed"), super::FIELD, b"after"));
    }
    match outcomes.as_slice() {
        [admitted, refused] => Ok([
            admitted.is_ok(),
            refused.as_ref().is_err_and(|refusal| refusal == "unsuited"),
        ]),
        _ => Err("a seal run other than twice".to_owned()),
    }
}

/// The tip a store keeps of a keyring, an entry `signer` signed in its place, and the length kept.
pub(super) fn forked(
    held: &KeyringsHeld,
    root: &Digest,
    signer: &seal::Device,
) -> Result<(KeyringEntry, KeyringEntry, usize), String> {
    let kept = held
        .logs
        .iter()
        .find(|(each, _)| each == root)
        .and_then(|(_, entries)| Some((entries.last()?.clone(), entries.len())));
    let (kept, length) = kept.ok_or("a store that holds no log of a keyring it names")?;
    let last = decoded(&kept.bytes).ok_or("a kept entry that does not decode")?;
    let fresh = seal::Device::new(&[83; 32]).map_err(fail)?;
    let apart = Entry::signed(
        signer,
        last.body.prev,
        last.body.anchor,
        Op::Invite {
            key: fresh.key(),
            recipient: fresh.holder().published().clone(),
        },
    )
    .map_err(fail)?;
    let apart = KeyringEntry {
        bytes: encoded(&apart, Entry::encode),
        recipients: Vec::new(),
    };
    Ok((kept, apart, length))
}

/// The deployment's answer to a read of a keyring from its tip, holding `tip` there.
pub(super) fn tipped(root: &Digest, length: usize, tip: &KeyringEntry) -> remote::KeyringAnswer {
    answered(root, length, &[(length - 1, tip)])
}

/// The deployment's answer to a read of a keyring of `length` entries, holding `entries` at their
/// places in the order given.
pub(super) fn answered(
    root: &Digest,
    length: usize,
    entries: &[(usize, &KeyringEntry)],
) -> remote::KeyringAnswer {
    let mut answer = Object::with_capacity(2);
    answer.insert("length", super::number(length));
    answer.insert(
        "entries",
        Value::Array(
            entries
                .iter()
                .map(|(at, entry)| super::entry_answer(*at, entry))
                .collect(),
        ),
    );
    remote::KeyringAnswer::Read {
        key: format!("entries:{}", Hex::encode(root)),
        result: Ok(Value::Object(answer)),
    }
}

/// docs/spec/sync/keys.yaml, Added, Split: an owner removing the second of two members, the
/// first's account log answered once: an entry the kept log does not hold below its tip, then
/// that entry beside the kept tip at the kept length, the tip last and the tip first. Whether the
/// removal re-keys nothing after the first, and re-keys after each of the other two.
fn whole() -> Result<[bool; 3], String> {
    let mut outcomes = [false; 3];
    for (case, outcome) in outcomes.iter_mut().enumerate() {
        let vault = super::attacks::vault([84; 32], "whole", 2)?;
        let other = vault.others.first().ok_or("an audience of no members")?;
        let account = other.root().map_err(fail)?;
        let held = super::copied(&vault.held);
        let (kept, apart, length) = forked(&held, &account, &other.device)?;
        let below = length.checked_sub(2).ok_or("an account log of one entry")?;
        let mut owning = Sealing::load(&vault.owner.seed, "owner", held)?;
        owning
            .seal((TABLE, "whole"), super::FIELD, b"before")
            .map_err(|refusal| format!("an owner that seals nothing to its audience: {refusal}"))?;
        let entries: &[(usize, &KeyringEntry)] = match case {
            0 => &[(below, &apart)],
            1 => &[(below, &apart), (length - 1, &kept)],
            _ => &[(length - 1, &kept), (below, &apart)],
        };
        owning.answer(vec![answered(&account, length, entries)]);
        let rekeyed = owning.remove((TABLE, "whole"), "member1")?;
        *outcome = if case == 0 { !rekeyed } else { rekeyed };
    }
    Ok(outcomes)
}

/// docs/spec/sync/keys.yaml, Added, Split, Succeeded: an owner removing the second of two members,
/// the first's account log answered apart from its kept tip, then answered holding that tip again;
/// and an owner whose audience's log is answered so. Whether the removal re-keys nothing while
/// the account's log is split, and re-keys, wrapping the first member, once the answer agrees with
/// no reopen between, where a split no answer clears leaves the removal owed for good; and whether
/// the audience, which ends in a successor, stays split past the answer that agrees.
fn agreed() -> Result<(bool, bool, bool), String> {
    let vault = super::attacks::vault([82; 32], "agreed", 2)?;
    let other = vault.others.first().ok_or("an audience of no members")?;
    let account = other.root().map_err(fail)?;
    let held = super::copied(&vault.held);
    let (kept, apart, length) = forked(&held, &account, &other.device)?;
    let mut owning = Sealing::load(&vault.owner.seed, "owner", held)?;
    owning
        .seal((TABLE, "agreed"), super::FIELD, b"before")
        .map_err(|refusal| format!("an owner that seals nothing to its audience: {refusal}"))?;
    owning.answer(vec![tipped(&account, length, &apart)]);
    let split = !owning.remove((TABLE, "agreed"), "member1")?;
    owning.answer(vec![tipped(&account, length, &kept)]);
    let rekeyed = owning.remove((TABLE, "agreed"), "member1")?;
    let member = Value::String(Hex::encode(&account));
    let wrapped = owning.appends().iter().any(|append| {
        matches!(
            append.args.get("wraps"),
            Some(Value::Array(wraps)) if wraps.iter().any(|wrap| wrap.get("member") == Some(&member))
        )
    });

    let held = super::copied(&vault.held);
    let root = vault.deployment.root;
    let (kept, apart, length) = forked(&held, &root, &other.device)?;
    let mut owning = Sealing::load(&vault.owner.seed, "owner", held)?;
    let sealed = owning
        .seal((TABLE, "agreed"), super::FIELD, b"before")
        .is_ok();
    owning.answer(vec![tipped(&root, length, &apart)]);
    let raised = owning
        .seal((TABLE, "agreed"), super::FIELD, b"apart")
        .is_err();
    owning.answer(vec![tipped(&root, length, &kept)]);
    let stands = owning
        .seal((TABLE, "agreed"), super::FIELD, b"agreed")
        .is_err();
    Ok((split, rekeyed && wrapped, sealed && raised && stands))
}

/// docs/spec/fields/sealed.yaml, Frozen: the sender record a device of seed `[3; 32]` signs
/// under the stream of seed `[4; 32]`, for the root `[5; 32]` and the writer `[6; 16]`, as this
/// suite first wrote it.
pub(super) const SENDER: &str = "\
    02e00875ba6fa2c5c7aa368e624492ab0e0c544a8ef40fdda7e6a7370e9405fb\
    9f8049c36ef479e6563ea23db58b75eced09fb2845b104f3e7a9ed768c7730d9\
    e5ecc174baa7b30f51723f20ed7f1565e2e18e54ec433bf4dda45a7fe1125cae\
    c154a5a54f39f0e87754a5ea91d68fa0558ad470b9055005ad533e6c4a5b3daf\
    998863c6dd967bf7975ffb760021b7e70d82355ec3cb07278f60f5ecf81cf154\
    735d1d2ed5a5f8963b6b00c7cf24dbf8ef5f21c793ac35edb60a7a90db69b190\
    ec1db32d21e3de441d3ff13cfde9e53c29e2311b76e0e597372ad75e923c7c59\
    092f86e531764d6605b4cee772540421c2ed29f6f3d1ce2acca1063a9c97fd80\
    eb5def7dd2d0cf56a2aa772bbca4cce66a9079da413d2c2c1c15be040adc14d2\
    2a6d07661024f31fa8f8a064dc3530256267727ceadd16701a04422056bc3002\
    5e1d025ca21903519c14ad9972c3c0ae68474df18017bb2a86597d750c1e7fe8\
    db0ea532ac4a3736a35bf6918d27dfd57180a725f711854d3542e95cda114990\
    776fdfb3886ad612f8a49bcaf9c9e7291dc39699ea9fcaa3a94bc1b319279b5c\
    dba38394abf14dfe388ffdbd7a611a147d4f82b56b9123646fdca8a8445974fc\
    5c3a9ba560ff1976ed0af9dcbf1e9361d55a20f4e440d919902e7407d2a8d085\
    59821e38c26877c7f831df958c29b9bb31a428de23398f1ff21fad78b4cc2676\
    10cc929fc642eaa32761c5693d5cd1d7ea3f67121942cb38d0312731bd1af166\
    429392e895a0ebe5318ab7625db7ec6e361dc8ab42c1dacc92e154580064e062\
    839c784af4a7dffb4e7b49683121e3fc17147788c0c2440e9cafbb72ce145011\
    e6141d3688deef1a69ee72774fd9d60af5eb2d6f7a21d561a2cce56bff82a4e2\
    cb0aa4db8d5296a9ff258332b866b34697e8cd2942954b00accb79bdd156889f\
    1112d99bec7500cd53111f89d22c23743ffc92761314f4af5ba04f34bf53471d\
    9584398b7fe514b454c451c0119c3d8c665723245decc2865c68511ed3cafc9e\
    52d7e9485a738aadd0b059c24ca503dcf945dada1d93812af2197f873dca1504\
    4e5c9bb6391623f26f3183b66d59cd2bfbf0091e7420937187e387e5647c13b8\
    f34d06e3b3b8b8d185b01c9ca9f39eb8b9dcdaa75d7e80862209d81c17763cbf\
    043156d4aec24637fa6d6775efb1e8a4598954b0a98c2118fe0980b9d647394f\
    3ab425bf7bf760064c7339f054970d4909fcbbeda44d7c3a0094127f420ef59a\
    b7c2b4d45df1ff661004ae19b91251907846c20def32325532a5ac6e41905ef6\
    bd6af2d381a395e0ccb84def986571e140502f57bebb5fc6b4b371b17b192e26\
    ba72aac886e86a5e1a9a7fcc7274080080b94f252f4922969c91943028df1e67\
    65f5a5c6f80cc1f99ec6633b8895581e515c1210146fb19408cc44b5b1cdaa49\
    3e6f366688324334939074e69ebc54be2fcb7d2474908d741980702c626d0f66\
    2969694720fcfc27d79819b6811fdaad027bdfa8b7c0f2a205f7fe57212406f8\
    208e8e6c3d5bc27fa6dc4178ca22b20aa744e3f132a0a8d5629a5e82937438d5\
    c84276308030f10506b4835c0b82683d47b6642656c0213f09344bb9f757a82d\
    4f9df7bcad6cac672f19ff485948d5047cc434b7ed4928c628d1c2c6eae90338\
    905995612959273a5c63f93636c14614ac8737d1060606060606060606060606\
    06060606f7aeb769adb90c28a2193b2de49ca28d09e9ad60cbe743479345e1e5\
    fdecb519766e16896c9cc9af6c9af7956bbbb2cb02e6e5b3eeb634839799688f\
    38391402";

/// docs/spec/sync/seal.yaml, Published, Wrapped; docs/spec/fields/sealed.yaml, Frozen: the names
/// of two devices' recipients, each X-Wing's `DeriveKeyPair` of its seed's expansion as OpenSSL
/// derives it, the derivation that reproduces draft-ietf-hpke-pq's published vectors; and the
/// frozen sender record. Whether each name is the one derived apart, whether the record is
/// written again byte for byte, and whether its frozen bytes decode and its wrap opens to the
/// sender key.
fn vectors() -> Result<[bool; 4], String> {
    let named = |seed: u8, name: &str| -> Result<bool, String> {
        let device = seal::Device::new(&[seed; 32]).map_err(fail)?;
        let public = device.holder().published();
        Ok(public.suite == 2
            && public.key.len() == seal::PUBLIC
            && Hex::encode(device.holder().public()) == name)
    };
    let device = seal::Device::new(&[3; 32]).map_err(fail)?;
    let mut entropy = Entropy::new([4; 32]);
    let generation = seal::Key::fresh(&mut entropy).map_err(fail)?;
    let holder = generation.holder().map_err(fail)?;
    let sender = seal::Key::fresh(&mut entropy).map_err(fail)?;
    let (root, writer) = ([5; 32], [6; 16]);
    let record = Sender::signed(
        &device,
        &mut entropy,
        &root,
        (generation.id(), holder.published()),
        &writer,
        &sender,
    )
    .map_err(fail)?;
    let bytes = encoded(&record, Sender::encode);
    let written = Hex::encode(&bytes) == SENDER;
    let opened = super::unhex::<1284>(SENDER)
        .and_then(|frozen| Sender::decode(&mut value::Reader::new(&frozen)).ok())
        .and_then(|frozen| seal::unwrap(&holder, &root, sender.id(), &frozen.wrap).ok())
        .is_some_and(|key| key.id() == sender.id());
    Ok([
        named(
            1,
            "cab2c5850718c678845662e2dc0ddb8765441fa26950cc6b0fb1746a031f9771",
        )?,
        named(
            2,
            "98e1d0b3df14797e065df64e9d4aa64c42558edc4fc72d7ab678fb94b1fa7676",
        )?,
        written,
        opened,
    ])
}

/// docs/spec/fields/sealed.yaml, Frozen, Envelope: the envelope the first key of the stream of
/// seed `[13; 32]` seals in a value's place, at generation 7 under the bound of the root
/// `[14; 32]`, the table `notes` and the field `body`, as this suite first wrote it.
pub(super) const VALUE: &str = "\
    020754f0684daf68e242a3c00fcb22850c5067f42bf282e57586a9bc64d4e3c8\
    82933d98b5596741a13819c46c983fe5621ec924717597e78b22f08cfadbf752\
    bf36772e47ea8db05bfa13d67563";

/// docs/spec/fields/sealed.yaml, Frozen, Envelope: the envelope that key seals under that bound
/// in a row's place: the row `row-of-the-vector`, the writer `[16; 16]` and the counter 300.
pub(super) const ROW: &str = "\
    0207d86ebb5791b8b161b311a0b3cbbe2bc86bf16ff96049c19b6e4ba568ca18\
    5855e69ad73e";

/// docs/spec/fields/sealed.yaml, Frozen; docs/spec/sync/seal.yaml, Entries: the `Add` of the
/// account `[20; 32]`, its recipient `[21; 32]`, via `[22; 32]`, that the device of seed
/// `[17; 32]` signs past the entry `[18; 32]`, anchored at length 5 and the tip `[19; 32]`.
pub(super) const ENTRY: &str = "\
    0212121212121212121212121212121212121212121212121212121212121212\
    12d04ab232742bb4ab3a1368bd4615e4e6d0224ab71a016baf8520a332c97787\
    3701051313131313131313131313131313131313131313131313131313131313\
    1313130103141414141414141414141414141414141414141414141414141414\
    1414141414011515151515151515151515151515151515151515151515151515\
    1515151515150116161616161616161616161616161616161616161616161616\
    1616161616161600009fc17003adbb20845aa23fc8abc7460be390cabfc477ec\
    53aca731ea64f7beaf7464c5f674896086799cb493027ce1037a13b090ee10ac\
    2863640a39f7c9c700";

/// docs/spec/sync/seal.yaml, Entries: that entry's digest, which the entry after it names.
const ENTRY_DIGEST: &str = "309b612a334132c24b9ac19da2b47cd8d12b84000207c5f4dc0fd97e2fb9666a";

/// docs/spec/fields/sealed.yaml, Frozen, Envelope, Padded; docs/spec/sync/seal.yaml, Enveloped,
/// Entries: an envelope of each place and a keyring entry, each written apart from this crate's
/// sealing over OpenSSL (AES-256-GCM-SIV held to RFC 8452's vectors, Ed25519). For each, whether
/// it is written again byte for byte, and whether its frozen bytes read: an envelope opening to
/// its plaintext and its padding of zeros, under the generation and sender it names; the entry
/// decoding to the one signed, its signature checked, under its digest.
fn layouts() -> Result<[bool; 6], String> {
    let mut entropy = Entropy::new([13; 32]);
    let key = seal::Key::fresh(&mut entropy).map_err(fail)?;
    let bound = seal::Bound::new(&[14; 32], "notes", "body").map_err(fail)?;
    let row = seal::Place::Row {
        row: "row-of-the-vector",
        writer: &[16; 16],
        counter: 300,
        frontier: b"the frontier it was written at",
    };
    let mut written = |place: &seal::Place<'_>, plain: &[u8], frozen: &str| {
        let mut out = Vec::new();
        bound
            .seal(&mut entropy, place, 7, &key, plain, &mut out)
            .map_err(fail)?;
        Ok::<bool, String>(Hex::encode(&out) == frozen)
    };
    let (value, op) = (
        b"the plaintext of one frozen envelope.".as_slice(),
        b"one row's sealed op".as_slice(),
    );
    let wrote = [
        written(&seal::Place::Value, value, VALUE)?,
        written(&row, op, ROW)?,
    ];
    let opened = |place: &seal::Place<'_>, frozen: &[u8], plain: &[u8], padding: usize| {
        bound
            .open(place, &key, frozen, &mut Vec::new())
            .is_ok_and(|opened| {
                opened
                    .strip_prefix(plain)
                    .is_some_and(|pad| pad.len() == padding && pad.iter().all(|byte| *byte == 0))
            })
    };
    let read = [
        super::unhex::<78>(VALUE).is_some_and(|frozen| {
            opened(&seal::Place::Value, &frozen, value, 3)
                && seal::sealed_under(&frozen).is_ok_and(|(generation, sender)| {
                    generation == 7 && key.id().starts_with(&sender)
                })
        }),
        super::unhex::<38>(ROW).is_some_and(|frozen| {
            opened(&row, &frozen, op, 1) && seal::generation(&frozen) == Some(7)
        }),
    ];
    let entry = Entry::signed(
        &seal::Device::new(&[17; 32]).map_err(fail)?,
        [18; 32],
        Some(Anchor {
            length: 5,
            tip: [19; 32],
        }),
        Op::Add {
            member: Member {
                kind: Kind::Account,
                key: [20; 32],
            },
            recipient: Some([21; 32]),
            via: vec![[22; 32]],
            public: None,
        },
    )
    .map_err(fail)?;
    let signed = Hex::encode(&encoded(&entry, Entry::encode)) == ENTRY;
    let checked = super::unhex::<265>(ENTRY)
        .and_then(|frozen| Entry::decode(&mut value::Reader::new(&frozen)).ok())
        .is_some_and(|frozen| {
            frozen == entry
                && frozen.check().is_ok()
                && frozen
                    .digest()
                    .is_ok_and(|digest| Hex::encode(&digest) == ENTRY_DIGEST)
        });
    Ok([wrote[0], read[0], wrote[1], read[1], signed, checked])
}

/// docs/spec/fields/sealed.yaml, Frozen; docs/spec/sync/seal.yaml, Entries, Generational: the
/// `Key` the device of seed `[23; 32]` signs past the entry `[24; 32]` in the keyring `[26; 32]`:
/// the second key of the stream of seed `[25; 32]`, its recipient's public, the members
/// `[27; 32]`, and the link to that stream's first key, the generation before it.
pub(super) const KEYED: &str = "\
    0218181818181818181818181818181818181818181818181818181818181818\
    1831debe55d37c722768b137131caa6087080b2e0b60b94bd785d14575cfa498\
    bc0003f29744f4625593e3bf5767b50d65e4db02c009d9e37c4bd286f1743f0f\
    4342c743c3bdb4717b8c11ec465070805d7db4c9e19a383b8b316c12b99088b9\
    ba0918e6c644937989682448f7e01a66b3298d096fdb0c9c2e97c9f8566d81a1\
    4ce9365ce0e96a4302501057c1a897489a921f32b0a8f254283723161d180af3\
    584cefc028ef4905c8b0887af28c26ab5e5b38308a03645439a3d4a50aa3c9cd\
    52844ac8870335c48867b9089ef8aaea8ba3150aabee7b42cf5a24a2372ff267\
    4cd21b9289ec4c16899f9a6c9765939144c2259c64028eb034029a246cd9a464\
    02a571f69c62dc489fdcadcde87767667f04e4118b5c7c49c37d74e5489ffbb1\
    f4d090a860bbd92cae4bf99d3692117bf5637c50a1002350aa4038257219f97a\
    a549358fba3218606a5a8ce3718a17bffdf33a81595266c89735c70535c5853e\
    dc8fecba59e58b3a23cb3955708f5fb2962d37cb41f65deae4cd812769d4665a\
    617b5766506f52c01579436d348cad9c187b5812459891aa67f08f1a2c614d45\
    b16c0182c10121c4342291173d90935ed4984fb4005cef605ffb422c0ca52a4c\
    068f4d332eb3a18eae60b015226f036c36cdab4a581302f64820cf7323eb2063\
    ecfab62c83828f88679f799841d56397d56cadd658c9f808e8a8a57f441aa77c\
    b141415d331c9a644b0a26e966e877c62d22c5b7a4ac20b676a891a845b06fb4\
    d04c4b96aac2c80599fb16c54cb4ab6c1b5b08a051ac1a651a43cb86b157123c\
    6040786d4956cb73595ef6905aa595d40008707839a10688f496388792a146b9\
    1e767922f21b92c4724889b0b563b7cba743abe7055915eb0ad63ac385fc8221\
    b6b3b842518d6261f66b91b97aaa11a454e3faa9e86872dd7b9ed32b244cb110\
    30f4c717d9bd402015ab413e75fbc9b60b9603318e203502739b1a86276fd717\
    7c5d0708d1794874e21106229e28945d61099ee0b02422d67b8cd81b47558427\
    37076ae95faca07e7b55c087e4443af99ab8eb6644bc06754499d67695c0a424\
    b1d92f832373a2028c0cf28405f0a0f8f83c9ec8659f1b87d192793fa0c89776\
    cdea4c83dc49751d569372193d3c41c1458137c0c0513edb5c6deab914222ad7\
    9b30f135be2a35376f40ac72515001882821e504d1a38440493a604135cd3021\
    43fa69d25466c9dbad51e0b229f271953aa7e937324b36068df089a934a71f16\
    761386b72c0a8af1b21b8ee0809574165e89999810584fbc7930b624230980f4\
    b4030809271ce54d79f742b0204844a111907452b7432cb6c20db40ba26ee12e\
    8c7654ca9a15318aa870c8bf616b0c648c96bc75130fb963bc49432be0cab9b7\
    9b9f6c9e4e2721efa92d6c4961f95b49815ab79fe4b61246318cdccc394666cd\
    9b97580a4af296356fa5402b374985a58b0b42230413683f402283194f68c014\
    3c95916ce6a4383bc7267ac7e737b91843839ff319956134ce4a24736ace1edc\
    1681fc96f49823a572c01a2977fd63c965917374b710f00853630218e2394b42\
    66b186804a58193829bc039b905192f87a510609f7939cde754cc3b96ba70215\
    53b4a36f868429fb20c006577f256f777399801a818b93cd9f70ab7192acbe5a\
    91861421c76290125a24adc29633558988e8add59ac32539eabf53334f4d59a1\
    22ba229d678b953f7e98fcbd1aeaa861c4bd1d6725627a795e83c2aeeebc6699\
    56fd0625f97a8e1be955b253a3ddd70974dd5fa4da491b1b1b1b1b1b1b1b1b1b\
    1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b01056a0b4fa48d333079\
    c6b6fffddb24173d31c4eeedbfa78ea3b362954a69224a1ccdbb9f9e54d4f4dc\
    0884a3c452c57c0c2c3891c4da8c5ada849db000b02fb4ed1bae73ba2ba4517c\
    3509f17b985442c86c9f0d5d6d343fd9e839a58e82731ca27141ae69d3feeaa2\
    b2b1daac3834849ee5f1de05f1311600ecdbdd05";

/// docs/spec/sync/seal.yaml, Entries: that entry's digest.
const KEYED_DIGEST: &str = "1e6d57d4e3bb7031fa44020c9762c3ef155cd095ebb57334c5c6758a9a62b62b";

/// docs/spec/fields/sealed.yaml, Frozen; docs/spec/sync/seal.yaml, Wrapped: the wrap of the first
/// key of the stream of seed `[29; 32]`, in the keyring `[30; 32]`, to the recipient of the device
/// of seed `[28; 32]`, as this suite first wrote it.
pub(super) const WRAP: &str = "\
    02e0083a2ffdbe5752d10a519fc8a1d0a618eba6a04f51e065759e511839bceb\
    3966af9b91f6d3c1691e67620e6b802ba504acdeb9de60bf008a42c006d35556\
    42f2de357ac351041c6f778130f102715425d6141ce4080ade8c242f5ed839f5\
    9ff6d68fdf667504193b4e84fe4b7ea0055517736e2b1e8ef79eda85105bc86d\
    06f8f6aae620ba4faf3507846ce6862813beb8c77c4a5eb74760b17931744b27\
    3dac3f459f463cd94ac60e630daa535a23d5beb7f2718b1cec68e0ab8d885f0a\
    5deb4ab893f72d83fa01a8e1066134fc29b8c8f03eb305c523467931edcb96b0\
    96f93e6fe3818e73f3b26e6d821ba73b91480d7cc1c65b20c5ed40ea167bea1d\
    114f00ac161a3e1342ae7a1f4e90cbe62213d060f46aebf8072f96054d35797d\
    6e6d71a909e50aaa28f40d5f6fbdf1fbbb1b2b8f27af41942caa6088a97e1ccd\
    43a41c87a0bbc1b372bca1602e5370acabbe01226861da503a6753aeeaa5419b\
    feb53700d3441abf45aae76f7f611e16e5adc0220ca5dcf8a5cfdf66d9f832fb\
    796fa3fa0c3ed9af25e02542f1f670daa1f6176567df9325591cbc450e3f29bc\
    d7cf9ea20ffbdcdc7eb29d8ca13290a11f16d54085c428014b96bbd08264216a\
    4a64b325c4523243d5ad979956c7c412c316f470a1c0d82c0e016ef88504125f\
    736f84d266b61e80dd11d775a0436b194564260dfe5576f22202c171cffc1727\
    a0895339c33db772c8dbbca7d8d1e3250c15c244a246fbe1f92baf05b8694dc7\
    db6b68f2842f95cf521b92fcf6a48c5fea400c9023185ed06d5780da37ed7a17\
    ef29c8ecbf864816da10554f46ce7c1b9200df2ae099ac6315039f694c70e4fd\
    ebe6dfba0e500a2dfecc1b1f4ef8b524eea1a9b65877819e87f79e56f55dcc42\
    68c3397c5e48d8c7b3c5f2d90d3e367d3c7303fcf49f0cca6cf4f8142140d433\
    91592fe5f9329842148b19ff47a852b77cf442d66f08c61e8c572c25cae2bbe3\
    d0ef15ad71c9e8eef4785641f4eae779577bacb2abfedecfc8777e601c7303d0\
    d157c3e377023a603c243c01823d09138188ce330a209bca70a1b37e826d9b9e\
    5590b5452656e50486017c310808b944002e8b1fdd165154b6052884d2ba48d1\
    c7df42a63fcc55bb6fed0fa300dc6a7b1a2dfcc96a802e70b1db163f1a60c5d0\
    dee86a033b92940da499b50b3a3ceb51cf744ac4e28f45022036ddf10821c7fb\
    81a17f444751785156c29613123ef5ce12bf18ae85b2236d9219a89210ebc297\
    8262c28339694c0226c0e27403b25e6384a2afb7b2e8d924efc5bb56ee424bd6\
    909129d96380a0f76154529f6aa47b576b1d08a3d4941fc48d8694dc39ff099d\
    33174662415406f63182b185af205c6cb33429bf2ff206942beeaa019baf00a5\
    f5679022ea4c1b53cc94ceca932f05dde274b5c52ecfb6a715d1f08191d54caa\
    4648d914d369dbd239bc30eeb4fe6156ae7f11b848223d3813f273f7c10c79b2\
    ee1a71ed6e6c62095d922bb39a2d5ac2eebfaf953b6a592b8ebe0c168977dedf\
    048eac45fae49c097544216e4b5b0b1512ab5680df34cbec6d897eee126898bc\
    0c0c5030e5b415f4c44a745f7ddd0248f73e2eb315228b4dd9276ab6c2bc0cf9\
    a9e25a1cb72840326c85e9989203f6e351edcc8b";

/// docs/spec/fields/sealed.yaml, Frozen, File; docs/spec/sync/seal.yaml, Streamed: the header of
/// the file the first key of the stream of seed `[31; 32]` seals at generation 300 under the bound
/// of the root `[33; 32]`, the table `files` and the field `blob`.
pub(super) const FILE_HEADER: &str = "02ac022166e5d29a327f2557a3dbebec02992f94dd6428";

/// docs/spec/sync/seal.yaml, Streamed: the tags of that file's two chunks, 64 KiB of the bytes
/// `n % 251` and then `hello`, each a tag AES-256-GCM-SIV derives from its whole chunk.
const FILE_TAGS: [&str; 2] = [
    "b08639714528742a3d6f390b3aea5e96",
    "252a41a8c5790845c27cb1238ac43cf0",
];

/// docs/spec/sync/seal.yaml, Streamed: that file's `last`, its 65,541 bytes and `text/plain`.
const FILE_LAST: &str = "\
    a974e195d00d04480f711e17c0a72ea224d699ea9ca01c7b303b711bec14417b\
    4373627a11915ba3ea609a550461a7670a3b5438";

/// docs/spec/fields/sealed.yaml, Frozen; docs/spec/sync/seal.yaml, Entries, Generational: a `Key`
/// entry, written apart from this crate's sealing over OpenSSL. Whether it is signed again byte
/// for byte, and whether its frozen bytes decode to the one signed, its signature checked, under
/// its digest, its public named as its generation's recipient and its link opening to the
/// generation before.
fn keyed() -> Result<[bool; 2], String> {
    let mut entropy = Entropy::new([25; 32]);
    let older = seal::Key::fresh(&mut entropy).map_err(fail)?;
    let newer = seal::Key::fresh(&mut entropy).map_err(fail)?;
    let root = [26; 32];
    let link = seal::link(&mut entropy, &root, &newer, &older).map_err(fail)?;
    let holder = newer.holder().map_err(fail)?;
    let entry = Entry::signed(
        &seal::Device::new(&[23; 32]).map_err(fail)?,
        [24; 32],
        None,
        Op::Key {
            id: *newer.id(),
            recipient: holder.published().clone(),
            members: [27; 32],
            prev: Some(link),
        },
    )
    .map_err(fail)?;
    let signed = Hex::encode(&encoded(&entry, Entry::encode)) == KEYED;
    let read = super::unhex::<1460>(KEYED)
        .and_then(|frozen| Entry::decode(&mut value::Reader::new(&frozen)).ok())
        .is_some_and(|frozen| {
            let Op::Key {
                id,
                recipient,
                prev: Some(link),
                ..
            } = &frozen.body.op
            else {
                return false;
            };
            frozen == entry
                && frozen.check().is_ok()
                && frozen
                    .digest()
                    .is_ok_and(|digest| Hex::encode(&digest) == KEYED_DIGEST)
                && id == newer.id()
                && seal::named(recipient) == *holder.public()
                && seal::unlink(&root, &newer, link, older.id())
                    .is_ok_and(|key| key.id() == older.id())
        });
    Ok([signed, read])
}

/// docs/spec/fields/sealed.yaml, Frozen; docs/spec/sync/seal.yaml, Wrapped: a wrap outside a
/// sender record. Whether it is written again byte for byte, and whether its frozen bytes, which
/// were opened apart from this crate's sealing over OpenSSL, decode and open to the key under the
/// device's recipient, and under another keyring do not.
fn wrapped() -> Result<[bool; 2], String> {
    let device = seal::Device::new(&[28; 32]).map_err(fail)?;
    let mut entropy = Entropy::new([29; 32]);
    let key = seal::Key::fresh(&mut entropy).map_err(fail)?;
    let root = [30; 32];
    let wrap = seal::wrap(&mut entropy, &root, device.holder().published(), &key).map_err(fail)?;
    let written = Hex::encode(&encoded(&wrap, Wrap::encode)) == WRAP;
    let opened = super::unhex::<1172>(WRAP)
        .and_then(|frozen| Wrap::decode(&mut value::Reader::new(&frozen)).ok())
        .is_some_and(|frozen| {
            seal::unwrap(device.holder(), &root, key.id(), &frozen)
                .is_ok_and(|opened| opened.id() == key.id())
                && seal::unwrap(device.holder(), &[9; 32], key.id(), &frozen).is_err()
        });
    Ok([written, opened])
}

/// docs/spec/fields/sealed.yaml, Frozen, File; docs/spec/sync/seal.yaml, Streamed: a sealed file
/// of two chunks, written apart from this crate's sealing over OpenSSL. Whether its header, each
/// chunk's tag and its `last` are written again byte for byte, and whether the stream its frozen
/// header opens reads the frozen `last` as the file's size and content type and each chunk as its
/// plaintext and its padding of zeros.
fn filed() -> Result<[bool; 2], String> {
    let mut entropy = Entropy::new([31; 32]);
    let key = seal::Key::fresh(&mut entropy).map_err(fail)?;
    let bound = seal::Bound::new(&[33; 32], "files", "blob").map_err(fail)?;
    let stream = seal::Stream::seal(&bound, &mut entropy, 300, &key).map_err(fail)?;
    let first: Vec<u8> = (0..seal::Stream::CHUNK)
        .map(|n| u8::try_from(n % 251).unwrap_or(0))
        .collect();
    let (mut one, mut two, mut last) = (Vec::new(), Vec::new(), Vec::new());
    stream.chunk(0, &first, &mut one).map_err(fail)?;
    stream.chunk(1, b"hello", &mut two).map_err(fail)?;
    stream
        .last(2, 65_541, Some("text/plain"), &mut last)
        .map_err(fail)?;
    let tag = |chunk: &[u8]| chunk.last_chunk::<16>().map(|tag| Hex::encode(tag));
    let written = Hex::encode(stream.header()) == FILE_HEADER
        && [tag(&one), tag(&two)] == FILE_TAGS.map(|tag| Some(tag.to_owned()))
        && Hex::encode(&last) == FILE_LAST;
    let read = super::unhex::<23>(FILE_HEADER)
        .zip(super::unhex::<52>(FILE_LAST))
        .and_then(|(header, last)| {
            let opened = seal::Stream::open(&bound, &key, &header).ok()?;
            let described = opened.described(2, &last).ok()?;
            let (mut head, mut tail) = (Vec::new(), Vec::new());
            opened.opened(0, &one, &mut head).ok()?;
            opened.opened(1, &two, &mut tail).ok()?;
            let padding = tail.strip_prefix(b"hello")?;
            Some(
                described == (65_541, Some("text/plain".to_owned()))
                    && head == first
                    && padding.len() == seal::Stream::CHUNK - 5
                    && padding.iter().all(|byte| *byte == 0),
            )
        })
        == Some(true);
    Ok([written, read])
}

/// docs/spec/fields/sealed.yaml, Suited: what a device does past an envelope, an entry or a
/// member's account of a suite it does not declare.
fn suites(dir: &Path) -> Result<[(&'static str, u64); 21], String> {
    let suited = suited()?;
    let stopped = stopped()?;
    let outdated = outdated()?;
    let resuperseded = superseded(false, Some(dir))?;
    let superseded = (superseded(false, None)?, superseded(true, None)?);
    let unwrapped = unwrapped()?;
    let reremoved = reremoved(dir)?;
    let resealed = resealed(dir)?;
    let declared = declared(dir)?;
    Ok([
        (
            "envelope of an undeclared suite is unsuited before its shape is read",
            u64::from(suited.0),
        ),
        (
            "entry of an undeclared suite is unsuited before its shape is read",
            u64::from(suited.1),
        ),
        (
            "entry renumbered to the retired suite is unsuited",
            u64::from(suited.2),
        ),
        (
            "value sealed before an entry of an undeclared suite still opens",
            u64::from(stopped.0),
        ),
        (
            "seal past an entry of an undeclared suite is refused unsuited",
            u64::from(stopped.1),
        ),
        (
            "value sealed before an entry naming a public of an undeclared suite still opens",
            u64::from(outdated.0),
        ),
        (
            "seal past an entry naming a public of an undeclared suite is refused unsuited",
            u64::from(outdated.1),
        ),
        (
            "move to an audience past an entry naming a public of an undeclared suite is refused unsuited",
            u64::from(outdated.2),
        ),
        (
            "seal past an entry anchored at an account stopped at an undeclared suite is refused unsuited",
            u64::from(superseded.0),
        ),
        (
            "seal past an entry read before the account it is anchored at stopped at an undeclared suite is refused unsuited",
            u64::from(superseded.1),
        ),
        (
            "removal beside members whose accounts no log stopped is admitted and re-keys",
            u64::from(unwrapped[0]),
        ),
        (
            "removal beside a member whose account stopped at an undeclared suite is refused unsuited",
            u64::from(unwrapped[1]),
        ),
        (
            "removal owed before a member's account stopped at an undeclared suite wraps it no generation",
            u64::from(unwrapped[2]),
        ),
        (
            "removal of the member whose account stopped at an undeclared suite is admitted and re-keys",
            u64::from(unwrapped[3]),
        ),
        (
            "removal beside members whose accounts no log stopped is admitted and re-keys after a reopen",
            u64::from(reremoved[0]),
        ),
        (
            "removal beside a member whose account stopped at an undeclared suite is refused unsuited after a reopen",
            u64::from(reremoved[1]),
        ),
        (
            "seal to a keyring no entry stopped is admitted after a reopen",
            u64::from(resealed[0]),
        ),
        (
            "seal past an entry of an undeclared suite is refused unsuited after a reopen",
            u64::from(resealed[1]),
        ),
        (
            "seal past an entry anchored at an account stopped at an undeclared suite is refused unsuited after a reopen",
            u64::from(resuperseded),
        ),
        (
            "stop is kept with its log, at the tip it verified and naming the suite, and none beside a log no entry stopped",
            u64::from(reremoved[2]),
        ),
        (
            "kept stop naming a suite this version declares is dropped at the open",
            u64::from(declared),
        ),
    ])
}

/// docs/spec/fields/sealed.yaml, Frozen: the layouts a later version must still read, held to
/// vectors.
fn frozen() -> Result<[(&'static str, u64); 16], String> {
    let vectors = vectors()?;
    let layouts = layouts()?;
    let (keyed, wrapped, filed) = (keyed()?, wrapped()?, filed()?);
    Ok([
        (
            "device's recipient is X-Wing's DeriveKeyPair of its seed's expansion, by its name",
            u64::from(vectors[0]),
        ),
        (
            "second device's recipient is X-Wing's DeriveKeyPair of its seed's expansion, by its name",
            u64::from(vectors[1]),
        ),
        (
            "sender record is written as the frozen vector, byte for byte",
            u64::from(vectors[2]),
        ),
        (
            "frozen sender record decodes and its wrap opens to the sender key",
            u64::from(vectors[3]),
        ),
        (
            "value's envelope is written as the frozen vector, byte for byte",
            u64::from(layouts[0]),
        ),
        (
            "frozen value's envelope opens to its plaintext and padding, under its generation and sender",
            u64::from(layouts[1]),
        ),
        (
            "row's envelope is written as the frozen vector, byte for byte",
            u64::from(layouts[2]),
        ),
        (
            "frozen row's envelope opens to its plaintext and padding, under its generation",
            u64::from(layouts[3]),
        ),
        (
            "keyring entry is signed as the frozen vector, byte for byte",
            u64::from(layouts[4]),
        ),
        (
            "frozen keyring entry decodes to the one signed, its signature checked, under its digest",
            u64::from(layouts[5]),
        ),
        (
            "Key entry is signed as the frozen vector, byte for byte",
            u64::from(keyed[0]),
        ),
        (
            "frozen Key entry decodes to the one signed, its public named and its link opening to the generation before",
            u64::from(keyed[1]),
        ),
        (
            "wrap is written as the frozen vector, byte for byte",
            u64::from(wrapped[0]),
        ),
        (
            "frozen wrap decodes and opens to its key under its recipient, and under another keyring does not",
            u64::from(wrapped[1]),
        ),
        (
            "file's header, chunk tags and last are written as the frozen vector, byte for byte",
            u64::from(filed[0]),
        ),
        (
            "frozen file's header opens the stream that reads its last and each chunk",
            u64::from(filed[1]),
        ),
    ])
}

/// docs/spec/fields/sealed.yaml, Served, Suited; docs/spec/sync/keys.yaml, Split: a member whose
/// audience log stops at an entry of an undeclared suite, reading a value and a file's header the
/// owner sealed under a sender the member holds no record of. Whether the file's sender is pending
/// before the stop, and whether the value and the file are each refused unsuited past it.
fn unread() -> Result<[bool; 3], String> {
    let mut vault = super::attacks::vault([99; 32], "unread", 1)?;
    let root = vault.deployment.root;
    let other = vault.others.first().ok_or("an audience of no members")?;
    let accounts = [&vault.owner, other];
    let held = super::member(
        &mut vault.entropy,
        other,
        Some(&vault.owner),
        &accounts,
        &vault.held,
        (root, &vault.key),
    )?;
    let mut owning = Sealing::load(&vault.owner.seed, "owner", super::copied(&vault.held))?;
    let envelope = owning.seal((TABLE, "unread"), super::FIELD, b"sealed")?;
    let mut reader = Sealing::load(&other.seed, "member0", held)?;
    let pending = reader
        .under((TABLE, "unread"), &envelope)
        .is_err_and(|refusal| refusal.starts_with("pending"));
    let mut later = value::Writer::new();
    later.u32(3);
    reader.extend(
        (TABLE, "unread"),
        vec![KeyringEntry {
            bytes: later.finish(),
            recipients: Vec::new(),
        }],
    );
    let field = reader
        .open((TABLE, "unread"), super::FIELD, &envelope)
        .is_err_and(|refusal| refusal == "unsuited");
    let file = reader
        .under((TABLE, "unread"), &envelope)
        .is_err_and(|refusal| refusal == "unsuited");
    Ok([pending, field, file])
}

/// docs/spec/sync/keys.yaml, Split, Generation: what a keyring stopped at an undeclared suite
/// leaves: the log that refused the entry as it was, nothing signed onto it, and the write that
/// would re-key it or wrap a stopped account refused.
fn stops(dir: &Path) -> Result<[(&'static str, u64); 10], String> {
    let unmoved = unmoved()?;
    let halted = halted()?;
    let unadded = unadded(dir)?;
    let unread = unread()?;
    Ok([
        (
            "account log that refuses an `Approved` naming a public of an undeclared suite seats no device it named",
            u64::from(unmoved[0]),
        ),
        (
            "account log that refuses a `Reset` naming a public of an undeclared suite keeps its devices",
            u64::from(unmoved[1]),
        ),
        (
            "answer that stops a keyring at an entry of an undeclared suite moves the keys",
            u64::from(halted[0]),
        ),
        (
            "removal from an audience whose keyring stopped at an undeclared suite is refused unsuited",
            u64::from(halted[1]),
        ),
        (
            "removal owed to an audience whose keyring stopped at an undeclared suite signs nothing",
            u64::from(halted[2]),
        ),
        (
            "add of a user whose pinned account no entry stopped is signed",
            u64::from(unadded[0]),
        ),
        (
            "add of a user whose pinned account stopped at an undeclared suite signs nothing",
            u64::from(unadded[1]),
        ),
        (
            "sealed file whose sender a member holds no record of is pending before its keyring stops",
            u64::from(unread[0]),
        ),
        (
            "sealed value under a keyring stopped at an undeclared suite is refused unsuited",
            u64::from(unread[1]),
        ),
        (
            "sealed file under a keyring stopped at an undeclared suite is refused unsuited, as a value is",
            u64::from(unread[2]),
        ),
    ])
}

fn trust(dir: &Path) -> Result<[(&'static str, u64); 15], String> {
    let adopted = adopted()?;
    let misdirected = misdirected()?;
    let agreed = agreed()?;
    let whole = whole()?;
    let seconded = super::rotated::seconded(dir)?;
    let unkept = unkept()?;
    Ok([
        (
            "account its own device's Add names this device into unlocks nothing",
            u64::from(adopted.0),
        ),
        (
            "account its link's Add names this device into unlocks nothing",
            u64::from(adopted.1),
        ),
        (
            "device keeps its own account beside one rooted for its user",
            u64::from(adopted.2),
        ),
        (
            "second root of a member's user a removed device added is wrapped no re-key",
            u64::from(seconded.0 == 0),
        ),
        (
            "second root of this device's own user a removed device added is wrapped no re-key",
            u64::from(seconded.1 == 0),
        ),
        (
            "wrap that opens under no key this device holds is not kept",
            u64::from(unkept.0 == 0),
        ),
        (
            "sender record that does not verify is not kept, the one that does is",
            u64::from(unkept.1 == 0 && unkept.2 == 1),
        ),
        (
            "invite whose log names the escrow its link derives files a join",
            u64::from(misdirected.0),
        ),
        (
            "invite whose log names another escrow than its link derives is refused",
            u64::from(misdirected.1),
        ),
        (
            "removal beside a member whose account log is answered apart re-keys nothing",
            u64::from(agreed.0),
        ),
        (
            "removal beside a member whose account log is answered in agreement again wraps it with no reopen",
            u64::from(agreed.1),
        ),
        (
            "audience whose log is answered apart stays split past an answer that agrees",
            u64::from(agreed.2),
        ),
        (
            "account log answered apart below its kept tip, the tip unanswered, is split",
            u64::from(whole[0]),
        ),
        (
            "account log answered apart below its kept tip and then holding that tip is not split",
            u64::from(whole[1]),
        ),
        (
            "account log answered holding its kept tip and then apart below it is not split",
            u64::from(whole[2]),
        ),
    ])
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
    for (name, held) in seeds
        .into_iter()
        .chain(trust(&dir)?)
        .chain(suites(&dir)?)
        .chain(stops(&dir)?)
        .chain(super::stood::conditions(&dir)?)
        .chain(frozen()?)
        .chain(super::ops::bodies()?)
    {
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
