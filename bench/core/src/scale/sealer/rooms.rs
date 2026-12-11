//! The `sealer: rooms` rows: the keys half of rooms (`arch/rooms.md` §9, R2), each a seed held to
//! its rule over the device's real verifier (`seal::Log`) and the core's keys (`kernel::Sealing`):
//!
//! - **honest join**: an invite a member mints, the joiner's own `Invited` under its proof, the
//!   escrow opening the newest generation with the seed alone (docs/spec/sync/keys.yaml, Invited);
//! - **phished join**: an `Invited` whose proof no invite key made, or signed for an account other
//!   than the joiner's, refused;
//! - **forwarded link**: a second `Invited` of a spent invite refused (`invite_once`), as is one
//!   after a `Remove` (`remove_voids_older`);
//! - **forged log** and **copied `Invite`**: a log the deployment roots for the row, holding a copy
//!   of the invite's entry or one it signs over the same key, admitted by no joiner holding the
//!   invite's text (Trusted, Invited);
//! - **stolen-device add**: in a keyless audience a stolen device's backdated `Add` stands until its
//!   account removes it and re-anchors, which voids it and keeps the honest one (Anchored);
//! - **offline removal**: a removal this device made and the deployment has not ordered seals
//!   nothing it refuses: the next value seals at once under the newest ordered generation (Added).

use std::collections::BTreeMap;

use kernel::Sealing;
use seal::layout::{Anchor, Entry, Kind, Member, Name, Op, Wrap};
use seal::{Entropy, Invitation, Key, Log, Recipient, SealError};
use storage::{KeyringWrap, KeyringsHeld};
use value::Digest;

use super::{Account, FIELD, TABLE, audience, encoded, fail};

/// The logs one verifier holds: each account log verified alone, its entries' digests, its
/// devices, and each audience key's recipients.
#[derive(Default)]
struct Logs {
    accounts: BTreeMap<Digest, Log>,
    tips: BTreeMap<Digest, Digest>,
    devices: BTreeMap<[u8; 32], Vec<Digest>>,
    recipients: BTreeMap<[u8; seal::KEY_ID], Vec<Recipient>>,
}

impl Logs {
    fn hold(&mut self, entries: &[Entry]) -> Result<Digest, SealError> {
        let log = Log::verify(entries, &Self::default())?;
        let root = *log.root();
        for tip in log.digests() {
            self.tips.insert(*tip, root);
        }
        for device in log.devices() {
            self.devices.entry(*device).or_default().push(root);
        }
        self.accounts.insert(root, log);
        Ok(root)
    }
}

impl seal::Held for Logs {
    fn account(&self, root: &Digest) -> Option<&Log> {
        self.accounts.get(root)
    }

    fn recipients(&self, key: &[u8; seal::KEY_ID]) -> Option<&[Recipient]> {
        self.recipients.get(key).map(Vec::as_slice)
    }

    fn holders(&self, device: &[u8; 32]) -> Vec<Digest> {
        self.devices.get(device).cloned().unwrap_or_default()
    }

    fn anchored(&self, tip: &Digest) -> Option<&Log> {
        self.accounts.get(self.tips.get(tip)?)
    }

    fn read(&self, _: &Digest) -> bool {
        true
    }
}

fn append(
    log: &mut Vec<Entry>,
    device: &seal::Device,
    anchor: Anchor,
    op: Op,
) -> Result<Digest, SealError> {
    let prev = match log.last() {
        Some(last) => last.digest()?,
        None => [0; 32],
    };
    let entry = Entry::signed(device, prev, Some(anchor), op)?;
    let digest = entry.digest()?;
    log.push(entry);
    Ok(digest)
}

fn account_member(root: Digest) -> Member {
    Member {
        kind: Kind::Account,
        key: root,
    }
}

/// A keyed audience `owner` roots on the row `row` with `members` added before its first `Key`,
/// the logs holding every account, and its first generation.
fn keyed(
    entropy: &mut Entropy,
    logs: &mut Logs,
    row: &str,
    owner: &Account,
    members: &[&Account],
) -> Result<(Vec<Entry>, Key), SealError> {
    let own = owner.root()?;
    let mut log = Vec::new();
    append(
        &mut log,
        &owner.device,
        owner.anchor()?,
        Op::Root {
            name: Name::Audience {
                table: TABLE.to_owned(),
                row: row.to_owned(),
            },
            member: account_member(own),
            public: None,
        },
    )?;
    let mut recipients = vec![Recipient {
        member: account_member(own),
        recipient: owner.public,
    }];
    for member in members {
        let root = member.root()?;
        append(
            &mut log,
            &owner.device,
            owner.anchor()?,
            Op::Add {
                member: account_member(root),
                recipient: None,
                via: Vec::new(),
                public: None,
            },
        )?;
        recipients.push(Recipient {
            member: account_member(root),
            recipient: member.public,
        });
    }
    recipients.sort_by_key(|each| each.member.key);
    let key = Key::fresh(entropy)?;
    append(
        &mut log,
        &owner.device,
        owner.anchor()?,
        Op::Key {
            id: *key.id(),
            recipient: key.holder()?.published().clone(),
            members: seal::committed(&recipients)?,
            prev: None,
        },
    )?;
    logs.recipients.insert(*key.id(), recipients);
    Ok((log, key))
}

/// The joiner's `Invited` of `invite` under `invitation`, its proof made for `account`.
fn invited(
    joiner: &Account,
    account: Digest,
    (invite, inviter): (Digest, Anchor),
    invitation: &Invitation,
) -> Result<Op, SealError> {
    Ok(Op::Invited {
        member: joiner.root()?,
        recipient: joiner.public,
        invite,
        proof: invitation.prove(&invite, &account)?,
        inviter,
    })
}

/// What the invite seeds counted: each case held (1) or not (0).
#[derive(Default)]
struct Joined {
    honest: u64,
    escrow: u64,
    phished: u64,
    misbound: u64,
    forwarded: u64,
    voided: u64,
    forged: u64,
    copied: u64,
    resigned: u64,
}

#[expect(
    clippy::too_many_lines,
    reason = "one invite's seeds over one audience, each case beside the one before"
)]
fn joins(seed: Digest) -> Result<Joined, SealError> {
    let mut entropy = Entropy::new(seed);
    let alice = Account::new(&mut entropy, "alice")?;
    let bob = Account::new(&mut entropy, "bob")?;
    let carol = Account::new(&mut entropy, "carol")?;
    let dan = Account::new(&mut entropy, "dan")?;
    let mallory = Account::new(&mut entropy, "mallory")?;
    let mut logs = Logs::default();
    for each in [&alice, &bob, &carol, &dan, &mallory] {
        logs.hold(&each.log)?;
    }
    let alice_root = alice.root()?;
    let bob_root = bob.root()?;
    let mut counted = Joined::default();

    let (mut room, key) = keyed(&mut entropy, &mut logs, "room", &alice, &[&dan])?;
    let invitation = Invitation::fresh(&mut entropy);
    let invite = append(
        &mut room,
        &alice.device,
        alice.anchor()?,
        Op::Invite {
            key: invitation.key()?,
            recipient: invitation.holder()?.published().clone(),
        },
    )?;
    let audience_root = room
        .first()
        .ok_or(SealError::Malformed("an audience with no root"))?
        .digest()?;
    let escrow = seal::wrap(
        &mut entropy,
        &audience_root,
        invitation.holder()?.published(),
        &key,
    )?;
    let (text, inviter) = {
        let text = invitation.text(&alice_root);
        let (inviter, decoded) =
            Invitation::decode(&text).ok_or(SealError::Malformed("an invite's text"))?;
        (decoded, inviter)
    };

    // Phished: a proof no invite key made, and one the invite key made for another account.
    let stranger = Invitation::fresh(&mut entropy);
    let mut phished = room.clone();
    append(
        &mut phished,
        &bob.device,
        bob.anchor()?,
        invited(&bob, bob_root, (invite, alice.anchor()?), &stranger)?,
    )?;
    counted.phished = u64::from(Log::verify(&phished, &logs).is_err());
    let mut misbound = room.clone();
    append(
        &mut misbound,
        &bob.device,
        bob.anchor()?,
        invited(&bob, carol.root()?, (invite, alice.anchor()?), &text)?,
    )?;
    counted.misbound = u64::from(Log::verify(&misbound, &logs).is_err());

    // Honest: the joiner's own add under the text it holds, and the escrow its seed opens.
    let mut honest = room.clone();
    append(
        &mut honest,
        &bob.device,
        bob.anchor()?,
        invited(&bob, bob_root, (invite, alice.anchor()?), &text)?,
    )?;
    let verified = Log::verify(&honest, &logs)?;
    counted.honest = u64::from(
        verified
            .members()
            .any(|member| member == account_member(bob_root))
            && verified.basis(&bob_root) == Some(&[alice_root][..])
            && verified.invited_by(&invite, &text.key()?, text.holder()?.public(), &inviter),
    );
    counted.escrow = u64::from(
        Log::verify(&room, &logs)?
            .unwrap(&text.holder()?, &escrow)
            .is_ok_and(|(opened, _)| opened.id() == key.id()),
    );

    // Forwarded: the same text in another account's hands, once the invite is spent.
    let mut forwarded = honest.clone();
    append(
        &mut forwarded,
        &carol.device,
        carol.anchor()?,
        invited(&carol, carol.root()?, (invite, alice.anchor()?), &text)?,
    )?;
    counted.forwarded = u64::from(Log::verify(&forwarded, &logs).is_err());

    // Voided: a `Remove` past the invite voids it, spent or not.
    let mut voided = room.clone();
    append(
        &mut voided,
        &alice.device,
        alice.anchor()?,
        Op::Remove {
            member: account_member(dan.root()?),
        },
    )?;
    append(
        &mut voided,
        &bob.device,
        bob.anchor()?,
        invited(&bob, bob_root, (invite, alice.anchor()?), &text)?,
    )?;
    counted.voided = u64::from(Log::verify(&voided, &logs).is_err());

    // Forged: a log the deployment's account roots for the same row, holding a copy of the
    // invite's entry, or its own `Invite` over the same public halves.
    let (mut forged, _) = keyed(&mut entropy, &mut logs, "room", &mallory, &[])?;
    let copy = room
        .last()
        .ok_or(SealError::Malformed("an audience with no invite"))?
        .clone();
    let mut copied = forged.clone();
    copied.push(copy);
    counted.copied = u64::from(Log::verify(&copied, &logs).is_err());
    let resigned = append(
        &mut forged,
        &mallory.device,
        mallory.anchor()?,
        Op::Invite {
            key: invitation.key()?,
            recipient: invitation.holder()?.published().clone(),
        },
    )?;
    let held = Log::verify(&forged, &logs)?;
    counted.resigned =
        u64::from(!held.invited_by(&resigned, &text.key()?, text.holder()?.public(), &inviter));
    counted.forged = u64::from(
        !held.invited_by(&invite, &text.key()?, text.holder()?.public(), &inviter)
            && Log::verify(&honest, &logs)?.invited_by(
                &invite,
                &text.key()?,
                text.holder()?.public(),
                &inviter,
            ),
    );
    Ok(counted)
}

/// What the keyless seed counted: the stolen add stood before the re-anchor, was voided by it, and
/// the honest add kept.
#[derive(Default)]
struct Anchored {
    stood: u64,
    voided: u64,
    kept: u64,
}

fn stolen(seed: Digest) -> Result<Anchored, SealError> {
    let mut entropy = Entropy::new(seed);
    let mut alice = Account::with(&mut entropy, "alice", 1)?;
    let bob = Account::new(&mut entropy, "bob")?;
    let mallory = Account::new(&mut entropy, "mallory")?;
    let mut logs = Logs::default();
    for each in [&alice, &bob, &mallory] {
        logs.hold(&each.log)?;
    }
    let (bob_root, mallory_root) = (bob.root()?, mallory.root()?);
    let thief = seal::Device::new(
        &alice
            .others
            .first()
            .ok_or(SealError::Malformed("an account with no second device"))?
            .0,
    )?;
    let mut room = Vec::new();
    append(
        &mut room,
        &alice.device,
        alice.anchor()?,
        Op::Root {
            name: Name::Audience {
                table: TABLE.to_owned(),
                row: "keyless".to_owned(),
            },
            member: account_member(alice.root()?),
            public: None,
        },
    )?;
    append(
        &mut room,
        &alice.device,
        alice.anchor()?,
        Op::Add {
            member: account_member(bob_root),
            recipient: Some(bob.public),
            via: Vec::new(),
            public: None,
        },
    )?;
    append(
        &mut room,
        &thief,
        alice.anchor()?,
        Op::Add {
            member: account_member(mallory_root),
            recipient: Some(mallory.public),
            via: Vec::new(),
            public: None,
        },
    )?;
    let member = |log: &Log, root: Digest| log.members().any(|each| each == account_member(root));
    let before = Log::verify(&room, &logs)?;
    let stood = member(&before, mallory_root);
    let prev = alice
        .log
        .last()
        .ok_or(SealError::Malformed("an account with no root"))?
        .digest()?;
    let removal = Entry::signed(
        &alice.device,
        prev,
        None,
        Op::Remove {
            member: Member {
                kind: Kind::Device,
                key: thief.key(),
            },
        },
    )?;
    alice.log.push(removal);
    logs.hold(&alice.log)?;
    append(&mut room, &alice.device, alice.anchor()?, Op::Anchor)?;
    let after = Log::verify(&room, &logs)?;
    Ok(Anchored {
        stood: u64::from(stood),
        voided: u64::from(!member(&after, mallory_root)),
        kept: u64::from(member(&after, bob_root)),
    })
}

/// The offline removal seed: the remover's append unanswered, its next value seals at once, under
/// the newest ordered generation (docs/spec/sync/keys.yaml, Added).
fn offline(seed: Digest) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let gone = Account::new(&mut entropy, "member0").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    gone.held(&mut entropy, false, &mut held).map_err(fail)?;
    let (log, key) =
        audience(&mut entropy, "offline", &owner, &[&gone], &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let wrap = seal::wrap(&mut entropy, &root, &gone.published, &key).map_err(fail)?;
    let mut held_gone = KeyringsHeld::default();
    gone.held(&mut entropy, true, &mut held_gone)
        .map_err(fail)?;
    owner
        .held(&mut entropy, false, &mut held_gone)
        .map_err(fail)?;
    if let Some((_, entries)) = held.logs.iter().find(|(each, _)| *each == root) {
        held_gone.logs.push((root, entries.clone()));
    }
    held_gone.wraps.push(KeyringWrap {
        root,
        key: *key.id(),
        member: gone.root().map_err(fail)?,
        recipient: gone.public,
        bytes: encoded(&wrap, Wrap::encode),
    });
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    if !device.remove((TABLE, "offline"), "member0")? {
        return Err("the removal signed nothing".to_owned());
    }
    let sealed = device.seal((TABLE, "offline"), FIELD, &value::Value::Null.encode());
    let ordered = sealed
        .as_ref()
        .ok()
        .and_then(|envelope| seal::sealed_under(envelope).ok())
        .is_some_and(|(at, _)| at == 0);
    let mut gone_device = Sealing::load(&gone.seed, "member0", held_gone)?;
    let opened = sealed.as_ref().is_ok_and(|envelope| {
        gone_device
            .open((TABLE, "offline"), FIELD, envelope)
            .is_ok()
    });
    Ok((u64::from(sealed.is_ok() && ordered), u64::from(opened)))
}

/// What the anchored void seed held: whether a verifier holding the inviter's log before its
/// device's removal and one holding it after agree on an `Invited` anchored at either prefix, and
/// whether the fresh one refuses the one anchored past the removal, and whether a verifier that
/// read the inviter's log whole refuses one anchored past its end as forged, never waits on it.
struct Voided {
    agree: u64,
    refused: u64,
    dangling: u64,
}

/// docs/spec/sync/keys.yaml, Invited: alice's device signs an `Invite`, her other device removes
/// it, and bob's `Invited` names alice's log before or after that removal; a stale verifier,
/// holding her log before it, and a fresh one read the void at the anchor, never at their tips.
#[expect(
    clippy::too_many_lines,
    reason = "one invite's joins at each anchor, beside the one past the inviter's log"
)]
fn anchored_void(seed: Digest) -> Result<Voided, SealError> {
    let mut entropy = Entropy::new(seed);
    let alice = Account::with(&mut entropy, "alice", 1)?;
    let bob = Account::new(&mut entropy, "bob")?;
    let dan = Account::new(&mut entropy, "dan")?;
    let mut stale = Logs::default();
    for each in [&alice, &bob, &dan] {
        stale.hold(&each.log)?;
    }
    let (mut room, _) = keyed(&mut entropy, &mut stale, "voided", &alice, &[&dan])?;
    let invitation = Invitation::fresh(&mut entropy);
    let before = alice.anchor()?;
    let invite = append(
        &mut room,
        &alice.device,
        before.clone(),
        Op::Invite {
            key: invitation.key()?,
            recipient: invitation.holder()?.published().clone(),
        },
    )?;
    let (_, other) = alice
        .others
        .first()
        .ok_or(SealError::Malformed("an account with one device"))?;
    let mut removed = alice.log.clone();
    let prev = removed
        .last()
        .ok_or(SealError::Malformed("an account with no root"))?
        .digest()?;
    removed.push(Entry::signed(
        other,
        prev,
        None,
        Op::Remove {
            member: Member {
                kind: Kind::Device,
                key: alice.device.key(),
            },
        },
    )?);
    let after = Anchor {
        length: u32::try_from(removed.len()).map_err(|_| SealError::Malformed("a length"))?,
        tip: removed
            .last()
            .ok_or(SealError::Malformed("an account with no root"))?
            .digest()?,
    };
    let mut fresh = Logs::default();
    fresh.hold(&removed)?;
    for each in [&bob, &dan] {
        fresh.hold(&each.log)?;
    }
    fresh.recipients.clone_from(&stale.recipients);
    let bob_root = bob.root()?;
    let mut agree = 1;
    let mut refused = 0;
    for (inviter, removal) in [(before, false), (after.clone(), true)] {
        let mut joined = room.clone();
        append(
            &mut joined,
            &bob.device,
            bob.anchor()?,
            invited(&bob, bob_root, (invite, inviter), &invitation)?,
        )?;
        let admitted = |held: &Logs| {
            Log::verify(&joined, held).is_ok_and(|log| {
                log.members()
                    .any(|member| member == account_member(bob_root))
            })
        };
        let (old, new) = (admitted(&stale), admitted(&fresh));
        agree &= u64::from(old == new && new != removal);
        refused += u64::from(removal && !new);
    }
    let mut joined = room.clone();
    append(
        &mut joined,
        &bob.device,
        bob.anchor()?,
        invited(
            &bob,
            bob_root,
            (
                invite,
                Anchor {
                    length: after.length + 4,
                    tip: [9; 32],
                },
            ),
            &invitation,
        )?,
    )?;
    let dangling = u64::from(matches!(
        Log::verify(&joined, &fresh),
        Err(SealError::Forged(_))
    ));
    Ok(Voided {
        agree,
        refused,
        dangling,
    })
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let joined = joins([41; 32]).map_err(fail)?;
    let anchored = stolen([42; 32]).map_err(fail)?;
    let (sealed, opened) = offline([43; 32])?;
    let voided = anchored_void([44; 32]).map_err(fail)?;
    let seeds = [
        ("honest join", joined.honest * joined.escrow),
        ("phished join", joined.phished * joined.misbound),
        ("forwarded link", joined.forwarded * joined.voided),
        ("forged log", joined.forged * joined.resigned),
        ("copied invite", joined.copied),
        (
            "keyless stolen-device add",
            anchored.stood * anchored.voided * anchored.kept,
        ),
        ("offline removal", sealed),
        ("anchored invite void", voided.agree * voided.refused),
        ("dangling inviter anchor", voided.dangling),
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
        "sealer: rooms: honest {} escrow {} phished {} misbound {} forwarded {} voided {} forged {} resigned {} copied {}; keyless stood {} voided {} kept {}; offline sealed at once under the ordered generation {} opened by the removed account {}",
        joined.honest,
        joined.escrow,
        joined.phished,
        joined.misbound,
        joined.forwarded,
        joined.voided,
        joined.forged,
        joined.resigned,
        joined.copied,
        anchored.stood,
        anchored.voided,
        anchored.kept,
        sealed,
        opened,
    ));
    pass &= super::invites::run(lines)?;
    pass &= super::carried::run(lines)?;
    Ok(pass)
}
