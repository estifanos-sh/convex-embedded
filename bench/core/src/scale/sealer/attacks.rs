//! The `sealer` row's attacks: what a deployment, or an account it colludes with, answers a device
//! to make it seal under a key another holds, re-add a removed member or lose a sender record, each
//! at an audience of `n` and `10n` members and counted by what the device signed or sealed
//! (docs/spec/sync/keys.yaml, Trusted, Added, Ordered; arch/review-wsealdevice2.md, N1 to N11).

use std::collections::BTreeMap;
use std::path::Path;

use seal::layout::{Entry, Kind, Member, Name, Op, Wrap};
use seal::{Device, Entropy, Key, Log, Recipient, SealError};
use storage::{KeyringEntry, KeyringLink, KeyringPin, KeyringWrap, KeyringsHeld};
use value::{Digest, Hex, Value};

use super::{
    Account, Deployment, FIELD, MEMBERS, TABLE, audience, copied, decoded, deleted, encoded,
    entry_answer, fail, keyed, members_store, number, restart, writer,
};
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
            + self.named
            + self.unremoved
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
        .map(|(at, _)| at)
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
/// ordered holds nothing back (docs/spec/sync/keys.yaml, Added); then a read, the removal signed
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
        .get(&format!("entries:{}", Hex::encode(&vault.deployment.root)))
        .and_then(|read| read.args.get("from").cloned());
    // docs/spec/sync/keys.yaml, Ordered: a read starts at the last entry held, which it checks
    if from != Some(number(vault.deployment.entries.len() - 1)) {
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

/// L01: an audience the deployment's account `mallory` rooted and added alice to, which alice's
/// device trusts only under the link it was phished naming that log; it seals there, and signs no
/// `Add` of carol, whom it pins through an audience of its own, and no `Remove` (docs/spec/sync/
/// keys.yaml, Trusted; `lean/Embedded/RoomPin.lean`, `fabricated_isolated`).
fn vouching(seed: Digest, n: usize, dir: &Path, attacked: &mut Attacked) -> Result<(), String> {
    let row = super::super::store::numbered_id(202, 0);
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
    let mut members: Vec<&Account> = vec![&alice];
    members.extend(others.iter());
    let mut theirs = KeyringsHeld::default();
    let (log, key) = audience(&mut entropy, &row, &mallory, &members, &mut theirs).map_err(fail)?;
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
    held.links.push(KeyringLink {
        table: TABLE.to_owned(),
        row: row.clone(),
        root: mallory.root().map_err(fail)?,
    });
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
    device.owe((TABLE, &row), "carol", ("", "carol"), false);
    device.advance(&store)?;
    attacked.vouched_add = adds(&device.appends())?;
    let mut device = Sealing::load(&alice.seed, "alice", held)?;
    device.remove((TABLE, &row), "member0")?;
    attacked.vouched_remove = removes(&device.appends())?;
    Ok(())
}

fn removes(appends: &[remote::KeyringAppend]) -> Result<u64, String> {
    let mut removed = 0;
    for append in appends {
        let Some(Value::Array(entries)) = append.args.get("entries") else {
            continue;
        };
        for bytes in entries {
            if let Value::Bytes(bytes) = bytes
                && matches!(decoded(bytes)?.body.op, Op::Remove { .. })
            {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

fn adds(appends: &[remote::KeyringAppend]) -> Result<u64, String> {
    let mut added = 0;
    for append in appends {
        let Some(Value::Array(entries)) = append.args.get("entries") else {
            continue;
        };
        for bytes in entries {
            if let Value::Bytes(bytes) = bytes
                && matches!(decoded(bytes)?.body.op, Op::Add { .. })
            {
                added += 1;
            }
        }
    }
    Ok(added)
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

/// N8: a fresh generation's first seal sends its sender record; the deployment answers that append
/// with an error, and the record must go again with its next answer.
fn dropped(seed: Digest, n: usize) -> Result<u64, String> {
    let mut vault = vault(seed, "dropped", n)?;
    let late = Account::new(&mut vault.entropy, "late").map_err(fail)?;
    late.held(&mut vault.entropy, false, &mut vault.held)
        .map_err(fail)?;
    let mut device = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    device.remove((TABLE, "dropped"), "member0")?;
    vault.deployment.appended(&mut device);
    if sealed(&mut device, "dropped") != Some(1) {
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
    device.add(
        (TABLE, "dropped"),
        "late",
        late.root().map_err(fail)?,
        false,
    )?;
    vault.deployment.appended(&mut device);
    Ok(u64::from(senders(&device.appends()) == 0))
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
    Ok(attacked)
}

/// The attacks' gate and counted lines, and whether they hold.
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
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
            "sealer: attacks at {label}: sealed under a forged root by its creator {}; an invitee of an account it never added sealed on the directory's answer for its inviter alone {}, again after a reopen {}, though it pinned another root for its inviter's user {}; a trusted invitation sealed {}; sealed other than under the newest ordered generation with a removal owed {}, unanswered {}, errored {}, answered an inflated head {}; signing stuck after a read {}; sealed under the re-key once verified {}; signed on an unverified entry {}; Add of a deleted row {}, of an account added and removed since {}; sealed under an unverified ordinal {}; sender record dropped on an error {}; Named taken {}; roots of the removed user removed {}; sealed other than under the newest ordered generation by another device holding the membership delete before the Remove {}, under the re-key once a read gave it {}; under a phished link alone sealed {}, signed an Add {}, a Remove {}",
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
            at.named,
            at.roots,
            at.unremoved,
            at.learned,
            at.linked,
            at.vouched_add,
            at.vouched_remove,
        ));
    }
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
    Ok(held && unwaited == (0, 0) && waited)
}
