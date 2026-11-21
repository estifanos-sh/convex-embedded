//! The `sealer` row: the device's own keys (`kernel::Sealing`, the core's path, with no store and
//! no deployment) at `n` and `10n`, each act counted by what the keys did (entries verified, keys
//! unwrapped, values opened, keys wrapped), and the `gate` lines `run.ts --race scale` reads
//! (docs/spec/sync/keys.yaml, Held; docs/spec/fields/sealed.yaml, Delivered):
//!
//! - a reopen, offline, of `n` audiences: every log verified once and one unwrap an audience, so
//!   it grows with the audiences held and their entries, never their product;
//! - `n` values opened: one AEAD open a value, and one sender unwrapped once;
//! - one value opened in an audience of `n` members: one open, whatever its log's length;
//! - a log of `n` members extended by one entry: one verify;
//! - a member added to an audience of `n`: one wrap.
//!
//! A removal re-keys every remaining member, linear in them once a removal: the `seal` row's
//! `remove a member`.

use kernel::Sealing;
use seal::layout::{Entry, Kind, Member, Name, Op, Sender, Wrap};
use seal::{Device, Entropy, Key, Recipient, SealError};
use storage::{KeyringEntry, KeyringRecipient, KeyringSender, KeyringWrap, KeyringsHeld};
use value::{Digest, Hex, Value, Writer};

const TABLE: &str = "vaults";
const FIELD: (&str, &str) = ("secrets", "salary");

fn encoded<T>(item: &T, encode: fn(&T, &mut Writer)) -> Vec<u8> {
    let mut out = Writer::new();
    encode(item, &mut out);
    out.finish()
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "the error `map_err` hands on, shown"
)]
fn fail(error: SealError) -> String {
    error.to_string()
}

/// An account of one device: its seed, its log and its newest key's public half.
struct Account {
    seed: Digest,
    device: Device,
    log: Vec<Entry>,
    key: Key,
    public: [u8; 32],
}

impl Account {
    fn new(entropy: &mut Entropy, user: &str) -> Result<Self, SealError> {
        let seed = entropy.draw();
        let device = Device::new(&seed)?;
        let root = Entry::signed(
            &device,
            [0; 32],
            Op::Root {
                name: Name::Account {
                    user: user.to_owned(),
                },
                member: Member {
                    kind: Kind::Device,
                    key: device.key(),
                },
            },
        )?;
        let key = Key::fresh(entropy)?;
        let public = *key.holder()?.public();
        let members = seal::committed(&[Self::recipient(&device)])?;
        let first = Entry::signed(
            &device,
            root.digest()?,
            Op::Key {
                id: *key.id(),
                recipient: public,
                members,
                prev: None,
            },
        )?;
        Ok(Self {
            seed,
            device,
            log: vec![root, first],
            key,
            public,
        })
    }

    fn recipient(device: &Device) -> Recipient {
        Recipient {
            member: Member {
                kind: Kind::Device,
                key: device.key(),
            },
            recipient: *device.holder().public(),
        }
    }

    fn root(&self) -> Result<Digest, SealError> {
        self.log
            .first()
            .ok_or(SealError::Malformed("an account with no root"))?
            .digest()
    }

    /// Its log as a store holds it, and, for the device's own account, its wrap.
    fn held(
        &self,
        entropy: &mut Entropy,
        own: bool,
        held: &mut KeyringsHeld,
    ) -> Result<(), SealError> {
        let root = self.root()?;
        let recipient = Self::recipient(&self.device);
        let entries = self
            .log
            .iter()
            .enumerate()
            .map(|(at, entry)| KeyringEntry {
                bytes: encoded(entry, Entry::encode),
                recipients: if at == 1 {
                    vec![KeyringRecipient {
                        kind: 0,
                        member: recipient.member.key,
                        recipient: recipient.recipient,
                    }]
                } else {
                    Vec::new()
                },
            })
            .collect();
        held.logs.push((root, entries));
        if own {
            let wrap = seal::wrap(entropy, &root, &recipient.recipient, &self.key)?;
            held.wraps.push(KeyringWrap {
                root,
                key: *self.key.id(),
                member: recipient.member.key,
                recipient: recipient.recipient,
                bytes: encoded(&wrap, Wrap::encode),
            });
        }
        Ok(())
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one audience as the owner's store holds it: log, wrap and sender record"
)]
/// An audience `owner` roots with `members`, its first key wrapped to each, as the store of the
/// owner's device holds it: its log, the owner's wrap, and the owner device's sender record.
fn audience(
    entropy: &mut Entropy,
    row: &str,
    owner: &Account,
    members: &[&Account],
    held: &mut KeyringsHeld,
) -> Result<(Vec<Entry>, Key), SealError> {
    let own = owner.root()?;
    let mut ops = vec![Op::Root {
        name: Name::Audience {
            table: TABLE.to_owned(),
            row: row.to_owned(),
        },
        member: Member {
            kind: Kind::Account,
            key: own,
        },
    }];
    let mut recipients = vec![Recipient {
        member: Member {
            kind: Kind::Account,
            key: own,
        },
        recipient: owner.public,
    }];
    for member in members {
        let root = member.root()?;
        ops.push(Op::Add {
            member: Member {
                kind: Kind::Account,
                key: root,
            },
            recipient: None,
        });
        recipients.push(Recipient {
            member: Member {
                kind: Kind::Account,
                key: root,
            },
            recipient: member.public,
        });
    }
    recipients.sort_by_key(|each| each.member.key);
    let key = Key::fresh(entropy)?;
    let holder = key.holder()?;
    ops.push(Op::Key {
        id: *key.id(),
        recipient: *holder.public(),
        members: seal::committed(&recipients)?,
        prev: None,
    });
    let mut log: Vec<Entry> = Vec::new();
    for op in ops {
        let prev = match log.last() {
            Some(last) => last.digest()?,
            None => [0; 32],
        };
        log.push(Entry::signed(&owner.device, prev, op)?);
    }
    let root = log
        .first()
        .ok_or(SealError::Malformed("an audience with no root"))?
        .digest()?;
    let last = log.len() - 1;
    let filed: Vec<KeyringRecipient> = recipients
        .iter()
        .map(|each| KeyringRecipient {
            kind: 3,
            member: each.member.key,
            recipient: each.recipient,
        })
        .collect();
    held.logs.push((
        root,
        log.iter()
            .enumerate()
            .map(|(at, entry)| KeyringEntry {
                bytes: encoded(entry, Entry::encode),
                recipients: if at == last {
                    filed.clone()
                } else {
                    Vec::new()
                },
            })
            .collect(),
    ));
    let wrap = seal::wrap(entropy, &root, &owner.public, &key)?;
    held.wraps.push(KeyringWrap {
        root,
        key: *key.id(),
        member: own,
        recipient: owner.public,
        bytes: encoded(&wrap, Wrap::encode),
    });
    let sender = Key::fresh(entropy)?;
    let writer: [u8; 16] = entropy.bytes();
    let record = Sender::signed(
        &owner.device,
        entropy,
        &root,
        (key.id(), holder.public()),
        &writer,
        &sender,
    )?;
    held.senders.push(KeyringSender {
        root,
        key: *key.id(),
        sender: Hex::encode(sender.id()),
        bytes: encoded(&record, Sender::encode),
    });
    Ok((log, key))
}

fn row(at: usize) -> String {
    format!("row{at}")
}

/// What one reopen and one round of acts counted at one size.
#[derive(Clone, Copy, Default)]
struct Counted {
    reopen_verified: u64,
    reopen_unwrapped: u64,
    values_opened: u64,
    values_unwrapped: u64,
    wide_opened: u64,
    wide_reopen_unwrapped: u64,
    extend_verified: u64,
    add_wrapped: u64,
}

fn delta(after: [u64; 5], before: [u64; 5], at: usize) -> u64 {
    after[at] - before[at]
}

const VERIFIED: usize = 0;
const UNWRAPPED: usize = 1;
const OPENED: usize = 2;
const WRAPPED: usize = 4;

fn size(seed: Digest, n: usize) -> Result<Counted, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let others: Vec<Account> = (0..2)
        .map(|at| Account::new(&mut entropy, &format!("other{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let mut counted = Counted::default();

    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for other in &others {
        other.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    let members: Vec<&Account> = others.iter().collect();
    for at in 0..n {
        audience(&mut entropy, &row(at), &owner, &members, &mut held).map_err(fail)?;
    }
    let mut keys = Sealing::load(&owner.seed, "owner", held)?;
    let loaded = keys.counted();
    counted.reopen_verified = loaded[VERIFIED];
    counted.reopen_unwrapped = loaded[UNWRAPPED];

    let first = row(0);
    let mut envelopes = Vec::with_capacity(n * 10);
    for at in 0..n * 10 {
        let plain = Value::Float64(f64::from(u32::try_from(at).unwrap_or(u32::MAX))).encode();
        envelopes.push(keys.seal((TABLE, &first), FIELD, &plain)?);
    }
    let before = keys.counted();
    for envelope in &envelopes {
        keys.open((TABLE, &first), FIELD, envelope)?;
    }
    let after = keys.counted();
    counted.values_opened = delta(after, before, OPENED);
    counted.values_unwrapped = delta(after, before, UNWRAPPED);

    let wide: Vec<Account> = (0..n)
        .map(|at| Account::new(&mut entropy, &format!("wide{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let joining = Account::new(&mut entropy, "joining").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for member in wide.iter().chain([&joining]) {
        member.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    let members: Vec<&Account> = wide.iter().collect();
    let (log, _) = audience(&mut entropy, "wide", &owner, &members, &mut held).map_err(fail)?;
    let mut keys = Sealing::load(&owner.seed, "owner", held)?;
    counted.wide_reopen_unwrapped = keys.counted()[UNWRAPPED];
    let envelope = keys.seal((TABLE, "wide"), FIELD, &Value::Null.encode())?;
    let before = keys.counted();
    keys.open((TABLE, "wide"), FIELD, &envelope)?;
    counted.wide_opened = delta(keys.counted(), before, OPENED);

    let tip = log
        .last()
        .ok_or("an audience with no entries")?
        .digest()
        .map_err(fail)?;
    let joined = Entry::signed(
        &owner.device,
        tip,
        Op::Add {
            member: Member {
                kind: Kind::Account,
                key: joining.root().map_err(fail)?,
            },
            recipient: Some(joining.public),
        },
    )
    .map_err(fail)?;
    let before = keys.counted();
    keys.extend(
        (TABLE, "wide"),
        vec![KeyringEntry {
            bytes: encoded(&joined, Entry::encode),
            recipients: Vec::new(),
        }],
    );
    counted.extend_verified = delta(keys.counted(), before, VERIFIED);

    let late = Account::new(&mut entropy, "late").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for member in wide.iter().chain([&late]) {
        member.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    let members: Vec<&Account> = wide.iter().collect();
    audience(&mut entropy, "added", &owner, &members, &mut held).map_err(fail)?;
    let mut keys = Sealing::load(&owner.seed, "owner", held)?;
    let before = keys.counted();
    keys.add((TABLE, "added"), "late", late.root().map_err(fail)?)?;
    counted.add_wrapped = delta(keys.counted(), before, WRAPPED);
    Ok(counted)
}

/// One keyring as `_embedded/keyrings` orders it (docs/spec/sync/keys.yaml, Appended): an append
/// admitted only at the head, and an `Add` of an account the log already joined answered as added,
/// writing nothing.
struct Deployment {
    root: Digest,
    entries: Vec<KeyringEntry>,
}

impl Deployment {
    fn head(&self) -> Result<Digest, String> {
        let last = self.entries.last().ok_or("a keyring with no entries")?;
        decoded(&last.bytes)?.digest().map_err(fail)
    }

    fn joined(&self, member: &Digest) -> Result<bool, String> {
        let mut joined = false;
        for held in &self.entries {
            match decoded(&held.bytes)?.body.op {
                Op::Add { member: added, .. } if added.key == *member => joined = true,
                Op::Remove { member: removed } if removed.key == *member => joined = false,
                _ => {}
            }
        }
        Ok(joined)
    }

    fn answer(&self) -> Result<Value, String> {
        let mut head = value::Object::with_capacity(3);
        head.insert("root", Value::String(Hex::encode(&self.root)));
        head.insert("head", Value::String(Hex::encode(&self.head()?)));
        head.insert("length", number(self.entries.len()));
        Ok(Value::Object(head))
    }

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
        if let Some((
            Entry {
                body:
                    seal::layout::Body {
                        op: Op::Add { member, .. },
                        ..
                    },
                ..
            },
            _,
        )) = signed.first()
            && self.joined(&member.key)?
        {
            return self.answer();
        }
        for (entry, bytes) in signed {
            if entry.body.prev != self.head()? {
                return Err("an entry whose prev is not the head".to_owned());
            }
            self.entries.push(KeyringEntry {
                bytes,
                recipients: Vec::new(),
            });
        }
        self.answer()
    }

    /// Each append `keys` signed, answered in the order it sent them.
    fn appended(&mut self, keys: &mut Sealing) -> u64 {
        let appends = keys.appends();
        let count = u64::try_from(appends.len()).unwrap_or(u64::MAX);
        let mut answers = Vec::with_capacity(appends.len());
        for append in appends {
            answers.push(remote::KeyringAnswer::Appended {
                id: append.id,
                result: self.append(&append.args),
            });
        }
        keys.answer(answers);
        count
    }

    /// The log's entries from where each read `keys` holds of it starts, answered.
    fn served(&self, keys: &mut Sealing) {
        let key = format!("entries:{}", Hex::encode(&self.root));
        let Some(from) = keys
            .reads()
            .get(&key)
            .and_then(|read| read.args.get("from"))
            .and_then(|from| match from {
                Value::Float64(from) => Some(*from),
                _ => None,
            })
        else {
            return;
        };
        let mut entries = Vec::new();
        for (at, held) in self.entries.iter().enumerate() {
            if ordinal(at) >= from {
                let mut entry = value::Object::with_capacity(2);
                entry.insert("at", number(at));
                entry.insert("bytes", Value::Bytes(held.bytes.clone()));
                entries.push(Value::Object(entry));
            }
        }
        let mut answer = value::Object::with_capacity(2);
        answer.insert("length", number(self.entries.len()));
        answer.insert("entries", Value::Array(entries));
        keys.answer(vec![remote::KeyringAnswer::Read {
            key,
            result: Ok(Value::Object(answer)),
        }]);
    }

    /// The entries `log` holds out of the deployment's place: each position either holds and the
    /// other does not, or the two hold apart.
    fn apart(&self, log: &[Vec<u8>]) -> u64 {
        let length = self.entries.len().max(log.len());
        let apart = (0..length)
            .filter(|at| self.entries.get(*at).map(|held| &held.bytes) != log.get(*at))
            .count();
        u64::try_from(apart).unwrap_or(u64::MAX)
    }
}

fn decoded(bytes: &[u8]) -> Result<Entry, String> {
    let mut input = value::Reader::new(bytes);
    Entry::decode(&mut input).map_err(|error| error.to_string())
}

#[expect(
    clippy::cast_precision_loss,
    reason = "an entry ordinal far below 2^53, which Convex carries as a number"
)]
const fn ordinal(at: usize) -> f64 {
    at as f64
}

const fn number(at: usize) -> Value {
    Value::Float64(ordinal(at))
}

/// What two member devices racing one `Add` left: entries out of the deployment's place on each,
/// the appends each sent, and the entries the deployment holds.
#[derive(Clone, Copy, Default)]
struct Raced {
    apart: u64,
    appends: u64,
    held: u64,
}

/// docs/spec/sync/keys.yaml, Ordered: devices A and B of two member accounts of an audience of `n`
/// both add one user at once; A's append lands first and B's is answered as already added; A then
/// adds a second user; both devices read the log the deployment holds.
fn race(seed: Digest, n: usize) -> Result<Raced, String> {
    let mut entropy = Entropy::new(seed);
    let a = Account::new(&mut entropy, "a").map_err(fail)?;
    let b = Account::new(&mut entropy, "b").map_err(fail)?;
    let wide: Vec<Account> = (0..n.saturating_sub(2))
        .map(|at| Account::new(&mut entropy, &format!("member{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let joining = Account::new(&mut entropy, "joining").map_err(fail)?;
    let late = Account::new(&mut entropy, "late").map_err(fail)?;
    let others: Vec<&Account> = wide.iter().chain([&joining, &late]).collect();

    let mut held_a = KeyringsHeld::default();
    a.held(&mut entropy, true, &mut held_a).map_err(fail)?;
    b.held(&mut entropy, false, &mut held_a).map_err(fail)?;
    let mut held_b = KeyringsHeld::default();
    b.held(&mut entropy, true, &mut held_b).map_err(fail)?;
    a.held(&mut entropy, false, &mut held_b).map_err(fail)?;
    for other in &others {
        other.held(&mut entropy, false, &mut held_a).map_err(fail)?;
        other.held(&mut entropy, false, &mut held_b).map_err(fail)?;
    }
    let members: Vec<&Account> = std::iter::once(&b).chain(wide.iter()).collect();
    let (log, key) = audience(&mut entropy, "race", &a, &members, &mut held_a).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let entries = held_a
        .logs
        .iter()
        .find(|(held, _)| *held == root)
        .map(|(_, entries)| entries.clone())
        .ok_or("the audience's log")?;
    held_b.logs.push((root, entries.clone()));
    let wrap = seal::wrap(&mut entropy, &root, &b.public, &key).map_err(fail)?;
    held_b.wraps.push(KeyringWrap {
        root,
        key: *key.id(),
        member: b.root().map_err(fail)?,
        recipient: b.public,
        bytes: encoded(&wrap, Wrap::encode),
    });

    let mut device_a = Sealing::load(&a.seed, "a", held_a)?;
    let mut device_b = Sealing::load(&b.seed, "b", held_b)?;
    let mut deployment = Deployment { root, entries };
    device_a.add((TABLE, "race"), "joining", joining.root().map_err(fail)?)?;
    device_b.add((TABLE, "race"), "joining", joining.root().map_err(fail)?)?;
    let mut raced = Raced::default();
    raced.appends += deployment.appended(&mut device_a);
    raced.appends += deployment.appended(&mut device_b);
    device_a.add((TABLE, "race"), "late", late.root().map_err(fail)?)?;
    raced.appends += deployment.appended(&mut device_a);
    deployment.served(&mut device_a);
    deployment.served(&mut device_b);
    raced.apart = deployment.apart(&device_a.log((TABLE, "race")))
        + deployment.apart(&device_b.log((TABLE, "race")));
    raced.held = u64::try_from(deployment.entries.len()).unwrap_or(u64::MAX);
    Ok(raced)
}

pub(crate) fn run() -> Result<Vec<String>, String> {
    let small = size([1; 32], 10)?;
    let large = size([2; 32], 100)?;
    let mut lines = Vec::new();
    let mut pass = true;
    let rows: [(&str, &str, u64, u64, bool); 8] = [
        (
            "reopen n audiences offline",
            "verified",
            small.reopen_verified,
            large.reopen_verified,
            false,
        ),
        (
            "reopen n audiences offline",
            "unwrapped",
            small.reopen_unwrapped,
            large.reopen_unwrapped,
            false,
        ),
        (
            "open 10n values at delivery",
            "opened",
            small.values_opened,
            large.values_opened,
            false,
        ),
        (
            "open 10n values at delivery",
            "unwrapped",
            small.values_unwrapped,
            large.values_unwrapped,
            true,
        ),
        (
            "reopen an audience of n members",
            "unwrapped",
            small.wide_reopen_unwrapped,
            large.wide_reopen_unwrapped,
            true,
        ),
        (
            "open a value in an audience of n members",
            "opened",
            small.wide_opened,
            large.wide_opened,
            true,
        ),
        (
            "extend a log of n members by one entry",
            "verified",
            small.extend_verified,
            large.extend_verified,
            true,
        ),
        (
            "add a member to an audience of n",
            "wrapped",
            small.add_wrapped,
            large.add_wrapped,
            true,
        ),
    ];
    let raced = (race([3; 32], 10)?, race([4; 32], 100)?);
    let held = raced.0.apart == 0 && raced.1.apart == 0;
    pass &= held;
    lines.push(super::gate(
        "sealer: two devices race one Add",
        "apart",
        "entries",
        (10, 100),
        (raced.0.apart, raced.1.apart),
        "= 0",
        held,
    ));
    lines.push(format!(
        "sealer: two devices race one Add: entries apart from the deployment's n {}; 10n {}; appends n {}; 10n {}; entries held n {}; 10n {}",
        raced.0.apart, raced.1.apart, raced.0.appends, raced.1.appends, raced.0.held, raced.1.held
    ));
    for (name, unit, n, m, flat) in rows {
        let held = if flat { n == m } else { m <= 11 * n.max(1) };
        pass &= held;
        lines.push(super::gate(
            format!("sealer: {name}"),
            unit,
            unit,
            (10, 100),
            (n, m),
            if flat { "= n" } else { "<= 11x" },
            held,
        ));
        lines.push(format!("sealer: {name}: {unit} n {n}; 10n {m}"));
    }
    if pass {
        Ok(lines)
    } else {
        for line in &lines {
            println!("{line}");
        }
        Err("sealer: a gate is not held".to_owned())
    }
}
