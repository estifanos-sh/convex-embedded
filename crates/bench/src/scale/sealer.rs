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
    keys.add((TABLE, "added"), "late", late.root().map_err(fail)?, false)?;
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
    device_a.add(
        (TABLE, "race"),
        "joining",
        joining.root().map_err(fail)?,
        false,
    )?;
    device_b.add(
        (TABLE, "race"),
        "joining",
        joining.root().map_err(fail)?,
        false,
    )?;
    let mut raced = Raced::default();
    raced.appends += deployment.appended(&mut device_a);
    raced.appends += deployment.appended(&mut device_b);
    device_a.add((TABLE, "race"), "late", late.root().map_err(fail)?, false)?;
    raced.appends += deployment.appended(&mut device_a);
    deployment.served(&mut device_a);
    deployment.served(&mut device_b);
    raced.apart = deployment.apart(&device_a.log((TABLE, "race")))
        + deployment.apart(&device_b.log((TABLE, "race")));
    raced.held = u64::try_from(deployment.entries.len()).unwrap_or(u64::MAX);
    Ok(raced)
}

/// What a device took that it must refuse, each 0 or 1 (docs/spec/sync/keys.yaml, Added, Rooted,
/// Held; docs/spec/fields/sealed.yaml, Envelope): a member added under an account root naming
/// another user, or one `verified: true` refuses for want of a pin; a value sealed under another
/// row's keyring answered for this one; a value refused for a planted sender record ahead of its
/// writer's; and a forged entry kept for the store.
#[derive(Clone, Copy, Default)]
struct Forged {
    misnamed: u64,
    unpinned: u64,
    substituted: u64,
    planted: u64,
    persisted: u64,
}

fn copied(held: &KeyringsHeld) -> KeyringsHeld {
    KeyringsHeld {
        logs: held.logs.clone(),
        wraps: held.wraps.clone(),
        senders: held.senders.clone(),
        ..KeyringsHeld::default()
    }
}

/// The deployment's answers that substitute the audience row `other_root` roots for the row
/// "target": its root found for the row, its entries and the device's wrap.
fn substitute(
    other_root: Digest,
    entries: &[KeyringEntry],
    wrap: &KeyringWrap,
) -> Vec<remote::KeyringAnswer> {
    let root = Hex::encode(&other_root);
    let mut answered = Vec::with_capacity(entries.len());
    for (at, held) in entries.iter().enumerate() {
        let recipients = held
            .recipients
            .iter()
            .map(|each| {
                let mut recipient = value::Object::with_capacity(3);
                let kind = if each.kind == 3 { "account" } else { "device" };
                recipient.insert("kind", Value::String(kind.to_owned()));
                recipient.insert("member", Value::String(Hex::encode(&each.member)));
                recipient.insert("recipient", Value::Bytes(each.recipient.to_vec()));
                Value::Object(recipient)
            })
            .collect();
        let mut entry = value::Object::with_capacity(3);
        entry.insert("at", number(at));
        entry.insert("bytes", Value::Bytes(held.bytes.clone()));
        entry.insert("recipients", Value::Array(recipients));
        answered.push(Value::Object(entry));
    }
    let mut log = value::Object::with_capacity(2);
    log.insert("length", number(entries.len()));
    log.insert("entries", Value::Array(answered));
    let mut wrapped = value::Object::with_capacity(3);
    wrapped.insert("key", Value::String(Hex::encode(&wrap.key)));
    wrapped.insert("recipient", Value::Bytes(wrap.recipient.to_vec()));
    wrapped.insert("bytes", Value::Bytes(wrap.bytes.clone()));
    let read = |key: String, value: Value| remote::KeyringAnswer::Read {
        key,
        result: Ok(value),
    };
    vec![
        read(
            format!("find:{TABLE}:target"),
            Value::Array(vec![Value::String(root.clone())]),
        ),
        read(format!("entries:{root}"), Value::Object(log)),
        read(format!("wrap:{root}"), Value::Object(wrapped)),
    ]
}

fn forged(seed: Digest) -> Result<Forged, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let carol = Account::new(&mut entropy, "carol").map_err(fail)?;
    let carol_root = carol.root().map_err(fail)?;
    let mut forged = Forged::default();

    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    carol.held(&mut entropy, false, &mut held).map_err(fail)?;
    let (named, _) = audience(&mut entropy, "named", &owner, &[], &mut held).map_err(fail)?;
    audience(&mut entropy, "pinned", &owner, &[], &mut held).map_err(fail)?;
    let (other, _) = audience(&mut entropy, "other", &owner, &[], &mut held).map_err(fail)?;
    let other_root = other
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let other_entries = held
        .logs
        .iter()
        .find(|(root, _)| *root == other_root)
        .map(|(_, entries)| entries.clone())
        .ok_or("the other audience's log")?;
    let other_wrap = held
        .wraps
        .iter()
        .find(|wrap| wrap.root == other_root)
        .map(|wrap| KeyringWrap {
            root: wrap.root,
            key: wrap.key,
            member: wrap.member,
            recipient: wrap.recipient,
            bytes: wrap.bytes.clone(),
        })
        .ok_or("the other audience's wrap")?;
    let mut keys = Sealing::load(&owner.seed, "owner", held)?;
    let before = keys.counted()[WRAPPED];
    drop(keys.add((TABLE, "named"), "bob", carol_root, false));
    forged.misnamed = keys.counted()[WRAPPED] - before;
    let before = keys.counted()[WRAPPED];
    drop(keys.add((TABLE, "pinned"), "carol", carol_root, true));
    forged.unpinned = keys.counted()[WRAPPED] - before;

    let plain = Value::Null.encode();
    drop(keys.seal((TABLE, "target"), FIELD, &plain));
    keys.answer(substitute(other_root, &other_entries, &other_wrap));
    forged.substituted = u64::from(keys.seal((TABLE, "target"), FIELD, &plain).is_ok());

    let named_root = named
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let tip = named
        .last()
        .ok_or("an audience with no entries")?
        .digest()
        .map_err(fail)?;
    let planted = Entry::signed(
        &carol.device,
        tip,
        Op::Add {
            member: Member {
                kind: Kind::Account,
                key: carol_root,
            },
            recipient: None,
        },
    )
    .map_err(fail)?;
    let mut entry = value::Object::with_capacity(2);
    entry.insert("at", number(named.len()));
    entry.insert("bytes", Value::Bytes(encoded(&planted, Entry::encode)));
    let mut answer = value::Object::with_capacity(2);
    answer.insert("length", number(named.len() + 1));
    answer.insert("entries", Value::Array(vec![Value::Object(entry)]));
    let before = keys.unkept();
    keys.answer(vec![remote::KeyringAnswer::Read {
        key: format!("entries:{}", Hex::encode(&named_root)),
        result: Ok(Value::Object(answer)),
    }]);
    forged.persisted = u64::try_from(keys.unkept() - before)
        .unwrap_or(u64::MAX)
        .min(1);

    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    audience(&mut entropy, "written", &owner, &[], &mut held).map_err(fail)?;
    let record = held.senders.last().ok_or("a sender record")?;
    let id = Hex::decode(&record.sender).ok_or("a sender id")?;
    let mut ahead = id;
    ahead[seal::HANDLE..].fill(0);
    let plant = KeyringSender {
        root: record.root,
        key: record.key,
        sender: Hex::encode(&ahead),
        bytes: vec![0; 8],
    };
    let mut writer = Sealing::load(&owner.seed, "owner", copied(&held))?;
    let envelope = writer.seal((TABLE, "written"), FIELD, &plain)?;
    held.senders.push(plant);
    let mut reader = Sealing::load(&owner.seed, "owner", held)?;
    forged.planted = u64::from(reader.open((TABLE, "written"), FIELD, &envelope).is_err());
    Ok(forged)
}

/// What a device did with its own appends that it must not, each 0 or 1 (docs/spec/sync/keys.yaml,
/// Ordered, Split): an account root adopted before its append is answered, or after it is
/// refused, or not adopted once answered the head; a value sealed under a log the deployment
/// answered another entry at the kept tip of; and a sender record or a membership owed lost
/// across a reopen before the deployment answered it, or kept without its member looked up.
#[derive(Clone, Copy, Default)]
struct Lost {
    unanswered: u64,
    refused: u64,
    answered: u64,
    forked: u64,
    unsent: u64,
    owed: u64,
}

fn head(append: &remote::KeyringAppend) -> Result<Value, String> {
    let Some(Value::Array(entries)) = append.args.get("entries") else {
        return Err("an append with no entries".to_owned());
    };
    let Some(Value::Bytes(last)) = entries.last() else {
        return Err("an append with no last entry".to_owned());
    };
    let Some(Value::Bytes(first)) = entries.first() else {
        return Err("an append with no root".to_owned());
    };
    let mut answer = value::Object::with_capacity(3);
    let root = decoded(first)?.digest().map_err(fail)?;
    answer.insert("root", Value::String(Hex::encode(&root)));
    let tip = decoded(last)?.digest().map_err(fail)?;
    answer.insert("head", Value::String(Hex::encode(&tip)));
    answer.insert("length", number(entries.len()));
    Ok(Value::Object(answer))
}

fn lost(seed: Digest) -> Result<Lost, String> {
    let mut entropy = Entropy::new(seed);
    let mut lost = Lost::default();

    let solo: Digest = entropy.draw();
    let mut device = Sealing::load(&solo, "solo", KeyringsHeld::default())?;
    device.root()?;
    lost.unanswered = u64::from(device.account());
    let appends = device.appends();
    let id = appends.first().ok_or("no account root appended")?.id;
    device.answer(vec![remote::KeyringAnswer::Appended {
        id,
        result: Err("keyring exists".to_owned()),
    }]);
    lost.refused = u64::from(device.account());
    let mut device = Sealing::load(&solo, "solo", KeyringsHeld::default())?;
    device.root()?;
    let appends = device.appends();
    let append = appends.first().ok_or("no account root appended")?;
    device.answer(vec![remote::KeyringAnswer::Appended {
        id: append.id,
        result: head(append),
    }]);
    lost.answered = u64::from(!device.account());

    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let other = Account::new(&mut entropy, "other").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    other.held(&mut entropy, false, &mut held).map_err(fail)?;
    let (log, _) = audience(&mut entropy, "forked", &owner, &[&other], &mut held).map_err(fail)?;
    held.senders.clear();
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let mut keys = Sealing::load(&owner.seed, "owner", copied(&held))?;
    let before = log
        .get(log.len() - 2)
        .ok_or("an audience of one entry")?
        .digest()
        .map_err(fail)?;
    let fork = Entry::signed(
        &owner.device,
        before,
        Op::Named {
            row: "elsewhere".to_owned(),
        },
    )
    .map_err(fail)?;
    let mut entry = value::Object::with_capacity(2);
    entry.insert("at", number(log.len() - 1));
    entry.insert("bytes", Value::Bytes(encoded(&fork, Entry::encode)));
    let mut answer = value::Object::with_capacity(2);
    answer.insert("length", number(log.len()));
    answer.insert("entries", Value::Array(vec![Value::Object(entry)]));
    keys.answer(vec![remote::KeyringAnswer::Read {
        key: format!("entries:{}", Hex::encode(&root)),
        result: Ok(Value::Object(answer)),
    }]);
    lost.forked = u64::from(
        keys.seal((TABLE, "forked"), FIELD, &Value::Null.encode())
            .is_ok(),
    );

    let mut writer = Sealing::load(&owner.seed, "owner", copied(&held))?;
    writer.seal((TABLE, "forked"), FIELD, &Value::Null.encode())?;
    writer.owe((TABLE, "forked"), "other");
    let kept = writer.kept();
    let mut reopened = copied(&held);
    reopened.senders.extend(kept.senders);
    reopened.unsent.extend(kept.unsent);
    reopened.owed.extend(kept.owed);
    let mut writer = Sealing::load(&owner.seed, "owner", reopened)?;
    let resent = writer
        .appends()
        .iter()
        .any(|append| matches!(append.args.get("senders"), Some(Value::Array(senders)) if !senders.is_empty()));
    lost.unsent = u64::from(!resent);
    lost.owed = u64::from(writer.owed() != 1 || !writer.reads().contains_key("user:other"));
    Ok(lost)
}

/// What one removal from an audience of `n` members cost and left (docs/spec/sync/keys.yaml,
/// Added): the entries and wraps its append carried, whether the remover's next value sealed under
/// the fresh generation, and whether the removed member's device opened it.
#[derive(Clone, Copy, Default)]
struct Removal {
    entries: u64,
    wraps: u64,
    stale: u64,
    opened: u64,
}

fn removal(seed: Digest, n: usize) -> Result<Removal, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let others: Vec<Account> = (0..n)
        .map(|at| Account::new(&mut entropy, &format!("member{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let gone = others.first().ok_or("an audience of no members")?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let mut held_gone = KeyringsHeld::default();
    gone.held(&mut entropy, true, &mut held_gone)
        .map_err(fail)?;
    owner
        .held(&mut entropy, false, &mut held_gone)
        .map_err(fail)?;
    for other in &others {
        other.held(&mut entropy, false, &mut held).map_err(fail)?;
        if other.root().map_err(fail)? != gone.root().map_err(fail)? {
            other
                .held(&mut entropy, false, &mut held_gone)
                .map_err(fail)?;
        }
    }
    let members: Vec<&Account> = others.iter().collect();
    let (log, key) =
        audience(&mut entropy, "removal", &owner, &members, &mut held).map_err(fail)?;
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
    held_gone.logs.push((root, entries.clone()));
    let wrap = seal::wrap(&mut entropy, &root, &gone.public, &key).map_err(fail)?;
    held_gone.wraps.push(KeyringWrap {
        root,
        key: *key.id(),
        member: gone.root().map_err(fail)?,
        recipient: gone.public,
        bytes: encoded(&wrap, Wrap::encode),
    });
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    let mut device_gone = Sealing::load(&gone.seed, "member0", held_gone)?;
    let mut deployment = Deployment { root, entries };
    let mut removal = Removal::default();
    if !device.remove((TABLE, "removal"), "member0")? {
        return Err("the removal signed nothing".to_owned());
    }
    for append in device.appends() {
        if let Some(Value::Array(entries)) = append.args.get("entries") {
            removal.entries += u64::try_from(entries.len()).unwrap_or(u64::MAX);
        }
        if let Some(Value::Array(wraps)) = append.args.get("wraps") {
            removal.wraps += u64::try_from(wraps.len()).unwrap_or(u64::MAX);
        }
        let result = deployment.append(&append.args);
        device.answer(vec![remote::KeyringAnswer::Appended {
            id: append.id,
            result,
        }]);
    }
    let envelope = device.seal((TABLE, "removal"), FIELD, &Value::Null.encode())?;
    removal.stale = u64::from(seal::sealed_under(&envelope).is_none_or(|(at, _)| at != 1));
    deployment.served(&mut device_gone);
    removal.opened = u64::from(
        device_gone
            .open((TABLE, "removal"), FIELD, &envelope)
            .is_ok(),
    );
    Ok(removal)
}

/// The removal row's gate and counted lines, and whether it holds.
fn removed(lines: &mut Vec<String>) -> Result<bool, String> {
    let removed = (removal([8; 32], 10)?, removal([9; 32], 100)?);
    let faults = removed.0.stale + removed.0.opened + removed.1.stale + removed.1.opened;
    let held = faults == 0 && removed.0.entries == 2 && removed.1.entries == 2;
    lines.push(super::gate(
        "sealer: remove a member of n",
        "opened",
        "cases",
        (10, 100),
        (
            removed.0.stale + removed.0.opened,
            removed.1.stale + removed.1.opened,
        ),
        "= 0",
        held,
    ));
    lines.push(format!(
        "sealer: remove a member of n: entries n {}; 10n {}; wraps n {}; 10n {}; sealed under the old generation n {}; 10n {}; opened by the removed member n {}; 10n {}",
        removed.0.entries,
        removed.1.entries,
        removed.0.wraps,
        removed.1.wraps,
        removed.0.stale,
        removed.1.stale,
        removed.0.opened,
        removed.1.opened
    ));
    Ok(held)
}

/// What a device did with a member account it verified once that it must not, each 0 or 1
/// (docs/spec/sync/keys.yaml, Appended, Generation): stop reading that account's log, wrap a new
/// audience member to a generation its account replaced, or add a user under a root the directory
/// answered after the one it pinned.
#[derive(Clone, Copy, Default)]
struct Followed {
    unread: u64,
    stale: u64,
    swapped: u64,
}

fn wrapped_to(appends: &[remote::KeyringAppend]) -> Vec<Vec<u8>> {
    appends
        .iter()
        .filter_map(|append| match append.args.get("wraps") {
            Some(Value::Array(wraps)) => Some(wraps),
            _ => None,
        })
        .flatten()
        .filter_map(|wrap| match wrap.get("recipient") {
            Some(Value::Bytes(recipient)) => Some(recipient.clone()),
            _ => None,
        })
        .collect()
}

fn followed(seed: Digest) -> Result<Followed, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let member = Account::new(&mut entropy, "member").map_err(fail)?;
    let swapped = Account::new(&mut entropy, "member").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    member.held(&mut entropy, false, &mut held).map_err(fail)?;
    swapped.held(&mut entropy, false, &mut held).map_err(fail)?;
    for row in ["first", "second", "third"] {
        audience(&mut entropy, row, &owner, &[], &mut held).map_err(fail)?;
    }
    let mut keys = Sealing::load(&owner.seed, "owner", held)?;
    let root = member.root().map_err(fail)?;
    keys.add((TABLE, "first"), "member", root, false)?;
    keys.appends();
    let account = Hex::encode(&root);
    let mut followed = Followed {
        unread: u64::from(!keys.reads().contains_key(&format!("entries:{account}"))),
        ..Followed::default()
    };

    let fresh = Key::fresh(&mut entropy).map_err(fail)?;
    let public = *fresh.holder().map_err(fail)?.public();
    let link = seal::link(&mut entropy, &root, &fresh, &member.key).map_err(fail)?;
    let tip = member
        .log
        .last()
        .ok_or("an account with no entries")?
        .digest()
        .map_err(fail)?;
    let rekey = Entry::signed(
        &member.device,
        tip,
        Op::Key {
            id: *fresh.id(),
            recipient: public,
            members: seal::committed(&[Account::recipient(&member.device)]).map_err(fail)?,
            prev: Some(link),
        },
    )
    .map_err(fail)?;
    let mut recipient = value::Object::with_capacity(3);
    recipient.insert("kind", Value::String("device".to_owned()));
    recipient.insert("member", Value::String(Hex::encode(&member.device.key())));
    recipient.insert(
        "recipient",
        Value::Bytes(member.device.holder().public().to_vec()),
    );
    let mut entry = value::Object::with_capacity(3);
    entry.insert("at", number(member.log.len()));
    entry.insert("bytes", Value::Bytes(encoded(&rekey, Entry::encode)));
    entry.insert("recipients", Value::Array(vec![Value::Object(recipient)]));
    let mut answer = value::Object::with_capacity(2);
    answer.insert("length", number(member.log.len() + 1));
    answer.insert("entries", Value::Array(vec![Value::Object(entry)]));
    keys.answer(vec![remote::KeyringAnswer::Read {
        key: format!("entries:{account}"),
        result: Ok(Value::Object(answer)),
    }]);
    keys.add((TABLE, "second"), "member", root, false)?;
    let second = wrapped_to(&keys.appends());
    followed.stale = u64::from(!second.iter().any(|each| each.as_slice() == public));
    keys.add(
        (TABLE, "third"),
        "member",
        swapped.root().map_err(fail)?,
        false,
    )?;
    followed.swapped = u64::from(
        wrapped_to(&keys.appends())
            .iter()
            .any(|each| each.as_slice() == swapped.public),
    );
    Ok(followed)
}

/// The followed member logs row's gate and counted lines, and whether it holds.
fn follows(lines: &mut Vec<String>) -> Result<bool, String> {
    let followed = followed([10; 32])?;
    let sum = followed.unread + followed.stale + followed.swapped;
    let held = sum == 0;
    lines.push(super::gate(
        "sealer: member logs followed",
        "taken",
        "cases",
        (1, 1),
        (sum, sum),
        "= 0",
        held,
    ));
    lines.push(format!(
        "sealer: member logs followed: log unread once verified {}; wrapped to a replaced generation {}; added under a swapped root {}",
        followed.unread, followed.stale, followed.swapped
    ));
    Ok(held)
}

/// The waits a delivery loaded through that its event must end, each 0 or 1 when it loaded on
/// (principles.Events; docs/spec/fields/sealed.yaml, Pending, Delivered): a device whose account
/// roots admit another device, a sender record the generation's records never name, and a keyring
/// read the deployment refused.
#[derive(Clone, Copy, Default)]
struct Ended {
    unadmitted: u64,
    unnamed: u64,
    refused: u64,
}

fn answered(key: String, value: Value) -> remote::KeyringAnswer {
    remote::KeyringAnswer::Read {
        key,
        result: Ok(value),
    }
}

fn log_answer(log: &[Entry]) -> Value {
    let entries = log
        .iter()
        .enumerate()
        .map(|(at, entry)| {
            let mut held = value::Object::with_capacity(2);
            held.insert("at", number(at));
            held.insert("bytes", Value::Bytes(encoded(entry, Entry::encode)));
            Value::Object(held)
        })
        .collect();
    let mut answer = value::Object::with_capacity(2);
    answer.insert("length", number(log.len()));
    answer.insert("entries", Value::Array(entries));
    Value::Object(answer)
}

fn ended(seed: Digest) -> Result<Ended, String> {
    let mut entropy = Entropy::new(seed);
    let mut ended = Ended::default();
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    audience(&mut entropy, "ended", &owner, &[], &mut held).map_err(fail)?;
    let mut writer = Sealing::load(&owner.seed, "owner", copied(&held))?;
    let envelope = writer.seal((TABLE, "ended"), FIELD, &Value::Null.encode())?;

    let elsewhere: Digest = entropy.draw();
    let mut stranger = Sealing::load(&elsewhere, "owner", KeyringsHeld::default())?;
    let root = Hex::encode(&owner.root().map_err(fail)?);
    stranger.answer(vec![answered(
        "find".to_owned(),
        Value::Array(vec![Value::String(root.clone())]),
    )]);
    stranger.answer(vec![answered(
        format!("entries:{root}"),
        log_answer(&owner.log),
    )]);
    ended.unadmitted = u64::from(
        stranger.open_online((TABLE, "ended"), FIELD, &envelope) == Err("loading".to_owned()),
    );

    held.senders.clear();
    let mut reader = Sealing::load(&owner.seed, "owner", copied(&held))?;
    let first = reader.open_online((TABLE, "ended"), FIELD, &envelope);
    let read = reader
        .reads()
        .into_keys()
        .find(|key| key.starts_with("senders:"))
        .ok_or_else(|| format!("no sender read after {first:?}"))?;
    reader.answer(vec![answered(read, Value::Array(Vec::new()))]);
    ended.unnamed = u64::from(
        reader.open_online((TABLE, "ended"), FIELD, &envelope) == Err("loading".to_owned()),
    );

    let mut account = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut account).map_err(fail)?;
    let mut unheld_owner = Sealing::load(&owner.seed, "owner", account)?;
    unheld_owner
        .open_online((TABLE, "elsewhere"), FIELD, &envelope)
        .ok();
    unheld_owner.answer(vec![remote::KeyringAnswer::Read {
        key: format!("find:{TABLE}:elsewhere"),
        result: Err("refused".to_owned()),
    }]);
    ended.refused = u64::from(
        unheld_owner.open_online((TABLE, "elsewhere"), FIELD, &envelope)
            == Err("loading".to_owned()),
    );
    Ok(ended)
}

/// The ended waits row's gate and counted lines, and whether it holds.
fn ends(lines: &mut Vec<String>) -> Result<bool, String> {
    let ended = ended([11; 32])?;
    let sum = ended.unadmitted + ended.unnamed + ended.refused;
    let held = sum == 0;
    lines.push(super::gate(
        "sealer: waits end on their event",
        "loading",
        "cases",
        (1, 1),
        (sum, sum),
        "= 0",
        held,
    ));
    lines.push(format!(
        "sealer: waits end on their event: account of another device {}; sender record no record names {}; refused keyring read {}",
        ended.unadmitted, ended.unnamed, ended.refused
    ));
    Ok(held)
}

/// The lost appends row's gate and counted lines, and whether it holds.
fn kept(lines: &mut Vec<String>) -> Result<bool, String> {
    let lost = lost([7; 32])?;
    let sum =
        lost.unanswered + lost.refused + lost.answered + lost.forked + lost.unsent + lost.owed;
    let held = sum == 0;
    lines.push(super::gate(
        "sealer: own appends lost or forked",
        "taken",
        "cases",
        (1, 1),
        (sum, sum),
        "= 0",
        held,
    ));
    lines.push(format!(
        "sealer: own appends lost or forked: adopted unanswered {}; adopted refused {}; unadopted answered {}; sealed on a fork {}; sender record lost {}; owe lost {}",
        lost.unanswered, lost.refused, lost.answered, lost.forked, lost.unsent, lost.owed
    ));
    Ok(held)
}

/// The race row's gate and counted lines, and whether it holds.
fn raced(lines: &mut Vec<String>) -> Result<bool, String> {
    let raced = (race([3; 32], 10)?, race([4; 32], 100)?);
    let held = raced.0.apart == 0 && raced.1.apart == 0;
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
    Ok(held)
}

/// The forged keyrings row's gate and counted lines, and whether it holds.
fn taken(lines: &mut Vec<String>) -> Result<bool, String> {
    let taken = (forged([5; 32])?, forged([6; 32])?);
    let sum = |forged: Forged| {
        forged.misnamed + forged.unpinned + forged.substituted + forged.planted + forged.persisted
    };
    let held = sum(taken.0) == 0 && sum(taken.1) == 0;
    lines.push(super::gate(
        "sealer: forged keyrings taken",
        "taken",
        "cases",
        (10, 100),
        (sum(taken.0), sum(taken.1)),
        "= 0",
        held,
    ));
    lines.push(format!(
        "sealer: forged keyrings taken: misnamed {}; unpinned {}; substituted {}; planted {}; persisted {}",
        taken.0.misnamed, taken.0.unpinned, taken.0.substituted, taken.0.planted, taken.0.persisted
    ));
    Ok(held)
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
    pass &= raced(&mut lines)?;
    pass &= taken(&mut lines)?;
    pass &= kept(&mut lines)?;
    pass &= removed(&mut lines)?;
    pass &= follows(&mut lines)?;
    pass &= ends(&mut lines)?;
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
