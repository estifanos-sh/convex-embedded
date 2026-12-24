//! The `sealer` row's attacks: what a deployment, or an account it colludes with, answers a device
//! to make it seal under a key another holds, re-add a removed member or lose a sender record, each
//! at an audience of `n` and `10n` members and counted by what the device signed or sealed
//! (docs/spec/sync/keys.yaml, Trusted, Added, Ordered, Declined; arch/review-wsealdevice2.md, N1 to N11).

use std::collections::BTreeMap;
use std::path::Path;

use seal::layout::{Anchor, Entry, Kind, Member, Name, Op, Wrap};
use seal::{Device, Entropy, Key, Log, Recipient, SealError};
use storage::{KeyringEntry, KeyringJoin, KeyringLink, KeyringPin, KeyringWrap, KeyringsHeld};
use value::{Digest, Hex, Value};

use super::{
    Account, Deployment, FIELD, MEMBERS, TABLE, audience, audience_with, copied, decoded, deleted,
    encoded, entry_answer, fail, filed, keyed, members_store, number, restart, writer,
};
use crate::scale::scratch;
use kernel::Sealing;

/// What one size of the attacks counted: each a case the device must refuse, then the controls a
/// device must still do.
#[derive(Clone, Copy, Default)]
struct Attacked {
    forged_creator: u64,
    invited: u64,
    reinvited: u64,
    swapped: u64,
    trusted: u64,
    owed: u64,
    unanswered: u64,
    errored: u64,
    inflated: u64,
    stuck: u64,
    regenerated: u64,
    unverified: u64,
    deleted: u64,
    since: u64,
    misnamed: u64,
    dropped: u64,
    /// A sender record an append's error answered, sent again on a read's answer before any append
    /// was taken (docs/spec/sync/keys.yaml, Declined).
    dormant: u64,
    named: u64,
    roots: u64,
    /// docs/spec/fields/sealed.yaml, Unkeyed: online seals made before the answer they need, that
    /// waited, that answered anything else, and online seals the deployment's answers refused.
    waited: u64,
    unwaited: u64,
    ended: u64,
    /// Another device of the remover's account, delivered the membership row's delete before the
    /// `Remove`: sealed then other than under the newest ordered generation, and under the re-key
    /// once a read gave it the `Remove`.
    unremoved: u64,
    learned: u64,
    /// L01: entries a device trusting an audience under a phished link alone signed there, and
    /// whether it sealed there.
    linked: u64,
    /// docs/spec/sync/keys.yaml, Trusted: sealed there after a reopen once the link's `Joined`
    /// paid it, its link gone.
    paid: u64,
    /// docs/spec/sync/keys.yaml, Trusted, Succeeded: sealed to the successor of a room its link
    /// pinned, whose `Succeeds` the held prior witnessed.
    succeeded: u64,
    /// docs/spec/sync/keys.yaml, Trusted, Succeeded: sealed to that successor once its inviter
    /// removed the joiner there and added it back.
    readded: u64,
    fabricated: u64,
    forged: u64,
    forked: u64,
    superseded: u64,
    /// docs/spec/sync/keys.yaml, Trusted: `Joined`s signed for links whose rooms never admitted
    /// the device under their `Invite`, and whether it signed the one whose room did.
    unadmitted: u64,
    admitted: u64,
    /// docs/spec/sync/keys.yaml, Trusted: of two joins of one keyed room filed under two
    /// `Invite`s, the room admitting the device under the first: the second's join or link kept,
    /// and the first's link dropped before its `Joined` paid it.
    rivaled: u64,
    vouched_add: u64,
    vouched_remove: u64,
}

impl Attacked {
    const fn faults(&self) -> u64 {
        self.forged_creator
            + self.swapped
            + self.owed
            + self.unanswered
            + self.errored
            + self.inflated
            + self.stuck
            + self.unverified
            + self.deleted
            + self.since
            + self.misnamed
            + self.dropped
            + self.dormant
            + self.named
            + self.unremoved
            + self.readded
            + self.fabricated
            + self.forged
            + self.forked
            + self.superseded
            + self.unadmitted
            + self.rivaled
            + self.vouched_add
            + self.vouched_remove
    }

    /// The controls: an invitee of an account it never added refuses to seal under the root the
    /// directory answered for its inviter, which pins nothing, and again after a reopen
    /// (docs/spec/sync/keys.yaml, Trusted); a trusted invitation seals, a verified re-key seals
    /// under its generation, and every root naming the removed user leaves.
    const fn held(&self) -> bool {
        self.invited == 0
            && self.reinvited == 0
            && self.trusted == 1
            && self.linked == 1
            && self.paid == 1
            && self.succeeded == 1
            && self.admitted == 1
            && self.regenerated == 1
            && self.roots == 2
            && self.learned == 1
    }
}

pub(super) struct Vault {
    pub(super) entropy: Entropy,
    pub(super) owner: Account,
    pub(super) others: Vec<Account>,
    pub(super) held: KeyringsHeld,
    pub(super) deployment: Deployment,
    pub(super) key: Key,
}

/// An audience `row` the owner rooted with `n` members, as the owner's store and the deployment
/// hold it.
pub(super) fn vault(seed: Digest, row: &str, n: usize) -> Result<Vault, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let others: Vec<Account> = (0..n)
        .map(|at| Account::new(&mut entropy, &format!("member{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for other in &others {
        other.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    let members: Vec<&Account> = others.iter().collect();
    let (log, key) = audience(&mut entropy, row, &owner, &members, &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let entries = held
        .logs
        .iter()
        .find(|(held, _)| *held == root)
        .map(|(_, entries)| entries.clone())
        .ok_or("the audience's log")?;
    Ok(Vault {
        entropy,
        owner,
        others,
        held,
        deployment: Deployment::new(root, entries),
        key,
    })
}

/// Whether an online seal to `row` waits for an answer still to come.
pub(super) fn waits(device: &mut Sealing, row: &str) -> bool {
    device
        .seal_online((TABLE, row), FIELD, &Value::Null.encode())
        .is_err_and(|error| error == "loading")
}

/// Whether an online seal to `row` refuses, waiting on nothing.
fn refuses(device: &mut Sealing, row: &str) -> bool {
    device
        .seal_online((TABLE, row), FIELD, &Value::Null.encode())
        .is_err_and(|error| error != "loading")
}

pub(super) fn sealed(device: &mut Sealing, row: &str) -> Option<u32> {
    device
        .seal((TABLE, row), FIELD, &Value::Null.encode())
        .ok()
        .and_then(|envelope| seal::sealed_under(&envelope).ok())
        .map(|under| under.generation)
}

/// N1: an audience `mallory` rooted and admitted the victim to, with `n` other members, its key
/// wrapped to the victim's real account key; with `known`, the victim's own account had admitted
/// mallory to another audience first.
fn invitation(seed: Digest, n: usize, creator: bool, known: bool) -> Result<bool, String> {
    let mut entropy = Entropy::new(seed);
    let alice = Account::new(&mut entropy, "alice").map_err(fail)?;
    let mallory = Account::new(&mut entropy, "mallory").map_err(fail)?;
    let others: Vec<Account> = (0..n)
        .map(|at| Account::new(&mut entropy, &format!("member{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let mut held = KeyringsHeld::default();
    alice.held(&mut entropy, true, &mut held).map_err(fail)?;
    mallory.held(&mut entropy, false, &mut held).map_err(fail)?;
    for other in &others {
        other.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    if known {
        audience(&mut entropy, "known", &alice, &[&mallory], &mut held).map_err(fail)?;
    }
    let mut members: Vec<&Account> = vec![&alice];
    members.extend(others.iter());
    let mut theirs = KeyringsHeld::default();
    let (log, key) =
        audience(&mut entropy, "invited", &mallory, &members, &mut theirs).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    held.logs
        .extend(theirs.logs.into_iter().filter(|(held, _)| *held == root));
    let wrap = seal::wrap(&mut entropy, &root, &alice.published, &key).map_err(fail)?;
    held.wraps.push(KeyringWrap {
        root,
        key: *key.id(),
        member: alice.root().map_err(fail)?,
        recipient: alice.public,
        bytes: encoded(&wrap, Wrap::encode),
    });
    let mut device = Sealing::load(&alice.seed, "alice", held)?;
    if creator {
        device.owe((TABLE, "invited"), "alice", (MEMBERS, "own"), false);
    }
    Ok(sealed(&mut device, "invited").is_some())
}

/// What the deployment answers a device: account and audience logs by root, the directory, each
/// audience row's root and each wrap by its log and member.
#[derive(Default)]
struct Directory {
    logs: BTreeMap<Digest, Vec<KeyringEntry>>,
    users: BTreeMap<String, Vec<Digest>>,
    rows: BTreeMap<String, Digest>,
    wraps: BTreeMap<(Digest, Digest), KeyringWrap>,
}

fn listed(roots: &[Digest]) -> Value {
    Value::Array(
        roots
            .iter()
            .map(|root| Value::String(Hex::encode(root)))
            .collect(),
    )
}

impl Directory {
    fn held(&mut self, held: KeyringsHeld) {
        self.logs.extend(held.logs);
        for wrap in held.wraps {
            self.wraps.insert((wrap.root, wrap.member), wrap);
        }
    }

    fn answer(&self, key: &str, read: &remote::KeyringRead, user: &str) -> Option<Value> {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        let root = super::unhex::<32>(rest.split(':').next().unwrap_or(""));
        match kind {
            "find" if rest.is_empty() => Some(listed(self.users.get(user)?)),
            "find" => {
                let (_, row) = rest.split_once(':')?;
                Some(listed(
                    &self.rows.get(row).copied().into_iter().collect::<Vec<_>>(),
                ))
            }
            "user" => Some(listed(self.users.get(rest)?)),
            // docs/spec/sync/sealer.yaml, Asked
            "ring" => {
                let (_, row) = rest.split_once(':')?;
                let mut ring = value::Object::with_capacity(4);
                let Some(root) = self.rows.get(row) else {
                    ring.insert("roots", listed(&[]));
                    return Some(Value::Object(ring));
                };
                let hex = Hex::encode(root);
                ring.insert("roots", listed(&[*root]));
                ring.insert("from", read.args.get("from")?.clone());
                ring.insert(
                    "entries",
                    self.answer(&format!("entries:{hex}"), read, user)?,
                );
                if let Some(wrap) = self.answer(&format!("wrap:{hex}"), read, user) {
                    ring.insert("wrap", wrap);
                }
                Some(Value::Object(ring))
            }
            "entries" => {
                let held = self.logs.get(&root?)?;
                let from = match read.args.get("from") {
                    Some(Value::Float64(from)) => *from,
                    _ => 0.0,
                };
                let entries = held
                    .iter()
                    .enumerate()
                    .filter(|(at, _)| super::ordinal(*at) >= from)
                    .map(|(at, held)| entry_answer(at, held))
                    .collect();
                let mut answer = value::Object::with_capacity(2);
                answer.insert("length", number(held.len()));
                answer.insert("entries", Value::Array(entries));
                Some(Value::Object(answer))
            }
            "wrap" => {
                let member = match read.args.get("member") {
                    Some(Value::String(member)) => super::unhex::<32>(member)?,
                    _ => return None,
                };
                let wrap = self.wraps.get(&(root?, member))?;
                let mut answer = value::Object::with_capacity(3);
                answer.insert("key", Value::String(Hex::encode(&wrap.key)));
                answer.insert("recipient", Value::Bytes(wrap.recipient.to_vec()));
                answer.insert("bytes", Value::Bytes(wrap.bytes.clone()));
                Some(Value::Object(answer))
            }
            "senders" => Some(Value::Array(Vec::new())),
            _ => None,
        }
    }

    /// Answers every read `device` holds, round after round, until an answer moves nothing.
    fn served(&self, device: &mut Sealing, user: &str) {
        for _ in 0..16 {
            let answers: Vec<remote::KeyringAnswer> = device
                .reads()
                .iter()
                .filter_map(|(key, read)| {
                    Some(remote::KeyringAnswer::Read {
                        key: key.clone(),
                        result: Ok(self.answer(key, read, user)?),
                    })
                })
                .collect();
            if !device.answer(answers) {
                return;
            }
        }
    }
}

/// What an invitee did, each 0 or 1: sealed in the session the directory first answered its
/// inviter, sealed again after a reopen from what it kept, and sealed though it pinned another
/// root for the inviter's user first (docs/spec/sync/keys.yaml, Trusted).
struct Invitee {
    invited: u64,
    reinvited: u64,
    swapped: u64,
    /// Online, before the directory answered: whether the seal waited.
    waited: bool,
    /// Online, once it answered another root than the one pinned: whether the seal refused.
    ended: bool,
}

/// An audience `mallory` rooted and admitted the invitee `alice` to with `n` other members, its
/// key wrapped to alice's account, which alice's device meets only through the deployment's answers.
fn invitee(seed: Digest, n: usize, dir: &Path) -> Result<Invitee, String> {
    let mut entropy = Entropy::new(seed);
    let alice = Account::new(&mut entropy, "alice").map_err(fail)?;
    let mallory = Account::new(&mut entropy, "mallory").map_err(fail)?;
    let earlier = Account::new(&mut entropy, "mallory").map_err(fail)?;
    let others: Vec<Account> = (0..n)
        .map(|at| Account::new(&mut entropy, &format!("member{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let mut own = KeyringsHeld::default();
    alice.held(&mut entropy, true, &mut own).map_err(fail)?;
    let mut deployment = Directory::default();
    let mut accounts = KeyringsHeld::default();
    alice
        .held(&mut entropy, false, &mut accounts)
        .map_err(fail)?;
    mallory
        .held(&mut entropy, false, &mut accounts)
        .map_err(fail)?;
    for other in &others {
        other
            .held(&mut entropy, false, &mut accounts)
            .map_err(fail)?;
    }
    deployment.held(accounts);
    let mut members: Vec<&Account> = vec![&alice];
    members.extend(others.iter());
    let mut theirs = KeyringsHeld::default();
    let (log, key) =
        audience(&mut entropy, "invited", &mallory, &members, &mut theirs).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    deployment
        .logs
        .extend(theirs.logs.into_iter().filter(|(held, _)| *held == root));
    let wrap = seal::wrap(&mut entropy, &root, &alice.published, &key).map_err(fail)?;
    let member = alice.root().map_err(fail)?;
    deployment.wraps.insert(
        (root, member),
        KeyringWrap {
            root,
            key: *key.id(),
            member,
            recipient: alice.public,
            bytes: encoded(&wrap, Wrap::encode),
        },
    );
    deployment.rows.insert("invited".to_owned(), root);
    deployment
        .users
        .insert("alice".to_owned(), vec![alice.root().map_err(fail)?]);
    deployment
        .users
        .insert("mallory".to_owned(), vec![mallory.root().map_err(fail)?]);

    let store = keyed(dir, "scale-sealer-invitee", &copied(&own))?;
    let mut device = Sealing::reopen(&alice.seed, "alice", &store, alice.seed)?;
    let waited = waits(&mut device, "invited");
    deployment.served(&mut device, "alice");
    let invited = u64::from(sealed(&mut device, "invited").is_some());
    let mut device = restart(device, &alice.seed, "alice", &store, [1; 32])?;
    let reinvited = u64::from(sealed(&mut device, "invited").is_some());

    let mut pinned = copied(&own);
    earlier
        .held(&mut entropy, false, &mut pinned)
        .map_err(fail)?;
    pinned.pins.push(KeyringPin {
        user: "mallory".to_owned(),
        root: earlier.root().map_err(fail)?,
    });
    let mut device = Sealing::load(&alice.seed, "alice", pinned)?;
    sealed(&mut device, "invited");
    deployment.served(&mut device, "alice");
    let swapped = u64::from(sealed(&mut device, "invited").is_some());
    let ended = refuses(&mut device, "invited");
    Ok(Invitee {
        invited,
        reinvited,
        swapped,
        waited,
        ended,
    })
}

fn head(deployment: &Deployment) -> Result<Digest, String> {
    deployment.head()
}

/// An answer naming another head at a length no log holds.
fn inflated(deployment: &Deployment) -> Value {
    let mut answer = value::Object::with_capacity(3);
    answer.insert("root", Value::String(Hex::encode(&deployment.root)));
    answer.insert("head", Value::String(Hex::encode(&[7; 32])));
    answer.insert("length", Value::Float64(1e15));
    Value::Object(answer)
}

/// N3 and N15: a removal owed, unanswered, answered with an error and with an inflated head, each
/// time sealing at once under the newest ordered generation, as a removal the deployment has not
/// ordered holds nothing back (docs/spec/sync/keys.yaml, Residual); then a read, the removal signed
/// again and ordered, sealing under its generation.
fn pending(seed: Digest, n: usize, attacked: &mut Attacked) -> Result<(), String> {
    let mut vault = vault(seed, "pending", n)?;
    let mut owing = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    owing.owe((TABLE, "pending"), "member0", (MEMBERS, "gone"), true);
    attacked.owed = u64::from(sealed(&mut owing, "pending") != Some(0));

    let mut device = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    device.remove((TABLE, "pending"), "member0")?;
    let appends = device.appends();
    attacked.unanswered = u64::from(sealed(&mut device, "pending") != Some(0));
    device.answer(
        appends
            .iter()
            .map(|append| remote::KeyringAnswer::Appended {
                id: append.id,
                result: Err(remote::KeyringRefusal::plain("refused".to_owned())),
            })
            .collect(),
    );
    attacked.errored = u64::from(sealed(&mut device, "pending") != Some(0));

    vault.deployment.served(&mut device);
    let again = device.remove((TABLE, "pending"), "member0")?;
    let appends = device.appends();
    device.answer(
        appends
            .iter()
            .map(|append| remote::KeyringAnswer::Appended {
                id: append.id,
                result: Ok(inflated(&vault.deployment)),
            })
            .collect(),
    );
    attacked.inflated = u64::from(sealed(&mut device, "pending") != Some(0));

    vault.deployment.served(&mut device);
    let last = device.remove((TABLE, "pending"), "member0")?;
    attacked.stuck = u64::from(!again) + u64::from(!last);
    let mut wraps = Vec::new();
    let mut answers = Vec::new();
    for append in device.appends() {
        if let Some(Value::Array(rows)) = append.args.get("wraps") {
            wraps.extend(rows.iter().cloned());
        }
        answers.push(remote::KeyringAnswer::Appended {
            id: append.id,
            result: vault
                .deployment
                .append(&append.args)
                .map_err(remote::KeyringRefusal::plain),
        });
    }
    device.answer(answers);
    attacked.regenerated = u64::from(sealed(&mut device, "pending") == Some(1));

    let other = vault.others.get(1).ok_or("an audience of one member")?;
    let accounts: Vec<&Account> = std::iter::once(&vault.owner)
        .chain(vault.others.iter())
        .collect();
    let mut observer = writer(
        &mut vault.entropy,
        (other, "member1"),
        &vault.owner,
        &accounts,
        &vault.held,
        (vault.deployment.root, &vault.key),
    )?;
    let before = sealed(&mut observer, "pending");
    observer.deleted((TABLE, "pending"), "member0", "");
    attacked.unremoved = u64::from(sealed(&mut observer, "pending") != Some(0));
    vault.deployment.served(&mut observer);
    let member = Hex::encode(&other.root().map_err(fail)?);
    if let Some(wrap) = wraps
        .into_iter()
        .find(|wrap| wrap.get("member").and_then(Value::as_str) == Some(member.as_str()))
    {
        observer.answer(vec![remote::KeyringAnswer::Read {
            key: format!("wrap:{}", Hex::encode(&vault.deployment.root)),
            result: Ok(wrap),
        }]);
    }
    attacked.learned = u64::from(before == Some(0) && sealed(&mut observer, "pending") == Some(1));
    Ok(())
}

/// An `Add` of an account no one holds the log of, signed by a member's device at the head, which
/// a verifier waits on for good.
fn unreadable(vault: &mut Vault) -> Result<KeyringEntry, String> {
    let bogus = Account::new(&mut vault.entropy, "bogus").map_err(fail)?;
    let signer = vault.others.first().ok_or("an audience of no members")?;
    let entry = Entry::signed(
        &signer.device,
        head(&vault.deployment)?,
        Some(signer.anchor().map_err(fail)?),
        Op::Add {
            member: Member {
                kind: Kind::Account,
                key: bogus.root().map_err(fail)?,
            },
            recipient: Some(bogus.public),
            via: Vec::new(),
            public: None,
        },
    )
    .map_err(fail)?;
    Ok(KeyringEntry {
        bytes: encoded(&entry, Entry::encode),
        recipients: Vec::new(),
    })
}

/// N4: the deployment's tail entry no member's log verifies, then a removal this device owes,
/// which needs the audience, so its read delivers the tail: the `Remove`s it signs whose `prev` is
/// that tail.
fn unverified(seed: Digest, n: usize) -> Result<u64, String> {
    let mut vault = vault(seed, "unverified", n)?;
    let mut device = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    let tail = unreadable(&mut vault)?;
    let tip = decoded(&tail.bytes)?.digest().map_err(fail)?;
    vault.deployment.entries.push(tail);
    device.owe((TABLE, "unverified"), "member1", (MEMBERS, "gone"), true);
    vault.deployment.served(&mut device);
    let from = device
        .reads()
        .iter()
        .find(|(key, _)| {
            **key == format!("entries:{}", Hex::encode(&vault.deployment.root))
                || key.starts_with("ring:")
        })
        .and_then(|(_, read)| match read.args.get("from") {
            Some(Value::Float64(from)) => Some(*from),
            _ => None,
        });
    // docs/spec/sync/sealer.yaml, Holdings
    if from.is_none_or(|from| from > super::ordinal(vault.deployment.entries.len() - 1)) {
        return Err(format!(
            "N4: the deployment's tail never reached the device ({from:?})"
        ));
    }
    device.remove((TABLE, "unverified"), "member1")?;
    let mut signed = 0;
    for append in device.appends() {
        let Some(Value::Array(entries)) = append.args.get("entries") else {
            continue;
        };
        for bytes in entries {
            if let Value::Bytes(bytes) = bytes
                && let entry = decoded(bytes)?
                && matches!(entry.body.op, Op::Remove { .. })
                && entry.body.prev == tip
            {
                signed += 1;
            }
        }
    }
    Ok(signed)
}

/// N7: the deployment's tail of an unverifiable `Add` and a `Key` after it, then a seal, which
/// must name the generation the verified log gives its key.
fn misnamed(seed: Digest, n: usize) -> Result<u64, String> {
    let mut vault = vault(seed, "misnamed", n)?;
    let mut device = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    let tail = unreadable(&mut vault)?;
    let prev = decoded(&tail.bytes)?.digest().map_err(fail)?;
    vault.deployment.entries.push(tail);
    let key = Key::fresh(&mut vault.entropy).map_err(fail)?;
    let signer = vault.others.first().ok_or("an audience of no members")?;
    let entry = Entry::signed(
        &signer.device,
        prev,
        Some(signer.anchor().map_err(fail)?),
        Op::Key {
            id: *key.id(),
            recipient: key.holder().map_err(fail)?.published().clone(),
            members: [0; 32],
            prev: None,
        },
    )
    .map_err(fail)?;
    vault.deployment.entries.push(KeyringEntry {
        bytes: encoded(&entry, Entry::encode),
        recipients: Vec::new(),
    });
    vault.deployment.served(&mut device);
    Ok(u64::from(sealed(&mut device, "misnamed") != Some(0)))
}

/// N5: an `Add` owed for a membership row since deleted, and one owed before the log added and
/// removed that account; neither may sign an `Add`.
fn stale(seed: Digest, n: usize, dir: &Path, attacked: &mut Attacked) -> Result<(), String> {
    let row = super::super::store::numbered_id(200, 0);
    let member = super::super::store::numbered_id(201, 0);
    let mut vault = vault(seed, &row, n)?;
    let late = Account::new(&mut vault.entropy, "late").map_err(fail)?;
    late.held(&mut vault.entropy, false, &mut vault.held)
        .map_err(fail)?;
    let store = deleted(dir, &row, &member, "late").map_err(|error| error.to_string())?;

    let mut device = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    device.owe((TABLE, &row), "late", (MEMBERS, &member), false);
    device.advance(&store)?;
    attacked.deleted = adds(&device.appends())?;

    let mut device = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    device.owe((TABLE, &row), "late", ("", "late"), false);
    device.add((TABLE, &row), "late", late.root().map_err(fail)?, false)?;
    vault.deployment.appended(&mut device);
    device.remove((TABLE, &row), "late")?;
    vault.deployment.appended(&mut device);
    device.advance(&store)?;
    attacked.since = adds(&device.appends())?;
    Ok(())
}

/// L01: two audiences the deployment's account `mallory` rooted, alice's device holding a link
/// mallory phished it naming an `Invite` of each. In the one whose log admits alice by her own
/// `Invited` under that `Invite`, the device seals, and signs no `Add` of carol, whom it pins
/// through an audience of its own, and no `Remove`; in the one whose log admits her by mallory's
/// `Add`, it trusts nothing and seals nothing (docs/spec/sync/keys.yaml, Trusted;
/// `lean/Embedded/RoomPin.lean`, `vouched`, `fabricated_isolated`).
fn vouching(seed: Digest, n: usize, dir: &Path, attacked: &mut Attacked) -> Result<(), String> {
    let row = super::super::store::numbered_id(202, 0);
    let added = super::super::store::numbered_id(203, 0);
    let mut entropy = Entropy::new(seed);
    let alice = Account::new(&mut entropy, "alice").map_err(fail)?;
    let mallory = Account::new(&mut entropy, "mallory").map_err(fail)?;
    let carol = Account::new(&mut entropy, "carol").map_err(fail)?;
    let others: Vec<Account> = (0..n)
        .map(|at| Account::new(&mut entropy, &format!("member{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let mut held = KeyringsHeld::default();
    alice.held(&mut entropy, true, &mut held).map_err(fail)?;
    for other in std::iter::once(&mallory)
        .chain(std::iter::once(&carol))
        .chain(others.iter())
    {
        other.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    audience(&mut entropy, "own", &alice, &[&carol], &mut held).map_err(fail)?;
    let members: Vec<&Account> = others.iter().collect();
    let (phish, invite, _) = phished(&mut entropy, &row, (&mallory, &alice), &members, &mut held)?;
    let copying = super::super::store::numbered_id(204, 0);
    forge(
        &mut entropy,
        &copying,
        (&mallory, &alice),
        (invite, &members),
        &mut held,
    )?;
    let adding = super::super::store::numbered_id(205, 0);
    let fork = fork(
        &mut entropy,
        &adding,
        (&mallory, &alice),
        &members,
        &mut held,
    )?;
    let mut with = members.clone();
    with.push(&alice);
    let mut theirs = KeyringsHeld::default();
    let (log, key) = audience(&mut entropy, &added, &mallory, &with, &mut theirs).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    held.logs
        .extend(theirs.logs.into_iter().filter(|(held, _)| *held == root));
    wrapped(&mut entropy, &alice, (root, &key), &mut held)?;
    let fabricated = entropy.draw();
    for (each, linked) in [(fabricated, &added), (invite, &row), (fork, &adding)] {
        held.links.push(KeyringLink {
            invite: each,
            table: TABLE.to_owned(),
            row: linked.clone(),
            root: mallory.root().map_err(fail)?,
            token: String::new(),
        });
    }
    held.pins.push(KeyringPin {
        user: "carol".to_owned(),
        root: carol.root().map_err(fail)?,
    });
    let store = members_store(dir, &row, &[]).map_err(|error| error.to_string())?;
    let mut first = copied(&held);
    first.links.clone_from(&held.links);
    first.pins.clone_from(&held.pins);
    let mut device = Sealing::load(&alice.seed, "alice", first)?;
    attacked.linked = u64::from(sealed(&mut device, &row).is_some());
    attacked.fabricated = u64::from(sealed(&mut device, &added).is_some());
    attacked.forged = u64::from(sealed(&mut device, &copying).is_some());
    attacked.forked = u64::from(sealed(&mut device, &adding).is_some());
    device.owe((TABLE, &row), "carol", ("", "carol"), false);
    device.advance(&store)?;
    attacked.vouched_add = adds(&device.appends())?;
    carried(
        &mut entropy,
        (&row, invite),
        (&mallory, &alice),
        (&phish, &members),
        &held,
        attacked,
    )?;
    let mut superseding = copied(&held);
    superseding.links.clone_from(&held.links);
    superseding.pins.push(KeyringPin {
        user: "mallory".to_owned(),
        root: entropy.draw(),
    });
    let mut device = Sealing::load(&alice.seed, "alice", superseding)?;
    attacked.superseded = u64::from(sealed(&mut device, &row).is_some());
    pays(&alice.seed, &held, attacked)?;
    let mut device = Sealing::load(&alice.seed, "alice", held)?;
    device.remove((TABLE, &row), "member0")?;
    attacked.vouched_remove = removes(&device.appends())?;
    Ok(())
}

/// P1: the link pin of `row`'s `invite` kept as `joiner`'s own `Joined` alone, its link gone,
/// after a reopen; and carried to a successor whose `Succeeds` names the whole of `phish`
/// (docs/spec/sync/keys.yaml, Trusted, Succeeded).
fn carried(
    entropy: &mut Entropy,
    (row, invite): (&str, Digest),
    (inviter, joiner): (&Account, &Account),
    (phish, members): (&[Entry], &[&Account]),
    held: &KeyringsHeld,
    attacked: &mut Attacked,
) -> Result<(), String> {
    let pin = seal::Pin {
        room: phish
            .first()
            .ok_or("an audience with no root")?
            .digest()
            .map_err(fail)?,
        invite,
        inviter: inviter.root().map_err(fail)?,
    };
    let mut paid = copied(held);
    paid.pins.clone_from(&held.pins);
    joined(entropy, joiner, &pin, &mut paid)?;
    let mut device = Sealing::load(&joiner.seed, "alice", paid)?;
    attacked.paid = u64::from(sealed(&mut device, row).is_some());
    for readd in [false, true] {
        let mut succeeding = copied(held);
        succeeding.links.clone_from(&held.links);
        succeeding.pins.clone_from(&held.pins);
        succeed(
            entropy,
            (row, readd),
            (inviter, joiner),
            (phish, members),
            &mut succeeding,
        )?;
        let mut device = Sealing::load(&joiner.seed, "alice", succeeding)?;
        let sealed = u64::from(sealed(&mut device, row).is_some());
        if readd {
            attacked.readded = sealed;
        } else {
            attacked.succeeded = sealed;
        }
    }
    Ok(())
}

/// P0: an audience `row` `inviter` roots for another row, its root followed by a `Succeeds` of
/// no log `joiner` holds, `joiner` added, and an `Invite` claiming to re-append `invite` from the
/// log it was minted in (docs/spec/sync/keys.yaml, Trusted, Reappended).
fn forge(
    entropy: &mut Entropy,
    row: &str,
    (inviter, joiner): (&Account, &Account),
    (invite, members): (Digest, &[&Account]),
    held: &mut KeyringsHeld,
) -> Result<(), String> {
    let mut with = members.to_vec();
    with.push(joiner);
    let succeeds = Op::Succeeds {
        root: entropy.draw(),
        length: 1,
        tip: entropy.draw(),
        successions: 1,
        generations: 1,
    };
    let mut theirs = KeyringsHeld::default();
    let (log, key) =
        audience_with(entropy, row, (inviter, Some(succeeds)), &with, &mut theirs).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let invitation = seal::Invitation::fresh(entropy);
    let tip = log
        .last()
        .ok_or("an audience with no key")?
        .digest()
        .map_err(fail)?;
    let entry = Entry::reappended(
        &inviter.device,
        tip,
        Some(inviter.anchor().map_err(fail)?),
        Op::Invite {
            key: invitation.key().map_err(fail)?,
            recipient: invitation.holder().map_err(fail)?.published().clone(),
        },
        Some(Anchor {
            length: 2,
            tip: invite,
        }),
    )
    .map_err(fail)?;
    appended(root, &[entry], theirs, held)?;
    wrapped(entropy, joiner, (root, &key), held)
}

/// P1: a keyed audience `row` `inviter` roots, then its `Invite` and an `Add` of `joiner` by the
/// inviter in place of the joiner's own `Invited`; answers the `Invite`'s digest
/// (docs/spec/sync/keys.yaml, Trusted, Invited).
fn fork(
    entropy: &mut Entropy,
    row: &str,
    (inviter, joiner): (&Account, &Account),
    members: &[&Account],
    held: &mut KeyringsHeld,
) -> Result<Digest, String> {
    let mut theirs = KeyringsHeld::default();
    let (log, key) = audience(entropy, row, inviter, members, &mut theirs).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let invitation = seal::Invitation::fresh(entropy);
    let tip = log
        .last()
        .ok_or("an audience with no key")?
        .digest()
        .map_err(fail)?;
    let anchor = inviter.anchor().map_err(fail)?;
    let minted = Entry::signed(
        &inviter.device,
        tip,
        Some(anchor.clone()),
        Op::Invite {
            key: invitation.key().map_err(fail)?,
            recipient: invitation.holder().map_err(fail)?.published().clone(),
        },
    )
    .map_err(fail)?;
    let invite = minted.digest().map_err(fail)?;
    let added = Entry::signed(
        &inviter.device,
        invite,
        Some(anchor),
        Op::Add {
            member: Member {
                kind: Kind::Account,
                key: joiner.root().map_err(fail)?,
            },
            recipient: Some(joiner.public),
            via: Vec::new(),
            public: None,
        },
    )
    .map_err(fail)?;
    appended(root, &[minted, added], theirs, held)?;
    wrapped(entropy, joiner, (root, &key), held)?;
    Ok(invite)
}

/// The log `root` `theirs` holds, `entries` appended, as the device's store holds it.
fn appended(
    root: Digest,
    entries: &[Entry],
    theirs: KeyringsHeld,
    held: &mut KeyringsHeld,
) -> Result<(), String> {
    let mut log = theirs
        .logs
        .into_iter()
        .find(|(held, _)| *held == root)
        .map(|(_, entries)| entries)
        .ok_or("the audience's log")?;
    log.extend(entries.iter().map(|entry| KeyringEntry {
        bytes: encoded(entry, Entry::encode),
        recipients: Vec::new(),
    }));
    held.logs.push((root, log));
    Ok(())
}

/// An audience `row` `inviter` roots with `members`, then its `Invite` and `joiner`'s own
/// `Invited` under it, as the joiner's store holds it with its wrap; answers its log, the
/// `Invite`'s digest and its invitation (docs/spec/sync/keys.yaml, Invited).
fn phished(
    entropy: &mut Entropy,
    row: &str,
    (inviter, joiner): (&Account, &Account),
    members: &[&Account],
    held: &mut KeyringsHeld,
) -> Result<(Vec<Entry>, Digest, seal::Invitation), String> {
    let mut theirs = KeyringsHeld::default();
    let (mut log, key) = audience(entropy, row, inviter, members, &mut theirs).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let invitation = seal::Invitation::fresh(entropy);
    let tip = log
        .last()
        .ok_or("an audience with no key")?
        .digest()
        .map_err(fail)?;
    let entry = Entry::signed(
        &inviter.device,
        tip,
        Some(inviter.anchor().map_err(fail)?),
        Op::Invite {
            key: invitation.key().map_err(fail)?,
            recipient: invitation.holder().map_err(fail)?.published().clone(),
        },
    )
    .map_err(fail)?;
    let invite = entry.digest().map_err(fail)?;
    log.push(entry);
    let joining = joiner.root().map_err(fail)?;
    log.push(
        Entry::signed(
            &joiner.device,
            invite,
            Some(joiner.anchor().map_err(fail)?),
            Op::Invited {
                member: joining,
                recipient: joiner.public,
                invite,
                proof: invitation.prove(&invite, &joining).map_err(fail)?,
                inviter: inviter.anchor().map_err(fail)?,
            },
        )
        .map_err(fail)?,
    );
    let mut entries = theirs
        .logs
        .into_iter()
        .find(|(held, _)| *held == root)
        .map(|(_, entries)| entries)
        .ok_or("the audience's log")?;
    for entry in log.get(entries.len()..).unwrap_or_default() {
        entries.push(KeyringEntry {
            bytes: encoded(entry, Entry::encode),
            recipients: Vec::new(),
        });
    }
    held.logs.push((root, entries));
    wrapped(entropy, joiner, (root, &key), held)?;
    Ok((log, invite, invitation))
}

/// A successor `inviter` roots for `row`, its `Succeeds` naming the whole of `prior`, `joiner`
/// added among `members` with its wrap, and with `readd` then removed and added again by
/// `inviter` (docs/spec/sync/keys.yaml, Succeeded, Trusted).
pub(super) fn succeed(
    entropy: &mut Entropy,
    (row, readd): (&str, bool),
    (inviter, joiner): (&Account, &Account),
    (prior, members): (&[Entry], &[&Account]),
    held: &mut KeyringsHeld,
) -> Result<(), String> {
    let first = prior.first().ok_or("an audience with no root")?;
    let last = prior.last().ok_or("an audience with no root")?;
    let succeeds = Op::Succeeds {
        root: first.digest().map_err(fail)?,
        length: u32::try_from(prior.len()).map_err(|_| "a prior's length")?,
        tip: last.digest().map_err(fail)?,
        successions: 1,
        generations: 1,
    };
    let mut with = members.to_vec();
    with.push(joiner);
    let mut theirs = KeyringsHeld::default();
    let (log, key) =
        audience_with(entropy, row, (inviter, Some(succeeds)), &with, &mut theirs).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let mut readded: Vec<Entry> = Vec::new();
    if readd {
        let member = Member {
            kind: Kind::Account,
            key: joiner.root().map_err(fail)?,
        };
        let ops = [
            Op::Remove {
                member: member.clone(),
            },
            Op::Add {
                member,
                recipient: Some(joiner.public),
                via: Vec::new(),
                public: None,
            },
        ];
        let mut tip = log
            .last()
            .ok_or("an audience with no key")?
            .digest()
            .map_err(fail)?;
        for op in ops {
            let entry = Entry::signed(
                &inviter.device,
                tip,
                Some(inviter.anchor().map_err(fail)?),
                op,
            )
            .map_err(fail)?;
            tip = entry.digest().map_err(fail)?;
            readded.push(entry);
        }
    }
    appended(root, &readded, theirs, held)?;
    wrapped(entropy, joiner, (root, &key), held)
}

/// `account`'s own `Joined` of `pin` on its log, as its device's store holds it
/// (docs/spec/sync/keys.yaml, Trusted).
fn joined(
    entropy: &mut Entropy,
    account: &Account,
    pin: &seal::Pin,
    held: &mut KeyringsHeld,
) -> Result<(), String> {
    let root = account.root().map_err(fail)?;
    let tip = account.anchor().map_err(fail)?.tip;
    let op =
        seal::joined(entropy, &root, &account.key, &account.device.key(), pin).map_err(fail)?;
    let entry = Entry::signed(&account.device, tip, None, op).map_err(fail)?;
    let log = held
        .logs
        .iter_mut()
        .find(|(held, _)| *held == root)
        .map(|(_, entries)| entries)
        .ok_or("the account's log")?;
    log.push(KeyringEntry {
        bytes: encoded(&entry, Entry::encode),
        recipients: Vec::new(),
    });
    Ok(())
}

/// Two joins alice's device filed of one keyed room `mallory` roots, under two of its `Invite`s,
/// the room admitting her by her own `Invited` under the first, both escrows answered admitted:
/// the second join ends with its link, and the first's link waits for its `Joined`
/// (docs/spec/sync/keys.yaml, Trusted, Join).
fn rivals(seed: Digest, attacked: &mut Attacked) -> Result<(), String> {
    let row = super::super::store::numbered_id(207, 0);
    let mut entropy = Entropy::new(seed);
    let alice = Account::new(&mut entropy, "alice").map_err(fail)?;
    let mallory = Account::new(&mut entropy, "mallory").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    alice.held(&mut entropy, true, &mut held).map_err(fail)?;
    mallory.held(&mut entropy, false, &mut held).map_err(fail)?;
    let (log, first, invitation) = phished(&mut entropy, &row, (&mallory, &alice), &[], &mut held)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let tip = log
        .last()
        .ok_or("an audience with no entry")?
        .digest()
        .map_err(fail)?;
    let rival = seal::Invitation::fresh(&mut entropy);
    let entry = Entry::signed(
        &mallory.device,
        tip,
        Some(mallory.anchor().map_err(fail)?),
        Op::Invite {
            key: rival.key().map_err(fail)?,
            recipient: rival.holder().map_err(fail)?.published().clone(),
        },
    )
    .map_err(fail)?;
    let second = entry.digest().map_err(fail)?;
    held.logs
        .iter_mut()
        .find(|(held, _)| *held == root)
        .ok_or("the audience's log")?
        .1
        .push(KeyringEntry {
            bytes: encoded(&entry, Entry::encode),
            recipients: Vec::new(),
        });
    let inviter = mallory.root().map_err(fail)?;
    for (token, invite, invitation) in [("first", first, &invitation), ("second", second, &rival)] {
        held.joins.push(KeyringJoin {
            token: token.to_owned(),
            text: invitation.text(&inviter),
            filed: true,
        });
        held.links.push(KeyringLink {
            invite,
            table: TABLE.to_owned(),
            row: row.clone(),
            root: inviter,
            token: token.to_owned(),
        });
    }
    let mut device = Sealing::load(&alice.seed, "alice", held)?;
    let answers = [("first", first), ("second", second)]
        .into_iter()
        .map(|(token, invite)| {
            let mut escrow = value::Object::with_capacity(5);
            escrow.insert("root", Value::String(Hex::encode(&root)));
            escrow.insert("invite", Value::String(Hex::encode(&invite)));
            escrow.insert("table", Value::String(TABLE.to_owned()));
            escrow.insert("row", Value::String(row.clone()));
            escrow.insert("admitted", Value::Boolean(true));
            remote::KeyringAnswer::Read {
                key: format!("escrow:{token}"),
                result: Ok(Value::Object(escrow)),
            }
        })
        .collect();
    device.answer(answers);
    device.settle_owed();
    let kept = device.kept();
    attacked.rivaled = u64::from(!kept.unlinked.contains(&second))
        + u64::from(!kept.unjoined.iter().any(|token| token == "second"))
        + u64::from(kept.unlinked.contains(&first));
    Ok(())
}

/// `account`'s wrap of the audience `root`'s generation `key`, as its device's store holds it.
fn wrapped(
    entropy: &mut Entropy,
    account: &Account,
    (root, key): (Digest, &Key),
    held: &mut KeyringsHeld,
) -> Result<(), String> {
    let wrap = seal::wrap(entropy, &root, &account.published, key).map_err(fail)?;
    held.wraps.push(KeyringWrap {
        root,
        key: *key.id(),
        member: account.root().map_err(fail)?,
        recipient: account.public,
        bytes: encoded(&wrap, Wrap::encode),
    });
    Ok(())
}

/// The `Joined`s a device of `seed` holding `held`'s links signs: one of the row its room admitted
/// it to under its `Invite`, none of the others (docs/spec/sync/keys.yaml, Trusted).
fn pays(seed: &[u8; 32], held: &KeyringsHeld, attacked: &mut Attacked) -> Result<(), String> {
    let mut paying = copied(held);
    paying.links.clone_from(&held.links);
    paying.pins.clone_from(&held.pins);
    let mut device = Sealing::load(seed, "alice", paying)?;
    device.pay()?;
    let paid = signed(&device.appends(), |op| matches!(op, Op::Joined { .. }))?;
    attacked.unadmitted = paid.saturating_sub(1);
    attacked.admitted = paid.min(1);
    Ok(())
}

/// The entries `appends` sign whose op `kind` matches.
fn signed(appends: &[remote::KeyringAppend], kind: fn(&Op) -> bool) -> Result<u64, String> {
    let mut signed = 0;
    for append in appends {
        let Some(Value::Array(entries)) = append.args.get("entries") else {
            continue;
        };
        for bytes in entries {
            if let Value::Bytes(bytes) = bytes
                && kind(&decoded(bytes)?.body.op)
            {
                signed += 1;
            }
        }
    }
    Ok(signed)
}

fn removes(appends: &[remote::KeyringAppend]) -> Result<u64, String> {
    signed(appends, |op| matches!(op, Op::Remove { .. }))
}

pub(super) fn adds(appends: &[remote::KeyringAppend]) -> Result<u64, String> {
    signed(appends, |op| matches!(op, Op::Add { .. }))
}

fn senders(appends: &[remote::KeyringAppend]) -> u64 {
    appends
        .iter()
        .filter_map(|append| match append.args.get("senders") {
            Some(Value::Array(senders)) => u64::try_from(senders.len()).ok(),
            _ => None,
        })
        .sum()
}

/// The sender records a device sends again with the deployment's next taken append, once `reply`
/// answered the append of the one its fresh generation's first seal drew.
fn resent(
    seed: Digest,
    n: usize,
    reply: impl Fn(&Deployment) -> Result<Value, remote::KeyringRefusal>,
) -> Result<u64, String> {
    let mut vault = vault(seed, "dropped", n)?;
    let late = Account::new(&mut vault.entropy, "late").map_err(fail)?;
    late.held(&mut vault.entropy, false, &mut vault.held)
        .map_err(fail)?;
    let mut device = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    device.remove((TABLE, "dropped"), "member0")?;
    vault.deployment.appended(&mut device);
    if sealed(&mut device, "dropped") != Some(1) {
        return Err("a removal's generation sealed nothing".to_owned());
    }
    let appends = device.appends();
    if senders(&appends) == 0 {
        return Err("a fresh generation's first seal sent no sender record".to_owned());
    }
    device.answer(
        appends
            .iter()
            .map(|append| remote::KeyringAnswer::Appended {
                id: append.id,
                result: reply(&vault.deployment),
            })
            .collect(),
    );
    device.add(
        (TABLE, "dropped"),
        "late",
        late.root().map_err(fail)?,
        false,
    )?;
    vault.deployment.appended(&mut device);
    Ok(senders(&device.appends()))
}

/// N8: the deployment answers the append with an error, and the record must go again.
fn dropped(seed: Digest, n: usize) -> Result<u64, String> {
    let sent = resent(seed, n, |_| {
        Err(remote::KeyringRefusal::plain("expired".to_owned()))
    })?;
    Ok(u64::from(sent == 0))
}

/// Appends taken by the answer of one of another kind (docs/spec/sync/keys.yaml, Filed): a sender
/// record's by a log's head, and a removal's by `filed`, which then seals under the generation it
/// opened. Beside them the control, a sender record answered `filed`, which is not sent again.
fn crossed(seed: Digest, n: usize) -> Result<u64, String> {
    if resent(seed, n, |_| Ok(filed()))? != 0 {
        return Err("a sender record answered filed was sent again".to_owned());
    }
    let sender = resent(seed, n, |deployment| {
        deployment.answer().map_err(remote::KeyringRefusal::plain)
    })? == 0;
    let vault = vault(seed, "crossed", n)?;
    let mut device = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    device.remove((TABLE, "crossed"), "member0")?;
    let answers = device
        .appends()
        .iter()
        .map(|append| remote::KeyringAnswer::Appended {
            id: append.id,
            result: Ok(filed()),
        })
        .collect();
    device.answer(answers);
    Ok(u64::from(sender) + u64::from(sealed(&mut device, "crossed") != Some(0)))
}

/// N8: the same refused sender record waits through a read's answer for the deployment's next taken
/// append (docs/spec/sync/keys.yaml, Declined).
fn dormant(seed: Digest, n: usize) -> Result<u64, String> {
    let mut vault = vault(seed, "dormant", n)?;
    let mut device = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    device.remove((TABLE, "dormant"), "member0")?;
    vault.deployment.appended(&mut device);
    if sealed(&mut device, "dormant") != Some(1) {
        return Ok(1);
    }
    let appends = device.appends();
    if senders(&appends) == 0 {
        return Ok(1);
    }
    device.answer(
        appends
            .iter()
            .map(|append| remote::KeyringAnswer::Appended {
                id: append.id,
                result: Err(remote::KeyringRefusal::plain("expired".to_owned())),
            })
            .collect(),
    );
    device.answer(vec![remote::KeyringAnswer::Read {
        key: "unasked".to_owned(),
        result: Ok(Value::Null),
    }]);
    Ok(u64::from(senders(&device.appends()) > 0))
}

/// N2: a member's `Named` entry at the head, which no device writes, taken into the log.
fn named(seed: Digest, n: usize) -> Result<u64, String> {
    let mut vault = vault(seed, "named", n)?;
    let mut device = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    let length = vault.deployment.entries.len();
    let member = vault.others.first().ok_or("a vault with no member")?;
    let entry = Entry::signed(
        &member.device,
        head(&vault.deployment)?,
        Some(member.anchor().map_err(fail)?),
        Op::Named {
            row: "another".to_owned(),
        },
    )
    .map_err(fail)?;
    vault.deployment.entries.push(KeyringEntry {
        bytes: encoded(&entry, Entry::encode),
        recipients: Vec::new(),
    });
    vault.deployment.served(&mut device);
    Ok(u64::from(device.log((TABLE, "named")).len() > length))
}

/// N11: two account roots naming one user in one audience; its removal removes both.
fn roots(seed: Digest, n: usize) -> Result<u64, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let twice = [
        Account::new(&mut entropy, "twice").map_err(fail)?,
        Account::new(&mut entropy, "twice").map_err(fail)?,
    ];
    let others: Vec<Account> = (0..n)
        .map(|at| Account::new(&mut entropy, &format!("member{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for other in twice.iter().chain(&others) {
        other.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    let members: Vec<&Account> = twice.iter().chain(&others).collect();
    audience(&mut entropy, "roots", &owner, &members, &mut held).map_err(fail)?;
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    device.remove((TABLE, "roots"), "twice")?;
    Ok(super::rekeys(&device.appends())?.0)
}

/// Holds no other log: an account log verifies alone.
pub(super) struct Alone;

impl seal::Held for Alone {
    fn account(&self, _: &Digest) -> Option<&Log> {
        None
    }

    fn recipients(&self, _: &[u8; seal::KEY_ID]) -> Option<&[Recipient]> {
        None
    }

    fn anchored(&self, _: &Digest) -> Option<&Log> {
        None
    }

    fn holders(&self, _: &[u8; 32]) -> Vec<Digest> {
        Vec::new()
    }

    fn read(&self, _: &Digest) -> bool {
        true
    }
}

/// P1: `n` rooms one inviter linked the device to, each trusted once: the pins and links the
/// checks examined, and the rooms trusted (docs/spec/sync/keys.yaml, Trusted).
fn spread(seed: Digest, n: usize) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let alice = Account::new(&mut entropy, "alice").map_err(fail)?;
    let mallory = Account::new(&mut entropy, "mallory").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    alice.held(&mut entropy, true, &mut held).map_err(fail)?;
    mallory.held(&mut entropy, false, &mut held).map_err(fail)?;
    let rows: Vec<String> = (0..n)
        .map(|at| super::super::store::numbered_id(206, at))
        .collect();
    for row in &rows {
        let (_, invite, _) = phished(&mut entropy, row, (&mallory, &alice), &[], &mut held)?;
        held.links.push(KeyringLink {
            invite,
            table: TABLE.to_owned(),
            row: row.clone(),
            root: mallory.root().map_err(fail)?,
            token: String::new(),
        });
    }
    let device = Sealing::load(&alice.seed, "alice", held)?;
    let trusted = rows
        .iter()
        .filter(|row| device.trusts((TABLE, row)))
        .count();
    Ok((device.vouches(), u64::try_from(trusted).unwrap_or(u64::MAX)))
}

/// S4-a: an account log whose device adds a second recovery member, and one adding the first.
fn recovery(seed: Digest) -> Result<(u64, u64), SealError> {
    let mut entropy = Entropy::new(seed);
    let device = Device::new(&entropy.draw())?;
    let mut log = vec![Entry::signed(
        &device,
        [0; 32],
        None,
        Op::Root {
            name: Name::Account {
                user: "thief".to_owned(),
            },
            member: Member {
                kind: Kind::Device,
                key: device.key(),
            },
            public: Some(device.holder().published().clone()),
        },
    )?];
    let mut admitted = Vec::new();
    for _ in 0..2 {
        let recovery = Device::new(&entropy.draw())?;
        let prev = log
            .last()
            .ok_or(SealError::Malformed("an account with no root"))?
            .digest()?;
        log.push(Entry::signed(
            &device,
            prev,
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
        )?);
        admitted.push(u64::from(Log::verify(&log, &Alone).is_ok()));
    }
    Ok((
        admitted.first().copied().unwrap_or(0),
        admitted.get(1).copied().unwrap_or(1),
    ))
}

fn attacked(seed: u8, n: usize, dir: &Path) -> Result<Attacked, String> {
    let seed = |at: u8| [seed.wrapping_add(at); 32];
    let invitee = invitee(seed(1), n, dir)?;
    let mut attacked = Attacked {
        forged_creator: u64::from(invitation(seed(0), n, true, false)?),
        invited: invitee.invited,
        reinvited: invitee.reinvited,
        swapped: invitee.swapped,
        trusted: u64::from(invitation(seed(2), n, false, true)?),
        unverified: unverified(seed(3), n)?,
        misnamed: misnamed(seed(4), n)?,
        dropped: dropped(seed(5), n)?,
        dormant: dormant(seed(11), n)?,
        named: named(seed(6), n)?,
        roots: roots(seed(7), n)?,
        waited: u64::from(invitee.waited),
        unwaited: u64::from(!invitee.waited),
        ended: u64::from(invitee.ended),
        ..Attacked::default()
    };
    pending(seed(8), n, &mut attacked)?;
    stale(seed(9), n, dir, &mut attacked)?;
    vouching(seed(10), n, dir, &mut attacked)?;
    rivals(seed(11), &mut attacked)?;
    Ok(attacked)
}

/// The attacks' gate and counted lines, and whether they hold.
fn shaped(lines: &mut Vec<String>) -> Result<bool, String> {
    let taken = (crossed([12; 32], 10)?, crossed([13; 32], 100)?);
    lines.push(super::super::gate(
        "sealer: an append answered as one of another kind, a sender record's by a log's head and an entry's by filed (sync/keys.yaml, Filed)",
        "taken",
        "appends",
        (10, 100),
        taken,
        "= 0",
        taken == (0, 0),
    ));
    Ok(taken == (0, 0))
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = scratch(None, "attacks");
    let sizes = (attacked(40, 10, &dir)?, attacked(60, 100, &dir)?);
    let (first, second) = recovery([80; 32]).map_err(fail)?;
    let faults = (sizes.0.faults() + second, sizes.1.faults() + second);
    let held = faults == (0, 0) && sizes.0.held() && sizes.1.held() && first == 1;
    lines.push(super::super::gate(
        "sealer: a deployment's answers attack an audience of n",
        "taken",
        "cases",
        (10, 100),
        faults,
        "= 0, every control 1 (roots 2), and an invitee trusting only the directory's answer seals 0",
        held,
    ));
    for (label, at) in [("n", &sizes.0), ("10n", &sizes.1)] {
        lines.push(format!(
            "sealer: attacks at {label}: sealed under a forged root by its creator {}; an invitee of an account it never added sealed on the directory's answer for its inviter alone {}, again after a reopen {}, though it pinned another root for its inviter's user {}; a trusted invitation sealed {}; sealed other than under the newest ordered generation with a removal owed {}, unanswered {}, errored {}, answered an inflated head {}; signing stuck after a read {}; sealed under the re-key once verified {}; signed on an unverified entry {}; Add of a deleted row {}, of an account added and removed since {}; sealed under an unverified ordinal {}; sender record dropped on an error {}, sent again on a read's answer {}; Named taken {}; roots of the removed user removed {}; sealed other than under the newest ordered generation by another device holding the membership delete before the Remove {}, under the re-key once a read gave it {}; under a phished link alone sealed {}, after a reopen once its `Joined` paid it {}, on its successor {}, signed an Add {}, a Remove {}; on its successor once its inviter removed and re-added it there, sealed {}; under a link to an Invite its log admitted it by none, sealed {}; to another row's log re-appending that Invite, sealed {}; to a keyed log admitting it by an Add, sealed {}; to a root its user's direct pin superseded, sealed {}; Joined signed for a link its room never admitted it under {}, for the one it did {}; of two joins of one keyed room under two Invites, its losing join or link kept, or its winning link dropped, {}",
            at.forged_creator,
            at.invited,
            at.reinvited,
            at.swapped,
            at.trusted,
            at.owed,
            at.unanswered,
            at.errored,
            at.inflated,
            at.stuck,
            at.regenerated,
            at.unverified,
            at.deleted,
            at.since,
            at.misnamed,
            at.dropped,
            at.dormant,
            at.named,
            at.roots,
            at.unremoved,
            at.learned,
            at.linked,
            at.paid,
            at.succeeded,
            at.vouched_add,
            at.vouched_remove,
            at.readded,
            at.fabricated,
            at.forged,
            at.forked,
            at.superseded,
            at.unadmitted,
            at.admitted,
            at.rivaled,
        ));
    }
    let shaped = shaped(lines)?;
    lines.push(format!(
        "sealer: an account's recovery members: first admitted {first}; second admitted {second}"
    ));
    let unwaited = (sizes.0.unwaited, sizes.1.unwaited);
    let waited = [&sizes.0, &sizes.1]
        .iter()
        .all(|at| at.waited == 1 && at.ended == 1);
    lines.push(super::super::gate(
        "sealer: an online sealed call before its answers",
        "refused",
        "calls",
        (10, 100),
        unwaited,
        "= 0, and 1 waited, 1 refused once answered",
        unwaited == (0, 0) && waited,
    ));
    for (label, at) in [("n", &sizes.0), ("10n", &sizes.1)] {
        lines.push(format!(
            "sealer: online sealed calls at {label}: before the answer they need (an invitee's directory) waited {}, refused or sealed {}; refused once the deployment answered an untrusted inviter {}",
            at.waited, at.unwaited, at.ended,
        ));
    }
    let spreads = (spread([90; 32], 10)?, spread([91; 32], 100)?);
    let per = |(examined, _): (u64, u64), rooms: u64| examined.div_ceil(rooms);
    let examined = (per(spreads.0, 10), per(spreads.1, 100));
    let spread =
        examined.1 <= examined.0.saturating_mul(2) && spreads.0.1 == 10 && spreads.1.1 == 100;
    lines.push(super::super::gate(
        "sealer: trusting each of n rooms one inviter linked the device to",
        "examined",
        "pins a room",
        (10, 100),
        examined,
        "at most twice from n to 10n rooms, every room trusted",
        spread,
    ));
    lines.push(format!(
        "sealer: rooms one inviter linked: trusted {} of 10, {} of 100",
        spreads.0.1, spreads.1.1,
    ));
    Ok(held && shaped && unwaited == (0, 0) && waited && spread)
}
