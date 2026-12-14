//! The `sealer: rooms` acts rows: the keys' own acts over invites and pins, each a seed held to its
//! rule through `kernel::Sealing`, the core's keys, with the deployment's answers given by hand:
//!
//! - **invite act**: `keys.invite` hands the link `<url>#<text>` to the host's share in the run that
//!   drew its seed, before the deployment answers anything, signs an `Invite` with its escrow and
//!   registered token, and answers the token once the log orders it; the joiner's `keys.unlock` of
//!   that text before the `Invite` is ordered waits on it, then files its join with a proof the
//!   invite key made, and, once the application's join admits it, opens the escrow and appends its
//!   own `Invited`, whose wrap opens the owner's generation (docs/spec/sync/keys.yaml, Invited);
//! - **re-mint**: an `Invite` another append outran is signed again on the new tip under the one
//!   seed, so the link already shared is the one the log orders, shared once;
//! - **refused invite**: an `Invite` the deployment refused on a tip that did not move ends its
//!   call refused, typed;
//! - **restart**: a link shared before a restart that came ahead of its `Invite` is registered
//!   from the seed the store kept, with no call; a refusal of it is typed to the next call;
//! - **raced escrow**: an escrow read refused while the join's append is out leaves the join to
//!   that append's answer: the joiner's `keys.unlock` waits, the join files and completes, and the
//!   device never forgets a join the deployment keeps;
//! - **scoped link pin**: the inviter's root an invite text pinned counts in that audience alone,
//!   so a second room the same inviter added this account to is not trusted (Trusted);
//! - **via escalation**: a via pin of a member another member added fits only an audience naming
//!   that introducer a member, so it adds nobody to a room the introducer is not in (Trusted,
//!   Added);
//! - **stale escrow**: a `Key` that removes nobody wraps its generation to each live invite's
//!   recipient (Invited);
//! - **owed removal**: a device holding a committed membership delete owes the user's `Remove`
//!   itself, so a remover removed before it appended strands nothing (Added);
//! - **seated**: a joiner's own membership row, made by its join, owes its `Invited` and signs no
//!   `Add` of itself, which the deployment would refuse and so hold the join's seat (Added,
//!   Invited).

use kernel::{Sealing, Share};
use seal::layout::{Entry, Kind, Member, Name, Op, Wrap};
use seal::{Entropy, Invitation, SealError};
use storage::{KeyringEntry, KeyringWrap, KeyringsHeld};
use value::{Digest, Hex, Object, Reader, Value};

use super::{Account, MEMBERS, TABLE, audience, encoded, fail, members_store};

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
    let wrap = seal::wrap(entropy, &root, &member.published, key)?;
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
    /// The link shared before the deployment answered the `Invite`, and never again.
    early: u64,
    shared: u64,
    /// The joiner's `keys.unlock` before the `Invite` was ordered waited, filing nothing.
    waited: u64,
    filed: u64,
    completed: u64,
    scoped: u64,
    /// With `raced`, an escrow read refused while the join's append was out: the joiner's
    /// `keys.unlock` then waited for the append's answer rather than ending refused.
    raced: u64,
}

/// The invite act, end to end, and the scoped link pin it leaves.
#[expect(
    clippy::too_many_lines,
    reason = "one invite from its mint to the joiner's own `Invited`, every answer given by hand"
)]
fn acted(seed: Digest, raced: bool) -> Result<Acted, String> {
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
    let mut host = Recorded::default();
    owning.present(&mut host);
    let early = host.0.len() == 1;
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
    let text_of = |host: &Recorded| {
        host.0
            .first()
            .and_then(|link| link.strip_prefix(&format!("{URL}#")))
            .map(str::to_owned)
    };
    let early_text = text_of(&host);

    // The joiner opens the link before the owner's `Invite` is ordered: the deployment answers its
    // escrow read `null` until it is, and the join waits, filing nothing.
    let mut joining = Sealing::load(&joiner.seed, "joiner", held_joiner)?;
    let waited_join = match &early_text {
        Some(text) => {
            let token = Invitation::decode(text)
                .and_then(|(_, invitation)| invitation.token().ok())
                .unwrap_or_default();
            let first = joining.unlock(text)?;
            let read = joining.reads().contains_key(&format!("escrow:{token}"));
            joining.answer(vec![remote::KeyringAnswer::Read {
                key: format!("escrow:{token}"),
                result: Ok(Value::Null),
            }]);
            let unordered = joining.unlock(text)?;
            let filed = joining
                .appends()
                .iter()
                .any(|append| append.path == "_embedded/keyrings:join");
            !first && read && !unordered && !filed
        }
        None => false,
    };

    owning.extend((TABLE, "invited"), kept(invite_bytes.clone()));
    let token = owning.invite((TABLE, "invited"), URL)?;
    owning.present(&mut host);
    let text = text_of(&host).unwrap_or_default();
    let invitation = Invitation::decode(&text);
    if early_text.is_none() {
        joining.unlock(&text)?;
    }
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
    let shared = host.0.len() == 1
        && invitation.as_ref().is_some_and(|(inviter, invitation)| {
            owner.root().is_ok_and(|root| inviter.names(&root)) && invitation.token().ok() == token
        });
    let token = token.unwrap_or_default();

    joining.extend((TABLE, "invited"), kept(invite_bytes));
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
    let waited_append = if raced {
        joining.answer(vec![remote::KeyringAnswer::Read {
            key: format!("escrow:{token}"),
            result: Err(refusal("the escrow read lost its transaction")),
        }]);
        matches!(joining.unlock(&text), Ok(false))
    } else {
        true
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
    let filed = u64::from(!filing && proved && ended);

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
        early: u64::from(early),
        shared: u64::from(shared),
        waited: u64::from(waited_join),
        filed,
        completed,
        scoped,
        raced: u64::from(waited_append),
    })
}

/// The `Invite` key and registered token an invite act's append carries.
fn registered(append: &remote::KeyringAppend) -> Option<([u8; 32], String)> {
    let key = entries_of(append)
        .first()
        .and_then(|bytes| decoded(bytes))
        .and_then(|entry| match entry.body.op {
            Op::Invite { key, .. } => Some(key),
            _ => None,
        })?;
    let token = match append.args.get("invite") {
        Some(Value::Object(invite)) => match invite.get("token") {
            Some(Value::String(token)) => token.clone(),
            _ => return None,
        },
        _ => return None,
    };
    Some((key, token))
}

/// The deployment's answer of the audience log `root` read to `length`.
fn read_to(root: &Digest, length: usize) -> remote::KeyringAnswer {
    let mut read = Object::with_capacity(2);
    read.insert("entries", Value::Array(Vec::new()));
    read.insert(
        "length",
        Value::Float64(f64::from(u32::try_from(length).unwrap_or(u32::MAX))),
    );
    remote::KeyringAnswer::Read {
        key: format!("entries:{}", Hex::encode(root)),
        result: Ok(Value::Object(read)),
    }
}

/// An append's refusal, as the deployment's `ConvexError` names it.
fn refusal(message: &str) -> remote::KeyringRefusal {
    remote::KeyringRefusal {
        code: "EMBEDDED_INVALID_ARGUMENT".to_owned(),
        refusal: None,
        message: message.to_owned(),
        removed: None,
    }
}

/// The seated seed: a joiner holds a keyless audience that names it nowhere and owes the `Add` of
/// its own membership row, which its join made; it signs no `Add` of itself, the `Invited` its
/// join owes being its seat (docs/spec/sync/keys.yaml, Added, Invited).
fn seated(seed: Digest) -> Result<u64, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let joiner = Account::new(&mut entropy, "joiner").map_err(fail)?;
    let vault = super::super::store::numbered_id(250, 0);
    let member = super::super::store::numbered_id(251, 0);
    let root = Entry::signed(
        &owner.device,
        [0; 32],
        Some(owner.anchor().map_err(fail)?),
        Op::Root {
            name: Name::Row {
                table: TABLE.to_owned(),
                row: vault.clone(),
                keyed: false,
            },
            member: Member {
                kind: Kind::Account,
                key: owner.root().map_err(fail)?,
            },
            public: None,
        },
    )
    .map_err(fail)?;
    let mut held = KeyringsHeld::default();
    joiner.held(&mut entropy, true, &mut held).map_err(fail)?;
    owner.held(&mut entropy, false, &mut held).map_err(fail)?;
    held.logs.push((
        root.digest().map_err(fail)?,
        kept(vec![encoded(&root, Entry::encode)]),
    ));
    let dir = std::env::temp_dir().join("device-harness");
    let store =
        members_store(&dir, &vault, &[(&member, "joiner")]).map_err(|error| error.to_string())?;
    let mut joining = Sealing::load(&joiner.seed, "joiner", held)?;
    joining.owe((TABLE, &vault), "joiner", (MEMBERS, &member), false);
    joining.advance(&store)?;
    let added = joining.appends().iter().any(|append| {
        entries_of(append).iter().any(|bytes| {
            decoded(bytes).is_some_and(|entry| matches!(entry.body.op, Op::Add { .. }))
        })
    });
    Ok(u64::from(!added))
}

/// The re-mint seed: another member's append outruns the `Invite`, which the deployment refuses
/// for its stale `prev`; the act signs it again on the new tip under the same seed, so the one
/// link shared at the first mint is the invite the log orders, and the call answers its token.
fn reminted(seed: Digest) -> Result<u64, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let (log, _) = audience(&mut entropy, "again", &owner, &[], &mut held).map_err(fail)?;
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
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    device.invite((TABLE, "again"), URL)?;
    let mut host = Recorded::default();
    device.present(&mut host);
    let first = device.appends();
    let sent = first.first().ok_or("an invite that appended nothing")?;
    let minted = registered(sent).ok_or("an invite registering nothing")?;
    let other = Invitation::fresh(&mut entropy);
    let outran = Entry::signed(
        &owner.device,
        prev,
        Some(owner.anchor().map_err(fail)?),
        Op::Invite {
            key: other.key().map_err(fail)?,
            recipient: other.holder().map_err(fail)?.published().clone(),
        },
    )
    .map_err(fail)?;
    device.extend(
        (TABLE, "again"),
        kept(vec![encoded(&outran, Entry::encode)]),
    );
    device.answer(vec![
        remote::KeyringAnswer::Appended {
            id: sent.id,
            result: Err(refusal(
                "an entry whose prev is not the head of the keyring",
            )),
        },
        read_to(&root, log.len() + 1),
    ]);
    let waits = device.invite((TABLE, "again"), URL)?;
    let again = device.appends();
    let resent = again
        .iter()
        .find_map(registered)
        .ok_or("an outrun invite signed nothing again")?;
    let bytes = again.first().map_or_default(entries_of);
    device.extend((TABLE, "again"), kept(bytes));
    let token = device.invite((TABLE, "again"), URL)?;
    device.present(&mut host);
    let link = host
        .0
        .first()
        .and_then(|link| link.split_once('#'))
        .and_then(|(_, text)| Invitation::decode(text))
        .and_then(|(_, invitation)| invitation.token().ok());
    Ok(u64::from(
        waits.is_none()
            && resent == minted
            && token.as_deref() == Some(minted.1.as_str())
            && link.as_deref() == Some(minted.1.as_str())
            && host.0.len() == 1,
    ))
}

/// The refused invite seed: the deployment refuses the `Invite` and the log does not move, so the
/// call ends refused with the deployment's code, its link shared once, never minted again.
fn refusing(seed: Digest) -> Result<u64, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let (log, _) = audience(&mut entropy, "refused", &owner, &[], &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    device.invite((TABLE, "refused"), URL)?;
    let mut host = Recorded::default();
    device.present(&mut host);
    let sent = device.appends();
    let sent = sent.first().ok_or("an invite that appended nothing")?;
    device.answer(vec![
        remote::KeyringAnswer::Appended {
            id: sent.id,
            result: Err(refusal("a second invite of its token")),
        },
        read_to(&root, log.len()),
    ]);
    let ended = device.invite((TABLE, "refused"), URL);
    device.present(&mut host);
    let typed = ended
        .as_ref()
        .is_err_and(|refused| refused.starts_with("EMBEDDED_INVALID_ARGUMENT"));
    Ok(u64::from(
        typed && device.appends().is_empty() && host.0.len() == 1,
    ))
}

/// The lapsed refused invite seed: the session carrying the `Invite` ends unanswered, a read of the
/// unmoved log sends it again as it was, and the deployment refuses that send; whether the next
/// call ends refused with the deployment's code, signing no `Invite` again.
fn lapsed_refusing(seed: Digest) -> Result<u64, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let (log, _) = audience(&mut entropy, "lapsed", &owner, &[], &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    device.invite((TABLE, "lapsed"), URL)?;
    let sent = device.appends();
    let sent = sent.first().ok_or("an invite that appended nothing")?;
    device.answer(vec![
        remote::KeyringAnswer::Unanswered { id: sent.id },
        read_to(&root, log.len()),
    ]);
    let resent = device.appends();
    let resent = resent.first().ok_or("a lapsed invite sent nothing again")?;
    device.answer(vec![
        remote::KeyringAnswer::Appended {
            id: resent.id,
            result: Err(refusal("a second invite of its token")),
        },
        read_to(&root, log.len()),
    ]);
    let ended = device.invite((TABLE, "lapsed"), URL);
    let typed = ended
        .as_ref()
        .is_err_and(|refused| refused.starts_with("EMBEDDED_INVALID_ARGUMENT"));
    Ok(u64::from(typed && device.appends().is_empty()))
}

/// The restart seed: the link is shared and the device restarts before its `Invite` is appended,
/// so the store holds only the seed; the reopened device registers that one seed with no call
/// waiting, presenting nothing, and lets it go once the log orders it. A second restart whose
/// `Invite` the deployment refuses on an unmoved tip types that refusal to the next `keys.invite`
/// call on the audience, sharing nothing. Whether each held.
fn restarted(seed: Digest) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let (log, _) = audience(&mut entropy, "kept", &owner, &[], &mut held).map_err(fail)?;
    let (refused_log, _) = audience(&mut entropy, "lost", &owner, &[], &mut held).map_err(fail)?;
    let refused_root = refused_log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let reheld = |held: &KeyringsHeld, minted| KeyringsHeld {
        logs: held.logs.clone(),
        wraps: held.wraps.clone(),
        senders: held.senders.clone(),
        minted,
        ..KeyringsHeld::default()
    };

    let mut device = Sealing::load(&owner.seed, "owner", reheld(&held, Vec::new()))?;
    device.invite((TABLE, "kept"), URL)?;
    let mut host = Recorded::default();
    device.present(&mut host);
    let shared = host
        .0
        .first()
        .and_then(|link| link.split_once('#'))
        .and_then(|(_, text)| Invitation::decode(text))
        .and_then(|(_, invitation)| invitation.token().ok())
        .ok_or("no link shared at mint")?;
    let minted = device.kept().minted;
    let kept_seed = minted.len() == 1 && minted.first().is_some_and(|mint| mint.token == shared);

    let mut reopened = Sealing::load(&owner.seed, "owner", reheld(&held, minted))?;
    reopened.settle_owed();
    let mut after = Recorded::default();
    reopened.present(&mut after);
    let sent = reopened.appends();
    let Some(resent) = sent.iter().find_map(registered) else {
        return Ok((0, 0));
    };
    let bytes = sent.first().map_or_default(entries_of);
    reopened.extend((TABLE, "kept"), kept(bytes));
    reopened.settle_owed();
    let unminted = reopened.kept().unminted;
    let ordered = kept_seed
        && resent.1 == shared
        && after.0.is_empty()
        && unminted == [shared]
        && log.len() + 1 == reopened.log((TABLE, "kept")).len();

    let mut device = Sealing::load(&owner.seed, "owner", reheld(&held, Vec::new()))?;
    device.invite((TABLE, "lost"), URL)?;
    device.present(&mut Recorded::default());
    let minted = device.kept().minted;
    let mut reopened = Sealing::load(&owner.seed, "owner", reheld(&held, minted))?;
    reopened.settle_owed();
    let sent = reopened.appends();
    let Some(sent) = sent.first() else {
        return Ok((u64::from(ordered), 0));
    };
    reopened.answer(vec![
        remote::KeyringAnswer::Appended {
            id: sent.id,
            result: Err(refusal("a second invite of its token")),
        },
        read_to(&refused_root, refused_log.len()),
    ]);
    reopened.settle_owed();
    let quiet = reopened.appends().is_empty();
    let called = reopened.invite((TABLE, "lost"), URL);
    let mut after = Recorded::default();
    reopened.present(&mut after);
    let typed = quiet
        && called
            .as_ref()
            .is_err_and(|refused| refused.starts_with("EMBEDDED_INVALID_ARGUMENT"))
        && after.0.is_empty()
        && reopened.kept().unminted.len() == 1;
    Ok((u64::from(ordered), u64::from(typed)))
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
            public: None,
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
            recipient: invitation.holder().map_err(fail)?.published().clone(),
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
    let raced = acted([59; 32], true)?;
    let acted = acted([51; 32], false)?;
    let (refused, fits) = escalated([52; 32])?;
    let refreshed = refreshed([53; 32])?;
    let owed = owed([54; 32])?;
    let unheld = unheld([55; 32])?;
    let reminted = reminted([56; 32])?;
    let refusing = refusing([57; 32])?;
    let lapsed = lapsed_refusing([60; 32])?;
    let (restart_ordered, restart_typed) = restarted([58; 32])?;
    let seated = seated([60; 32])?;
    let seeds = [
        (
            "invite act end to end",
            acted.minted * acted.shared * acted.filed * acted.completed,
        ),
        ("invite link shared at mint, before its answer", acted.early),
        ("a join before its Invite is ordered waits", acted.waited),
        ("an outrun Invite re-minted under the shared seed", reminted),
        ("a refused Invite ends its call typed", refusing),
        (
            "an Invite sent again after its session ended, refused: typed",
            lapsed,
        ),
        (
            "shared, restarted before the append: Invite ordered under the shared seed",
            restart_ordered,
        ),
        (
            "restarted and refused: typed to the next call, nothing shared",
            restart_typed,
        ),
        (
            "an escrow refusal while the join is out: waits, then filed and completed",
            raced.raced * raced.filed * raced.completed,
        ),
        ("scoped link pin", acted.scoped),
        ("via escalation refused", refused * fits),
        ("stale escrow refreshed by a Key", refreshed),
        ("a removed device's invite escrowed by no Key", unheld),
        ("owed Remove survives its remover", owed),
        ("a joiner's own membership row signs no Add of it", seated),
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
        "sealer: rooms acts: minted {} shared at mint {} shared {} join waited {} filed {} completed {} scoped {}; re-minted {} refused {}; restart ordered {} typed {}; raced join waited {} filed {} completed {}; via refused {} fits {}; escrow refreshed {}; unheld invite unescrowed {}; owed removal {}",
        acted.minted,
        acted.early,
        acted.shared,
        acted.waited,
        acted.filed,
        acted.completed,
        acted.scoped,
        reminted,
        refusing,
        restart_ordered,
        restart_typed,
        raced.raced,
        raced.filed,
        raced.completed,
        refused,
        fits,
        refreshed,
        unheld,
        owed,
    ));
    Ok(pass)
}
