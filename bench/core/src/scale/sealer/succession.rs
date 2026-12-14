//! The `sealer` row's successions: a split audience ended by a member device's successor, two
//! successors racing, and the successors a device must not adopt, each at an audience of `n` and
//! `10n` members and counted by what the devices signed, sealed and adopted
//! (docs/spec/sync/keys.yaml, Split, Succeeded).

use std::collections::BTreeMap;

use seal::layout::{Anchor, Entry, Kind, Member, Name, Op, Wrap};
use storage::{KeyringEntry, KeyringPin, KeyringsHeld};
use value::{Digest, Hex, Value};

use super::attacks::{Vault, sealed, vault, waits};
use super::{
    Account, Deployment, FIELD, TABLE, audience_with, copied, decoded, encoded, entry_answer, fail,
    member, number, ordinal, unhex,
};
use kernel::Sealing;

const ROW: &str = "split";

/// The keyrings as `_embedded/keyrings` holds them: each log by root, each row's roots in the
/// order its chain admitted them, the root succeeding each, every wrap by its log and member, the
/// sender records by log and generation, and each user's account root.
#[derive(Default)]
struct Chain {
    logs: BTreeMap<Digest, Deployment>,
    rows: BTreeMap<String, Vec<Digest>>,
    successors: BTreeMap<Digest, Digest>,
    wraps: BTreeMap<(Digest, String), Value>,
    senders: BTreeMap<(Digest, String), Vec<Value>>,
    users: BTreeMap<String, Digest>,
}

fn string(value: &Value, field: &str) -> Option<String> {
    value.get(field).and_then(Value::as_str).map(str::to_owned)
}

impl Chain {
    /// The vault's logs and accounts as the deployment holds them, and the wrap of its audience
    /// to each member.
    fn new(vault: &mut Vault) -> Result<Self, String> {
        let mut chain = Self::default();
        for (root, entries) in &vault.held.logs {
            let log = Deployment::new(*root, entries.clone());
            match decoded(&entries.first().ok_or("an empty log")?.bytes)?
                .body
                .op
            {
                Op::Root {
                    name: Name::Account { user },
                    ..
                } => {
                    chain.users.insert(user, *root);
                }
                Op::Root {
                    name: Name::Audience { row, .. } | Name::Row { row, .. },
                    ..
                } => chain.rows.entry(row).or_default().push(*root),
                _ => {}
            }
            chain.logs.insert(*root, log);
        }
        let root = vault.deployment.root;
        for account in std::iter::once(&vault.owner).chain(vault.others.iter()) {
            chain.wrap(&mut vault.entropy, root, &vault.key, account)?;
        }
        Ok(chain)
    }

    fn wrap(
        &mut self,
        entropy: &mut seal::Entropy,
        root: Digest,
        key: &seal::Key,
        account: &Account,
    ) -> Result<(), String> {
        let wrap = seal::wrap(entropy, &root, &account.published, key).map_err(fail)?;
        let mut answer = value::Object::with_capacity(3);
        answer.insert("key", Value::String(Hex::encode(key.id())));
        answer.insert("recipient", Value::Bytes(account.public.to_vec()));
        answer.insert("bytes", Value::Bytes(encoded(&wrap, Wrap::encode)));
        self.wraps.insert(
            (root, Hex::encode(&account.root().map_err(fail)?)),
            Value::Object(answer),
        );
        Ok(())
    }

    /// A successor `log` of the audience `succeeded`, held and named as the deployment names one.
    fn succeed(&mut self, succeeded: Digest, log: Vec<KeyringEntry>) -> Result<Digest, String> {
        let root = decoded(&log.first().ok_or("an empty log")?.bytes)?
            .digest()
            .map_err(fail)?;
        self.successors.insert(succeeded, root);
        self.rows.entry(ROW.to_owned()).or_default().push(root);
        self.logs.insert(root, Deployment::new(root, log));
        Ok(root)
    }

    /// [`Self::append`] as the driver hands its answer to the keys.
    fn admitted(&mut self, args: &value::Object) -> Result<Value, remote::KeyringRefusal> {
        self.append(args).map_err(remote::KeyringRefusal::plain)
    }

    /// One append as the component admits it: a row's second root only as the successor of its
    /// newest, a successor of one already succeeded answered the newest head, and nothing more
    /// appended to a log succeeded (docs/spec/sync/keys.yaml, Appended, Succeeded).
    fn append(&mut self, args: &value::Object) -> Result<Value, String> {
        let Some(Value::Array(entries)) = args.get("entries") else {
            return Err("an append with no entries".to_owned());
        };
        let mut signed = Vec::with_capacity(entries.len());
        for bytes in entries {
            let Value::Bytes(bytes) = bytes else {
                return Err("an entry that is not bytes".to_owned());
            };
            signed.push((decoded(bytes)?, bytes.clone()));
        }
        let rooted = match signed.first() {
            Some((
                first @ Entry {
                    body:
                        seal::layout::Body {
                            op:
                                Op::Root {
                                    name: Name::Audience { row, .. } | Name::Row { row, .. },
                                    ..
                                },
                            ..
                        },
                    ..
                },
                bytes,
            )) => Some((first.digest().map_err(fail)?, row.clone(), bytes.clone())),
            _ => None,
        };
        let root = if let Some((root, row, bytes)) = rooted {
            if let Some(newest) = self.rows.get(&row).and_then(|roots| roots.last()).copied() {
                let named = match signed.get(1) {
                    Some((entry, _)) => match &entry.body.op {
                        Op::Succeeds { root, .. } => Some(*root),
                        _ => None,
                    },
                    None => None,
                };
                let Some(named) = named else {
                    return Err(format!("row {row} has a keyring"));
                };
                if named != newest {
                    return self.logs.get(&newest).ok_or("the newest log")?.answer();
                }
                self.successors.insert(newest, root);
            }
            self.rows.entry(row).or_default().push(root);
            let held = KeyringEntry {
                bytes,
                recipients: Vec::new(),
            };
            let mut log = Deployment::new(root, vec![held]);
            let mut rest = args.clone();
            rest.insert("entries", Value::Array(entries[1..].to_vec()));
            log.append(&rest)?;
            self.logs.insert(root, log);
            root
        } else {
            let root = args
                .get("root")
                .and_then(Value::as_str)
                .and_then(unhex::<32>)
                .ok_or("an append naming no root")?;
            if self.successors.contains_key(&root) && !signed.is_empty() {
                return Err(format!("keyring {} is succeeded", Hex::encode(&root)));
            }
            self.logs.get_mut(&root).ok_or("no keyring")?.append(args)?;
            root
        };
        self.file(root, args);
        self.logs.get(&root).ok_or("the log appended")?.answer()
    }

    /// The wraps and sender records an append to `root` carries, filed.
    fn file(&mut self, root: Digest, args: &value::Object) {
        if let Some(Value::Array(wraps)) = args.get("wraps") {
            for wrap in wraps {
                let (Some(member), Some(key)) = (string(wrap, "member"), string(wrap, "key"))
                else {
                    continue;
                };
                let mut answer = value::Object::with_capacity(3);
                answer.insert("key", Value::String(key));
                answer.insert(
                    "recipient",
                    wrap.get("recipient").cloned().unwrap_or(Value::Null),
                );
                answer.insert("bytes", wrap.get("bytes").cloned().unwrap_or(Value::Null));
                self.wraps.insert((root, member), Value::Object(answer));
            }
        }
        if let Some(Value::Array(senders)) = args.get("senders") {
            for sender in senders {
                if let Some(key) = string(sender, "key") {
                    self.senders
                        .entry((root, key))
                        .or_default()
                        .push(sender.clone());
                }
            }
        }
    }

    fn listed(root: Option<&Digest>) -> Value {
        Value::Array(
            root.map(|root| Value::String(Hex::encode(root)))
                .into_iter()
                .collect(),
        )
    }

    fn answer(&self, key: &str, read: &remote::KeyringRead, user: &str) -> Option<Value> {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        let mut parts = rest.split(':');
        let root = parts.next().and_then(unhex::<32>);
        match kind {
            "find" if rest.is_empty() => Some(Self::listed(self.users.get(user))),
            "find" => {
                let (_, row) = rest.split_once(':')?;
                Some(Self::listed(
                    self.rows.get(row).and_then(|roots| roots.last()),
                ))
            }
            "user" => Some(Self::listed(self.users.get(rest))),
            "entries" => {
                let log = self.logs.get(&root?)?;
                let from = match read.args.get("from") {
                    Some(Value::Float64(from)) => *from,
                    _ => 0.0,
                };
                let entries = log
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(at, _)| ordinal(*at) >= from)
                    .map(|(at, held)| entry_answer(at, held))
                    .collect();
                let mut answer = value::Object::with_capacity(3);
                answer.insert("length", number(log.entries.len()));
                answer.insert("entries", Value::Array(entries));
                if let Some(successor) = self.successors.get(&root?) {
                    answer.insert("successor", Value::String(Hex::encode(successor)));
                }
                Some(Value::Object(answer))
            }
            "wrap" => {
                let member = string(&Value::Object(read.args.clone()), "member")?;
                Some(
                    self.wraps
                        .get(&(root?, member))
                        .cloned()
                        .unwrap_or(Value::Null),
                )
            }
            "senders" => {
                let id = parts.next()?;
                let after = string(&Value::Object(read.args.clone()), "after")?;
                let mut records: Vec<Value> = self
                    .senders
                    .get(&(root?, id.to_owned()))
                    .into_iter()
                    .flatten()
                    .filter(|record| string(record, "sender").is_some_and(|each| each > after))
                    .cloned()
                    .collect();
                records.sort_by_key(|record| string(record, "sender"));
                Some(Value::Array(records))
            }
            _ => None,
        }
    }

    /// Answers `device`'s appends and every read it holds, round after round, until a round moves
    /// nothing; the appends it sent, counted.
    fn served(&mut self, device: &mut Sealing, user: &str) -> u64 {
        let mut appended = 0;
        for _ in 0..16 {
            let mut answers = Vec::new();
            for append in device.appends() {
                appended += 1;
                answers.push(remote::KeyringAnswer::Appended {
                    id: append.id,
                    result: self.admitted(&append.args),
                });
            }
            let sent = !answers.is_empty();
            answers.extend(device.reads().iter().filter_map(|(key, read)| {
                Some(remote::KeyringAnswer::Read {
                    key: key.clone(),
                    result: Ok(self.answer(key, read, user)?),
                })
            }));
            if !device.answer(answers) && !sent {
                break;
            }
        }
        appended
    }
}

/// The vault's audience log as the deployment answered it apart from its kept tip: from the tip's
/// place, an `Add` signed by each of `chain` in turn, each on the one before, a signer named in
/// place of the one that signed it where one is given, splitting the log (docs/spec/sync/keys.yaml,
/// Split).
fn split(device: &mut Sealing, vault: &Vault, chain: &[Signed<'_>]) -> Result<(), String> {
    let entries = &vault.deployment.entries;
    let tip = entries.len() - 1;
    let mut prev = decoded(&entries[tip - 1].bytes)?.digest().map_err(fail)?;
    let mut answered: Vec<Value> = entries
        .iter()
        .take(tip)
        .enumerate()
        .map(|(at, held)| entry_answer(at, held))
        .collect();
    for (at, (signer, named)) in chain.iter().enumerate() {
        let mut apart = Entry::signed(
            &signer.device,
            prev,
            Some(signer.anchor().map_err(fail)?),
            Op::Add {
                member: Member {
                    kind: Kind::Account,
                    key: [u8::try_from(at).unwrap_or(u8::MAX).wrapping_add(7); 32],
                },
                recipient: None,
                via: Vec::new(),
                public: None,
            },
        )
        .map_err(fail)?;
        if let Some(named) = named {
            apart.body.signer = *named;
        }
        prev = apart.digest().map_err(fail)?;
        answered.push(entry_answer(
            tip + at,
            &KeyringEntry {
                bytes: encoded(&apart, Entry::encode),
                recipients: Vec::new(),
            },
        ));
    }
    let mut answer = value::Object::with_capacity(2);
    answer.insert("length", number(answered.len()));
    answer.insert("entries", Value::Array(answered));
    device.answer(vec![remote::KeyringAnswer::Read {
        key: format!("entries:{}", Hex::encode(&vault.deployment.root)),
        result: Ok(Value::Object(answer)),
    }]);
    Ok(())
}

/// What one size of the succession counted.
#[derive(Clone, Copy, Default)]
struct Succeeded {
    /// The split device's seals before its successor and once adopted, at the row's next ordinal.
    before: u64,
    after: u64,
    /// Online, while split: whether a seal waited.
    waited: u64,
    /// The successor's entries, the members it adds and the wraps its append carries.
    entries: u64,
    adds: u64,
    wraps: u64,
    bytes: u64,
    /// The appends of the two racing devices, the row's roots once both are answered, and the
    /// devices that sealed under the one root: the two racers and a device that never split.
    appends: (u64, u64),
    roots: u64,
    adopted: u64,
    /// The values the unsplit device opened once it adopted: one sealed before the split, one
    /// sealed under the successor.
    opened: u64,
    /// The successors a device must not adopt, taken: naming another entry's digest at a length
    /// its kept log holds, adding a non-member, leaving out a member that signed nothing past its
    /// length (review 4, A4-6), by a creator it does not trust, one with no `Succeeds`, and one
    /// stating successions the log it names does not give; and the trusted control.
    tip: u64,
    stranger: u64,
    omitted: u64,
    untrusted: u64,
    unbound: u64,
    miscounted: u64,
    trusted: u64,
}

fn root_of(device: &Sealing) -> Option<Digest> {
    device.sealing_root((TABLE, ROW)).0
}

fn appended(device: &mut Sealing) -> Vec<remote::KeyringAppend> {
    device.appends()
}

/// docs/spec/sync/keys.yaml, Trusted: the second racer met the first, its successor's creator, by
/// a scan, so its account log pins that root direct; the directory's answer alone pins nothing.
fn scanned(vault: &mut Vault) -> Result<(), String> {
    let creator = vault
        .others
        .first()
        .ok_or("an audience with no members")?
        .root()
        .map_err(fail)?;
    if let Some(second) = vault.others.get_mut(1) {
        second.pin(&[creator]).map_err(fail)?;
        let pinned = second.root().map_err(fail)?;
        let mut held = KeyringsHeld::default();
        second
            .held(&mut vault.entropy, false, &mut held)
            .map_err(fail)?;
        for (root, entries) in held.logs {
            if let Some((_, kept)) = vault.held.logs.iter_mut().find(|(each, _)| *each == root)
                && root == pinned
            {
                *kept = entries;
            }
        }
    }
    Ok(())
}

/// Two member devices split, each appending a successor, answered in order, and a device that
/// never split reading the one the deployment names.
fn race(seed: Digest, n: usize, at: &mut Succeeded) -> Result<(), String> {
    let mut vault = vault(seed, ROW, n)?;
    scanned(&mut vault)?;
    let mut chain = Chain::new(&mut vault)?;
    let accounts: Vec<&Account> = std::iter::once(&vault.owner)
        .chain(vault.others.iter())
        .collect();
    let root = vault.deployment.root;
    let [first, second, .., forger] = vault.others.as_slice() else {
        return Err("an audience of fewer than three members".to_owned());
    };
    let mut entropy = seal::Entropy::new(seed);
    let audience = (root, &vault.key);
    let held = member(
        &mut entropy,
        first,
        Some(&vault.owner),
        &accounts,
        &vault.held,
        audience,
    )?;
    let mut a = Sealing::load(&first.seed, "member0", held)?;
    let held = member(
        &mut entropy,
        second,
        Some(&vault.owner),
        &accounts,
        &vault.held,
        audience,
    )?;
    let mut b = Sealing::load(&second.seed, "member1", held)?;
    let mut owner = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    let early = owner
        .seal((TABLE, ROW), FIELD, &Value::Null.encode())
        .map_err(|error| format!("the owner sealed nothing before the split: {error}"))?;
    chain.served(&mut owner, "owner");

    split(&mut a, &vault, &[(forger, None)])?;
    split(&mut b, &vault, &[(forger, None)])?;
    at.before = u64::from(sealed(&mut a, ROW).is_some());
    at.waited = u64::from(waits(&mut a, ROW));
    a.reroot()?;
    b.reroot()?;
    let (sent_a, sent_b) = (appended(&mut a), appended(&mut b));
    at.appends = (
        u64::try_from(sent_a.len()).unwrap_or(u64::MAX),
        u64::try_from(sent_b.len()).unwrap_or(u64::MAX),
    );
    if let Some(append) = sent_a.first() {
        if let Some(Value::Array(entries)) = append.args.get("entries") {
            at.entries = u64::try_from(entries.len()).unwrap_or(u64::MAX);
            at.adds = u64::try_from(
                entries
                    .iter()
                    .filter_map(|bytes| match bytes {
                        Value::Bytes(bytes) => decoded(bytes).ok(),
                        _ => None,
                    })
                    .filter(|entry| matches!(entry.body.op, Op::Add { .. }))
                    .count(),
            )
            .unwrap_or(u64::MAX);
        }
        if let Some(Value::Array(wraps)) = append.args.get("wraps") {
            at.wraps = u64::try_from(wraps.len()).unwrap_or(u64::MAX);
        }
        at.bytes =
            u64::try_from(Value::Object(append.args.clone()).encode().len()).unwrap_or(u64::MAX);
    }
    let answers = |chain: &mut Chain, sent: &[remote::KeyringAppend]| {
        sent.iter()
            .map(|append| remote::KeyringAnswer::Appended {
                id: append.id,
                result: chain.admitted(&append.args),
            })
            .collect::<Vec<_>>()
    };
    let answered_a = answers(&mut chain, &sent_a);
    let answered_b = answers(&mut chain, &sent_b);
    a.answer(answered_a);
    b.answer(answered_b);
    chain.served(&mut a, "member0");
    chain.served(&mut b, "member1");
    let successor = root_of(&a).filter(|successor| *successor != root);
    at.after = u64::from(sealed(&mut a, ROW) == Some(1) && successor.is_some());
    chain.served(&mut a, "member0");
    let late = a.seal((TABLE, ROW), FIELD, &Value::Null.encode()).ok();
    chain.served(&mut a, "member0");
    at.roots = u64::try_from(chain.rows.get(ROW).map_or_default(Vec::len)).unwrap_or(u64::MAX);

    chain.served(&mut owner, "owner");
    for device in [&mut a, &mut b, &mut owner] {
        at.adopted += u64::from(
            successor.is_some() && root_of(device) == successor && sealed(device, ROW) == Some(1),
        );
    }
    for envelope in std::iter::once(&early).chain(late.as_ref()) {
        if owner.open((TABLE, ROW), FIELD, envelope).is_err() {
            chain.served(&mut owner, "owner");
        }
        at.opened += u64::from(owner.open((TABLE, ROW), FIELD, envelope).is_ok());
    }
    Ok(())
}

/// docs/spec/sync/keys.yaml, Succeeded: the generations a row's first log `entries` holds, its
/// `Key`s, which a successor's `Succeeds` states.
fn generations(entries: &[KeyringEntry]) -> Result<u32, String> {
    let mut keys = 0_u32;
    for held in entries {
        keys += u32::from(matches!(decoded(&held.bytes)?.body.op, Op::Key { .. }));
    }
    Ok(keys)
}

/// A successor of the audience `succeeded` by `creator` adding `members`, its second entry
/// `succeeds`, held and named by the deployment and wrapped to `observer`'s account.
fn forged(
    (entropy, chain): (&mut seal::Entropy, &mut Chain),
    succeeded: Digest,
    (creator, members): (&Account, &[&Account]),
    succeeds: Option<Op>,
    observer: &Account,
) -> Result<Digest, String> {
    let mut held = KeyringsHeld::default();
    let (log, key) =
        audience_with(entropy, ROW, (creator, succeeds), members, &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("a successor with no root")?
        .digest()
        .map_err(fail)?;
    let entries = held
        .logs
        .into_iter()
        .find(|(held, _)| *held == root)
        .map(|(_, entries)| entries)
        .ok_or("the successor's log")?;
    let successor = chain.succeed(succeeded, entries)?;
    chain.wrap(entropy, successor, &key, observer)?;
    Ok(successor)
}

/// The successors a device must not adopt, each answered a fresh device holding the vault's
/// audience verified at its tip, beside the control it must.
fn refused(seed: Digest, n: usize, at: &mut Succeeded) -> Result<(), String> {
    let base = vault(seed, ROW, n)?;
    let entries = &base.deployment.entries;
    let length = u32::try_from(entries.len()).map_err(|error| error.to_string())?;
    let tip = decoded(&entries[entries.len() - 1].bytes)?
        .digest()
        .map_err(fail)?;
    let mut cases = BTreeMap::new();
    for (case, trusting) in [
        ("tip", true),
        ("stranger", true),
        ("omitted", true),
        ("untrusted", false),
        ("unbound", true),
        ("miscounted", true),
        ("trusted", true),
    ] {
        let mut vault = vault(seed, ROW, n)?;
        let mut chain = Chain::new(&mut vault)?;
        let root = vault.deployment.root;
        let stranger = Account::new(&mut vault.entropy, "stranger").map_err(fail)?;
        let mut strangers = KeyringsHeld::default();
        stranger
            .held(&mut vault.entropy, false, &mut strangers)
            .map_err(fail)?;
        for (root, entries) in strangers.logs {
            chain.users.insert("stranger".to_owned(), root);
            chain.logs.insert(root, Deployment::new(root, entries));
        }
        let accounts: Vec<&Account> = std::iter::once(&vault.owner)
            .chain(vault.others.iter())
            .collect();
        let [creator, left, observer, ..] = vault.others.as_slice() else {
            return Err("an audience of fewer than three members".to_owned());
        };
        let mut members: Vec<&Account> = accounts
            .iter()
            .copied()
            .filter(|account| account.root().ok() != creator.root().ok())
            .filter(|account| case != "omitted" || account.root().ok() != left.root().ok())
            .collect();
        if case == "stranger" {
            members.push(&stranger);
        }
        let generations = generations(&vault.deployment.entries)?;
        let succeeds = |length: u32, tip: Digest, successions: u32| Op::Succeeds {
            root,
            length,
            tip,
            successions,
            generations,
        };
        let bound = match case {
            "tip" => Some(succeeds(length - 1, tip, 1)),
            "unbound" => None,
            "miscounted" => Some(succeeds(length, tip, 2)),
            _ => Some(succeeds(length, tip, 1)),
        };
        let mut entropy = seal::Entropy::new(seed);
        let mut held = member(
            &mut entropy,
            observer,
            trusting.then_some(&vault.owner),
            &accounts,
            &vault.held,
            (root, &vault.key),
        )?;
        // docs/spec/sync/keys.yaml, Trusted: a device that pinned another root for the owner's
        // user trusts no account the owner admitted.
        if !trusting {
            let earlier = Account::new(&mut entropy, "owner").map_err(fail)?;
            earlier.held(&mut entropy, false, &mut held).map_err(fail)?;
            held.pins.push(KeyringPin {
                user: "owner".to_owned(),
                root: earlier.root().map_err(fail)?,
            });
        }
        let mut device = Sealing::load(&observer.seed, "member2", held)?;
        let successor = forged(
            (&mut entropy, &mut chain),
            root,
            (creator, &members),
            bound,
            observer,
        )?;
        chain.served(&mut device, "member2");
        cases.insert(case, u64::from(root_of(&device) == Some(successor)));
    }
    let taken = |case: &str| cases.get(case).copied().unwrap_or_default();
    at.tip = taken("tip");
    at.stranger = taken("stranger");
    at.omitted = taken("omitted");
    at.untrusted = taken("untrusted");
    at.unbound = taken("unbound");
    at.miscounted = taken("miscounted");
    at.trusted = taken("trusted");
    Ok(())
}

/// docs/spec/sync/keys.yaml, Trusted: a via pin carries over to a successor audience. The
/// observer pins the vault's owner direct and each member the owner added through it; once it
/// adopts a successor another member rooted, the member the owner added still fits the row
/// through the owner, as the pin the succeeded log gave it.
pub(super) fn carried(seed: Digest) -> Result<u64, String> {
    let mut vault = vault(seed, ROW, 4)?;
    let entries = &vault.deployment.entries;
    let length = u32::try_from(entries.len()).map_err(|error| error.to_string())?;
    let tip = decoded(&entries[entries.len() - 1].bytes)?
        .digest()
        .map_err(fail)?;
    let mut chain = Chain::new(&mut vault)?;
    let root = vault.deployment.root;
    let accounts: Vec<&Account> = std::iter::once(&vault.owner)
        .chain(vault.others.iter())
        .collect();
    let [creator, added, observer, ..] = vault.others.as_slice() else {
        return Err("an audience of fewer than three members".to_owned());
    };
    let members: Vec<&Account> = accounts
        .iter()
        .copied()
        .filter(|account| account.root().ok() != creator.root().ok())
        .collect();
    let mut entropy = seal::Entropy::new(seed);
    let held = member(
        &mut entropy,
        observer,
        Some(&vault.owner),
        &accounts,
        &vault.held,
        (root, &vault.key),
    )?;
    let mut device = Sealing::load(&observer.seed, "member2", held)?;
    let successor = forged(
        (&mut entropy, &mut chain),
        root,
        (creator, &members),
        Some(Op::Succeeds {
            root,
            length,
            tip,
            successions: 1,
            generations: generations(&vault.deployment.entries)?,
        }),
        observer,
    )?;
    chain.served(&mut device, "member2");
    let owner = vault.owner.root().map_err(fail)?;
    let added = added.root().map_err(fail)?;
    Ok(u64::from(
        root_of(&device) == Some(successor)
            && device.fits((TABLE, ROW), &added) == Some(vec![owner]),
    ))
}

/// A device's era at a log's tip, `(successions, removals)`, where it holds the log.
type Stated = Option<(u32, u32)>;

/// docs/spec/sync/keys.yaml, Trusted: member2's account pins `creator` direct, as a device that
/// holds no log the owner admitted the creator in trusts it, and the vault's copy of that account
/// log follows.
fn pinned(vault: &mut Vault, creator: Digest) -> Result<(), String> {
    let Some(observer) = vault.others.get_mut(2) else {
        return Err("an audience of fewer than three members".to_owned());
    };
    observer.pin(&[creator]).map_err(fail)?;
    let pinned = observer.root().map_err(fail)?;
    let mut held = KeyringsHeld::default();
    observer
        .held(&mut vault.entropy, false, &mut held)
        .map_err(fail)?;
    for (root, entries) in held.logs {
        if let Some((_, kept)) = vault.held.logs.iter_mut().find(|(each, _)| *each == root)
            && root == pinned
        {
            *kept = entries;
        }
    }
    Ok(())
}

/// What a device that first met the row at its successor holds beside the owner's, which
/// witnessed the succession: each one's era at the successor's tip and the ordinal it seals under,
/// whether each holds the successor, and whether the owner opens the newcomer's value.
struct Joined {
    eras: (Stated, Stated),
    ordinals: (Option<u32>, Option<u32>),
    rooted: bool,
    opened: bool,
}

/// docs/spec/sync/keys.yaml, Succeeded; docs/spec/sync/peers.yaml, Ranked: member2's device first
/// meets the row once member0 succeeded it, its store holding no log of the row's first root, as a
/// member invited past the split or a new device of a member holds it; the owner's device holds
/// the first root and adopts the successor. A frame's era and a value's ordinal are functions of
/// the logs both verified, so the two read one era at the successor's tip, seal under one ordinal,
/// and the owner opens what the newcomer sealed.
fn joined(seed: Digest, n: usize) -> Result<Joined, String> {
    let mut vault = vault(seed, ROW, n)?;
    let creator = vault
        .others
        .first()
        .ok_or("an audience with no members")?
        .root()
        .map_err(fail)?;
    pinned(&mut vault, creator)?;
    let mut chain = Chain::new(&mut vault)?;
    let root = vault.deployment.root;
    let entries = &vault.deployment.entries;
    let length = u32::try_from(entries.len()).map_err(|error| error.to_string())?;
    let tip = decoded(&entries.last().ok_or("an audience with no entries")?.bytes)?
        .digest()
        .map_err(fail)?;
    let generations = generations(entries)?;
    let accounts: Vec<&Account> = std::iter::once(&vault.owner)
        .chain(vault.others.iter())
        .collect();
    let [first, _, observer, ..] = vault.others.as_slice() else {
        return Err("an audience of fewer than three members".to_owned());
    };
    let members: Vec<&Account> = accounts
        .iter()
        .copied()
        .filter(|account| account.root().ok() != Some(creator))
        .collect();
    let mut entropy = seal::Entropy::new(seed);
    let mut owner = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    chain.served(&mut owner, "owner");
    let mut held = member(
        &mut entropy,
        observer,
        Some(&vault.owner),
        &accounts,
        &KeyringsHeld::default(),
        (root, &vault.key),
    )?;
    held.wraps.retain(|wrap| wrap.root != root);
    let mut newcomer = Sealing::load(&observer.seed, "member2", held)?;
    let mut successors = KeyringsHeld::default();
    let (log, key) = audience_with(
        &mut entropy,
        ROW,
        (
            first,
            Some(Op::Succeeds {
                root,
                length,
                tip,
                successions: 1,
                generations,
            }),
        ),
        &members,
        &mut successors,
    )
    .map_err(fail)?;
    let successor = log
        .first()
        .ok_or("a successor with no root")?
        .digest()
        .map_err(fail)?;
    let logged = successors
        .logs
        .into_iter()
        .find(|(held, _)| *held == successor)
        .map(|(_, entries)| entries)
        .ok_or("the successor's log")?;
    chain.succeed(root, logged)?;
    chain.wrap(&mut entropy, successor, &key, &vault.owner)?;
    chain.wrap(&mut entropy, successor, &key, observer)?;
    chain.served(&mut owner, "owner");
    waits(&mut newcomer, ROW);
    chain.served(&mut newcomer, "member2");
    let rooted = root_of(&owner) == Some(successor) && root_of(&newcomer) == Some(successor);
    let eras = (owner.era((TABLE, ROW)), newcomer.era((TABLE, ROW)));
    let ordinals = (sealed(&mut owner, ROW), sealed(&mut newcomer, ROW));
    chain.served(&mut owner, "owner");
    chain.served(&mut newcomer, "member2");
    let envelope = newcomer
        .seal((TABLE, ROW), FIELD, &Value::Null.encode())
        .ok();
    chain.served(&mut newcomer, "member2");
    let opened = envelope.is_some_and(|envelope| {
        if owner.open((TABLE, ROW), FIELD, &envelope).is_err() {
            chain.served(&mut owner, "owner");
        }
        owner.open((TABLE, ROW), FIELD, &envelope).is_ok()
    });
    Ok(Joined {
        eras,
        ordinals,
        rooted,
        opened,
    })
}

/// The newcomer's row, which `bench-core scale rooms` gates (docs/spec/sync/keys.yaml,
/// Succeeded): at an audience of `n` and `10n`, whether the device that first met the row past its
/// succession reads the era and seals under the ordinal the device that witnessed it does.
pub(super) fn newcomer(lines: &mut Vec<String>) -> Result<bool, String> {
    let sizes = (joined([96; 32], 10)?, joined([97; 32], 100)?);
    let wrong = |at: &Joined| {
        u64::from(!at.rooted)
            + u64::from(at.eras.0.is_none() || at.eras.0 != at.eras.1)
            + u64::from(at.ordinals.0.is_none() || at.ordinals.0 != at.ordinals.1)
            + u64::from(!at.opened)
    };
    let missed = (wrong(&sizes.0), wrong(&sizes.1));
    lines.push(super::super::gate(
        "sealer: a device that first meets a row past its succession, beside one that witnessed it",
        "differs",
        "checks",
        (10, 100),
        missed,
        "= 0: both hold the successor, read one era at its tip, seal under one ordinal, and the witness opens the newcomer's value",
        missed == (0, 0),
    ));
    let shown = |era: Option<(u32, u32)>| {
        era.map_or_else(
            || "none".to_owned(),
            |(successions, removals)| format!("({successions}, {removals})"),
        )
    };
    let numbered = |at: Option<u32>| at.map_or_else(|| "none".to_owned(), |at| at.to_string());
    for (label, at) in [("n", &sizes.0), ("10n", &sizes.1)] {
        lines.push(format!(
            "sealer: newcomer past a succession at {label}: both on the successor {}, era witness {} newcomer {}, ordinal witness {} newcomer {}, the witness opened the newcomer's value {}",
            at.rooted,
            shown(at.eras.0),
            shown(at.eras.1),
            numbered(at.ordinals.0),
            numbered(at.ordinals.1),
            at.opened,
        ));
    }
    Ok(missed == (0, 0))
}

/// One entry of a split's answer: the account whose device signs it, and the signer it names
/// in place of that device where one is given.
type Signed<'a> = (&'a Account, Option<[u8; 32]>);

/// Which accounts a split's successor adds, of those whose devices an answer held apart from the
/// kept tip: a member's device named as the signer of an entry another device signed; a member's
/// one entry in the tip's place, an honest member's losing append replayed; a member's entry
/// extending another member's there; and an entry in the tip's place by the device that signed the
/// kept tip, two entries on one `prev`.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Evidence {
    named: u64,
    lost: u64,
    extended: u64,
    extender: u64,
    equivocated: u64,
}

/// arch/review-seal-3.md, M4 (docs/spec/sync/keys.yaml, Succeeded): member0's device answered a
/// split of an audience of `n`, as each case of [`Evidence`] holds it, and rooted its successor:
/// whether that successor adds each case's account.
fn evidence(seed: Digest, n: usize) -> Result<Evidence, String> {
    let vault = vault(seed, ROW, n)?;
    let accounts: Vec<&Account> = std::iter::once(&vault.owner)
        .chain(vault.others.iter())
        .collect();
    let [first, second, .., forger] = vault.others.as_slice() else {
        return Err("an audience of fewer than three members".to_owned());
    };
    let tip = vault
        .deployment
        .entries
        .last()
        .ok_or("an audience with no entries")?;
    let signer = decoded(&tip.bytes)?.body.signer;
    let keeper = accounts
        .iter()
        .copied()
        .find(|each| each.device.key() == signer)
        .ok_or("the kept tip's signer")?;
    let mut entropy = seal::Entropy::new(seed);
    let cases: [(&[Signed<'_>], &[&Account]); 4] = [
        (&[(forger, Some(second.device.key()))], &[second]),
        (&[(forger, None)], &[forger]),
        (&[(second, None), (forger, None)], &[second, forger]),
        (&[(keeper, None)], &[keeper]),
    ];
    let mut added = Vec::with_capacity(5);
    for (chain, wanted) in cases {
        let held = member(
            &mut entropy,
            first,
            Some(&vault.owner),
            &accounts,
            &vault.held,
            (vault.deployment.root, &vault.key),
        )?;
        let mut device = Sealing::load(&first.seed, "member0", held)?;
        split(&mut device, &vault, chain)?;
        device.reroot()?;
        let wanted: Vec<Digest> = wanted
            .iter()
            .map(|each| each.root())
            .collect::<Result<_, _>>()
            .map_err(fail)?;
        let mut found = vec![0; wanted.len()];
        for append in appended(&mut device) {
            let Some(Value::Array(entries)) = append.args.get("entries") else {
                continue;
            };
            for bytes in entries {
                let Value::Bytes(bytes) = bytes else {
                    continue;
                };
                if let Op::Add { member, .. } = decoded(bytes)?.body.op
                    && let Some(at) = wanted.iter().position(|each| *each == member.key)
                {
                    found[at] += 1;
                }
            }
        }
        added.extend(found);
    }
    let [named, lost, extended, extending, equivocated] = added.as_slice() else {
        return Err("a case's successor".to_owned());
    };
    Ok(Evidence {
        named: *named,
        lost: *lost,
        extended: *extended,
        extender: *extending,
        equivocated: *equivocated,
    })
}

/// What one gap of a successor rooted at a shorter prefix counted, at the witness that verified
/// the old log past it (docs/spec/sync/keys.yaml, Reappended).
#[derive(Clone, Copy, Default)]
struct Reappended {
    /// Whether the witness adopted the successor, sealed under it, and names each removed member
    /// a member of it no longer, its newest generation keyed past every removal.
    adopted: u64,
    sealed: u64,
    removed: u64,
    rotated: u64,
    /// The witness's re-appends: its appends, the entries they carried, their wraps and bytes,
    /// and the entries it dropped.
    appends: u64,
    entries: u64,
    wraps: u64,
    bytes: u64,
    dropped: u64,
    /// A second witness holding the same old log: the entries it re-appended after the first.
    again: u64,
}

/// The witness's re-appends, each answered as the deployment admits it and its reads served,
/// counted, until a round appends nothing.
fn rounds(
    device: &mut Sealing,
    chain: &mut Chain,
    gap: usize,
    at: &mut Reappended,
) -> Result<(), String> {
    for _ in 0..(4 * gap + 4) {
        device.reappend()?;
        let sent = appended(device);
        if sent.is_empty() {
            break;
        }
        let mut answers = Vec::with_capacity(sent.len());
        for append in &sent {
            at.appends += 1;
            if let Some(Value::Array(entries)) = append.args.get("entries") {
                at.entries += u64::try_from(entries.len()).unwrap_or(u64::MAX);
            }
            if let Some(Value::Array(wraps)) = append.args.get("wraps") {
                at.wraps += u64::try_from(wraps.len()).unwrap_or(u64::MAX);
            }
            at.bytes += u64::try_from(Value::Object(append.args.clone()).encode().len())
                .unwrap_or(u64::MAX);
            answers.push(remote::KeyringAnswer::Appended {
                id: append.id,
                result: chain.admitted(&append.args),
            });
        }
        device.answer(answers);
        chain.served(device, "member2");
    }
    Ok(())
}

/// docs/spec/sync/keys.yaml, Reappended: the owner removes `gap` members of an audience of `n`,
/// each past a fresh generation; a member device that verified the log so far meets a successor
/// another member rooted at the log's length before them, adopts it, re-appends each removal and
/// its rotation, and seals under it; the owner, a second witness, re-appends nothing again.
fn reappended(seed: Digest, n: usize, gap: usize) -> Result<Reappended, String> {
    let mut at = Reappended::default();
    let mut vault = vault(seed, ROW, n)?;
    let entries = vault.deployment.entries.clone();
    let length = u32::try_from(entries.len()).map_err(|error| error.to_string())?;
    let tip = decoded(&entries[entries.len() - 1].bytes)?
        .digest()
        .map_err(fail)?;
    let generations = generations(&entries)?;
    let mut chain = Chain::new(&mut vault)?;
    let root = vault.deployment.root;
    let accounts: Vec<&Account> = std::iter::once(&vault.owner)
        .chain(vault.others.iter())
        .collect();
    let [creator, _, witness, ..] = vault.others.as_slice() else {
        return Err("an audience of fewer than three members".to_owned());
    };
    let removed: Vec<&Account> = vault.others.iter().skip(3).take(gap).collect();
    if removed.len() != gap {
        return Err("an audience of too few members for its gap".to_owned());
    }
    let mut entropy = seal::Entropy::new(seed);
    let held = member(
        &mut entropy,
        witness,
        Some(&vault.owner),
        &accounts,
        &vault.held,
        (root, &vault.key),
    )?;
    let mut device = Sealing::load(&witness.seed, "member2", held)?;
    let mut owner = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    chain.served(&mut owner, "owner");
    for each in 0..gap {
        owner.remove((TABLE, ROW), &format!("member{}", each + 3))?;
        chain.served(&mut owner, "owner");
    }
    chain.served(&mut device, "member2");
    let members: Vec<&Account> = accounts
        .iter()
        .copied()
        .filter(|account| account.root().ok() != creator.root().ok())
        .collect();
    let successor = forged(
        (&mut entropy, &mut chain),
        root,
        (creator, &members),
        Some(Op::Succeeds {
            root,
            length,
            tip,
            successions: 1,
            generations,
        }),
        witness,
    )?;
    chain.served(&mut device, "member2");
    let (before, _) = device.reappended();
    rounds(&mut device, &mut chain, gap, &mut at)?;
    let (after, dropped) = device.reappended();
    at.dropped = dropped.iter().sum();
    at.adopted = u64::from(root_of(&device) == Some(successor));
    at.sealed = u64::from(sealed(&mut device, ROW).is_some() && at.adopted == 1);
    for account in &removed {
        let named = device.names((TABLE, ROW), &account.root().map_err(fail)?);
        at.removed += u64::from(named.is_some_and(|(member, _)| !member));
        at.rotated += u64::from(named.is_some_and(|(_, removing)| !removing));
    }
    let entries = at.entries;
    if entries != after - before {
        return Err(format!(
            "the witness counted {} re-appends, its appends carried {entries}",
            after - before
        ));
    }
    chain.served(&mut owner, "owner");
    owner.reappend()?;
    at.again = u64::try_from(appended(&mut owner).len()).unwrap_or(u64::MAX);
    Ok(at)
}

fn succeeded(seed: u8, n: usize) -> Result<Succeeded, String> {
    let mut at = Succeeded::default();
    race([seed; 32], n, &mut at)?;
    refused([seed.wrapping_add(1); 32], n, &mut at)?;
    Ok(at)
}

/// docs/spec/sync/keys.yaml, Reappended: once a witness adopted a successor rooted before the
/// owner's `Remove` of member3, the successor's creator signs a re-append naming that `Remove`
/// ahead of the witness's own: as that `Remove` (the control), or as the `Remove` of another
/// member; or, `skipped` (review 4, B4-4), the owner's later `Remove` of member4 as itself,
/// passing over member3's; whether the witness took it, the member it removes no longer named.
fn misreappended(seed: Digest, carried: bool, skipped: bool) -> Result<u64, String> {
    let mut vault = vault(seed, ROW, 8)?;
    let entries = vault.deployment.entries.clone();
    let length = u32::try_from(entries.len()).map_err(|error| error.to_string())?;
    let tip = decoded(&entries[entries.len() - 1].bytes)?
        .digest()
        .map_err(fail)?;
    let generations = generations(&entries)?;
    let mut chain = Chain::new(&mut vault)?;
    let root = vault.deployment.root;
    let accounts: Vec<&Account> = std::iter::once(&vault.owner)
        .chain(vault.others.iter())
        .collect();
    let [creator, _, witness, _, _, other, ..] = vault.others.as_slice() else {
        return Err("an audience of fewer than six members".to_owned());
    };
    let mut entropy = seal::Entropy::new(seed);
    let held = member(
        &mut entropy,
        witness,
        Some(&vault.owner),
        &accounts,
        &vault.held,
        (root, &vault.key),
    )?;
    let mut device = Sealing::load(&witness.seed, "member2", held)?;
    let mut owner = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    chain.served(&mut owner, "owner");
    owner.remove((TABLE, ROW), "member3")?;
    chain.served(&mut owner, "owner");
    if skipped {
        owner.remove((TABLE, ROW), "member4")?;
        chain.served(&mut owner, "owner");
    }
    chain.served(&mut device, "member2");
    let members: Vec<&Account> = accounts
        .iter()
        .copied()
        .filter(|account| account.root().ok() != creator.root().ok())
        .collect();
    let successor = forged(
        (&mut entropy, &mut chain),
        root,
        (creator, &members),
        Some(Op::Succeeds {
            root,
            length,
            tip,
            successions: 1,
            generations,
        }),
        witness,
    )?;
    chain.served(&mut device, "member2");
    if root_of(&device) != Some(successor) {
        return Err("the witness did not adopt the successor".to_owned());
    }
    let past = if skipped { 2 } else { 0 };
    let removal = decoded(
        &chain
            .logs
            .get(&root)
            .and_then(|log| log.entries.get(entries.len() + past))
            .ok_or("no entry past the successor's prefix")?
            .bytes,
    )?;
    let target = match (&removal.body.op, carried) {
        (Op::Remove { member }, true) => member.clone(),
        (Op::Remove { .. }, false) => Member {
            kind: Kind::Account,
            key: other.root().map_err(fail)?,
        },
        _ => return Err("the entry past the prefix is no `Remove`".to_owned()),
    };
    let entry = Entry::reappended(
        &creator.device,
        chain.logs.get(&successor).ok_or("the successor")?.head()?,
        Some(creator.anchor().map_err(fail)?),
        Op::Remove {
            member: target.clone(),
        },
        Some(Anchor {
            length: length + 1 + u32::try_from(past).map_err(|error| error.to_string())?,
            tip: removal.digest().map_err(fail)?,
        }),
    )
    .map_err(fail)?;
    let mut args = value::Object::with_capacity(4);
    args.insert("root", Value::String(Hex::encode(&successor)));
    args.insert(
        "entries",
        Value::Array(vec![Value::Bytes(encoded(&entry, Entry::encode))]),
    );
    args.insert("wraps", Value::Array(Vec::new()));
    args.insert("senders", Value::Array(Vec::new()));
    chain.append(&args)?;
    chain.served(&mut device, "member2");
    Ok(u64::from(
        device.names((TABLE, ROW), &target.key) == Some((false, true)),
    ))
}

/// The re-appends' gate and counted lines, at a gap of 1 and 10 removals, and whether they hold.
fn gaps(lines: &mut Vec<String>) -> Result<bool, String> {
    let gaps = (reappended([96; 32], 16, 1)?, reappended([97; 32], 16, 10)?);
    let carried = |at: &Reappended, gap: u64| {
        at.adopted == 1 && at.sealed == 1 && at.removed == gap && at.rotated == gap && at.again == 0
    };
    let reappends = carried(&gaps.0, 1) && carried(&gaps.1, 10);
    lines.push(super::super::gate(
        "sealer: a successor rooted at a shorter prefix, adopted by a witness holding g entries past it",
        "re-appended",
        "entries",
        (1, 10),
        (gaps.0.entries, gaps.1.entries),
        "the witness adopts, seals under it, every removal it held applied and keyed past, a second witness re-appends none",
        reappends,
    ));
    for (label, at) in [("1", &gaps.0), ("10", &gaps.1)] {
        lines.push(format!(
            "sealer: re-append at a gap of {label} removals: adopted {}, sealed {}, removals applied {}, keyed past {}; appends {}, entries {}, wraps {}, bytes {}, dropped {}; a second witness's appends {}",
            at.adopted,
            at.sealed,
            at.removed,
            at.rotated,
            at.appends,
            at.entries,
            at.wraps,
            at.bytes,
            at.dropped,
            at.again,
        ));
    }
    let taken = (
        misreappended([98; 32], true, false)?,
        misreappended([99; 32], false, false)?,
        misreappended([100; 32], true, true)?,
    );
    lines.push(super::super::gate(
        "sealer: a re-append whose op is not the held old entry's, at a witness holding it",
        "taken",
        "entries",
        (1, 1),
        (taken.1, taken.1),
        "= 0: refused, the member it names still a member; the re-append of the held `Remove` taken 1",
        taken.0 == 1 && taken.1 == 0,
    ));
    lines.push(super::super::gate(
        "sealer: a re-append passing over a `Remove` of a member the successor names, at a witness holding it",
        "taken",
        "entries",
        (1, 1),
        (taken.2, taken.2),
        "= 0: refused, the member its `Remove` names still a member",
        taken.2 == 0,
    ));
    lines.push(format!(
        "sealer: a re-append the creator signed naming the old log's `Remove`: as that `Remove` taken {}, as the `Remove` of another member taken {}, the later `Remove` passing over it taken {}",
        taken.0, taken.1, taken.2,
    ));
    Ok(reappends && taken == (1, 0, 0))
}

/// The successions' gate and counted lines, and whether they hold.
/// A member device split from the vault's audience whose successor the deployment refused: the
/// appends it sends while reads of the old log answer the state it was refused against, those it
/// sends once a read answers the log as the deployment holds it, which admits its appends with no
/// other successor landed, and whether it then seals under a successor (docs/spec/sync/keys.yaml,
/// Succeeded).
fn refused_successor(seed: Digest, n: usize) -> Result<(u64, u64, bool), String> {
    let mut vault = vault(seed, ROW, n)?;
    let mut chain = Chain::new(&mut vault)?;
    let accounts: Vec<&Account> = std::iter::once(&vault.owner)
        .chain(vault.others.iter())
        .collect();
    let root = vault.deployment.root;
    let [first, .., forger] = vault.others.as_slice() else {
        return Err("an audience of fewer than two members".to_owned());
    };
    let mut entropy = seal::Entropy::new(seed);
    let held = member(
        &mut entropy,
        first,
        Some(&vault.owner),
        &accounts,
        &vault.held,
        (root, &vault.key),
    )?;
    let mut a = Sealing::load(&first.seed, "member0", held)?;
    split(&mut a, &vault, &[(forger, None)])?;
    a.reroot()?;
    let refused: Vec<remote::KeyringAnswer> = appended(&mut a)
        .iter()
        .map(|append| remote::KeyringAnswer::Appended {
            id: append.id,
            result: Err(remote::KeyringRefusal::plain("refused".to_owned())),
        })
        .collect();
    if refused.is_empty() {
        return Err("a split device that appended no successor".to_owned());
    }
    a.answer(refused);
    let mut same = 0;
    for _ in 0..4 {
        split(&mut a, &vault, &[(forger, None)])?;
        a.reroot()?;
        same += u64::try_from(appended(&mut a).len()).unwrap_or(u64::MAX);
    }
    let mut moved = 0;
    for _ in 0..4 {
        a.reroot()?;
        moved += chain.served(&mut a, "member0");
    }
    let succeeded = root_of(&a).is_some_and(|held| held != root) && sealed(&mut a, ROW).is_some();
    Ok((same, moved, succeeded))
}

fn refusals(lines: &mut Vec<String>) -> Result<bool, String> {
    let (same, moved, resealed) = refused_successor([94; 32], 10)?;
    let rerooted = same == 0 && moved == 1 && resealed;
    lines.push(super::super::gate(
        "sealer: a split audience's refused successor, the old log read again",
        "signed",
        "appends",
        (0, 1),
        (same, moved),
        "= 0 while the read answers the state it was refused against, then 1 and sealed",
        rerooted,
    ));
    lines.push(format!(
        "sealer: a refused successor: appends while reads answer the refused state {same}; once a read answers the log moved {moved}; then sealed under a successor {resealed}"
    ));
    Ok(rerooted)
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let rerooted = refusals(lines)?;
    let sizes = (succeeded(90, 10)?, succeeded(92, 100)?);
    let recovered = |at: &Succeeded| {
        at.before == 0
            && at.after == 1
            && at.waited == 1
            && at.appends == (1, 1)
            && at.roots == 2
            && at.adopted == 3
            && at.opened == 2
    };
    let held = recovered(&sizes.0) && recovered(&sizes.1);
    lines.push(super::super::gate(
        "sealer: a split audience of n ended by its successor",
        "sealed",
        "devices",
        (10, 100),
        (sizes.0.adopted, sizes.1.adopted),
        "= 3 (the two racing successors' devices and one never split), the split device's seal 0 then 1",
        held,
    ));
    let taken = |at: &Succeeded| {
        at.tip + at.stranger + at.omitted + at.untrusted + at.unbound + at.miscounted
    };
    let refused = (taken(&sizes.0), taken(&sizes.1));
    let controls = sizes.0.trusted == 1 && sizes.1.trusted == 1;
    lines.push(super::super::gate(
        "sealer: successors of an audience of n a device must not adopt",
        "taken",
        "cases",
        (10, 100),
        refused,
        "= 0, and the trusted control 1",
        refused == (0, 0) && controls,
    ));
    let forged = (evidence([94; 32], 10)?, evidence([95; 32], 100)?);
    let expected = Evidence {
        named: 1,
        lost: 1,
        extended: 1,
        extender: 0,
        equivocated: 0,
    };
    let kept = forged.0 == expected && forged.1 == expected;
    let wrong = |at: &Evidence| {
        u64::from(at.named != 1)
            + u64::from(at.lost != 1)
            + u64::from(at.extended != 1)
            + at.extender
            + at.equivocated
    };
    lines.push(super::super::gate(
        "sealer: a split's evidence: a named device, a losing append replayed, an entry extending another's, two entries on one prev",
        "misjudged",
        "members",
        (10, 100),
        (wrong(&forged.0), wrong(&forged.1)),
        "= 0: the named member, the losing appender and the member extended added to the successor; the extender and the equivocator left out",
        kept,
    ));
    for (label, at) in [("n", forged.0), ("10n", forged.1)] {
        lines.push(format!(
            "sealer: split evidence at {label}, added to the successor: the member named as a signer {}, the losing appender {}, the member extended {}, its extender {}, the kept tip's signer apart on its prev {}",
            at.named, at.lost, at.extended, at.extender, at.equivocated,
        ));
    }
    for (label, at) in [("n", &sizes.0), ("10n", &sizes.1)] {
        lines.push(format!(
            "sealer: succession at {label}: the split device sealed before its successor {}, waited online {}, sealed under the row's next generation once answered {}; its successor's append {} entries, {} adds, {} wraps, {} bytes encoded; racing appends {} and {}, roots {}, devices sealing under the one successor {}; old and new values the unsplit device opened {}; taken: another tip at a held length {}, adding a non-member {}, leaving out a member {}, by an untrusted creator {}, with no Succeeds {}, stating another succession {}; the trusted control {}",
            at.before,
            at.waited,
            at.after,
            at.entries,
            at.adds,
            at.wraps,
            at.bytes,
            at.appends.0,
            at.appends.1,
            at.roots,
            at.adopted,
            at.opened,
            at.tip,
            at.stranger,
            at.omitted,
            at.untrusted,
            at.unbound,
            at.miscounted,
            at.trusted,
        ));
    }
    let reappends = gaps(lines)?;
    Ok(rerooted && held && refused == (0, 0) && controls && kept && reappends)
}
