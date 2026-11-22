//! The `sealer` row's successions: a split audience ended by a member device's successor, two
//! successors racing, and the successors a device must not adopt, each at an audience of `n` and
//! `10n` members and counted by what the devices signed, sealed and adopted
//! (docs/spec/sync/keys.yaml, Split, Succeeded).

use std::collections::BTreeMap;

use seal::layout::{Entry, Kind, Member, Name, Op, Wrap};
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
            let log = Deployment {
                root: *root,
                entries: entries.clone(),
            };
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
                    name: Name::Audience { row, .. },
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
        let wrap = seal::wrap(entropy, &root, &account.public, key).map_err(fail)?;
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
        self.logs.insert(root, Deployment { root, entries: log });
        Ok(root)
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
                                    name: Name::Audience { row, .. },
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
            let mut log = Deployment {
                root,
                entries: vec![held],
            };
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
                    result: self.append(&append.args),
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

/// The vault's audience log as `forger`'s device rewrote its tip: an answer that holds another
/// entry at the kept tip's place, splitting the log (docs/spec/sync/keys.yaml, Split).
fn split(
    device: &mut Sealing,
    vault: &Vault,
    forger: &Account,
    named: Option<[u8; 32]>,
) -> Result<(), String> {
    let entries = &vault.deployment.entries;
    let tip = entries.len() - 1;
    let prev = decoded(&entries[tip - 1].bytes)?.digest().map_err(fail)?;
    let mut apart = Entry::signed(
        &forger.device,
        prev,
        Op::Add {
            member: Member {
                kind: Kind::Account,
                key: [7; 32],
            },
            recipient: None,
        },
    )
    .map_err(fail)?;
    if let Some(named) = named {
        apart.body.signer = named;
    }
    let mut answered: Vec<Value> = entries
        .iter()
        .enumerate()
        .map(|(at, held)| entry_answer(at, held))
        .collect();
    answered[tip] = entry_answer(
        tip,
        &KeyringEntry {
            bytes: encoded(&apart, Entry::encode),
            recipients: Vec::new(),
        },
    );
    let mut answer = value::Object::with_capacity(2);
    answer.insert("length", number(entries.len()));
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
    /// The successors a device must not adopt, taken: not on its kept tip, adding a non-member,
    /// by a creator it does not trust, and one with no `Succeeds`; and the trusted control.
    tip: u64,
    stranger: u64,
    untrusted: u64,
    unbound: u64,
    trusted: u64,
}

fn root_of(device: &Sealing) -> Option<Digest> {
    device.sealing_root((TABLE, ROW)).0
}

fn appended(device: &mut Sealing) -> Vec<remote::KeyringAppend> {
    device.appends()
}

/// Two member devices split, each appending a successor, answered in order, and a device that
/// never split reading the one the deployment names.
fn race(seed: Digest, n: usize, at: &mut Succeeded) -> Result<(), String> {
    let mut vault = vault(seed, ROW, n)?;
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

    split(&mut a, &vault, forger, None)?;
    split(&mut b, &vault, forger, None)?;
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
                result: chain.append(&append.args),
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
    let earlier = decoded(&entries[entries.len() - 2].bytes)?
        .digest()
        .map_err(fail)?;
    let tip = decoded(&entries[entries.len() - 1].bytes)?
        .digest()
        .map_err(fail)?;
    let mut cases = BTreeMap::new();
    for (case, trusting) in [
        ("tip", true),
        ("stranger", true),
        ("untrusted", false),
        ("unbound", true),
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
            chain.logs.insert(root, Deployment { root, entries });
        }
        let accounts: Vec<&Account> = std::iter::once(&vault.owner)
            .chain(vault.others.iter())
            .collect();
        let [creator, _, observer, ..] = vault.others.as_slice() else {
            return Err("an audience of fewer than three members".to_owned());
        };
        let mut members: Vec<&Account> = accounts
            .iter()
            .copied()
            .filter(|account| account.root().ok() != creator.root().ok())
            .collect();
        if case == "stranger" {
            members.push(&stranger);
        }
        let succeeds = |length: u32, tip: Digest| Op::Succeeds { root, length, tip };
        let bound = match case {
            "tip" => Some(succeeds(length - 1, earlier)),
            "unbound" => None,
            _ => Some(succeeds(length, tip)),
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
    at.untrusted = taken("untrusted");
    at.unbound = taken("unbound");
    at.trusted = taken("trusted");
    Ok(())
}

/// arch/review-seal-3.md, M4: member0's device answered a split whose entry in its tip's place
/// names member1's device as its signer, though another device signed it: whether member0's
/// successor adds member1, and whether it adds the device that did sign a split's entry.
fn evidence(seed: Digest, n: usize) -> Result<(u64, u64), String> {
    let vault = vault(seed, ROW, n)?;
    let accounts: Vec<&Account> = std::iter::once(&vault.owner)
        .chain(vault.others.iter())
        .collect();
    let [first, second, .., forger] = vault.others.as_slice() else {
        return Err("an audience of fewer than three members".to_owned());
    };
    let mut entropy = seal::Entropy::new(seed);
    let mut added = [0; 2];
    for (at, named) in [Some(second.device.key()), None].into_iter().enumerate() {
        let held = member(
            &mut entropy,
            first,
            Some(&vault.owner),
            &accounts,
            &vault.held,
            (vault.deployment.root, &vault.key),
        )?;
        let mut device = Sealing::load(&first.seed, "member0", held)?;
        split(&mut device, &vault, forger, named)?;
        device.reroot()?;
        let wanted = if named.is_some() { second } else { forger };
        let wanted = wanted.root().map_err(fail)?;
        for append in appended(&mut device) {
            let Some(Value::Array(entries)) = append.args.get("entries") else {
                continue;
            };
            for bytes in entries {
                let Value::Bytes(bytes) = bytes else {
                    continue;
                };
                if let Op::Add { member, .. } = decoded(bytes)?.body.op
                    && member.key == wanted
                {
                    added[at] += 1;
                }
            }
        }
    }
    Ok((added[0], added[1]))
}

fn succeeded(seed: u8, n: usize) -> Result<Succeeded, String> {
    let mut at = Succeeded::default();
    race([seed; 32], n, &mut at)?;
    refused([seed.wrapping_add(1); 32], n, &mut at)?;
    Ok(at)
}

/// The successions' gate and counted lines, and whether they hold.
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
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
    let taken = |at: &Succeeded| at.tip + at.stranger + at.untrusted + at.unbound;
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
    let kept = forged.0 == (1, 0) && forged.1 == (1, 0);
    lines.push(super::super::gate(
        "sealer: a split's evidence naming a member's device it was not signed by",
        "dropped",
        "members",
        (10, 100),
        (1 - forged.0.0.min(1), 1 - forged.1.0.min(1)),
        "= 0: the named member added to the successor, the device that signed apart left out",
        kept,
    ));
    lines.push(format!(
        "sealer: forged split evidence: the named member added to the successor n {} 10n {}; the signer of real evidence added n {} 10n {}",
        forged.0.0, forged.1.0, forged.0.1, forged.1.1,
    ));
    for (label, at) in [("n", &sizes.0), ("10n", &sizes.1)] {
        lines.push(format!(
            "sealer: succession at {label}: the split device sealed before its successor {}, waited online {}, sealed under the row's next generation once answered {}; its successor's append {} entries, {} adds, {} wraps, {} bytes encoded; racing appends {} and {}, roots {}, devices sealing under the one successor {}; old and new values the unsplit device opened {}; taken: not on the kept tip {}, adding a non-member {}, by an untrusted creator {}, with no Succeeds {}; the trusted control {}",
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
            at.untrusted,
            at.unbound,
            at.trusted,
        ));
    }
    Ok(held && refused == (0, 0) && controls && kept)
}
