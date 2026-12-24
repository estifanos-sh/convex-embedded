//! The `sealer` row: what a deployment's answers, or an account it colludes with, make the
//! device's own keys (`kernel::Sealing`, the core's path) seal, counted at `n` and `10n` members by
//! what the keys signed and sealed (`attacks.rs`), and the frozen layouts `layouts <path>` writes
//! again byte for byte (`layouts.rs`, `ops.rs`, `frozen.rs`; docs/spec/sync/keys.yaml, Trusted,
//! Added, Ordered; docs/spec/fields/sealed.yaml, Frozen).

use std::collections::BTreeMap;
use std::path::Path;

use kernel::Sealing;
use seal::layout::{Anchor, Entry, Kind, Member, Name, Op, Public, Sender, Wrap};
use seal::{Device, Entropy, Key, Recipient, SealError};
use storage::{
    AuthoritativeRow, EmbeddedStore, KeyringEntry, KeyringRecipient, KeyringSender, KeyringWrap,
    KeyringsHeld, Membership, RemotePageWrite, RunEffects, RunFinish, RunPush, RunRoom, RunStart,
    RunWrite, StorageError, StoreSchema, TableDef, TablePlacement,
};
use value::{Digest, Hex, Value, Writer};

use crate::scale::scratch;

mod attacks;
mod brought;
mod frozen;
pub(super) mod layouts;
mod met;
mod opened;
mod ops;
mod owing;
mod placed;
mod queued;
mod trusts;
mod unfiled;
mod withheld;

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
    added: Vec<(Digest, Device)>,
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
            added,
            log,
            key,
            public,
            published,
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
        name: Name::Row {
            table: TABLE.to_owned(),
            row: row.to_owned(),
            keyed: true,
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
        // docs/spec/sync/keys.yaml, Filed
        if entries.is_empty() && wraps.is_empty() && stage.is_none() {
            return Ok(filed());
        }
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
        let hex = Hex::encode(&self.root);
        let reads = keys.reads();
        let logged = format!("entries:{hex}");
        let Some((key, read)) = reads
            .get_key_value(&logged)
            .or_else(|| reads.iter().find(|(key, _)| key.starts_with("ring:")))
        else {
            return;
        };
        let Some(from) = read.args.get("from").and_then(|from| match from {
            Value::Float64(from) => Some(*from),
            _ => None,
        }) else {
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
        let mut answer = Value::Object(answer);
        // docs/spec/sync/sealer.yaml, Asked
        if *key != logged {
            let mut ring = value::Object::with_capacity(3);
            ring.insert("roots", Value::Array(vec![Value::String(hex)]));
            ring.insert("from", Value::Float64(from));
            ring.insert("entries", answer);
            answer = Value::Object(ring);
        }
        keys.answer(vec![remote::KeyringAnswer::Read {
            key: key.clone(),
            result: Ok(answer),
        }]);
    }
}

/// The answer of an append of sender records alone (docs/spec/sync/keys.yaml, Filed).
fn filed() -> Value {
    let mut answer = value::Object::with_capacity(1);
    answer.insert("filed", Value::Boolean(true));
    Value::Object(answer)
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

fn copied(held: &KeyringsHeld) -> KeyringsHeld {
    KeyringsHeld {
        logs: held.logs.clone(),
        wraps: held.wraps.clone(),
        senders: held.senders.clone(),
        ..KeyringsHeld::default()
    }
}

const MEMBERS: &str = "vaultMembers";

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
            vector_indexes: Vec::new(),
            staged_vectors: Vec::new(),
            scope: None,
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
        pairs: storage::Packed::default(),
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
    let store = members_store(dir, vault, &[(row, member)])?;
    queue(&store, "removed", (vault, row))?;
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

/// A push `mutation` of this device queued in `store` that deletes the membership row `row` of
/// the vault `vault`, which the deployment has not answered.
fn queue(
    store: &EmbeddedStore,
    mutation: &str,
    (_, row): (&str, &str),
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
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    member_write(store, row)?;
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

/// Stages the delete of the membership row `row` in the run under way.
fn member_write(store: &EmbeddedStore, row: &str) -> Result<(), StorageError> {
    let room = RunRoom {
        read: usize::MAX,
        written: usize::MAX,
        audience: None,
    };
    store.run().write(
        &RunWrite::Delete {
            table: MEMBERS.to_owned(),
            id: row.to_owned(),
            root: true,
        },
        room,
        &[],
    )?;
    Ok(())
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

/// The `sealer` row: what a deployment's answers make a device seal, counted at `n` and `10n`.
pub(crate) fn run() -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    let attacked = attacks::run(&mut lines)?;
    let opened = rotations(&mut lines)?;
    let read = kept(&mut lines)?;
    let shown = shown(&mut lines)?;
    let owed = queued::run(&mut lines)?;
    let floored = withheld::run(&mut lines)?;
    let turned = owing::run(&mut lines)?;
    let trusting = trusts::run(&mut lines)?;
    let placing = placed::run(&mut lines)?;
    let refiled = unfiled::run(&mut lines)?;
    let carried = brought::run(&mut lines)?;
    let named = opened::run(&mut lines)?;
    let met = met::run(&mut lines)?;
    let tips = tipped(&mut lines)?;
    let ranges = ranged(&mut lines)?;
    if tips
        && ranges
        && placing
        && refiled
        && carried
        && trusting
        && named
        && met
        && attacked
        && opened
        && read
        && shown
        && owed
        && floored
        && turned
    {
        Ok(lines)
    } else {
        for line in &lines {
            println!("{line}");
        }
        Err("sealer: a gate is not held".to_owned())
    }
}

/// docs/spec/sync/peers.yaml, Keyrings: a peer link's tips and its lacks against a peer one entry
/// behind on every one of n logs visit each log's own sender records and wraps, never every
/// log's for each (principles.Cost).
fn tipped(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = scratch(None, "scale-sealer-tips");
    let visited = |rings: u64| -> Result<u64, String> {
        let store = keyed(&dir, &format!("tips-{rings}"), &Sealing::tipping(rings)?)?;
        Ok(Sealing::tipped(&store)? / rings)
    };
    let (few, many) = (visited(100)?, visited(1000)?);
    let within = many <= 2 * few.max(1);
    lines.push(super::gate(
        "sealer: a peer link's keyring tips and lacks over n logs",
        "read",
        "sender records and wraps visited a log",
        (100, 1000),
        (few, many),
        "<= 2x",
        within,
    ));
    Ok(within)
}

/// docs/spec/sync/peers.yaml, Keyrings: a peer link's range answers against a peer holding none
/// of n logs' sender records, one a log as the link's range round asks them, visit each log's own
/// keyring entries, never every log's for each (principles.Cost).
fn ranged(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = scratch(None, "scale-sealer-ranges");
    let visited = |rings: u64| -> Result<u64, String> {
        let store = keyed(&dir, &format!("ranges-{rings}"), &Sealing::tipping(rings)?)?;
        Ok(Sealing::ranged(&store)? / rings)
    };
    let (few, many) = (visited(100)?, visited(1000)?);
    let within = many <= 2 * few.max(1);
    lines.push(super::gate(
        "sealer: a peer link's range answers over n logs",
        "read",
        "keyring entries the store visited a log",
        (100, 1000),
        (few, many),
        "<= 2x",
        within,
    ));
    Ok(within)
}

/// An account log of `n` generations past its first, a `Joined` sealed under each, as its
/// device's store holds it: the generations its load read to open them (docs/spec/sync/keys.yaml,
/// Trusted).
fn rotated(n: u32) -> Result<u64, String> {
    let mut entropy = Entropy::new([94; 32]);
    let mut alice = Account::new(&mut entropy, "alice").map_err(fail)?;
    // its `Linked`, whose member each later `Key` would wrap to as well
    alice.log.pop();
    let root = alice.root().map_err(fail)?;
    let members = seal::committed(&[Account::recipient(&alice.device)]).map_err(fail)?;
    for _ in 0..n {
        let key = Key::fresh(&mut entropy).map_err(fail)?;
        let published = key.holder().map_err(fail)?.published().clone();
        let link = seal::link(&mut entropy, &root, &key, &alice.key).map_err(fail)?;
        let rotation = Op::Key {
            id: *key.id(),
            recipient: published.clone(),
            members,
            prev: Some(link),
        };
        let tip = alice.anchor().map_err(fail)?.tip;
        let rotated = Entry::signed(&alice.device, tip, None, rotation).map_err(fail)?;
        alice.log.push(rotated);
        let pin = seal::Pin {
            room: entropy.draw(),
            invite: entropy.draw(),
            inviter: entropy.draw(),
        };
        let op =
            seal::joined(&mut entropy, &root, &key, &alice.device.key(), &pin).map_err(fail)?;
        let tip = alice.anchor().map_err(fail)?.tip;
        let joined = Entry::signed(&alice.device, tip, None, op).map_err(fail)?;
        alice.log.push(joined);
        alice.public = seal::named(&published);
        alice.published = published;
        alice.key = key;
    }
    let mut held = KeyringsHeld::default();
    alice.held(&mut entropy, true, &mut held).map_err(fail)?;
    let mut device = Sealing::load(&alice.seed, "alice", held)?;
    device.pay()?;
    Ok(device.scanned())
}

/// The account's `Joined`s opened on a cold load at `n` and `10n` generations, one under each:
/// the generations read a `Joined`, flat (docs/spec/sync/keys.yaml, Trusted; principles.Cost).
fn rotations(lines: &mut Vec<String>) -> Result<bool, String> {
    let (small, large) = (rotated(10)?, rotated(100)?);
    let per = (small.div_ceil(10), large.div_ceil(100));
    let pass = per.0 > 0 && per.1 <= per.0.saturating_mul(2);
    lines.push(bench_trace::gate(
        "sealer: a cold load opening one Joined under each of n generations",
        "generations read",
        "a Joined",
        (10, 100),
        per,
        "at most twice from n to 10n generations, and some read",
        pass,
    ));
    Ok(pass)
}

/// The link codes an unlocked device opens reading its status `reads` times, its holdings moved
/// once halfway when `moved`, as every core turn's keys report reads it, and whether each read showed the
/// link (docs/spec/sync/keys.yaml, Linked; docs/spec/runtime/kernel.yaml, Reported).
fn opened(reads: u64, moved: bool) -> Result<(u64, bool), String> {
    let mut entropy = Entropy::new([91; 32]);
    let alice = Account::new(&mut entropy, "alice").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    alice.held(&mut entropy, true, &mut held).map_err(fail)?;
    let mut device = Sealing::load(&alice.seed, "alice", held)?;
    device.found(&[alice.root().map_err(fail)?]);
    let before = device.opens();
    let mut showed = true;
    for at in 0..reads {
        if moved && at == reads / 2 {
            device.move_holdings();
        }
        showed &= device.state().is_some_and(|(_, link, _, _)| link.is_some());
    }
    Ok((device.opens() - before, showed))
}

/// docs/spec/sync/keys.yaml, Linked: a status read `n` and `10n` times opens the link code at
/// most once, and once more after its holdings move: an event the account or its holdings make,
/// never a turn.
fn shown(lines: &mut Vec<String>) -> Result<bool, String> {
    let ((small, shown), (large, shown_m)) = (opened(10, false)?, opened(100, false)?);
    let pass = shown && shown_m && small <= 1 && large <= 1;
    lines.push(bench_trace::gate(
        "sealer: an unlocked device's status read n times, nothing moved between",
        "link codes opened",
        "reads",
        (10, 100),
        (small, large),
        "at most 1, every read showing the link",
        pass,
    ));
    let ((small, shown), (large, shown_m)) = (opened(10, true)?, opened(100, true)?);
    let moved = shown && shown_m && small == 2 && large == 2;
    lines.push(bench_trace::gate(
        "sealer: an unlocked device's status read n times, its holdings moved once between",
        "link codes opened",
        "reads",
        (10, 100),
        (small, large),
        "2, the move reopening it once, every read showing the link",
        moved,
    ));
    Ok(pass && moved)
}

/// A locked device out of the deployment's reach before `find` answered, its store holding its
/// user's one verified account log: `keys.state` and `keys.devices` read the same root, so both
/// are held (docs/spec/sync/keys.yaml, Unlocked, Held).
fn kept(lines: &mut Vec<String>) -> Result<bool, String> {
    let mut entropy = Entropy::new([92; 32]);
    let alice = Account::new(&mut entropy, "alice").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    alice.held(&mut entropy, false, &mut held).map_err(fail)?;
    let mut device = Sealing::load(&[93; 32], "alice", held)?;
    let (state, devices) = device.held_out_of_reach();
    let pass = state && devices;
    lines.push(bench_trace::gate(
        "sealer: a locked device out of reach before find, one kept account log",
        "state and devices",
        "reads held",
        (1, 1),
        (u64::from(state), u64::from(devices)),
        "state 1 and devices 1",
        pass,
    ));
    Ok(pass)
}

/// A store the deployment delivered the vault `vault` and each membership row of it `members`
/// names with the user it names.
fn members_store(
    dir: &Path,
    vault: &str,
    members: &[(&str, &str)],
) -> Result<EmbeddedStore, StorageError> {
    let mut rows = vec![delivered(TABLE, vault, &[])];
    for (row, member) in members {
        rows.push(delivered(
            MEMBERS,
            row,
            &[("vault", vault), ("user", member)],
        ));
    }
    delivered_store(dir, "scale-sealer-crashed", rows)
}

/// A fresh store under `dir` as `name` the deployment delivered `rows`.
fn delivered_store(
    dir: &Path,
    name: &str,
    rows: Vec<AuthoritativeRow>,
) -> Result<EmbeddedStore, StorageError> {
    let store = blank(dir, name)?;
    store.remote().page().write(RemotePageWrite {
        subscription: "members".to_owned(),
        members: Membership::whole(
            rows.iter()
                .map(|row| (&*row.table, &*row.server_document_id, &*row.plain_hash)),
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
        carried: Vec::new(),
    })?;
    Ok(store)
}

/// A keyless audience `row` the owner rooted alone: its root and nothing after it, no `Key`
/// (docs/spec/sync/keys.yaml, Generation).
fn keyless(owner: &Account, row: &str, held: &mut KeyringsHeld) -> Result<Deployment, SealError> {
    let root = Entry::signed(
        &owner.device,
        [0; 32],
        Some(owner.anchor()?),
        Op::Root {
            name: Name::Row {
                table: TABLE.to_owned(),
                row: row.to_owned(),
                keyed: false,
            },
            member: Member {
                kind: Kind::Account,
                key: owner.root()?,
            },
            public: None,
        },
    )?;
    let digest = root.digest()?;
    let entries = vec![KeyringEntry {
        bytes: encoded(&root, Entry::encode),
        recipients: Vec::new(),
    }];
    held.logs.push((digest, entries.clone()));
    Ok(Deployment::new(digest, entries))
}

/// `account`'s log as the deployment answers its entries read.
fn logged(account: &Account, held: &KeyringsHeld) -> Result<remote::KeyringAnswer, String> {
    let root = account.root().map_err(fail)?;
    let logged = held
        .logs
        .iter()
        .find(|(held, _)| *held == root)
        .map(|(_, entries)| entries)
        .ok_or("the account's log")?;
    let mut answer = value::Object::with_capacity(2);
    answer.insert("length", number(logged.len()));
    answer.insert(
        "entries",
        Value::Array(
            logged
                .iter()
                .enumerate()
                .map(|(at, entry)| entry_answer(at, entry))
                .collect(),
        ),
    );
    Ok(remote::KeyringAnswer::Read {
        key: format!("entries:{}", Hex::encode(&root)),
        result: Ok(Value::Object(answer)),
    })
}
