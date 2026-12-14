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

use std::collections::BTreeMap;
use std::path::Path;

use kernel::Sealing;
use seal::layout::{Anchor, Entry, Kind, Member, Name, Op, Public, Sender, Wrap};
use seal::{Device, Entropy, Key, Recipient, SealError};
use storage::{
    AuthoritativeRow, EmbeddedStore, KeyringEntry, KeyringRecipient, KeyringSender, KeyringWrap,
    KeyringsHeld, Membership, RemoteIdMap, RemoteMember, RemotePageWrite, RemoteSettlementOutcome,
    RemoteSettlementWrite, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite,
    StorageError, StoreSchema, TableDef, TablePlacement,
};
use value::{Digest, Hex, Value, Writer};

mod attacks;
mod carried;
mod delayed;
pub(super) mod handled;
mod invites;
pub(super) mod layouts;
mod linked;
mod moved;
mod ops;
mod owed;
mod readded;
mod resent;
mod rooms;
mod rotated;
mod sealers;
mod stood;
mod succession;
mod texts;
mod unlocked;
mod walks;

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

/// An account: its first device's seed, any devices it added, its log and its newest key's
/// public half.
struct Account {
    seed: Digest,
    device: Device,
    others: Vec<(Digest, Device)>,
    log: Vec<Entry>,
    key: Key,
    public: [u8; 32],
    /// docs/spec/sync/seal.yaml, Published: what `public` names, which a wrap reaches.
    published: Public,
}

impl Account {
    fn new(entropy: &mut Entropy, user: &str) -> Result<Self, SealError> {
        Self::with(entropy, user, 0)
    }

    /// An account whose first device approved `others` more under its first key, then sealed its
    /// link under it (docs/spec/sync/keys.yaml, Approved, Linked).
    fn with(entropy: &mut Entropy, user: &str, others: usize) -> Result<Self, SealError> {
        let seed = entropy.draw();
        let device = Device::new(&seed)?;
        let mut added = Vec::with_capacity(others);
        for _ in 0..others {
            let seed = entropy.draw();
            added.push((seed, Device::new(&seed)?));
        }
        let mut log = vec![Entry::signed(
            &device,
            [0; 32],
            None,
            Op::Root {
                name: Name::Account {
                    user: user.to_owned(),
                },
                member: Member {
                    kind: Kind::Device,
                    key: device.key(),
                },
                public: Some(device.holder().published().clone()),
            },
        )?];
        let key = Key::fresh(entropy)?;
        let published = key.holder()?.published().clone();
        let public = seal::named(&published);
        let recipients = [Self::recipient(&device)];
        let prev = log
            .last()
            .ok_or(SealError::Malformed("an account with no root"))?
            .digest()?;
        log.push(Entry::signed(
            &device,
            prev,
            None,
            Op::Key {
                id: *key.id(),
                recipient: published.clone(),
                members: seal::committed(&recipients)?,
                prev: None,
            },
        )?);
        let root = log
            .first()
            .ok_or(SealError::Malformed("an account with no root"))?
            .digest()?;
        for (_, other) in &added {
            let prev = log
                .last()
                .ok_or(SealError::Malformed("an account with no root"))?
                .digest()?;
            log.push(Entry::signed(
                &device,
                prev,
                None,
                Op::Approved {
                    member: other.key(),
                    proof: seal::Request::new(other, &root)?.proof(&root)?,
                    public: other.holder().published().clone(),
                },
            )?);
        }
        let code = seal::Code::fresh(entropy);
        let link = code.member(&root, Kind::Link)?;
        let (nonce, sealed) = code.seal(entropy, &root, &key, &link.key())?;
        let prev = log
            .last()
            .ok_or(SealError::Malformed("an account with no key"))?
            .digest()?;
        log.push(Entry::signed(
            &device,
            prev,
            None,
            Op::Linked {
                key: link.key(),
                nonce,
                sealed,
                public: link.holder().published().clone(),
            },
        )?);
        Ok(Self {
            seed,
            device,
            others: added,
            log,
            key,
            public,
            published,
        })
    }

    /// Its device's `Pin` of each of `roots`: a direct pin of each, its own act
    /// (docs/spec/sync/keys.yaml, Trusted).
    fn pin(&mut self, roots: &[Digest]) -> Result<(), SealError> {
        for root in roots {
            let prev = self
                .log
                .last()
                .ok_or(SealError::Malformed("an account with no root"))?
                .digest()?;
            self.log.push(Entry::signed(
                &self.device,
                prev,
                None,
                Op::Pin { root: *root },
            )?);
        }
        Ok(())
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

    /// Its log's place as its devices sign an audience entry (docs/spec/sync/keys.yaml, Anchored).
    fn anchor(&self) -> Result<Anchor, SealError> {
        Ok(Anchor {
            length: u32::try_from(self.log.len())
                .map_err(|_| SealError::Malformed("an account log's length"))?,
            tip: self
                .log
                .last()
                .ok_or(SealError::Malformed("an account with no root"))?
                .digest()?,
        })
    }

    fn root(&self) -> Result<Digest, SealError> {
        self.log
            .first()
            .ok_or(SealError::Malformed("an account with no root"))?
            .digest()
    }

    /// The link member its log's `Linked` names.
    fn link(&self) -> Option<[u8; 32]> {
        self.log.iter().find_map(|entry| match entry.body.op {
            Op::Linked { key, .. } => Some(key),
            _ => None,
        })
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
        let filed = vec![KeyringRecipient {
            kind: 0,
            member: recipient.member.key,
            recipient: recipient.recipient,
        }];
        let last = self
            .log
            .iter()
            .rposition(|entry| matches!(entry.body.op, Op::Key { .. }));
        let entries = self
            .log
            .iter()
            .enumerate()
            .map(|(at, entry)| KeyringEntry {
                bytes: encoded(entry, Entry::encode),
                recipients: if Some(at) == last {
                    filed.clone()
                } else {
                    Vec::new()
                },
            })
            .collect();
        held.logs.push((root, entries));
        if own {
            let wrap = seal::wrap(entropy, &root, self.device.holder().published(), &self.key)?;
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

/// An audience `owner` roots with `members`, its first key wrapped to each, as the store of the
/// owner's device holds it: its log, the owner's wrap, and the owner device's sender record.
fn audience(
    entropy: &mut Entropy,
    row: &str,
    owner: &Account,
    members: &[&Account],
    held: &mut KeyringsHeld,
) -> Result<(Vec<Entry>, Key), SealError> {
    audience_with(entropy, row, (owner, None), members, held)
}

/// [`audience`], its root followed by `succeeds` when one is given (docs/spec/sync/keys.yaml,
/// Succeeded).
#[expect(
    clippy::too_many_lines,
    reason = "one audience as the owner's store holds it: log, wrap and sender record"
)]
fn audience_with(
    entropy: &mut Entropy,
    row: &str,
    (owner, succeeds): (&Account, Option<Op>),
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
        public: None,
    }];
    ops.extend(succeeds);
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
            via: Vec::new(),
            public: None,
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
        recipient: holder.published().clone(),
        members: seal::committed(&recipients)?,
        prev: None,
    });
    let mut log: Vec<Entry> = Vec::new();
    for op in ops {
        let prev = match log.last() {
            Some(last) => last.digest()?,
            None => [0; 32],
        };
        log.push(Entry::signed(
            &owner.device,
            prev,
            Some(owner.anchor()?),
            op,
        )?);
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
    let wrap = seal::wrap(entropy, &root, &owner.published, &key)?;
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
        (key.id(), holder.published()),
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
        Some(owner.anchor().map_err(fail)?),
        Op::Add {
            member: Member {
                kind: Kind::Account,
                key: joining.root().map_err(fail)?,
            },
            recipient: Some(joining.public),
            via: Vec::new(),
            public: None,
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
/// writing nothing; a generation's pages staged ahead of its `Key`, its run of `Remove`s joining the
/// log with it and its `Key` filing the wraps of every page as its recipients
/// (docs/spec/sync/keys.yaml, Staged, Paged).
struct Deployment {
    root: Digest,
    entries: Vec<KeyringEntry>,
    staged: BTreeMap<String, Staged>,
}

/// A generation staged ahead of its `Key`: the wraps its pages filed, and its run of `Remove`s with
/// the head it chains from.
struct Staged {
    wraps: Vec<Value>,
    base: Digest,
    run: Vec<KeyringEntry>,
}

impl Deployment {
    const fn new(root: Digest, entries: Vec<KeyringEntry>) -> Self {
        Self {
            root,
            entries,
            staged: BTreeMap::new(),
        }
    }

    fn head(&self) -> Result<Digest, String> {
        let last = self.entries.last().ok_or("a keyring with no entries")?;
        decoded(&last.bytes)?.digest().map_err(fail)
    }

    fn joined(&self, member: &Digest) -> Result<bool, String> {
        let mut joined = false;
        for held in &self.entries {
            let entry = decoded(&held.bytes)?;
            match entry.body.op {
                Op::Add { member: added, .. } if added.key == *member => joined = true,
                Op::Remove { member: removed } if removed.key == *member => joined = false,
                Op::Reset { keep, .. } => {
                    joined = keep == *member || (joined && entry.body.signer == *member);
                }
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

    /// A staging page: its wraps filed under its generation, and its `Remove`s chained from the
    /// head, starting the next run, or from its run's tip.
    fn stage(&mut self, key: &str, wraps: &[Value], run: &[Value]) -> Result<(), String> {
        let head = self.head()?;
        let staging = self.staged.entry(key.to_owned()).or_insert(Staged {
            wraps: Vec::new(),
            base: head,
            run: Vec::new(),
        });
        for bytes in run {
            let Value::Bytes(bytes) = bytes else {
                return Err("a staged entry that is not bytes".to_owned());
            };
            let entry = decoded(bytes)?;
            if !matches!(entry.body.op, Op::Remove { .. }) {
                return Err("a staged entry that is no `Remove`".to_owned());
            }
            if entry.body.prev == head {
                staging.base = head;
                staging.run.clear();
            } else if staging.base != head {
                return Err("a staged run the log has moved past".to_owned());
            }
            let tip = match staging.run.last() {
                Some(last) => decoded(&last.bytes)?.digest().map_err(fail)?,
                None => staging.base,
            };
            if entry.body.prev != tip {
                return Err("a staged entry whose prev is not its run's tip".to_owned());
            }
            staging.run.push(KeyringEntry {
                bytes: bytes.clone(),
                recipients: Vec::new(),
            });
        }
        staging.wraps.extend(
            wraps
                .iter()
                .filter(|wrap| wrap.get("key").and_then(Value::as_str) == Some(key))
                .cloned(),
        );
        Ok(())
    }

    fn append(&mut self, args: &value::Object) -> Result<Value, String> {
        let Some(Value::Array(entries)) = args.get("entries") else {
            return Err("an append with no entries".to_owned());
        };
        let wraps = match args.get("wraps") {
            Some(Value::Array(wraps)) => wraps.as_slice(),
            _ => &[],
        };
        let stage = match args.get("stage") {
            Some(Value::Object(stage)) => stage
                .get("key")
                .and_then(Value::as_str)
                .map(|key| (key.to_owned(), stage.get("entries"))),
            _ => None,
        };
        let run = match stage.as_ref().and_then(|(_, run)| *run) {
            Some(Value::Array(run)) => run.as_slice(),
            _ => &[],
        };
        if !run.is_empty() && !entries.is_empty() {
            return Err("a staged run beside entries its call appends".to_owned());
        }
        let mut signed = Vec::with_capacity(entries.len());
        for bytes in entries {
            let Value::Bytes(bytes) = bytes else {
                return Err("an entry that is not bytes".to_owned());
            };
            signed.push((decoded(bytes)?, bytes.clone()));
        }
        let keyed = signed.iter().find_map(|(entry, _)| match &entry.body.op {
            Op::Key { id, .. } => Some(Hex::encode(id)),
            _ => None,
        });
        if let Some((key, _)) = &stage
            && keyed.as_ref().is_none_or(|keyed| keyed != key)
        {
            if keyed.is_some() {
                return Err("a staging beside the `Key` of another generation".to_owned());
            }
            self.stage(key, wraps, run)?;
            if signed.is_empty() {
                return self.answer();
            }
        }
        let head = self.head()?;
        let staging = keyed.as_ref().and_then(|key| self.staged.remove(key));
        if let Some(staging) = &staging
            && staging.base == head
            && let Some(last) = staging.run.last()
            && signed.first().is_some_and(|(first, _)| {
                decoded(&last.bytes)
                    .and_then(|last| last.digest().map_err(fail))
                    .is_ok_and(|tip| tip == first.body.prev)
            })
        {
            self.entries.extend(staging.run.iter().cloned());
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
        let filed: Vec<&Value> = staging
            .iter()
            .flat_map(|staging| &staging.wraps)
            .chain(wraps)
            .collect();
        for (entry, bytes) in signed {
            if entry.body.prev != self.head()? {
                return Err("an entry whose prev is not the head".to_owned());
            }
            // A `Key`'s whole recipients, which its delta admits: the wraps its staging and its call
            // carry, in member order.
            let recipients = match &entry.body.op {
                Op::Key { id, .. } => {
                    self.staged.clear();
                    recipients(&filed, &Hex::encode(id))
                }
                _ => Vec::new(),
            };
            self.entries.push(KeyringEntry { bytes, recipients });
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
                result: self
                    .append(&append.args)
                    .map_err(remote::KeyringRefusal::plain),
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
                entries.push(entry_answer(at, held));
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

/// A `Key`'s recipients from the wraps of its generation `id`, in member order.
fn recipients(wraps: &[&Value], id: &str) -> Vec<KeyringRecipient> {
    let mut recipients: Vec<KeyringRecipient> = wraps
        .iter()
        .filter(|wrap| wrap.get("key").and_then(Value::as_str) == Some(id))
        .filter_map(|wrap| {
            Some(KeyringRecipient {
                kind: match wrap.get("kind").and_then(Value::as_str)? {
                    "link" => 1,
                    "recovery" => 2,
                    "account" => 3,
                    _ => 0,
                },
                member: unhex(wrap.get("member").and_then(Value::as_str)?)?,
                recipient: match wrap.get("recipient")? {
                    Value::Bytes(bytes) => bytes.as_slice().try_into().ok()?,
                    _ => return None,
                },
            })
        })
        .collect();
    recipients.sort_by_key(|each| (each.member, each.kind));
    recipients
}

/// One entry as a read of its log answers it: its place, its bytes and a `Key`'s recipients.
fn entry_answer(at: usize, held: &KeyringEntry) -> Value {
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
    Value::Object(entry)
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
    let wrap = seal::wrap(&mut entropy, &root, &b.published, &key).map_err(fail)?;
    held_b.wraps.push(KeyringWrap {
        root,
        key: *key.id(),
        member: b.root().map_err(fail)?,
        recipient: b.public,
        bytes: encoded(&wrap, Wrap::encode),
    });

    let mut device_a = Sealing::load(&a.seed, "a", held_a)?;
    let mut device_b = Sealing::load(&b.seed, "b", held_b)?;
    let mut deployment = Deployment::new(root, entries);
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

#[expect(
    clippy::too_many_lines,
    reason = "each forged answer and planted entry, anchored as a member's device signs it"
)]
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
        Some(carol.anchor().map_err(fail)?),
        Op::Add {
            member: Member {
                kind: Kind::Account,
                key: carol_root,
            },
            recipient: None,
            via: Vec::new(),
            public: None,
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

fn lost(seed: Digest, dir: &Path) -> Result<Lost, String> {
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
        result: Err(remote::KeyringRefusal::plain("keyring exists".to_owned())),
    }]);
    lost.refused = u64::from(device.account());
    let mut device = Sealing::load(&solo, "solo", KeyringsHeld::default())?;
    device.root()?;
    let appends = device.appends();
    let append = appends.first().ok_or("no account root appended")?;
    device.answer(vec![remote::KeyringAnswer::Appended {
        id: append.id,
        result: head(append).map_err(remote::KeyringRefusal::plain),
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
        Some(owner.anchor().map_err(fail)?),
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

    let store = keyed(dir, "scale-sealer-lost", &copied(&held))?;
    let mut writer = Sealing::reopen(&owner.seed, "owner", &store, owner.seed)?;
    writer.seal((TABLE, "forked"), FIELD, &Value::Null.encode())?;
    writer.owe((TABLE, "forked"), "other", ("", "member"), false);
    let mut writer = restart(writer, &owner.seed, "owner", &store, [1; 32])?;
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
    let wrap = seal::wrap(&mut entropy, &root, &gone.published, &key).map_err(fail)?;
    held_gone.wraps.push(KeyringWrap {
        root,
        key: *key.id(),
        member: gone.root().map_err(fail)?,
        recipient: gone.public,
        bytes: encoded(&wrap, Wrap::encode),
    });
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    let mut device_gone = Sealing::load(&gone.seed, "member0", held_gone)?;
    let mut deployment = Deployment::new(root, entries);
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
            result: result.map_err(remote::KeyringRefusal::plain),
        }]);
    }
    let envelope = device.seal((TABLE, "removal"), FIELD, &Value::Null.encode())?;
    removal.stale = u64::from(
        seal::sealed_under(&envelope)
            .ok()
            .is_none_or(|(at, _)| at != 1),
    );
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

const MEMBERS: &str = "vaultMembers";

/// The `rooms` row alone: the keys half of rooms' seeds (`rooms.rs`).
pub(crate) fn rooms() -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    let held = rooms::run(&mut lines)?;
    if succession::newcomer(&mut lines)? && held {
        Ok(lines)
    } else {
        for line in &lines {
            println!("{line}");
        }
        Err("sealer: rooms: a seed is not held".to_owned())
    }
}

fn membership_schema() -> StoreSchema {
    let table = |name: &str| {
        std::sync::Arc::new(TableDef {
            name: name.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
        })
    };
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![table(TABLE), table(MEMBERS)],
    }
}

fn delivered(table: &str, id: &str, fields: &[(&str, &str)]) -> AuthoritativeRow {
    let mut row = value::Object::new();
    row.insert("_creationTime", Value::Float64(1.0));
    for (name, text) in fields {
        row.insert(*name, Value::String((*text).to_owned()));
    }
    AuthoritativeRow {
        table: table.to_owned(),
        local_document_id: None,
        server_document_id: id.to_owned(),
        plain_hash: "h".to_owned(),
        row: Some(value::Shared::from(&Value::Object(row))),
        logical_clock: Some(1),
        received_time: 1,
    }
}

/// A store the deployment delivered the vault `vault` and `member`'s membership row `row` of it,
/// which a push of this device then deleted and the deployment has not answered.
fn deleted(
    dir: &Path,
    vault: &str,
    row: &str,
    member: &str,
) -> Result<EmbeddedStore, StorageError> {
    queued_write(dir, vault, row, member, Wrote::Deleted)
}

/// What a queued push did to a delivered membership row.
#[derive(Clone, Copy)]
pub(super) enum Wrote<'a> {
    Deleted,
    /// Patched it to name this user.
    Patched(&'a str),
    /// Left it, and inserted the row named first, naming the user named second.
    Inserted(&'a str, &'a str),
}

/// A store the deployment delivered the vault `vault` and each membership row of it `members`
/// names with the user it names.
fn members_store(
    dir: &Path,
    vault: &str,
    members: &[(&str, &str)],
) -> Result<EmbeddedStore, StorageError> {
    let store = blank(dir, "scale-sealer-crashed")?;
    let mut rows = vec![delivered(TABLE, vault, &[])];
    for (row, member) in members {
        rows.push(delivered(
            MEMBERS,
            row,
            &[("vault", vault), ("user", member)],
        ));
    }
    store.remote().page().write(RemotePageWrite {
        withheld: Vec::new(),
        subscription: "members".to_owned(),
        members: Membership::Whole(
            rows.iter()
                .map(|row| RemoteMember {
                    table: row.table.clone(),
                    server_document_id: row.server_document_id.clone(),
                })
                .collect(),
        ),
        projections: rows,
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
        landed: Vec::new(),
    })?;
    Ok(store)
}

/// A store the deployment delivered the vault `vault` and `member`'s membership row `row` of it,
/// which a push of this device then wrote as `wrote` says, and the deployment has not answered.
pub(super) fn queued_write(
    dir: &Path,
    vault: &str,
    row: &str,
    member: &str,
    wrote: Wrote<'_>,
) -> Result<EmbeddedStore, StorageError> {
    let store = members_store(dir, vault, &[(row, member)])?;
    queue(&store, "removed", (vault, row), wrote)?;
    Ok(store)
}

/// A fresh store of the membership schema under `dir` as `name`.
fn blank(dir: &Path, name: &str) -> Result<EmbeddedStore, StorageError> {
    let path = crate::fixture::fresh(dir, name);
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&membership_schema())?;
    Ok(store)
}

/// A fresh store under `dir` as `name` that keeps `held` as a device's store keeps its keyrings,
/// so [`Sealing::reopen`] loads them as an open of that device does.
fn keyed(dir: &Path, name: &str, held: &KeyringsHeld) -> Result<EmbeddedStore, String> {
    let store = blank(dir, name).map_err(|error| error.to_string())?;
    store
        .keyrings()
        .keep("bench", held)
        .map_err(|error| error.to_string())?;
    Ok(store)
}

/// docs/spec/sync/keys.yaml, Held: `device` restarted as the core does it: its turn kept in
/// `store`, the keys dropped, and what `store` holds opened again under the fresh draw `drawn`
/// its host hands the open.
fn restart(
    mut device: Sealing,
    seed: &Digest,
    user: &str,
    store: &EmbeddedStore,
    drawn: Digest,
) -> Result<Sealing, String> {
    device.keep(store)?;
    drop(device);
    Sealing::reopen(seed, user, store, drawn)
}

/// A push `mutation` of this device queued in `store` that writes the membership row `row` of
/// the vault `vault` as `wrote` says, which the deployment has not answered.
pub(super) fn queue(
    store: &EmbeddedStore,
    mutation: &str,
    (vault, row): (&str, &str),
    wrote: Wrote<'_>,
) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(value::Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation.to_owned(),
            function: "vaults:remove".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
        }),
    })?;
    member_write(store, vault, row, wrote)?;
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

/// Stages the write `wrote` names of the membership row `row` of `vault` in the run under way.
fn member_write(
    store: &EmbeddedStore,
    vault: &str,
    row: &str,
    wrote: Wrote<'_>,
) -> Result<(), StorageError> {
    let room = RunRoom {
        read: usize::MAX,
        written: usize::MAX,
    };
    match wrote {
        Wrote::Deleted => store.run().write(
            &RunWrite::Delete {
                table: MEMBERS.to_owned(),
                id: row.to_owned(),
                root: true,
            },
            room,
            &[],
        )?,
        Wrote::Inserted(inserted, user) => store.run().write(
            &RunWrite::Insert {
                table: MEMBERS.to_owned(),
                id: inserted.to_owned(),
                root: true,
            },
            room,
            &Value::Object(value::Object::from([
                ("vault".to_owned(), Value::String(vault.to_owned())),
                ("user".to_owned(), Value::String(user.to_owned())),
            ]))
            .encode(),
        )?,
        Wrote::Patched(user) => store.run().write(
            &RunWrite::Patch {
                table: MEMBERS.to_owned(),
                id: row.to_owned(),
                unset: Vec::new(),
                time: None,
                root: true,
            },
            room,
            &Value::Object(value::Object::from([(
                "user".to_owned(),
                Value::String(user.to_owned()),
            )]))
            .encode(),
        )?,
    };
    Ok(())
}

/// What a membership delete its device committed and then closed on before its keys kept the
/// removal left (docs/spec/sync/keys.yaml, Added, Ordered): the removals the open owed from the
/// queued push, the `Remove` and `Key` entries its first open appended, and those a second open,
/// the push still queued once the deployment ordered them, appended again.
#[derive(Clone, Copy, Default)]
struct Crashed {
    owed: u64,
    removes: u64,
    keys: u64,
    again: u64,
}

fn rekeys(appends: &[remote::KeyringAppend]) -> Result<(u64, u64), String> {
    let (mut removes, mut keys) = (0, 0);
    for append in appends {
        let Some(Value::Array(entries)) = append.args.get("entries") else {
            continue;
        };
        for bytes in entries {
            let Value::Bytes(bytes) = bytes else {
                continue;
            };
            match decoded(bytes)?.body.op {
                Op::Remove { .. } => removes += 1,
                Op::Key { .. } => keys += 1,
                _ => {}
            }
        }
    }
    Ok((removes, keys))
}

fn crashed(seed: Digest, dir: &Path) -> Result<Crashed, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let gone = Account::new(&mut entropy, "member0").map_err(fail)?;
    let other = Account::new(&mut entropy, "member1").map_err(fail)?;
    let vault = super::store::numbered_id(200, 0);
    let row = super::store::numbered_id(201, 0);
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    gone.held(&mut entropy, false, &mut held).map_err(fail)?;
    other.held(&mut entropy, false, &mut held).map_err(fail)?;
    let (log, _) =
        audience(&mut entropy, &vault, &owner, &[&gone, &other], &mut held).map_err(fail)?;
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
    let store = deleted(dir, &vault, &row, "member0").map_err(|error| error.to_string())?;
    store
        .keyrings()
        .keep("bench", &copied(&held))
        .map_err(|error| error.to_string())?;
    let mut deployment = Deployment::new(root, entries);
    let mut crashed = Crashed::default();

    let mut device = Sealing::reopen(&owner.seed, "owner", &store, owner.seed)?;
    device.queued(&store, MEMBERS, "user", ("vault", TABLE));
    crashed.owed = u64::try_from(device.owed()).unwrap_or(u64::MAX);
    device.advance(&store)?;
    let appends = device.appends();
    (crashed.removes, crashed.keys) = rekeys(&appends)?;
    let mut answers = Vec::with_capacity(appends.len());
    for append in &appends {
        answers.push(remote::KeyringAnswer::Appended {
            id: append.id,
            result: deployment
                .append(&append.args)
                .map_err(remote::KeyringRefusal::plain),
        });
    }
    device.answer(answers);
    let mut again = restart(device, &owner.seed, "owner", &store, [1; 32])?;
    again.queued(&store, MEMBERS, "user", ("vault", TABLE));
    again.advance(&store)?;
    let (removes, keys) = rekeys(&again.appends())?;
    crashed.again = removes + keys;
    Ok(crashed)
}

/// A store whose push inserted the vault `vault` and `member`'s membership row `row` of it under
/// the ids this device minted, which the deployment's settlement then filed under `hosted`, no page
/// disclosing either row, so the device holds neither.
fn created_store(
    dir: &Path,
    vault: &str,
    row: &str,
    member: &str,
    hosted: (&str, &str),
) -> Result<EmbeddedStore, StorageError> {
    let path = crate::fixture::fresh(dir, "scale-sealer-created");
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        crate::KEY,
        inputs.now,
    )?;
    store.migration().prepare(&membership_schema())?;
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(value::Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: "created".to_owned(),
            function: "vaults:create".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
        }),
    })?;
    let room = RunRoom {
        read: usize::MAX,
        written: usize::MAX,
    };
    store.run().write(
        &RunWrite::Insert {
            table: TABLE.to_owned(),
            id: vault.to_owned(),
            root: true,
        },
        room,
        &Value::Object(value::Object::new()).encode(),
    )?;
    let mut membership = value::Object::new();
    membership.insert("vault", Value::String(vault.to_owned()));
    membership.insert("user", Value::String(member.to_owned()));
    store.run().write(
        &RunWrite::Insert {
            table: MEMBERS.to_owned(),
            id: row.to_owned(),
            root: true,
        },
        room,
        &Value::Object(membership).encode(),
    )?;
    let finished = store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    let mapping = |table: &str, local: &str, server: &str| RemoteIdMap {
        table: table.to_owned(),
        server_document_id: server.to_owned(),
        local_document_id: local.to_owned(),
    };
    store.remote().settlement().write(&RemoteSettlementWrite {
        rows: None,
        mutation_id: "created",
        expected_commit_seq: finished.commit_seq,
        now_ms: 2,
        outcome: RemoteSettlementOutcome::Applied {
            ids: vec![
                mapping(TABLE, vault, hosted.0),
                mapping(MEMBERS, row, hosted.1),
            ],
            dropped: Vec::new(),
            schedules: Vec::new(),
            projections: Vec::new(),
            revisions: std::sync::Arc::from(Vec::new()),
            committed_at: Some(2),
        },
        observed: None,
    })?;
    Ok(store)
}

/// What a fake directory files of each log a device appends: its entries by root, and the root
/// each name's `Root` entry gave it.
#[derive(Default)]
struct Filed {
    logs: BTreeMap<Digest, Vec<KeyringEntry>>,
    names: BTreeMap<String, Vec<Digest>>,
}

impl Filed {
    /// The deployment holding every log of `held` and each of `users` named by its account.
    fn holding(
        held: &KeyringsHeld,
        users: &[String],
        accounts: &[&Account],
    ) -> Result<Self, String> {
        let mut filed = Self::default();
        for (root, entries) in &held.logs {
            filed.logs.insert(*root, entries.clone());
        }
        for (user, account) in users.iter().zip(accounts) {
            filed
                .names
                .entry(user.clone())
                .or_default()
                .push(account.root().map_err(fail)?);
        }
        Ok(filed)
    }

    fn named(name: &Name) -> String {
        match name {
            Name::Account { user } => user.clone(),
            Name::Audience { table, row } | Name::Row { table, row, .. } => {
                format!("{table}:{row}")
            }
        }
    }

    fn append(&mut self, args: &value::Object) -> Result<Value, String> {
        let Some(Value::Array(entries)) = args.get("entries") else {
            return Err("an append with no entries".to_owned());
        };
        if entries.is_empty() {
            return Ok(Value::Null);
        }
        let mut root = None;
        for bytes in entries {
            let Value::Bytes(bytes) = bytes else {
                return Err("an entry that is not bytes".to_owned());
            };
            let entry = decoded(bytes)?;
            let held = KeyringEntry {
                bytes: bytes.clone(),
                recipients: Vec::new(),
            };
            if let Op::Root { name, .. } = &entry.body.op {
                let digest = entry.digest().map_err(fail)?;
                if self.logs.contains_key(&digest) {
                    return Err(format!("keyring {} exists", Hex::encode(&digest)));
                }
                self.names
                    .entry(Self::named(name))
                    .or_default()
                    .push(digest);
                self.logs.insert(digest, vec![held]);
                root = Some(digest);
                continue;
            }
            let at = self
                .logs
                .iter()
                .find(|(_, log)| {
                    log.last()
                        .and_then(|last| decoded(&last.bytes).ok())
                        .and_then(|last| last.digest().ok())
                        == Some(entry.body.prev)
                })
                .map(|(root, _)| *root)
                .ok_or("an entry whose prev is no head")?;
            self.logs.entry(at).or_default().push(held);
            root = Some(at);
        }
        let root = root.ok_or("an append with no entries")?;
        let log = self.logs.get(&root).ok_or("a log")?;
        let last = log.last().ok_or("a log with no entries")?;
        let mut head = value::Object::with_capacity(3);
        head.insert("root", Value::String(Hex::encode(&root)));
        head.insert(
            "head",
            Value::String(Hex::encode(&decoded(&last.bytes)?.digest().map_err(fail)?)),
        );
        head.insert("length", number(log.len()));
        Ok(Value::Object(head))
    }

    fn roots(&self, name: &str) -> Value {
        Value::Array(
            self.names
                .get(name)
                .into_iter()
                .flatten()
                .map(|root| Value::String(Hex::encode(root)))
                .collect(),
        )
    }

    fn answer(
        &self,
        key: &str,
        read: &remote::KeyringRead,
        user: &str,
    ) -> Option<Result<Value, remote::KeyringRefusal>> {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        match kind {
            "find" if rest.is_empty() => Some(Ok(self.roots(user))),
            "find" | "user" => Some(Ok(self.roots(rest))),
            "entries" => {
                let Some(log) = self.logs.get(&unhex::<32>(rest)?) else {
                    return Some(Err(remote::KeyringRefusal::plain(format!(
                        "no keyring {rest}"
                    ))));
                };
                let from = match read.args.get("from") {
                    Some(Value::Float64(from)) => *from,
                    _ => 0.0,
                };
                let entries = log
                    .iter()
                    .enumerate()
                    .filter(|(at, _)| ordinal(*at) >= from)
                    .map(|(at, held)| entry_answer(at, held))
                    .collect();
                let mut answer = value::Object::with_capacity(2);
                answer.insert("length", number(log.len()));
                answer.insert("entries", Value::Array(entries));
                Some(Ok(Value::Object(answer)))
            }
            "senders" => Some(Ok(Value::Array(Vec::new()))),
            _ => Some(Ok(Value::Null)),
        }
    }
}

/// The `Root` entries naming the audience a creator's device appended for the vault its own push
/// inserted with its first membership, its account rooted in the same session, once that push
/// settled, no page holding the rows, and `find` answered the vault unrooted
/// (docs/spec/sync/keys.yaml, Added, Trusted); and whether its online seal to that audience
/// sealed at the end, each append answered `late` rounds after it was sent
/// (docs/spec/fields/sealed.yaml, Unkeyed; docs/spec/sync/keys.yaml, Anchored).
fn created(seed: Digest, dir: &Path, late: usize) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let vault = crate::fixture::minted(TABLE, 0);
    let row = crate::fixture::minted(MEMBERS, 0);
    let hosted = (
        super::store::numbered_id(200, 1),
        super::store::numbered_id(201, 1),
    );
    let store = created_store(dir, &vault, &row, "owner", (&hosted.0, &hosted.1))
        .map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", KeyringsHeld::default())?;
    let mut filed = Filed::default();
    // docs/spec/sync/keys.yaml, Rooted: the creator's device names its row by the id it minted.
    let audience = format!("{TABLE}:{vault}");
    let mut held: Vec<(usize, remote::KeyringAnswer)> = Vec::new();
    for round in 0..16 {
        if round == 1 {
            device.owe((TABLE, &vault), "owner", (MEMBERS, &row), false);
        }
        device.turn(&store)?;
        let mut answers = Vec::new();
        for append in device.appends() {
            let answer = remote::KeyringAnswer::Appended {
                id: append.id,
                result: filed
                    .append(&append.args)
                    .map_err(remote::KeyringRefusal::plain),
            };
            held.push((round + late, answer));
        }
        for (key, read) in device.reads() {
            if let Some(result) = filed.answer(&key, &read, "owner") {
                answers.push(remote::KeyringAnswer::Read { key, result });
            }
        }
        let (due, later): (Vec<_>, Vec<_>) = held.into_iter().partition(|(at, _)| *at <= round);
        held = later;
        let mut first: Vec<_> = due.into_iter().map(|(_, answer)| answer).collect();
        first.extend(answers);
        device.answer(first);
    }
    let sealed = u64::from(
        device
            .seal_online((TABLE, &vault), FIELD, b"sealed")
            .is_ok(),
    );
    let roots =
        u64::try_from(filed.names.get(&audience).map_or_default(Vec::len)).unwrap_or(u64::MAX);
    Ok((roots, sealed))
}

/// What a creator's device does across a restart after the deployment refused the first root it
/// appended for its own new audience (docs/spec/sync/keys.yaml, Ordered, Hosted).
struct Rerooted {
    /// Whether the restarted device holds the refused root as its audience's.
    held: bool,
    /// Whether the restarted device reads the refused root's entries.
    read: bool,
    /// The roots the deployment filed for the audience once it answers appends again.
    roots: u64,
    /// Whether the creator's online seal to its audience sealed at the end.
    sealed: u64,
}

/// The digest of the root of `audience` an append `args` carries first, if it carries one.
fn rooted_by(args: &value::Object, audience: &str) -> Result<Option<Digest>, String> {
    let Some(Value::Array(entries)) = args.get("entries") else {
        return Ok(None);
    };
    let Some(Value::Bytes(bytes)) = entries.first() else {
        return Ok(None);
    };
    let entry = decoded(bytes)?;
    match &entry.body.op {
        Op::Root { name, .. } if Filed::named(name) == audience => {
            Ok(Some(entry.digest().map_err(fail)?))
        }
        _ => Ok(None),
    }
}

/// One round of `device` against `filed`: its turn, each append answered as `answer` says given
/// the root of `audience` it carries, and each read answered.
fn answered_round(
    device: &mut Sealing,
    store: &EmbeddedStore,
    filed: &mut Filed,
    audience: &str,
    answer: &mut dyn FnMut(
        &mut Filed,
        Option<Digest>,
        remote::KeyringAppend,
    ) -> remote::KeyringAnswer,
) -> Result<(), String> {
    device.turn(store)?;
    let mut answers = Vec::new();
    for append in device.appends() {
        let root = rooted_by(&append.args, audience)?;
        answers.push(answer(filed, root, append));
    }
    for (key, read) in device.reads() {
        if let Some(result) = filed.answer(&key, &read, "owner") {
            answers.push(remote::KeyringAnswer::Read { key, result });
        }
    }
    device.answer(answers);
    Ok(())
}

/// `append` filed by `filed` and answered as the deployment answers it.
fn filed_answer(filed: &mut Filed, append: &remote::KeyringAppend) -> remote::KeyringAnswer {
    remote::KeyringAnswer::Appended {
        id: append.id,
        result: filed
            .append(&append.args)
            .map_err(remote::KeyringRefusal::plain),
    }
}

/// One round of `device` against `filed`, the first root of `audience` refused while `refused`
/// is `None` and named there.
fn reroot_round(
    device: &mut Sealing,
    store: &EmbeddedStore,
    filed: &mut Filed,
    audience: &str,
    refused: &mut Option<Digest>,
) -> Result<(), String> {
    answered_round(
        device,
        store,
        filed,
        audience,
        &mut |filed, root, append| match (root, *refused) {
            (Some(root), None) => {
                *refused = Some(root);
                remote::KeyringAnswer::Appended {
                    id: append.id,
                    result: Err(remote::KeyringRefusal::plain("refused".to_owned())),
                }
            }
            _ => filed_answer(filed, &append),
        },
    )
}

/// What a creator's device does once the session carrying the first root of its own new audience
/// ended before the deployment answered it (docs/spec/sync/keys.yaml, Ordered, Succeeded).
struct Lapsed {
    /// The roots the deployment filed for the audience at the end.
    roots: u64,
    /// The appends the deployment refused after the session ended.
    refused: u64,
    /// Whether the value sealed before the session ended opens at the end.
    opened: bool,
    /// Whether the creator's online seal to its audience sealed at the end.
    sealed: bool,
}

/// A creator's device that sealed a value under the first root of the vault its own push
/// inserted, whose session then ended before that root's append was answered, the deployment
/// having filed it when `landed`; then run against a deployment that files its appends.
fn ended_root(seed: Digest, dir: &Path, landed: bool) -> Result<Lapsed, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let vault = crate::fixture::minted(TABLE, 0);
    let row = crate::fixture::minted(MEMBERS, 0);
    let hosted = (
        super::store::numbered_id(200, 1),
        super::store::numbered_id(201, 1),
    );
    let store = created_store(dir, &vault, &row, "owner", (&hosted.0, &hosted.1))
        .map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", KeyringsHeld::default())?;
    let mut filed = Filed::default();
    let audience = format!("{TABLE}:{vault}");
    let mut sealed = None;
    let mut refused = 0;
    for round in 0..24 {
        if round == 1 {
            device.owe((TABLE, &vault), "owner", (MEMBERS, &row), false);
        }
        device.turn(&store)?;
        let mut answers = Vec::new();
        for append in device.appends() {
            let root = rooted_by(&append.args, &audience)?;
            if root.is_some() && sealed.is_none() {
                if landed {
                    filed.append(&append.args)?;
                }
                sealed = Some(device.seal((TABLE, &vault), FIELD, b"before")?);
                answers.push(remote::KeyringAnswer::Unanswered { id: append.id });
                continue;
            }
            let answer = filed_answer(&mut filed, &append);
            if matches!(
                &answer,
                remote::KeyringAnswer::Appended { result: Err(_), .. }
            ) {
                refused += 1;
            }
            answers.push(answer);
        }
        for (key, read) in device.reads() {
            if let Some(result) = filed.answer(&key, &read, "owner") {
                answers.push(remote::KeyringAnswer::Read { key, result });
            }
        }
        device.answer(answers);
    }
    let Some(envelope) = sealed else {
        return Err("a creator that appended no root of its audience".to_owned());
    };
    let opened = device
        .open((TABLE, &vault), FIELD, &envelope)
        .is_ok_and(|plain| plain == b"before");
    let sealed = device.seal_online((TABLE, &vault), FIELD, b"after").is_ok();
    let roots =
        u64::try_from(filed.names.get(&audience).map_or_default(Vec::len)).unwrap_or(u64::MAX);
    Ok(Lapsed {
        roots,
        refused,
        opened,
        sealed,
    })
}

/// A creator's device that sealed a value under the first root of the vault its own push
/// inserted, restarted from its store before the root's append was answered, the deployment
/// having filed it when `landed`; then run against a deployment that files its appends
/// (docs/spec/sync/keys.yaml, Ordered; principles.NoLoss).
fn restarted_root(seed: Digest, dir: &Path, landed: bool) -> Result<Lapsed, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let vault = crate::fixture::minted(TABLE, 0);
    let row = crate::fixture::minted(MEMBERS, 0);
    let hosted = (
        super::store::numbered_id(200, 1),
        super::store::numbered_id(201, 1),
    );
    let store = created_store(dir, &vault, &row, "owner", (&hosted.0, &hosted.1))
        .map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", KeyringsHeld::default())?;
    let mut filed = Filed::default();
    let audience = format!("{TABLE}:{vault}");
    let mut sealed = None;
    for round in 0..16 {
        if round == 1 {
            device.owe((TABLE, &vault), "owner", (MEMBERS, &row), false);
        }
        device.turn(&store)?;
        let mut answers = Vec::new();
        for append in device.appends() {
            if rooted_by(&append.args, &audience)?.is_some() {
                if landed {
                    filed.append(&append.args)?;
                }
                sealed = Some(device.seal((TABLE, &vault), FIELD, b"before")?);
                continue;
            }
            answers.push(filed_answer(&mut filed, &append));
        }
        for (key, read) in device.reads() {
            if let Some(result) = filed.answer(&key, &read, "owner") {
                answers.push(remote::KeyringAnswer::Read { key, result });
            }
        }
        device.answer(answers);
        if sealed.is_some() {
            break;
        }
    }
    let Some(envelope) = sealed else {
        return Err("a creator that appended no root of its audience".to_owned());
    };
    let mut device = restart(device, &owner.seed, "owner", &store, [seed[0] ^ 1; 32])?;
    let mut refused = 0;
    for _ in 0..24 {
        answered_round(
            &mut device,
            &store,
            &mut filed,
            &audience,
            &mut |filed, _, append| {
                let answer = filed_answer(filed, &append);
                if matches!(
                    &answer,
                    remote::KeyringAnswer::Appended { result: Err(_), .. }
                ) {
                    refused += 1;
                }
                answer
            },
        )?;
    }
    let opened = device
        .open((TABLE, &vault), FIELD, &envelope)
        .is_ok_and(|plain| plain == b"before");
    let sealed = device.seal_online((TABLE, &vault), FIELD, b"after").is_ok();
    let roots =
        u64::try_from(filed.names.get(&audience).map_or_default(Vec::len)).unwrap_or(u64::MAX);
    Ok(Lapsed {
        roots,
        refused,
        opened,
        sealed,
    })
}

/// A device that owes its membership of a delivered vault, restarted from its store while the first
/// root it signed for the vault is in flight, every root of the vault then refused while each
/// `find` of it answers unrooted (docs/spec/sync/keys.yaml, Ordered, Hosted): the roots it appended
/// after the restart.
fn restarted_refusal(seed: Digest, dir: &Path) -> Result<u64, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let vault = super::store::numbered_id(200, 4);
    let row = super::store::numbered_id(201, 4);
    let store = queued_write(dir, &vault, &row, "owner", Wrote::Patched("owner"))
        .map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", KeyringsHeld::default())?;
    let mut filed = Filed::default();
    let audience = format!("{TABLE}:{vault}");
    let mut rooted = false;
    for round in 0..16 {
        if round == 1 {
            device.owe((TABLE, &vault), "owner", (MEMBERS, &row), false);
        }
        device.turn(&store)?;
        let mut answers = Vec::new();
        for append in device.appends() {
            if rooted_by(&append.args, &audience)?.is_some() {
                rooted = true;
                continue;
            }
            answers.push(filed_answer(&mut filed, &append));
        }
        if rooted {
            break;
        }
        for (key, read) in device.reads() {
            if let Some(result) = filed.answer(&key, &read, "owner") {
                answers.push(remote::KeyringAnswer::Read { key, result });
            }
        }
        device.answer(answers);
    }
    if !rooted {
        return Err("a device that appended no root of the vault".to_owned());
    }
    let mut device = restart(device, &owner.seed, "owner", &store, [seed[0] ^ 1; 32])?;
    let mut roots = 0;
    for _ in 0..16 {
        answered_round(
            &mut device,
            &store,
            &mut filed,
            &audience,
            &mut |filed, root, append| match root {
                Some(_) => {
                    roots += 1;
                    remote::KeyringAnswer::Appended {
                        id: append.id,
                        result: Err(remote::KeyringRefusal::plain("refused".to_owned())),
                    }
                }
                None => filed_answer(filed, &append),
            },
        )?;
    }
    Ok(roots)
}

/// A creator's device whose turn signs the first root of the vault its own push inserted and keeps
/// nothing else, its owed membership kept the turn before, restarted from its store before the
/// root's append is answered (docs/spec/sync/keys.yaml, Ordered, Held): whether the reopened device
/// holds that root in flight.
fn signed_alone(seed: Digest, dir: &Path) -> Result<bool, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let vault = crate::fixture::minted(TABLE, 0);
    let row = crate::fixture::minted(MEMBERS, 0);
    let hosted = (
        super::store::numbered_id(200, 1),
        super::store::numbered_id(201, 1),
    );
    let store = created_store(dir, &vault, &row, "owner", (&hosted.0, &hosted.1))
        .map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", KeyringsHeld::default())?;
    let mut filed = Filed::default();
    let audience = format!("{TABLE}:{vault}");
    let mut root = None;
    for round in 0..16 {
        if round == 1 {
            device.owe((TABLE, &vault), "owner", (MEMBERS, &row), false);
        }
        device.keep(&store)?;
        device.turn(&store)?;
        let mut answers = Vec::new();
        for append in device.appends() {
            if let Some(rooted) = rooted_by(&append.args, &audience)? {
                root = Some(rooted);
                continue;
            }
            answers.push(filed_answer(&mut filed, &append));
        }
        if root.is_some() {
            break;
        }
        for (key, read) in device.reads() {
            if let Some(result) = filed.answer(&key, &read, "owner") {
                answers.push(remote::KeyringAnswer::Read { key, result });
            }
        }
        device.answer(answers);
    }
    let root = root.ok_or("a creator that appended no root of its audience")?;
    let device = restart(device, &owner.seed, "owner", &store, [seed[0] ^ 1; 32])?;
    Ok(device
        .reads()
        .contains_key(&format!("entries:{}", Hex::encode(&root))))
}

/// The push a creator's device withholds once the deployment refused the first root of the vault
/// its own push inserted, after the device sealed a value under it and bound that seal to its
/// first push, its sender record then refused with the root (docs/spec/sync/keys.yaml, Ordered).
fn refused_record(
    seed: Digest,
    dir: &Path,
    (settled, record_first): (bool, bool),
) -> Result<Option<u64>, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let vault = crate::fixture::minted(TABLE, 0);
    let row = crate::fixture::minted(MEMBERS, 0);
    let hosted = (
        super::store::numbered_id(200, 1),
        super::store::numbered_id(201, 1),
    );
    let store = created_store(dir, &vault, &row, "owner", (&hosted.0, &hosted.1))
        .map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", KeyringsHeld::default())?;
    let mut filed = Filed::default();
    let audience = format!("{TABLE}:{vault}");
    let refusal = |id: u64, why: &str| remote::KeyringAnswer::Appended {
        id,
        result: Err(remote::KeyringRefusal::plain(why.to_owned())),
    };
    let mut held = None;
    let mut sealed = 0;
    for round in 0..24 {
        if round == 1 {
            device.owe((TABLE, &vault), "owner", (MEMBERS, &row), false);
        }
        device.turn(&store)?;
        let mut answers = Vec::new();
        for append in device.appends() {
            if sealed == 0 && rooted_by(&append.args, &audience)?.is_some() {
                device.seal((TABLE, &vault), FIELD, b"refused")?;
                device.bind(1);
                sealed = 1;
                if record_first {
                    held = Some(append.id);
                } else {
                    answers.push(refusal(append.id, "refused"));
                }
                continue;
            }
            if sealed == 1 && sends(&append.args) > 0 {
                answers.push(refusal(append.id, "no keyring"));
                answers.extend(held.take().map(|id| refusal(id, "refused")));
                sealed += 1;
                continue;
            }
            answers.push(filed_answer(&mut filed, &append));
        }
        if !settled || sealed == 0 {
            for (key, read) in device.reads() {
                if let Some(result) = filed.answer(&key, &read, "owner") {
                    answers.push(remote::KeyringAnswer::Read { key, result });
                }
            }
        }
        device.answer(answers);
    }
    if sealed < 2 {
        return Err("a creator that sent no sender record under its refused root".to_owned());
    }
    Ok(device.withheld())
}

/// A device that owes `owner`'s membership of a vault, its own push's minted one when `minted`
/// and a delivered one otherwise, every root of whose audience the deployment refuses while it
/// answers each `find` of it as unrooted: the roots it appended, and what an online seal to the
/// audience then answers (docs/spec/sync/keys.yaml, Rooted, Ordered).
fn refused_first(seed: Digest, dir: &Path, minted: bool) -> Result<(u64, String), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let (vault, row) = if minted {
        (
            crate::fixture::minted(TABLE, 0),
            crate::fixture::minted(MEMBERS, 0),
        )
    } else {
        (
            super::store::numbered_id(200, 2),
            super::store::numbered_id(201, 2),
        )
    };
    let store = if minted {
        let hosted = (
            super::store::numbered_id(200, 1),
            super::store::numbered_id(201, 1),
        );
        created_store(dir, &vault, &row, "owner", (&hosted.0, &hosted.1))
    } else {
        queued_write(dir, &vault, &row, "owner", Wrote::Patched("owner"))
    }
    .map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", KeyringsHeld::default())?;
    let mut filed = Filed::default();
    let audience = format!("{TABLE}:{vault}");
    let mut roots = 0;
    for round in 0..16 {
        if round == 1 {
            device.owe((TABLE, &vault), "owner", (MEMBERS, &row), false);
        }
        answered_round(
            &mut device,
            &store,
            &mut filed,
            &audience,
            &mut |filed, root, append| match root {
                Some(_) => {
                    roots += 1;
                    remote::KeyringAnswer::Appended {
                        id: append.id,
                        result: Err(remote::KeyringRefusal::plain("refused".to_owned())),
                    }
                }
                None => filed_answer(filed, &append),
            },
        )?;
    }
    let unsealed = match device.seal_online((TABLE, &vault), FIELD, b"refused") {
        Ok(_) => "sealed".to_owned(),
        Err(error) => error,
    };
    Ok((roots, unsealed))
}

/// A device that roots a delivered vault of `n` members besides its own account, `n` past one page
/// of entries so its root is paged over more than one append, the session carrying it ending once its first append was filed and before
/// the rest were answered, then run against a deployment that files its appends, the read that
/// answers the part filed delivered a second time when `twice`
/// (docs/spec/sync/keys.yaml, Hosted, Paged, Ordered): the appends refused, the logs it keeps under
/// the vault's root, and whether an online seal to the vault then seals.
fn paged_root(seed: Digest, dir: &Path, n: usize, twice: bool) -> Result<(u64, u64, bool), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let members: Vec<Account> = (0..n)
        .map(|at| Account::new(&mut entropy, &format!("member{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for member in &members {
        member.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    let vouched: Vec<&Account> = members.iter().collect();
    audience(&mut entropy, "vouched", &owner, &vouched, &mut held).map_err(fail)?;
    let users: Vec<String> = std::iter::once("owner".to_owned())
        .chain((0..n).map(|at| format!("member{at}")))
        .collect();
    let accounts: Vec<&Account> = std::iter::once(&owner).chain(&members).collect();
    let mut filed = Filed::holding(&held, &users, &accounts)?;
    let vault = super::store::numbered_id(200, 3);
    let rows: Vec<String> = (0..users.len())
        .map(|at| super::store::numbered_id(201, 3 + at))
        .collect();
    let named: Vec<(&str, &str)> = rows
        .iter()
        .zip(&users)
        .map(|(row, user)| (row.as_str(), user.as_str()))
        .collect();
    let store = members_store(dir, &vault, &named).map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", copied(&held))?;
    for (row, user) in &named {
        device.owe((TABLE, &vault), user, (MEMBERS, row), false);
    }
    let audience = format!("{TABLE}:{vault}");
    let mut root = None;
    let mut refused = 0;
    let mut kept = 0;
    let mut again = twice;
    for _ in 0..16 {
        let mut ended = false;
        let asked = root.and_then(|root: Digest| {
            let key = format!("entries:{}", Hex::encode(&root));
            let read = device.reads().get(&key).cloned()?;
            Some((key, read))
        });
        answered_round(
            &mut device,
            &store,
            &mut filed,
            &audience,
            &mut |filed, rooted, append| {
                if root.is_none() && rooted.is_some() {
                    root = rooted;
                    ended = true;
                    return filed_answer(filed, &append);
                }
                if ended {
                    return remote::KeyringAnswer::Unanswered { id: append.id };
                }
                let answer = filed_answer(filed, &append);
                if matches!(
                    &answer,
                    remote::KeyringAnswer::Appended { result: Err(_), .. }
                ) {
                    refused += 1;
                }
                answer
            },
        )?;
        if again && let Some((key, read)) = asked {
            again = false;
            if let Some(result) = filed.answer(&key, &read, "owner") {
                device.answer(vec![remote::KeyringAnswer::Read { key, result }]);
            }
        }
        let Some(root) = root else {
            continue;
        };
        kept += u64::try_from(
            device
                .kept()
                .logs
                .iter()
                .filter(|(held, _)| *held == root)
                .count(),
        )
        .unwrap_or(u64::MAX);
    }
    if root.is_none() {
        return Err("a device that appended no root of the vault".to_owned());
    }
    let sealed = device.seal_online((TABLE, &vault), FIELD, b"paged").is_ok();
    Ok((refused, kept, sealed))
}

/// The in-flight roots a device's checks visited rooting `n` rows of its own in one turn, none
/// answered (docs/spec/sync/keys.yaml, Rooted; principles.Cost).
fn rooting_visits(seed: Digest, n: usize) -> Result<u64, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    let rows: Vec<String> = (0..n).map(row).collect();
    device.root_rows(TABLE, &rows)
}

/// What a creator's device does once a session ended before the deployment answered its `Named`
/// entry and its first sender record (docs/spec/sync/keys.yaml, Ordered, Hosted).
struct Unwaited {
    /// The `Named` entries the deployment filed in the audience's log at the end.
    named: u64,
    /// The sender records the deployment filed at the end.
    senders: u64,
    /// The push the device still withholds at the end, if any.
    withheld: Option<u64>,
}

/// Whether `args` appends an entry whose op is `Named`.
fn names_row(args: &value::Object) -> Result<bool, String> {
    let Some(Value::Array(entries)) = args.get("entries") else {
        return Ok(false);
    };
    for bytes in entries {
        if let Value::Bytes(bytes) = bytes
            && matches!(decoded(bytes)?.body.op, Op::Named { .. })
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The sender records `args` appends.
fn sends(args: &value::Object) -> u64 {
    match args.get("senders") {
        Some(Value::Array(senders)) => u64::try_from(senders.len()).unwrap_or(u64::MAX),
        _ => 0,
    }
}

/// A creator's device in its own new audience, its push settled under hosted ids, whose session
/// ended before the deployment answered the `Named` entry and the first sender record it sent,
/// then run against a deployment that files its appends.
fn unwaited(seed: Digest, dir: &Path) -> Result<Unwaited, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let vault = crate::fixture::minted(TABLE, 0);
    let row = crate::fixture::minted(MEMBERS, 0);
    let hosted = (
        super::store::numbered_id(200, 1),
        super::store::numbered_id(201, 1),
    );
    let store = created_store(dir, &vault, &row, "owner", (&hosted.0, &hosted.1))
        .map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", KeyringsHeld::default())?;
    let mut filed = Filed::default();
    let mut named = false;
    let mut sent = false;
    let mut sealed = false;
    let mut senders = 0;
    for round in 0..24 {
        if round == 1 {
            device.owe((TABLE, &vault), "owner", (MEMBERS, &row), false);
        }
        device.turn(&store)?;
        if !sealed
            && device
                .seal_online((TABLE, &vault), FIELD, b"sealed")
                .is_ok()
        {
            sealed = true;
            device.bind(1);
        }
        let mut answers = Vec::new();
        for append in device.appends() {
            let naming = names_row(&append.args)?;
            let sending = sends(&append.args) > 0;
            if (naming && !named) || (sending && !sent) {
                named |= naming;
                sent |= sending;
                answers.push(remote::KeyringAnswer::Unanswered { id: append.id });
                continue;
            }
            let answer = filed_answer(&mut filed, &append);
            if matches!(
                &answer,
                remote::KeyringAnswer::Appended { result: Ok(_), .. }
            ) {
                senders += sends(&append.args);
            }
            answers.push(answer);
        }
        for (key, read) in device.reads() {
            if let Some(result) = filed.answer(&key, &read, "owner") {
                answers.push(remote::KeyringAnswer::Read { key, result });
            }
        }
        device.answer(answers);
    }
    if !named || !sent {
        return Err(format!(
            "a creator that sent no Named entry ({named}) or sender record ({sent})"
        ));
    }
    let mut logged = 0;
    for log in filed.logs.values() {
        for entry in log {
            logged += u64::from(matches!(decoded(&entry.bytes)?.body.op, Op::Named { .. }));
        }
    }
    Ok(Unwaited {
        named: logged,
        senders,
        withheld: device.withheld(),
    })
}

/// A creator's device whose first root of the vault its own push inserted the deployment refused,
/// restarted from its store once the refusal was answered, then run against a deployment that
/// files its appends (docs/spec/sync/keys.yaml, Ordered, Hosted; docs/spec/sync/sealer.yaml, Asked).
fn rerooted(seed: Digest, dir: &Path) -> Result<Rerooted, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let vault = crate::fixture::minted(TABLE, 0);
    let row = crate::fixture::minted(MEMBERS, 0);
    let hosted = (
        super::store::numbered_id(200, 1),
        super::store::numbered_id(201, 1),
    );
    let store = created_store(dir, &vault, &row, "owner", (&hosted.0, &hosted.1))
        .map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", KeyringsHeld::default())?;
    let mut filed = Filed::default();
    let audience = format!("{TABLE}:{vault}");
    let mut refused = None;
    for round in 0..16 {
        if round == 1 {
            device.owe((TABLE, &vault), "owner", (MEMBERS, &row), false);
        }
        reroot_round(&mut device, &store, &mut filed, &audience, &mut refused)?;
        if refused.is_some() {
            break;
        }
    }
    let Some(refused) = refused else {
        return Err("a creator that appended no root of its audience".to_owned());
    };
    let mut device = restart(device, &owner.seed, "owner", &store, [seed[0] ^ 1; 32])?;
    let held = device.sealing_root((TABLE, &vault)).0 == Some(refused);
    let read = device
        .reads()
        .contains_key(&format!("entries:{}", Hex::encode(&refused)));
    let mut answered = Some(refused);
    for _ in 0..16 {
        reroot_round(&mut device, &store, &mut filed, &audience, &mut answered)?;
    }
    let sealed = u64::from(
        device
            .seal_online((TABLE, &vault), FIELD, b"sealed")
            .is_ok(),
    );
    let roots =
        u64::try_from(filed.names.get(&audience).map_or_default(Vec::len)).unwrap_or(u64::MAX);
    Ok(Rerooted {
        held,
        read,
        roots,
        sealed,
    })
}

/// A writer device of `account`, signed in as `user`, in an audience whose log the owner's store
/// `owner` holds: every account's log, its own wrapped, its wrap of the audience's first key, and
/// an audience of its own it admitted the owner's account `inviter` to, so it trusts the owner.
fn writer(
    entropy: &mut Entropy,
    (account, user): (&Account, &str),
    inviter: &Account,
    accounts: &[&Account],
    owner: &KeyringsHeld,
    audience: (Digest, &Key),
) -> Result<Sealing, String> {
    let held = member(entropy, account, Some(inviter), accounts, owner, audience)?;
    Sealing::load(&account.seed, user, held)
}

/// What the store of a member device as [`writer`] makes it holds, trusting `inviter` only when
/// one is given.
fn member(
    entropy: &mut Entropy,
    account: &Account,
    inviter: Option<&Account>,
    accounts: &[&Account],
    owner: &KeyringsHeld,
    audience: (Digest, &Key),
) -> Result<KeyringsHeld, String> {
    let user = account_user(account)?;
    let mut held = KeyringsHeld::default();
    let own = account.root().map_err(fail)?;
    for each in accounts {
        let root = each.root().map_err(fail)?;
        each.held(entropy, root == own, &mut held).map_err(fail)?;
    }
    held.logs.extend(
        owner
            .logs
            .iter()
            .filter(|(root, _)| *root == audience.0)
            .map(|(root, entries)| (*root, entries.clone())),
    );
    if let Some(inviter) = inviter {
        self::audience(
            entropy,
            &format!("{user}-own"),
            account,
            &[inviter],
            &mut held,
        )
        .map_err(fail)?;
    }
    let wrap = seal::wrap(entropy, &audience.0, &account.published, audience.1).map_err(fail)?;
    held.wraps.push(KeyringWrap {
        root: audience.0,
        key: *audience.1.id(),
        member: account.root().map_err(fail)?,
        recipient: account.public,
        bytes: encoded(&wrap, Wrap::encode),
    });
    Ok(held)
}

/// The user an account's root names.
fn account_user(account: &Account) -> Result<String, String> {
    match account.log.first().map(|root| &root.body.op) {
        Some(Op::Root {
            name: Name::Account { user },
            ..
        }) => Ok(user.clone()),
        _ => Err("an account whose root names no user".to_owned()),
    }
}

/// The sender records `device`'s appends carry, as a read of them answers them.
fn records(device: &mut Sealing) -> Vec<Value> {
    device
        .appends()
        .iter()
        .filter_map(|append| match append.args.get("senders") {
            Some(Value::Array(senders)) => Some(senders.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// The sender id a record a read answers names.
fn sender_id(record: &Value) -> &str {
    record
        .get("sender")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// Answers each sender-record read `device` holds as the deployment does from `filed`: the
/// records after the read's `after` under the handle `after` begins with, in sender id order, a
/// page of its `count`.
fn senders(device: &mut Sealing, filed: &[Value]) {
    let mut filed = filed.to_vec();
    filed.sort_by(|a, b| sender_id(a).cmp(sender_id(b)));
    let answers = device
        .reads()
        .into_iter()
        .filter(|(key, _)| key.starts_with("senders:"))
        .map(|(key, read)| {
            let after = read
                .args
                .get("after")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let count = match read.args.get("count") {
                Some(Value::Float64(count)) => count.to_string().parse().unwrap_or(0),
                _ => 0,
            };
            let handle = after.get(..2 * seal::HANDLE).unwrap_or(after);
            let page = filed
                .iter()
                .filter(|record| sender_id(record) > after && sender_id(record).starts_with(handle))
                .take(count)
                .cloned()
                .collect();
            remote::KeyringAnswer::Read {
                key,
                result: Ok(Value::Array(page)),
            }
        })
        .collect();
    device.answer(answers);
}

/// What a reader that read a generation's sender records to its end for one writer's value did
/// with two more writers' values, each record filed after the reader held the one before and the
/// last under a lower sender id, in an audience of `n` members: the new writers' values it waited
/// on and opened, and whether the first, whose record no read carried, still waits Pending
/// (docs/spec/sync/keys.yaml, Sender).
fn handles(seed: Digest, n: usize) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let others: Vec<Account> = (0..n.max(2))
        .map(|at| Account::new(&mut entropy, &format!("member{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let mut accounts: Vec<&Account> = vec![&owner];
    accounts.extend(others.iter());
    let mut held = KeyringsHeld::default();
    for (at, each) in accounts.iter().enumerate() {
        each.held(&mut entropy, at == 0, &mut held).map_err(fail)?;
    }
    let members: Vec<&Account> = others.iter().collect();
    let (log, key) =
        audience(&mut entropy, "handles", &owner, &members, &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let [first, rest @ ..] = others.as_slice() else {
        return Err("an audience of no member".to_owned());
    };
    let mut early = writer(
        &mut entropy,
        (first, "member0"),
        &owner,
        &accounts,
        &held,
        (root, &key),
    )?;
    let plain = Value::Null.encode();
    let mut later = Vec::new();
    for (at, each) in rest.iter().take(3).enumerate() {
        let mut device = writer(
            &mut entropy,
            (each, &format!("member{}", at + 1)),
            &owner,
            &accounts,
            &held,
            (root, &key),
        )?;
        let sealed = device.seal((TABLE, "handles"), FIELD, &plain)?;
        let record = records(&mut device);
        later.push((sealed, record));
    }
    later.sort_by(|(_, a), (_, b)| {
        let id = |records: &[Value]| records.first().map_or_default(sender_id).to_owned();
        id(b).cmp(&id(a))
    });
    let (Some((recorded, record)), Some((lower, below))) = (later.first(), later.last()) else {
        return Err("an audience of fewer than three members".to_owned());
    };
    let mut reader = Sealing::load(&owner.seed, "owner", held)?;

    let unrecorded = early.seal((TABLE, "handles"), FIELD, &plain)?;
    let asked = reader
        .open_online((TABLE, "handles"), FIELD, &unrecorded)
        .is_err_and(|error| error == "loading");
    senders(&mut reader, &[]);
    let refused = u64::from(
        reader
            .open_online((TABLE, "handles"), FIELD, &unrecorded)
            .is_err_and(|error| error == "pending sender record"),
    );

    let mut opened = 0;
    let mut filed = Vec::new();
    for (value, record) in [(recorded, record), (lower, below)] {
        filed.extend(record.iter().cloned());
        let waited = reader
            .open_online((TABLE, "handles"), FIELD, value)
            .is_err_and(|error| error == "loading");
        senders(&mut reader, &filed);
        opened += u64::from(
            asked
                && waited
                && reader
                    .open_online((TABLE, "handles"), FIELD, value)
                    .is_ok_and(|opened| opened == plain),
        );
    }
    Ok((opened, refused))
}

/// What a reader did with a writer's value it met before the writer's sender record, in an
/// audience of `n` members, in three orders of the record's arrival: the deployment's read,
/// asked after the value was met, ending without it and then a link carrying it; that read
/// ending without it and then the deployment filing it; and a link carrying it before any read
/// ended. The opens refused forged while the record was still to come, and the values opened
/// once it arrived (docs/spec/sync/keys.yaml, Sender; docs/spec/sync/peers.yaml, Sealed).
fn arrived(seed: Digest, n: usize) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let others: Vec<Account> = (0..n.max(1))
        .map(|at| Account::new(&mut entropy, &format!("member{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let mut accounts: Vec<&Account> = vec![&owner];
    accounts.extend(others.iter());
    let mut held = KeyringsHeld::default();
    for (at, each) in accounts.iter().enumerate() {
        each.held(&mut entropy, at == 0, &mut held).map_err(fail)?;
    }
    let members: Vec<&Account> = others.iter().collect();
    let (log, key) =
        audience(&mut entropy, "arrived", &owner, &members, &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let first = others.first().ok_or("an audience of no member")?;
    let mut author = writer(
        &mut entropy,
        (first, "member0"),
        &owner,
        &accounts,
        &held,
        (root, &key),
    )?;
    let plain = Value::Null.encode();
    let envelope = author.seal((TABLE, "arrived"), FIELD, &plain)?;
    let record = records(&mut author);
    let (mut forged, mut opened) = (0, 0);
    for order in 0..3 {
        let mut reader = Sealing::load(&owner.seed, "owner", copied(&held))?;
        let met = reader.open_online((TABLE, "arrived"), FIELD, &envelope);
        let read = reader
            .reads()
            .into_keys()
            .find(|key| key.starts_with("senders:"))
            .ok_or_else(|| format!("no sender read after {met:?}"))?;
        if order < 2 {
            senders(&mut reader, &[]);
            forged += u64::from(
                reader
                    .open_online((TABLE, "arrived"), FIELD, &envelope)
                    .is_err_and(|error| error == "forged"),
            );
        }
        if order == 1 {
            senders(&mut reader, &record);
        } else {
            reader.answer(vec![answered(read, Value::Array(record.clone()))]);
        }
        opened += u64::from(
            met.is_err_and(|error| error == "loading")
                && reader
                    .open_online((TABLE, "arrived"), FIELD, &envelope)
                    .is_ok_and(|opened| opened == plain),
        );
    }
    Ok((forged, opened))
}

/// What a reader did with a writer's value it met beside another member's sender record filed
/// under an id it chose that begins with the writer's handle, in an audience of `n` members: the
/// record decodes and its signer is admitted, but its signature names another id. In two orders:
/// the deployment holding that record alone under an id below the writer's, the writer's record
/// then coming by a link; and a link carrying that record under an id above the writer's, the
/// deployment then holding both. The opens refused forged while the writer's record was still to
/// come, and the values opened once it arrived (docs/spec/sync/keys.yaml, Sender).
fn collided(seed: Digest, n: usize) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let others: Vec<Account> = (0..n.max(2))
        .map(|at| Account::new(&mut entropy, &format!("member{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let mut accounts: Vec<&Account> = vec![&owner];
    accounts.extend(others.iter());
    let mut held = KeyringsHeld::default();
    for (at, each) in accounts.iter().enumerate() {
        each.held(&mut entropy, at == 0, &mut held).map_err(fail)?;
    }
    let members: Vec<&Account> = others.iter().collect();
    let (log, key) =
        audience(&mut entropy, "collided", &owner, &members, &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let [first, second, ..] = others.as_slice() else {
        return Err("an audience of fewer than two members".to_owned());
    };
    let mut author = writer(
        &mut entropy,
        (first, "member0"),
        &owner,
        &accounts,
        &held,
        (root, &key),
    )?;
    let mut other = writer(
        &mut entropy,
        (second, "member1"),
        &owner,
        &accounts,
        &held,
        (root, &key),
    )?;
    let plain = Value::Null.encode();
    let envelope = author.seal((TABLE, "collided"), FIELD, &plain)?;
    other.seal((TABLE, "collided"), FIELD, &plain)?;
    let record = records(&mut author);
    let handle = record
        .first()
        .map(sender_id)
        .and_then(|id| id.get(..2 * seal::HANDLE))
        .ok_or("no writer's record")?;
    let theirs = records(&mut other);
    let bytes = theirs
        .first()
        .and_then(|row| row.get("bytes"))
        .ok_or("no other member's record")?;
    let (below, above) = (collider(handle, bytes, "0"), collider(handle, bytes, "f"));
    let (mut forged, mut opened) = (0, 0);
    for order in 0..2 {
        let mut reader = Sealing::load(&owner.seed, "owner", copied(&held))?;
        let met = reader.open_online((TABLE, "collided"), FIELD, &envelope);
        let read = reader
            .reads()
            .into_keys()
            .find(|key| key.starts_with("senders:"))
            .ok_or_else(|| format!("no sender read after {met:?}"))?;
        let refused = |reader: &mut Sealing| {
            u64::from(
                reader
                    .open_online((TABLE, "collided"), FIELD, &envelope)
                    .is_err_and(|error| error == "forged"),
            )
        };
        if order == 0 {
            senders(&mut reader, &below);
            forged += refused(&mut reader);
            senders(&mut reader, &below);
            forged += refused(&mut reader);
            reader.answer(vec![answered(read, Value::Array(record.clone()))]);
        } else {
            reader.answer(vec![answered(read, Value::Array(above.clone()))]);
            forged += refused(&mut reader);
            let mut both = above.clone();
            both.extend(record.iter().cloned());
            senders(&mut reader, &both);
        }
        opened += u64::from(
            met.is_err_and(|error| error == "loading")
                && reader
                    .open_online((TABLE, "collided"), FIELD, &envelope)
                    .is_ok_and(|opened| opened == plain),
        );
    }
    Ok((forged, opened))
}

/// What a reader did with a value written by a device its member's account added after the
/// reader last held that account's log, in an audience of `n` members, in every order of the
/// value met, its sender record answered and the account's log landing: the reads refused forged
/// along the way, the orders in which the value opened at the end, and the reads that loaded
/// while the record was held and the log not yet (docs/spec/sync/keys.yaml, Sender;
/// `lean/Embedded/Sender.lean`, `orders`).
#[expect(
    clippy::too_many_lines,
    reason = "one audience, a device its member's account added after the reader's copy, and six orders"
)]
fn covered(seed: Digest, n: usize) -> Result<(u64, u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let others: Vec<Account> = (0..n.max(1))
        .map(|at| Account::new(&mut entropy, &format!("member{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let mut accounts: Vec<&Account> = vec![&owner];
    accounts.extend(others.iter());
    let mut held = KeyringsHeld::default();
    for (at, each) in accounts.iter().enumerate() {
        each.held(&mut entropy, at == 0, &mut held).map_err(fail)?;
    }
    let members: Vec<&Account> = others.iter().collect();
    let (log, key) =
        audience(&mut entropy, "covered", &owner, &members, &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let first = others.first().ok_or("an audience of no member")?;
    let account = first.root().map_err(fail)?;
    let seed = entropy.draw();
    let added = Device::new(&seed).map_err(fail)?;
    let prev = first
        .log
        .last()
        .ok_or("an account with no root")?
        .digest()
        .map_err(fail)?;
    let add = Entry::signed(
        &first.device,
        prev,
        None,
        Op::Approved {
            member: added.key(),
            proof: seal::Request::new(&added, &account)
                .and_then(|request| request.proof(&account))
                .map_err(fail)?,
            public: added.holder().published().clone(),
        },
    )
    .map_err(fail)?;
    let mut extended = first.log.clone();
    extended.push(add.clone());

    let mut own = member(
        &mut entropy,
        first,
        Some(&owner),
        &accounts,
        &held,
        (root, &key),
    )?;
    let log_of = own
        .logs
        .iter_mut()
        .find(|(each, _)| *each == account)
        .ok_or("the writer's own account log")?;
    log_of.1.push(KeyringEntry {
        bytes: encoded(&add, Entry::encode),
        recipients: Vec::new(),
    });
    let public = *added.holder().public();
    let wrap = seal::wrap(
        &mut entropy,
        &account,
        added.holder().published(),
        &first.key,
    )
    .map_err(fail)?;
    own.wraps.push(KeyringWrap {
        root: account,
        key: *first.key.id(),
        member: added.key(),
        recipient: public,
        bytes: encoded(&wrap, Wrap::encode),
    });
    let mut author = Sealing::load(&seed, "member0", own)?;
    let plain = Value::Null.encode();
    let envelope = author.seal((TABLE, "covered"), FIELD, &plain)?;
    let record = records(&mut author);

    let mut probe = Sealing::load(&owner.seed, "owner", copied(&held))?;
    let met = probe.open_online((TABLE, "covered"), FIELD, &envelope);
    let read = probe
        .reads()
        .into_keys()
        .find(|key| key.starts_with("senders:"))
        .ok_or_else(|| format!("no sender read after {met:?}"))?;
    let entries = format!("entries:{}", Hex::encode(&account));
    let (mut forged, mut opened, mut loading) = (0, 0, 0);
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let mut reader = Sealing::load(&owner.seed, "owner", copied(&held))?;
        let (mut asked, mut recorded, mut landed) = (false, false, false);
        let mut last = Err(String::new());
        for event in order {
            match event {
                0 => asked = true,
                1 => {
                    reader.answer(vec![answered(read.clone(), Value::Array(record.clone()))]);
                    recorded = true;
                }
                _ => {
                    reader.answer(vec![answered(entries.clone(), log_answer(&extended))]);
                    landed = true;
                }
            }
            if asked {
                last = reader.open_online((TABLE, "covered"), FIELD, &envelope);
                forged += u64::from(last.as_ref().is_err_and(|error| error == "forged"));
                loading += u64::from(
                    recorded && !landed && last.as_ref().is_err_and(|error| error == "loading"),
                );
            }
        }
        opened += u64::from(last.is_ok_and(|value| value == plain));
    }
    Ok((forged, opened, loading))
}

/// The signer's log row's gate and counted lines, and whether it holds.
fn coverage(lines: &mut Vec<String>) -> Result<bool, String> {
    let (small, large) = (covered([18; 32], 10)?, covered([19; 32], 100)?);
    let held = small.0 == 0 && small.1 == 6 && large.0 == 0 && large.1 == 6;
    lines.push(super::gate(
        "sealer: a value whose sender record verifies only once its signer's log lands opens in every order",
        "opened",
        "orders",
        (10, 100),
        (small.1, large.1),
        "= 6, none refused forged on the way",
        held,
    ));
    lines.push(format!(
        "sealer: a value by a device its account added after the reader held that log: opened in {} of 6 orders of value, record and log at n, {} at 10n; refused forged on the way {} at n, {} at 10n; loading with its record held before the log {} at n, {} at 10n",
        small.1, large.1, small.0, large.0, small.2, large.2
    ));
    Ok(held)
}

/// The sender record arrival row's gate and counted lines, and whether it holds.
fn arrivals(lines: &mut Vec<String>) -> Result<bool, String> {
    let (small, large) = (arrived([16; 32], 10)?, arrived([17; 32], 100)?);
    let held = small == (0, 3) && large == (0, 3);
    lines.push(super::gate(
        "sealer: a value met before its sender record opens whichever way the record arrives",
        "opened",
        "values",
        (10, 100),
        (small.1, large.1),
        "= 3, none refused forged on the way",
        held,
    ));
    lines.push(format!(
        "sealer: a value met before its sender record: opened once it arrived {} of 3 orders at n, {} at 10n (the deployment's read ended without it, then a link; then the deployment; a link first); refused forged while it was to come {} at n, {} at 10n",
        small.1, large.1, small.0, large.0
    ));
    Ok(held)
}

/// A record of `bytes` filed under the id `handle` begins, the rest of it `fill`.
fn collider(handle: &str, bytes: &Value, fill: &str) -> Vec<Value> {
    let mut row = value::Object::with_capacity(2);
    let rest = fill.repeat(2 * (seal::KEY_ID - seal::HANDLE));
    row.insert("sender", Value::String(format!("{handle}{rest}")));
    row.insert("bytes", bytes.clone());
    vec![Value::Object(row)]
}

/// `count` records of `bytes` filed under ids `handle` begins, the rest counting up from zero.
fn flood(handle: &str, bytes: &Value, count: usize) -> Vec<Value> {
    (0..count)
        .map(|at| {
            let mut row = value::Object::with_capacity(2);
            row.insert("sender", Value::String(format!("{handle}{at:016x}")));
            row.insert("bytes", bytes.clone());
            Value::Object(row)
        })
        .collect()
}

/// What a reader did with a writer's value it met beside `30 n` records of another member filed
/// under its handle, in an audience of `n` members, the writer's record filed above them all
/// after the reader had read them to their end: the reads the deployment answered before the
/// value waited Pending, and whether it opened once the record was filed
/// (docs/spec/sync/keys.yaml, Sender).
fn flooded(seed: Digest, n: usize) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let others: Vec<Account> = (0..n.max(2))
        .map(|at| Account::new(&mut entropy, &format!("member{at}")))
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let mut accounts: Vec<&Account> = vec![&owner];
    accounts.extend(others.iter());
    let mut held = KeyringsHeld::default();
    for (at, each) in accounts.iter().enumerate() {
        each.held(&mut entropy, at == 0, &mut held).map_err(fail)?;
    }
    let members: Vec<&Account> = others.iter().collect();
    let (log, key) =
        audience(&mut entropy, "flooded", &owner, &members, &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let [first, second, ..] = others.as_slice() else {
        return Err("an audience of fewer than two members".to_owned());
    };
    let mut author = writer(
        &mut entropy,
        (first, "member0"),
        &owner,
        &accounts,
        &held,
        (root, &key),
    )?;
    let mut other = writer(
        &mut entropy,
        (second, "member1"),
        &owner,
        &accounts,
        &held,
        (root, &key),
    )?;
    let plain = Value::Null.encode();
    let envelope = author.seal((TABLE, "flooded"), FIELD, &plain)?;
    other.seal((TABLE, "flooded"), FIELD, &plain)?;
    let record = records(&mut author);
    let handle = record
        .first()
        .map(sender_id)
        .and_then(|id| id.get(..2 * seal::HANDLE))
        .ok_or("no writer's record")?;
    let theirs = records(&mut other);
    let bytes = theirs
        .first()
        .and_then(|row| row.get("bytes"))
        .ok_or("no other member's record")?;
    let mut filed = flood(handle, bytes, 30 * n);
    let mut reader = Sealing::load(&owner.seed, "owner", held)?;
    let met = reader.open_online((TABLE, "flooded"), FIELD, &envelope);
    let mut rounds = 0u64;
    while reader.reads().keys().any(|key| key.starts_with("senders:"))
        && reader
            .open_online((TABLE, "flooded"), FIELD, &envelope)
            .is_err_and(|error| error == "loading")
    {
        senders(&mut reader, &filed);
        rounds += 1;
        if rounds > 60 * n as u64 {
            return Err("a sender read that never ends".to_owned());
        }
    }
    filed.extend(record);
    senders(&mut reader, &filed);
    let opened = u64::from(
        met.is_err_and(|error| error == "loading")
            && reader
                .open_online((TABLE, "flooded"), FIELD, &envelope)
                .is_ok_and(|opened| opened == plain),
    );
    Ok((opened, rounds))
}

/// The flooded handle row's gate and counted lines, and whether it holds.
fn floods(lines: &mut Vec<String>) -> Result<bool, String> {
    let (small, large) = (flooded([22; 32], 10)?, flooded([23; 32], 100)?);
    // docs/spec/sync/keys.yaml, Sender: a page short of 256 ends the read, which stays held at its
    // cursor, so no read of the last page again follows it.
    let pages = |n: usize| (30 * n).div_ceil(256) as u64;
    let held = small == (1, pages(10)) && large == (1, pages(100));
    lines.push(super::gate(
        "sealer: a value beside 30 n records of another member under its handle opens once its writer's, filed above them, arrives",
        "opened",
        "values",
        (10, 100),
        (small.0, large.0),
        "= 1",
        held,
    ));
    lines.push(format!(
        "sealer: a value beside a flood of another member's records under its handle: the reads to the flood's end {} at n (300 records), {} at 10n (3000), a page of 256 each, the last one short, expected {} and {}; opened once its writer's record was filed above it {} at n, {} at 10n",
        small.1,
        large.1,
        pages(10),
        pages(100),
        small.0,
        large.0
    ));
    Ok(held)
}

/// The colliding sender record row's gate and counted lines, and whether it holds.
fn collisions(lines: &mut Vec<String>) -> Result<bool, String> {
    let (small, large) = (collided([20; 32], 10)?, collided([21; 32], 100)?);
    let held = small == (0, 2) && large == (0, 2);
    lines.push(super::gate(
        "sealer: a value beside another member's record under its handle opens once its writer's arrives",
        "opened",
        "values",
        (10, 100),
        (small.1, large.1),
        "= 2, none refused forged on the way",
        held,
    ));
    lines.push(format!(
        "sealer: a value beside another member's record under its writer's handle: opened once the writer's arrived {} of 2 orders at n, {} at 10n (that record alone at the deployment below the writer's id, then a link; by a link above it, then the deployment); refused forged while the writer's was to come {} at n, {} at 10n",
        small.1, large.1, small.0, large.0
    ));
    Ok(held)
}

/// The crashed removal row's gate and counted lines, and whether it holds.
/// A creator's own new audience whose first root its deployment refused, or whose session ended
/// before its append was answered (docs/spec/sync/keys.yaml, Ordered).
fn unordered_roots(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let rerooted = rerooted([16; 32], &dir)?;
    let reroots = !rerooted.held && !rerooted.read && rerooted.roots == 1 && rerooted.sealed == 1;
    lines.push(super::gate(
        "sealer: a creator's refused root of its own new audience after a restart",
        "held",
        "roots",
        (1, 1),
        (
            u64::from(rerooted.held || rerooted.read),
            u64::from(rerooted.held || rerooted.read),
        ),
        "= 0, then rooted again and sealed",
        reroots,
    ));
    lines.push(format!(
        "sealer: a creator's root its deployment refused, restarted from its store: held {}; read {}; roots filed once appends are answered {}; sealed {}",
        rerooted.held, rerooted.read, rerooted.roots, rerooted.sealed
    ));
    let lost = ended_root([17; 32], &dir, false)?;
    let landed = ended_root([17; 32], &dir, true)?;
    let lapsed = [&lost, &landed]
        .iter()
        .all(|each| each.roots == 1 && each.refused == 0 && each.opened && each.sealed);
    lines.push(super::gate(
        "sealer: a creator's root whose session ended before its append was answered",
        "refused",
        "appends",
        (0, 1),
        (lost.refused, landed.refused),
        "= 0, one root filed, the value sealed before it opened",
        lapsed,
    ));
    lines.push(format!(
        "sealer: a creator's root its session ended on, unfiled then filed: roots filed {} and {}; appends refused after {} and {}; the value sealed before opened {} and {}; sealed again {} and {}",
        lost.roots, landed.roots, lost.refused, landed.refused, lost.opened, landed.opened, lost.sealed, landed.sealed
    ));
    let unwaited = unwaited([18; 32], &dir)?;
    let waits = unwaited.named == 1 && unwaited.senders == 1 && unwaited.withheld.is_none();
    lines.push(super::gate(
        "sealer: appends other than a root whose session ended before they were answered",
        "filed",
        "appends",
        (1, 1),
        (unwaited.named, unwaited.senders),
        "= 1 each, and no push withheld",
        waits,
    ));
    lines.push(format!(
        "sealer: a Named entry and a sender record a session ended on: Named entries filed {}; sender records filed {}; push withheld {:?}",
        unwaited.named, unwaited.senders, unwaited.withheld
    ));
    let lost = restarted_root([19; 32], &dir, false)?;
    let landed = restarted_root([19; 32], &dir, true)?;
    let kept = [&lost, &landed]
        .iter()
        .all(|each| each.roots == 1 && each.refused == 0 && each.opened && each.sealed);
    lines.push(super::gate(
        "sealer: a creator's root in flight across a restart",
        "refused",
        "appends",
        (0, 1),
        (lost.refused, landed.refused),
        "= 0, one root filed, the value sealed before the restart opened",
        kept,
    ));
    lines.push(format!(
        "sealer: a creator's root in flight across a restart, unfiled then filed: roots filed {} and {}; appends refused after {} and {}; the value sealed before opened {} and {}; sealed again {} and {}",
        lost.roots, landed.roots, lost.refused, landed.refused, lost.opened, landed.opened, lost.sealed, landed.sealed
    ));
    let visits = (
        rooting_visits([20; 32], 10)?,
        rooting_visits([20; 32], 100)?,
    );
    let flat = visits.0 > 0 && visits.1 <= 2 * 10 * visits.0;
    lines.push(super::gate(
        "sealer: checks whether a row is rooting, n rows rooted in one turn",
        "visited",
        "roots",
        (10, 100),
        visits,
        "at most 2x a root at 10n",
        flat,
    ));
    lines.push(format!(
        "sealer: in-flight roots visited checking whether a row is rooting: {} rooting 10 rows, {} rooting 100",
        visits.0, visits.1
    ));
    Ok(reroots && lapsed && waits && kept && flat)
}

fn paged_roots(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let (rejected, kept, sealed) = paged_root([23; 32], &dir, 1025, false)?;
    let twice = paged_root([23; 32], &dir, 1025, true)?;
    let paged = rejected == 0 && kept == 1 && sealed && twice == (0, 1, true);
    lines.push(super::gate(
        "sealer: a paged root's part-filed read answered again once the rest was sent",
        "kept",
        "logs",
        (1, 1),
        (twice.1, twice.1),
        "= 1, the second answer left with the root",
        twice == (0, 1, true),
    ));
    lines.push(format!(
        "sealer: a paged root's part-filed read answered twice: appends refused {}; logs kept under its root {}; an online seal then sealed {}",
        twice.0, twice.1, twice.2
    ));
    lines.push(super::gate(
        "sealer: a paged root of a delivered vault its session ended on part filed",
        "kept",
        "logs",
        (1, 1),
        (kept, kept),
        "= 1, the rest sent and the vault sealed",
        paged,
    ));
    lines.push(format!(
        "sealer: a paged root of a delivered vault, its first append filed and the rest unanswered: appends refused {rejected}; logs kept under its root {kept}; an online seal then sealed {sealed}"
    ));
    Ok(paged)
}

fn refused_roots(lines: &mut Vec<String>) -> Result<bool, String> {
    let paged = paged_roots(lines)?;
    let dir = std::env::temp_dir().join("device-harness");
    let again = restarted_refusal([25; 32], &dir)?;
    lines.push(super::gate(
        "sealer: a delivered vault's first root in flight across a restart, then refused",
        "roots",
        "appends",
        (1, 1),
        (again, again),
        "= 1 after the restart, the one it held sent again",
        again == 1,
    ));
    lines.push(format!(
        "sealer: a delivered vault's first root restarted in flight then refused: roots appended after the restart {again}"
    ));
    let alone = signed_alone([24; 32], &dir)?;
    lines.push(super::gate(
        "sealer: a turn that signs a root and keeps nothing else, restarted",
        "lost",
        "roots",
        (1, 1),
        (u64::from(!alone), u64::from(!alone)),
        "= 0, the reopened device reads the root in flight",
        alone,
    ));
    lines.push(format!(
        "sealer: a root signed alone in its turn, restarted before its answer: the reopened device holds it in flight {alone}"
    ));
    let withheld = refused_record([20; 32], &dir, (false, false))?;
    let settled = (
        refused_record([20; 32], &dir, (true, false))?,
        refused_record([20; 32], &dir, (true, true))?,
    );
    lines.push(super::gate(
        "sealer: a refused root's sender record refused with no other answer after it",
        "withheld",
        "pushes",
        (1, 1),
        (
            u64::from(settled.0.is_some()),
            u64::from(settled.1.is_some()),
        ),
        "= 0, refused after the root and before it",
        settled == (None, None),
    ));
    lines.push(format!(
        "sealer: a refused root's sender record refused, reads settled, after then before the root's refusal: push withheld at the end {:?} and {:?}",
        settled.0, settled.1
    ));
    lines.push(super::gate(
        "sealer: a sender record of a creator's refused root",
        "withheld",
        "pushes",
        (1, 1),
        (u64::from(withheld.is_some()), u64::from(withheld.is_some())),
        "= 0 once the record is dropped with its root",
        withheld.is_none(),
    ));
    lines.push(format!(
        "sealer: a value sealed under a creator's root the deployment then refused, its sender record refused with it: push withheld at the end {withheld:?}"
    ));
    let minted = refused_first([21; 32], &dir, true)?;
    let hosted = refused_first([21; 32], &dir, false)?;
    let refuses = [&minted, &hosted]
        .iter()
        .all(|(roots, unsealed)| *roots == 1 && unsealed == "verified keyring");
    lines.push(super::gate(
        "sealer: a first root the deployment refused, its find answered unrooted",
        "roots",
        "appends",
        (1, 1),
        (minted.0, hosted.0),
        "= 1, then an online seal refused unheld",
        refuses,
    ));
    lines.push(format!(
        "sealer: a first root refused, minted then hosted: roots appended {} and {}; an online seal then answered {:?} and {:?}",
        minted.0, hosted.0, minted.1, hosted.1
    ));
    Ok(paged && again == 1 && alone && withheld.is_none() && settled == (None, None) && refuses)
}

fn restarts(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let crashed = crashed([12; 32], &dir)?;
    let (roots, sealed) = created([13; 32], &dir, 0)?;
    let (_, sealed_late) = created([13; 32], &dir, 1)?;
    let (_, sealed_later) = created([13; 32], &dir, 2)?;
    let read = (handles([14; 32], 10)?, handles([15; 32], 100)?);
    let reread = read.0 == (2, 1) && read.1 == (2, 1);
    lines.push(super::gate(
        "sealer: new writers' values after a generation's records were read to their end",
        "opened",
        "values",
        (10, 100),
        (read.0.0, read.1.0),
        "= 2, and the unrecorded value still pending",
        reread,
    ));
    lines.push(format!(
        "sealer: new senders after a read to the end, the last filed under a lower id than one held: opened once a later read carried its record {} of 2 at n, {} of 2 at 10n; a value no read carried a record of still pending {} at n, {} at 10n",
        read.0.0, read.1.0, read.0.1, read.1.1
    ));
    lines.push(super::gate(
        "sealer: a creator's first membership of its own new audience",
        "rooted",
        "entries",
        (1, 1),
        (roots, roots),
        "= 1",
        roots == 1,
    ));
    lines.push(format!(
        "sealer: a creator's new audience: Root entries its device appended once its push settled, no page holding its rows, and find answered it unrooted {roots}"
    ));
    lines.push(super::gate(
        "sealer: a creator seals to its own new audience once its root's append is answered",
        "sealed",
        "values",
        (0, 1),
        (sealed, sealed_late),
        "= 1, the append answered in its round and a round late",
        sealed == 1 && sealed_late == 1,
    ));
    lines.push(super::gate(
        "sealer: a creator seals to its own new audience once its log is read before its root's append is answered",
        "sealed",
        "values",
        (2, 2),
        (sealed_later, sealed_later),
        "= 1, the append answered two rounds late",
        sealed_later == 1,
    ));
    lines.push(format!(
        "sealer: a creator's online seal to its own new audience, its account rooted in the same session: sealed {sealed} with the append answered in its round, {sealed_late} a round late, {sealed_later} two rounds late, after its log was read"
    ));
    let held = roots == 1
        && sealed == 1
        && sealed_late == 1
        && sealed_later == 1
        && reread
        && crashed.owed == 1
        && crashed.removes == 1
        && crashed.keys == 1
        && crashed.again == 0;
    lines.push(super::gate(
        "sealer: a removal across a crash before its keys kept it",
        "re-keyed",
        "entries",
        (1, 1),
        (crashed.removes + crashed.keys, crashed.again),
        "= 2, then 0",
        held,
    ));
    lines.push(format!(
        "sealer: a removal across a crash: owed at open {}; Remove entries {}; Key entries {}; entries appended by a second open {}",
        crashed.owed, crashed.removes, crashed.keys, crashed.again
    ));
    Ok(held)
}

fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let bytes = text.as_bytes();
    if bytes.len() != 2 * N {
        return None;
    }
    let mut out = [0; N];
    for (at, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
        let pair = std::str::from_utf8(pair).ok()?;
        *out.get_mut(at)? = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(out)
}

/// What removing a device of an account that reads `k` audiences cost and left
/// (docs/spec/sync/keys.yaml, Generation): the appends, entries and wraps the account's own
/// rotation and each audience's fresh generation carried, and how many of one value sealed to each
/// audience after the removal the account's remaining device, another member's device and the
/// removed device, holding its key of the account's older generation, opened.
#[derive(Clone, Copy, Default)]
struct Rotation {
    appends: u64,
    entries: u64,
    wraps: u64,
    remaining: u64,
    member: u64,
    removed: u64,
}

/// What a fake deployment holds of a rotation: each log ordered, and every wrap and sender
/// record an append carried.
struct Rotated {
    logs: BTreeMap<Digest, Deployment>,
    wraps: Vec<KeyringWrap>,
    senders: Vec<KeyringSender>,
}

impl Rotated {
    /// Each append `keys` signed, ordered against the log it extends, what it carried counted
    /// into `rotation` when one is given.
    fn ordered(
        &mut self,
        keys: &mut Sealing,
        mut rotation: Option<&mut Rotation>,
    ) -> Result<(), String> {
        let appends = keys.appends();
        let mut answers = Vec::with_capacity(appends.len());
        for append in appends {
            let root = match append.args.get("root") {
                Some(Value::String(root)) => unhex::<32>(root).ok_or("an append's root")?,
                _ => return Err("an append naming no root".to_owned()),
            };
            let entries = match append.args.get("entries") {
                Some(Value::Array(entries)) => entries.len(),
                _ => 0,
            };
            for wrap in match append.args.get("wraps") {
                Some(Value::Array(wraps)) => wraps.as_slice(),
                _ => &[],
            } {
                let text = |field: &str| wrap.get(field).and_then(Value::as_str);
                let bytes = |field: &str| match wrap.get(field) {
                    Some(Value::Bytes(bytes)) => Some(bytes.clone()),
                    _ => None,
                };
                self.wraps.push(KeyringWrap {
                    root,
                    key: text("key").and_then(unhex).ok_or("a wrap's key")?,
                    member: text("member").and_then(unhex).ok_or("a wrap's member")?,
                    recipient: bytes("recipient")
                        .and_then(|bytes| bytes.try_into().ok())
                        .ok_or("a wrap's recipient")?,
                    bytes: bytes("bytes").ok_or("a wrap's bytes")?,
                });
                if let Some(rotation) = rotation.as_deref_mut() {
                    rotation.wraps += 1;
                }
            }
            for sender in match append.args.get("senders") {
                Some(Value::Array(senders)) => senders.as_slice(),
                _ => &[],
            } {
                let text = |field: &str| sender.get(field).and_then(Value::as_str);
                self.senders.push(KeyringSender {
                    root,
                    key: text("key").and_then(unhex).ok_or("a sender record's key")?,
                    sender: text("sender").ok_or("a sender record's id")?.to_owned(),
                    bytes: match sender.get("bytes") {
                        Some(Value::Bytes(bytes)) => bytes.clone(),
                        _ => return Err("a sender record's bytes".to_owned()),
                    },
                });
            }
            if let Some(rotation) = rotation.as_deref_mut()
                && entries > 0
            {
                rotation.appends += 1;
                rotation.entries += u64::try_from(entries).unwrap_or(u64::MAX);
            }
            let log = self.logs.get_mut(&root).ok_or("an append to no held log")?;
            answers.push(remote::KeyringAnswer::Appended {
                id: append.id,
                result: log
                    .append(&append.args)
                    .map_err(remote::KeyringRefusal::plain),
            });
        }
        keys.answer(answers);
        Ok(())
    }
}

/// `held`'s logs extended by what `kept` verified past them, and its wraps and sender records
/// with `wraps` and `senders` of the members `members`.
fn reopened(
    held: &KeyringsHeld,
    kept: &KeyringsHeld,
    rotated: &Rotated,
    members: &[Digest],
) -> KeyringsHeld {
    let mut logs: BTreeMap<Digest, Vec<KeyringEntry>> = held.logs.iter().cloned().collect();
    for (root, entries) in &kept.logs {
        logs.entry(*root)
            .or_default()
            .extend(entries.iter().cloned());
    }
    KeyringsHeld {
        logs: logs.into_iter().collect(),
        wraps: held
            .wraps
            .iter()
            .chain(&rotated.wraps)
            .filter(|wrap| members.contains(&wrap.member))
            .cloned()
            .collect(),
        senders: held
            .senders
            .iter()
            .chain(&rotated.senders)
            .cloned()
            .collect(),
        ..KeyringsHeld::default()
    }
}

fn opened(device: &mut Sealing, sealed: &[(String, Vec<u8>)]) -> u64 {
    let opened = sealed
        .iter()
        .filter(|(row, envelope)| {
            device
                .open((TABLE, row), FIELD, envelope)
                .is_ok_and(|plaintext| plaintext == b"after")
        })
        .count();
    u64::try_from(opened).unwrap_or(u64::MAX)
}

/// docs/spec/sync/keys.yaml, Generation: device A of an account of three devices removes device D
/// while the account reads `k` audiences, each shared with one other member's account; then A
/// seals one value to each, and B, the other member's device and D try to open them.
fn rotation(seed: Digest, k: usize) -> Result<Rotation, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::with(&mut entropy, "owner", 2).map_err(fail)?;
    let member = Account::new(&mut entropy, "member0").map_err(fail)?;
    let [(b_seed, b), (d_seed, d)] = owner.others.as_slice() else {
        return Err("an account of three devices".to_owned());
    };
    let own = owner.root().map_err(fail)?;
    let other = member.root().map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    member.held(&mut entropy, false, &mut held).map_err(fail)?;
    for at in 0..k {
        audience(&mut entropy, &row(at), &owner, &[&member], &mut held).map_err(fail)?;
    }
    let mut rotated = Rotated {
        logs: held
            .logs
            .iter()
            .map(|(root, entries)| (*root, Deployment::new(*root, entries.clone())))
            .collect(),
        wraps: Vec::new(),
        senders: Vec::new(),
    };
    let wrapped = |entropy: &mut Entropy, device: &Device| -> Result<KeyringWrap, SealError> {
        let recipient = *device.holder().public();
        let wrap = seal::wrap(entropy, &own, device.holder().published(), &owner.key)?;
        Ok(KeyringWrap {
            root: own,
            key: *owner.key.id(),
            member: device.key(),
            recipient,
            bytes: encoded(&wrap, Wrap::encode),
        })
    };
    let old_d = wrapped(&mut entropy, d).map_err(fail)?;

    let mut a = Sealing::load(&owner.seed, "owner", copied(&held))?;
    let mut counted = Rotation::default();
    a.revoke(&d.key())?;
    rotated.ordered(&mut a, Some(&mut counted))?;
    a.rotate()?;
    rotated.ordered(&mut a, Some(&mut counted))?;
    let mut sealed = Vec::with_capacity(k);
    for at in 0..k {
        let row = row(at);
        let envelope = a.seal((TABLE, &row), FIELD, b"after")?;
        sealed.push((row, envelope));
    }
    rotated.ordered(&mut a, None)?;
    let kept = a.kept();

    let mut b_held = reopened(&held, &kept, &rotated, &[own, b.key()]);
    b_held
        .wraps
        .retain(|wrap| wrap.root != own || wrap.member == b.key());
    let mut device_b = Sealing::load(b_seed, "owner", b_held)?;
    counted.remaining = opened(&mut device_b, &sealed);

    let mut m_held = reopened(&held, &kept, &rotated, &[other]);
    let mut own_member = KeyringsHeld::default();
    member
        .held(&mut entropy, true, &mut own_member)
        .map_err(fail)?;
    m_held.wraps.extend(own_member.wraps);
    let mut device_m = Sealing::load(&member.seed, "member0", m_held)?;
    counted.member = opened(&mut device_m, &sealed);

    let mut d_held = reopened(&held, &kept, &rotated, &[own]);
    d_held.wraps.retain(|wrap| wrap.root != own);
    d_held.wraps.push(old_d);
    if let Some((_, entries)) = d_held.logs.iter_mut().find(|(root, _)| *root == own)
        && let Some((_, before)) = held.logs.iter().find(|(root, _)| *root == own)
    {
        entries.clone_from(before);
    }
    let mut device_d = Sealing::load(d_seed, "owner", d_held)?;
    counted.removed = opened(&mut device_d, &sealed);
    Ok(counted)
}

/// The device removal row's gate and counted lines, and whether it holds.
/// A device that revoked another device of its account, the session carrying that append ended
/// before the deployment answered it, then run against a deployment whose log the append never
/// reached (docs/spec/sync/keys.yaml, Ordered, Succeeded): the distinct runs of entries it signed
/// on the log's tip, and whether the log ends holding the first.
fn lapsed_proposal(seed: Digest) -> Result<(u64, bool), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::with(&mut entropy, "owner", 2).map_err(fail)?;
    let [_, (_, d)] = owner.others.as_slice() else {
        return Err("an account of three devices".to_owned());
    };
    let own = owner.root().map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let entries = held
        .logs
        .iter()
        .find(|(root, _)| *root == own)
        .map(|(_, entries)| entries.clone())
        .ok_or("the account's log")?;
    let tip = decoded(&entries.last().ok_or("an empty account log")?.bytes)?
        .digest()
        .map_err(fail)?;
    let mut log = Deployment::new(own, entries);
    let mut a = Sealing::load(&owner.seed, "owner", copied(&held))?;
    a.revoke(&d.key())?;
    let mut signed: Vec<Vec<Value>> = Vec::new();
    let mut first = None;
    for round in 0..8 {
        let mut answers = Vec::new();
        for append in a.appends() {
            if let Some(Value::Array(run)) = append.args.get("entries")
                && let Some(Value::Bytes(bytes)) = run.first()
                && decoded(bytes)?.body.prev == tip
            {
                if !signed.contains(run) {
                    signed.push(run.clone());
                }
                first.get_or_insert_with(|| run.clone());
            }
            answers.push(if round == 0 {
                remote::KeyringAnswer::Unanswered { id: append.id }
            } else {
                remote::KeyringAnswer::Appended {
                    id: append.id,
                    result: log
                        .append(&append.args)
                        .map_err(remote::KeyringRefusal::plain),
                }
            });
        }
        for (key, _) in a.reads() {
            if key == format!("entries:{}", Hex::encode(&own)) {
                let mut answer = value::Object::with_capacity(2);
                answer.insert("length", number(log.entries.len()));
                answer.insert(
                    "entries",
                    Value::Array(
                        log.entries
                            .iter()
                            .enumerate()
                            .map(|(at, held)| entry_answer(at, held))
                            .collect(),
                    ),
                );
                answers.push(answered(key, Value::Object(answer)));
            }
        }
        a.answer(answers);
    }
    let first = first.ok_or("a revocation that appended nothing on the log's tip")?;
    let landed = first
        .iter()
        .all(|bytes| matches!(bytes, Value::Bytes(bytes) if log.entries.iter().any(|held| held.bytes == *bytes)));
    Ok((u64::try_from(signed.len()).unwrap_or(u64::MAX), landed))
}

/// A device adding `member0` to a vault it holds the audience of, the session carrying the `Add`
/// ending before the deployment answered it, then a read of the vault's log answering another
/// entry in its kept tip's place, splitting it (docs/spec/sync/keys.yaml, Ordered, Split): the
/// memberships the device owes at the end, and the appends it sent onto the split log.
fn lapsed_split(seed: Digest, dir: &Path) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let joining = Account::new(&mut entropy, "member0").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    joining.held(&mut entropy, false, &mut held).map_err(fail)?;
    let vault = super::store::numbered_id(200, 5);
    let rows = (
        super::store::numbered_id(201, 5),
        super::store::numbered_id(201, 6),
    );
    audience(&mut entropy, "vouched", &owner, &[&joining], &mut held).map_err(fail)?;
    let (log, _) = audience(&mut entropy, &vault, &owner, &[], &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;
    let store = members_store(dir, &vault, &[(&rows.0, "owner"), (&rows.1, "member0")])
        .map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", copied(&held))?;
    device.directory("member0", &[joining.root().map_err(fail)?]);
    device.owe((TABLE, &vault), "member0", (MEMBERS, &rows.1), false);
    device.turn(&store)?;
    let sent = device.appends();
    if sent.is_empty() {
        return Err("a device that appended no Add".to_owned());
    }
    let mut answers: Vec<remote::KeyringAnswer> = sent
        .iter()
        .map(|append| remote::KeyringAnswer::Unanswered { id: append.id })
        .collect();
    let tip = log.len() - 1;
    let prev = log[tip - 1].digest().map_err(fail)?;
    let apart = Entry::signed(
        &owner.device,
        prev,
        Some(owner.anchor().map_err(fail)?),
        Op::Add {
            member: Member {
                kind: Kind::Account,
                key: [7; 32],
            },
            recipient: None,
            via: Vec::new(),
            public: None,
        },
    )
    .map_err(fail)?;
    let mut entries: Vec<Value> = log
        .iter()
        .take(tip)
        .enumerate()
        .map(|(at, entry)| {
            entry_answer(
                at,
                &KeyringEntry {
                    bytes: encoded(entry, Entry::encode),
                    recipients: Vec::new(),
                },
            )
        })
        .collect();
    entries.push(entry_answer(
        tip,
        &KeyringEntry {
            bytes: encoded(&apart, Entry::encode),
            recipients: Vec::new(),
        },
    ));
    let mut answer = value::Object::with_capacity(2);
    answer.insert("length", number(entries.len()));
    answer.insert("entries", Value::Array(entries));
    answers.push(answered(
        format!("entries:{}", Hex::encode(&root)),
        Value::Object(answer),
    ));
    device.answer(answers);
    Ok((
        u64::try_from(device.owed()).unwrap_or(u64::MAX),
        u64::try_from(device.appends().len()).unwrap_or(u64::MAX),
    ))
}

/// The appends a device's checks visited re-keying `n` audiences of its own in one turn, each log
/// holding an `Invite` whose escrow the new key carries, none answered (docs/spec/sync/keys.yaml,
/// Generation, Invited; principles.Cost).
fn rekey_visits(seed: Digest, n: usize) -> Result<u64, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let rows: Vec<String> = (0..n).map(row).collect();
    let mut tips = Vec::with_capacity(n);
    for each in &rows {
        let (log, _) = audience(&mut entropy, each, &owner, &[], &mut held).map_err(fail)?;
        tips.push(
            log.last()
                .ok_or("an audience with no entry")?
                .digest()
                .map_err(fail)?,
        );
    }
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    for (each, tip) in rows.iter().zip(tips) {
        let invitation = seal::Invitation::fresh(&mut entropy);
        let invite = Entry::signed(
            &owner.device,
            tip,
            Some(owner.anchor().map_err(fail)?),
            Op::Invite {
                key: invitation.key().map_err(fail)?,
                recipient: invitation.holder().map_err(fail)?.published().clone(),
            },
        )
        .map_err(fail)?;
        device.extend(
            (TABLE, each),
            vec![KeyringEntry {
                bytes: encoded(&invite, Entry::encode),
                recipients: Vec::new(),
            }],
        );
    }
    device.rekey_rows(TABLE, &rows)
}

fn rotations(lines: &mut Vec<String>) -> Result<bool, String> {
    let (n, m) = (3, 30);
    let small = rotation([14; 32], n)?;
    let large = rotation([14; 32], m)?;
    let expected = |k: usize| u64::try_from(k).unwrap_or(u64::MAX);
    let holds = |counted: &Rotation, k: usize| {
        counted.appends == 1 + expected(k)
            && counted.entries == 4 + expected(k)
            && counted.remaining == expected(k)
            && counted.member == expected(k)
            && counted.removed == 0
    };
    let held = holds(&small, n) && holds(&large, m);
    let (owes, onto) = lapsed_split([26; 32], &std::env::temp_dir().join("device-harness"))?;
    lines.push(super::gate(
        "sealer: an Add whose session ended, its log then split",
        "owed",
        "memberships",
        (1, 0),
        (owes, onto),
        "= 1 owed again, 0 appends onto the split log",
        owes == 1 && onto == 0,
    ));
    lines.push(format!(
        "sealer: an Add its session ended on, the log then split: memberships owed {owes}; appends onto the split log {onto}"
    ));
    let (runs, landed) = lapsed_proposal([22; 32])?;
    lines.push(super::gate(
        "sealer: a revocation whose session ended before its append was answered",
        "runs",
        "signed",
        (1, 1),
        (runs, runs),
        "= 1 on the log's tip, sent again as it was and filed",
        runs == 1 && landed,
    ));
    lines.push(format!(
        "sealer: a revocation its session ended on, the log unmoved: runs signed on the tip {runs}; the first filed {landed}"
    ));
    lines.push(super::gate(
        "sealer: a device removed from an account reading k audiences",
        "re-keyed",
        "appends",
        (expected(n), expected(m)),
        (small.appends, large.appends),
        "= 1 + audiences, the removed device opening none",
        held,
    ));
    for (k, counted) in [(n, small), (m, large)] {
        lines.push(format!(
            "sealer: a device removed, {k} audiences: appends {}; entries {}; wraps {}; values opened by the remaining device {}, the other member {}, the removed device {} (of {k})",
            counted.appends,
            counted.entries,
            counted.wraps,
            counted.remaining,
            counted.member,
            counted.removed
        ));
    }
    let rekeyed = (rekey_visits([27; 32], 10)?, rekey_visits([27; 32], 100)?);
    let even = rekeyed.0 > 0 && rekeyed.1 <= 2 * 10 * rekeyed.0;
    lines.push(super::gate(
        "sealer: appends visited holding n audiences re-keyed in one turn, each escrowing an invite",
        "visited",
        "appends",
        (10, 100),
        rekeyed,
        "at most 2x an audience at 10n",
        even,
    ));
    lines.push(format!(
        "sealer: appends visited re-keying audiences with an escrowed invite in one turn: {} re-keying 10, {} re-keying 100",
        rekeyed.0, rekeyed.1
    ));
    Ok(held && owes == 1 && onto == 0 && even)
}

/// docs/spec/sync/keys.yaml, Appended: a device reopened holding two verified account logs naming
/// one user pins the first its store holds, and adds that user only under it: the pins it took,
/// whether the pin is that first root, and whether the `Add` it signed names it.
#[derive(Clone, Copy, Default)]
struct Pinned {
    pins: u64,
    first: u64,
    added: u64,
}

fn pinned(seed: Digest) -> Result<Pinned, String> {
    let mut entropy = Entropy::new(seed);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let one = Account::new(&mut entropy, "member0").map_err(fail)?;
    let two = Account::new(&mut entropy, "member0").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    one.held(&mut entropy, false, &mut held).map_err(fail)?;
    two.held(&mut entropy, false, &mut held).map_err(fail)?;
    audience(&mut entropy, "pinned", &owner, &[], &mut held).map_err(fail)?;
    held.logs.sort_by_key(|(root, _)| *root);
    let first = one.root().map_err(fail)?.min(two.root().map_err(fail)?);
    let later = one.root().map_err(fail)?.max(two.root().map_err(fail)?);
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    let mut counted = Pinned::default();
    let pin = device.pinned("member0");
    counted.pins = u64::from(pin.is_some());
    counted.first = u64::from(pin == Some(first));
    device.add((TABLE, "pinned"), "member0", later, false)?;
    for append in device.appends() {
        let Some(Value::Array(entries)) = append.args.get("entries") else {
            continue;
        };
        for bytes in entries {
            let Value::Bytes(bytes) = bytes else {
                continue;
            };
            if let Op::Add { member, .. } = decoded(bytes)?.body.op {
                counted.added = u64::from(member.key == first);
            }
        }
    }
    Ok(counted)
}

/// The pinned row's gate and counted lines, and whether it holds.
fn pins(lines: &mut Vec<String>) -> Result<bool, String> {
    let pinned = pinned([13; 32])?;
    let held = pinned.pins == 1 && pinned.first == 1 && pinned.added == 1;
    lines.push(super::gate(
        "sealer: a reopen holding two verified roots naming one user",
        "pinned first",
        "roots",
        (1, 1),
        (pinned.first, pinned.added),
        "= 1, and its Add names it",
        held,
    ));
    lines.push(format!(
        "sealer: two roots naming one user: pins taken {}; pin is the first held {}; Add names it {}",
        pinned.pins, pinned.first, pinned.added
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
    let one = Account::new(&mut entropy, "member").map_err(fail)?;
    let two = Account::new(&mut entropy, "member").map_err(fail)?;
    // docs/spec/sync/keys.yaml, Appended: the open pins the first root its store holds naming the
    // user, so the member is that one and the swapped root the later.
    let (member, swapped) = if one.root().map_err(fail)? < two.root().map_err(fail)? {
        (one, two)
    } else {
        (two, one)
    };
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
    let public = fresh.holder().map_err(fail)?.published().clone();
    let named = seal::named(&public);
    let link = seal::link(&mut entropy, &root, &fresh, &member.key).map_err(fail)?;
    let tip = member
        .log
        .last()
        .ok_or("an account with no entries")?
        .digest()
        .map_err(fail)?;
    let linked = member.link().ok_or("an account with no link")?;
    // docs/spec/sync/keys.yaml, Linked: a rotation removes the link it held before its `Key`.
    let unlinked = Entry::signed(
        &member.device,
        tip,
        None,
        Op::Remove {
            member: Member {
                kind: Kind::Link,
                key: linked,
            },
        },
    )
    .map_err(fail)?;
    let rekey = Entry::signed(
        &member.device,
        unlinked.digest().map_err(fail)?,
        None,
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
    let mut removal = value::Object::with_capacity(2);
    removal.insert("at", number(member.log.len()));
    removal.insert("bytes", Value::Bytes(encoded(&unlinked, Entry::encode)));
    let mut entry = value::Object::with_capacity(3);
    entry.insert("at", number(member.log.len() + 1));
    entry.insert("bytes", Value::Bytes(encoded(&rekey, Entry::encode)));
    entry.insert("recipients", Value::Array(vec![Value::Object(recipient)]));
    let mut answer = value::Object::with_capacity(2);
    answer.insert("length", number(member.log.len() + 2));
    answer.insert(
        "entries",
        Value::Array(vec![Value::Object(removal), Value::Object(entry)]),
    );
    keys.answer(vec![remote::KeyringAnswer::Read {
        key: format!("entries:{account}"),
        result: Ok(Value::Object(answer)),
    }]);
    keys.add((TABLE, "second"), "member", root, false)?;
    let second = wrapped_to(&keys.appends());
    followed.stale = u64::from(!second.iter().any(|each| each.as_slice() == named));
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
/// (principles.Events; docs/spec/fields/sealed.yaml, Unkeyed, Delivered): a device whose account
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
        result: Err(remote::KeyringRefusal::plain("refused".to_owned())),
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
    let lost = lost([7; 32], &std::env::temp_dir().join("device-harness"))?;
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
    pass &= ends(&mut lines)? & collisions(&mut lines)? & floods(&mut lines)?;
    pass &= restarts(&mut lines)? & arrivals(&mut lines)? & coverage(&mut lines)?;
    pass &= pins(&mut lines)? & unordered_roots(&mut lines)? & refused_roots(&mut lines)?;
    pass &= rotations(&mut lines)?;
    pass &= attacks::run(&mut lines)?;
    pass &= succession::run(&mut lines)?;
    pass &= linked::run(&mut lines)? & delayed::run(&mut lines)?;
    pass &= moved::run(&mut lines)? & rotated::run(&mut lines)?;
    pass &= resent::run(&mut lines)? & walks::run(&mut lines)?;
    pass &= readded::run(&mut lines)? & unlocked::run(&mut lines)?;
    pass &= texts::run(&mut lines) & sealers::run(&mut lines)? & owed::run(&mut lines)?;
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
