//! The keyrings of one partition (docs/spec/sync/keys.yaml, Held): the signed-in user's account,
//! the member accounts its audiences name, and each audience it reads or seals to. Each log is
//! verified once from what the store holds and extended by each answer past its tip; each
//! generation key is opened once under the device key and kept only in memory, as is each sender
//! key once a value names it.

use std::collections::{BTreeMap, BTreeSet};

use seal::layout::{Entry, Kind, Link, Member, Name, Op, Sender, Wrap};
use seal::{Bound, Device, Entropy, HANDLE, Held, Holder, KEY_ID, Key, Log, Place, Recipient};
use storage::{
    EmbeddedStore, KeyringEntry, KeyringRecipient, KeyringSender, KeyringWrap, KeyringsHeld,
    StorageError,
};
use value::{Digest, Hex, Object, Reader, Value, Writer};

const ENTRIES: &str = "_embedded/keyrings:entries";
const WRAP: &str = "_embedded/keyrings:wrap";
const SENDERS: &str = "_embedded/keyrings:senders";
const FIND: &str = "_embedded/keyrings:find";
/// The entries or sender records one read answers; the next read starts where it ended.
const PAGE: i64 = 256;

/// Why a value did not open.
pub(crate) enum Unopened {
    /// The deployment has not answered a read the key waits on.
    Loading,
    /// No key this device holds or was answered opens it: what is missing.
    Pending(&'static str),
    Forged,
}

/// The verifier's holdings: every account log verified, and each key's recipients.
#[derive(Default)]
struct Holdings {
    accounts: BTreeMap<Digest, Log>,
    recipients: BTreeMap<[u8; KEY_ID], Vec<Recipient>>,
}

impl Held for Holdings {
    fn account(&self, root: &Digest) -> Option<&Log> {
        self.accounts.get(root)
    }

    fn recipients(&self, key: &[u8; KEY_ID]) -> Option<&[Recipient]> {
        self.recipients.get(key).map(Vec::as_slice)
    }
}

/// One log as held: its entries decoded and as they arrived, and its verified state once every
/// account it names is held.
#[derive(Default)]
struct Ring {
    entries: Vec<Entry>,
    stored: Vec<KeyringEntry>,
    log: Option<Log>,
    /// Each generation's link to the one before it, by ordinal.
    links: Vec<Option<Link>>,
    /// Every account the log names a member, at its root, an `Add` or a `Key`'s recipients.
    named: BTreeSet<Digest>,
    /// Each `Key`'s recipients pushed since the holdings last took them.
    filed: Vec<([u8; KEY_ID], Vec<Recipient>)>,
    /// This device's entries past the tip, out of the log until the deployment orders them
    /// (docs/spec/sync/keys.yaml, Ordered).
    proposed: Option<Proposed>,
    /// The length the deployment last answered past this log's, read to before this device signs
    /// on it.
    behind: u64,
    /// The stored entries the store holds or is handed: a verified prefix (docs/spec/sync/keys.yaml,
    /// Held).
    kept: usize,
}

/// Entries this device appended to a log, by the append carrying them, and the memberships they
/// settle, owed again when the deployment orders another device's entries in their place.
struct Proposed {
    id: u64,
    prev: Digest,
    tip: Digest,
    entries: Vec<KeyringEntry>,
    owed: Vec<Owed>,
}

impl Ring {
    fn push(&mut self, stored: KeyringEntry) -> Result<(), seal::SealError> {
        let mut input = Reader::new(&stored.bytes);
        let entry = Entry::decode(&mut input).map_err(seal::SealError::layout)?;
        input.finish().map_err(seal::SealError::layout)?;
        match &entry.body.op {
            Op::Key { id, prev, .. } => {
                self.links.push(prev.clone());
                let recipients = stored
                    .recipients
                    .iter()
                    .filter_map(|each| {
                        Some(Recipient {
                            member: Member {
                                kind: kind_of(each.kind)?,
                                key: each.member,
                            },
                            recipient: each.recipient,
                        })
                    })
                    .collect();
                self.filed.push((*id, recipients));
            }
            Op::Root { member, .. } | Op::Add { member, .. } if member.kind == Kind::Account => {
                self.named.insert(member.key);
            }
            _ => {}
        }
        for recipient in &stored.recipients {
            if recipient.kind == kind_byte(Kind::Account) {
                self.named.insert(recipient.member);
            }
        }
        self.entries.push(entry);
        self.stored.push(stored);
        Ok(())
    }

    fn root(&self) -> Option<Digest> {
        self.entries.first().and_then(|entry| entry.digest().ok())
    }

    fn tip(&self) -> Option<Digest> {
        self.entries.last().and_then(|entry| entry.digest().ok())
    }

    /// Whether this device may sign on the tip: no append of its own unanswered, and the log read
    /// to the length the deployment last answered (docs/spec/sync/keys.yaml, Ordered).
    fn settled(&self) -> bool {
        self.proposed.is_none() && self.length() >= self.behind
    }

    fn name(&self) -> Option<&Name> {
        match &self.entries.first()?.body.op {
            Op::Root { name, .. } => Some(name),
            _ => None,
        }
    }

    /// Verifies the whole log once, or extends a verified one by the entries past its tip.
    fn verify(&mut self, held: &Holdings) -> Result<(), seal::SealError> {
        if let Some(log) = &mut self.log {
            return log.extend(&self.entries, held);
        }
        self.log = Some(Log::verify(&self.entries, held)?);
        Ok(())
    }

    /// The entries of the verified prefix of `length` not yet handed to the store, handed.
    fn keep(&mut self, root: Digest, length: u64, unkept: &mut KeyringsHeld) {
        let length = usize::try_from(length)
            .unwrap_or(usize::MAX)
            .min(self.stored.len());
        if let Some(fresh) = self.stored.get(self.kept..length)
            && !fresh.is_empty()
        {
            unkept.logs.push((root, fresh.to_vec()));
        }
        self.kept = self.kept.max(length);
    }

    /// Drops the entries past the verified tip, which a refused answer left
    /// (docs/spec/sync/keys.yaml, Split).
    fn refused(&mut self, length: u64) {
        let length = usize::try_from(length).unwrap_or(usize::MAX);
        if self.stored.len() <= length {
            return;
        }
        let mut stored = std::mem::take(&mut self.stored);
        stored.truncate(length);
        let mut rebuilt = Self {
            log: self.log.take(),
            proposed: self.proposed.take(),
            behind: self.behind,
            kept: self.kept.min(length),
            ..Self::default()
        };
        for entry in stored {
            if rebuilt.push(entry).is_err() {
                break;
            }
        }
        rebuilt.filed.clear();
        *self = rebuilt;
    }

    /// Drops every entry of a log no answer has rooted yet, its pending append kept.
    fn clear(&mut self) {
        self.entries.clear();
        self.stored.clear();
        self.links.clear();
        self.named.clear();
        self.filed.clear();
    }

    fn length(&self) -> u64 {
        u64::try_from(self.entries.len()).unwrap_or(u64::MAX)
    }
}

/// This device's account: its log and its newest generation, opened under the device key.
struct Account {
    root: Digest,
    opened: Option<(Key, Holder)>,
}

/// A member account as an audience is wrapped to it: its root and newest public half.
type Joining = (Digest, [u8; 32]);

/// What the deployment answered of the root naming an audience row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Found {
    Asking,
    Unrooted,
    Rooted(Digest),
}

/// An audience as this device reads and seals it.
struct Audience {
    ring: Ring,
    /// The deployment's answer of its root: `None` until answered.
    found: Found,
    /// This account's wrap of its newest generation, and whether the deployment answered one.
    wrap: Option<KeyringWrap>,
    wrapped: bool,
    /// Each generation opened, by ordinal.
    opened: BTreeMap<u32, (Key, Holder)>,
    /// Each generation's sender records, by sender id, as they arrived.
    records: BTreeMap<u32, BTreeMap<[u8; KEY_ID], Vec<u8>>>,
    /// The generations whose sender records a value waits on.
    asked: BTreeSet<u32>,
    senders: BTreeMap<(u32, [u8; HANDLE]), Key>,
    /// This device's sender key of the newest generation.
    own: Option<(u32, Key)>,
    split: bool,
}

impl Audience {
    fn new() -> Self {
        Self {
            ring: Ring::default(),
            found: Found::Asking,
            wrap: None,
            wrapped: false,
            opened: BTreeMap::new(),
            records: BTreeMap::new(),
            asked: BTreeSet::new(),
            senders: BTreeMap::new(),
            own: None,
            split: false,
        }
    }

    fn root(&self) -> Option<Digest> {
        self.ring.root().or(match self.found {
            Found::Rooted(root) => Some(root),
            Found::Asking | Found::Unrooted => None,
        })
    }
}

/// A member this device adds to an audience once both are held (docs/spec/sync/keys.yaml, Added).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Owed {
    table: String,
    row: String,
    user: String,
    /// The membership's `verified: true`: only an account root this device's own log pins.
    verified: bool,
}

pub(crate) struct Keys {
    partition: String,
    user: String,
    device: Device,
    holdings: Holdings,
    /// Every account log held, verified or not yet.
    rings: BTreeMap<Digest, Ring>,
    account: Option<Account>,
    /// The deployment's answer of this user's own account roots.
    found: Option<Vec<Digest>>,
    audiences: BTreeMap<(String, String), Audience>,
    /// The account roots each other user's directory row answered.
    users: BTreeMap<String, Option<Vec<Digest>>>,
    owed: BTreeSet<Owed>,
    /// Each audience by its root, once one is held or answered.
    roots: BTreeMap<Digest, (String, String)>,
    /// The audiences a log's verification waits on an account log for, by that account.
    waiting: BTreeMap<Digest, BTreeSet<(String, String)>>,
    /// The account logs and audiences an answer moved since they were last verified.
    touched: BTreeSet<Digest>,
    appends: Vec<remote::KeyringAppend>,
    appended: u64,
    /// The log each unanswered append of entries extends, by the append.
    proposals: BTreeMap<u64, Digest>,
    /// What this device signed or the deployment answered since the store last kept it.
    unkept: KeyringsHeld,
    /// Counted work at open (docs/spec/sync/keys.yaml, Held).
    pub(crate) counted: Counted,
}

/// The work an open and each value cost, which `bench scale seal` reads.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Counted {
    pub(crate) verified: u64,
    pub(crate) unwrapped: u64,
    pub(crate) opened: u64,
    pub(crate) sealed: u64,
    pub(crate) wrapped: u64,
}

const fn kind_byte(kind: Kind) -> u8 {
    match kind {
        Kind::Device => 0,
        Kind::Link => 1,
        Kind::Recovery => 2,
        Kind::Account => 3,
        Kind::Sealer => 4,
    }
}

const fn kind_of(byte: u8) -> Option<Kind> {
    Some(match byte {
        0 => Kind::Device,
        1 => Kind::Link,
        2 => Kind::Recovery,
        3 => Kind::Account,
        4 => Kind::Sealer,
        _ => return None,
    })
}

const fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Device => "device",
        Kind::Link => "link",
        Kind::Recovery => "recovery",
        Kind::Account => "account",
        Kind::Sealer => "sealer",
    }
}

fn kind_named(name: &str) -> Option<Kind> {
    Some(match name {
        "device" => Kind::Device,
        "link" => Kind::Link,
        "recovery" => Kind::Recovery,
        "account" => Kind::Account,
        "sealer" => Kind::Sealer,
        _ => return None,
    })
}

fn fixed<const N: usize>(text: &str) -> Option<[u8; N]> {
    Hex::decode(text)?.try_into().ok()
}

fn bytes_of(value: &Value) -> Option<&[u8]> {
    match value {
        Value::Bytes(bytes) => Some(bytes),
        _ => None,
    }
}

fn number(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Float64(number) if number.fract() == 0.0 && *number >= 0.0 =>
        {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "an integral, non-negative entry count Convex answered as a number"
            )]
            Some(*number as u64)
        }
        Value::Int64(number) => u64::try_from(*number).ok(),
        _ => None,
    }
}

fn encoded<T>(item: &T, encode: fn(&T, &mut Writer)) -> Vec<u8> {
    let mut out = Writer::new();
    encode(item, &mut out);
    out.finish()
}

fn wrap_of(bytes: &[u8]) -> Option<Wrap> {
    let mut input = Reader::new(bytes);
    let wrap = Wrap::decode(&mut input).ok()?;
    input.finish().ok()?;
    Some(wrap)
}

fn sender_of(bytes: &[u8]) -> Option<Sender> {
    let mut input = Reader::new(bytes);
    let sender = Sender::decode(&mut input).ok()?;
    input.finish().ok()?;
    Some(sender)
}

fn read(path: &str, args: Object) -> remote::KeyringRead {
    remote::KeyringRead {
        path: path.to_owned(),
        args,
    }
}

fn args(fields: &[(&str, Value)]) -> Object {
    let mut object = Object::with_capacity(fields.len());
    for (name, value) in fields {
        object.insert(*name, value.clone());
    }
    object
}

fn text(text: &str) -> Value {
    Value::String(text.to_owned())
}

#[expect(
    clippy::cast_precision_loss,
    reason = "an entry ordinal far below 2^53, which Convex carries as a number"
)]
const fn float(number: u64) -> Value {
    Value::Float64(number as f64)
}

impl Keys {
    /// The keys `held` holds for `partition`, every log verified once and every generation this
    /// device was wrapped opened under its key.
    pub(crate) fn load(
        partition: String,
        user: String,
        seed: &seal::Seed,
        held: KeyringsHeld,
    ) -> Result<Self, seal::SealError> {
        let mut keys = Self {
            partition,
            user,
            device: Device::new(seed.bytes())?,
            holdings: Holdings::default(),
            rings: BTreeMap::new(),
            account: None,
            found: None,
            audiences: BTreeMap::new(),
            users: BTreeMap::new(),
            owed: BTreeSet::new(),
            roots: BTreeMap::new(),
            waiting: BTreeMap::new(),
            touched: BTreeSet::new(),
            appends: Vec::new(),
            appended: 0,
            proposals: BTreeMap::new(),
            unkept: KeyringsHeld::default(),
            counted: Counted::default(),
        };
        let mut wraps: BTreeMap<[u8; 32], Vec<KeyringWrap>> = BTreeMap::new();
        for wrap in held.wraps {
            wraps.entry(wrap.root).or_default().push(wrap);
        }
        let mut audiences = Vec::new();
        for (root, entries) in held.logs {
            let mut ring = Ring::default();
            for entry in entries {
                if ring.push(entry).is_err() {
                    break;
                }
            }
            ring.kept = ring.stored.len();
            match ring.name() {
                Some(Name::Account { .. }) => {
                    keys.rings.insert(root, ring);
                }
                Some(Name::Audience { table, row }) => {
                    let named = (table.clone(), row.clone());
                    audiences.push((named, root, ring));
                }
                None => {}
            }
        }
        keys.touched = keys.rings.keys().copied().collect();
        keys.verify_accounts();
        keys.adopt(&wraps);
        for ((table, row), root, ring) in audiences {
            let mut audience = Audience::new();
            audience.ring = ring;
            audience.found = Found::Rooted(root);
            audience.wrap = wraps.get(&root).and_then(|held| held.last().cloned());
            audience.wrapped = audience.wrap.is_some();
            keys.roots.insert(root, (table.clone(), row.clone()));
            keys.audiences.insert((table, row), audience);
        }
        let named: Vec<(String, String)> = keys.audiences.keys().cloned().collect();
        for name in &named {
            keys.verify_audience(name);
        }
        for sender in held.senders {
            let Some(audience) = keys.audience(&sender.root) else {
                continue;
            };
            let at = audience
                .ring
                .log
                .as_ref()
                .and_then(|log| ordinal(log, &sender.key));
            if let (Some(at), Some(id)) = (at, fixed::<KEY_ID>(&sender.sender)) {
                audience
                    .records
                    .entry(at)
                    .or_default()
                    .insert(id, sender.bytes);
            }
        }
        for name in named {
            keys.open_audience(&name);
        }
        Ok(keys)
    }

    pub(crate) fn partition(&self) -> &str {
        &self.partition
    }

    /// Verifies every account log past what was verified of it, once, into the holdings.
    fn verify_accounts(&mut self) {
        let empty = Holdings::default();
        for root in std::mem::take(&mut self.touched) {
            let Some(ring) = self.rings.get(&root) else {
                continue;
            };
            let root = &root;
            let verified = match self.holdings.accounts.get_mut(root) {
                Some(log) if log.length() < ring.length() => {
                    let before = log.length();
                    log.extend(&ring.entries, &empty)
                        .map(|()| ring.length() - before)
                }
                Some(_) => continue,
                None => Log::verify(&ring.entries, &empty).map(|log| {
                    self.holdings.accounts.insert(*root, log);
                    ring.length()
                }),
            };
            let refused = verified.is_err();
            if let Ok(verified) = verified {
                self.counted.verified += verified;
            }
            let length = self.holdings.accounts.get(root).map_or_default(Log::length);
            if let Some(ring) = self.rings.get_mut(root) {
                if refused {
                    ring.refused(length);
                }
                ring.keep(*root, length, &mut self.unkept);
            }
        }
    }

    /// The audience `root` roots.
    fn audience(&mut self, root: &Digest) -> Option<&mut Audience> {
        let name = self.roots.get(root)?;
        self.audiences.get_mut(name)
    }

    /// Takes this user's own account: the held log naming it whose root member is this device,
    /// its newest generation opened under the device key.
    fn adopt(&mut self, wraps: &BTreeMap<[u8; 32], Vec<KeyringWrap>>) {
        let device = self.device.key();
        let own = self.rings.iter().find(|(root, ring)| {
            matches!(ring.name(), Some(Name::Account { user }) if *user == self.user)
                && self.holdings.accounts.contains_key(*root)
                && matches!(
                    &ring.entries.first().map(|entry| &entry.body.op),
                    Some(Op::Root { member, .. }) if member.key == device
                )
        });
        let Some(root) = own.map(|(root, _)| *root) else {
            return;
        };
        let opened = wraps
            .get(&root)
            .into_iter()
            .flatten()
            .filter(|wrap| wrap.member == device)
            .find_map(|wrap| {
                let log = self.holdings.accounts.get(&root)?;
                let (id, _) = log.key()?;
                (wrap.key == *id).then_some(())?;
                log.unwrap(self.device.holder(), &wrap_of(&wrap.bytes)?)
                    .ok()
            });
        if opened.is_some() {
            self.counted.unwrapped += 1;
        }
        self.account = Some(Account { root, opened });
    }

    /// Verifies the audience `name` once every account it names is held, its recipients filed.
    fn verify_audience(&mut self, name: &(String, String)) {
        let Some(audience) = self.audiences.get_mut(name) else {
            return;
        };
        if audience.ring.entries.is_empty() || audience.split {
            return;
        }
        for (id, recipients) in audience.ring.filed.drain(..) {
            self.holdings.recipients.insert(id, recipients);
        }
        let mut waits = false;
        for account in &audience.ring.named {
            if !self.holdings.accounts.contains_key(account) {
                self.waiting
                    .entry(*account)
                    .or_default()
                    .insert(name.clone());
                waits = true;
            }
        }
        if waits {
            return;
        }
        let before = audience.ring.log.as_ref().map_or_default(Log::length);
        match audience.ring.verify(&self.holdings) {
            Ok(()) => self.counted.verified += audience.ring.length() - before,
            Err(seal::SealError::Split) => audience.split = true,
            Err(_) => {
                let length = audience.ring.log.as_ref().map_or_default(Log::length);
                audience.ring.refused(length);
            }
        }
        if let (Some(root), Some(log)) = (audience.ring.root(), &audience.ring.log) {
            let length = log.length();
            audience.ring.keep(root, length, &mut self.unkept);
        }
    }

    /// Opens the audience's newest generation under the account key, once.
    fn open_audience(&mut self, name: &(String, String)) {
        let Some(account) = self.account.as_ref() else {
            return;
        };
        let Some((_, holder)) = &account.opened else {
            return;
        };
        let Some(audience) = self.audiences.get_mut(name) else {
            return;
        };
        let Some(log) = &audience.ring.log else {
            return;
        };
        let Some(wrap) = &audience.wrap else {
            return;
        };
        let Some((id, _)) = log.key() else {
            return;
        };
        let newest = u32::try_from(audience.ring.links.len().saturating_sub(1)).unwrap_or(u32::MAX);
        if wrap.key != *id || audience.opened.contains_key(&newest) {
            return;
        }
        let Some(wrapped) = wrap_of(&wrap.bytes) else {
            return;
        };
        if let Ok(opened) = log.unwrap(holder, &wrapped) {
            self.counted.unwrapped += 1;
            audience.opened.insert(newest, opened);
        }
    }

    /// The generation `at` of the audience, opened from the newest through each `Key`'s link.
    fn generation(audience: &mut Audience, at: u32) -> Option<&(Key, Holder)> {
        let newest = *audience.opened.keys().next_back()?;
        if at > newest {
            return None;
        }
        let root = audience.ring.root()?;
        let mut next = newest;
        while next > at && !audience.opened.contains_key(&(next - 1)) {
            let link = audience
                .ring
                .links
                .get(usize::try_from(next).ok()?)?
                .as_ref()?;
            let (older, _) = audience.ring.log.as_ref()?.generation(next - 1)?;
            let (newer, _) = audience.opened.get(&next)?;
            let key = seal::unlink(&root, newer, link, older).ok()?;
            let holder = key.holder().ok()?;
            audience.opened.insert(next - 1, (key, holder));
            next -= 1;
        }
        audience.opened.get(&at)
    }

    /// docs/spec/fields/sealed.yaml, Call: `plaintext` sealed to the audience row `audience` as
    /// `place`'s field, under this device's sender key of its newest generation.
    pub(crate) fn seal(
        &mut self,
        entropy: &mut Entropy,
        audience: (&str, &str),
        place: (&str, &str),
        plaintext: &[u8],
    ) -> Result<Vec<u8>, &'static str> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let account = self.account.as_ref().map(|account| account.root);
        let held = self
            .audiences
            .entry(name.clone())
            .or_insert_with(Audience::new);
        let named = Name::Audience {
            table: name.0.clone(),
            row: name.1.clone(),
        };
        let rooted = held
            .ring
            .log
            .as_ref()
            .zip(account)
            .is_some_and(|(log, account)| log.rooted(&named, &account).is_ok());
        if !rooted {
            return Err("verified keyring");
        }
        let newest = held
            .opened
            .keys()
            .next_back()
            .copied()
            .ok_or("wrap of the newest generation")?;
        if held
            .ring
            .log
            .as_ref()
            .and_then(Log::key)
            .is_none_or(|(id, _)| {
                held.opened
                    .get(&newest)
                    .is_none_or(|(key, _)| key.id() != id)
            })
        {
            return Err("wrap of the newest generation");
        }
        let sender = self.own_sender(entropy, &name, newest)?;
        let Some(held) = self.audiences.get(&name) else {
            return Err("verified keyring");
        };
        let root = held.ring.root().ok_or("verified keyring")?;
        let mut out = Vec::new();
        Bound::new(&root, place.0, place.1)
            .and_then(|bound| {
                bound.seal(
                    entropy,
                    &Place::Value(None),
                    newest,
                    &sender,
                    plaintext,
                    &mut out,
                )
            })
            .map_err(|_| "sealed value within a document's bound")?;
        self.counted.sealed += 1;
        Ok(out)
    }

    /// This device's sender key of the generation `at`: its own record held, else a fresh key
    /// whose record it signs, keeps and appends.
    fn own_sender(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        at: u32,
    ) -> Result<Key, &'static str> {
        let device = self.device.key();
        let Some(audience) = self.audiences.get_mut(name) else {
            return Err("verified keyring");
        };
        if let Some((own, key)) = &audience.own
            && *own == at
        {
            return Ok(key.clone());
        }
        let root = audience.ring.root().ok_or("verified keyring")?;
        let records: Vec<([u8; KEY_ID], Vec<u8>)> = audience
            .records
            .get(&at)
            .into_iter()
            .flatten()
            .map(|(id, bytes)| (*id, bytes.clone()))
            .collect();
        let (generation_key, generation_id, generation_public) = {
            let (key, holder) = Self::generation(audience, at).ok_or("newest generation")?;
            (key.clone(), *key.id(), *holder.public())
        };
        let generation_holder = generation_key.holder().map_err(|_| "generation")?;
        let log = audience.ring.log.as_ref().ok_or("verified keyring")?;
        for (id, bytes) in records {
            let Some(record) = sender_of(&bytes) else {
                continue;
            };
            if record.signer != device {
                continue;
            }
            if let Ok(key) = log.sender(
                &self.holdings,
                (&generation_key, &generation_holder),
                &id,
                &record,
            ) {
                audience.own = Some((at, key.clone()));
                return Ok(key);
            }
        }
        let key = Key::fresh(entropy).map_err(|_| "sender key")?;
        let writer: [u8; 16] = entropy.bytes();
        let record = Sender::signed(
            &self.device,
            entropy,
            &root,
            (&generation_id, &generation_public),
            &writer,
            &key,
        )
        .map_err(|_| "sender record")?;
        self.counted.wrapped += 1;
        let bytes = encoded(&record, Sender::encode);
        let sender = Hex::encode(key.id());
        audience
            .records
            .entry(at)
            .or_default()
            .insert(*key.id(), bytes.clone());
        audience.own = Some((at, key.clone()));
        self.unkept.senders.push(KeyringSender {
            root,
            key: generation_id,
            sender: sender.clone(),
            bytes: bytes.clone(),
        });
        let mut entry = Object::with_capacity(3);
        entry.insert("key", text(&Hex::encode(&generation_id)));
        entry.insert("sender", Value::String(sender));
        entry.insert("bytes", Value::Bytes(bytes));
        self.append(
            Some(&root),
            Vec::new(),
            Vec::new(),
            vec![Value::Object(entry)],
        );
        Ok(key)
    }

    /// docs/spec/fields/sealed.yaml, Delivered: `envelope`, sealed to the audience row
    /// `audience` as `place`'s field, opened.
    pub(crate) fn open(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        envelope: &[u8],
        asking: bool,
    ) -> Result<Vec<u8>, Unopened> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let wait = |what| {
            if asking {
                Unopened::Loading
            } else {
                Unopened::Pending(what)
            }
        };
        let held = self.audiences.entry(name).or_insert_with(Audience::new);
        let (at, handle) = seal::sealed_under(envelope).ok_or(Unopened::Forged)?;
        if held.ring.log.is_none() {
            return Err(if held.found == Found::Unrooted {
                Unopened::Pending("keyring")
            } else {
                wait("keyring")
            });
        }
        if held.opened.is_empty() {
            return Err(if held.wrapped {
                Unopened::Pending("wrap")
            } else {
                wait("wrap")
            });
        }
        let root = held.ring.root().ok_or(Unopened::Forged)?;
        let bound = Bound::new(&root, place.0, place.1).map_err(|_| Unopened::Forged)?;
        let mut out = Vec::new();
        if let Some(key) = held.senders.get(&(at, handle)) {
            bound
                .open(&Place::Value(None), key, envelope, &mut out)
                .map_err(|_| Unopened::Forged)?;
            self.counted.opened += 1;
            return Ok(out);
        }
        let generation = Self::generation(held, at).map(|(key, _)| key.clone());
        let Some(generation_key) = generation else {
            return Err(Unopened::Pending("generation"));
        };
        let generation_holder = generation_key.holder().map_err(|_| Unopened::Forged)?;
        let mut lower = [0; KEY_ID];
        lower[..HANDLE].copy_from_slice(&handle);
        let log = held.ring.log.as_ref().ok_or(Unopened::Forged)?;
        let mut named = false;
        // docs/spec/sync/keys.yaml, Sender: every record whose id the handle prefixes, in id
        // order, since any member may file one under a chosen id.
        for (id, bytes) in held
            .records
            .get(&at)
            .into_iter()
            .flat_map(|records| records.range(lower..))
            .take_while(|(id, _)| id[..HANDLE] == handle)
        {
            named = true;
            let Some(record) = sender_of(bytes) else {
                continue;
            };
            let Ok(key) = log.sender(
                &self.holdings,
                (&generation_key, &generation_holder),
                id,
                &record,
            ) else {
                continue;
            };
            self.counted.unwrapped += 1;
            out.clear();
            if bound
                .open(&Place::Value(None), &key, envelope, &mut out)
                .is_ok()
            {
                held.senders.insert((at, handle), key);
                self.counted.opened += 1;
                return Ok(out);
            }
        }
        if named {
            return Err(Unopened::Forged);
        }
        held.asked.insert(at);
        Err(wait("sender record"))
    }

    /// docs/spec/sync/keys.yaml, Added: `user` joins the audience row `row` of `table`, by the id
    /// this device holds it under, once the deployment filed the row and this device holds both.
    pub(crate) fn owe(&mut self, table: &str, row: &str, user: &str, verified: bool) {
        self.owed.insert(Owed {
            table: table.to_owned(),
            row: row.to_owned(),
            user: user.to_owned(),
            verified,
        });
        if user != self.user {
            self.users.entry(user.to_owned()).or_insert(None);
        }
    }

    fn append(
        &mut self,
        root: Option<&Digest>,
        entries: Vec<Vec<u8>>,
        wraps: Vec<Value>,
        senders: Vec<Value>,
    ) -> u64 {
        self.appended += 1;
        let mut call = Object::with_capacity(4);
        if let Some(root) = root {
            call.insert("root", text(&Hex::encode(root)));
        }
        call.insert(
            "entries",
            Value::Array(entries.into_iter().map(Value::Bytes).collect()),
        );
        call.insert("wraps", Value::Array(wraps));
        call.insert("senders", Value::Array(senders));
        self.appends.push(remote::KeyringAppend {
            id: self.appended,
            args: call,
        });
        self.appended
    }

    fn wrap_row(
        id: &[u8; KEY_ID],
        kind: Kind,
        member: &[u8; 32],
        recipient: &[u8; 32],
        wrap: &Wrap,
    ) -> Value {
        let mut row = Object::with_capacity(5);
        row.insert("key", text(&Hex::encode(id)));
        row.insert("kind", text(kind_name(kind)));
        row.insert("member", text(&Hex::encode(member)));
        row.insert("recipient", Value::Bytes(recipient.to_vec()));
        row.insert("bytes", Value::Bytes(encoded(wrap, Wrap::encode)));
        Value::Object(row)
    }

    /// Signs `ops` onto `entries` from `prev`, answering each entry's bytes.
    fn signed(
        &self,
        entries: &mut Vec<Entry>,
        ops: Vec<Op>,
    ) -> Result<Vec<Vec<u8>>, seal::SealError> {
        let mut out = Vec::with_capacity(ops.len());
        for op in ops {
            let prev = match entries.last() {
                Some(last) => last.digest()?,
                None => [0; 32],
            };
            let entry = Entry::signed(&self.device, prev, op)?;
            out.push(encoded(&entry, Entry::encode));
            entries.push(entry);
        }
        Ok(out)
    }

    /// Roots this user's account: its root naming this device, and a first key wrapped to it.
    fn root_account(&mut self, entropy: &mut Entropy) -> Result<(), seal::SealError> {
        let device = self.device.key();
        let mut entries = Vec::new();
        let mut bytes = self.signed(
            &mut entries,
            vec![Op::Root {
                name: Name::Account {
                    user: self.user.clone(),
                },
                member: Member {
                    kind: Kind::Device,
                    key: device,
                },
            }],
        )?;
        let root = entries
            .first()
            .ok_or(seal::SealError::Malformed("an account with no root"))?
            .digest()?;
        let key = Key::fresh(entropy)?;
        let holder = key.holder()?;
        let recipient = *self.device.holder().public();
        let members = seal::committed(&[Recipient {
            member: Member {
                kind: Kind::Device,
                key: device,
            },
            recipient,
        }])?;
        bytes.extend(self.signed(
            &mut entries,
            vec![Op::Key {
                id: *key.id(),
                recipient: *holder.public(),
                members,
                prev: None,
            }],
        )?);
        let wrap = seal::wrap(entropy, &root, &recipient, &key)?;
        self.counted.wrapped += 1;
        let recipients = vec![KeyringRecipient {
            kind: kind_byte(Kind::Device),
            member: device,
            recipient,
        }];
        let mut ring = Ring::default();
        let mut stored = Vec::new();
        for (at, entry) in bytes.iter().enumerate() {
            let held = KeyringEntry {
                bytes: entry.clone(),
                recipients: if at == 1 {
                    recipients.clone()
                } else {
                    Vec::new()
                },
            };
            stored.push(held.clone());
            ring.push(held)?;
        }
        self.holdings
            .accounts
            .insert(root, Log::verify(&ring.entries, &Holdings::default())?);
        ring.kept = ring.stored.len();
        self.rings.insert(root, ring);
        self.unkept.logs.push((root, stored));
        self.unkept.wraps.push(KeyringWrap {
            root,
            key: *key.id(),
            member: device,
            recipient,
            bytes: encoded(&wrap, Wrap::encode),
        });
        self.account = Some(Account {
            root,
            opened: Some((key.clone(), holder)),
        });
        self.found = Some(vec![root]);
        let wraps = vec![Self::wrap_row(
            key.id(),
            Kind::Device,
            &device,
            &recipient,
            &wrap,
        )];
        self.append(None, bytes, wraps, Vec::new());
        Ok(())
    }

    /// The newest generation of `user`'s account the directory answered and this device verified,
    /// its root naming `user`: its root and public half. With `verified`, only a root this device's
    /// own account log pins (docs/spec/sync/keys.yaml, Added).
    fn member(&self, user: &str, verified: bool) -> Option<(Digest, [u8; 32])> {
        let own = self.account.as_ref()?.root;
        if user == self.user {
            let (_, public) = self.holdings.accounts.get(&own)?.key()?;
            return Some((own, *public));
        }
        let pins = self.holdings.accounts.get(&own)?;
        let named = Name::Account {
            user: user.to_owned(),
        };
        let roots = self.users.get(user)?.as_ref()?;
        roots.iter().find_map(|root| {
            let log = self.holdings.accounts.get(root)?;
            if !log.names(&named) || (verified && !pins.pinned(root)) {
                return None;
            }
            let (_, public) = log.key()?;
            Some((*root, *public))
        })
    }

    /// Settles what each owed membership can now append: an audience with no keyring rooted with
    /// its first members, a member added with a wrap of the newest generation.
    fn add(
        &mut self,
        store: &EmbeddedStore,
        entropy: &mut Entropy,
    ) -> Result<bool, seal::SealError> {
        let Some(account) = self.account.as_ref().map(|account| account.root) else {
            return Ok(false);
        };
        let owed: Vec<Owed> = self.owed.iter().cloned().collect();
        let mut moved = false;
        let mut rooting: BTreeMap<(String, String), Vec<Joining>> = BTreeMap::new();
        for each in owed {
            let Some(row) = super::hosted(store, &each.table, &each.row) else {
                continue;
            };
            let name = (each.table.clone(), row);
            self.audiences
                .entry(name.clone())
                .or_insert_with(Audience::new);
            let Some(member) = self.member(&each.user, each.verified) else {
                continue;
            };
            let Some(audience) = self.audiences.get(&name) else {
                continue;
            };
            match (&audience.found, &audience.ring.log) {
                (Found::Unrooted, _) if audience.ring.entries.is_empty() => {
                    rooting.entry(name).or_default().push(member);
                    self.owed.remove(&each);
                }
                (_, Some(log)) => {
                    if !audience.ring.settled() {
                        continue;
                    }
                    let joined = audience.ring.named.contains(&member.0);
                    let waiting = audience.opened.is_empty()
                        && audience.ring.named.contains(&account)
                        && !joined;
                    if !waiting {
                        self.owed.remove(&each);
                    }
                    if joined || audience.opened.is_empty() {
                        continue;
                    }
                    let (id, _) = log.key().ok_or(seal::SealError::Malformed("a key"))?;
                    let id = *id;
                    self.join(entropy, &name, member, &id, Some(each))?;
                    moved = true;
                }
                _ => {}
            }
        }
        for (name, members) in rooting {
            self.root_audience(entropy, &name, account, &members)?;
            moved = true;
        }
        Ok(moved)
    }

    /// docs/spec/sync/keys.yaml, Added: an `Add` of `member` and one wrap of the newest generation
    /// to its account's newest public half, whatever the audience's size.
    fn join(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        member: (Digest, [u8; 32]),
        id: &[u8; KEY_ID],
        owed: Option<Owed>,
    ) -> Result<(), seal::SealError> {
        let Some(audience) = self.audiences.get(name) else {
            return Ok(());
        };
        if !audience.ring.settled() {
            self.owed.extend(owed);
            return Ok(());
        }
        let prev = audience
            .ring
            .tip()
            .ok_or(seal::SealError::Malformed("a tip"))?;
        let root = audience
            .ring
            .root()
            .ok_or(seal::SealError::Malformed("a root"))?;
        let newest = *audience
            .opened
            .keys()
            .next_back()
            .ok_or(seal::SealError::Malformed("a key"))?;
        let Some((key, _)) = audience.opened.get(&newest) else {
            return Ok(());
        };
        let wrap = seal::wrap(entropy, &root, &member.1, key)?;
        self.counted.wrapped += 1;
        let mut entries: Vec<Entry> = audience.ring.entries.last().cloned().into_iter().collect();
        let bytes = self.signed(
            &mut entries,
            vec![Op::Add {
                member: Member {
                    kind: Kind::Account,
                    key: member.0,
                },
                recipient: Some(member.1),
            }],
        )?;
        let stored: Vec<KeyringEntry> = bytes
            .iter()
            .map(|bytes| KeyringEntry {
                bytes: bytes.clone(),
                recipients: Vec::new(),
            })
            .collect();
        let wraps = vec![Self::wrap_row(
            id,
            Kind::Account,
            &member.0,
            &member.1,
            &wrap,
        )];
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("an add"))?
            .digest()?;
        let appended = self.append(Some(&root), bytes, wraps, Vec::new());
        self.proposals.insert(appended, root);
        if let Some(audience) = self.audiences.get_mut(name) {
            audience.ring.proposed = Some(Proposed {
                id: appended,
                prev,
                tip,
                entries: stored,
                owed: owed.into_iter().collect(),
            });
        }
        Ok(())
    }

    /// Roots the audience `name` with this account and `members`, its first key wrapped to each.
    #[expect(
        clippy::too_many_lines,
        reason = "one root, its first members and their wraps, as one append carries them"
    )]
    fn root_audience(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        account: Digest,
        members: &[(Digest, [u8; 32])],
    ) -> Result<(), seal::SealError> {
        let Some((own_public, own)) = self
            .holdings
            .accounts
            .get(&account)
            .and_then(Log::key)
            .map(|(_, public)| (*public, account))
        else {
            return Ok(());
        };
        let mut joined: BTreeMap<Digest, [u8; 32]> = BTreeMap::from([(own, own_public)]);
        for (root, public) in members {
            joined.insert(*root, *public);
        }
        let mut ops = vec![Op::Root {
            name: Name::Audience {
                table: name.0.clone(),
                row: name.1.clone(),
            },
            member: Member {
                kind: Kind::Account,
                key: own,
            },
        }];
        for root in joined.keys().filter(|root| **root != own) {
            ops.push(Op::Add {
                member: Member {
                    kind: Kind::Account,
                    key: *root,
                },
                recipient: None,
            });
        }
        let recipients: Vec<Recipient> = joined
            .iter()
            .map(|(root, public)| Recipient {
                member: Member {
                    kind: Kind::Account,
                    key: *root,
                },
                recipient: *public,
            })
            .collect();
        let mut entries = Vec::new();
        let mut bytes = self.signed(&mut entries, ops)?;
        let root = entries
            .first()
            .ok_or(seal::SealError::Malformed("an audience with no root"))?
            .digest()?;
        let key = Key::fresh(entropy)?;
        let holder = key.holder()?;
        bytes.extend(self.signed(
            &mut entries,
            vec![Op::Key {
                id: *key.id(),
                recipient: *holder.public(),
                members: seal::committed(&recipients)?,
                prev: None,
            }],
        )?);
        let mut wraps = Vec::with_capacity(recipients.len());
        let mut own_wrap = None;
        for recipient in &recipients {
            let wrap = seal::wrap(entropy, &root, &recipient.recipient, &key)?;
            self.counted.wrapped += 1;
            if recipient.member.key == own {
                own_wrap = Some(KeyringWrap {
                    root,
                    key: *key.id(),
                    member: own,
                    recipient: recipient.recipient,
                    bytes: encoded(&wrap, Wrap::encode),
                });
            }
            wraps.push(Self::wrap_row(
                key.id(),
                Kind::Account,
                &recipient.member.key,
                &recipient.recipient,
                &wrap,
            ));
        }
        let filed: Vec<KeyringRecipient> = recipients
            .iter()
            .map(|each| KeyringRecipient {
                kind: kind_byte(Kind::Account),
                member: each.member.key,
                recipient: each.recipient,
            })
            .collect();
        let last = bytes.len() - 1;
        let stored: Vec<KeyringEntry> = bytes
            .iter()
            .enumerate()
            .map(|(at, bytes)| KeyringEntry {
                bytes: bytes.clone(),
                recipients: if at == last {
                    filed.clone()
                } else {
                    Vec::new()
                },
            })
            .collect();
        let audience = self
            .audiences
            .entry(name.clone())
            .or_insert_with(Audience::new);
        for entry in &stored {
            audience.ring.push(entry.clone())?;
        }
        audience.found = Found::Rooted(root);
        audience.wrap.clone_from(&own_wrap);
        self.roots.insert(root, name.clone());
        audience.wrapped = true;
        audience.opened.insert(0, (key.clone(), holder));
        audience.ring.kept = audience.ring.stored.len();
        self.unkept.logs.push((root, stored));
        self.unkept.wraps.extend(own_wrap);
        self.verify_audience(name);
        self.append(None, bytes, wraps, Vec::new());
        Ok(())
    }

    /// The reads this device holds: its own account roots, each audience's root, entries, its
    /// wrap and the sender records a value waits on, each member account's log through the
    /// audience naming it, and each user's directory row a membership waits on.
    #[expect(
        clippy::too_many_lines,
        reason = "each read a keyring holds, by what it waits on"
    )]
    pub(crate) fn reads(&self) -> BTreeMap<String, remote::KeyringRead> {
        let mut reads = BTreeMap::new();
        reads.insert("find".to_owned(), read(FIND, Object::new()));
        if let Some(account) = &self.account {
            let root = Hex::encode(&account.root);
            let held = self.rings.get(&account.root).map_or_default(Ring::length);
            reads.insert(
                format!("entries:{root}"),
                read(
                    ENTRIES,
                    args(&[
                        ("root", text(&root)),
                        ("from", float(held)),
                        ("count", float(PAGE.unsigned_abs())),
                    ]),
                ),
            );
        }
        for ((table, row), audience) in &self.audiences {
            let Some(root) = audience.root() else {
                let mut name = Object::with_capacity(2);
                name.insert("table", text(table));
                name.insert("row", text(row));
                reads.insert(
                    format!("find:{table}:{row}"),
                    read(FIND, args(&[("name", Value::Object(name))])),
                );
                continue;
            };
            let hex = Hex::encode(&root);
            reads.insert(
                format!("entries:{hex}"),
                read(
                    ENTRIES,
                    args(&[
                        ("root", text(&hex)),
                        ("from", float(audience.ring.length())),
                        ("count", float(PAGE.unsigned_abs())),
                    ]),
                ),
            );
            if let Some(account) = &self.account {
                reads.insert(
                    format!("wrap:{hex}"),
                    read(
                        WRAP,
                        args(&[
                            ("root", text(&hex)),
                            ("member", text(&Hex::encode(&account.root))),
                        ]),
                    ),
                );
            }
            for member in &audience.ring.named {
                if self.holdings.accounts.contains_key(member) {
                    continue;
                }
                let held = self.rings.get(member).map_or_default(Ring::length);
                let account = Hex::encode(member);
                reads.insert(
                    format!("entries:{account}"),
                    read(
                        ENTRIES,
                        args(&[
                            ("root", text(&account)),
                            ("from", float(held)),
                            ("count", float(PAGE.unsigned_abs())),
                            ("via", text(&hex)),
                        ]),
                    ),
                );
            }
            for at in &audience.asked {
                let Some((id, _)) = audience
                    .ring
                    .log
                    .as_ref()
                    .and_then(|log| log.generation(*at))
                else {
                    continue;
                };
                let id = Hex::encode(id);
                let after = audience
                    .records
                    .get(at)
                    .and_then(|records| records.keys().next_back())
                    .map_or_else(String::new, |last| Hex::encode(last));
                reads.insert(
                    format!("senders:{hex}:{id}"),
                    read(
                        SENDERS,
                        args(&[
                            ("root", text(&hex)),
                            ("key", text(&id)),
                            ("after", Value::String(after)),
                            ("count", float(PAGE.unsigned_abs())),
                        ]),
                    ),
                );
            }
        }
        for (user, roots) in &self.users {
            let mut name = Object::with_capacity(1);
            name.insert("user", text(user));
            reads.insert(
                format!("user:{user}"),
                read(FIND, args(&[("user", text(user))])),
            );
            for root in roots.iter().flatten() {
                if self.holdings.accounts.contains_key(root) {
                    continue;
                }
                let account = Hex::encode(root);
                let held = self.rings.get(root).map_or_default(Ring::length);
                reads.insert(
                    format!("entries:{account}"),
                    read(
                        ENTRIES,
                        args(&[
                            ("root", text(&account)),
                            ("from", float(held)),
                            ("count", float(PAGE.unsigned_abs())),
                        ]),
                    ),
                );
            }
        }
        reads
    }

    pub(crate) fn appends(&mut self) -> Vec<remote::KeyringAppend> {
        std::mem::take(&mut self.appends)
    }

    /// Takes the deployment's answers: each verified before the store keeps it.
    pub(crate) fn answered(
        &mut self,
        store: &EmbeddedStore,
        answers: Vec<remote::KeyringAnswer>,
    ) -> Result<bool, StorageError> {
        let moved = self.took(answers);
        self.keep(store)?;
        Ok(moved)
    }

    /// Takes the deployment's answers, each verified before it moves a log.
    fn took(&mut self, answers: Vec<remote::KeyringAnswer>) -> bool {
        let mut moved = false;
        for answer in answers {
            match answer {
                remote::KeyringAnswer::Read {
                    key,
                    result: Ok(value),
                } => moved |= self.read_answered(&key, &value),
                remote::KeyringAnswer::Appended { id, result } => {
                    moved |= self.append_answered(id, result.as_ref());
                }
                remote::KeyringAnswer::Read { result: Err(_), .. } => {}
            }
        }
        if moved {
            let touched: Vec<Digest> = self.touched.iter().copied().collect();
            self.verify_accounts();
            let mut audiences: BTreeSet<(String, String)> = BTreeSet::new();
            for root in touched {
                audiences.extend(self.waiting.remove(&root).into_iter().flatten());
                audiences.extend(self.roots.get(&root).cloned());
            }
            if self.account.is_none() {
                self.adopt(&BTreeMap::new());
            }
            for name in audiences {
                self.verify_audience(&name);
                self.open_audience(&name);
            }
        }
        moved
    }

    fn read_answered(&mut self, key: &str, value: &Value) -> bool {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        match kind {
            "find" if rest.is_empty() => {
                let roots = roots_of(value);
                let moved = self.found.as_ref() != Some(&roots);
                self.found = Some(roots);
                moved
            }
            "find" => {
                let Some((table, row)) = rest.split_once(':') else {
                    return false;
                };
                let Some(audience) = self.audiences.get_mut(&(table.to_owned(), row.to_owned()))
                else {
                    return false;
                };
                let found = roots_of(value)
                    .first()
                    .copied()
                    .map_or(Found::Unrooted, Found::Rooted);
                let moved = audience.found != found;
                audience.found = found;
                if let Found::Rooted(root) = found {
                    self.roots.insert(root, (table.to_owned(), row.to_owned()));
                }
                moved
            }
            "user" => {
                let roots = roots_of(value);
                let entry = self.users.entry(rest.to_owned()).or_insert(None);
                let moved = entry.as_ref() != Some(&roots);
                *entry = Some(roots);
                moved
            }
            "entries" => fixed::<32>(rest).is_some_and(|root| self.entries_answered(root, value)),
            "wrap" => fixed::<32>(rest).is_some_and(|root| self.wrap_answered(root, value)),
            "senders" => {
                let Some((root, id)) = rest.split_once(':') else {
                    return false;
                };
                match (fixed::<32>(root), fixed::<KEY_ID>(id)) {
                    (Some(root), Some(id)) => self.senders_answered(root, id, value),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// docs/spec/sync/keys.yaml, Ordered: an append's answer, which joins this device's entries to
    /// the log only when it names them the head past the tip they were signed on; otherwise they
    /// are dropped, the log read to the length answered, and what they settled owed again.
    fn append_answered(&mut self, id: u64, result: Result<&Value, &String>) -> bool {
        let Some(root) = self.proposals.remove(&id) else {
            return false;
        };
        let ring = match self.roots.get(&root) {
            Some(name) => match self.audiences.get_mut(name) {
                Some(audience) => &mut audience.ring,
                None => return false,
            },
            None => match self.rings.get_mut(&root) {
                Some(ring) => ring,
                None => return false,
            },
        };
        let Some(proposed) = ring.proposed.take_if(|proposed| proposed.id == id) else {
            return false;
        };
        let tip = ring.tip();
        if tip == Some(proposed.tip) {
            return false;
        }
        let answered = result.ok().and_then(|value| {
            Some((
                fixed::<32>(value.get("head")?.as_str()?)?,
                number(value.get("length"))?,
            ))
        });
        if tip == Some(proposed.prev) && answered.is_some_and(|(head, _)| head == proposed.tip) {
            for entry in &proposed.entries {
                if ring.push(entry.clone()).is_err() {
                    return false;
                }
            }
            self.touched.insert(root);
            return true;
        }
        let length = answered.map_or_else(|| ring.length() + 1, |(_, length)| length);
        ring.behind = ring.behind.max(length);
        self.owed.extend(proposed.owed);
        false
    }

    fn entries_answered(&mut self, root: Digest, value: &Value) -> bool {
        let Some(Value::Array(entries)) = value.get("entries") else {
            return false;
        };
        self.touched.insert(root);
        let ring = match self.roots.get(&root) {
            Some(name) => match self.audiences.get_mut(name) {
                Some(audience) => &mut audience.ring,
                None => return false,
            },
            None => self.rings.entry(root).or_default(),
        };
        let rooted = !ring.entries.is_empty();
        let mut kept = 0_usize;
        for entry in entries {
            if number(entry.get("at")) != Some(ring.length()) {
                continue;
            }
            let Some(bytes) = entry.get("bytes").and_then(bytes_of) else {
                break;
            };
            let recipients = match entry.get("recipients") {
                Some(Value::Array(recipients)) => recipients
                    .iter()
                    .filter_map(|each| {
                        Some(KeyringRecipient {
                            kind: kind_byte(kind_named(each.get("kind")?.as_str()?)?),
                            member: fixed::<32>(each.get("member")?.as_str()?)?,
                            recipient: each.get("recipient").and_then(bytes_of)?.try_into().ok()?,
                        })
                    })
                    .collect(),
                _ => Vec::new(),
            };
            let held = KeyringEntry {
                bytes: bytes.to_vec(),
                recipients,
            };
            if ring.push(held).is_err() {
                break;
            }
            kept += 1;
        }
        if ring.root() != Some(root) {
            // docs/spec/sync/keys.yaml, Rooted: an answer of another log under this root's read.
            if !rooted {
                ring.clear();
            }
            return false;
        }
        kept > 0
    }

    fn wrap_answered(&mut self, root: Digest, value: &Value) -> bool {
        let Some(account) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        self.touched.insert(root);
        let Some(audience) = self.audience(&root) else {
            return false;
        };
        let wrap = (|| {
            Some(KeyringWrap {
                root,
                key: fixed::<KEY_ID>(value.get("key")?.as_str()?)?,
                member: account,
                recipient: value.get("recipient").and_then(bytes_of)?.try_into().ok()?,
                bytes: value.get("bytes").and_then(bytes_of)?.to_vec(),
            })
        })();
        audience.wrapped = true;
        let moved = wrap.is_some() && audience.wrap != wrap;
        if moved {
            audience.wrap.clone_from(&wrap);
            self.unkept.wraps.extend(wrap);
        }
        moved
    }

    fn senders_answered(&mut self, root: Digest, id: [u8; KEY_ID], value: &Value) -> bool {
        let Value::Array(records) = value else {
            return false;
        };
        self.touched.insert(root);
        let Some(name) = self.roots.get(&root) else {
            return false;
        };
        let Some(audience) = self.audiences.get_mut(name) else {
            return false;
        };
        let Some(at) = audience.ring.log.as_ref().and_then(|log| ordinal(log, &id)) else {
            return false;
        };
        let mut moved = false;
        for record in records {
            let sender = record
                .get("sender")
                .and_then(Value::as_str)
                .and_then(fixed::<KEY_ID>);
            let bytes = record.get("bytes").and_then(bytes_of);
            let (Some(sender), Some(bytes)) = (sender, bytes) else {
                continue;
            };
            let held = audience.records.entry(at).or_default();
            if held.contains_key(&sender) {
                continue;
            }
            held.insert(sender, bytes.to_vec());
            self.unkept.senders.push(KeyringSender {
                root,
                key: id,
                sender: Hex::encode(&sender),
                bytes: bytes.to_vec(),
            });
            moved = true;
        }
        if moved {
            audience.asked.remove(&at);
        }
        moved
    }

    /// Keeps what was verified or signed since the last keep, in one commit.
    fn keep(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        if self.unkept.logs.is_empty()
            && self.unkept.wraps.is_empty()
            && self.unkept.senders.is_empty()
        {
            return Ok(());
        }
        let kept = std::mem::take(&mut self.unkept);
        store.keyrings().keep(&self.partition, &kept)
    }

    /// The appends this device owes now: its account rooted once the deployment answered it has
    /// none, and each membership whose audience and member it holds.
    pub(crate) fn advance(
        &mut self,
        store: &EmbeddedStore,
        entropy: &mut Entropy,
    ) -> Result<bool, StorageError> {
        let mut moved = false;
        if self.account.is_none() && self.found.as_ref().is_some_and(Vec::is_empty) {
            moved |= self.root_account(entropy).is_ok();
        }
        moved |= self.add(store, entropy).unwrap_or(false);
        self.keep(store)?;
        Ok(moved)
    }
}

fn roots_of(value: &Value) -> Vec<Digest> {
    match value {
        Value::Array(roots) => roots
            .iter()
            .filter_map(|root| fixed::<32>(root.as_str()?))
            .collect(),
        _ => Vec::new(),
    }
}

/// The ordinal of the generation `id` among the log's `Key` entries.
fn ordinal(log: &Log, id: &[u8; KEY_ID]) -> Option<u32> {
    (0..)
        .map_while(|at| log.generation(at).map(|(each, _)| (at, each)))
        .find_map(|(at, each)| (each == id).then_some(at))
}

/// docs/spec/sync/keys.yaml, Held: the keys as `bench scale sealer` drives them, with no store and
/// no deployment: loaded from what a store holds, a log extended by the entries an answer adds, a
/// member added, and each value sealed and opened, every one counted.
#[cfg(feature = "bench")]
pub struct Bench {
    keys: Keys,
    entropy: Entropy,
}

#[cfg(feature = "bench")]
impl Bench {
    /// The keys `held` holds for `user` on the device whose seed is `seed`, as a reopen loads them.
    ///
    /// # Errors
    /// A seed that is not a device key.
    pub fn load(seed: &[u8; 32], user: &str, held: KeyringsHeld) -> Result<Self, String> {
        let seed = seal::Seed::take(seed.to_vec()).ok_or("a seed of 32 bytes")?;
        let keys = Keys::load("bench".to_owned(), user.to_owned(), &seed, held)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            keys,
            entropy: Entropy::new(*seed.bytes()),
        })
    }

    /// What the keys counted so far: entries verified, keys unwrapped, values opened, values
    /// sealed and keys wrapped.
    #[must_use]
    pub const fn counted(&self) -> [u64; 5] {
        let counted = self.keys.counted;
        [
            counted.verified,
            counted.unwrapped,
            counted.opened,
            counted.sealed,
            counted.wrapped,
        ]
    }

    /// Seals `plaintext` to the audience row `row` of `table` as `place`'s field.
    ///
    /// # Errors
    /// What this device does not hold.
    pub fn seal(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        plaintext: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.keys
            .seal(&mut self.entropy, audience, place, plaintext)
            .map_err(str::to_owned)
    }

    /// Opens `envelope`, sealed to the audience row `row` of `table` as `place`'s field.
    ///
    /// # Errors
    /// An envelope this device does not open.
    pub fn open(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        envelope: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.keys
            .open(audience, place, envelope, false)
            .map_err(|unopened| match unopened {
                Unopened::Loading => "loading".to_owned(),
                Unopened::Pending(what) => format!("pending {what}"),
                Unopened::Forged => "forged".to_owned(),
            })
    }

    /// The answer of the audience row `row`'s log past what the keys hold: `entries`, verified
    /// past the tip alone.
    pub fn extend(&mut self, audience: (&str, &str), entries: Vec<KeyringEntry>) {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        if let Some(held) = self.keys.audiences.get_mut(&name) {
            for entry in entries {
                if held.ring.push(entry).is_err() {
                    break;
                }
            }
        }
        self.keys.verify_audience(&name);
    }

    /// The entries the keys would write to the store at the end of this turn.
    #[must_use]
    pub fn unkept(&self) -> usize {
        self.keys
            .unkept
            .logs
            .iter()
            .map(|(_, entries)| entries.len())
            .sum()
    }

    /// Adds `user`, whose account log the keys hold, to the audience row `row` of `table`: its
    /// `Add` signed and its one wrap.
    ///
    /// # Errors
    /// An audience or member the keys do not hold.
    pub fn add(
        &mut self,
        audience: (&str, &str),
        user: &str,
        root: [u8; 32],
        verified: bool,
    ) -> Result<(), String> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        self.keys.users.insert(user.to_owned(), Some(vec![root]));
        let member = self
            .keys
            .member(user, verified)
            .ok_or("a member account held")?;
        let id = self
            .keys
            .audiences
            .get(&name)
            .and_then(|held| held.ring.log.as_ref())
            .and_then(Log::key)
            .map(|(id, _)| *id)
            .ok_or("an audience held")?;
        self.keys
            .join(&mut self.entropy, &name, member, &id, None)
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// The appends signed since this was last asked, as the driver carries them.
    pub fn appends(&mut self) -> Vec<remote::KeyringAppend> {
        self.keys.appends()
    }

    /// The reads the keys hold now, by the key each answer names.
    #[must_use]
    pub fn reads(&self) -> BTreeMap<String, remote::KeyringRead> {
        self.keys.reads()
    }

    /// Takes the deployment's answers as a keyring turn does, with no store to keep them in.
    pub fn answer(&mut self, answers: Vec<remote::KeyringAnswer>) -> bool {
        self.keys.took(answers)
    }

    /// The audience row `row`'s log as the keys hold it: each entry's bytes, in order.
    #[must_use]
    pub fn log(&self, audience: (&str, &str)) -> Vec<Vec<u8>> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        self.keys
            .audiences
            .get(&name)
            .map_or_else(Vec::new, |held| {
                held.ring
                    .stored
                    .iter()
                    .map(|entry| entry.bytes.clone())
                    .collect()
            })
    }
}
