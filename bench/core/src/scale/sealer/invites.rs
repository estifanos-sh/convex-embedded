//! The `sealer: rooms` acts rows: the keys' own acts over invites and pins, each a seed held to its
//! rule through `kernel::Sealing`, the core's keys, with the deployment's answers given by hand:
//!
//! - **invite act**: `keys.invite` signs an `Invite` with its escrow and registered token, answers
//!   the token once the log orders it and hands the link `<url>#<text>` to the host's share; the
//!   joiner's `keys.unlock` of that text files its join with a proof the invite key made, and,
//!   once the application's join admits it, opens the escrow and appends its own `Invited`, whose
//!   wrap opens the owner's generation (docs/spec/sync/keys.yaml, Invited);
//! - **scoped link pin**: the inviter's root an invite text pinned counts in that audience alone,
//!   so a second room the same inviter added this account to is not trusted (Trusted);
//! - **via escalation**: a via pin of a member another member added fits only an audience naming
//!   that introducer a member, so it adds nobody to a room the introducer is not in (Trusted,
//!   Added);
//! - **stale escrow**: a `Key` that removes nobody wraps its generation to each live invite's
//!   recipient (Invited);
//! - **owed removal**: a device holding a committed membership delete owes the user's `Remove`
//!   itself, so a remover removed before it appended strands nothing (Added).

use kernel::{Sealing, Share};
use seal::layout::{Entry, Kind, Op, Wrap};
use seal::{Entropy, Invitation, SealError};
use storage::{KeyringEntry, KeyringWrap, KeyringsHeld};
use value::{Digest, Hex, Object, Reader, Value};

use super::{Account, TABLE, audience, encoded, fail};

pub(super) const URL: &str = "https://notes.example/join";

/// The links a host's share presented.
#[derive(Default)]
pub(super) struct Recorded(pub(super) Vec<String>);

impl Share for Recorded {
    fn share(&mut self, link: &str, _: &str) {
        self.0.push(link.to_owned());
    }
}

pub(super) fn entries_of(append: &remote::KeyringAppend) -> Vec<Vec<u8>> {
    match append.args.get("entries") {
        Some(Value::Array(entries)) => entries
            .iter()
            .filter_map(|entry| match entry {
                Value::Bytes(bytes) => Some(bytes.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub(super) fn decoded(bytes: &[u8]) -> Option<Entry> {
    Entry::decode(&mut Reader::new(bytes)).ok()
}

pub(super) fn kept(entries: Vec<Vec<u8>>) -> Vec<KeyringEntry> {
    entries
        .into_iter()
        .map(|bytes| KeyringEntry {
            bytes,
            recipients: Vec::new(),
        })
        .collect()
}

fn field<'v>(value: &'v Object, name: &str) -> Option<&'v Value> {
    value.get(name)
}

/// An account member's wrap of the audience generation `key`, as its store holds it.
pub(super) fn member_wrap(
    entropy: &mut Entropy,
    root: Digest,
    member: &Account,
    key: &seal::Key,
) -> Result<KeyringWrap, SealError> {
    let wrap = seal::wrap(entropy, &root, &member.public, key)?;
    Ok(KeyringWrap {
        root,
        key: *key.id(),
        member: member.root()?,
        recipient: member.public,
        bytes: encoded(&wrap, Wrap::encode),
    })
}

/// What the invite act seed held, each 0 or 1.
struct Acted {
    minted: u64,
    shared: u64,
    filed: u64,
    completed: u64,
    scoped: u64,
}

/// The invite act, end to end, and the scoped link pin it leaves.
#[expect(
    clippy::too_many_lines,
    reason = "one invite from its mint to the joiner's own `Invited`, every answer given by hand"
)]
fn acted(seed: Digest) -> Result<Acted, String> {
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
    let (log, key) =
        audience(&mut entropy, "invited", &owner, &[], &mut held_owner).map_err(fail)?;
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
    // A second room the owner rooted with the joiner added before its first `Key`.
    let mut second_held = KeyringsHeld::default();
    let (second, _) =
        audience(&mut entropy, "second", &owner, &[&joiner], &mut second_held).map_err(fail)?;
    let second_root = second
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    if let Some((_, entries)) = second_held
        .logs
        .iter()
        .find(|(each, _)| *each == second_root)
    {
        held_joiner.logs.push((second_root, entries.clone()));
    }

    let mut owning = Sealing::load(&owner.seed, "owner", held_owner)?;
    let waited = owning.invite((TABLE, "invited"), URL)?;
    let appends = owning.appends();
    let minting = appends.first().ok_or("an invite that appended nothing")?;
    let registered = match minting.args.get("invite") {
        Some(Value::Object(registered)) => Some(registered.clone()),
        _ => None,
    };
    let invite_bytes = entries_of(minting);
    let invite_entry = invite_bytes
        .first()
        .and_then(|bytes| decoded(bytes))
        .ok_or("an invite with no entry")?;
    let invite = invite_entry.digest().map_err(fail)?;
    owning.extend((TABLE, "invited"), kept(invite_bytes.clone()));
    let token = owning.invite((TABLE, "invited"), URL)?;
    let mut host = Recorded::default();
    owning.present(&mut host);
    let escrow = registered
        .as_ref()
        .and_then(|registered| match field(registered, "escrow") {
            Some(Value::Object(escrow)) => Some(escrow.clone()),
            _ => None,
        });
    let minted = waited.is_none()
        && matches!(&invite_entry.body.op, Op::Invite { .. })
        && token.as_deref().is_some_and(|token| {
            registered
                .as_ref()
                .and_then(|registered| field(registered, "token"))
                == Some(&Value::String(token.to_owned()))
        })
        && escrow.is_some();
    let link = host.0.first().cloned().unwrap_or_default();
    let text = link
        .strip_prefix(&format!("{URL}#"))
        .unwrap_or_default()
        .to_owned();
    let invitation = Invitation::decode(&text);
    let shared = host.0.len() == 1
        && invitation.as_ref().is_some_and(|(inviter, invitation)| {
            owner.root().is_ok_and(|root| inviter.names(&root)) && invitation.token().ok() == token
        });
    let token = token.unwrap_or_default();

    let mut joining = Sealing::load(&joiner.seed, "joiner", held_joiner)?;
    joining.extend((TABLE, "invited"), kept(invite_bytes));
    let first = joining.unlock(&text)?;
    let read = joining.reads().contains_key(&format!("escrow:{token}"));
    let mut answer = Object::with_capacity(4);
    answer.insert("root", Value::String(Hex::encode(&root)));
    answer.insert("invite", Value::String(Hex::encode(&invite)));
    answer.insert("table", Value::String(TABLE.to_owned()));
    answer.insert("row", Value::String("invited".to_owned()));
    joining.answer(vec![remote::KeyringAnswer::Read {
        key: format!("escrow:{token}"),
        result: Ok(Value::Object(answer.clone())),
    }]);
    let filing = joining.unlock(&text)?;
    let appends = joining.appends();
    let join = appends
        .iter()
        .find(|append| append.path == "_embedded/keyrings:join")
        .ok_or("a join that filed nothing")?;
    let proof = match join.args.get("proof") {
        Some(Value::Bytes(proof)) => <[u8; 64]>::try_from(proof.as_slice()).ok(),
        _ => None,
    };
    let account = joiner.root().map_err(fail)?;
    let key_of = invitation
        .as_ref()
        .and_then(|(_, invitation)| invitation.key().ok())
        .ok_or("an invite with no key")?;
    let proved = proof.is_some_and(|proof| seal::proves(&key_of, &proof, &invite, &account));
    joining.answer(vec![remote::KeyringAnswer::Appended {
        id: join.id,
        result: Ok(Value::Object(Object::new())),
    }]);
    let ended = joining.unlock(&text)?;
    let filed = u64::from(!first && read && !filing && proved && ended);

    answer.insert("admitted", Value::Boolean(true));
    if let Some(escrow) = escrow {
        answer.insert("escrow", Value::Object(escrow));
    }
    joining.answer(vec![remote::KeyringAnswer::Read {
        key: format!("escrow:{token}"),
        result: Ok(Value::Object(answer)),
    }]);
    joining.settle_owed();
    let appends = joining.appends();
    let completing = appends
        .iter()
        .find(|append| {
            entries_of(append).iter().any(|bytes| {
                decoded(bytes).is_some_and(|entry| matches!(entry.body.op, Op::Invited { .. }))
            })
        })
        .ok_or("a join completed by no `Invited`")?;
    let wrap = match completing.args.get("wraps") {
        Some(Value::Array(wraps)) => wraps.first().and_then(|row| match row.get("bytes") {
            Some(Value::Bytes(bytes)) => Wrap::decode(&mut Reader::new(bytes)).ok(),
            _ => None,
        }),
        _ => None,
    };
    let opened = wrap.is_some_and(|wrap| {
        joiner.key.holder().is_ok_and(|holder| {
            seal::unwrap(&holder, &root, key.id(), &wrap)
                .is_ok_and(|opened| opened.id() == key.id())
        })
    });
    let invited = entries_of(completing);
    owning.extend((TABLE, "invited"), kept(invited.clone()));
    let admitted = owning.log((TABLE, "invited")).len() == log.len() + 2;
    let completed = u64::from(opened && admitted);
    joining.extend((TABLE, "invited"), kept(invited));
    let first_room = joining.trusts((TABLE, "invited"));
    let apart = joining.trusts((TABLE, "second"));
    let scoped = u64::from(first_room && !apart);
    Ok(Acted {
        minted: u64::from(minted),
        shared: u64::from(shared),
        filed,
        completed,
        scoped,
    })
}

/// The via escalation seed: the owner pins the member a member added through that member alone,
/// so the pin fits a room holding that member and no other (docs/spec/sync/keys.yaml, Trusted).
fn escalated(seed: Digest) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let friend = Account::new(&mut entropy, "friend").map_err(fail)?;
    let stranger = Account::new(&mut entropy, "stranger").map_err(fail)?;
    let other = Account::new(&mut entropy, "other").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for each in [&friend, &stranger, &other] {
        each.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    let (mut met, _) =
        audience(&mut entropy, "met", &owner, &[&friend], &mut held).map_err(fail)?;
    let met_root = met
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let prev = met
        .last()
        .ok_or("an audience with no entry")?
        .digest()
        .map_err(fail)?;
    let stranger_root = stranger.root().map_err(fail)?;
    let added = Entry::signed(
        &friend.device,
        prev,
        Some(friend.anchor().map_err(fail)?),
        Op::Add {
            member: seal::layout::Member {
                kind: Kind::Account,
                key: stranger_root,
            },
            recipient: Some(stranger.public),
            via: Vec::new(),
        },
    )
    .map_err(fail)?;
    met.push(added.clone());
    if let Some((_, entries)) = held.logs.iter_mut().find(|(each, _)| *each == met_root) {
        entries.push(KeyringEntry {
            bytes: encoded(&added, Entry::encode),
            recipients: Vec::new(),
        });
    }
    audience(&mut entropy, "apart", &owner, &[&other], &mut held).map_err(fail)?;
    audience(&mut entropy, "with", &owner, &[&friend], &mut held).map_err(fail)?;
    let device = Sealing::load(&owner.seed, "owner", held)?;
    let friend_root = friend.root().map_err(fail)?;
    let refused = u64::from(device.fits((TABLE, "apart"), &stranger_root).is_none());
    let fits = u64::from(device.fits((TABLE, "with"), &stranger_root) == Some(vec![friend_root]));
    Ok((refused, fits))
}

/// The stale escrow seed: a `Key` that removes nobody wraps its fresh generation to the live
/// invite's recipient, which the invite's seed alone opens.
fn refreshed(seed: Digest) -> Result<u64, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let (log, _) = audience(&mut entropy, "stale", &owner, &[], &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    device.invite((TABLE, "stale"), URL)?;
    let minting = device.appends();
    let bytes = minting
        .first()
        .map(entries_of)
        .ok_or("an invite that appended nothing")?;
    device.extend((TABLE, "stale"), kept(bytes.clone()));
    device.invite((TABLE, "stale"), URL)?;
    let mut host = Recorded::default();
    device.present(&mut host);
    let text = host
        .0
        .first()
        .and_then(|link| link.split_once('#'))
        .map_or_else(String::new, |(_, text)| text.to_owned());
    let (_, invitation) = Invitation::decode(&text).ok_or("a link with no invite")?;
    let invite = bytes
        .first()
        .and_then(|bytes| decoded(bytes))
        .ok_or("an invite with no entry")?
        .digest()
        .map_err(fail)?;
    if !device.rekey((TABLE, "stale"))? {
        return Ok(0);
    }
    let rekeyed = device.appends();
    let keyed = rekeyed
        .iter()
        .flat_map(entries_of)
        .filter_map(|bytes| decoded(&bytes))
        .find_map(|entry| match entry.body.op {
            Op::Key { id, .. } => Some(id),
            _ => None,
        })
        .ok_or("a re-key with no `Key`")?;
    let escrows: Vec<Value> = rekeyed
        .iter()
        .filter_map(|append| match append.args.get("escrows") {
            Some(Value::Array(escrows)) => Some(escrows.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    let holder = invitation.holder().map_err(fail)?;
    let opened = escrows.iter().any(|row| {
        row.get("invite") == Some(&Value::String(Hex::encode(&invite)))
            && row.get("key") == Some(&Value::String(Hex::encode(&keyed)))
            && match row.get("bytes") {
                Some(Value::Bytes(bytes)) => Wrap::decode(&mut Reader::new(bytes))
                    .ok()
                    .and_then(|wrap| seal::unwrap(&holder, &root, &keyed, &wrap).ok())
                    .is_some(),
                _ => false,
            }
    });
    Ok(u64::from(escrows.len() == 1 && opened))
}

/// The unheld invite seed: an `Invite` signed by a device its account's log has since removed is
/// void from the next `Key` on, so that `Key` wraps its generation to no one's invite key
/// (docs/spec/sync/keys.yaml, Anchored, Invited).
fn unheld(seed: Digest) -> Result<u64, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::with(&mut entropy, "owner", 1).map_err(fail)?;
    let (_, stolen) = owner
        .others
        .first()
        .ok_or("an account of one device only")?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let (log, _) = audience(&mut entropy, "unheld", &owner, &[], &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let prev = log
        .last()
        .ok_or("an audience with no entry")?
        .digest()
        .map_err(fail)?;
    let invitation = Invitation::fresh(&mut entropy);
    let invite = Entry::signed(
        stolen,
        prev,
        Some(owner.anchor().map_err(fail)?),
        Op::Invite {
            key: invitation.key().map_err(fail)?,
            recipient: *invitation.holder().map_err(fail)?.public(),
        },
    )
    .map_err(fail)?;
    let removal = Entry::signed(
        &owner.device,
        owner
            .log
            .last()
            .ok_or("an account with no entry")?
            .digest()
            .map_err(fail)?,
        None,
        Op::Remove {
            member: seal::layout::Member {
                kind: Kind::Device,
                key: stolen.key(),
            },
        },
    )
    .map_err(fail)?;
    let account = owner.root().map_err(fail)?;
    for (named, entry) in [(root, &invite), (account, &removal)] {
        if let Some((_, entries)) = held.logs.iter_mut().find(|(each, _)| *each == named) {
            entries.push(KeyringEntry {
                bytes: encoded(entry, Entry::encode),
                recipients: Vec::new(),
            });
        }
    }
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    if !device.rekey((TABLE, "unheld"))? {
        return Ok(0);
    }
    let escrowed: usize = device
        .appends()
        .iter()
        .filter_map(|append| match append.args.get("escrows") {
            Some(Value::Array(escrows)) => Some(escrows.len()),
            _ => None,
        })
        .sum();
    Ok(u64::from(escrowed == 0))
}

/// The owed removal seed: the remover deleted a member's row and was itself removed before it
/// appended; another member's device holding the committed delete appends the `Remove` and a
/// fresh generation itself.
fn owed(seed: Digest) -> Result<u64, String> {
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
        "owed",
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
    let mut device = Sealing::load(&holder.seed, "holder", held)?;
    let gone_root = gone.root().map_err(fail)?;
    device.directory("member0", &[gone_root]);
    device.deleted((TABLE, "owed"), "member0", "membership0");
    device.settle_owed();
    let appended = device
        .appends()
        .iter()
        .flat_map(entries_of)
        .filter_map(|bytes| decoded(&bytes))
        .any(|entry| {
            matches!(entry.body.op, Op::Remove { member } if member.key == gone_root && member.kind == Kind::Account)
        });
    Ok(u64::from(appended))
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let acted = acted([51; 32])?;
    let (refused, fits) = escalated([52; 32])?;
    let refreshed = refreshed([53; 32])?;
    let owed = owed([54; 32])?;
    let unheld = unheld([55; 32])?;
    let seeds = [
        (
            "invite act end to end",
            acted.minted * acted.shared * acted.filed * acted.completed,
        ),
        ("scoped link pin", acted.scoped),
        ("via escalation refused", refused * fits),
        ("stale escrow refreshed by a Key", refreshed),
        ("a removed device's invite escrowed by no Key", unheld),
        ("owed Remove survives its remover", owed),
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
        "sealer: rooms acts: minted {} shared {} filed {} completed {} scoped {}; via refused {} fits {}; escrow refreshed {}; unheld invite unescrowed {}; owed removal {}",
        acted.minted,
        acted.shared,
        acted.filed,
        acted.completed,
        acted.scoped,
        refused,
        fits,
        refreshed,
        unheld,
        owed,
    ));
    Ok(pass)
}
